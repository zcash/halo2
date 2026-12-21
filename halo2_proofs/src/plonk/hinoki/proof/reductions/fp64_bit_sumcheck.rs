//! The masked bridge into the fixed fp64 bit sumcheck.
//!
//! Split each Pallas slot and coefficient into small digits. The verifier
//! batches the resulting bounded integer column identities in Fq² after
//! receiving the XOR-masked column sums.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::super::proof_encoding::{read_rounds, take, write_rounds};

use super::{
    bit_sumcheck::{BitChunks, Interval},
    masked_pallas,
    sumcheck::{eq_table, eval_round, replay, Round, SumcheckField},
};
use crate::plonk::hinoki::{
    circuit::relation::{Packed, Relation, WordShape},
    fp64_field::Fq2,
    pcs::{
        bitz::{self, COLUMNS, LIMBS, LIMB_BITS},
        Shape,
    },
    transcript::Blake3Transcript,
};

const LIMB_MASK: u64 = (1 << LIMB_BITS) - 1;

impl SumcheckField for Fq2 {
    const SC_ZERO: Self = Self::ZERO;
    const SC_ONE: Self = Self::ONE;
    type Bytes = [u8; 16];

    fn encode(self) -> Self::Bytes {
        self.to_bytes()
    }

    fn decode(bytes: &mut &[u8]) -> Option<Self> {
        Self::from_bytes(&take(bytes)?)
    }

    fn challenge(transcript: &mut Blake3Transcript) -> Self {
        Self::sample(transcript)
    }
}

pub(in crate::plonk::hinoki::proof) struct Layout {
    // Digits are consecutive within each slot, so only the counts are needed.
    limb_counts: Vec<u8>,
    chunks: BitChunks,
    column_bits: usize,
}

pub(in crate::plonk::hinoki::proof) struct Proof {
    pub(in crate::plonk::hinoki::proof) columns: [u64; COLUMNS],
    rounds: Vec<Round<Fq2>>,
}

pub(in crate::plonk::hinoki::proof) struct Terminal {
    pub(in crate::plonk::hinoki::proof) value: Fq2,
    pub(in crate::plonk::hinoki::proof) point: Vec<Fq2>,
    pub(in crate::plonk::hinoki::proof) weight: Fq2,
    pub(in crate::plonk::hinoki::proof) round_weights: Vec<Fq2>,
    pub(in crate::plonk::hinoki::proof) bridge_weights: [Fq2; COLUMNS],
}

