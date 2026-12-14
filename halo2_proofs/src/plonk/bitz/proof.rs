//! The Pallas PIOP checks the compiled circuit relation and opens its packed witness.

#[cfg(test)]
mod binary_circuit_tests;
pub(super) mod binary_sumcheck;
mod bit_sumcheck;
/// EXPERIMENT (deferred claims): the verifier core, settle and the fold.
pub(super) mod deferred;
mod factored_sumcheck;
mod fp64_bit_sumcheck;
pub(super) mod fp64_proof;
pub(super) mod gf_exp;
pub(super) mod gf_rows;
mod indexed_lookup;
#[cfg(test)]
mod indexed_lookup_tests;
pub(super) mod keccak;
pub(super) mod masked_pallas;
mod proof_encoding;
pub(super) mod recursion_api;
mod sumcheck;

use std::fmt;

use crate::plonk::{
    assigned::evaluate_columns_vartime,
    keygen::assembly::assemble,
    prover::witness::{synthesize_selected_advice, AdviceSelection},
    Circuit, ConstraintSystem,
};
use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use crate::multicore::TheBestReduce;

use self::{
    binary_sumcheck::BinaryProof,
    bit_sumcheck::BitChunks,
    gf_exp::{GfExpError, GfExpProof},
    gf_rows::{GfRowsError, GfRowsProof},
    keccak::{KeccakGkrError, KeccakProof},
    sumcheck::{
        absorb, arity, check_work, combine, eq_table, grind, prove_dot, replay, sample, sample_eq,
        Round,
    },
};

use crate::plonk::bitz::{
    circuit::relation::{linear_value, Packed, Product, Relation, Slot, Value},
    counters::{self, Phase},
    pcs::{
        fp64_opening, integer_folds::digits, masked_pallas_folds, ArithmeticClaim, BinaryMasks,
        Binding, CommittedWitness, MaskedCircuit, Opening, PairedProof, Policy, Root, RowExponents,
        Shape, SparseLift,
    },
    transcript::Blake3Transcript,
    BinaryCircuit, InstanceShape,
};

/// The fewest witness bits for which the claim of the bit gates has no rows
/// (`pcs::LazyRows`). A smaller relation keeps the rows.
///
/// Lazy rows save memory but run each projection two times. A sweep on an
/// Apple M5 Pro (14 December 2026, medians of 5 proofs) chose this value:
///
/// - The hash statement (depth 30, `beep:6-8` and
///   `beep-mask-pallas-compact:6-8`) at 4, 8, 16 and 32 parts (1.4 to 11.4
///   million bits) proves 17 to 30 percent faster with rows, at 1 and 6
///   threads, and its peak moves by less than 3 percent.
/// - A recursion step (19.9 million bits) keeps a 10 to 15 MiB smaller peak
///   with lazy rows, at the same time within noise.
///
/// `2^24` bits lies between the two sizes. A smaller relation with few AND
/// gates also takes lazy rows (`LAZY_ROWS_BITS_PER_AND`).
/// `HALO2_BITZ_LAZY_ROWS=0` or `=1` overrides the choice.
const LAZY_ROWS_MIN_BITS: usize = 1 << 24;

/// A relation with at least this many witness bits for each AND gate takes
/// lazy rows at each size: its projections are short, so the second run
/// costs little, and the rows would only add memory.
///
/// A sweep on an Apple M5 Pro (14 December 2026, medians of 5 proofs, 1 and
/// 6 threads) chose this value:
///
/// - The hash statement with BLAKE3 as gates has about 1.07 bits for each
///   AND gate. It keeps the rows (17 to 30 percent faster).
/// - The hash statement with SHA3 by the Keccak GKR has about 8.8 bits for
///   each AND gate. Its time and peak do not move either way (within 2
///   percent).
/// - A relation of 2.1 million bits with 4,160 AND gates (512 bits for each)
///   proves in the same time with lazy rows (434 against 446 ms on 1 thread,
///   219 against 219 to 225 ms on 6 threads), with a peak of 162 MiB
///   against 177 MiB with rows.
const LAZY_ROWS_BITS_PER_AND: usize = 4;

/// A compiled circuit relation and opening profile.
pub struct Key {
    relation: Relation,
    advice_selection: AdviceSelection,
    domain: &'static [u8],
    factored: Option<factored_sumcheck::Layout>,
    // The fp64 proof uses its own layout for the limb weights.
    chunks: Option<BitChunks>,
    digest: [u8; 32],
    shape: Shape,
    beep: Policy,
    // Conversion to fp64 can change the opening grid and BEEP message length.
    requested_final_log: usize,
    binary_masks: Option<BinaryMasks>,
    /// EXPERIMENT (sparse lift): set when the lift skips the unread blocks.
    sparse: Option<SparseLift>,
}

/// Parameters for the witness commitment and its opening.
#[derive(Clone, Copy, Debug)]
pub struct OpeningProfile<'a> {
    /// Opening profile, such as `beep:6` for initial inverse rate 64.
    /// The `beep-mask:` prefix enables opening-only masking.
    /// `beep-mask-binary:` also masks the binary opening's reduction.
    /// `beep-mask-gkr:` also masks the GKR product checks and binary gate proof.
    ///
    /// `beep-mask-folds:` also masks the exact integer-fold sums.
    /// `beep-mask-pallas-bits:` also masks the Pallas bit sumcheck and its
    /// witness evaluation. `beep-mask-pallas:` adds masking to the Pallas
    /// gate and lookup reductions. `beep-mask-pallas-compact:` uses the
    /// lane-aware mask for the BEEP commitment.
    /// Compact profiles can append `~p-q` to use Johnson slacks `2^-p`
    /// and `2^-q` with the finite list and distinct-query bounds.
    /// EXPERIMENT (query bounds): with the switch `third=<f>/<r>~<s>` the
    /// third level has the slack `2^-s` and the same bounds.
    pub ladder: &'a str,
    /// Base-two logarithm of the witness grid's row count.
    pub row_log: Option<usize>,
    /// Number of variables folded in BEEP’s second round.
    pub recursive_k: usize,
    /// Proof-of-work bits before the opening queries.
    pub query_grinding: usize,
    /// Base-two logarithm of the final table length, or zero for automatic BEEP sizing.
    pub final_log: usize,
}

/// The circuit checks and packed-witness opening for one proof.
pub struct Proof {
    root: Root,
    witness_binding: Binding,
    batch_nonce: u64,
    pallas: PallasProof,
    bits: Vec<Round>,
    evaluation: Option<Fp>,
    binary: Option<BinaryProof>,
    /// EXPERIMENT (GF rows): present when the circuit has product rows.
    gf_rows: Option<GfRowsProof>,
    /// EXPERIMENT (Keccak GKR): present when the circuit has permutations.
    keccak: Option<KeccakProof>,
    /// EXPERIMENT (exponent rows): present when the circuit has exponent rows.
    gf_exps: Option<GfExpProof>,
    opening: PairedProof,
    /// EXPERIMENT (deferred claims): the bytes hold the claimed constant of
    /// the binary gate projection.
    deferred: bool,
    /// EXPERIMENT (deferred claims): the claimed values of the Pallas
    /// matrix work, with the switch `deferp`.
    pallas_values: Option<deferred::PallasValues>,
}

enum PallasProof {
    Clear(ClearPallasProof),
    Masked(Vec<u8>),
}

struct ClearPallasProof {
    linear: Fp,
    products: ProductProof,
    lookups: Vec<indexed_lookup::Proof>,
    combine_nonce: u64,
}

enum ProductProof {
    Quadratic { rounds: Vec<Round>, values: [Fp; 2] },
    Factored(factored_sumcheck::Proof),
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Key")
            .field("digest", &self.digest)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Proof {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Proof")
            .field("root", &self.root.0)
            .finish_non_exhaustive()
    }
}

