//! The BitZ reduction authenticates the integer folds with GKR. The
//! resulting bit claim and the optional BLAKE3 claim share one BEEP opening.

mod beep;
pub(super) mod bitz;
mod commitment;
mod gkr;
mod ring_switch;

use std::{sync::LazyLock, time::Instant};

use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

pub(super) use self::beep::{Binding, Policy};
pub(super) use self::gkr::transcript_masks::{Layout as CircuitMasks, State as MaskState};
use self::{
    beep::PackedClaim,
    bitz::masked_pallas_folds,
    commitment::{Hash, Oracle},
};

use super::{
    binary_field::{dot, equality_table, F128 as F},
    circuit::relation::Packed,
    transcript::Blake3Transcript,
};

pub(super) const ARITHMETIC_FOLDS: usize = 3;
pub(super) const OPENING_RADIX: u128 = 1 << 86;
const FOLD_LOG: usize = 2;
const FOLD_LANES: usize = 1 << FOLD_LOG;
const PACKING_LOG: usize = 7;
// This domain string is part of the transcript of existing fp64 proofs.
const FP64_REDUCTION_DOMAIN: &str = "Halo2 BitZ Akita reduction v1";

#[derive(Clone, Copy)]
pub(super) struct Shape {
    rows_log: usize,
    columns_log: usize,
}

impl Shape {
    pub(super) fn new(rows_log: usize, columns_log: usize) -> Option<Self> {
        // The integer lifts must fit strictly inside the group order.
        let rows = 1usize.checked_shl(rows_log.try_into().ok()?)?;
        (rows_log >= PACKING_LOG
            && rows_log.checked_add(columns_log)? <= 25
            && (rows as u128).checked_mul(OPENING_RADIX - 1)? < u128::MAX)
            .then_some(Self {
                rows_log,
                columns_log,
            })
    }

    pub(super) fn log_rows(self) -> usize {
        self.rows_log
    }

    pub(super) fn log_bits(self) -> usize {
        self.rows_log + self.columns_log
    }

    pub(super) fn log_packed_len(self) -> usize {
        self.log_bits() - PACKING_LOG
    }

    pub(super) fn rows(self) -> usize {
        1 << self.rows_log
    }

    pub(super) fn columns(self) -> usize {
        1 << self.columns_log
    }

    fn frame(self) -> [u8; 2] {
        [self.rows_log as u8, self.columns_log as u8]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Root(pub(super) Hash);

type Weights = (Vec<F>, Vec<F>);
pub(super) type RowExponents = [Vec<u128>; ARITHMETIC_FOLDS];

pub(super) struct ArithmeticClaim<'a> {
    pub(super) rows: &'a RowExponents,
    pub(super) columns: &'a [Fp],
    pub(super) value: Fp,
    pub(super) pallas_masks: &'a [Fp],
}

fn recompose(folds: &[Vec<u128>; ARITHMETIC_FOLDS], columns: &[Fp]) -> Fp {
    let radix = Fp::from_u128(OPENING_RADIX);
    columns
        .iter()
        .enumerate()
        .fold(Fp::ZERO, |sum, (i, &weight)| {
            let value = folds
                .iter()
                .rev()
                .fold(Fp::ZERO, |sum, f| sum * radix + Fp::from_u128(f[i]));
            sum + weight * value
        })
}

pub(super) struct SumClaimGf {
    terms: Vec<Weights>,
    target: F,
    pub(super) mask_weights: Vec<F>,
}

impl SumClaimGf {
    pub(super) fn new(shape: Shape, terms: Vec<Weights>, target: F) -> Option<Self> {
        (!terms.is_empty()
            && terms
                .iter()
                .all(|(rows, cols)| rows.len() == shape.rows() && cols.len() == shape.columns()))
        .then_some(Self {
            terms,
            target,
            mask_weights: Vec::new(),
        })
    }
}

pub(super) struct PairedProof {
    pub(super) reduction: Vec<u8>,
    pub(super) opening: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) struct BinaryMasks {
    witness_words: usize,
    rounds: usize,
    gkr: Option<gkr::MaskLayout>,
    circuit: Option<CircuitMasks>,
    private_folds: Option<masked_pallas_folds::Layout>,
}

impl BinaryMasks {
    pub(super) fn new(
        witness_bits: usize,
        shape: Shape,
        mask_gkr: bool,
        binary_arity: Option<usize>,
    ) -> Self {
        Self {
            witness_words: witness_bits.div_ceil(1 << PACKING_LOG),
            rounds: shape.log_bits(),
            gkr: mask_gkr.then(|| gkr::MaskLayout::new(shape)),
            circuit: binary_arity.map(CircuitMasks::for_circuit),
            private_folds: None,
        }
    }

