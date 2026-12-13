//! Additional product trees whose leaves occupy the otherwise unit lanes of
//! the witness forest. The lane index includes a witness/auxiliary coordinate.
//! Store only the prefix of each lane that differs from one.

use super::{equality_table, interpolate, ProductSum, F};

pub(in crate::plonk::hinoki::pcs) struct Tree {
    lane: usize,
    levels: Vec<Vec<F>>,
}

impl Tree {
    pub(in crate::plonk::hinoki::pcs) fn new(lane: usize, mut leaves: Vec<F>) -> Self {
        let len = leaves
            .iter()
            .rposition(|&v| v != F::ONE)
            .map_or(1, |i| i + 1);
        leaves.resize(len.next_power_of_two(), F::ONE);
        let mut levels = vec![leaves];
        while levels.last().unwrap().len() > 1 {
            let layer = levels.last().unwrap();
            let (lo, hi) = layer.split_at(layer.len() / 2);
            levels.push(lo.iter().zip(hi).map(|(&lo, &hi)| lo * hi).collect());
        }
        levels.reverse();
        for value in levels.iter_mut().flatten() {
            *value += F::ONE;
        }
        Self { lane, levels }
    }

    pub(super) fn root(&self, values: &mut [F]) {
        values[self.lane] = self.levels[0][0] + F::ONE;
    }

    fn take_layer(&mut self, depth: usize, last: bool) -> (Vec<F>, usize) {
        let leaf = self.levels.len() - 1;
        let level = (depth + 1).min(leaf);
        let values = if level < leaf || last {
            std::mem::take(&mut self.levels[level])
        } else {
            // The leaf prefix is reused at larger depths with a unit sibling.
            self.levels[level].clone()
        };
        let split = if depth < leaf {
            values.len() / 2
        } else {
            values.len()
        };
        (values, split)
    }
}

struct Lane {
    index: usize,
    weight: F,
    values: Vec<F>,
    split: usize,
    active: usize,
}

impl Lane {
    fn children(&self) -> (&[F], &[F]) {
        let (left, right) = self.values.split_at(self.split);
        (&left[..self.active], &right[..right.len().min(self.active)])
    }

    fn bind(&mut self, half: usize, at: F) {
        let (left, right) = self.values.split_at_mut(self.split);
        for values in [left, right] {
            let len = values.len().min(self.active);
            let split = half.min(len);
            let (lo, hi) = values[..len].split_at_mut(split);
            let paired = hi.len();
            for (lo, hi) in lo.iter_mut().zip(hi) {
                *lo = interpolate(*lo, *hi, at);
            }
            for value in &mut lo[paired..] {
                *value *= F::ONE + at;
            }
        }
        self.active = self.active.min(half);
    }
}

/// For a lane whose padded entries are one, prefix entries store the
/// difference from one. Folding a missing upper half only scales the prefix.
pub(super) struct Layer {
    lanes: Vec<Lane>,
}

impl Layer {
    pub(super) fn new(trees: &mut [Tree], depth: usize, last: bool, point: &[F]) -> Self {
        let weights = equality_table(point);
        let lanes = trees
            .iter_mut()
            .map(|tree| {
                let (values, split) = tree.take_layer(depth, last);
                Lane {
                    index: tree.lane,
                    weight: weights[tree.lane],
                    values,
                    split,
                    active: split,
                }
            })
            .collect();
        Self { lanes }
    }

    /// Add the change to the row-round coefficients from the auxiliary
    /// lanes. With only unit entries those lanes contribute one at the
    /// endpoint and zero to the quadratic coefficient.
    pub(super) fn correction(&self, tail: &[F], send_one: bool) -> [F; 2] {
        let row_weights = equality_table(tail);
        let half = row_weights.len();
        let mut total = [ProductSum::default(), ProductSum::default()];
        for lane in &self.lanes {
            let (left, right) = lane.children();
            let (lo_l, hi_l) = left.split_at(half.min(left.len()));
            let (lo_r, hi_r) = right.split_at(half.min(right.len()));
            let mut terms = [ProductSum::default(), ProductSum::default()];
            if right.is_empty() {
                // A unit child leaves a linear polynomial.
                let endpoint = if send_one { hi_l } else { lo_l };
                for (&w, &a) in row_weights.iter().zip(endpoint) {
                    terms[0].add(w, a);
                }
            } else {
                debug_assert_eq!(lo_l.len(), lo_r.len());
                debug_assert_eq!(hi_l.len(), hi_r.len());
                for (i, (&w, (&a, &b))) in row_weights.iter().zip(lo_l.iter().zip(lo_r)).enumerate()
                {
                    let (a_hi, b_hi) = hi_l
                        .get(i)
                        .zip(hi_r.get(i))
                        .map_or((F::ZERO, F::ZERO), |(&a, &b)| (a, b));
                    let (end_a, end_b) = if send_one { (a_hi, b_hi) } else { (a, b) };
                    terms[0].add(w, end_a + end_b + end_a * end_b);
                    terms[1].add(w, (a + a_hi) * (b + b_hi));
                }
            }
            for (sum, term) in total.iter_mut().zip(terms) {
                sum.add(lane.weight, term.sum());
            }
        }
        total.map(ProductSum::sum)
    }

    pub(super) fn bind(&mut self, row_bits: usize, at: F) {
        let half = 1 << row_bits;
        for lane in &mut self.lanes {
            lane.bind(half, at);
        }
    }

    pub(super) fn add_to_children(self, left: &mut [F], right: &mut [F]) {
        for lane in self.lanes {
            let (lo, hi) = lane.children();
            left[lane.index] += lo.first().copied().unwrap_or(F::ZERO);
            right[lane.index] += hi.first().copied().unwrap_or(F::ZERO);
        }
    }
}
