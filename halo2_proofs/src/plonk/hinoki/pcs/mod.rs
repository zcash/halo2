//! The BitZ reduction authenticates the integer folds with GKR. The
//! arithmetic and binary circuit claims share one BEEP opening.

mod beep;
pub(super) mod bitz;
mod commitment;
mod gkr;
mod ring_switch;

pub(super) use self::beep::{Binding, Policy};
pub(super) use self::gkr::transcript_masks::{Layout as CircuitMasks, State as MaskState};
use self::{
    beep::PackedClaim,
    commitment::{Hash, Oracle},
};

#[cfg(feature = "unstable-hinoki-fingerprint")]
use super::fingerprint::{capture, Stage, SumClaim, SumTerm};
use super::{
    binary_field::{dot, equality_table, F128 as F},
    circuit::relation::Packed,
    proof::reductions::binary_sumcheck::BinaryWeights,
    transcript::Blake3Transcript,
};

/// Each witness column has one integer fold per fp64 extension coordinate.
const ARITHMETIC_FOLDS: usize = 2;
const FOLD_LOG: usize = 2;
const FOLD_LANES: usize = 1 << FOLD_LOG;
const PACKING_LOG: usize = 7;
pub(super) const MAX_WITNESS_LOG: usize = 25;
// This domain string is part of the transcript of existing fp64 proofs.
const FP64_REDUCTION_DOMAIN: &str = "Halo2 BitZ Akita reduction v1";

#[derive(Clone, Copy)]
pub(super) struct Shape {
    rows_log: usize,
    columns_log: usize,
}

impl Shape {
    pub(super) fn new(rows_log: usize, columns_log: usize) -> Option<Self> {
        // An integer fold sums at most 2^rows_log 64-bit row weights, so
        // this bound keeps it strictly inside the group order.
        (rows_log >= PACKING_LOG && rows_log.checked_add(columns_log)? <= MAX_WITNESS_LOG)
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
pub(super) struct SumClaimGf<'a> {
    terms: Vec<Weights>,
    binary: Option<BinaryWeights<'a>>,
    target: F,
    pub(super) mask_weights: Vec<F>,
}

impl<'a> SumClaimGf<'a> {
    pub(super) fn new(shape: Shape, terms: Vec<Weights>, target: F) -> Option<Self> {
        (!terms.is_empty()
            && terms
                .iter()
                .all(|(rows, cols)| rows.len() == shape.rows() && cols.len() == shape.columns()))
        .then_some(Self {
            terms,
            binary: None,
            target,
            mask_weights: Vec::new(),
        })
    }

    /// The claim as a capture records it, each field element as its bytes. The evaluation is
    /// of all the weights at the fixture point, as the ring switch evaluates them where its
    /// sumcheck ends: the terms, and the weights of the binary circuit if the claim has them.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    fn capture(&self, shape: Shape) -> SumClaim {
        let bytes = |weights: &[F]| weights.iter().map(|w| w.to_bytes()).collect();
        let point = super::fingerprint::fixture_point(shape.log_bits());
        let (row_point, column_point) = point.split_at(shape.log_rows());
        let (rows, columns) = (equality_table(row_point), equality_table(column_point));
        let mut evaluation = self.terms.iter().fold(F::ZERO, |sum, (r, c)| {
            sum + dot(&rows, r) * dot(&columns, c)
        });
        if let Some(binary) = &self.binary {
            evaluation += binary.evaluate(&rows, &columns);
        }
        SumClaim {
            target: self.target.to_bytes(),
            terms: self
                .terms
                .iter()
                .map(|(rows, columns)| SumTerm {
                    rows: bytes(rows),
                    columns: bytes(columns),
                })
                .collect(),
            evaluation: evaluation.to_bytes(),
            mask_weights: bytes(&self.mask_weights),
        }
    }

    pub(super) fn deferred(binary: BinaryWeights<'a>, target: F) -> Self {
        Self {
            terms: Vec::new(),
            binary: Some(binary),
            target,
            mask_weights: Vec::new(),
        }
    }

    /// Whether these witness bits satisfy the claim. Mask terms are not included.
    #[cfg(test)]
    pub(super) fn holds(&self, witness: &Packed) -> bool {
        assert!(self.binary.is_none());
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
    gkr: gkr::MaskLayout,
    circuit: Option<CircuitMasks>,
}

impl BinaryMasks {
    pub(super) fn new(layout: bitz::Layout, binary_arity: Option<usize>) -> Self {
        Self {
            witness_words: layout.end_word(),
            rounds: layout.shape.log_bits(),
            gkr: layout.gkr_layout(),
            circuit: binary_arity.map(CircuitMasks::for_circuit),
        }
    }

    pub(super) fn committed_words(self) -> usize {
        self.witness_words + self.affine_words() + 2 * self.rounds + ring_switch::MASK_WORDS
    }

    /// Length of the BitZ reduction and of the opening prefix before BEEP.
    pub(super) fn proof_lengths(
        self,
        layout: bitz::Layout,
        binary_gates: usize,
        compact_work: bool,
    ) -> (usize, usize) {
        let work_bytes = if compact_work {
            size_of::<u16>()
        } else {
            size_of::<u64>()
        };
        // The root challenge always has coordinates. The binary gate
        // challenge has coordinates only when batching multiple gates.
        let reduction = layout.integer_bytes() + work_bytes + self.gkr.proof_len(work_bytes);
        let binary = self.circuit.map_or(0, |circuit| {
            usize::from(binary_gates > 1) * work_bytes + circuit.proof_len(work_bytes)
        });
        (
            reduction,
            binary + ring_switch::proof_len(self.rounds, work_bytes),
        )
    }