impl Layout {
    /// The limb count bounds the bridge columns. Size the opening with this
    /// bound before building the bit sumcheck for its final grid.
    pub(in crate::plonk::hinoki::proof) fn with_opening(
        relation: &Relation,
        shape: Shape,
        pallas: masked_pallas::Layout,
    ) -> Result<(Self, bitz::Layout), &'static str> {
        let mut limb_counts = Vec::with_capacity(relation.slots.len());
        let mut words = Vec::new();
        for span in &relation.slots {
            if span.width > LIMBS * LIMB_BITS {
                return Err("fp64 slot exceeds the limb capacity");
            }
            limb_counts.push(span.width.div_ceil(LIMB_BITS) as u8);
            for offset in (0..span.width).step_by(LIMB_BITS) {
                words.push(
                    Interval::new(WordShape {
                        bit: span.bit + offset,
                        width: (span.width - offset).min(LIMB_BITS) as u8,
                    })
                    .ok_or("fp64 limb exceeds the packed interval bounds")?,
                );
            }
        }
        let bound = words.len() as u128 * u128::from(LIMB_MASK).pow(2);
        let column_bits = bound.checked_ilog2().map_or(1, |log| log as usize + 1);
        // Both the genuine and opened integer columns must fit below q.
        if column_bits > 63 {
            return Err("fp64 bridge column bound exceeds the small field");
        }
        let arithmetic_bits = relation
            .separated_binary
            .as_ref()
            .map(|placement| placement.arithmetic_bits);
        let opening = bitz::Layout::new(shape, relation.bits, pallas, column_bits, arithmetic_bits)
            .ok_or("fp64 bridge pads or product trees do not fit the witness geometry")?;
        let chunks = BitChunks::from_intervals(
            words,
            arithmetic_bits.unwrap_or(relation.bits),
            opening.shape.log_bits(),
        );
        Ok((
            Self {
                limb_counts,
                chunks,
                column_bits,
            },
            opening,
        ))
    }

    fn limbs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.limb_counts
            .iter()
            .enumerate()
            .flat_map(|(slot, &count)| (0..usize::from(count)).map(move |digit| (slot, digit)))
    }

    fn column_sums(&self, digits: &[[u32; LIMBS]], witness: &Packed) -> [u64; COLUMNS] {
        let mut sums = [0; COLUMNS];
        for ((slot, digit), word) in self.limbs().zip(self.chunks.intervals()) {
            let value = witness.read(word);
            let columns = &mut sums[digit..digit + LIMBS];
            for (&digit, sum) in digits[slot].iter().zip(columns) {
                *sum += value * u64::from(digit);
            }
        }
        sums
    }

    fn projection(
        &self,
        digits: &[[u32; LIMBS]],
        columns: &[u64; COLUMNS],
        transcript: &mut Blake3Transcript,
    ) -> Option<(Vec<Fq2>, [Fq2; COLUMNS])> {
        if columns
            .iter()
            .any(|&column| column >= 1 << self.column_bits)
        {
            return None;
        }
        for column in columns {
            transcript.absorb_slice(&column.to_le_bytes());
        }
        let mixes = columns.map(|_| Fq2::sample(transcript));
        let coordinates = mixes.map(Fq2::coordinates);
        let mut weights = Vec::with_capacity(self.chunks.intervals().len());
        weights.extend(self.limbs().map(|(slot, digit)| {
            let mut weighted = [0; 2];
            for (&digit, mix) in digits[slot].iter().zip(&coordinates[digit..digit + LIMBS]) {
                weighted[0] += u128::from(digit) * mix[0];
                weighted[1] += u128::from(digit) * mix[1];
            }
            Fq2::from_coordinates(weighted)
        }));
        Some((weights, mixes))
    }

    pub(in crate::plonk::hinoki::proof) fn prove(
        &self,
        pallas_weights: &[Fp],
        witness: &Packed,
        column_pads: &[u64],
        masks: &[[Fq2; 2]],
        transcript: &mut Blake3Transcript,
    ) -> Option<(Proof, Terminal)> {
        let digit_table: Vec<_> = pallas_weights.iter().copied().map(digits).collect();
        let clear = self.column_sums(&digit_table, witness);
        let mask = (1 << self.column_bits) - 1;
        let columns = std::array::from_fn(|i| clear[i] ^ (column_pads[i] & mask));
        let (weights, mixes) = self.projection(&digit_table, &columns, transcript)?;
        let target = combine_columns(&clear, &mixes);
        let (rounds, point, [weight, _]) = self
            .chunks
            .prove(&weights, witness, target, transcript, masks)
            .ok()?;
        let proof = Proof { columns, rounds };
        let value = proof.rounds.iter().zip(&point).fold(
            combine_columns(&proof.columns, &mixes),
            |value, (round, &at)| eval_round(value, round.coefficients, at),
        );
        Some((proof, terminal(value, point, weight, mixes)))
    }

    pub(in crate::plonk::hinoki::proof) fn verify(
        &self,
        pallas_weights: &[Fp],
        log_bits: usize,
        proof: &Proof,
        transcript: &mut Blake3Transcript,
    ) -> Option<Terminal> {
        let digit_table: Vec<_> = pallas_weights.iter().copied().map(digits).collect();
        let (weights, mixes) = self.projection(&digit_table, &proof.columns, transcript)?;
        let initial = combine_columns(&proof.columns, &mixes);
        let (value, point) = replay(&proof.rounds, log_bits, initial, transcript)?;
        let weight = self.evaluate_weights(&weights, &point);
        Some(terminal(value, point, weight, mixes))
    }

    fn evaluate_weights(&self, weights: &[Fq2], point: &[Fq2]) -> Fq2 {
        let (low, high) = point.split_at(point.len().div_ceil(2));
        let low = eq_table(low);
        let high = eq_table(high);
        let mut suffix = vec![Fq2::ZERO; low.len() + 1];
        for (i, &value) in low.iter().enumerate().rev() {
            suffix[i] = value + suffix[i + 1].double();
        }
        let mut sum = Fq2::ZERO;
        for (word, &weight) in self.chunks.intervals().zip(weights) {
            if weight == Fq2::ZERO {
                continue;
            }
            let mut bit = word.bit;
            let mut remaining = usize::from(word.width);
            let mut offset = 0;
            while remaining != 0 {
                let start = bit % low.len();
                let len = remaining.min(low.len() - start);
                let interval = suffix[start] - suffix[start + len].scale(1 << len);
                let evaluation = high[bit / low.len()] * interval;
                sum = sum + (weight * evaluation).scale(1 << offset);
                bit += len;
                remaining -= len;
                offset += len;
            }
        }
        sum
    }
}