    pub(super) fn with_private_folds(
        mut self,
        layout: masked_pallas_folds::Layout,
        shape: Shape,
    ) -> Self {
        self.witness_words = layout.end_word();
        self.rounds = layout.opening_shape().log_bits();
        self.gkr = Some(layout.gkr_layout(shape));
        self.private_folds = Some(layout);
        self
    }

    pub(super) fn with_fp64(mut self, layout: bitz::Layout) -> Self {
        self.witness_words = layout.end_word();
        self.gkr = Some(layout.gkr_layout());
        self
    }

    pub(super) fn private_folds(self) -> Option<masked_pallas_folds::Layout> {
        self.private_folds
    }

    pub(super) fn committed_words(self) -> usize {
        self.witness_words + self.affine_words() + 2 * self.rounds + ring_switch::MASK_WORDS
    }

    fn gkr_words(self) -> usize {
        self.gkr.map_or(0, gkr::MaskLayout::words)
    }

    fn affine_words(self) -> usize {
        self.gkr_words() + self.circuit.map_or(0, CircuitMasks::words)
    }

    pub(super) fn masks_circuit(self) -> bool {
        self.circuit.is_some()
    }

    fn sample(self) -> Option<Vec<F>> {
        let mut masks = beep::random_fields(self.committed_words() - self.witness_words - 1)?;
        if let Some(layout) = self.gkr {
            layout.prepare(&mut masks);
        }
        if let Some(layout) = self.circuit {
            layout.prepare(&mut masks[self.gkr_words()..]);
        }
        let &blind = masks.last()?;
        masks.push(blind * blind);
        Some(masks)
    }
}

pub(super) struct CommittedWitness {
    message: Vec<F>,
    oracle: Oracle,
    mixer_seed: Option<Hash>,
    binary_masks: Option<Vec<F>>,
}

impl CommittedWitness {
    pub(super) fn new(
        policy: &Policy,
        witness: &Packed,
        mask_layout: Option<BinaryMasks>,
    ) -> Option<Self> {
        let mut message: Vec<_> = witness
            .words
            .chunks_exact(2)
            .map(|w| F::from_bits(u128::from(w[0]) | (u128::from(w[1]) << 64)))
            .collect();
        let binary_masks = if let Some(layout) = mask_layout {
            if message
                .get(layout.witness_words..)?
                .iter()
                .any(|&w| w != F::ZERO)
            {
                return None;
            }
            let masks = layout.sample()?;
            message.truncate(layout.witness_words);
            message.extend_from_slice(&masks);
            Some(masks)
        } else {
            None
        };
        let (message, mixer_seed) = policy.prepare_message(message)?;
        let oracle = policy.commit(policy.initial_params(), &message)?;
        Some(Self {
            message,
            oracle,
            mixer_seed,
            binary_masks,
        })
    }

    pub(super) fn root(&self) -> Root {
        Root(self.oracle.root())
    }

    pub(super) fn binding(&self, policy: &Policy) -> Binding {
        policy.bind(self.root().0, &self.message, self.mixer_seed)
    }
}

pub(super) struct Opening<'a> {
    pub(super) shape: Shape,
    pub(super) policy: &'a Policy,
    pub(super) root: Root,
    pub(super) binding: &'a Binding,
    pub(super) context: [u8; 32],
    pub(super) compact_work: bool,
    pub(super) binary_masks: Option<BinaryMasks>,
    pub(super) binary_circuit: Option<MaskedCircuit<'a>>,
}

pub(super) struct MaskedCircuit<'a> {
    pub(super) relation: &'a super::BinaryCircuit,
    pub(super) start: usize,
    pub(super) separated: Option<&'a super::circuit::relation::SeparatedBinary>,
    pub(super) operands: Option<&'a [[bool; 2]]>,
}

