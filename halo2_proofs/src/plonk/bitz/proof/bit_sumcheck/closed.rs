//! EXPERIMENT (deferred claims): the bit weights of the Pallas side from a
//! closed form.
//!
//! `BitChunks::evaluate` builds a table of `2^18` equality weights. A slot
//! is an interval of bits with the weights `1, 2, 4, ...`. Its value at a
//! point is a difference of two suffix sums `F(i)`, the sum of
//! `2^j eq(point, j)` for each `j >= i`. A suffix sum has a closed form
//! with about `1.5 log` products: `j > i` holds when, at the highest bit
//! where they differ, `j` has a one. The bits above are the bits of `i`,
//! and the bits below are free.
//!
//! A key with few slots uses this form. The table is cheaper when the key
//! has many slots.

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use super::BitChunks;

/// Constants of a key for the closed form.
pub(in crate::plonk::bitz::proof) struct Slots {
    /// The first bit and the width of each slot, and `2^-bit`.
    slots: Vec<(usize, usize, Fp)>,
    /// `2^(2^u)` for each coordinate `u`.
    radix: Vec<Fp>,
}

impl Slots {
    /// An estimate of the products of one evaluation.
    const SLOT_COST: usize = 4;

    fn new(chunks: &BitChunks) -> Self {
        let mut slots: Vec<(usize, usize, Fp)> = Vec::new();
        let mut last = None;
        let half = Fp::from(2).invert().unwrap();
        for (&word, &(slot, _)) in chunks.words.iter().zip(&chunks.pallas_bases) {
            if last == Some(slot) {
                // The words of a slot are adjacent.
                slots.last_mut().unwrap().1 += usize::from(word.width);
            } else {
                // An empty slot has no word.
                slots.resize(slot, (0, 0, Fp::ONE));
                slots.push((
                    word.bit,
                    usize::from(word.width),
                    half.pow_vartime([word.bit as u64]),
                ));
                last = Some(slot);
            }
        }
        let mut radix = Vec::with_capacity(chunks.log);
        let mut power = Fp::from(2);
        for _ in 0..chunks.log {
            radix.push(power);
            power = power.square();
        }
        Self { slots, radix }
    }
}

impl BitChunks {
    fn slots(&self) -> &Slots {
        self.closed.get_or_init(|| Slots::new(self))
    }

    /// The closed form costs less than the table of `evaluate`.
    pub(in crate::plonk::bitz::proof) fn prefers_closed_form(&self) -> bool {
        let mut slots = 0;
        let mut last = None;
        for &(slot, _) in &self.pallas_bases {
            if last != Some(slot) {
                slots += 1;
                last = Some(slot);
            }
        }
        slots * Slots::SLOT_COST * self.log < (1 << super::CHUNK_LOG)
    }

    /// The value of `evaluate(word_weights(slots), point)`.
    pub(in crate::plonk::bitz::proof) fn evaluate_closed(&self, slots: &[Fp], point: &[Fp]) -> Fp {
        let constants = self.slots();
        let log = point.len();
        assert_eq!(log, constants.radix.len());
        // A bit of `j` gives the factor `zero` or `one`.
        let one: Vec<_> = point
            .iter()
            .zip(&constants.radix)
            .map(|(&at, &radix)| at * radix)
            .collect();
        let zero: Vec<_> = point.iter().map(|&at| Fp::ONE - at).collect();
        // `free[t]` is `one[t]` times the sum over the free bits below `t`.
        let mut below = Fp::ONE;
        let free: Vec<_> = (0..log)
            .map(|t| {
                let value = one[t] * below;
                below *= zero[t] + one[t];
                value
            })
            .collect();
        let suffix = |start: usize| {
            if start >> log != 0 {
                return Fp::ZERO;
            }
            let mut sum = Fp::ZERO;
            let mut above = Fp::ONE;
            for t in (0..log).rev() {
                if start >> t & 1 == 0 {
                    sum += above * free[t];
                    above *= zero[t];
                } else {
                    above *= one[t];
                }
            }
            sum + above
        };
        // Adjacent slots share a suffix sum.
        let mut cache: Option<(usize, Fp)> = None;
        let mut total = Fp::ZERO;
        for (&(bit, width, scale), &coefficient) in constants.slots.iter().zip(slots) {
            if width == 0 {
                continue;
            }
            let first = match cache {
                Some((at, value)) if at == bit => value,
                _ => suffix(bit),
            };
            let end = suffix(bit + width);
            cache = Some((bit + width, end));
            total += coefficient * (scale * (first - end));
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::circuit::relation::Slot;

    #[test]
    fn closed_form_matches_the_table() {
        let slots: Vec<_> = [
            (0, 255),
            (255, 3),
            (300, 64),
            (1000, 128),
            (1128, 128),
            (70_000, 1),
            (262_100, 200),
            (524_000, 255),
        ]
        .into_iter()
        .map(|(bit, width)| Slot { bit, width })
        .collect();
        let log = 20;
        let chunks = BitChunks::new(&slots, 524_255, log);
        let coefficients: Vec<_> = (0..slots.len() as u64)
            .map(|i| Fp::from(i * 77 + 5))
            .collect();
        let point: Vec<_> = (0..log as u64)
            .map(|i| Fp::from(i * 1_000_003 + 11).square() + Fp::from(i))
            .collect();
        let table = chunks.evaluate(&chunks.word_weights(&coefficients), &point);
        assert_eq!(chunks.evaluate_closed(&coefficients, &point), table);
        assert!(chunks.prefers_closed_form());
    }
}
