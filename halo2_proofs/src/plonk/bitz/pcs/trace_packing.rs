//! Trace packing with additive Hilbert 90 masks.
//!
//! This is the linear-commitment reduction of Frigo and shelat,
//! <https://eprint.iacr.org/2026/2770>, Figure 2, with all 128 trace seeds
//! stored explicitly. The inputs to the final opening include the sumcheck
//! mask and the trace masks under the original witness commitment.

use std::sync::LazyLock;

use maybe_rayon::prelude::*;

use super::{dot, BitLinearMap, Exchange, F, PACKING_LOG};

const LANES: usize = 1 << PACKING_LOG;
pub(super) const MASK_WORDS: usize = LANES + 2;

static BASIS: LazyLock<TraceBasis> = LazyLock::new(TraceBasis::new);

struct TraceBasis {
    trace: u128,
    dual: [F; LANES],
}

impl TraceBasis {
    fn new() -> Self {
        let mut trace = 0;
        for i in 0..LANES {
            let mut power = F::from_bits(1 << i);
            let mut sum = power;
            for _ in 1..LANES {
                power *= power;
                sum += power;
            }
            debug_assert!(sum == F::ZERO || sum == F::ONE);
            trace |= sum.bits() << i;
        }
        let basis = std::array::from_fn::<_, LANES, _>(|i| F::from_bits(1 << i));
        let mut gram = basis.map(|left| {
            basis.iter().enumerate().fold(0, |row, (i, &right)| {
                let bit = (trace & (left * right).bits()).count_ones() & 1;
                row | (u128::from(bit) << i)
            })
        });
        let mut inverse = basis.map(F::bits);
        for i in 0..LANES {
            let pivot = (i..LANES)
                .find(|&row| gram[row] >> i & 1 != 0)
                .expect("nondegenerate trace pairing");
            gram.swap(i, pivot);
            inverse.swap(i, pivot);
            for row in 0..LANES {
                if row != i && gram[row] >> i & 1 != 0 {
                    gram[row] ^= gram[i];
                    inverse[row] ^= inverse[i];
                }
            }
        }
        // The trace Gram matrix is symmetric, as is its inverse.
        Self {
            trace,
            dual: inverse.map(F::from_bits),
        }
    }

    fn trace_zero(&self, word: F) -> bool {
        (word.bits() & self.trace).count_ones() & 1 == 0
    }
}

/// The claim is a tensor-weighted sum of the witness bits plus an ordinary
/// field-linear form in the auxiliary sumcheck masks.
pub(super) struct Claim<'a> {
    pub(super) target: F,
    pub(super) word_weights: &'a [F],
    pub(super) lane_weights: &'a [F; LANES],
    pub(super) sumcheck_weights: &'a [F],
}

pub(super) fn reduce(
    exchange: &mut Exchange<'_>,
    claim: Claim<'_>,
    prover: Option<(&[F; LANES], &[F])>,
) -> Option<(Vec<F>, F)> {
    let basis = &*BASIS;
    let rho = F::from_bits(1 << basis.trace.trailing_zeros());
    let prover = prover.map(|(slices, masks)| {
        let (sumcheck, trace) = masks.split_at(claim.sumcheck_weights.len());
        let (seeds, blind) = trace.split_at(LANES);
        let mask_eval = dot(sumcheck, claim.sumcheck_weights);
        let mut values = std::array::from_fn::<_, LANES, _>(|i| {
            let seed = seeds[i];
            let bit = claim.target.bits() >> i & 1;
            seed * seed
                + seed
                + basis.dual[i] * mask_eval
                + F::from_bits(rho.bits() & 0u128.wrapping_sub(bit))
        });

        // Q_{word,k} is a bit-linear map of the word weight. Evaluate it
        // against the existing tensor slices locally. None of those slices
        // are sent to the verifier.
        for (i, &slice) in slices.iter().enumerate() {
            let beta = F::from_bits(1 << i);
            for (&weight, &dual) in claim.lane_weights.iter().zip(&basis.dual) {
                let contribution = dual * slice;
                let mut coordinates = (beta * weight).bits();
                while coordinates != 0 {
                    values[coordinates.trailing_zeros() as usize] += contribution;
                    coordinates &= coordinates - 1;
                }
            }
        }
        (values, seeds, blind[0])
    });
    // EXPERIMENT (masked last proof): a test can make the prover go on
    // with a false claim. The verifier must then reject the proof here.
    #[cfg(test)]
    let unchecked = prover.is_some() && super::ring_switch::UNCHECKED_PROVER.get();
    #[cfg(not(test))]
    let unchecked = false;
    let mut values = [F::ZERO; LANES];
    for (i, value) in values.iter_mut().enumerate() {
        *value = exchange.field(|| prover.as_ref().unwrap().0[i])?;
        if !unchecked && !basis.trace_zero(*value) {
            return None;
        }
    }

    let delta = exchange.challenge(LANES)?;
    let gamma: Vec<_> = delta.iter().map(|&d| d * d).collect();
    let a = exchange.field(|| {
        let (_, seeds, blind) = prover.as_ref().unwrap();
        *blind + dot(seeds, &delta)
    })?;
    let eta = exchange.scalar()?;

    // Batch both linear checks after A has been absorbed. Squaring A
    // cancels the quadratic seed terms without an extra product proof.
    let batch = BitLinearMap::new(&gamma);
    let target =
        dot(&gamma, &values) + rho * batch.at(0, &claim.target.to_bytes()) + a * a + eta * a;
    let packed_map = (0..LANES)
        .map(|i| {
            let beta = F::from_bits(1 << i);
            claim
                .lane_weights
                .iter()
                .zip(&basis.dual)
                .fold(F::ZERO, |sum, (&weight, &dual)| {
                    sum + dual * batch.at(0, &(beta * weight).to_bytes())
                })
        })
        .collect::<Vec<_>>();
    let packed_map = BitLinearMap::new(&packed_map);
    let mask_multiplier = dot(&basis.dual, &gamma);
    let mut weights = claim
        .word_weights
        .into_par_iter()
        .map(|word| packed_map.at(0, &word.to_bytes()))
        .collect::<Vec<_>>();
    weights.extend(claim.sumcheck_weights.iter().map(|&w| w * mask_multiplier));
    weights.extend(delta.iter().zip(&gamma).map(|(&d, &g)| g + eta * d));
    weights.extend([eta, F::ONE]);
    Some((weights, target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_dual_extracts_each_coordinate() {
        for i in 0..LANES {
            for (j, &dual) in BASIS.dual.iter().enumerate() {
                assert_eq!(BASIS.trace_zero(F::from_bits(1 << i) * dual), i != j);
            }
        }
    }
}
