//! Reduce the batched Pallas constraints to an evaluation of the packed witness bits.

use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use super::sumcheck::{eq_table, eval_round, prove_dot_with, prove_round, Round, Sumcheck};
use crate::{
    multicore::TheBestReduce,
    plonk::hinoki::{
        circuit::relation::{Packed, Relation, WordShape},
        transcript::Blake3Transcript,
    },
};

const CHUNK_LOG: usize = 18;
const CHUNK_BITS: usize = 1 << CHUNK_LOG;
// Target a 2^17-entry dense table, folding at most 32 bits per group.
const DENSE_LOG: usize = 17;
const MAX_PACKED_ROUNDS: usize = 5;

/// Run the early rounds over packed words, then materialize the smaller
/// folded tables in independent chunks.
pub(in crate::plonk::hinoki::proof) struct BitChunks {
    words: Vec<(WordShape, usize, Fp)>,
    order: Vec<u32>,
    offsets: Vec<std::ops::Range<usize>>,
    log: usize,
}

impl BitChunks {
    pub(in crate::plonk::hinoki::proof) fn new(relation: &Relation, log: usize) -> Self {
        let live = relation.bits.max(1 + (1 << (log - 1)));
        let radix = Fp::from_u128(1u128 << u64::BITS);
        let mut words = Vec::new();
        for (slot, span) in relation.slots.iter().enumerate() {
            let mut basis = Fp::ONE;
            for word in span.words() {
                words.push((word, slot, basis));
                basis *= radix;
            }
        }
        let mut order: Vec<_> = (0..words.len() as u32).collect();
        #[cfg(feature = "multicore")]
        order.par_sort_unstable_by_key(|&i| words[i as usize].0.bit);
        #[cfg(not(feature = "multicore"))]
        order.sort_unstable_by_key(|&i| words[i as usize].0.bit);
        let offsets = (0..live.div_ceil(CHUNK_BITS))
            .map(|chunk| {
                let start = chunk * CHUNK_BITS;
                let end = start + CHUNK_BITS;
                let preceding = start.saturating_sub(63);
                let first = order.partition_point(|&i| words[i as usize].0.bit < preceding);
                let last = order.partition_point(|&i| words[i as usize].0.bit < end);
                first..last
            })
            .collect();
        Self {
            words,
            order,
            offsets,
            log,
        }
    }

    pub(in crate::plonk::hinoki::proof) fn word_weights(&self, slots: &[Fp]) -> Vec<Fp> {
        (&self.words)
            .into_par_iter()
            .map(|&(_, slot, basis)| slots[slot] * basis)
            .collect()
    }

    pub(in crate::plonk::hinoki::proof) fn evaluate(
        &self,
        coefficients: &[Fp],
        point: &[Fp],
    ) -> Fp {
        let (low, high) = point.split_at(CHUNK_LOG);
        let low = eq_table(low);
        let high = eq_table(high);
        // A word is a geometric sum of adjacent equality weights. One
        // suffix table evaluates every such interval in the low coordinates.
        let mut suffix = vec![Fp::ZERO; CHUNK_BITS + 1];
        for (i, &weight) in low.iter().enumerate().rev() {
            let tail = suffix[i + 1];
            suffix[i] = weight + tail + tail;
        }
        (&self.words)
            .into_par_iter()
            .zip(coefficients)
            .map(|(&(word, _, _), &coefficient)| {
                let chunk = word.bit >> CHUNK_LOG;
                let start = word.bit & (CHUNK_BITS - 1);
                let width = usize::from(word.width);
                let inside = width.min(CHUNK_BITS - start);
                let mut value =
                    high[chunk] * (suffix[start] - scale(suffix[start + inside], 1i128 << inside));
                if inside < width {
                    let rest = width - inside;
                    let tail = suffix[0] - scale(suffix[rest], 1i128 << rest);
                    value += scale(high[chunk + 1] * tail, 1i128 << inside);
                }
                coefficient * value
            })
            .the_best_reduce(|| Fp::ZERO, |a, b| a + b)
            .unwrap_or(Fp::ZERO)
    }