impl Opening<'_> {
    fn opening_shape(&self) -> Shape {
        self.binary_masks
            .and_then(BinaryMasks::private_folds)
            .map_or(self.shape, masked_pallas_folds::Layout::opening_shape)
    }

    fn masked_binary_claim(
        &self,
        exchange: &mut Exchange<'_>,
        masks: Option<&[F]>,
    ) -> Option<Option<SumClaimGf>> {
        let Some(circuit) = &self.binary_circuit else {
            return Some(None);
        };
        let layout = self.binary_masks?;
        let prover = circuit
            .operands
            .zip(masks.map(|masks| &masks[layout.gkr_words()..layout.affine_words()]));
        let mut claim = super::proof::reductions::binary_sumcheck::masked_circuit(
            exchange,
            circuit,
            &self.opening_shape(),
            layout.circuit?,
            prover,
        )?;
        let mut coefficients = vec![F::ZERO; layout.gkr_words()];
        coefficients.append(&mut claim.mask_weights);
        claim.mask_weights = coefficients;
        Some(Some(claim))
    }

    fn exchange<'a>(&self, domain: &str, wire: Wire<'a>) -> Exchange<'a> {
        let mut transcript = Blake3Transcript::with_domain(domain);
        transcript.absorb_slice(&self.context);
        transcript.absorb_slice(&self.root.0);
        self.binding.absorb(&mut transcript);
        transcript.absorb_slice(&self.shape.frame());
        transcript.absorb_slice(&self.policy.frame());
        if self.compact_work {
            transcript.absorb_slice(b"compact opening work v1");
        }
        if self.binary_masks.is_some() {
            transcript.absorb_slice(b"masked binary reduction v1");
        }
        if self.binary_masks.and_then(|masks| masks.gkr).is_some() {
            transcript.absorb_slice(b"masked GKR products v1");
        }
        if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
            transcript.absorb_slice(b"private integer folds v2");
            transcript.absorb_slice(&layout.opening_shape().frame());
            if layout.joins_trees(self.shape) {
                transcript.absorb_slice(b"joint private fold products v1");
            }
        }
        Exchange {
            transcript,
            wire,
            compact_work: self.compact_work,
        }
    }

    pub(super) fn prove(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        let mut reduction = self.exchange("Halo2 BitZ product reduction v2", Wire::new());
        let gkr = self
            .binary_masks
            .and_then(|masks| masks.gkr)
            .map(|layout| (layout, committed.binary_masks.as_deref()));
        let arithmetic =
            if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
                masked_pallas_folds::reduce(
                    &mut reduction,
                    layout,
                    self.shape,
                    arithmetic,
                    Some(masked_pallas_folds::Prover {
                        data: witness,
                        padded: padded?,
                        masks: committed.binary_masks.as_deref()?,
                    }),
                )?
            } else {
                integer_reduction(
                    &mut reduction,
                    self.shape,
                    arithmetic.rows,
                    Some(witness),
                    gkr,
                )?
                .0
            };
        self.prove_opening(
            arithmetic,
            binary,
            witness,
            padded,
            committed,
            reduction.into_bytes(),
        )
    }

    pub(super) fn prove_fp64(
        &self,
        layout: bitz::Layout,
        claim: &bitz::Claim<'_>,
        witness: &Packed,
        padded: &Packed,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::new());
        let arithmetic = bitz::reduce(
            &mut reduction,
            layout,
            claim,
            Some(bitz::Prover {
                data: witness,
                padded,
                masks: committed.binary_masks.as_deref()?,
            }),
        )?;
        self.prove_opening(
            arithmetic,
            None,
            witness,
            Some(padded),
            committed,
            reduction.into_bytes(),
        )
    }

    fn prove_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        committed: &CommittedWitness,
        reduction: Vec<u8>,
    ) -> Option<PairedProof> {
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::new());
        opening.transcript.absorb_slice(&reduction);
        let binary = self
            .masked_binary_claim(&mut opening, committed.binary_masks.as_deref())?
            .or(binary);
        let claim = batch(&mut opening, arithmetic, binary);
        let (weights, target) = match self.binary_masks {
            Some(layout) => ring_switch::reduce_masked(
                &mut opening,
                self.opening_shape(),
                claim,
                layout,
                Some((
                    padded.unwrap_or(witness),
                    committed.binary_masks.as_deref()?,
                )),
            )?,
            None => ring_switch::reduce(&mut opening, self.shape, claim, Some(witness))?,
        };
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        let proof = beep::prove(self.policy, claim, &committed.message, &committed.oracle)?;
        let mut opening = opening.into_bytes();
        opening.extend_from_slice(&proof);
        Some(PairedProof { reduction, opening })
    }

    pub(super) fn verify(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
    ) -> Option<()> {
        let mut reduction = self.exchange(
            "Halo2 BitZ product reduction v2",
            Wire::Verify(&proof.reduction),
        );
        let gkr = self
            .binary_masks
            .and_then(|masks| masks.gkr)
            .map(|layout| (layout, None));
        let arithmetic =
            if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
                masked_pallas_folds::reduce(&mut reduction, layout, self.shape, arithmetic, None)?
            } else {
                let (claim, folds) =
                    integer_reduction(&mut reduction, self.shape, arithmetic.rows, None, gkr)?;
                if recompose(&folds, arithmetic.columns) != arithmetic.value {
                    return None;
                }
                claim
            };
        if !reduction.remaining().is_empty() {
            return None;
        }
        self.verify_opening(arithmetic, binary, proof)
    }

    pub(super) fn verify_fp64(
        &self,
        layout: bitz::Layout,
        claim: &bitz::Claim<'_>,
        proof: &PairedProof,
    ) -> Option<()> {
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::Verify(&proof.reduction));
        let arithmetic = bitz::reduce(&mut reduction, layout, claim, None)?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        self.verify_opening(arithmetic, None, proof)
    }

    fn verify_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
    ) -> Option<()> {
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.transcript.absorb_slice(&proof.reduction);
        let binary = self.masked_binary_claim(&mut opening, None)?.or(binary);
        let claim = batch(&mut opening, arithmetic, binary);
        let (weights, target) = match self.binary_masks {
            Some(layout) => {
                ring_switch::reduce_masked(&mut opening, self.opening_shape(), claim, layout, None)?
            }
            None => ring_switch::reduce(&mut opening, self.shape, claim, None)?,
        };
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        beep::verify(self.policy, claim, opening.remaining()).then_some(())
    }
}