    fn gkr_words(self) -> usize {
        self.gkr.words()
    }

    fn affine_words(self) -> usize {
        self.gkr_words() + self.circuit.map_or(0, CircuitMasks::words)
    }

    fn sample(self) -> Option<Vec<F>> {
        let mut masks = beep::random_fields(self.committed_words() - self.witness_words - 1)?;
        self.gkr.prepare(&mut masks);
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
    mixer_seed: Hash,
    binary_masks: Vec<F>,
}

impl CommittedWitness {
    pub(super) fn new(policy: &Policy, witness: &Packed, mask_layout: BinaryMasks) -> Option<Self> {
        let mut message: Vec<_> = witness
            .words
            .chunks_exact(2)
            .map(|w| F::from_bits(u128::from(w[0]) | (u128::from(w[1]) << 64)))
            .collect();
        if message
            .get(mask_layout.witness_words..)?
            .iter()
            .any(|&w| w != F::ZERO)
        {
            return None;
        }
        let binary_masks = mask_layout.sample()?;
        message.truncate(mask_layout.witness_words);
        message.extend_from_slice(&binary_masks);
        let (message, mixer_seed) = policy.prepare_message(&message)?;
        let oracle = beep::commit(policy.initial_params(), &message)?;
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
    pub(super) binary_masks: BinaryMasks,
    pub(super) binary_circuit: Option<MaskedCircuit<'a>>,
}

pub(super) struct MaskedCircuit<'a> {
    pub(super) relation: &'a super::BinaryCircuit,
    pub(super) start: usize,
    pub(super) separated: Option<&'a super::circuit::relation::SeparatedBinary>,
    pub(super) operands: Option<&'a [[bool; 2]]>,
}

impl Opening<'_> {
    fn masked_binary_claim(
        &self,
        exchange: &mut Exchange<'_>,
        masks: Option<&[F]>,
    ) -> Option<Option<SumClaimGf<'_>>> {
        let Some(circuit) = &self.binary_circuit else {
            return Some(None);
        };
        let layout = self.binary_masks;
        let prover = circuit
            .operands
            .zip(masks.map(|masks| &masks[layout.gkr_words()..layout.affine_words()]));
        let mut claim = super::proof::reductions::binary_sumcheck::masked_circuit(
            exchange,
            circuit,
            &self.shape,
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
        transcript.absorb_slice(b"masked binary reduction v1");
        transcript.absorb_slice(b"masked GKR products v1");
        Exchange {
            transcript,
            wire,
            compact_work: self.compact_work,
        }
    }

    pub(super) fn prove(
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
                masks: &committed.binary_masks,
            }),
        )?;
        let reduction = reduction.into_bytes();
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::new());
        opening.transcript.absorb_slice(&reduction);
        let binary = self.masked_binary_claim(&mut opening, Some(&committed.binary_masks))?;
        let claim = batch(&mut opening, arithmetic, binary);
        let (weights, target) = ring_switch::reduce_masked(
            &mut opening,
            self.shape,
            claim,
            self.binary_masks,
            Some((padded, &committed.binary_masks)),
        )?;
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

    pub(super) fn verify_reduction(
        &self,
        layout: bitz::Layout,
        claim: &bitz::Claim<'_>,
        proof: &PairedProof,
    ) -> Option<SumClaimGf<'static>> {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::Fp64Reduction);
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::Verify(&proof.reduction));
        let arithmetic = bitz::reduce(&mut reduction, layout, claim, None)?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::claim(|claims| claims.arithmetic = Some(arithmetic.capture(self.shape)));
        Some(arithmetic)
    }

    pub(super) fn verify_opening(
        &self,
        arithmetic: SumClaimGf<'static>,
        proof: &PairedProof,
    ) -> Option<()> {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::RingSwitch);
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.transcript.absorb_slice(&proof.reduction);
        let binary = self.masked_binary_claim(&mut opening, None)?;
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::claim(|claims| {
            claims.binary = binary.as_ref().map(|binary| binary.capture(self.shape))
        });
        let claim = batch(&mut opening, arithmetic, binary);
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::claim(|claims| claims.batched = Some(claim.capture(self.shape)));
        let (weights, target) =
            ring_switch::reduce_masked(&mut opening, self.shape, claim, self.binary_masks, None)?;
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::Opening);
        beep::verify(self.policy, claim, opening.remaining()).then_some(())
    }
}

/// Each term is a factored row-by-column coefficient table. All weights are
/// derived from earlier challenges, public inputs and already bound messages.
fn batch<'a>(
    exchange: &mut Exchange<'_>,
    mut arithmetic: SumClaimGf<'a>,
    binary: Option<SumClaimGf<'a>>,
) -> SumClaimGf<'a> {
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
        if let Some(mut weights) = binary.binary {
            weights.scale(beta);
            arithmetic.binary = Some(weights);
        }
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
        // Grind ceil(log2(3k)) bits for a block of k coordinates. The
        // optimistic algebraic term is bounded by 3k / 2^128.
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
}