    fn first_round(&self, coefficients: &[Fp], witness: &Packed) -> [Fp; 2] {
        const EVEN: u64 = 0x5555_5555_5555_5555;
        let swapped = Packed {
            words: (&witness.words)
                .into_par_iter()
                .map(|&word| (word & EVEN) << 1 | (word & !EVEN) >> 1)
                .collect(),
        };
        // For the quadratic term, each weight at i is multiplied by
        // b_i - b_(i xor 1). Word reads batch these sums on the packed bits.
        (&self.words)
            .into_par_iter()
            .zip(coefficients)
            .map(|(&(word, _, _), &weight)| {
                if word.width == 1 {
                    let bit = witness.bit(word.bit);
                    let adjacent = witness.bit(word.bit ^ 1);
                    let constant = if word.bit.is_multiple_of(2) && bit {
                        weight
                    } else {
                        Fp::ZERO
                    };
                    let quadratic = match (bit, adjacent) {
                        (true, false) => weight,
                        (false, true) => -weight,
                        _ => Fp::ZERO,
                    };
                    return [constant, quadratic];
                }
                let value = witness.read(word);
                let adjacent = swapped.read(word);
                let even = if word.bit.is_multiple_of(2) {
                    EVEN
                } else {
                    !EVEN
                };
                [
                    scale(weight, i128::from(value & even)),
                    scale(weight, i128::from(value) - i128::from(adjacent)),
                ]
            })
            .the_best_reduce(|| [Fp::ZERO; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
            .unwrap_or([Fp::ZERO; 2])
    }

    fn packed_round(&self, coefficients: &[Fp], witness: &Packed, fold: &ChunkFold) -> [Fp; 2] {
        let width = fold.width;
        let pair_width = 2 * width;
        let tables = fold.aligned_round_tables();
        let shifts: Vec<_> = (0..pair_width).map(|i| Fp::from(1u64 << i)).collect();

        // Add each word's weight contribution independently. The round
        // coefficients are linear in these weights, including overlapping views.
        (&self.words)
            .into_par_iter()
            .zip(coefficients)
            .map(|(&(word, _, _), &coefficient)| {
                if word.width == 1 {
                    let bits = witness.read(WordShape {
                        bit: word.bit & !(pair_width - 1),
                        width: pair_width as u8,
                    });
                    let left = fold.value(bits & ((1 << width) - 1));
                    let right = fold.value(bits >> width);
                    let weight = coefficient * fold.interval[word.bit & (width - 1)][1];
                    return if word.bit & width == 0 {
                        [weight * left, weight * (left - right)]
                    } else {
                        [Fp::ZERO, weight * (right - left)]
                    };
                }
                let end = word.bit + usize::from(word.width);
                let first = word.bit / pair_width;
                let last = (end - 1) / pair_width;
                let aligned_start = word.bit.next_multiple_of(pair_width);
                let aligned_end = end - end % pair_width;
                let mut constant = Fp::ZERO;
                let mut quadratic = Fp::ZERO;
                if aligned_start < aligned_end {
                    let width = aligned_end - aligned_start;
                    let bits = witness.read(WordShape {
                        bit: aligned_start,
                        width: width as u8,
                    });
                    for (table, byte) in tables[..width.div_ceil(8)].iter().zip(bits.to_le_bytes())
                    {
                        let [a, b] = table[usize::from(byte)];
                        constant += a;
                        quadratic += b;
                    }
                    let shift = shifts[aligned_start - word.bit];
                    constant *= shift;
                    quadratic *= shift;
                }
                // Boundary pairs use only the bits in the word for the weights
                // and the whole pair for the witness evaluations.
                if word.bit != aligned_start {
                    let [a, b] = fold.pair_round(word, first * pair_width, witness);
                    constant += a;
                    quadratic += b;
                }
                if end != aligned_end && (first != last || word.bit == aligned_start) {
                    let [a, b] = fold.pair_round(word, last * pair_width, witness);
                    constant += a;
                    quadratic += b;
                }
                [coefficient * constant, coefficient * quadratic]
            })
            .the_best_reduce(|| [Fp::ZERO; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
            .unwrap_or([Fp::ZERO; 2])
    }

    fn fold_into(
        &self,
        chunk: usize,
        coefficients: &[Fp],
        witness: &Packed,
        fold: &ChunkFold,
        weights: &mut [Fp],
        values: &mut [Fp],
    ) {
        let start = chunk * CHUNK_BITS;
        let end = start + CHUNK_BITS;
        let width = fold.width;
        for &index in &self.order[self.offsets[chunk].clone()] {
            let index = index as usize;
            let word = self.words[index].0;
            let lo = word.bit.max(start);
            let hi = (word.bit + usize::from(word.width)).min(end);
            if lo < hi {
                let first = (lo - start) / width;
                let last = (hi - 1 - start) / width;
                let coefficient = coefficients[index];
                for (i, weight) in weights[first..=last].iter_mut().enumerate() {
                    *weight += coefficient * fold.group_weight(word, start + (first + i) * width);
                }
            }
        }
        let mask = u64::MAX >> (64 - width);
        let words = &witness.words[start / 64..end / 64];
        for (output, &word) in values.chunks_exact_mut(64 / width).zip(words) {
            for (i, value) in output.iter_mut().enumerate() {
                *value = fold.value((word >> (i * width)) & mask);
            }
        }
    }

    pub(in crate::plonk::hinoki::proof) fn prove(
        &self,
        coefficients: &[Fp],
        witness: &Packed,
        mut claim: Fp,
        transcript: &mut Blake3Transcript,
        masks: &[[Fp; 2]],
    ) -> Result<Sumcheck, &'static str> {
        assert!(masks.is_empty() || masks.len() == self.log);
        let message = |round: usize, [constant, quadratic]: [Fp; 2]| {
            let [a, b] = masks.get(round).copied().unwrap_or([Fp::ZERO; 2]);
            [constant + a, quadratic + b]
        };
        let low_rounds = self
            .log
            .saturating_sub(DENSE_LOG)
            .clamp(1, MAX_PACKED_ROUNDS);
        let first = self.first_round(coefficients, witness);
        let (round, at) = prove_round(message(0, first), transcript);
        claim = eval_round(claim, first, at);
        let mut rounds = vec![round];
        let mut point = vec![at];
        for i in 1..low_rounds {
            let fold = ChunkFold::new(&point);
            let coefficients = self.packed_round(coefficients, witness, &fold);
            let (round, at) = prove_round(message(i, coefficients), transcript);
            claim = eval_round(claim, coefficients, at);
            rounds.push(round);
            point.push(at);
        }
        let fold = ChunkFold::new(&point);
        let len = CHUNK_BITS / fold.width;
        let mut left = vec![Fp::ZERO; len * self.offsets.len()];
        let mut right = vec![Fp::ZERO; left.len()];
        #[cfg(feature = "multicore")]
        let chunks = left.par_chunks_mut(len).zip(right.par_chunks_mut(len));
        #[cfg(not(feature = "multicore"))]
        let chunks = left.chunks_mut(len).zip(right.chunks_mut(len));
        chunks.enumerate().for_each(|(chunk, (a, b))| {
            self.fold_into(chunk, coefficients, witness, &fold, a, b);
        });
        let (tail, coordinates, values) =
            prove_dot_with(left, right, claim, transcript, |round, coefficients| {
                message(low_rounds + round, coefficients)
            })?;
        rounds.extend(tail);
        point.extend(coordinates);
        Ok((rounds, point, values))
    }
}

/// Evaluate the announced claim and the coefficients of its secret round
/// pads. The incoming claim at each round is multiplied by the challenge,
/// so the later challenges scale the contribution of each earlier pad.
pub(in crate::plonk::hinoki::proof) fn masked_claim(
    rounds: &[Round],
    point: &[Fp],
    initial: Fp,
) -> (Fp, Vec<Fp>) {
    let announced = rounds
        .iter()
        .zip(point)
        .fold(initial, |value, (round, &at)| {
            eval_round(value, round.coefficients, at)
        });
    let mut weights = vec![Fp::ZERO; 2 * point.len()];
    let mut suffix = Fp::ONE;
    for (&at, pair) in point.iter().zip(weights.chunks_exact_mut(2)).rev() {
        pair[0] = suffix * (Fp::ONE - at.double());
        pair[1] = suffix * at * (at - Fp::ONE);
        suffix *= at;
    }
    (announced, weights)
}

/// With the low coordinates fixed, a packed group is evaluated
/// directly from its bits and each word interval from its geometric weights.
struct ChunkFold {
    width: usize,
    interval: Vec<Vec<Fp>>,
    shifted_prefix: Vec<[Fp; 64]>,
    patterns: Vec<Vec<Fp>>,
}

impl ChunkFold {
    fn new(point: &[Fp]) -> Self {
        assert!((1..=MAX_PACKED_ROUNDS).contains(&point.len()));
        let eq = eq_table(point);
        let width = eq.len();
        let mut interval = vec![vec![Fp::ZERO; width + 1]; width];
        for start in 0..width {
            for (i, &weight) in eq[start..].iter().enumerate() {
                interval[start][i + 1] = interval[start][i] + scale(weight, 1 << i);
            }
        }
        let mut shifted_prefix = vec![[Fp::ZERO; 64]; width + 1];
        for (weights, &prefix) in shifted_prefix.iter_mut().zip(&interval[0]) {
            let mut value = prefix;
            for weight in weights {
                *weight = value;
                value = value.double();
            }
        }
        let patterns = eq
            .chunks(8)
            .map(|byte| {
                let mut patterns = vec![Fp::ZERO; 1 << byte.len()];
                for (i, &weight) in byte.iter().enumerate() {
                    for mask in 0..1 << i {
                        patterns[mask | (1 << i)] = patterns[mask] + weight;
                    }
                }
                patterns
            })
            .collect();
        Self {
            width,
            interval,
            shifted_prefix,
            patterns,
        }
    }

    /// Within an aligned pair the folded weights are `a` and `2^width * a`.
    /// Both round coefficients are then linear in the witness bits. Tabulate
    /// their contributions for each byte of a word of aligned pairs.
    fn aligned_round_tables(&self) -> Vec<[[Fp; 2]; 256]> {
        let width = self.width;
        let pair_width = 2 * width;
        let step = Fp::from((1u64 << width) - 1);
        let mut tables = vec![[[Fp::ZERO; 2]; 256]; 8];
        for (byte, table) in tables.iter_mut().enumerate() {
            for bit in 0..8 {
                let index = byte * 8 + bit;
                let offset = index % pair_width;
                let start = index - offset;
                let geometric = self.shifted_prefix[width][start];
                let value = geometric * self.value(1u64 << (index % width));
                let delta = value * step;
                let [constant, quadratic] = if offset < width {
                    [value, -delta]
                } else {
                    [Fp::ZERO, delta]
                };
                for pattern in 0..1 << bit {
                    let [a, b] = table[pattern];
                    table[pattern | (1 << bit)] = [a + constant, b + quadratic];
                }
            }
        }
        tables
    }

    fn pair_round(&self, word: WordShape, start: usize, witness: &Packed) -> [Fp; 2] {
        let width = self.width;
        let bits = witness.read(WordShape {
            bit: start,
            width: (2 * width) as u8,
        });
        let a = self.group_weight(word, start);
        let b = self.group_weight(word, start + width);
        let left = self.value(bits & ((1 << width) - 1));
        let right = self.value(bits >> width);
        [a * left, (b - a) * (right - left)]
    }

    #[inline]
    fn value(&self, bits: u64) -> Fp {
        let bytes = bits.to_le_bytes();
        let mut value = self.patterns[0][usize::from(bytes[0])];
        for (byte, table) in bytes[1..].iter().zip(&self.patterns[1..]) {
            value += table[usize::from(*byte)];
        }
        value
    }

    #[inline]
    fn group_weight(&self, word: WordShape, start: usize) -> Fp {
        let lo = start.max(word.bit);
        let hi = (start + self.width).min(word.bit + usize::from(word.width));
        if lo >= hi {
            Fp::ZERO
        } else if start <= word.bit {
            self.interval[lo - start][hi - lo]
        } else {
            self.shifted_prefix[hi - lo][lo - word.bit]
        }
    }
}

fn scale(value: Fp, factor: i128) -> Fp {
    let magnitude = Fp::from_u128(factor.unsigned_abs());
    value * if factor < 0 { -magnitude } else { magnitude }
}

#[cfg(test)]
mod tests {
    use super::super::sumcheck::{dot_round, fold};
    use super::*;

    #[test]
    fn packed_rounds_match_dense_rounds() {
        let witness = Packed {
            words: vec![0xf051_8752_9c65_70fb, 0x82bb_e67a_a4dc_125e],
        };
        let mut words = Vec::new();
        let mut coefficients = Vec::new();
        let mut weights = vec![Fp::ZERO; 128];

        // Check every start alignment and limb width, including overlapping
        // views and words that cross a packed u64 boundary.
        for bit in 0..64 {
            for width in 1..=64 {
                let coefficient = Fp::from((bit * 13 + width * 19) as u64);
                words.push((
                    WordShape {
                        bit,
                        width: width as u8,
                    },
                    coefficients.len(),
                    Fp::ONE,
                ));
                coefficients.push(coefficient);
                let mut weight = coefficient;
                for entry in &mut weights[bit..bit + width] {
                    *entry += weight;
                    weight = weight.double();
                }
            }
        }
        let chunks = BitChunks {
            words,
            order: Vec::new(),
            offsets: Vec::new(),
            log: 7,
        };
        let mut values: Vec<_> = (0..128)
            .map(|bit| Fp::from(u64::from(witness.bit(bit))))
            .collect();
        assert_eq!(
            chunks.first_round(&coefficients, &witness),
            dot_round(&weights, &values),
        );
        let point = [3u64, 17, 41, 71, 101].map(Fp::from);
        for (i, &at) in point.iter().enumerate() {
            weights = fold(weights, at);
            values = fold(values, at);
            let fold = ChunkFold::new(&point[..=i]);
            assert_eq!(
                chunks.packed_round(&coefficients, &witness, &fold),
                dot_round(&weights, &values),
            );
        }
    }
}
