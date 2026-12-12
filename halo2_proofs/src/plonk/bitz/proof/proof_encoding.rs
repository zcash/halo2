//! Proof wire encoding, including the framing for the packed-witness opening.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::{
    binary_sumcheck::BinaryProof,
    gf_exp::GfExpProof,
    gf_rows::GfRowsProof,
    indexed_lookup,
    keccak::KeccakProof,
    sumcheck::{arity, Round, SumcheckField},
    ClearPallasProof, Key, PallasProof, ProductProof, Proof,
};
use crate::plonk::bitz::pcs::{Binding, PairedProof, Root};

impl Proof {
    /// Serialize the proof.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.root.0.to_vec();
        if let Some(seed) = &self.witness_binding.mixer_seed {
            bytes.extend_from_slice(seed);
        }
        bytes.extend_from_slice(&self.witness_binding.values);
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        // EXPERIMENT (query bounds): the end of each part, for the census.
        let mut marks = vec![("root_and_binding", bytes.len())];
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
        marks.push(("pallas_checks", bytes.len()));
        write_rounds(&mut bytes, &self.bits);
        marks.push(("bit_rounds", bytes.len()));
        // EXPERIMENT (deferred claims): the values of the Pallas matrix work.
        if let Some(values) = &self.pallas_values {
            for value in values.fields() {
                bytes.extend_from_slice(value.to_repr().as_ref());
            }
        }
        if let Some(evaluation) = self.evaluation {
            bytes.extend_from_slice(evaluation.to_repr().as_ref());
        }
        marks.push(("pallas_values", bytes.len()));
        if let Some(binary) = &self.binary {
            binary.write(&mut bytes);
            // EXPERIMENT (deferred claims): the constant of the projection.
            // With product rows it is the sum of the two constants. With
            // Keccak permutations (EXPERIMENT, Keccak claims) the constant
            // of their projection is in the sum too.
            if self.deferred {
                let rows = self.gf_rows.as_ref().map(GfRowsProof::constant);
                let constant = rows.map_or(binary.constant(), |rows| binary.constant() + rows);
                let keccak = self.keccak.as_ref().map(KeccakProof::constant);
                let constant = keccak.map_or(constant, |keccak| constant + keccak);
                bytes.extend_from_slice(&constant.to_bytes());
            }
        }
        marks.push(("clear_gates", bytes.len()));
        if let Some(gf_rows) = &self.gf_rows {
            gf_rows.write(&mut bytes);
        }
        marks.push(("clear_product_rows", bytes.len()));
        if let Some(gf_exps) = &self.gf_exps {
            gf_exps.write(&mut bytes);
        }
        marks.push(("clear_exponent_rows", bytes.len()));
        if let Some(keccak) = &self.keccak {
            keccak.write(&mut bytes);
        }
        marks.push(("clear_keccak", bytes.len()));
        // EXPERIMENT (query bounds): the bytes of each part, for a measurement.
        if std::env::var_os("HALO2_BITZ_SIZE_CENSUS").is_some() {
            let mut last = 0;
            for (name, end) in &marks {
                eprintln!("proof_census part={name} bytes={}", end - last);
                last = *end;
            }
            eprintln!(
                "proof_census part=reduction_stream bytes={}",
                size_of::<u32>() + self.opening.reduction.len()
            );
            eprintln!(
                "proof_census part=opening_stream bytes={}",
                size_of::<u32>() + self.opening.opening.len()
            );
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
        let bits = read_rounds(&mut bytes, key.bit_log())?;
        let pallas_values = if key.defers_pallas() {
            let mut values = Vec::new();
            for _ in 0..key.relation.lookups.len() + 2 {
                values.push(Fp::decode(&mut bytes)?);
            }
            Some(super::deferred::PallasValues::from_fields(values)?)
        } else {
            None
        };
        let evaluation = if key.masks_pallas_bits() {
            None
        } else {
            Some(Fp::decode(&mut bytes)?)
        };
        let binary = if key.ordinary_binary_proof() {
            let mut binary = BinaryProof::read(&mut bytes, &key.relation.binary)?;
            // EXPERIMENT (deferred claims): the constant of the projection.
            if key.defers() {
                binary.set_constant(crate::plonk::bitz::binary_field::F128::from_bytes(take(
                    &mut bytes,
                )?));
            }
            Some(binary)
        } else {
            None
        };
        let gf_rows = if key.has_gf_rows() {
            Some(GfRowsProof::read(&mut bytes, &key.relation.binary)?)
        } else {
            None
        };
        let gf_exps = if key.has_gf_exps() {
            Some(GfExpProof::read(&mut bytes, &key.relation.binary)?)
        } else {
            None
        };
        let keccak = if key.has_keccak() {
            Some(KeccakProof::read(&mut bytes, &key.relation.binary)?)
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
            gf_rows,
            gf_exps,
            keccak,
            opening,
            deferred: key.defers(),
            pallas_values,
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
