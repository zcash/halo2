//! The BitZ reduction authenticates the integer folds with GKR. The
//! arithmetic and binary circuit claims share one BEEP opening.

mod beep;
mod commitment;
pub(super) mod fp64_opening;
mod gkr;
pub(super) mod integer_folds;
pub(super) mod masked_pallas_folds;
mod prime_fingerprints;
mod ring_switch;
mod trace_packing;

use pasta_curves::pallas::Base as Fp;

#[cfg(test)]
pub(super) use self::beep::with_test_seeds;
pub(super) use self::beep::{Binding, Policy};
pub(super) use self::gkr::transcript_masks::{Layout as CircuitMasks, State as MaskState};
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
        let mut claim = super::proof::binary_sumcheck::masked_circuit(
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
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        witness: &Packed,
        padded: &Packed,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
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
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        proof: &PairedProof,
    ) -> Option<()> {
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::Verify(&proof.reduction));
        let arithmetic = fp64_opening::reduce(&mut reduction, layout, claim, None)?;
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
