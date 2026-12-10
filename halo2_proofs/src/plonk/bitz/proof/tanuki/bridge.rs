//! Batch the projected linear claims into one masked Akita witness-bit sumcheck.

use crate::plonk::bitz::{
    akita::{field::Fq2, LIMB_BITS},
    circuit::relation::{Packed, WordShape},
    pcs::akita::Projection,
    transcript::Blake3Transcript,
};

use super::super::{
    bit_sumcheck::BitChunks,
    codec::{read_rounds, take, write_rounds},
    sumcheck::{eq_table, eval_round, replay, Round},
};

const DIGITS: usize = (u64::BITS as usize).div_ceil(LIMB_BITS);
const DIGIT_MASK: u64 = (1 << LIMB_BITS) - 1;
pub(super) const COLUMNS: usize = 2 * DIGITS - 1;
pub(super) const PROJECTIONS: usize = 6;
pub(super) const TOTAL_COLUMNS: usize = COLUMNS * PROJECTIONS;

struct Limb {
    shape: WordShape,
    word: usize,
    digit: usize,
}

pub(super) struct Layout {
    limbs: Vec<Limb>,
    native: Vec<WordShape>,
    chunks: BitChunks,
    pub(super) column_bits: usize,
}

pub(super) struct Claim {
    pub(super) modulus: u64,
    pub(super) weights: Vec<u64>,
    pub(super) target: u64,
}

impl Claim {
    pub(super) fn projection(&self) -> Projection {
        Projection {
            modulus: self.modulus,
            target: self.target,
            columns: COLUMNS,
        }
    }
}

pub(super) struct Proof {
    pub(super) columns: [u64; TOTAL_COLUMNS],
    rounds: Vec<Round<Fq2>>,
}

pub(super) struct Terminal {
    pub(super) point: Vec<Fq2>,
    pub(super) weight: Fq2,
    pub(super) value: Fq2,
    pub(super) round_weights: Vec<Fq2>,
    pub(super) bridge_weights: Vec<Fq2>,
}

impl Layout {
    pub(super) fn new(
        words: &[WordShape],
        native: Vec<WordShape>,
        data_bits: usize,
        log: usize,
    ) -> Option<Self> {
        let limbs: Vec<_> = words
            .iter()
            .enumerate()
            .flat_map(|(word, shape)| {
                (0..usize::from(shape.width))
                    .step_by(LIMB_BITS)
                    .enumerate()
                    .map(move |(digit, offset)| Limb {
                        shape: WordShape {
                            bit: shape.bit + offset,
                            width: (usize::from(shape.width) - offset).min(LIMB_BITS) as u8,
                        },
                        word,
                        digit,
                    })
            })
            .collect();
        let column_bits = (limbs.len() as u128 * u128::from(DIGIT_MASK).pow(2))
            .checked_ilog2()
            .map_or(1, |log| log as usize + 1);
        (column_bits <= 63).then_some(())?;
        let chunks = BitChunks::from_intervals(
            limbs
                .iter()
                .map(|limb| limb.shape)
                .chain(native.iter().copied()),
            data_bits,
            log,
        );
        Some(Self {
            limbs,
            native,
            chunks,
            column_bits,
        })
    }

