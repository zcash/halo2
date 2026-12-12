//! The BitZ reduction authenticates the integer folds with GKR. The
//! arithmetic and binary circuit claims share one BEEP opening.

mod beep;
mod commitment;
pub(super) mod deferred;
pub(super) mod fp64_opening;
mod gkr;
pub(super) mod integer_folds;
pub(super) mod masked_pallas_folds;
mod prime_fingerprints;
pub(super) mod recursion_api;
mod ring_switch;
mod sparse_lift;
mod trace_packing;

use pasta_curves::pallas::Base as Fp;

pub(super) use self::beep::{Binding, Policy};
pub(super) use self::gkr::transcript_masks::{
    Affine as MaskedValue, Layout as CircuitMasks, State as MaskState,
};
#[cfg(test)]
pub(super) use self::ring_switch::UNCHECKED_PROVER as UNCHECKED_BIT_CLAIM;
pub(super) use self::sparse_lift::SparseLift;
use self::{
    beep::PackedClaim,
    commitment::{Hash, Oracle},
    integer_folds::{integer_reduction, recompose},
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
        // EXPERIMENT (verifier prep, A6): the old limit was 25. The lift
        // needs only the bound on the rows below. BEEP has its own limit.
        (rows_log >= PACKING_LOG
            && rows_log.checked_add(columns_log)? <= 27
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

    /// Whether these witness bits satisfy the claim. Mask terms are not included.
    #[cfg(test)]
    pub(super) fn holds(&self, witness: &Packed) -> bool {
        let mut sum = F::ZERO;
        for (rows, columns) in &self.terms {
            for (column, &weight) in columns.iter().enumerate() {
                for (row, &coefficient) in rows.iter().enumerate() {
                    if witness.bit(column * rows.len() + row) {
                        sum += weight * coefficient;
                    }
                }
            }
        }
        sum == self.target
    }

    /// EXPERIMENT (GF rows): give the target and, for each column, the row
    /// weights of the first term that covers only this column with the
    /// column weight one. Another stage can add a claim on these bits.
    pub(super) fn unit_columns(&mut self) -> (Vec<Option<&mut [F]>>, &mut F) {
        let width = self.terms.first().map_or(0, |(_, columns)| columns.len());
        let mut rows: Vec<Option<&mut [F]>> = (0..width).map(|_| None).collect();
        for (weights, columns) in &mut self.terms {
            let mut nonzero = columns.iter().enumerate().filter(|(_, w)| **w != F::ZERO);
            if let (Some((column, weight)), None) = (nonzero.next(), nonzero.next()) {
                if *weight == F::ONE && rows[column].is_none() {
                    rows[column] = Some(weights);
                }
            }
        }
        (rows, &mut self.target)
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
    /// EXPERIMENT (masked last proof): the masks of the product rows.
    rows: Option<CircuitMasks>,
    /// EXPERIMENT (masked last proof): the masks of the exponent rows.
    exps: Option<CircuitMasks>,
    /// EXPERIMENT (masked last proof): the masks of the Keccak GKR.
    keccak: Option<super::proof::keccak::masked::Layout>,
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
            rows: None,
            exps: None,
            keccak: None,
            private_folds: None,
        }
    }

    /// EXPERIMENT (masked last proof): add the masks of the blocks that
    /// follow the bit gates. Only a layout that masks the gates takes them.
    pub(super) fn with_blocks(mut self, relation: &super::BinaryCircuit) -> Self {
        if self.circuit.is_some() && !relation.gf_rows.is_empty() {
            self.rows = Some(super::proof::gf_rows::masked::layout(relation));
        }
        if self.circuit.is_some() && !relation.gf_exps.is_empty() {
            self.exps = Some(super::proof::gf_exp::masked::layout(relation));
        }
        if self.circuit.is_some() && !relation.keccak.is_empty() {
            self.keccak = Some(super::proof::keccak::masked::Layout::new(relation));
        }
        self
    }

    /// EXPERIMENT (sparse lift): the masked GKR runs on the grid of the lift.
    pub(super) fn with_lift_shape(mut self, lift: Shape) -> Self {
        self.gkr = self.gkr.map(|_| gkr::MaskLayout::new(lift));
        self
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

    pub(super) fn with_fp64(mut self, layout: fp64_opening::Layout) -> Self {
        self.witness_words = layout.end_word();
        self.gkr = Some(layout.gkr_layout());
        self
    }

    pub(super) fn private_folds(self) -> Option<masked_pallas_folds::Layout> {
        self.private_folds
    }

    pub(super) fn committed_words(self) -> usize {
        self.witness_words + self.affine_words() + 2 * self.rounds + trace_packing::MASK_WORDS
    }

    fn gkr_words(self) -> usize {
        self.gkr.map_or(0, gkr::MaskLayout::words)
    }

    fn affine_words(self) -> usize {
        self.gkr_words() + self.circuit.map_or(0, CircuitMasks::words) + self.block_words()
    }

    /// EXPERIMENT (masked last proof): the mask words of the blocks that
    /// follow the bit gates.
    fn block_words(self) -> usize {
        self.rows.map_or(0, CircuitMasks::words)
            + self.exps.map_or(0, CircuitMasks::words)
            + self.keccak.map_or(0, |layout| layout.words())
    }

    pub(super) fn masks_circuit(self) -> bool {
        self.circuit.is_some()
    }

    fn sample(self) -> Option<Vec<F>> {
        let mut masks = beep::random_fields(self.committed_words() - self.witness_words - 1)?;
        if let Some(layout) = self.gkr {
            layout.prepare(&mut masks);
        }
        let mut start = self.gkr_words();
        if let Some(layout) = self.circuit {
            layout.prepare(&mut masks[start..]);
            start += layout.words();
        }
        // EXPERIMENT (masked last proof): the triples of the product rows
        // and of the exponent rows.
        for layout in [self.rows, self.exps].into_iter().flatten() {
            layout.prepare(&mut masks[start..]);
            start += layout.words();
        }
        if let Some(layout) = self.keccak {
            layout.prepare(&mut masks[start..]);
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
    /// EXPERIMENT (sparse lift): the lift uses the compact vector when set.
    pub(super) sparse: Option<&'a SparseLift>,
}

pub(super) struct MaskedCircuit<'a> {
    pub(super) relation: &'a super::BinaryCircuit,
    pub(super) start: usize,
    pub(super) separated: Option<&'a super::circuit::relation::SeparatedBinary>,
    pub(super) operands: Option<&'a [[bool; 2]]>,
    /// EXPERIMENT (masked last proof): the witness, for the blocks that
    /// follow the bit gates. Only the prover has it.
    pub(super) witness: Option<&'a Packed>,
}

impl Opening<'_> {
    fn opening_shape(&self) -> Shape {
        self.binary_masks
            .and_then(BinaryMasks::private_folds)
            .map_or(self.shape, masked_pallas_folds::Layout::opening_shape)
    }

    /// The grid of the integer folds and the product trees.
    fn lift_shape(&self) -> Shape {
        self.sparse.map_or(self.shape, |lift| lift.shape)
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
        let gates = layout.circuit?;
        let pads = masks.map(|masks| &masks[layout.gkr_words()..layout.affine_words()]);
        let prover = circuit
            .operands
            .zip(pads.map(|pads| &pads[..gates.words()]));
        let shape = self.opening_shape();
        let mut claim = super::proof::binary_sumcheck::masked_circuit(
            exchange, circuit, &shape, gates, prover,
        )?;
        let mut coefficients = vec![F::ZERO; layout.gkr_words()];
        coefficients.append(&mut claim.mask_weights);
        // EXPERIMENT (masked last proof): each block that follows the bit
        // gates adds its claim on the bits and the weights of its masks.
        // A circuit with a block and a layout without its masks fails here.
        let relation = circuit.relation;
        let mut start = gates.words();
        if relation.gf_rows.is_empty() == layout.rows.is_some()
            || relation.gf_exps.is_empty() == layout.exps.is_some()
            || relation.keccak.is_empty() == layout.keccak.is_some()
        {
            return None;
        }
        if let Some(rows) = layout.rows {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + rows.words()]));
            coefficients.extend(super::proof::gf_rows::masked::reduce(
                exchange, circuit, &shape, rows, prover, &mut claim,
            )?);
            start += rows.words();
        }
        if let Some(exps) = layout.exps {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + exps.words()]));
            coefficients.extend(super::proof::gf_exp::masked::reduce(
                exchange, circuit, &shape, exps, prover, &mut claim,
            )?);
            start += exps.words();
        }
        if let Some(keccak) = layout.keccak {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + keccak.words()]));
            coefficients.extend(super::proof::keccak::masked::reduce(
                exchange, circuit, &shape, keccak, prover, &mut claim,
            )?);
        }
        claim.mask_weights = coefficients;
        Some(Some(claim))
    }

    fn exchange<'a>(&self, domain: &str, wire: Wire<'a>) -> Exchange<'a> {
        let mut transcript = self.policy.transcript(domain);
        transcript.absorb_slice(&self.context);
        transcript.absorb_slice(&self.root.0);
        self.binding.absorb(&mut transcript);
        transcript.absorb_slice(&self.shape.frame());
        transcript.absorb_slice(&self.policy.frame());
        if self.compact_work {
            transcript.absorb_slice(b"compact opening work v1");
        }
        if let Some(lift) = self.sparse {
            transcript.absorb_slice(b"sparse lift v1");
            transcript.absorb_slice(lift.frame());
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
            if layout.joins_trees(self.lift_shape()) {
                transcript.absorb_slice(b"joint private fold products v1");
            }
        }
        Exchange {
            transcript,
            wire,
            compact_work: self.compact_work,
            gkr_coefficients: self.policy.gkr_coefficients(),
        }
    }

    pub(super) fn prove(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        compact: Option<&Packed>,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        let mut exp_mark = stage_marker();
        let mut reduction = self.exchange("Halo2 BitZ product reduction v2", Wire::new());
        let gkr = self
            .binary_masks
            .and_then(|masks| masks.gkr)
            .map(|layout| (layout, committed.binary_masks.as_deref()));
        // The sparse lift runs on the compact vector and its own grid.
        let (shape, bits) = match (self.sparse, compact) {
            (Some(lift), Some(compact)) => (lift.shape, compact),
            (None, None) => (self.shape, witness),
            _ => return None,
        };
        let arithmetic =
            if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
                masked_pallas_folds::reduce(
                    &mut reduction,
                    layout,
                    shape,
                    arithmetic,
                    Some(masked_pallas_folds::Prover {
                        data: bits,
                        padded: padded?,
                        masks: committed.binary_masks.as_deref()?,
                    }),
                    self.sparse,
                )?
            } else {
                integer_reduction(&mut reduction, shape, arithmetic.rows, Some(bits), gkr)?.0
            };
        let link = reduction.link();
        let reduction = reduction.into_bytes();
        exp_mark("lift (integer folds + product trees)");
        self.prove_opening(
            arithmetic, binary, witness, padded, committed, reduction, link,
        )
    }

    /// The fp64 reduction has its own grid rule (a prefix of the columns).
    /// An opening with a sparse lift does not use it.
    pub(super) fn prove_fp64(
        &self,
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        witness: &Packed,
        padded: &Packed,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        if self.sparse.is_some() {
            return None;
        }
        let mut exp_mark = stage_marker();
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::new());
        let arithmetic = fp64_opening::reduce(
            &mut reduction,
            layout,
            claim,
            Some(fp64_opening::Prover {
                data: witness,
                padded,
                masks: committed.binary_masks.as_deref()?,
            }),
        )?;
        let link = reduction.link();
        let reduction = reduction.into_bytes();
        exp_mark("lift (fp64 folds + fingerprints + product trees)");
        self.prove_opening(
            arithmetic,
            None,
            witness,
            Some(padded),
            committed,
            reduction,
            link,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn prove_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        committed: &CommittedWitness,
        reduction: Vec<u8>,
        link: Option<[u8; 32]>,
    ) -> Option<PairedProof> {
        let mut exp_mark = stage_marker();
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::new());
        opening.absorb_reduction(&reduction, link);
        let binary = self
            .masked_binary_claim(&mut opening, committed.binary_masks.as_deref())?
            .or(binary);
        exp_mark("binary gates (masked)");
        let claim = match self.sparse {
            Some(lift) => lift.batch(&mut opening, self.opening_shape(), arithmetic, binary)?,
            None => batch(&mut opening, arithmetic, binary),
        };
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
            // EXPERIMENT (deferred claims): the prover also sends the weight.
            None => ring_switch::reduce_with(
                &mut opening,
                self.shape,
                claim,
                Some(witness),
                self.defers(),
            )?,
        };
        exp_mark("ring switch");
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        let proof = beep::prove(self.policy, claim, &committed.message, &committed.oracle)?;
        exp_mark("beep opening");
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
        // EXPERIMENT (deferred claims): run the core, then settle its claim.
        if self.defers() {
            return self.verify_split(arithmetic, binary, proof);
        }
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
                masked_pallas_folds::reduce(
                    &mut reduction,
                    layout,
                    self.lift_shape(),
                    arithmetic,
                    None,
                    self.sparse,
                )?
            } else {
                let shape = self.lift_shape();
                let (claim, folds) =
                    integer_reduction(&mut reduction, shape, arithmetic.rows, None, gkr)?;
                if recompose(&folds, arithmetic.columns) != arithmetic.value {
                    return None;
                }
                claim
            };
        if !reduction.remaining().is_empty() {
            return None;
        }
        let link = reduction.link();
        self.verify_opening(arithmetic, binary, proof, link)
    }

    pub(super) fn verify_fp64(
        &self,
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        proof: &PairedProof,
    ) -> Option<()> {
        if self.sparse.is_some() {
            return None;
        }
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::Verify(&proof.reduction));
        let arithmetic = fp64_opening::reduce(&mut reduction, layout, claim, None)?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        let link = reduction.link();
        self.verify_opening(arithmetic, None, proof, link)
    }

    fn verify_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
        link: Option<[u8; 32]>,
    ) -> Option<()> {
        super::counters::phase(super::counters::Phase::RingSwitch);
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.absorb_reduction(&proof.reduction, link);
        let binary = super::counters::scope(super::counters::Phase::BinaryGates, || {
            self.masked_binary_claim(&mut opening, None)
        })?
        .or(binary);
        let claim = match self.sparse {
            Some(lift) => lift.batch(&mut opening, self.opening_shape(), arithmetic, binary)?,
            None => batch(&mut opening, arithmetic, binary),
        };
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

/// EXPERIMENT: print the time of each part of the opening when
/// `HALO2_FULL_BITZ_TRACE` is set. Each call starts the next part.
fn stage_marker() -> impl FnMut(&str) {
    let on = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
    let mut start = std::time::Instant::now();
    move |name: &str| {
        if on {
            eprintln!(
                "  opening_part {name} ms={:.3}",
                start.elapsed().as_secs_f64() * 1e3
            );
        }
        start = std::time::Instant::now();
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
    /// EXPERIMENT (verifier prep, A2): a GKR round sends two coefficients.
    gkr_coefficients: bool,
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
        // An empty block samples nothing and needs no work.
        if coordinates == 0 {
            return Some(Vec::new());
        }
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

    /// EXPERIMENT (recursion transcript): a digest of this exchange, for
    /// the next exchange. The chained transcript gives it with one output.
    /// The running transcript gives `None`.
    fn link(&mut self) -> Option<[u8; 32]> {
        self.transcript.is_chained().then(|| self.context())
    }

    /// Bind the product reduction into this exchange: its digest, or all
    /// its bytes when there is no digest.
    fn absorb_reduction(&mut self, reduction: &[u8], link: Option<[u8; 32]>) {
        match &link {
            Some(digest) => self.transcript.absorb_slice(digest),
            None => self.transcript.absorb_slice(reduction),
        }
    }
}

/// EXPERIMENT (masked last proof): an exchange for the test of one block.
#[cfg(test)]
impl<'a> Exchange<'a> {
    /// The side of the prover, or the side of the verifier with the bytes.
    pub(super) fn for_test(domain: &str, proof: Option<&'a [u8]>) -> Self {
        Self {
            transcript: Blake3Transcript::with_domain(domain),
            wire: proof.map_or_else(Wire::new, Wire::Verify),
            compact_work: false,
            gkr_coefficients: false,
        }
    }

    /// The bytes that the prover sent.
    pub(super) fn sent(self) -> Vec<u8> {
        self.into_bytes()
    }

    /// The verifier read all bytes.
    pub(super) fn is_at_end(&self) -> bool {
        self.remaining().is_empty()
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
mod opening_tests {
    use ff::Field;

    use super::*;

    #[test]
    fn an_empty_challenge_block_needs_no_work() {
        let mut exchange = Exchange {
            transcript: Blake3Transcript::with_domain("empty challenge test"),
            wire: Wire::new(),
            compact_work: false,
            gkr_coefficients: false,
        };
        assert_eq!(exchange.challenge(0), Some(Vec::new()));
        assert!(exchange.into_bytes().is_empty());
    }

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
                    masked_pallas_folds::Layout::new(
                        shape,
                        shape,
                        shape.log_bits(),
                        bits,
                        false,
                        None,
                    )
                    .unwrap(),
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
            sparse: None,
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
                None,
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

    /// EXPERIMENT (sparse lift): the lift opens the read blocks. A changed
    /// bit in a read block must fail. A changed bit in an unread block has
    /// no effect on the Pallas claim.
    #[test]
    fn sparse_lift_opens_the_read_blocks_only() {
        for binary_columns in [&[(9, 57), (11, 17)][..], &[(0, 57)][..], &[][..]] {
            check_sparse_opening(binary_columns);
        }
    }

    fn check_sparse_opening(binary_columns: &[(usize, u128)]) {
        let shape = Shape::new(9, 8).unwrap();
        let slots = [(100, 300), (5000, 64), (70000, 255), (70255, 3)];
        let lift = SparseLift::new(shape, slots.into_iter(), |_| true).unwrap();
        let grid = lift.shape();
        assert_eq!((grid.log_rows(), lift.blocks()), (7, 8));
        assert_eq!(lift.compact_bit(70255), Some(7 * 128 + 70255 % 128));
        assert_eq!(lift.compact_bit(30000), None);
        let policy = Policy::new(shape.log_packed_len(), [4, 5], 0, 4, None).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words.iter_mut().enumerate() {
            *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..grid.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let columns: Vec<_> = (0..grid.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        // The Pallas value of the compact vector of a witness.
        let value = |witness: &Packed| {
            let compact = lift.compact(witness, grid.log_bits());
            let folds = weights.each_ref().map(|rows| {
                (0..grid.columns())
                    .map(|col| {
                        rows.iter()
                            .enumerate()
                            .filter(|(row, _)| compact.bit(col * grid.rows() + row))
                            .map(|(_, &weight)| weight)
                            .sum()
                    })
                    .collect::<Vec<_>>()
            });
            recompose(&folds, &columns)
        };
        let binary = |witness: &Packed| {
            if binary_columns.is_empty() {
                return None;
            }
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; shape.columns()];
            let mut expected = F::ZERO;
            for &(col, weight) in binary_columns {
                columns[col] = F::from_bits(weight);
                for (row, &row_weight) in rows.iter().enumerate() {
                    if witness.bit(col * shape.rows() + row) {
                        expected += F::from_bits(weight) * row_weight;
                    }
                }
            }
            SumClaimGf::new(shape, vec![(rows, columns)], expected)
        };
        // Commit to `opened` and prove that its Pallas value is `claimed`.
        let run = |opened: &Packed, claimed: Fp, sparse: bool| {
            let committed = CommittedWitness::new(&policy, opened, None).unwrap();
            let binding = committed.binding(&policy);
            let statement = Opening {
                shape,
                policy: &policy,
                root: committed.root(),
                binding: &binding,
                context: [37; 32],
                compact_work: false,
                binary_masks: None,
                binary_circuit: None,
                sparse: Some(&lift),
            };
            let arithmetic = ArithmeticClaim {
                rows: &weights,
                columns: &columns,
                value: claimed,
                pallas_masks: &[],
            };
            let compact = lift.compact(opened, grid.log_bits());
            let proof = statement
                .prove(
                    &arithmetic,
                    binary(opened),
                    opened,
                    None,
                    Some(&compact),
                    &committed,
                )
                .unwrap();
            let verifier = Opening {
                sparse: sparse.then_some(&lift),
                ..statement
            };
            verifier
                .verify(&arithmetic, binary(opened), &proof)
                .is_some()
        };
        let honest = value(&witness);
        assert!(run(&witness, honest, true));
        assert!(!run(&witness, honest + Fp::ONE, true));
        // The verifier must use the same block list.
        assert!(!run(&witness, honest, false));

        // Bit 120 is in the first slot. The old value must fail.
        let mut changed = Packed {
            words: witness.words.clone(),
        };
        changed.words[1] ^= 1 << 56;
        assert_ne!(value(&changed), honest);
        assert!(!run(&changed, honest, true));
        assert!(run(&changed, value(&changed), true));

        // Bit 30000 is in an unread block. The Pallas value does not change.
        let mut unread = Packed {
            words: witness.words.clone(),
        };
        unread.words[30000 / 64] ^= 1 << (30000 % 64);
        assert_eq!(value(&unread), honest);
        assert!(run(&unread, honest, true));
    }

    /// EXPERIMENT (sparse lift): the same checks with private integer
    /// folds, for joined product trees and for separate product trees.
    #[test]
    fn sparse_lift_opens_the_read_blocks_with_private_folds() {
        check_sparse_private_opening(11, true);
        check_sparse_private_opening(7, false);
    }

    fn check_sparse_private_opening(block_log: usize, joined: bool) {
        const WORDS: usize = 600;
        let shape = Shape::new(13, 5).unwrap();
        let bits = WORDS << PACKING_LOG;
        // The last slot is in the block where the pads start.
        let slots = [
            (100, 300),
            (5000, 64),
            (70000, 255),
            (70255, 3),
            (76700, 64),
        ];
        let lift = SparseLift::new(shape, slots.into_iter(), |grid| {
            grid.log_rows() == block_log
        })
        .unwrap();
        let grid = lift.shape();
        let private =
            masked_pallas_folds::Layout::new(shape, grid, grid.log_bits(), bits, false, None)
                .unwrap();
        assert_eq!(private.joins_trees(grid), joined);
        assert_eq!(lift.compact_bit(bits).is_some(), block_log == 11);
        let binary_masks =
            BinaryMasks::new(bits, shape, true, None).with_private_folds(private, grid);
        let opening_shape = private.opening_shape();
        let policy = Policy::new(
            opening_shape.log_packed_len(),
            [4, 5],
            0,
            4,
            Some(binary_masks.committed_words()),
        )
        .unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words[..2 * WORDS].iter_mut().enumerate() {
            *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..grid.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let columns: Vec<_> = (0..grid.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        let value = |witness: &Packed| {
            let compact = lift.compact(witness, grid.log_bits());
            let folds = weights.each_ref().map(|rows| {
                (0..grid.columns())
                    .map(|col| {
                        rows.iter()
                            .enumerate()
                            .filter(|(row, _)| compact.bit(col * grid.rows() + row))
                            .map(|(_, &weight)| weight)
                            .sum()
                    })
                    .collect::<Vec<_>>()
            });
            recompose(&folds, &columns)
        };
        let binary = |witness: &Packed| {
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; opening_shape.columns()];
            let mut expected = F::ZERO;
            // These columns hold no pad bits.
            for (col, weight) in [(0, 57), (3, 17)] {
                columns[col] = F::from_bits(weight);
                for (row, &row_weight) in rows.iter().enumerate() {
                    if witness.bit(col * shape.rows() + row) {
                        expected += F::from_bits(weight) * row_weight;
                    }
                }
            }
            SumClaimGf::new(opening_shape, vec![(rows, columns)], expected)
        };
        // Commit to `opened`. The prover claims the Pallas value `proved`.
        // The verifier checks the value `checked`. Return `None` when the
        // prover cannot make a proof.
        let run = |opened: &Packed, proved: Fp, checked: Fp| {
            let padded = private.pad(opened).unwrap().witness;
            let committed = CommittedWitness::new(&policy, &padded, Some(binary_masks)).unwrap();
            let binding = committed.binding(&policy);
            let statement = Opening {
                shape,
                policy: &policy,
                root: committed.root(),
                binding: &binding,
                context: [37; 32],
                compact_work: false,
                binary_masks: Some(binary_masks),
                binary_circuit: None,
                sparse: Some(&lift),
            };
            let claim = |value| ArithmeticClaim {
                rows: &weights,
                columns: &columns,
                value,
                pallas_masks: &[],
            };
            let compact = lift.compact(opened, grid.log_bits());
            let proof = statement.prove(
                &claim(proved),
                binary(opened),
                opened,
                Some(&padded),
                Some(&compact),
                &committed,
            )?;
            Some(
                statement
                    .verify(&claim(checked), binary(opened), &proof)
                    .is_some(),
            )
        };
        let honest = value(&witness);
        assert_eq!(run(&witness, honest, honest), Some(true));
        assert_eq!(run(&witness, honest, honest + Fp::ONE), Some(false));

        // Bit 120 is in the first slot. A proof for the changed witness
        // fails against the old value. The prover cannot make the carries
        // for the old value.
        let mut changed = Packed {
            words: witness.words.clone(),
        };
        changed.words[1] ^= 1 << 56;
        let other = value(&changed);
        assert_ne!(other, honest);
        assert_eq!(run(&changed, other, honest), Some(false));
        assert_eq!(run(&changed, other, other), Some(true));
        assert_eq!(run(&changed, honest, honest), None);

        // Bit 30000 is in an unread block. The Pallas value does not change.
        let mut unread = Packed {
            words: witness.words.clone(),
        };
        unread.words[30000 / 64] ^= 1 << (30000 % 64);
        assert_eq!(value(&unread), honest);
        assert_eq!(run(&unread, honest, honest), Some(true));
    }
}
