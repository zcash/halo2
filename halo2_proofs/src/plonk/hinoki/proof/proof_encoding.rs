//! Proof wire encoding, including the framing for the packed-witness opening.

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
        bytes.extend_from_slice(&self.binding.mixer_seed.expect("compact BEEP mixer seed"));
        bytes.extend_from_slice(&self.binding.values);
        bytes.extend_from_slice(&self.nonce.to_le_bytes());
        write_stream(&mut bytes, &self.pallas);
        self.bits.write(&mut bytes);
        write_stream(&mut bytes, &self.opening.reduction);
        write_stream(&mut bytes, &self.opening.opening);
        bytes
    }

    /// Decode the proof according to the key's witness geometry.
    pub fn from_bytes(key: &HinokiKey, mut bytes: &[u8]) -> Option<Self> {
        let proof = Self {
            root: Root(take(&mut bytes)?),
            binding: Binding {
                mixer_seed: Some(take(&mut bytes)?),
                values: take(&mut bytes)?,
            },
            nonce: u64::from_le_bytes(take(&mut bytes)?),
            pallas: read_stream(&mut bytes)?,
            bits: fp64_bit_sumcheck::Proof::read(&mut bytes, key.shape.log_bits())?,
            opening: PairedProof {
                reduction: read_stream(&mut bytes)?,
                opening: read_stream(&mut bytes)?,
            },
        };
        bytes.is_empty().then_some(proof)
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

pub(super) fn read_stream(bytes: &mut &[u8]) -> Option<Vec<u8>> {
    let length = u32::from_le_bytes(take(bytes)?) as usize;
    let (first, last) = bytes.split_at_checked(length)?;
    *bytes = last;
    Some(first.to_vec())
}
