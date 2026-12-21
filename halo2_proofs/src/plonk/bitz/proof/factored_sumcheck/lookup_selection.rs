//! A cubic sumcheck group for a fixed table shared by many 3+3+4 selections.
//!
//! The Boolean axes are the low and middle subset masks, then the query. The first two factors are Boolean-index indicators.
//! They stay supported on one index per query as their coordinates fold.

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use super::{add_coefficients, eq_table, Batch};
use crate::plonk::bitz::circuit::relation::{
    monomial_coefficients, SplitSelection, HIGH_BITS, HIGH_SUBSETS, SELECTION_LOG, SIDE_BITS,
    SIDE_SUBSETS,
};

pub(super) struct Prover {
    factors: [Vec<Fp>; 3],
    weights: Vec<Fp>,
    addresses: Vec<[Fp; 2 * SIDE_BITS]>,
    round: usize,
}

fn high_values<F: Field>(table: &[[F; HIGH_SUBSETS]], bits: [F; HIGH_BITS], result: &mut Vec<F>) {
    let [lo, mid_lo, mid_hi, hi] = bits.map(|bit| !bit.is_zero());
    // These coefficients are evaluations along the high four coordinates.
    // Select on bits with a fixed access pattern.
    for row in table {
        let half: [F; 8] =
            std::array::from_fn(|i| F::conditional_select(&row[2 * i], &row[2 * i + 1], lo));
        let quarter: [F; 4] =
            std::array::from_fn(|i| F::conditional_select(&half[2 * i], &half[2 * i + 1], mid_lo));
        let a = F::conditional_select(&quarter[0], &quarter[1], mid_hi);
        let b = F::conditional_select(&quarter[2], &quarter[3], mid_hi);
        result.push(F::conditional_select(&a, &b, hi));
    }
}

/// Select an adjacent pair by its suffix with a fixed access pattern.
fn select_pair<F: Field>(row: &[F], suffix: &[F]) -> [F; 2] {
    let mut scratch = [F::ZERO; SIDE_SUBSETS * SIDE_SUBSETS];
    scratch[..row.len()].copy_from_slice(row);
    let mut length = row.len();
    for bit in suffix {
        let active = !bit.is_zero();
        for i in 0..length / 4 {
            for j in 0..2 {
                scratch[2 * i + j] =
                    F::conditional_select(&scratch[4 * i + j], &scratch[4 * i + j + 2], active);
            }
        }
        length /= 2;
    }
    [scratch[0], scratch[1]]
}

/// The indicator supplies either (1 - X) or X in the current round.
fn indicator_round<F: Field>([a, b]: [F; 2], bit: F) -> [F; 2] {
    let active = !bit.is_zero();
    let delta = b - a;
    [
        F::conditional_select(&a, &F::ZERO, active),
        F::conditional_select(&-delta, &delta, active),
    ]
}

fn fold_indicator<F: Field>(
    factors: &mut [F],
    addresses: &[[F; 2 * SIDE_BITS]],
    round: usize,
    at: F,
) {
    let low = F::ONE - at;
    for (factor, address) in factors.iter_mut().zip(addresses) {
        *factor *= F::conditional_select(&low, &at, !address[round].is_zero());
    }
}

/// On an even/odd pair the x and y equations have the same weight
/// across the higher batching coordinates. Contract x and y once.
fn mix_coordinates(selection: &SplitSelection, mix: Fp) -> Vec<[Fp; HIGH_SUBSETS]> {
    selection
        .coefficients
        .iter()
        .map(|[x, y]| std::array::from_fn(|i| x[i] + mix * (y[i] - x[i])))
        .collect()
}