/// Each term is a factored row-by-column coefficient table. All weights are
/// derived from earlier challenges, public inputs and already bound messages.
fn batch(
    exchange: &mut Exchange<'_>,
    mut arithmetic: SumClaimGf,
    binary: Option<SumClaimGf>,
) -> SumClaimGf {
    if let Some(mut binary) = binary {
        exchange
            .transcript
            .absorb_slice(&arithmetic.target.to_bytes());
        exchange.transcript.absorb_slice(&binary.target.to_bytes());
        let beta = exchange.transcript.field();
        arithmetic.target += beta * binary.target;
        arithmetic.mask_weights.resize(
            arithmetic.mask_weights.len().max(binary.mask_weights.len()),
            F::ZERO,
        );
        for (weight, coefficient) in arithmetic.mask_weights.iter_mut().zip(binary.mask_weights) {
            *weight += beta * coefficient;
        }
        for (_, columns) in &mut binary.terms {
            columns.iter_mut().for_each(|col| *col *= beta);
        }
        arithmetic.terms.extend(binary.terms);
    }
    arithmetic
}

fn integer_reduction(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    weights: &RowExponents,
    witness: Option<&Packed>,
    gkr_masks: Option<(gkr::MaskLayout, Option<&[F]>)>,
) -> Option<(SumClaimGf, [Vec<u128>; ARITHMETIC_FOLDS])> {
    let start = Instant::now();
    let exp = Powers::new();
    let column_sums = witness.map(|witness| integer_folds(witness, shape, weights));
    let folds: [Vec<u128>; ARITHMETIC_FOLDS] = weights
        .iter()
        .enumerate()
        .map(|(fold, rows)| {
            let bound = rows.iter().sum::<u128>();
            (0..shape.columns())
                .map(|column| {
                    let value = exchange
                        .message(|| column_sums.as_ref().unwrap()[column][fold].to_le_bytes())?;
                    let value = u128::from_le_bytes(value);
                    (value <= bound).then_some(value)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    let mut roots: Vec<_> = folds.iter().flatten().map(|&value| exp.at(value)).collect();
    // The padded fourth lane is the constant-one product tree.
    roots.resize(FOLD_LANES * shape.columns(), F::ONE);
    let target = dot(&roots, &equality_table(&point));
    let images = row_images(&exp, weights);
    let folds_done = Instant::now();
    let (point, target, mask_weights) =
        gkr::reduce(exchange, shape, &images, witness, point, target, gkr_masks)?;
    if witness.is_some() && std::env::var_os("HALO2_BITZ_OPENING_TIMINGS").is_some() {
        eprintln!(
            "bitz_integer folds_ms={:.3} product_reduction_ms={:.3}",
            (folds_done - start).as_secs_f64() * 1e3,
            folds_done.elapsed().as_secs_f64() * 1e3
        );
    }

    let mut claim = row_claim(shape, &images, &point, target)?;
    claim.mask_weights = mask_weights;
    Some((claim, folds))
}

fn row_images<const N: usize>(powers: &Powers, weights: &[Vec<u128>; N]) -> [Vec<F>; N] {
    weights.each_ref().map(|rows| {
        rows.into_par_iter()
            .map(|&value| {
                if N == 2 {
                    powers.word_image(u64::try_from(value).expect("two-coordinate row exponent"))
                } else {
                    powers.row_image(value)
                }
            })
            .collect()
    })
}

fn row_claim(shape: Shape, images: &[Vec<F>], point: &[F], target: F) -> Option<SumClaimGf> {
    // The terminal leaf is 1 + (g^u - 1) b. The same bit appears in all
    // three folds, so the fold coordinates join the public row weights.
    let (column_point, rest) = point.split_at(shape.columns_log);
    let (fold_point, row_point) = rest.split_at(FOLD_LOG);
    let fold_weights = equality_table(fold_point);
    let rows = equality_table(row_point)
        .into_iter()
        .enumerate()
        .map(|(row, weight)| {
            let coefficient = images
                .iter()
                .zip(&fold_weights)
                .fold(F::ZERO, |sum, (values, &alpha)| {
                    sum + alpha * (values[row] + F::ONE)
                });
            weight * coefficient
        })
        .collect();
    let cols = equality_table(column_point);
    SumClaimGf::new(shape, vec![(rows, cols)], target + F::ONE)
}

/// Sum the row exponents for each column, visiting the witness bits once for
/// all of the integer lifts.
fn integer_folds<const N: usize>(
    witness: &Packed,
    shape: Shape,
    weights: &[Vec<u128>; N],
) -> Vec<[u128; N]> {
    integer_folds_prefix(witness, shape, weights, shape.columns())
}

fn integer_folds_prefix<const N: usize>(
    witness: &Packed,
    shape: Shape,
    weights: &[Vec<u128>; N],
    columns: usize,
) -> Vec<[u128; N]> {
    let words = shape.rows() / 64;
    if crate::multicore::current_num_threads() == 1 && columns >= 16 {
        const NIBBLE_BITS: usize = 4;
        const NIBBLES: usize = u64::BITS as usize / NIBBLE_BITS;
        const ENTRIES: usize = 1 << NIBBLE_BITS;
        let mut sums = vec![[0; N]; columns];
        let mut tables = [[[0; N]; ENTRIES]; NIBBLES];
        for word in 0..words {
            for (nibble, table) in tables.iter_mut().enumerate() {
                let first_row = word * u64::BITS as usize + nibble * NIBBLE_BITS;
                for i in 0..NIBBLE_BITS {
                    let addend = weights.each_ref().map(|v| v[first_row + i]);
                    for mask in 0..1 << i {
                        table[mask | (1 << i)] =
                            std::array::from_fn(|fold| table[mask][fold] + addend[fold]);
                    }
                }
            }
            for (column, sum) in sums.iter_mut().enumerate() {
                let mut selected = witness.words[column * words + word];
                for table in &tables {
                    let mask = selected as usize & (ENTRIES - 1);
                    for (sum, &addend) in sum.iter_mut().zip(&table[mask]) {
                        *sum += addend;
                    }
                    selected >>= NIBBLE_BITS;
                }
            }
        }
        return sums;
    }
    (0..columns)
        .into_par_iter()
        .map(|column| {
            let mut sums = [0; N];
            for (word, &bits) in witness.words[column * words..][..words].iter().enumerate() {
                let offset = word * 64;
                let mut bits = bits;
                while bits != 0 {
                    let row = offset + bits.trailing_zeros() as usize;
                    for (sum, weights) in sums.iter_mut().zip(weights) {
                        *sum += weights[row];
                    }
                    bits &= bits - 1;
                }
            }
            sums
        })
        .collect()
}

/// Decompose a Pallas residue in the radix used by the integer BitZ folds.
/// Their exact integer row sums can be recombined with these radix powers.
pub(super) fn digits(value: Fp) -> [u128; ARITHMETIC_FOLDS] {
    let repr = value.to_repr();
    let lo = u128::from_le_bytes(repr[..16].try_into().unwrap());
    let hi = u128::from_le_bytes(repr[16..].try_into().unwrap());
    let bits = OPENING_RADIX.trailing_zeros();
    let mask = OPENING_RADIX - 1;
    [
        lo & mask,
        ((lo >> bits) | (hi << (128 - bits))) & mask,
        hi >> (2 * bits - 128),
    ]
}

struct Powers([[F; 256]; 16]);

const ROW_POWER_WINDOW: usize = 12;
const ROW_IMAGE_BITS: usize = OPENING_RADIX.trailing_zeros() as usize;
const ROW_POWER_WINDOWS: usize = ROW_IMAGE_BITS.div_ceil(ROW_POWER_WINDOW);

// A row exponent is a single limb. Use wider windows for these frequent
// powers and keep the byte table for full-width exponents.
static ROW_POWERS: LazyLock<[Vec<F>; ROW_POWER_WINDOWS]> = LazyLock::new(|| {
    let mut base = F::from_bits(2);
    std::array::from_fn(|window| {
        let width = (ROW_IMAGE_BITS - window * ROW_POWER_WINDOW).min(ROW_POWER_WINDOW);
        let mut value = F::ONE;
        let table = (0..1 << width)
            .map(|_| {
                let entry = value;
                value *= base;
                entry
            })
            .collect();
        base = value;
        table
    })
});

impl Powers {
    fn new() -> Self {
        // X generates the multiplicative group of this polynomial field.
        // The test below checks all nine prime factors of its order.
        let mut power = F::from_bits(2);
        Self(std::array::from_fn(|_| {
            let mut element = F::ONE;
            std::array::from_fn(|i| {
                let current = element;
                element *= power;
                if i == 255 {
                    power = element;
                }
                current
            })
        }))
    }

    fn row_image(&self, exponent: u128) -> F {
        if exponent >= OPENING_RADIX {
            return self.at(exponent);
        }
        let tables = &*ROW_POWERS;
        let mask = (1 << ROW_POWER_WINDOW) - 1;
        let [a, b, c, d, e, f, g, h] = std::array::from_fn(|i| {
            tables[i][((exponent >> (ROW_POWER_WINDOW * i)) & mask) as usize]
        });
        ((a * b) * (c * d)) * ((e * f) * (g * h))
    }

    fn word_image(&self, exponent: u64) -> F {
        let tables = &*ROW_POWERS;
        let mask = (1 << ROW_POWER_WINDOW) - 1;
        let [a, b, c, d, e, f] = std::array::from_fn(|i| {
            tables[i][((exponent >> (ROW_POWER_WINDOW * i)) & mask) as usize]
        });
        ((a * b) * (c * d)) * (e * f)
    }

    fn at(&self, exponent: u128) -> F {
        exponent
            .to_le_bytes()
            .iter()
            .zip(&self.0)
            .rev()
            .skip_while(|(&byte, _)| byte == 0)
            .fold(F::ONE, |total, (&byte, table)| total * table[byte as usize])
    }
}

enum Wire<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

impl Wire<'_> {
    fn new() -> Self {
        Self::Prove(Vec::new())
    }
}

pub(super) struct Exchange<'a> {
    pub(super) transcript: Blake3Transcript,
    wire: Wire<'a>,
    compact_work: bool,
}

impl Exchange<'_> {
    fn message<const LEN: usize>(
        &mut self,
        produce: impl FnOnce() -> [u8; LEN],
    ) -> Option<[u8; LEN]> {
        let message = match &mut self.wire {
            Wire::Prove(bytes) => {
                let message = produce();
                bytes.extend_from_slice(&message);
                message
            }
            Wire::Verify(bytes) => {
                let (message, rest) = bytes.split_at_checked(LEN)?;
                *bytes = rest;
                message.try_into().ok()?
            }
        };
        self.transcript.absorb_slice(&message);
        Some(message)
    }

    fn field(&mut self, produce: impl FnOnce() -> F) -> Option<F> {
        self.message(|| produce().to_bytes()).map(F::from_bytes)
    }

    fn integer(&mut self, width: usize, produce: impl FnOnce() -> u128) -> Option<u128> {
        let mut bytes = [0; size_of::<u128>()];
        match &mut self.wire {
            Wire::Prove(proof) => {
                bytes = produce().to_le_bytes();
                if bytes[width..].iter().any(|&byte| byte != 0) {
                    return None;
                }
                proof.extend_from_slice(&bytes[..width]);
            }
            Wire::Verify(proof) => {
                let (message, rest) = proof.split_at_checked(width)?;
                bytes[..width].copy_from_slice(message);
                *proof = rest;
            }
        }
        self.transcript.absorb_slice(&bytes[..width]);
        Some(u128::from_le_bytes(bytes))
    }

    pub(super) fn challenge(&mut self, coordinates: usize) -> Option<Vec<F>> {
        // Match the previous opening's local work for a challenge block.
        // The optimistic algebraic term is bounded by 3k / 2^128.
        let bits = (3 * coordinates - 1).ilog2() + 1;
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let nonce = self.transcript.grind(bits);
                if self.compact_work {
                    // The local challenge work is small enough for a u16 nonce.
                    // The transcript still absorbs the nonce as a u64.
                    bytes.extend_from_slice(&u16::try_from(nonce).ok()?.to_le_bytes());
                } else {
                    bytes.extend_from_slice(&nonce.to_le_bytes());
                }
            }
            Wire::Verify(bytes) => {
                let nonce = if self.compact_work {
                    let (nonce, rest) = bytes.split_at_checked(2)?;
                    *bytes = rest;
                    u64::from(u16::from_le_bytes(nonce.try_into().ok()?))
                } else {
                    let (nonce, rest) = bytes.split_at_checked(8)?;
                    *bytes = rest;
                    u64::from_le_bytes(nonce.try_into().ok()?)
                };
                self.transcript.check_work(nonce, bits)?;
            }
        };
        Some(self.transcript.fields(coordinates))
    }

    pub(super) fn scalar(&mut self) -> Option<F> {
        Some(self.challenge(1)?[0])
    }

    fn into_bytes(self) -> Vec<u8> {
        match self.wire {
            Wire::Prove(bytes) => bytes,
            Wire::Verify(_) => unreachable!(),
        }
    }

    fn remaining(&self) -> &[u8] {
        match self.wire {
            Wire::Prove(_) => unreachable!(),
            Wire::Verify(bytes) => bytes,
        }
    }

    fn context(&mut self) -> [u8; 32] {
        let mut context = [0; 32];
        self.transcript.fill_sampling_bytes(&mut context);
        context
    }
}

