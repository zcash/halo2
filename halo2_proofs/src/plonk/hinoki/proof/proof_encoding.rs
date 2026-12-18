//! Proof wire encoding, including the framing for the packed-witness opening.

#[cfg(feature = "unstable-hinoki-fingerprint")]
use crate::plonk::hinoki::fingerprint::Stage;
use crate::plonk::hinoki::pcs::{Binding, PairedProof, Root};

use super::{
    reductions::{
        fp64_bit_sumcheck,
        sumcheck::{Round, SumcheckField},
    },
    HinokiKey, HinokiProof,
};

impl HinokiProof {
    /// Serialize the masked proof.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.root.0.to_vec();
        bytes.extend_from_slice(&self.binding.mixer_seed);
        bytes.extend_from_slice(&self.binding.values);
        bytes.extend_from_slice(&self.nonce.to_le_bytes());
        write_stream(&mut bytes, &self.pallas);
        self.bits.write(&mut bytes);
        write_stream(&mut bytes, &self.opening.reduction);
        write_stream(&mut bytes, &self.opening.opening);
        bytes
    }

    /// The offset in [`Self::to_bytes`] at which a stage of the verifier starts to read its own
    /// part of the proof, or `None` for [`Stage::Instance`], which reads the public inputs
    /// only. The proof starts with the root and the binding values, which the transcripts
    /// absorb, and then holds the parts of the stages in order, from the nonce that
    /// [`Stage::CircuitWork`] checks.
    ///
    /// A capture of a run that should stop in a given stage starts from here: a change at this
    /// offset leaves the stages before it as they were.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    #[cfg_attr(docsrs, doc(cfg(feature = "unstable-hinoki-fingerprint")))]
    pub fn stage_offset(&self, key: &HinokiKey, stage: Stage) -> Option<usize> {
        let stream = size_of::<u32>();
        // The first proof of work takes the nonce, after the root and the two binding values.
        let nonce = size_of_val(&self.root.0)
            + size_of_val(&self.binding.mixer_seed)
            + size_of_val(&self.binding.values);
        let pallas = nonce + size_of::<u64>() + stream;
        let bits = pallas + self.pallas.len();
        let rounds = key.shape.log_bits();
        let reduction = bits + fp64_bit_sumcheck::Proof::encoded_len(rounds) + stream;
        // The ring switch reads the start of the second stream, and BEEP the rest of it.
        let ring_switch = reduction + self.opening.reduction.len() + stream;
        let (_, prefix) = key.binary_masks.proof_lengths(
            key.opening,
            key.relation.binary.gates.len(),
            key.relation.compact_opening_work(),
        );
        match stage {
            Stage::Instance => None,
            Stage::CircuitWork => Some(nonce),
            Stage::PallasReduction => Some(pallas),
            Stage::BitSumcheck => Some(bits),
            Stage::Fp64Reduction => Some(reduction),
            Stage::RingSwitch => Some(ring_switch),
            Stage::Opening => Some(ring_switch + prefix),
        }
    }

    /// Decode a proof with the stream lengths allowed by this key.
    /// Verification checks the exact Merkle paths derived from the transcript.
    pub fn from_bytes(key: &HinokiKey, mut bytes: &[u8]) -> Option<Self> {
        let root = Root(take(&mut bytes)?);
        let binding = Binding {
            mixer_seed: take(&mut bytes)?,
            values: take(&mut bytes)?,
        };
        let nonce = u64::from_le_bytes(take(&mut bytes)?);

        // Borrow the payloads until all sizes and framing have been checked.
        let pallas = read_stream(&mut bytes)?;
        if pallas.len() != key.pallas.proof_len() {
            return None;
        }
        let rounds = key.shape.log_bits();
        let (bits, mut bytes) =
            bytes.split_at_checked(fp64_bit_sumcheck::Proof::encoded_len(rounds))?;
        let reduction = read_stream(&mut bytes)?;
        let opening = read_stream(&mut bytes)?;
        let (reduction_len, prefix_len) = key.binary_masks.proof_lengths(
            key.opening,
            key.relation.binary.gates.len(),
            key.relation.compact_opening_work(),
        );
        let beep_len = opening.len().checked_sub(prefix_len)?;
        if !bytes.is_empty()
            || reduction.len() != reduction_len
            || !key.beep.accepts_proof_len(beep_len)
        {
            return None;
        }
        let bits = fp64_bit_sumcheck::Proof::read(bits, rounds)?;
        Some(Self {
            root,
            binding,
            nonce,
            pallas: pallas.to_vec(),
            bits,
            opening: PairedProof {
                reduction: reduction.to_vec(),
                opening: opening.to_vec(),
            },
        })
    }
}

pub(super) fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (first, last) = bytes.split_at_checked(N)?;
    *bytes = last;
    first.try_into().ok()
}

pub(super) fn write_rounds<S: SumcheckField>(bytes: &mut Vec<u8>, rounds: &[Round<S>]) {
    for round in rounds {
        for coefficient in round.coefficients {
            bytes.extend_from_slice(coefficient.encode().as_ref());
        }
        bytes.extend_from_slice(&round.nonce.to_le_bytes());
    }
}

pub(super) fn read_rounds<S: SumcheckField>(
    bytes: &mut &[u8],
    count: usize,
) -> Option<Vec<Round<S>>> {
    (0..count)
        .map(|_| {
            let coefficients = [S::decode(bytes)?, S::decode(bytes)?];
            Some(Round {
                coefficients,
                nonce: u64::from_le_bytes(take(bytes)?),
            })
        })
        .collect()
}

pub(super) fn write_stream(bytes: &mut Vec<u8>, stream: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(stream.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(stream);
}

fn read_stream<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let length = u32::from_le_bytes(take(bytes)?) as usize;
    let (first, last) = bytes.split_at_checked(length)?;
    *bytes = last;
    Some(first)
}