impl Prover {
    pub(super) fn new(selection: &SplitSelection, batch: &Batch, witness: &[Fp]) -> Self {
        let value = |slot: Option<u32>| slot.map_or(Fp::ZERO, |slot| witness[slot as usize]);
        let queries = selection.rows.len();
        let mut low = Vec::with_capacity(queries);
        let mut middle = Vec::with_capacity(queries);
        let mut high = Vec::with_capacity(queries << SELECTION_LOG);
        let mut weights = Vec::with_capacity(queries);
        let mut addresses = Vec::with_capacity(queries);
        let coefficients = mix_coordinates(selection, batch.coordinate_mix);
        for row in &selection.rows {
            low.push(value(row.low[0]));
            middle.push(value(row.middle[0]));
            addresses.push(std::array::from_fn(|i| {
                if i < SIDE_BITS {
                    value(row.low[1 << i])
                } else {
                    value(row.middle[1 << (i - SIDE_BITS)])
                }
            }));
            high_values(
                &coefficients,
                std::array::from_fn(|i| value(row.high[1 << i])),
                &mut high,
            );
            weights.push(batch.equations[row.equation] + batch.equations[row.equation + 1]);
        }
        Self {
            factors: [low, middle, high],
            weights,
            addresses,
            round: 0,
        }
    }

    pub(super) fn add_coefficients(&self, coefficients: &mut [Fp]) {
        let [low, middle, high] = &self.factors;
        if self.round < 2 * SIDE_BITS {
            let width = 1 << (2 * SIDE_BITS - self.round);
            for (query, (&weight, address)) in self.weights.iter().zip(&self.addresses).enumerate()
            {
                let form = &high[query * width..][..width];
                let suffix = &address[self.round + 1..];
                let pair = select_pair(form, suffix);
                let [constant, quadratic] = indicator_round(pair, address[self.round]);
                let prefix = low[query] * middle[query] * weight;
                coefficients[0] += prefix * constant;
                coefficients[1] += prefix * quadratic;
            }
        } else {
            add_coefficients(&self.factors, coefficients);
        }
    }

    pub(super) fn fold(&mut self, at: Fp) {
        let [low, middle, high] = &mut self.factors;
        if self.round < SIDE_BITS {
            fold_indicator(low, &self.addresses, self.round, at);
            fold_in_place(high, at);
        } else if self.round < 2 * SIDE_BITS {
            fold_indicator(middle, &self.addresses, self.round, at);
            fold_in_place(high, at);
            if self.round + 1 == SELECTION_LOG {
                for (coef, &weight) in high.iter_mut().zip(&self.weights) {
                    *coef *= weight;
                }
            }
        } else {
            fold_in_place(low, at);
            fold_in_place(middle, at);
            fold_in_place(high, at);
        }
        self.round += 1;
    }

    pub(super) fn values(&self) -> [Fp; 3] {
        std::array::from_fn(|i| self.factors[i][0])
    }
}

fn fold_in_place(values: &mut Vec<Fp>, at: Fp) {
    let keep = values.len().div_ceil(2);
    for i in 0..keep {
        let a = values[2 * i];
        let b = values.get(2 * i + 1).copied().unwrap_or(Fp::ZERO);
        values[i] = a + at * (b - a);
    }
    values.truncate(keep);
}