/// Lookup tables for a binary linear form in groups of eight coefficients.
struct BitLinearMap(Vec<[F; 256]>);

impl BitLinearMap {
    fn new(coefficients: &[F]) -> Self {
        Self(
            coefficients
                .chunks(8)
                .map(|bits| {
                    let mut table = [F::ZERO; 256];
                    for (i, &bit) in bits.iter().enumerate() {
                        let n = 1 << i;
                        for j in 0..n {
                            table[j + n] = table[j] + bit;
                        }
                    }
                    // The short final group has no coefficients for higher bits.
                    for i in (1 << bits.len())..table.len() {
                        table[i] = table[i % (1 << bits.len())];
                    }
                    table
                })
                .collect(),
        )
    }

    fn at(&self, offset: usize, mask: &[u8]) -> F {
        mask.iter()
            .zip(&self.0[offset..])
            .fold(F::ZERO, |sum, (&byte, table)| sum + table[byte as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_image_generator() {
        let generator = F::from_bits(2);
        let powers = Powers::new();
        for prime in [3, 5, 17, 257, 641, 65537, 274177, 6700417, 67280421310721] {
            let x = u128::MAX / prime;
            assert_ne!(generator.pow(x), F::ONE);
            assert_eq!(powers.at(x), generator.pow(x));
        }
        for exponent in [
            0,
            1,
            1 << ROW_POWER_WINDOW,
            OPENING_RADIX - 1,
            OPENING_RADIX,
        ] {
            assert_eq!(powers.row_image(exponent), generator.pow(exponent));
        }
        assert_eq!(powers.at(0), F::ONE);
        assert_eq!(powers.at(u128::MAX), F::ONE);
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn opens_integer_and_binary_claims_against_one_commitment() {
        check_paired_opening(None, false, false, false);
    }

    #[test]
    fn opens_integer_and_binary_claims_with_opening_masks() {
        check_paired_opening(Some(256), false, false, false);
        check_paired_opening(Some(1024), false, false, false);
    }

    #[test]
    fn opens_with_a_masked_sumcheck_and_trace_packing() {
        check_paired_opening(Some(256), true, false, false);
    }

    #[test]
    fn opens_with_masked_gkr_products() {
        check_paired_opening(Some(256), true, true, false);
    }

    #[test]
    fn opens_with_private_integer_folds_and_recomposition() {
        check_paired_opening(Some(256), true, true, true);
        // The mask words spill into an extra opening column here.
        check_paired_opening(Some(1000), true, true, true);
    }

    fn check_paired_opening(
        active_words: Option<usize>,
        mask_binary: bool,
        mask_gkr: bool,
        private: bool,
    ) {
        let shape = if private {
            Shape::new(13, 4).unwrap()
        } else {
            Shape::new(7, 10).unwrap()
        };
        let binary_masks = mask_binary.then(|| {
            let bits = active_words.unwrap() << PACKING_LOG;
            let layout = BinaryMasks::new(bits, shape, mask_gkr, None);
            if private {
                layout.with_private_folds(
                    masked_pallas_folds::Layout::new(shape, bits, false, None).unwrap(),
                    shape,
                )
            } else {
                layout
            }
        });
        let committed_words = binary_masks
            .map(BinaryMasks::committed_words)
            .or(active_words);
        let opening_shape = binary_masks
            .and_then(BinaryMasks::private_folds)
            .map_or(shape, masked_pallas_folds::Layout::opening_shape);
        let policy = Policy::new(
            opening_shape.log_packed_len(),
            [4, 5],
            0,
            4,
            committed_words,
        )
        .unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        let words = active_words.map_or(witness.words.len(), |n| 2 * n);
        for (i, word) in witness.words[..words].iter_mut().enumerate() {
            *word = (i as u64).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let padded = binary_masks
            .and_then(BinaryMasks::private_folds)
            .map(|layout| layout.pad(&witness).unwrap().witness);
        let active_witness = padded.as_ref().unwrap_or(&witness);
        let committed = CommittedWitness::new(&policy, active_witness, binary_masks).unwrap();
        if active_words.is_some() {
            let rerandomized =
                CommittedWitness::new(&policy, active_witness, binary_masks).unwrap();
            assert_ne!(committed.root().0, rerandomized.root().0);
        }
        let binding = committed.binding(&policy);
        let statement = Opening {
            shape,
            policy: &policy,
            root: committed.root(),
            binding: &binding,
            context: [37; 32],
            compact_work: false,
            binary_masks,
            binary_circuit: None,
        };
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..shape.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let binary = || {
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; opening_shape.columns()];
            columns[9] = F::from_bits(57);
            columns[11] = F::from_bits(17);
            let expected = columns.iter().take(shape.columns()).enumerate().fold(
                F::ZERO,
                |sum, (col, &value)| {
                    sum + rows
                        .iter()
                        .enumerate()
                        .fold(F::ZERO, |acc, (row, &weight)| {
                            if witness.bit(col * shape.rows() + row) {
                                acc + value * weight
                            } else {
                                acc
                            }
                        })
                },
            );
            SumClaimGf::new(opening_shape, vec![(rows, columns)], expected).unwrap()
        };
        let expected = weights.each_ref().map(|rows| {
            (0..shape.columns())
                .map(|col| {
                    rows.iter()
                        .enumerate()
                        .filter(|(row, _)| witness.bit(col * shape.rows() + row))
                        .map(|(_, &weight)| weight)
                        .sum()
                })
                .collect::<Vec<_>>()
        });
        let columns: Vec<_> = (0..shape.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        let arithmetic = ArithmeticClaim {
            rows: &weights,
            columns: &columns,
            value: recompose(&expected, &columns),
            pallas_masks: &[],
        };
        let mut proof = statement
            .prove(
                &arithmetic,
                Some(binary()),
                &witness,
                padded.as_ref(),
                &committed,
            )
            .unwrap();
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_some());
        assert!(statement.verify(&arithmetic, None, &proof).is_none());
        let wrong = ArithmeticClaim {
            value: arithmetic.value + Fp::ONE,
            ..arithmetic
        };
        assert!(statement.verify(&wrong, Some(binary()), &proof).is_none());
        let other = active_words
            .is_none()
            .then_some(1 << shape.log_packed_len());
        let other_policy =
            Policy::new(opening_shape.log_packed_len(), [4, 5], 0, 4, other).unwrap();
        let other = Opening {
            policy: &other_policy,
            binary_circuit: None,
            ..statement
        };
        assert!(other.verify(&arithmetic, Some(binary()), &proof).is_none());

        proof.reduction[0] ^= 1;
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_none());
        proof.reduction[0] ^= 1;
        if private {
            let carries = ARITHMETIC_FOLDS * shape.columns() * size_of::<u128>();
            proof.reduction[carries] ^= 1;
            assert!(statement
                .verify(&arithmetic, Some(binary()), &proof)
                .is_none());
            proof.reduction[carries] ^= 1;
        }
        *proof.opening.last_mut().unwrap() ^= 1;
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_none());
    }
}