    pub(super) fn reduce(
        &self,
        native_weights: &[Fq2],
        native_target: Fq2,
        claims: &[Claim; PROJECTIONS],
        pads_at: usize,
        prover: Option<(&Packed, &Packed, &[[Fq2; 2]])>,
        proof: Option<Proof>,
        transcript: &mut Blake3Transcript,
    ) -> Option<(Proof, Terminal)> {
        let mask = (1 << self.column_bits) - 1;
        let mut clear = [0; TOTAL_COLUMNS];
        let columns = if let Some((data, padded, _)) = prover {
            let values: Vec<_> = self
                .limbs
                .iter()
                .map(|limb| data.read(limb.shape))
                .collect();
            for (lane, claim) in claims.iter().enumerate() {
                let columns = &mut clear[lane * COLUMNS..][..COLUMNS];
                for (limb, &value) in self.limbs.iter().zip(&values) {
                    let coefficient = claim.weights[limb.word];
                    if value != 0 && coefficient != 0 {
                        for j in 0..DIGITS {
                            columns[limb.digit + j] += value * digit(coefficient, j);
                        }
                    }
                }
            }
            let actual_native = self
                .native
                .iter()
                .zip(native_weights)
                .fold(Fq2::ZERO, |sum, (&word, &weight)| {
                    sum + weight.scale(data.read(word).into())
                });
            if actual_native != native_target {
                return None;
            }
            std::array::from_fn(|i| clear[i] ^ (padded.words[pads_at / 64 + i] & mask))
        } else {
            proof.as_ref()?.columns
        };
        for &column in &columns {
            (column <= mask).then_some(())?;
            transcript.absorb_slice(&column.to_le_bytes());
        }
        let mixes: [Fq2; TOTAL_COLUMNS] = std::array::from_fn(|_| Fq2::sample(transcript));
        let coordinates = mixes.map(Fq2::coordinates);
        let weights: Vec<_> = self
            .limbs
            .iter()
            .map(|limb| {
                let mut weight = [0; 2];
                for (lane, claim) in claims.iter().enumerate() {
                    let coefficient = claim.weights[limb.word];
                    if coefficient == 0 {
                        continue;
                    }
                    for j in 0..DIGITS {
                        let c = u128::from(digit(coefficient, j));
                        let mix = coordinates[lane * COLUMNS + limb.digit + j];
                        weight[0] += c * mix[0];
                        weight[1] += c * mix[1];
                    }
                }
                Fq2::from_coordinates(weight)
            })
            .chain(native_weights.iter().copied())
            .collect();
        let (proof, point, value, weight) = if let Some((data, _, rounds)) = prover {
            let target = native_target + mix(&clear, &mixes);
            let (rounds, point, [weight, _]) = self
                .chunks
                .prove(&weights, data, target, transcript, rounds)
                .ok()?;
            let value = rounds.iter().zip(&point).fold(
                native_target + mix(&columns, &mixes),
                |acc, (round, &at)| eval_round(acc, round.coefficients, at),
            );
            (Proof { columns, rounds }, point, value, weight)
        } else {
            let proof = proof?;
            let (value, point) = replay(
                &proof.rounds,
                proof.rounds.len(),
                native_target + mix(&columns, &mixes),
                transcript,
            )?;
            let weight = self.evaluate(&weights, &point);
            (proof, point, value, weight)
        };

        let mut round_weights = vec![Fq2::ZERO; 2 * point.len()];
        let mut suffix = Fq2::ONE;
        for (&at, pair) in point.iter().zip(round_weights.chunks_exact_mut(2)).rev() {
            pair[0] = suffix * (Fq2::ONE - at.double());
            pair[1] = suffix * at * (at - Fq2::ONE);
            suffix = suffix * at;
        }
        let bridge_weights = mixes
            .into_iter()
            .map(|mix| Fq2::ZERO - suffix * mix)
            .collect();
        Some((
            proof,
            Terminal {
                point,
                weight,
                value,
                round_weights,
                bridge_weights,
            },
        ))
    }

    fn evaluate(&self, weights: &[Fq2], point: &[Fq2]) -> Fq2 {
        let (low, high) = point.split_at(point.len().div_ceil(2));
        let low = eq_table(low);
        let high = eq_table(high);
        let mut suffix = vec![Fq2::ZERO; low.len() + 1];
        for (i, &value) in low.iter().enumerate().rev() {
            suffix[i] = value + suffix[i + 1].double();
        }
        let mut sum = Fq2::ZERO;
        for (shape, &weight) in self
            .limbs
            .iter()
            .map(|limb| limb.shape)
            .chain(self.native.iter().copied())
            .zip(weights)
        {
            if weight == Fq2::ZERO {
                continue;
            }
            if shape.width == 1 {
                sum = sum + weight * low[shape.bit % low.len()] * high[shape.bit / low.len()];
                continue;
            }
            let mut bit = shape.bit;
            let end = shape.bit + usize::from(shape.width);
            while bit < end {
                let start = bit % low.len();
                let len = (end - bit).min(low.len() - start);
                let interval = suffix[start] - suffix[start + len].scale(1 << len);
                let equality = high[bit / low.len()] * interval;
                sum = sum + (weight * equality).scale(1 << (bit - shape.bit));
                bit += len;
            }
        }
        sum
    }
}

fn digit(word: u64, digit: usize) -> u64 {
    (word >> (LIMB_BITS * digit)) & DIGIT_MASK
}

fn mix(columns: &[u64; TOTAL_COLUMNS], weights: &[Fq2; TOTAL_COLUMNS]) -> Fq2 {
    columns
        .iter()
        .zip(weights)
        .fold(Fq2::ZERO, |sum, (&column, &weight)| {
            sum + weight.scale(u128::from(column))
        })
}

impl Proof {
    pub(super) fn write(&self, out: &mut Vec<u8>) {
        for column in self.columns {
            out.extend_from_slice(&column.to_le_bytes());
        }
        write_rounds(out, &self.rounds);
    }

    pub(super) fn read(bytes: &mut &[u8], log: usize) -> Option<Self> {
        let mut columns = [0; TOTAL_COLUMNS];
        for column in &mut columns {
            *column = u64::from_le_bytes(take(bytes)?);
        }
        Some(Self {
            columns,
            rounds: read_rounds(bytes, log)?,
        })
    }
}