impl Key {
    /// Compile a circuit from native static synthesis.
    pub fn from_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_circuit(k, circuit, domain, None, profile)
    }

    /// Compile a circuit with declared public-input lengths and value bounds.
    pub fn from_circuit_with_shape<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: InstanceShape,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_circuit(k, circuit, domain, Some(instance_shape), profile)
    }

    /// Compile a circuit and binary gates that share one committed witness.
    pub fn from_circuit_with_binary<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_binary_circuit(k, circuit, domain, instance_shape, binary, false, profile)
    }

    /// Compile a shared witness, eliminating eligible linear advice definitions.
    ///
    /// Private full-width cells that can be reconstructed by a linear equation
    /// can be substituted into other gates. Lookups, public cells, and binary
    /// bindings retain their original cells. Both parties must use the same
    /// compilation mode because this changes the relation and its digest.
    pub fn from_circuit_with_linear_advice_elimination<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_binary_circuit(k, circuit, domain, instance_shape, binary, true, profile)
    }

    /// EXPERIMENT (in-place cells): compile a shared witness where a bound
    /// cell reads its bound bits in place.
    ///
    /// A cell that is bound to binary bits of its own width has no slot in
    /// the Pallas region. Its one slot is the view on the bound bits. The
    /// accepted pairs of bits and cell values do not change. Both parties
    /// must use the same compilation mode because this changes the
    /// relation and its digest.
    pub fn from_circuit_with_cells_in_place<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile_with_bindings(
            &data,
            instance_shape,
            binary,
            eliminate_linear_advice,
            true,
        )?;
        Self::from_relation(relation, domain, profile, None)
    }

    /// EXPERIMENT (in-place cells): the number of bound cells that read
    /// their bits in place. `None` when the key does not use this mode.
    pub fn cells_in_place(&self) -> Option<usize> {
        self.relation.in_place
    }

    fn compile_binary_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        // EXPERIMENT (in-place cells), for measurements only: the variable
        // `HALO2_BITZ_CELLS_IN_PLACE` turns on the mode of
        // `from_circuit_with_cells_in_place` for a statement that does not
        // call that function.
        let in_place = std::env::var_os("HALO2_BITZ_CELLS_IN_PLACE").is_some();
        let relation = Relation::compile_with_bindings(
            &data,
            instance_shape,
            binary,
            eliminate_linear_advice,
            in_place,
        )?;
        Self::from_relation(relation, domain, profile, None)
    }

    fn compile_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile(&data, instance_shape)?;
        Self::from_relation(relation, domain, profile, None)
    }

    /// Return the digest of the compiled circuit relation, including the
    /// accepted public input lengths and any declared value bounds.
    pub fn circuit_digest(&self) -> [u8; 32] {
        self.digest
    }

    /// Check the shape and encoding of the public inputs for this circuit.
    pub fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        self.relation.accepts_instance(instance)
    }

    pub(super) fn from_relation(
        relation: Relation,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
        fp64: Option<fp64_opening::Layout>,
    ) -> Result<Self, String> {
        let (shape, beep, binary_masks, sparse) = Self::opening_profile(&relation, profile, fp64)?;
        Self::check_final_log(profile.final_log, &beep)?;
        // EXPERIMENT (GF rows): the key digest and the gate claim need a
        // binary witness. EXPERIMENT (masked last proof): a profile that
        // masks the bit gates has masked product rows (`gf_rows/masked.rs`).
        // They do not read a relation with separated binary columns.
        if !relation.binary.gf_rows.is_empty() {
            if relation.binary.bits == 0 {
                return Err(GfRowsError::NoWords.to_string());
            }
            if relation.separated_binary.is_some()
                && binary_masks.is_some_and(BinaryMasks::masks_circuit)
            {
                return Err(GfRowsError::MaskedProfile.to_string());
            }
        }
        // EXPERIMENT (exponent rows), EXPERIMENT (masked last proof): the
        // same rule for the masked exponent rows (`gf_exp/masked.rs`).
        if !relation.binary.gf_exps.is_empty()
            && relation.separated_binary.is_some()
            && binary_masks.is_some_and(BinaryMasks::masks_circuit)
        {
            return Err(GfExpError::MaskedProfile.to_string());
        }
        // EXPERIMENT (Keccak GKR), EXPERIMENT (masked last proof): the
        // same two rules for the permutations (`keccak/masked.rs`).
        if !relation.binary.keccak.is_empty() {
            if relation.separated_binary.is_some()
                && binary_masks.is_some_and(BinaryMasks::masks_circuit)
            {
                return Err(KeccakGkrError::MaskedProfile.to_string());
            }
            if relation.binary.bits == 0 {
                return Err(KeccakGkrError::NoSlots.to_string());
            }
        }
        let digest = relation_digest(&relation);
        let factored = relation
            .factored
            .then(|| factored_sumcheck::Layout::new(&relation));
        // EXPERIMENT (sparse lift): the bit sumcheck follows the block list.
        let chunks = fp64
            .is_none()
            .then(|| Self::bit_layout(&relation, shape, sparse.as_ref()));
        let advice_selection =
            AdviceSelection::new(relation.rows, relation.advice_len, relation.advice_cells());
        if std::env::var_os("HALO2_FULL_BITZ_CENSUS").is_some() {
            // EXPERIMENT (in-place cells): the bindings of this compile mode.
            if let Some(cells) = relation.in_place {
                println!(
                    "cells in place cells={cells} bindings={} bound_bits={}",
                    relation.binary.bindings.len(),
                    relation
                        .binary
                        .bindings
                        .iter()
                        .map(|binding| binding.bits)
                        .sum::<usize>(),
                );
            }
            println!(
                "native relation equations={} linear_terms={} products={} slots={} packed_bits={} padded_bits={}",
                relation.equations.len(),
                relation
                    .equations
                    .iter()
                    .map(|e| e.linear.len())
                    .sum::<usize>(),
                relation.products.len(),
                relation.slots.len(),
                relation.bits,
                1usize << shape.log_bits(),
            );
            if let Some(layout) = &factored {
                println!(
                    "Pallas factored sumcheck degree={} rounds={} terminal_values={}",
                    layout.degree, layout.rounds, layout.terminals,
                );
            }
        }
        Ok(Self {
            relation,
            advice_selection,
            domain,
            factored,
            chunks,
            digest,
            shape,
            beep,
            requested_final_log: profile.final_log,
            binary_masks,
            sparse,
        })
    }

    /// EXPERIMENT (sparse lift): build the bit sumcheck on the blocks that
    /// the Pallas side reads. Without a block list, use the full grid.
    fn bit_layout(relation: &Relation, shape: Shape, sparse: Option<&SparseLift>) -> BitChunks {
        let Some(lift) = sparse else {
            return BitChunks::new(&relation.slots, relation.bits, shape.log_bits());
        };
        let slots: Vec<_> = relation
            .slots
            .iter()
            .map(|slot| {
                // An empty slot reads no bit. Its position has no effect.
                if slot.width == 0 {
                    return Slot { bit: 0, width: 0 };
                }
                let bit = lift
                    .compact_bit(slot.bit)
                    .expect("the block list has each block that a slot reads");
                // The blocks of one slot are adjacent in the compact vector.
                // Thus the slot keeps its bit order and has no gap.
                let last = slot.width - 1;
                assert_eq!(lift.compact_bit(slot.bit + last), Some(bit + last));
                Slot {
                    bit,
                    width: slot.width,
                }
            })
            .collect();
        println!(
            "sparse lift block_log={} blocks={} lift_bits={} grid_bits={}",
            lift.shape().log_rows(),
            lift.blocks(),
            1usize << lift.shape().log_bits(),
            1usize << shape.log_bits(),
        );
        let bits = lift.blocks() << lift.shape().log_rows();
        BitChunks::new(&slots, bits, Self::compact_log(lift.shape()))
    }

    /// The bit sumcheck needs at least one whole chunk of bits.
    fn compact_log(lift: Shape) -> usize {
        lift.log_bits().max(bit_sumcheck::CHUNK_LOG)
    }

    /// Number of variables of the Pallas bit sumcheck.
    fn bit_log(&self) -> usize {
        self.sparse.as_ref().map_or(self.shape.log_bits(), |lift| {
            Self::compact_log(lift.shape())
        })
    }

    /// EXPERIMENT (sparse lift): the fp64 key has its own bit sumcheck and
    /// its own reduction. It takes a key without the sparse lift, so that
    /// its transcripts are the upstream ones. The caller drops the Pallas
    /// bit layout of this key.
    pub(super) fn without_sparse_lift(mut self) -> Self {
        self.sparse = None;
        self
    }

    /// Select a new opening profile for the compiled relation.
    pub fn select_opening_profile(&mut self, profile: OpeningProfile<'_>) -> Result<(), String> {
        let (shape, beep, binary_masks, sparse) =
            Self::opening_profile(&self.relation, profile, None)?;
        Self::check_final_log(profile.final_log, &beep)?;
        self.chunks = Some(Self::bit_layout(&self.relation, shape, sparse.as_ref()));
        self.sparse = sparse;
        self.shape = shape;
        self.beep = beep;
        self.requested_final_log = profile.final_log;
        self.binary_masks = binary_masks;
        Ok(())
    }

    fn check_final_log(requested: usize, policy: &Policy) -> Result<(), &'static str> {
        if requested != 0 && policy.final_log() != requested {
            return Err("invalid BEEP final message length");
        }
        Ok(())
    }

    fn witness_shape(bits: usize, profile: OpeningProfile<'_>) -> Result<Shape, &'static str> {
        let log = arity(bits).max(20);
        let log_rows = profile
            .row_log
            .unwrap_or_else(|| (log.div_ceil(2).max(16) + 2).min(log - 1));
        let log_columns = log
            .checked_sub(log_rows)
            .ok_or("row log exceeds witness arity")?;
        Shape::new(log_rows, log_columns).ok_or("invalid BitZ witness shape")
    }

    fn opening_profile(
        relation: &Relation,
        profile: OpeningProfile<'_>,
        fp64: Option<fp64_opening::Layout>,
    ) -> Result<(Shape, Policy, Option<BinaryMasks>, Option<SparseLift>), String> {
        // EXPERIMENT (verifier prep): the ladder can end with switches.
        let (ladder, prep) =
            Policy::split_ladder(profile.ladder).map_err(|error| error.to_string())?;
        let profile = OpeningProfile { ladder, ..profile };
        let compact_rates = profile.ladder.strip_prefix("beep-mask-pallas-compact:");
        let witness_bits = relation.bits;
        // The fp64 bridge already sized its pads and may have widened the grid.
        // Only the arithmetic prefix needs the bridge's private column sums.
        // EXPERIMENT (sparse lift): an fp64 key has its own bit sumcheck and
        // its own reduction. It does not use the sparse lift.
        let (shape, private, sparse) = if let Some(opening) = fp64 {
            if compact_rates.is_none() {
                return Err("fp64 requires the compact masked BEEP schedule".into());
            }
            (opening.shape, None, None)
        } else {
            let shape = Self::witness_shape(witness_bits, profile)?;
            let pallas_arithmetic = (compact_rates.is_some()
                || profile.ladder.starts_with("beep-mask-pallas:"))
            .then(|| masked_pallas::Layout::new(relation));
            let pallas_bits =
                pallas_arithmetic.is_some() || profile.ladder.starts_with("beep-mask-pallas-bits:");
            let private_folds = pallas_bits || profile.ladder.starts_with("beep-mask-folds:");
            // The pads of the private folds follow the grid of the lift.
            let private_layout = |lift: Shape, bit_rounds: usize| {
                masked_pallas_folds::Layout::new(
                    shape,
                    lift,
                    bit_rounds,
                    witness_bits,
                    pallas_bits,
                    pallas_arithmetic,
                )
            };
            // EXPERIMENT (sparse lift): the lift skips the blocks that no Pallas
            // word reads. The environment variable `HALO2_BITZ_DENSE_LIFT` keeps
            // the full grid. With private folds, the lift grid must keep the
            // joined product trees, unless `HALO2_BITZ_SPARSE_SEPARATE` is set.
            // A relation with separated binary columns does not use the sparse
            // lift: its Pallas words are a prefix, and the Akita reduction opens
            // this prefix with its own rule (`pcs::akita`).
            let dense = std::env::var_os("HALO2_BITZ_DENSE_LIFT").is_some()
                || relation.separated_binary.is_some();
            let separate = std::env::var_os("HALO2_BITZ_SPARSE_SEPARATE").is_some();
            let sparse = (!dense)
                .then(|| {
                    SparseLift::with_block_log(
                        shape,
                        relation.slots.iter().map(|s| (s.bit, s.width)),
                        |lift| {
                            !private_folds
                                || private_layout(lift, Self::compact_log(lift))
                                    .is_some_and(|layout| separate || layout.joins_trees(lift))
                        },
                        // EXPERIMENT (deferred claims): the switch `lift<b>`.
                        Policy::lift_rows(prep),
                    )
                })
                .flatten();
            let private = if private_folds {
                let lift = sparse.as_ref().map_or(shape, SparseLift::shape);
                let bit_rounds = sparse
                    .as_ref()
                    .map_or(shape.log_bits(), |_| Self::compact_log(lift));
                let layout =
                    private_layout(lift, bit_rounds).ok_or("invalid padded BitZ opening shape")?;
                // EXPERIMENT (published proof size): the switch `livesums`.
                Some(match &sparse {
                    Some(sparse) if Policy::live_sums(prep) => {
                        layout.with_live_columns(sparse.blocks())
                    }
                    _ => layout,
                })
            } else {
                None
            };
            (shape, private, sparse)
        };
        // EXPERIMENT (sparse lift): the grid of the lift. Without a block
        // list, it is the witness grid.
        let lift = sparse.as_ref().map_or(shape, SparseLift::shape);
        let (rates, active_words, binary_masks) = if let Some(rates) = compact_rates
            .or_else(|| profile.ladder.strip_prefix("beep-mask-pallas:"))
            .or_else(|| profile.ladder.strip_prefix("beep-mask-pallas-bits:"))
            .or_else(|| profile.ladder.strip_prefix("beep-mask-folds:"))
            .or_else(|| profile.ladder.strip_prefix("beep-mask-gkr:"))
        {
            let circuit_arity =
                (relation.binary.bits != 0).then(|| arity(relation.binary.products.len()));
            let mut layout = BinaryMasks::new(witness_bits, shape, true, circuit_arity);
            if let Some(opening) = fp64 {
                layout = layout.with_fp64(opening);
            } else if let Some(private) = private {
                layout = layout.with_private_folds(private, lift);
            } else if sparse.is_some() {
                layout = layout.with_lift_shape(lift);
            }
            // EXPERIMENT (masked last proof): the masks of our blocks.
            // An fp64 key takes no block and no batch of pads: its mask
            // layout is the one of the bridge, as `Fp64Key::from_hinoki`
            // builds it.
            let layout = if fp64.is_some() {
                layout
            } else {
                let layout = layout.with_blocks(&relation.binary);
                // EXPERIMENT (published proof size): the switch `padbatch`.
                if Policy::batched_pads(prep) {
                    layout.with_batched_pads()
                } else {
                    layout
                }
            };
            (rates, Some(layout.committed_words()), Some(layout))
        } else if let Some(rates) = profile.ladder.strip_prefix("beep-mask-binary:") {
            let layout = BinaryMasks::new(witness_bits, shape, false, None);
            (rates, Some(layout.committed_words()), Some(layout))
        } else if let Some(rates) = profile.ladder.strip_prefix("beep-mask:") {
            (rates, Some(witness_bits.div_ceil(128)), None)
        } else {
            (
                profile
                    .ladder
                    .strip_prefix("beep:")
                    .ok_or("expected a BEEP profile")?,
                None,
                None,
            )
        };
        let (rates, slack_logs) = match rates.split_once('~') {
            Some((rates, logs)) if compact_rates.is_some() => {
                let (first, second) = logs.split_once('-').ok_or("expected two Johnson slacks")?;
                (
                    rates,
                    Some([
                        first.parse().map_err(debug_error)?,
                        second.parse().map_err(debug_error)?,
                    ]),
                )
            }
            Some(_) => return Err("explicit Johnson slack requires compact BEEP masking".into()),
            None => (rates, None),
        };
        // EXPERIMENT (query bounds): the form `~p-q` has one slack for
        // each level. A third level gives its slack in its switch.
        prep.check_slack_form(slack_logs.is_some())
            .map_err(|error| error.to_string())?;
        let (first, second) = rates
            .split_once('-')
            .map_or((rates, None), |(first, second)| (first, Some(second)));
        let first: usize = first.parse().map_err(debug_error)?;
        let second = match second {
            Some(second) => second.parse().map_err(debug_error)?,
            None => first.checked_add(1).ok_or("invalid BEEP parameters")?,
        };
        let packed_log = private
            .map_or(shape, masked_pallas_folds::Layout::opening_shape)
            .log_packed_len();
        let second_fold_log = profile.recursive_k;
        let rates = [first, second];
        // EXPERIMENT (published proof size): the switch `qwork<b>`.
        let query_grinding = Policy::query_work(prep).unwrap_or(profile.query_grinding);
        let policy = if compact_rates.is_some() {
            Policy::compact_request(
                packed_log,
                rates,
                query_grinding,
                second_fold_log,
                active_words.ok_or("missing compact mask layout")?,
                slack_logs,
            )
        } else {
            Policy::request(
                packed_log,
                rates,
                query_grinding,
                second_fold_log,
                active_words,
            )
        }
        .build(prep)
        .ok_or("invalid BEEP parameters")?;
        // Only the masked binary sumcheck applies the separated addresses and
        // checks the cell bindings as bit equalities in the opening.
        if relation.separated_binary.is_some()
            && !binary_masks.is_some_and(BinaryMasks::masks_circuit)
        {
            return Err("separated binary layout requires a masked binary circuit".into());
        }
        Ok((shape, policy, binary_masks, sparse))
    }

    fn masks_pallas_bits(&self) -> bool {
        self.binary_masks
            .and_then(BinaryMasks::private_folds)
            .is_some_and(masked_pallas_folds::Layout::masks_pallas_bits)
    }

    fn masks_pallas_arithmetic(&self) -> Option<masked_pallas::Layout> {
        self.binary_masks
            .and_then(BinaryMasks::private_folds)
            .and_then(masked_pallas_folds::Layout::pallas_arithmetic)
    }

    fn ordinary_binary_proof(&self) -> bool {
        self.relation.binary.bits != 0 && !self.binary_masks.is_some_and(BinaryMasks::masks_circuit)
    }

    /// EXPERIMENT (masked last proof): the profile masks the bit gates.
    /// Then the opening holds the masked form of each block that follows
    /// the gates, and the proof holds no clear form.
    fn masks_gates(&self) -> bool {
        self.binary_masks.is_some_and(BinaryMasks::masks_circuit)
    }

    /// EXPERIMENT (GF rows): the proof holds a product-row sumcheck.
    fn has_gf_rows(&self) -> bool {
        !self.relation.binary.gf_rows.is_empty() && !self.masks_gates()
    }

    /// EXPERIMENT (exponent rows): the proof holds a GKR of exponent rows.
    fn has_gf_exps(&self) -> bool {
        !self.relation.binary.gf_exps.is_empty() && !self.masks_gates()
    }

    /// EXPERIMENT (Keccak GKR): the proof holds a GKR for the permutations.
    fn has_keccak(&self) -> bool {
        !self.relation.binary.keccak.is_empty() && !self.masks_gates()
    }

    fn masked_circuit<'a>(
        &'a self,
        operands: Option<&'a [[bool; 2]]>,
        witness: Option<&'a Packed>,
    ) -> Option<MaskedCircuit<'a>> {
        self.binary_masks
            .is_some_and(BinaryMasks::masks_circuit)
            .then_some(MaskedCircuit {
                relation: &self.relation.binary,
                start: self.relation.binary_start,
                separated: self.relation.separated_binary.as_ref(),
                operands,
                witness,
            })
    }

    /// Synthesize and prove a circuit with the layout used to construct this key.
    pub fn prove_circuit<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<Proof, String> {
        self.prove_circuit_with_binary(circuit, instance, &[])
    }

    /// Prove the circuit and binary gates against one committed witness.
    pub fn prove_circuit_with_binary<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<Proof, String> {
        self.prove_inner(self.circuit_advice(circuit, instance)?, instance, inputs)
    }

    fn circuit_advice<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<Vec<Fp>, String> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance or advice shape".into());
        }
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let advice = synthesize_selected_advice(
            self.relation.rows.trailing_zeros(),
            circuit,
            instance,
            config,
            cs.constants,
            cs.num_advice_columns,
            self.relation.usable_rows_end,
            &self.advice_selection,
        )
        .map_err(|err| err.to_string())?;
        let [advice] = evaluate_columns_vartime(vec![advice])
            .try_into()
            .expect("one column of selected advice");
        Ok(advice)
    }

    fn prove_inner(
        &self,
        advice: Vec<Fp>,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<Proof, String> {
        stage("start");
        let (mut witness, values, binary_operands) =
            self.relation
                .witness_from_advice(instance, inputs, |cell| {
                    advice[self
                        .advice_selection
                        .rank(cell)
                        .expect("compiled advice read")]
                })?;
        drop(advice);
        stage("witness");
        if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
            // EXPERIMENT: the number of one bits of the witness.
            let ones: u64 = witness
                .words
                .iter()
                .map(|w| u64::from(w.count_ones()))
                .sum();
            eprintln!("full_bitz witness ones={ones} bits={}", self.relation.bits);
        }
        witness.words.resize((1 << self.shape.log_bits()) / 64, 0);
        // EXPERIMENT (sparse lift): the bit sumcheck and the lift read this copy.
        let compact = self
            .sparse
            .as_ref()
            .map(|lift| lift.compact(&witness, self.bit_log()));
        // A test can commit to a changed witness and open it. The Pallas
        // reductions and the bit sumcheck still use the correct witness.
        #[cfg(test)]
        let changed = tests::changed_witness(&witness);
        #[cfg(not(test))]
        let changed: Option<Packed> = None;
        let changed_compact = self
            .sparse
            .as_ref()
            .zip(changed.as_ref())
            .map(|(lift, changed)| lift.compact(changed, self.bit_log()));
        let opened = changed.as_ref().unwrap_or(&witness);
        let padded = match self.binary_masks.and_then(BinaryMasks::private_folds) {
            Some(layout) => Some(
                layout
                    .pad(opened)
                    .ok_or("could not pad the integer folds")?,
            ),
            None => None,
        };
        let opening_witness = padded.as_ref().map(|p| &p.witness);
        let commitment = CommittedWitness::new(
            &self.beep,
            opening_witness.unwrap_or(opened),
            self.binary_masks,
        )
        .ok_or("BEEP randomness unavailable")?;
        let root = commitment.root();
        let witness_binding = commitment.binding(&self.beep);
        stage("commit");
        let mut transcript = self.transcript(instance, root, &witness_binding);
        let batch_nonce = grind(&mut transcript);
        let mut batch = self.batch(instance, &mut transcript);
        let (pallas, initial, claim, initial_masks) = if let Some(layout) =
            self.masks_pallas_arithmetic()
        {
            let pads = padded
                .as_ref()
                .ok_or("missing Pallas masks")?
                .arithmetic_masks();
            let (bytes, claim) = masked_pallas::prove(
                layout,
                &self.relation,
                &values,
                &mut batch,
                pads,
                &mut transcript,
            )
            .ok_or("masked Pallas reduction failed")?;
            let clear = claim.evaluate(pads);
            (
                PallasProof::Masked(bytes),
                claim.announced,
                clear,
                claim.weights,
            )
        } else {
            let (proof, claim) = self.prove_clear_pallas(&values, &mut batch, &mut transcript)?;
            (PallasProof::Clear(proof), claim, claim, Vec::new())
        };
        drop(values);
        stage("pallas reduction");
        let chunks = self.chunks.as_ref().ok_or("missing Pallas bit layout")?;
        let bit_weights = chunks.word_weights(&batch.words);
        // EXPERIMENT (deferred claims): the values that the core will read.
        let mut pallas_values = self.pallas_values(instance, &batch);
        drop(batch);
        let bit_masks = padded.as_ref().map_or(&[][..], |p| p.bit_masks());
        let (bits, point, [weight, evaluation]) = chunks.prove(
            &bit_weights,
            compact.as_ref().unwrap_or(&witness),
            claim,
            &mut transcript,
            bit_masks,
        )?;
        drop(bit_weights);
        stage("bit sumcheck");
        let (value, scale, pallas_masks, evaluation) = if self.masks_pallas_bits() {
            let (value, mut masks) = bit_sumcheck::masked_claim(&bits, &point, initial);
            append_initial_masks(&point, initial_masks, &mut masks);
            (value, weight, masks, None)
        } else {
            if let Some(values) = &mut pallas_values {
                values.send(weight, &mut transcript);
            }
            absorb(&mut transcript, evaluation);
            (evaluation, Fp::ONE, Vec::new(), Some(evaluation))
        };
        let mut binary_operands = Some(binary_operands);
        // EXPERIMENT (prover memory): for a large relation, or for one with
        // few AND gates, the claim of the bit gates has no rows of 16 bytes
        // for each witness bit (`pcs::LazyRows`). The prover runs each
        // projection two times. The second run is short (`pcs::LowRows`).
        // The proof bytes are the same. A masked profile takes this path
        // too: the lazy rows give the same clear part of each message of the
        // ring switch, and each message adds the same mask one time. `LAZY_ROWS_MIN_BITS` and
        // `LAZY_ROWS_BITS_PER_AND` give the rule, and `HALO2_BITZ_LAZY_ROWS=0`
        // or `=1` overrides it.
        let lazy_rows = match std::env::var_os("HALO2_BITZ_LAZY_ROWS") {
            Some(value) => value != "0",
            // Tests take lazy rows at each size, so that their small circuits
            // cover that path. `tests::KEEP_ROWS` selects the rows.
            None => {
                let bits = self.relation.bits;
                let and_gates = self.relation.binary.products.len();
                cfg!(test)
                    || bits >= LAZY_ROWS_MIN_BITS
                    || and_gates.saturating_mul(LAZY_ROWS_BITS_PER_AND) <= bits
            }
        };
        #[cfg(test)]
        let lazy_rows = lazy_rows && !tests::KEEP_ROWS.get();
        let lazy_rows = lazy_rows && self.relation.separated_binary.is_none();
        // The ring switch reads the witness of the opening grid.
        let lazy_witness = lazy_rows.then_some(opening_witness.unwrap_or(opened));
        let (binary, binary_claim) = if self.ordinary_binary_proof() {
            let (proof, claim) = BinaryProof::prove(
                &self.relation.binary,
                self.relation.binary_start,
                binary_operands.take().expect("binary witness operands"),
                &self.shape,
                lazy_witness,
                &mut transcript,
            )?;
            stage("binary sumcheck");
            (Some(proof), Some(claim))
        } else {
            (None, None)
        };
        // EXPERIMENT (masked last proof): the opening holds the masked
        // blocks. It has no typed error, so check the witness here.
        if self.masks_gates() && !self.relation.binary.gf_rows.is_empty() {
            gf_rows::masked::check(&self.relation.binary, self.relation.binary_start, &witness)
                .map_err(|error| error.to_string())?;
        }
        if self.masks_gates() && !self.relation.binary.gf_exps.is_empty() {
            gf_exp::masked::check(&self.relation.binary, self.relation.binary_start, &witness)
                .map_err(|error| error.to_string())?;
        }
        if self.masks_gates() && !self.relation.binary.keccak.is_empty() {
            keccak::masked::check(&self.relation.binary, self.relation.binary_start, &witness)
                .map_err(|error| error.to_string())?;
        }
        // EXPERIMENT (GF rows): the product rows add their linear claim to
        // the claim of the bit gates. The prover reads the correct witness.
        let (gf_rows, binary_claim) = match (self.has_gf_rows(), binary_claim) {
            (false, claim) => (None, claim),
            (true, None) => return Err(GfRowsError::MaskedProfile.to_string()),
            (true, Some(mut claim)) => {
                let proof = GfRowsProof::prove(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &witness,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )
                .map_err(|error| error.to_string())?;
                stage("gf rows sumcheck");
                (Some(proof), Some(claim))
            }
        };
        // EXPERIMENT (exponent rows): the exponent rows add their linear
        // claim in the same way.
        let (gf_exps, binary_claim) = match (self.has_gf_exps(), binary_claim) {
            (false, claim) => (None, claim),
            (true, None) => return Err(GfExpError::MaskedProfile.to_string()),
            (true, Some(mut claim)) => {
                let proof = GfExpProof::prove(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &witness,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )
                .map_err(|error| error.to_string())?;
                stage("gf exponent rows gkr");
                (Some(proof), Some(claim))
            }
        };
        // EXPERIMENT (Keccak GKR): the permutations add two linear claims,
        // on their output bits and on their input bits, to the same claim.
        let (keccak, binary_claim) = match (self.has_keccak(), binary_claim) {
            (false, claim) => (None, claim),
            (true, None) => return Err(KeccakGkrError::MaskedProfile.to_string()),
            (true, Some(mut claim)) => {
                let proof = KeccakProof::prove(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &witness,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )
                .map_err(|error| error.to_string())?;
                stage("keccak gkr");
                (Some(proof), Some(claim))
            }
        };
        let (weights, columns, context) = self.opening(&point, scale, &mut transcript);
        let arithmetic = ArithmeticClaim {
            rows: &weights,
            columns: &columns,
            value,
            pallas_masks: &pallas_masks,
        };
        let opening = Opening {
            shape: self.shape,
            policy: &self.beep,
            root,
            binding: &witness_binding,
            context,
            compact_work: self.relation.compact_opening_work(),
            binary_masks: self.binary_masks,
            binary_circuit: self.masked_circuit(binary_operands.as_deref(), Some(&witness)),
            sparse: self.sparse.as_ref(),
            lazy_circuit: Some((&self.relation.binary, self.relation.binary_start)),
            lazy_witness,
        }
        .prove(
            &arithmetic,
            binary_claim,
            opened,
            opening_witness,
            changed_compact.as_ref().or(compact.as_ref()),
            &commitment,
        )
        .ok_or("BitZ witness opening failed")?;
        stage("opening");
        // EXPERIMENT (hash roles): the native hash work of this proof.
        crate::plonk::bitz::sha3::meter::report();
        Ok(Proof {
            root,
            witness_binding,
            batch_nonce,
            pallas,
            bits,
            evaluation,
            binary,
            gf_rows,
            gf_exps,
            keccak,
            opening,
            deferred: self.defers(),
            pallas_values,
        })
    }

    /// Verify a proof against the circuit's public inputs.
    pub fn verify(&self, instance: &[&[Fp]], proof: &Proof) -> bool {
        counters::start();
        // EXPERIMENT (deferred claims): the core, then settle.
        let accepted = if self.defers() {
            self.core(instance, proof)
                .is_some_and(|claims| self.settle_claims(&claims))
        } else {
            self.verify_inner(instance, proof).is_some()
        };
        counters::finish(accepted);
        accepted
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &Proof) -> Option<()> {
        if !self.accepts_instance(instance)
            || self.ordinary_binary_proof() != proof.binary.is_some()
            || self.has_gf_rows() != proof.gf_rows.is_some()
            || self.has_keccak() != proof.keccak.is_some()
            || self.has_gf_exps() != proof.gf_exps.is_some()
        {
            return None;
        }
        let mut transcript = self.transcript(instance, proof.root, &proof.witness_binding);
        check_work(&mut transcript, proof.batch_nonce)?;
        let mut batch = self.batch(instance, &mut transcript);
        counters::phase(Phase::PallasGates);
        let (initial, initial_masks) = match (self.masks_pallas_arithmetic(), &proof.pallas) {
            (Some(layout), PallasProof::Masked(bytes)) => {
                let claim = masked_pallas::verify(
                    layout,
                    &self.relation,
                    &mut batch,
                    bytes,
                    &mut transcript,
                )?;
                (claim.announced, claim.weights)
            }
            (None, PallasProof::Clear(clear)) => (
                self.verify_clear_pallas(clear, &mut batch, &mut transcript)?,
                Vec::new(),
            ),
            _ => return None,
        };
        counters::phase(Phase::PallasBits);
        let (claim, point) = replay(&proof.bits, self.bit_log(), initial, &mut transcript)?;
        let chunks = self.chunks.as_ref()?;
        let weights = chunks.word_weights(&batch.words);
        let weight = chunks.evaluate(&weights, &point);
        let (value, scale, pallas_masks) = match (self.masks_pallas_bits(), proof.evaluation) {
            (true, None) => {
                let (_, mut masks) = bit_sumcheck::masked_claim(&proof.bits, &point, initial);
                append_initial_masks(&point, initial_masks, &mut masks);
                (claim, weight, masks)
            }
            (false, Some(evaluation)) if weight * evaluation == claim => {
                absorb(&mut transcript, evaluation);
                (evaluation, Fp::ONE, Vec::new())
            }
            _ => return None,
        };
        counters::phase(Phase::BinaryGates);
        let binary_claim = match &proof.binary {
            Some(binary) => Some(binary.verify(
                &self.relation.binary,
                self.relation.binary_start,
                &self.shape,
                &mut transcript,
            )?),
            None => None,
        };
        let binary_claim = match (&proof.gf_rows, binary_claim) {
            (None, claim) => claim,
            (Some(_), None) => return None,
            (Some(gf_rows), Some(mut claim)) => {
                counters::phase(Phase::GfRows);
                gf_rows.verify(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )?;
                Some(claim)
            }
        };
        let binary_claim = match (&proof.gf_exps, binary_claim) {
            (None, claim) => claim,
            (Some(_), None) => return None,
            (Some(gf_exps), Some(mut claim)) => {
                counters::phase(Phase::GfExp);
                gf_exps.verify(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )?;
                Some(claim)
            }
        };
        // EXPERIMENT (Keccak GKR): the counters have a phase for this.
        let binary_claim = match (&proof.keccak, binary_claim) {
            (None, claim) => claim,
            (Some(_), None) => return None,
            (Some(keccak), Some(mut claim)) => {
                counters::phase(Phase::Keccak);
                keccak.verify(
                    &self.relation.binary,
                    self.relation.binary_start,
                    &self.shape,
                    &mut claim,
                    &mut transcript,
                )?;
                Some(claim)
            }
        };
        counters::phase(Phase::Lift);
        let (weights, columns, context) = self.opening(&point, scale, &mut transcript);
        let arithmetic = ArithmeticClaim {
            rows: &weights,
            columns: &columns,
            value,
            pallas_masks: &pallas_masks,
        };
        Opening {
            shape: self.shape,
            policy: &self.beep,
            root: proof.root,
            binding: &proof.witness_binding,
            context,
            compact_work: self.relation.compact_opening_work(),
            binary_masks: self.binary_masks,
            binary_circuit: self.masked_circuit(None, None),
            sparse: self.sparse.as_ref(),
            lazy_circuit: None,
            lazy_witness: None,
        }
        .verify(&arithmetic, binary_claim, &proof.opening)
    }

    fn prove_clear_pallas(
        &self,
        values: &[Fp],
        batch: &mut Batch,
        transcript: &mut Blake3Transcript,
    ) -> Result<(ClearPallasProof, Fp), String> {
        let linear = (&batch.words)
            .into_par_iter()
            .zip(values)
            .map(|(&weight, &value)| weight * value)
            .the_best_reduce(|| Fp::ZERO, |a, b| a + b)
            .unwrap_or(Fp::ZERO);
        absorb(transcript, linear);

        let terms = &self.relation.products;
        let initial = Fp::ZERO - batch.constant - linear;
        let (products, product_point) = if let Some(layout) = &self.factored {
            let (proof, point) =
                layout.prove(&self.relation, batch, values, initial, transcript)?;
            (ProductProof::Factored(proof), point)
        } else {
            let mut left = vec![Fp::ZERO; terms.len().max(1)];
            let mut right = vec![Fp::ZERO; terms.len().max(1)];
            left.par_iter_mut()
                .zip(&mut right)
                .zip(terms)
                .for_each(|((a, b), term)| {
                    *a = linear_value(&term.factors.left, values);
                    *b = batch.equations[term.equation]
                        * term.factors.coefficient
                        * linear_value(&term.factors.right, values);
                });
            let (rounds, point, terminal) = prove_dot(left, right, initial, transcript)?;
            for value in terminal {
                absorb(transcript, value);
            }
            (
                ProductProof::Quadratic {
                    rounds,
                    values: terminal,
                },
                point,
            )
        };
        stage("product sumcheck");
        let (lookups, lookup_claims): (Vec<_>, Vec<_>) = self
            .relation
            .lookups
            .iter()
            .map(|lookup| indexed_lookup::Proof::prove(lookup, values, transcript))
            .collect::<Option<Vec<_>>>()
            .ok_or("indexed lookup reduction failed")?
            .into_iter()
            .unzip();
        if !lookups.is_empty() {
            stage("lookup reduction");
        }

        let combine_nonce = grind(transcript);
        let eta = sample(transcript);
        let claim = self
            .project_products(linear, &products, &product_point, eta, batch)
            .ok_or("wrong Pallas sumcheck mode")?;
        let claim = claim
            + indexed_lookup::project(&self.relation.lookups, &lookup_claims, transcript, batch)
                .ok_or("invalid indexed lookup claim")?;
        Ok((
            ClearPallasProof {
                linear,
                products,
                lookups,
                combine_nonce,
            },
            claim,
        ))
    }

    fn verify_clear_pallas(
        &self,
        proof: &ClearPallasProof,
        batch: &mut Batch,
        transcript: &mut Blake3Transcript,
    ) -> Option<Fp> {
        if self.relation.lookups.len() != proof.lookups.len() {
            return None;
        }
        absorb(transcript, proof.linear);
        let initial = Fp::ZERO - batch.constant - proof.linear;
        let product_point = match (&self.factored, &proof.products) {
            (Some(layout), ProductProof::Factored(proof)) => {
                layout.verify(proof, initial, transcript)?
            }
            (None, ProductProof::Quadratic { rounds, values }) => {
                let (claim, point) = replay(
                    rounds,
                    arity(self.relation.products.len()),
                    initial,
                    transcript,
                )?;
                if values[0] * values[1] != claim
                    || (self.relation.products.is_empty() && *values != [Fp::ZERO; 2])
                {
                    return None;
                }
                for &value in values {
                    absorb(transcript, value);
                }
                point
            }
            _ => return None,
        };
        let lookup_claims = self
            .relation
            .lookups
            .iter()
            .zip(&proof.lookups)
            .map(|(lookup, proof)| proof.verify(lookup, transcript))
            .collect::<Option<Vec<_>>>()?;
        check_work(transcript, proof.combine_nonce)?;
        let eta = sample(transcript);
        let initial =
            self.project_products(proof.linear, &proof.products, &product_point, eta, batch)?;
        let initial = initial
            + indexed_lookup::project(&self.relation.lookups, &lookup_claims, transcript, batch)?;
        Some(initial)
    }

    fn project_products(
        &self,
        linear: Fp,
        proof: &ProductProof,
        point: &[Fp],
        eta: Fp,
        batch: &mut Batch,
    ) -> Option<Fp> {
        let terms = &self.relation.products;
        match (&self.factored, proof) {
            (Some(layout), ProductProof::Factored(proof)) => {
                Some(linear + layout.project(proof, &self.relation, point, eta, batch))
            }
            (None, ProductProof::Quadratic { values, .. }) => {
                batch.project(terms, point, eta);
                Some(combine(linear, *values, eta))
            }
            _ => None,
        }
    }

    fn transcript(&self, instance: &[&[Fp]], root: Root, binding: &Binding) -> Blake3Transcript {
        let mut transcript = self.beep.circuit_transcript();
        transcript.absorb_slice(self.domain);
        transcript.absorb_slice(&self.digest);
        transcript.absorb_slice(&(self.shape.log_rows() as u64).to_le_bytes());
        for column in instance {
            transcript.absorb_slice(&(column.len() as u64).to_le_bytes());
            for value in *column {
                transcript.absorb_slice(value.to_repr().as_ref());
            }
        }
        transcript.absorb_slice(&root.0);
        transcript.absorb_slice(&self.beep.frame());
        if self.binary_masks.is_some() {
            transcript.absorb_slice(b"masked binary reduction v1");
        }
        if self
            .binary_masks
            .and_then(BinaryMasks::private_folds)
            .is_some()
        {
            transcript.absorb_slice(b"private integer folds v1");
        }
        if self.masks_pallas_bits() {
            transcript.absorb_slice(b"masked Pallas bit sumcheck v1");
        }
        if self.masks_pallas_arithmetic().is_some() {
            transcript.absorb_slice(b"masked Pallas gate and lookup reductions v1");
        }
        if let Some(lift) = &self.sparse {
            transcript.absorb_slice(b"sparse lift v1");
            transcript.absorb_slice(lift.frame());
        }
        binding.absorb(&mut transcript);
        transcript
    }

    fn batch(&self, instance: &[&[Fp]], transcript: &mut Blake3Transcript) -> Batch {
        let relation = &self.relation;
        let (equations, coordinate_mix) = sample_eq(transcript, arity(relation.equations.len()));
        let mut words = vec![Fp::ZERO; relation.slots.len()];
        let mut constant = Fp::ZERO;
        for (equation, &weight) in relation.equations.iter().zip(&equations) {
            if equation.constant != Fp::ZERO {
                constant += weight * equation.constant;
            }
            for &(slot, coefficient) in &equation.linear {
                if coefficient == Fp::ONE {
                    words[slot as usize] += weight;
                } else if coefficient == -Fp::ONE {
                    words[slot as usize] -= weight;
                } else {
                    words[slot as usize] += weight * coefficient;
                }
            }
        }
        for product in &relation.bit_products {
            words[product.output as usize] -= equations[product.equation];
        }
        for &(equation, cell) in &relation.public {
            constant -= equations[equation] * relation.public_cell(instance, cell);
        }
        Batch {
            equations,
            coordinate_mix,
            words,
            constant,
            lookups: Vec::new(),
        }
    }

    fn opening(
        &self,
        point: &[Fp],
        scale: Fp,
        transcript: &mut Blake3Transcript,
    ) -> (RowExponents, Vec<Fp>, [u8; 32]) {
        // EXPERIMENT (sparse lift): the point is a point of the compact
        // vector. The lift grid holds the first bits of this vector. The
        // other bits are zero. Thus the last coordinates only scale the
        // column weights: a bit of the grid has zero in each of them.
        let lift = self.sparse.as_ref().map_or(self.shape, SparseLift::shape);
        let (r, rest) = point.split_at(lift.log_rows());
        let (c, outside) = rest.split_at(lift.log_bits() - lift.log_rows());
        let rows = eq_table(r);
        let mut columns = eq_table(c);
        if !outside.is_empty() {
            let zero = outside
                .iter()
                .fold(Fp::ONE, |all, &at| all * (Fp::ONE - at));
            columns.iter_mut().for_each(|weight| *weight *= zero);
        }
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let skip_scale = scale == Fp::ONE && self.defers();
        let digits: Vec<_> = (&rows)
            .into_par_iter()
            // EXPERIMENT (deferred claims): the split profile has the scale one.
            .map(|&value| digits(if skip_scale { value } else { value * scale }))
            .collect();
        let weights = std::array::from_fn(|coordinate| {
            digits.iter().map(|digits| digits[coordinate]).collect()
        });
        (weights, columns, context)
    }
}