pub(super) fn project(
    selection: &SplitSelection,
    point: &[Fp],
    [a, b, c]: [Fp; 3],
    batch: &mut Batch,
) {
    let (indices, queries) = point.split_at(SELECTION_LOG);
    let (low, rest) = indices.split_at(SIDE_BITS);
    let (middle, _) = rest.split_at(SIDE_BITS);

    let weights_for_monomials = |at: &[Fp]| {
        let mut weights: Vec<_> = eq_table(at).into_iter().map(|weight| [weight]).collect();
        monomial_coefficients(&mut weights, SIDE_BITS);
        weights
    };
    let low = weights_for_monomials(low);
    let middle = weights_for_monomials(middle);
    let selection_weights = eq_table(indices);
    let mut contracted = [[Fp::ZERO]; HIGH_SUBSETS];
    let coefficients = mix_coordinates(selection, batch.coordinate_mix);
    for (form, weight) in coefficients.iter().zip(selection_weights) {
        for ([sum], &coefficient) in contracted.iter_mut().zip(form) {
            *sum += weight * coefficient;
        }
    }
    monomial_coefficients(&mut contracted, HIGH_BITS);

    for (row, query) in selection.rows.iter().zip(eq_table(queries)) {
        let mut update = |slot: Option<u32>, weight| {
            if let Some(slot) = slot {
                batch.words[slot as usize] += weight;
            }
        };
        let a = a * query;
        for (&slot, &[weight]) in row.low.iter().zip(&low) {
            update(slot, a * weight);
        }
        let b = b * query;
        for (&slot, &[weight]) in row.middle.iter().zip(&middle) {
            update(slot, b * weight);
        }
        let c = c * query * (batch.equations[row.equation] + batch.equations[row.equation + 1]);
        for (&slot, [coefficient]) in row.high.iter().zip(contracted) {
            update(slot, c * coefficient);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::circuit::relation::SelectionRow;

    fn subset_slots<const N: usize>(index: usize, witness: &mut Vec<Fp>) -> [Option<u32>; N] {
        std::array::from_fn(|mask| {
            let slot = witness.len() as u32;
            let present = mask & index == mask;
            witness.push(Fp::from(u64::from(present)));
            Some(slot)
        })
    }

    #[test]
    fn shared_rounds_and_projection_match_dense_padded_tables() {
        let mut witness = Vec::new();
        let indices = [[5, 7, 11], [1, 3, 8], [0, 4, 5]];
        let mut selection = SplitSelection {
            rows: Vec::new(),
            coefficients: (0..1 << SELECTION_LOG)
                .map(|i| {
                    std::array::from_fn(|coordinate| {
                        std::array::from_fn(|j| {
                            Fp::from(((i + 3) * (j + 7) * (i + j + coordinate * 13 + 19)) as u64)
                        })
                    })
                })
                .collect(),
        };
        let equation_point = [Fp::from(17), Fp::from(19), Fp::from(23)];
        let equations = eq_table(&equation_point);
        let mut dense = [Vec::new(), Vec::new(), Vec::new()];
        for (q, [low, middle, high]) in indices.into_iter().enumerate() {
            let row = SelectionRow {
                equation: 2 * q,
                low: subset_slots(low, &mut witness),
                middle: subset_slots(middle, &mut witness),
                high: subset_slots(high, &mut witness),
            };
            for (i, coefficients) in selection.coefficients.iter().enumerate() {
                let (l, m) = (i % SIDE_SUBSETS, i / SIDE_SUBSETS);
                dense[0].push(Fp::from(u64::from(l == low)));
                dense[1].push(Fp::from(u64::from(m == middle)));
                dense[2].push(
                    equations[row.equation] * coefficients[0][high]
                        + equations[row.equation + 1] * coefficients[1][high],
                );
            }
            selection.rows.push(row);
        }

        // Three queries require zero padding. Extra rounds arise when another
        // degree group has more terms.
        let point: Vec<_> = (0..SELECTION_LOG + 3)
            .map(|i| Fp::from((i * i + 7) as u64))
            .collect();
        let initial_batch = Batch {
            equations: equations.clone(),
            coordinate_mix: equation_point[0],
            words: vec![Fp::ZERO; witness.len()],
            constant: Fp::ZERO,
            lookups: Vec::new(),
        };
        let mut prover = Prover::new(&selection, &initial_batch, &witness);
        for &challenge in &point {
            let mut expected = [Fp::ZERO; 3];
            let mut got = [Fp::ZERO; 3];
            add_coefficients(&dense, &mut expected);
            prover.add_coefficients(&mut got);
            assert_eq!(got, expected);
            for table in &mut dense {
                *table = super::super::fold(std::mem::take(table), challenge);
            }
            prover.fold(challenge);
        }
        assert_eq!(prover.values(), dense.map(|factor| factor[0]));
        for i in 0..3 {
            let mut weights = [Fp::ZERO; 3];
            weights[i] = Fp::ONE;
            let mut batch = Batch {
                equations: equations.clone(),
                coordinate_mix: equation_point[0],
                words: vec![Fp::ZERO; witness.len()],
                constant: Fp::ZERO,
                lookups: Vec::new(),
            };
            project(&selection, &point, weights, &mut batch);
            let got: Fp = batch.words.iter().zip(&witness).map(|(w, v)| *w * v).sum();
            assert_eq!(got, prover.values()[i]);
        }
    }
}