fn terminal(value: Fq2, point: Vec<Fq2>, weight: Fq2, mixes: [Fq2; COLUMNS]) -> Terminal {
    let mut round_weights = vec![Fq2::ZERO; 2 * point.len()];
    let mut suffix = Fq2::ONE;
    for (&at, pair) in point.iter().zip(round_weights.chunks_exact_mut(2)).rev() {
        pair[0] = suffix * (Fq2::ONE - at.double());
        pair[1] = suffix * at * (at - Fq2::ONE);
        suffix = suffix * at;
    }
    let bridge_weights = mixes.map(|mix| Fq2::ZERO - suffix * mix);
    Terminal {
        value,
        point,
        weight,
        round_weights,
        bridge_weights,
    }
}

fn combine_columns(columns: &[u64; COLUMNS], mixes: &[Fq2; COLUMNS]) -> Fq2 {
    columns
        .iter()
        .zip(mixes)
        .fold(Fq2::ZERO, |sum, (&column, &mix)| {
            sum + mix.scale(u128::from(column))
        })
}

impl Proof {
    pub(in crate::plonk::hinoki::proof) fn encoded_len(log_bits: usize) -> usize {
        let round = 2 * size_of::<<Fq2 as SumcheckField>::Bytes>() + size_of::<u64>();
        size_of::<[u64; COLUMNS]>() + log_bits * round
    }

    pub(in crate::plonk::hinoki::proof) fn write(&self, out: &mut Vec<u8>) {
        for &column in &self.columns {
            out.extend_from_slice(&column.to_le_bytes());
        }
        write_rounds(out, &self.rounds);
    }

    pub(in crate::plonk::hinoki::proof) fn read(mut input: &[u8], log_bits: usize) -> Option<Self> {
        let mut columns = [0; COLUMNS];
        for column in &mut columns {
            *column = u64::from_le_bytes(take(&mut input)?);
        }
        let rounds = read_rounds(&mut input, log_bits)?;
        input.is_empty().then_some(Self { columns, rounds })
    }
}

fn digits(value: Fp) -> [u32; LIMBS] {
    let repr = value.to_repr();
    std::array::from_fn(|limb| {
        let bit = limb * LIMB_BITS;
        let byte = bit / 8;
        let word = u32::from_le_bytes(std::array::from_fn(|i| {
            repr.as_ref().get(byte + i).copied().unwrap_or(0)
        }));
        (word >> (bit % 8)) & LIMB_MASK as u32
    })
}