/// The mask on the initial claim is multiplied by every bit-sumcheck
/// challenge. Move it to the witness side of the final linear equation.
fn append_initial_masks(point: &[Fp], initial: Vec<Fp>, masks: &mut Vec<Fp>) {
    if !initial.is_empty() {
        let scale = -point.iter().copied().product::<Fp>();
        masks.extend(initial.into_iter().map(|weight| weight * scale));
    }
}

struct Batch {
    equations: Vec<Fp>,
    coordinate_mix: Fp,
    words: Vec<Fp>,
    constant: Fp,
    /// EXPERIMENT (deferred claims): the constant of each lookup projection.
    lookups: Vec<Fp>,
}

impl Batch {
    fn project(&mut self, products: &[Product], point: &[Fp], eta: Fp) {
        let eta2 = eta * eta;
        for (term, w) in products.iter().zip(eq_table(point)) {
            let left = eta * w;
            let right = eta2 * w * self.equations[term.equation] * term.factors.coefficient;
            for &(slot, coefficient) in &term.factors.left {
                self.words[slot as usize] += left * coefficient;
            }
            for &(slot, coefficient) in &term.factors.right {
                self.words[slot as usize] += right * coefficient;
            }
        }
    }
}

pub(super) fn stage(name: &str) {
    // EXPERIMENT (prover memory): the memory of the stage that ends here.
    super::memprobe::mark(name);
    // EXPERIMENT: also print the time since the previous stage mark. The
    // field `ns` is the upstream field.
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
        let now = std::time::Instant::now();
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("benchmark clock")
            .as_nanos();
        let mut last = LAST.lock().unwrap();
        let ms = last.map_or(0.0, |t| now.duration_since(t).as_secs_f64() * 1e3);
        *last = Some(now);
        eprintln!("full_bitz completed {name} stage_ms={ms:.3} ns={ns}");
    }
}

