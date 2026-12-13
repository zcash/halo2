//! Proof wire encoding, including the framing for the packed-witness opening.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::{
    reductions::{
        binary_sumcheck::BinaryProof,
        indexed_lookup,
        sumcheck::{arity, Round, SumcheckField},
    },
    ClearPallasProof, Key, PallasProof, ProductProof, Proof,
};
use crate::plonk::hinoki::pcs::{Binding, PairedProof, Root};

impl Proof {
    /// Serialize the proof.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.root.0.to_vec();
        if let Some(seed) = &self.witness_binding.mixer_seed {
            bytes.extend_from_slice(seed);
        }
        bytes.extend_from_slice(&self.witness_binding.values);
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        match &self.pallas {
            PallasProof::Clear(proof) => {
                bytes.extend_from_slice(proof.linear.to_repr().as_ref());
                match &proof.products {
                    ProductProof::Quadratic { rounds, values } => {
                        write_rounds(&mut bytes, rounds);
                        for eval in values {
                            bytes.extend_from_slice(eval.to_repr().as_ref());
                        }
                    }
                    ProductProof::Factored(proof) => proof.write(&mut bytes),
                }
                for lookup in &proof.lookups {
                    lookup.write(&mut bytes);
                }
                bytes.extend_from_slice(&proof.combine_nonce.to_le_bytes());
            }
            PallasProof::Masked(proof) => write_stream(&mut bytes, proof),
        }
        write_rounds(&mut bytes, &self.bits);
        if let Some(evaluation) = self.evaluation {
            bytes.extend_from_slice(evaluation.to_repr().as_ref());
        }
        if let Some(binary) = &self.binary {
            binary.write(&mut bytes);
        }
        let checks = bytes.len();
        let stream_bytes = |stream: &[u8]| size_of::<u32>() + stream.len();
        for stream in [&self.opening.reduction, &self.opening.opening] {
            write_stream(&mut bytes, stream);
        }
        if std::env::var_os("HALO2_FULL_BITZ_CENSUS").is_some() {
            println!(
                "proof census checks={checks} arithmetic_reduction={} shared_opening={} total={}",
                stream_bytes(&self.opening.reduction),
                stream_bytes(&self.opening.opening),
                bytes.len(),
            );
        }
        bytes
    }

    /// Deserialize a proof using the compiled relation and opening profile.
    pub fn from_bytes(key: &Key, mut bytes: &[u8]) -> Option<Self> {
        let root = Root(take(&mut bytes)?);
        let mixer_seed = if key.beep.uses_compact_mask() {
            Some(take(&mut bytes)?)
        } else {
            None
        };
        let witness_binding = Binding {
            mixer_seed,
            values: take(&mut bytes)?,
        };
        let batch_nonce = u64::from_le_bytes(take(&mut bytes)?);
        let pallas = if key.masks_pallas_arithmetic().is_some() {
            PallasProof::Masked(read_stream(&mut bytes)?)
        } else {
            let linear = Fp::decode(&mut bytes)?;
            let products = if let Some(layout) = &key.factored {
                ProductProof::Factored(layout.read(&mut bytes)?)
            } else {
                ProductProof::Quadratic {
                    rounds: read_rounds(&mut bytes, arity(key.relation.products.len()))?,
                    values: [Fp::decode(&mut bytes)?, Fp::decode(&mut bytes)?],
                }
            };
            let lookups = key
                .relation
                .lookups
                .iter()
                .map(|lookup| indexed_lookup::Proof::read(lookup, &mut bytes))
                .collect::<Option<_>>()?;
            let combine_nonce = u64::from_le_bytes(take(&mut bytes)?);
            PallasProof::Clear(ClearPallasProof {
                linear,
                products,
                lookups,
                combine_nonce,
            })
        };
        let bits = read_rounds(&mut bytes, key.shape.log_bits())?;
        let evaluation = if key.masks_pallas_bits() {
            None
        } else {
            Some(Fp::decode(&mut bytes)?)
        };
        let binary = if key.ordinary_binary_proof() {
            Some(BinaryProof::read(&mut bytes, &key.relation.binary)?)
        } else {
            None
        };
        let opening = PairedProof {
            reduction: read_stream(&mut bytes)?,
            opening: read_stream(&mut bytes)?,
        };
        bytes.is_empty().then_some(Self {
            root,
            witness_binding,
            batch_nonce,
            pallas,
            bits,
            evaluation,
            binary,
            opening,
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

pub(super) fn read_stream(bytes: &mut &[u8]) -> Option<Vec<u8>> {
    let length = u32::from_le_bytes(take(bytes)?) as usize;
    let (first, last) = bytes.split_at_checked(length)?;
    *bytes = last;
    Some(first.to_vec())
}