fn debug_error(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

fn relation_digest(relation: &Relation) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("zcash/halo2-bitz/native-pallas-key/v1");
    let number = |h: &mut blake3::Hasher, x: usize| {
        h.update(&(x as u64).to_le_bytes());
    };
    for n in [
        relation.bits,
        relation.rows,
        relation.advice_len,
        relation.slots.len(),
        relation.equations.len(),
        relation.products.len(),
        relation.public.len(),
        relation.instance_columns,
    ] {
        number(&mut h, n);
    }
    for slot in &relation.slots {
        number(&mut h, slot.bit);
        number(&mut h, slot.width);
    }
    for equation in &relation.equations {
        h.update(equation.constant.to_repr().as_ref());
        number(&mut h, equation.linear.len());
        for &(slot, coefficient) in &equation.linear {
            h.update(&slot.to_le_bytes())
                .update(coefficient.to_repr().as_ref());
        }
    }
    if relation.factored {
        h.update(b"factored Pallas gates v1");
    }
    for term in &relation.products {
        number(&mut h, term.equation);
        if relation.factored {
            number(&mut h, term.factors.len());
        }
        for form in term.factors.forms() {
            number(&mut h, form.len());
            for &(slot, coefficient) in form {
                h.update(&slot.to_le_bytes())
                    .update(coefficient.to_repr().as_ref());
            }
        }
        h.update(term.factors.coefficient.to_repr().as_ref());
    }
    for &(equation, cell) in &relation.public {
        number(&mut h, equation);
        h.update(&cell.to_le_bytes());
    }
    // EXPERIMENT (in-place cells): the compile mode is a part of the key.
    if relation.in_place.is_some() {
        h.update(b"bound cells in place v1");
    }
    if !relation.lookups.is_empty() {
        h.update(b"Pallas indexed LogUp v1");
        number(&mut h, relation.lookups.len());
        for lookup in &relation.lookups {
            let columns = lookup.kind.columns();
            if columns == 4 {
                h.update(b"tagged lookup");
            }
            number(&mut h, lookup.table.len());
            for row in &lookup.table {
                for value in &row[..columns] {
                    h.update(value.to_repr().as_ref());
                }
            }
            number(&mut h, lookup.inputs.len());
            for row in &lookup.inputs {
                for value in &row[..columns] {
                    match value {
                        Value::Constant(value) => h.update(&[0]).update(&value.to_repr()),
                        Value::Var(slot) => h.update(&[1]).update(&slot.to_le_bytes()),
                    };
                }
            }
            for &slot in &lookup.counts {
                h.update(&slot.to_le_bytes());
            }
        }
    }
    if let Some(instance_shape) = &relation.instance_shape {
        instance_shape.bind(&mut h);
    } else if relation.instance_columns != 0 {
        // The number of usable rows depends on the original queries, even
        // those eliminated when specializing an always-disabled gate.
        h.update(b"BitZ instance row limit v1");
        number(&mut h, relation.usable_rows_end);
    }
    if relation.binary.bits != 0 {
        h.update(b"binary circuit placement v1");
        number(&mut h, relation.binary_start);
        relation.binary.absorb(&mut h);
        if let Some(placement) = &relation.separated_binary {
            placement.absorb(&mut h);
        }
    }
    if !relation.bit_products.is_empty() {
        h.update(b"batched Pallas bit products v1");
        number(&mut h, relation.bit_products.len());
        for product in &relation.bit_products {
            number(&mut h, product.equation);
            for slot in [product.output, product.left, product.right] {
                h.update(&slot.to_le_bytes());
            }
        }
    }
    if !relation.selections.is_empty() {
        h.update(b"shared Pallas point selection v2");
        number(&mut h, relation.selections.len());
        for selection in &relation.selections {
            selection.absorb(&mut h);
        }
    }
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value as CircuitValue},
        plonk::{
            Advice, Assigned, Column, ConstraintSystem, Error, Expression, Instance, Selector,
        },
        poly::Rotation,
    };

    #[derive(Clone)]
    struct StaticConfig {
        advice: Column<Advice>,
        public: Column<Instance>,
        selector: Selector,
        fixed: Column<crate::plonk::Fixed>,
    }

    struct StaticCircuit;

    impl Circuit<Fp> for StaticCircuit {
        type Config = StaticConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
            let config = StaticConfig {
                advice: cs.advice_column(),
                public: cs.instance_column(),
                selector: cs.selector(),
                fixed: cs.fixed_column(),
            };
            cs.enable_equality(config.advice);
            cs.enable_equality(config.public);
            cs.enable_equality(config.fixed);
            cs.enable_constant(config.fixed);
            cs.create_gate("fixed sum", |meta| {
                let q = meta.query_selector(config.selector);
                let a = meta.query_advice(config.advice, Rotation::cur());
                let f = meta.query_fixed(config.fixed);
                let witness = meta.query_advice(config.advice, Rotation::next());
                [
                    q.clone() * (a - f),
                    q * (witness.clone() * witness - Expression::Constant(Fp::from(4))),
                ]
            });
            config
        }

        fn synthesize(
            &self,
            config: StaticConfig,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cell = layouter.assign_region(
                || "static rows",
                |mut region| {
                    config.selector.enable(&mut region, 0)?;
                    let fixed = region.assign_fixed(
                        || "rational fixed",
                        config.fixed,
                        0,
                        || CircuitValue::known(Assigned::Rational(Fp::from(6), Fp::from(2))),
                    )?;
                    let advice = region.assign_advice_from_constant(
                        || "constant advice",
                        config.advice,
                        0,
                        Fp::from(3),
                    )?;
                    region.assign_advice(
                        || "square root",
                        config.advice,
                        1,
                        || CircuitValue::known(Fp::from(2)),
                    )?;
                    region.constrain_equal(fixed.cell(), advice.cell())?;
                    Ok(advice)
                },
            )?;
            layouter.constrain_instance(cell.cell(), config.public, 2)
        }
    }

    struct PublicIncrementCircuit(Fp);

    impl Circuit<Fp> for PublicIncrementCircuit {
        type Config = (Column<Advice>, Column<Instance>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(Fp::ZERO)
        }

        fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
            let advice = cs.advice_column();
            let public = cs.instance_column();
            let selector = cs.selector();
            cs.create_gate("public increment", |meta| {
                let q = meta.query_selector(selector);
                let a = meta.query_advice(advice, Rotation::cur());
                let p = meta.query_instance(public, Rotation(1));
                [
                    q.clone() * (a.clone() - p.clone() - Expression::Constant(Fp::ONE)),
                    q * (a * p - Expression::Constant(Fp::from(6))),
                ]
            });
            (advice, public, selector)
        }

        fn synthesize(
            &self,
            (advice, _, selector): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "public increment",
                |mut region| {
                    selector.enable(&mut region, 0)?;
                    region.assign_advice(
                        || "incremented input",
                        advice,
                        0,
                        || CircuitValue::known(self.0),
                    )?;
                    Ok(())
                },
            )
        }
    }

    /// Each public cell is constrained only by a range check that the packed
    /// witness discharges through its slot width.
    struct PublicRangeCircuit(Fp);

    #[derive(Clone)]
    struct PublicRangeConfig {
        advice: Column<Advice>,
        public: Column<Instance>,
        table: crate::plonk::TableColumn,
        bit: Selector,
        lookup: Selector,
    }

    impl Circuit<Fp> for PublicRangeCircuit {
        type Config = PublicRangeConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(Fp::ZERO)
        }

        fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
            let config = PublicRangeConfig {
                advice: cs.advice_column(),
                public: cs.instance_column(),
                table: cs.lookup_table_column(),
                bit: cs.selector(),
                lookup: cs.complex_selector(),
            };
            cs.enable_equality(config.advice);
            cs.enable_equality(config.public);
            cs.create_gate("public bit", |meta| {
                let q = meta.query_selector(config.bit);
                let p = meta.query_instance(config.public, Rotation::cur());
                [q * p.clone() * (Expression::Constant(Fp::ONE) - p)]
            });
            cs.lookup(|meta| {
                let q = meta.query_selector(config.lookup);
                let a = meta.query_advice(config.advice, Rotation::cur());
                vec![(q * a, config.table)]
            });
            config
        }

        fn synthesize(
            &self,
            config: PublicRangeConfig,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_table(
                || "two-bit range",
                |mut table| {
                    for value in 0..4 {
                        table.assign_cell(
                            || "range value",
                            config.table,
                            value,
                            || CircuitValue::known(Fp::from(value as u64)),
                        )?;
                    }
                    Ok(())
                },
            )?;
            let copied = layouter.assign_region(
                || "public range checks",
                |mut region| {
                    config.bit.enable(&mut region, 0)?;
                    config.lookup.enable(&mut region, 1)?;
                    region.assign_advice(
                        || "copied public input",
                        config.advice,
                        1,
                        || CircuitValue::known(self.0),
                    )
                },
            )?;
            layouter.constrain_instance(copied.cell(), config.public, 1)
        }
    }

    thread_local! {
        /// EXPERIMENT (prover memory): the next proofs of this thread
        /// keep the rows of the claim of the bit gates. Without it a
        /// proof of a test build has lazy rows.
        pub(super) static KEEP_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    thread_local! {
        /// The witness bit that the next proofs of this thread change.
        pub(super) static CHANGED_BIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn changed_witness(witness: &Packed) -> Option<Packed> {
        CHANGED_BIT.get().map(|bit| {
            let mut words = witness.words.clone();
            words[bit / 64] ^= 1 << (bit % 64);
            Packed { words }
        })
    }

    /// EXPERIMENT (sparse lift): a proof for a witness with a changed
    /// Pallas word must fail. The prover commits to the changed witness and
    /// uses the correct witness for the Pallas reductions.
    #[test]
    fn sparse_lift_rejects_a_changed_pallas_word() {
        check_changed_pallas_word("beep:6-8", true);
        check_changed_pallas_word("beep-mask-gkr:6-8", true);
        // EXPERIMENT (prover memory): the checks above have lazy rows.
        // Blocks of the lift are in the columns of the lazy terms. The
        // same check for a prover that keeps the rows.
        KEEP_ROWS.set(true);
        check_changed_pallas_word("beep:6-8", true);
        KEEP_ROWS.set(false);
    }

    /// The same check with private integer folds. Here the prover must also
    /// send carries for the recomposition. The honest prover code cannot
    /// make them for a wrong value, so the proof attempt itself fails.
    #[test]
    fn masked_sparse_lift_rejects_a_changed_pallas_word() {
        for ladder in [
            "beep-mask-folds:6-8",
            "beep-mask-pallas-bits:6-8",
            "beep-mask-pallas:6-8",
            "beep-mask-pallas-compact:6-8",
        ] {
            check_changed_pallas_word(ladder, false);
        }
        // EXPERIMENT (prover memory): the checks above have lazy rows in
        // the masked gate claim and in the masked ring switch. The same
        // check for a prover that keeps the rows.
        KEEP_ROWS.set(true);
        check_changed_pallas_word("beep-mask-gkr:6-8", true);
        check_changed_pallas_word("beep-mask-pallas-compact:6-8", false);
        KEEP_ROWS.set(false);
    }

    /// With `verifier_rejects`, the prover must make a proof for the changed
    /// witness, and the verifier must reject it. Without it, the proof
    /// attempt can also fail.
    fn check_changed_pallas_word(ladder: &str, verifier_rejects: bool) {
        const FREE_INPUTS: usize = 40_000;
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder,
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        // Three groups of free input bits. After the first group, one AND
        // gate and two bits bound to the advice cell with the value 2.
        // After the second group, two bits bound to the cell with the
        // value 3. The bound bits are far from the Pallas words and from
        // each other, so the Pallas side reads three separate blocks.
        let mut builder = crate::plonk::bitz::BinaryCircuitBuilder::new();
        let mut inputs = Vec::new();
        let free = |builder: &mut crate::plonk::bitz::BinaryCircuitBuilder,
                    inputs: &mut Vec<bool>| {
            let wires: Vec<_> = (0..FREE_INPUTS).map(|_| builder.input().unwrap()).collect();
            inputs.extend((0..FREE_INPUTS).map(|i| i % 3 == 0));
            wires
        };
        let first = free(&mut builder, &mut inputs);
        builder.and(&first[0], &first[1]).unwrap();
        let two = [builder.input().unwrap(), builder.input().unwrap()];
        builder.bind((0, 1), &two).unwrap();
        inputs.extend([false, true]);
        free(&mut builder, &mut inputs);
        let three = [builder.input().unwrap(), builder.input().unwrap()];
        builder.bind((0, 0), &three).unwrap();
        inputs.extend([true, true]);
        free(&mut builder, &mut inputs);
        let key = Key::from_circuit_with_binary(
            4,
            &circuit,
            b"sparse lift test",
            None,
            builder.build(),
            profile,
        )
        .unwrap();
        let lift = key.sparse.as_ref().expect("the sparse lift is active");
        let start = key.relation.binary_start;
        let bound_bit = start + FREE_INPUTS + 2;
        let unread_bit = start + 3 * FREE_INPUTS - 5_000;
        assert_eq!(lift.blocks(), 3, "{ladder}");
        assert!(lift.compact_bit(0).is_some());
        assert!(lift.compact_bit(bound_bit).is_some());
        assert!(lift.compact_bit(unread_bit).is_none(), "{ladder}");
        assert!(key.bit_log() < key.shape.log_bits());

        let prove = |changed: Option<usize>| {
            CHANGED_BIT.set(changed);
            let proof = key.prove_circuit_with_binary(&circuit, instance, &inputs);
            CHANGED_BIT.set(None);
            proof
        };
        let proof = prove(None).unwrap();
        assert!(key.verify(instance, &proof));
        let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(instance, &decoded));
        assert!(!key.verify(&[&[Fp::ZERO, Fp::ZERO, Fp::from(4)]], &decoded));

        // Each slot is a Pallas word. Change the lowest bit of each one.
        for slot in key.relation.slots.iter().filter(|slot| slot.bit < start) {
            let proof = prove(Some(slot.bit));
            if verifier_rejects {
                let proof = proof.expect("the opening itself is consistent");
                assert!(!key.verify(instance, &proof), "changed bit {}", slot.bit);
            } else {
                assert!(
                    !proof.is_ok_and(|proof| key.verify(instance, &proof)),
                    "{ladder} changed bit {}",
                    slot.bit
                );
            }
        }
        // A bound bit is a Pallas word and a binary bit. The binary claim of
        // the prover fails first, or the verifier rejects the proof.
        assert!(!prove(Some(bound_bit)).is_ok_and(|proof| key.verify(instance, &proof)));
        // A free input bit in an unread block has no constraint. The
        // lift does not read it, and the proof is valid.
        let proof = prove(Some(unread_bit)).unwrap();
        assert!(key.verify(instance, &proof), "{ladder}");
    }

    #[test]
    fn circuit_layout_reports_assigned_advice_locations() {
        let circuit = StaticCircuit;
        let mut locations = Vec::new();
        crate::plonk::bitz::CircuitLayout::from_circuit(4, &circuit, |index, name, address| {
            locations.push((index, name.to_owned(), address));
        })
        .unwrap();
        assert_eq!(
            locations,
            [
                (0, "static rows".to_owned(), (0, 0)),
                (0, "static rows".to_owned(), (0, 1)),
            ]
        );
    }

    #[test]
    fn direct_circuit_proof_round_trip_and_invalid_input() {
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let key = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        let other_domain_key =
            Key::from_circuit(4, &circuit, b"other test circuit", profile).unwrap();
        assert_eq!(key.circuit_digest(), other_domain_key.circuit_digest());
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        assert!(!other_domain_key.verify(instance, &proof));
        assert!(key.verify(instance, &proof));
        let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(instance, &decoded));

        let invalid = [Fp::ZERO, Fp::ZERO, Fp::from(4)];
        assert!(!key.verify(&[&invalid], &proof));
        assert!(key.prove_circuit(&circuit, &[&[Fp::from(3)]]).is_err());
        assert!(key
            .prove_circuit_with_binary(&circuit, instance, &[true])
            .is_err());

        let mut builder = crate::plonk::bitz::BinaryCircuitBuilder::new();
        builder.input().unwrap();
        let binary_key = Key::from_circuit_with_binary(
            4,
            &circuit,
            b"test circuit",
            None,
            builder.build(),
            profile,
        )
        .unwrap();
        assert_ne!(key.circuit_digest(), binary_key.circuit_digest());
        assert!(!binary_key.verify(instance, &proof));
        assert!(binary_key.prove_circuit(&circuit, instance).is_err());
        assert!(binary_key
            .prove_circuit_with_binary(&circuit, instance, &[true, false])
            .is_err());
        let mut extra = decoded;
        extra.binary = BinaryProof::read(&mut &[0u8; 64][..], &binary_key.relation.binary);
        assert!(extra.binary.is_some());
        assert!(!key.verify(instance, &extra));
        assert!(Proof::from_bytes(&key, &extra.to_bytes()).is_none());
    }

    #[test]
    fn masked_bit_sumcheck_opens_without_a_clear_witness_evaluation() {
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder: "beep-mask-pallas-bits:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let key = Key::from_circuit(4, &circuit, b"masked-bit-sumcheck test", profile).unwrap();
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        assert!(proof.evaluation.is_none());
        let bytes = proof.to_bytes();
        let mut decoded = Proof::from_bytes(&key, &bytes).unwrap();
        assert_eq!(decoded.to_bytes(), bytes);
        assert!(key.verify(instance, &decoded));
        assert_ne!(
            key.prove_circuit(&circuit, instance).unwrap().to_bytes(),
            bytes
        );
        assert!(!key.verify(&[&[Fp::ZERO, Fp::ZERO, Fp::from(4)]], &decoded));
        decoded.evaluation = Some(Fp::ZERO);
        assert!(!key.verify(instance, &decoded));
        decoded.evaluation = None;
        decoded.bits[0].coefficients[0] += Fp::ONE;
        assert!(!key.verify(instance, &decoded));
    }

    #[test]
    fn masked_pallas_round_trip_and_rejects_changed_messages() {
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder: "beep-mask-pallas:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let key = Key::from_circuit(4, &circuit, b"masked-pallas test", profile).unwrap();
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        let bytes = proof.to_bytes();
        let mut decoded = Proof::from_bytes(&key, &bytes).unwrap();
        assert_eq!(decoded.to_bytes(), bytes);
        assert!(key.verify(instance, &decoded));
        assert!(decoded.evaluation.is_none());
        assert!(!key.verify(&[&[Fp::ZERO, Fp::ZERO, Fp::from(4)]], &decoded));
        let PallasProof::Masked(fields) = &mut decoded.pallas else {
            panic!("the profile must mask its circuit messages");
        };
        fields[0] ^= 1;
        assert!(!key.verify(instance, &decoded));
    }

    #[test]
    fn compact_beep_round_trips_and_binds_the_mixer_seed() {
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder: "beep-mask-pallas-compact:6-7",
            row_log: Some(16),
            recursive_k: 4,
            query_grinding: 0,
            final_log: 0,
        };
        let key = Key::from_circuit(4, &circuit, b"compact BEEP test", profile).unwrap();
        let bytes = key.prove_circuit(&circuit, instance).unwrap().to_bytes();
        let mut proof = Proof::from_bytes(&key, &bytes).unwrap();
        assert_eq!(proof.to_bytes(), bytes);
        assert!(key.verify(instance, &proof));
        proof.witness_binding.mixer_seed.as_mut().unwrap()[0] ^= 1;
        assert!(!key.verify(instance, &proof));
    }

    #[test]
    fn instance_shape_reduces_widths_and_rejects_invalid_inputs() {
        use crate::plonk::bitz::InstanceValue::{Field, Signed, Unsigned};

        let circuit = PublicIncrementCircuit(Fp::from(3));
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let unshaped = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        let key = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Unsigned(0), Unsigned(2), Field, Signed(64)]]),
            profile,
        )
        .unwrap();
        let widths = |key: &Key| {
            key.relation
                .slots
                .iter()
                .map(|slot| slot.width)
                .collect::<Vec<_>>()
        };
        assert_eq!(widths(&unshaped), [Fp::NUM_BITS as usize; 2]);
        let mut narrow = widths(&key);
        narrow.sort_unstable();
        assert_eq!(narrow, [2, 3]);
        assert_eq!(key.relation.bits, 5);
        assert!(key.relation.bits < unshaped.relation.bits);
        assert_eq!(key.relation.products.len(), 1);

        let column = [Fp::ZERO, Fp::from(2), -Fp::ONE, -Fp::ONE];
        let instance: &[&[Fp]] = &[&column];
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        assert!(key.verify(instance, &proof));
        let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(instance, &decoded));

        let invalid = [
            [Fp::ONE, column[1], column[2], column[3]],
            [column[0], Fp::from(4), column[2], column[3]],
            [column[0], -Fp::ONE, column[2], column[3]],
            [column[0], column[1], column[2], Fp::from(1u64 << 63)],
        ];
        for column in &invalid {
            let instance: &[&[Fp]] = &[column];
            assert!(!key.accepts_instance(instance));
            assert!(key.prove_circuit(&circuit, instance).is_err());
            assert!(!key.verify(instance, &proof));
        }
        let longer = [column[0], column[1], column[2], column[3], Fp::ZERO];
        assert!(unshaped.accepts_instance(&[&column[..3]]));
        assert!(unshaped.accepts_instance(&[&longer]));
        // As in Halo 2, public inputs cannot extend past the usable rows.
        let usable = unshaped.relation.usable_rows_end;
        assert!(usable < unshaped.relation.rows);
        assert!(unshaped.accepts_instance(&[&vec![Fp::ZERO; usable]]));
        assert!(!unshaped.accepts_instance(&[&vec![Fp::ZERO; usable + 1]]));
        for instance in [&[&column[..3]][..], &[&longer[..]][..], &[][..]] {
            assert!(!key.accepts_instance(instance));
            assert!(key.prove_circuit(&circuit, instance).is_err());
            assert!(!key.verify(instance, &proof));
        }
    }

    #[test]
    fn range_checks_bind_public_cells_without_other_readers() {
        let circuit = PublicRangeCircuit(Fp::from(3));
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let keys = [
            Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap(),
            Key::from_circuit_with_linear_advice_elimination(
                4,
                &circuit,
                b"test circuit",
                None,
                BinaryCircuit::default(),
                profile,
            )
            .unwrap(),
        ];
        let column = [Fp::ONE, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        for key in &keys {
            // The gate and the lookup each leave one public cell with no other
            // reader. Both still need a slot and an instance equation.
            assert_eq!(key.relation.public.len(), 2);
            let proof = key.prove_circuit(&circuit, instance).unwrap();
            assert!(key.verify(instance, &proof));

            for invalid in [[Fp::from(2), column[1]], [column[0], Fp::from(4)]] {
                let instance: &[&[Fp]] = &[&invalid];
                assert!(key
                    .prove_circuit(&PublicRangeCircuit(invalid[1]), instance)
                    .is_err());
                assert!(!key.verify(instance, &proof));
            }
        }
    }

    #[test]
    fn unshaped_digest_binds_the_usable_instance_rows() {
        use crate::plonk::keygen::assembly::Assembly;

        // Extra rotations in a disabled gate change the blinding rows but
        // produce no additional equations.
        let compile = |rotations: i32| {
            let mut cs = ConstraintSystem::default();
            cs.instance_column();
            let a = cs.advice_column();
            let off = cs.selector();
            cs.create_gate("disabled", |m| {
                let q = m.query_selector(off);
                (0..rotations)
                    .map(|i| q.clone() * m.query_advice(a, Rotation(i)))
                    .collect::<Vec<_>>()
            });
            let data = Assembly::new(4, &cs).unwrap().finish(cs);
            Relation::compile(&data, None).unwrap()
        };
        let longer = compile(1);
        let shorter = compile(6);
        let column = vec![Fp::ZERO; longer.usable_rows_end];
        assert!(longer.accepts_instance(&[&column]));
        assert!(!shorter.accepts_instance(&[&column]));
        assert_ne!(relation_digest(&longer), relation_digest(&shorter));
    }

    #[test]
    fn instance_shape_dimensions_and_descriptor_are_bound_to_key() {
        use crate::plonk::bitz::InstanceValue::{Field, Signed};

        let circuit = PublicIncrementCircuit(Fp::ONE);
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        for shape in [
            InstanceShape::new(Vec::<Vec<_>>::new()),
            InstanceShape::new([[Field], [Field]]),
            InstanceShape::new([vec![Field; 17]]),
        ] {
            assert!(
                Key::from_circuit_with_shape(4, &circuit, b"test circuit", shape, profile).is_err()
            );
        }
        let unshaped = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        // A declared column may fill the usable rows but not the rows after them.
        let usable = unshaped.relation.usable_rows_end;
        for (len, accepted) in [(usable, true), (usable + 1, false)] {
            let shape = InstanceShape::new([vec![Field; len]]);
            let key = Key::from_circuit_with_shape(4, &circuit, b"test circuit", shape, profile);
            assert_eq!(key.is_ok(), accepted);
        }
        let field = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Field, Field]]),
            profile,
        )
        .unwrap();
        let signed = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Field, Signed(64)]]),
            profile,
        )
        .unwrap();
        assert_eq!(field.relation.bits, unshaped.relation.bits);
        assert_eq!(signed.relation.bits, unshaped.relation.bits);
        assert_ne!(field.circuit_digest(), unshaped.circuit_digest());
        assert_ne!(field.circuit_digest(), signed.circuit_digest());
    }

    #[test]
    fn opening_digits_reconstruct_the_pallas_residue() {
        use crate::plonk::bitz::pcs::OPENING_RADIX;
        let radix = Fp::from_u128(OPENING_RADIX);
        assert_eq!(digits(radix), [0, 1, 0]);
        assert_eq!(digits(radix.square()), [0, 0, 1]);
        for value in [Fp::ZERO, Fp::ONE, -Fp::ONE, Fp::from_u128(u128::MAX)] {
            let limbs = digits(value);
            assert!(limbs.iter().all(|&limb| limb < OPENING_RADIX));
            let reconstructed = limbs
                .into_iter()
                .rev()
                .fold(Fp::ZERO, |sum, limb| sum * radix + Fp::from_u128(limb));
            assert_eq!(reconstructed, value);
        }
    }
}
