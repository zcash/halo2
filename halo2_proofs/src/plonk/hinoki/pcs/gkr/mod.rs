//! Batched GKR for the product trees of the integer folds. Tree tables are
//! indexed by column, fold, then row, from least to most significant.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;

use super::{
    super::binary_field::{equality_table, interpolate, ProductSum},
    BitLinearMap, Exchange, Packed, Shape, ARITHMETIC_FOLDS, F, FOLD_LANES, FOLD_LOG,
};

struct Forest<'a> {
    shape: Shape,
    lanes: ActiveLanes,
    images: &'a [Vec<F>],
    witness: &'a Packed,
    columns: Vec<Vec<u64>>,
    internal: Vec<Vec<F>>,
    eighth_products: Option<Vec<F>>,
}

#[derive(Clone, Copy)]
struct ActiveLanes {
    full_columns: usize,
    columns: usize,
    folds: usize,
}

impl ActiveLanes {
    fn full(columns_log: usize, folds: usize) -> Self {
        let columns = 1 << columns_log;
        Self {
            full_columns: columns,
            columns,
            folds,
        }
    }

    fn count(self) -> usize {
        self.columns * self.folds
    }

    fn index(self, compact: usize) -> usize {
        let (fold, column) = (compact / self.columns, compact % self.columns);
        fold * self.full_columns + column
    }

    fn compact(self, values: &mut Vec<F>) {
        let width = self.full_columns * FOLD_LANES;
        let rows = values.len() / width;
        let active = self.count();
        for row in 0..rows {
            for fold in 0..self.folds {
                let start = row * width + fold * self.full_columns;
                let destination = row * active + fold * self.columns;
                values.copy_within(start..start + self.columns, destination);
            }
        }
        values.truncate(rows * active);
    }

    fn unit_weight(self, point: &[F]) -> F {
        let (columns, folds) = point.split_at(self.full_columns.ilog2() as usize);
        let omitted_folds = unit_lane_weight(folds, self.folds);
        if self.columns == self.full_columns {
            return omitted_folds;
        }
        let omitted_columns = equality_table(columns)[self.columns..]
            .iter()
            .fold(F::ZERO, |sum, &weight| sum + weight);
        omitted_folds + (F::ONE + omitted_folds) * omitted_columns
    }
}

#[derive(Clone, Copy)]
enum PackedLayer {
    QuarterProducts,
    EighthProducts,
    BoundPairs(F),
    BoundLeaves { weights: [[F; 4]; 4], groups: usize },
}

impl PackedLayer {
    fn rows(self, shape: Shape) -> usize {
        match self {
            Self::EighthProducts => shape.rows() / 8,
            Self::BoundLeaves { groups, .. } => shape.rows() / (4 * groups),
            _ => shape.rows() / 4,
        }
    }

    fn bound_leaves(first: F, second: F) -> Self {
        let mut weights = [[F::ZERO; 4]; 4];
        weights[0] = [
            (F::ONE + first) * (F::ONE + second),
            (F::ONE + first) * second,
            first * (F::ONE + second),
            first * second,
        ];
        Self::BoundLeaves { weights, groups: 1 }
    }

    fn bind_leaves(self, at: F) -> Self {
        let Self::BoundLeaves { weights, groups } = self else {
            unreachable!("only leaves are linear in the packed bits");
        };
        let mut bound = [[F::ZERO; 4]; 4];
        for (i, weight) in weights[..groups].iter().enumerate() {
            bound[2 * i + 1] = weight.map(|w| w * at);
            bound[2 * i] = std::array::from_fn(|j| weight[j] + bound[2 * i + 1][j]);
        }
        Self::BoundLeaves {
            weights: bound,
            groups: 2 * groups,
        }
    }
}

impl<'a> Forest<'a> {
    fn new(
        shape: Shape,
        images: &'a [Vec<F>],
        witness: &'a Packed,
        active_columns: usize,
        products: WitnessProducts,
    ) -> Self {
        let lanes = ActiveLanes {
            columns: active_columns,
            ..ActiveLanes::full(shape.columns_log, images.len())
        };
        // Transpose groups of 64 columns into row masks. Grids with fewer
        // than eight columns can read the bits directly.
        let columns = if active_columns >= 8 {
            (0..active_columns.div_ceil(64))
                .into_par_iter()
                .map(|block| {
                    let mut rows = vec![0u64; shape.rows()];
                    let start = block * 64;
                    let end = (start + 64).min(active_columns);
                    let words = shape.rows() / 64;
                    let columns = &witness.words[start * words..end * words];
                    for (i, chunk) in rows.chunks_exact_mut(64).enumerate() {
                        for (word, column) in chunk.iter_mut().zip(columns.chunks_exact(words)) {
                            *word = column[i];
                        }
                        transpose(chunk);
                    }
                    rows
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut forest = Self {
            shape,
            lanes,
            images,
            witness,
            columns,
            internal: Vec::with_capacity(shape.rows_log - 4),
            eighth_products: None,
        };
        // Reuse the eighth products in the reduction when it also uses a
        // dense layer. The streaming path keeps only the smaller parents.
        let rows = shape.rows() / 16;
        let parents = if matches!(products, WitnessProducts::Reuse) {
            let children = forest.materialize_packed_rows(PackedLayer::EighthProducts);
            let (left, right) = children.split_at(children.len() / 2);
            let parents = left
                .into_par_iter()
                .zip(right)
                .map(|(&a, &b)| a * b)
                .collect();
            forest.eighth_products = Some(children);
            parents
        } else {
            forest.fold_packed_rows(
                PackedLayer::EighthProducts,
                rows,
                |row| [row, row + rows],
                |a, b| a * b,
            )
        };
        forest.internal.push(parents);
        for _ in 4..shape.rows_log - 1 {
            let children = forest.internal.last().unwrap();
            let (left, right) = children.split_at(children.len() / 2);
            forest.internal.push(
                left.into_par_iter()
                    .zip(right)
                    .map(|(&a, &b)| a * b)
                    .collect(),
            );
        }
        forest
    }

    #[inline]
    fn mask(&self, row: usize, block: usize) -> u64 {
        if self.columns.is_empty() {
            (0..self.lanes.columns).fold(0, |mask, col| {
                mask | (u64::from(self.witness.bit(col * self.shape.rows() + row)) << col)
            })
        } else {
            self.columns[block][row]
        }
    }

    /// At a given row and fold, each binary leaf selects either one or
    /// the row image. Reuse the field values for each bit pattern across
    /// all columns.
    fn fill_leaf_row<const ROWS: usize, const CASES: usize>(
        &self,
        output: &mut [F],
        rows: [usize; ROWS],
        cases: impl Fn([F; ROWS]) -> [F; CASES],
    ) {
        debug_assert!(ROWS <= 4 && CASES == 1 << ROWS);
        let width = self.lanes.columns;
        let cases: [[F; CASES]; ARITHMETIC_FOLDS] = std::array::from_fn(|i| {
            self.images
                .get(i)
                .map_or([F::ONE; CASES], |images| cases(rows.map(|row| images[row])))
        });
        for block in 0..width.div_ceil(64) {
            let masks = rows.map(|row| self.mask(row, block));
            let cols = 64.min(width - 64 * block);
            for group in (0..cols).step_by(16) {
                let mut patterns = 0;
                for (bit, mask) in masks.iter().enumerate() {
                    patterns |= spread_nibbles(mask >> group) << bit;
                }
                for col in group..cols.min(group + 16) {
                    let pattern = (patterns & 15) as usize;
                    let start = block * 64 + col;
                    for (fold, table) in cases[..self.images.len()].iter().enumerate() {
                        output[fold * width + start] = table[pattern];
                    }
                    patterns >>= 4;
                }
            }
        }
    }

    fn quarter_products(&self, row: usize, output: &mut [F]) {
        let eighth = self.shape.rows() / 8;
        self.fill_leaf_row(
            output,
            [row, row + 2 * eighth, row + 4 * eighth, row + 6 * eighth],
            |[a, b, c, d]| {
                let lo = [F::ONE, a, b, a * b];
                let hi = [F::ONE, c, d, c * d];
                std::array::from_fn::<_, 16, _>(|i| match i {
                    0..=3 => lo[i],
                    4 | 8 | 12 => hi[i / 4],
                    _ => lo[i % 4] * hi[i / 4],
                })
            },
        );
    }

    fn packed_row(&self, layer: PackedLayer, row: usize, output: &mut [F], scratch: &mut [F]) {
        let eighth = self.shape.rows() / 8;
        match layer {
            PackedLayer::EighthProducts => {
                self.quarter_products(row, output);
                self.quarter_products(row + eighth, scratch);
                for (out, &value) in output.iter_mut().zip(scratch.iter()) {
                    *out *= value;
                }
            }
            PackedLayer::QuarterProducts => self.quarter_products(row, output),
            PackedLayer::BoundPairs(at) => {
                let r = row + (row & eighth);
                self.fill_leaf_row(
                    output,
                    [r, r + eighth, r + 4 * eighth, r + 5 * eighth],
                    |[a, b, c, d]| {
                        let even = [F::ONE, a, c, a * c].map(|x| x * (F::ONE + at));
                        let odd = [F::ONE, b, d, b * d].map(|x| x * at);
                        std::array::from_fn::<_, 16, _>(|i| {
                            let low = (i & 1) | ((i >> 1) & 2);
                            let high = ((i >> 1) & 1) | ((i >> 2) & 2);
                            even[low] + odd[high]
                        })
                    },
                );
            }
            PackedLayer::BoundLeaves { weights, groups } => {
                // A bound leaf is one plus a linear combination of the bits.
                // Bind the row challenges into the weights before unpacking
                // any columns, and add the contributions of each four-bit group.
                let rows_per_child = eighth / groups;
                let first = row % rows_per_child + (row / rows_per_child) * 4 * eighth;
                for (group, weights) in weights[..groups].iter().enumerate() {
                    let r = first + group * rows_per_child;
                    let fill = |dst: &mut [F]| {
                        self.fill_leaf_row(
                            dst,
                            [r, r + eighth, r + 2 * eighth, r + 3 * eighth],
                            |images| {
                                let constant = if group == 0 { F::ONE } else { F::ZERO };
                                let mut cases = [constant; 16];
                                for (bit, (&weight, image)) in
                                    weights.iter().zip(images).enumerate()
                                {
                                    let delta = weight * (image + F::ONE);
                                    let count = 1 << bit;
                                    for i in 0..count {
                                        cases[i + count] = cases[i] + delta;
                                    }
                                }
                                cases
                            },
                        );
                    };
                    if group == 0 {
                        fill(&mut *output);
                    } else {
                        fill(&mut *scratch);
                        for (out, &value) in output.iter_mut().zip(scratch.iter()) {
                            *out += value;
                        }
                    }
                }
            }
        }
    }

    fn fold_packed_rows(
        &self,
        layer: PackedLayer,
        rows: usize,
        indices: impl Fn(usize) -> [usize; 2] + Sync,
        combine: impl Fn(F, F) -> F + Sync,
    ) -> Vec<F> {
        let width = self.lanes.count();
        let mut output = vec![F::ZERO; rows * width];
        let scratch = || vec![F::ZERO; 2 * width];
        let fill = |scratch: &mut Vec<F>, (row, values): (usize, &mut [F])| {
            let (other, tmp) = scratch.split_at_mut(width);
            let [lo, hi] = indices(row);
            self.packed_row(layer, lo, values, tmp);
            self.packed_row(layer, hi, other, tmp);
            for (a, &b) in values.iter_mut().zip(other.iter()) {
                *a = combine(*a, b);
            }
        };
        #[cfg(feature = "multicore")]
        output
            .par_chunks_exact_mut(width)
            .enumerate()
            .for_each_init(scratch, fill);
        #[cfg(not(feature = "multicore"))]
        {
            let mut other = scratch();
            for row in output.chunks_exact_mut(width).enumerate() {
                fill(&mut other, row);
            }
        }
        output
    }

    fn materialize_packed_rows(&self, layer: PackedLayer) -> Vec<F> {
        let width = self.lanes.count();
        let mut values = vec![F::ZERO; layer.rows(self.shape) * width];
        #[cfg(feature = "multicore")]
        let chunks = values.par_chunks_exact_mut(width);
        #[cfg(not(feature = "multicore"))]
        let chunks = values.chunks_exact_mut(width);
        let scratch = || vec![F::ZERO; width];
        let fill = |scratch: &mut Vec<F>, (row, output): (usize, &mut [F])| {
            self.packed_row(layer, row, output, scratch);
        };
        #[cfg(feature = "multicore")]
        chunks.enumerate().for_each_init(scratch, fill);
        #[cfg(not(feature = "multicore"))]
        {
            let mut scratch = scratch();
            for row in chunks.enumerate() {
                fill(&mut scratch, row);
            }
        }
        values
    }

    fn packed_round(&self, layer: PackedLayer, point: &[F], send_one: bool) -> [F; 2] {
        let lane_log = self.shape.columns_log + FOLD_LOG;
        let width = self.lanes.count();
        let (lanes, rows) = point.split_at(lane_log);
        let mut low = equality_table(lanes);
        self.lanes.compact(&mut low);
        let weights = RoundWeights {
            low,
            high: equality_table(rows),
            send_one,
            constant: self.lanes.unit_weight(lanes),
            scaled: 0,
        };

        let stride = weights.high.len();
        let scratch = || vec![F::ZERO; 5 * width];
        let round = |scratch: &mut Vec<F>, (row, &weight): (usize, &F)| {
            let (values, tmp) = scratch.split_at_mut(4 * width);
            for (quadrant, out) in values.chunks_exact_mut(width).enumerate() {
                self.packed_row(layer, row + quadrant * stride, out, tmp);
            }
            weights.block(weight, |i| std::array::from_fn(|q| values[q * width + i]))
        };
        #[cfg(feature = "multicore")]
        let blocks = weights.high.par_iter().enumerate().map_init(scratch, round);
        #[cfg(not(feature = "multicore"))]
        let mut values = scratch();
        #[cfg(not(feature = "multicore"))]
        let blocks = weights
            .high
            .iter()
            .enumerate()
            .map(|row| round(&mut values, row));
        let mut coefficients = blocks.the_best_reduce(|| [F::ZERO; 2], add_round).unwrap();
        coefficients[0] += weights.constant;
        coefficients
    }

    #[cfg(test)]
    fn leaf_layer<const ROWS: usize, const CASES: usize>(
        &self,
        rows: usize,
        offsets: [usize; ROWS],
        base_row: impl Fn(usize) -> usize,
        cases: impl Fn([F; ROWS]) -> [F; CASES],
    ) -> Vec<F> {
        let width = self.lanes.count();
        let mut values = vec![F::ZERO; rows * width];
        for (row, output) in values.chunks_exact_mut(width).enumerate() {
            self.fill_leaf_row(output, offsets.map(|i| base_row(row) + i), &cases);
        }
        values
    }

    fn pair_round_by_column(&self, tail: &[F], end: usize) -> [F; 2] {
        let (column_point, rest) = tail.split_at(self.shape.columns_log);
        let (fold_point, row_point) = rest.split_at(FOLD_LOG);
        let columns = equality_table(column_point);
        let columns = &columns[..self.lanes.columns];
        let folds = equality_table(fold_point);
        let rows = equality_table(row_point);
        let octant = self.shape.rows() / 8;
        let unit = self
            .lanes
            .unit_weight(&tail[..self.shape.columns_log + FOLD_LOG]);

        (&rows)
            .into_par_iter()
            .enumerate()
            .map(|(row, &row_weight)| {
                let cases: [[[F; 4]; 4]; ARITHMETIC_FOLDS] = std::array::from_fn(|fold| {
                    self.images.get(fold).map_or([[F::ONE; 4]; 4], |images| {
                        std::array::from_fn(|i| {
                            let left = images[row + i * octant];
                            let right = images[row + (i + 4) * octant];
                            [F::ONE, left, right, left * right]
                        })
                    })
                });
                let mut terms: [[ProductSum; 2]; ARITHMETIC_FOLDS] = Default::default();
                for (block, weights) in columns.chunks(64).enumerate() {
                    let masks = std::array::from_fn::<_, 4, _>(|i| {
                        [
                            self.mask(row + i * octant, block),
                            self.mask(row + (i + 4) * octant, block),
                        ]
                    });
                    for (column, &weight) in weights.iter().enumerate() {
                        let patterns = masks.map(|[low, high]| {
                            (((low >> column) & 1) | (((high >> column) & 1) << 1)) as usize
                        });
                        for (table, [endpoint, quadratic]) in
                            cases[..self.images.len()].iter().zip(&mut terms)
                        {
                            let [a, b, c, d] = std::array::from_fn(|i| table[i][patterns[i]]);
                            let chosen = if end == 0 { a * c } else { b * d };
                            endpoint.add(weight, chosen);
                            quadratic.add(weight, (a + b) * (c + d));
                        }
                    }
                }
                let mut result = [unit, F::ZERO];
                for (&fold_weight, [endpoint, quadratic]) in
                    folds.iter().zip(terms).take(self.images.len())
                {
                    result[0] += endpoint.sum() * fold_weight;
                    result[1] += quadratic.sum() * fold_weight;
                }
                result.map(|value| value * row_weight)
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap()
    }

    /// Evaluate the first row round on pairs of leaves before allocating
    /// dense child tables for the penultimate layer.
    fn pair_round(&self, tail: &[F], end: usize) -> [F; 2] {
        // On narrow tables, iterating over columns costs less than forming
        // all the weighted intersections.
        if self.lanes.columns < 32 {
            return self.pair_round_by_column(tail, end);
        }
        let (column_point, rest) = tail.split_at(self.shape.columns_log);
        let (fold_point, row_point) = rest.split_at(FOLD_LOG);
        let column_weights = BitLinearMap::new(&equality_table(column_point)[..self.lanes.columns]);
        let fold_weights = equality_table(fold_point);
        let row_weights = equality_table(row_point);
        let octant = self.shape.rows() / 8;

        (&row_weights)
            .into_par_iter()
            .enumerate()
            .map(|(row, &row_weight)| {
                // Within each child, order the endpoint pair first.
                let pairs = [end, 1 - end, 2 + end, 3 - end]
                    .map(|i| [row + i * octant, row + (i + 4) * octant]);
                let mut left_endpoint = [F::ZERO; 3];
                let mut right_endpoint = [F::ZERO; 3];
                let mut intersections = [[[F::ZERO; 3]; 2]; 6];
                for block in 0..self.lanes.columns.div_ceil(64) {
                    let [[a, b], [c, d], [e, f], [g, h]] =
                        pairs.map(|pair| pair.map(|row| self.mask(row, block)));
                    let left = [a, b, a & b, c, d, c & d];
                    let right = [[e, f, e & f], [g, h, g & h]];
                    let weight = |mask: u64| column_weights.at(8 * block, &mask.to_le_bytes());
                    for i in 0..3 {
                        left_endpoint[i] += weight(left[i]);
                        right_endpoint[i] += weight(right[0][i]);
                    }
                    for (&mask, sums) in left.iter().zip(&mut intersections) {
                        for (right, sums) in right.iter().zip(sums) {
                            for (&other, sum) in right.iter().zip(sums) {
                                *sum += weight(mask & other);
                            }
                        }
                    }
                }

                // A pair of leaves expands as 1 + a*x + b*y + a*b*x*y.
                // The ones cancel in the quadratic term. Both coefficients
                // use the same weighted intersections for all integer folds.
                let mut result = [unit_lane_weight(fold_point, self.images.len()), F::ZERO];
                for (&fold_weight, images) in fold_weights.iter().zip(self.images.iter()) {
                    let [left, left_other, right, right_other] = pairs.map(|rows| {
                        let [a, b] = rows.map(|row| images[row] + F::ONE);
                        [a, b, a * b]
                    });
                    let mut endpoint = ProductSum::default();
                    let mut quadratic = ProductSum::default();
                    for i in 0..3 {
                        let [a, b] = intersections[i];
                        let mut a_sum = ProductSum::default();
                        let mut b_sum = ProductSum::default();
                        for j in 0..3 {
                            a_sum.add(a[j], right[j]);
                            b_sum.add(b[j], right_other[j]);
                        }
                        let a_sum = a_sum.sum();
                        endpoint.add(left[i], left_endpoint[i] + a_sum);
                        endpoint.add(right[i], right_endpoint[i]);
                        quadratic.add(left[i], a_sum + b_sum.sum());

                        let [a, b] = intersections[3 + i];
                        let mut other = ProductSum::default();
                        for j in 0..3 {
                            other.add(a[j], right[j]);
                            other.add(b[j], right_other[j]);
                        }
                        quadratic.add(left_other[i], other.sum());
                    }
                    result[0] += fold_weight * (F::ONE + endpoint.sum());
                    result[1] += fold_weight * quadratic.sum();
                }
                result.map(|value| value * row_weight)
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap()
    }

    #[cfg(test)]
    fn bind_leaf_tables(&self, challenge: F) -> Vec<F> {
        let quarter = self.shape.rows() / 4;
        self.leaf_layer(
            2 * quarter,
            [0, quarter],
            |row| row + (row & quarter),
            |[a, b]| {
                let left = (F::ONE + challenge) * (F::ONE + a);
                let right = challenge * (F::ONE + b);
                [F::ONE, F::ONE + left, F::ONE + right, F::ONE + left + right]
            },
        )
    }

    /// After the first row challenge each leaf is affine in two packed bits.
    /// Sum products of these forms using intersections of their column masks.
    fn leaf_second_round(&self, tail: &[F], end: usize, first: F) -> [F; 2] {
        let (column_point, rest) = tail.split_at(self.shape.columns_log);
        let (fold_point, row_point) = rest.split_at(FOLD_LOG);
        let column_weights = BitLinearMap::new(&equality_table(column_point)[..self.lanes.columns]);
        let fold_weights = equality_table(fold_point);
        let row_weights = equality_table(row_point);
        let octant = self.shape.rows() / 8;
        let first_weights = [F::ONE + first, F::ONE + first, first, first];
        let active = [end, end + 2];

        (&row_weights)
            .into_par_iter()
            .enumerate()
            .map(|(row, &row_weight)| {
                let left_rows = std::array::from_fn(|i| row + i * octant);
                let right_rows = left_rows.map(|r| r + 4 * octant);
                let mut left_sums = [F::ZERO; 2];
                let mut right_sums = [F::ZERO; 2];
                let mut cross = [[F::ZERO; 4]; 4];
                for block in 0..self.lanes.columns.div_ceil(64) {
                    let left = left_rows.map(|r| self.mask(r, block));
                    let right = right_rows.map(|r| self.mask(r, block));
                    let weight = |bits: u64| column_weights.at(8 * block, &bits.to_le_bytes());
                    for (i, j) in active.into_iter().enumerate() {
                        left_sums[i] += weight(left[j]);
                        right_sums[i] += weight(right[j]);
                    }
                    for (i, row) in cross.iter_mut().enumerate() {
                        for (j, term) in row.iter_mut().enumerate() {
                            *term += weight(left[i] & right[j]);
                        }
                    }
                }

                let mut result = [unit_lane_weight(fold_point, self.images.len()), F::ZERO];
                for (&fold_weight, images) in fold_weights.iter().zip(self.images.iter()) {
                    let coefficients = |rows: [usize; 4]| {
                        std::array::from_fn::<_, 4, _>(|i| {
                            first_weights[i] * (images[rows[i]] + F::ONE)
                        })
                    };
                    let left = coefficients(left_rows);
                    let right = coefficients(right_rows);
                    let mut endpoint = F::ONE;
                    for (i, j) in active.into_iter().enumerate() {
                        endpoint += left[j] * left_sums[i] + right[j] * right_sums[i];
                    }
                    let mut quadratic = F::ZERO;
                    for i in 0..4 {
                        let even = cross[i][0] * right[0] + cross[i][2] * right[2];
                        let odd = cross[i][1] * right[1] + cross[i][3] * right[3];
                        quadratic += left[i] * (even + odd);
                        if i % 2 == end {
                            endpoint += left[i] * [even, odd][end];
                        }
                    }
                    result[0] += fold_weight * endpoint;
                    result[1] += fold_weight * quadratic;
                }
                result.map(|value| value * row_weight)
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap()
    }

    fn leaf_round(&self, tail: &[F], end: usize) -> [F; 2] {
        let (column_point, rest) = tail.split_at(self.shape.columns_log);
        let (fold_point, row_point) = rest.split_at(FOLD_LOG);
        let column_weights = BitLinearMap::new(&equality_table(column_point)[..self.lanes.columns]);
        let fold_weights = equality_table(fold_point);
        let row_weights = equality_table(row_point);
        let quarter = self.shape.rows() / 4;

        (&row_weights)
            .into_par_iter()
            .enumerate()
            .map(|(row, &row_weight)| {
                let rows = [row, row + quarter, row + 2 * quarter, row + 3 * quarter];
                let mut column_sums = [F::ZERO; 6];
                for block in 0..self.lanes.columns.div_ceil(64) {
                    let [a, b, c, d] = rows.map(|r| self.mask(r, block));
                    let endpoints = if end == 0 { [a, c] } else { [b, d] };
                    let masks = [endpoints[0], endpoints[1], a & c, a & d, b & c, b & d];
                    for (sum, mask) in column_sums.iter_mut().zip(masks) {
                        *sum += column_weights.at(8 * block, &mask.to_le_bytes());
                    }
                }
                // A leaf has value 1 + delta * bit. Thus the endpoint uses
                // two marginal sums and one intersection. In a difference of
                // two leaves the ones cancel, leaving four intersections for
                // the leading coefficient. The sums are shared by the folds.
                let [left, right, ac, ad, bc, bd] = column_sums;
                let endpoint_intersection = if end == 0 { ac } else { bd };
                let mut result = [unit_lane_weight(fold_point, self.images.len()), F::ZERO];
                for (&fold_weight, images) in fold_weights.iter().zip(self.images.iter()) {
                    let [a, b, c, d] = rows.map(|r| images[r] + F::ONE);
                    let (l, r) = if end == 0 { (a, c) } else { (b, d) };
                    let endpoint = F::ONE + left * l + right * r + endpoint_intersection * (l * r);
                    let quadratic = a * (ac * c + ad * d) + b * (bc * c + bd * d);
                    result[0] += fold_weight * endpoint;
                    result[1] += fold_weight * quadratic;
                }
                result.map(|value| value * row_weight)
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap()
    }
}

/// Put the low 16 mask bits into the low bits of consecutive nibbles.
#[inline]
fn spread_nibbles(mask: u64) -> u64 {
    let mask = mask & 0xffff;
    let mask = (mask | (mask << 24)) & 0x0000_00ff_0000_00ff;
    let mask = (mask | (mask << 12)) & 0x000f_000f_000f_000f;
    let mask = (mask | (mask << 6)) & 0x0303_0303_0303_0303;
    (mask | (mask << 3)) & 0x1111_1111_1111_1111
}

/// Transpose a tile of 64 column words into 64 row masks, with bit zero
/// denoting the first row or column.
fn transpose(words: &mut [u64]) {
    fn swap<const SHIFT: usize>(words: &mut [u64], mask: u64) {
        for group in words.chunks_exact_mut(2 * SHIFT) {
            let (lo, hi) = group.split_at_mut(SHIFT);
            for (lo, hi) in lo.iter_mut().zip(hi) {
                let exchange = ((*lo >> SHIFT) ^ *hi) & mask;
                *lo ^= exchange << SHIFT;
                *hi ^= exchange;
            }
        }
    }
    swap::<32>(words, 0x0000_0000_ffff_ffff);
    swap::<16>(words, 0x0000_ffff_0000_ffff);
    swap::<8>(words, 0x00ff_00ff_00ff_00ff);
    swap::<4>(words, 0x0f0f_0f0f_0f0f_0f0f);
    swap::<2>(words, 0x3333_3333_3333_3333);
    swap::<1>(words, 0x5555_5555_5555_5555);
}

mod auxiliary;
mod leaf_cross;
pub(in crate::plonk::hinoki) mod transcript_masks;
pub(super) use auxiliary::Tree as AuxiliaryTree;
pub(super) use transcript_masks::Layout as MaskLayout;
use transcript_masks::{Affine, State as MaskState};

#[derive(Clone, Copy)]
pub(super) enum WitnessProducts {
    #[cfg(test)]
    Stream,
    Reuse,
}

struct ExtraLanes {
    coordinate: F,
    trees: Option<Vec<AuxiliaryTree>>,
    witness_products: WitnessProducts,
}

/// The first product joins two blocks of lanes. Subsequent layers put that
/// coordinate below the row coordinates, so the packed witness routines still
/// process an ordinary witness row table. The auxiliary lanes contribute
/// corrections to each row sumcheck and are materialized after the row folds.
pub(super) fn reduce_witness_with_auxiliary(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    active_columns: usize,
    images: &[Vec<F>],
    prover: Option<(&Packed, Vec<AuxiliaryTree>)>,
    mut point: Vec<F>,
    mut claim: Affine,
    masks: &mut MaskState<'_>,
    witness_products: WitnessProducts,
) -> Option<(Vec<F>, F, Affine)> {
    let (forest, trees) = prover.map_or((None, None), |(witness, trees)| {
        (
            Some(Forest::new(
                shape,
                images,
                witness,
                active_columns,
                witness_products,
            )),
            Some(trees),
        )
    });
    let width = shape.columns() * FOLD_LANES;
    let mut roots = forest
        .as_ref()
        .zip(trees.as_deref())
        .map(|(forest, trees)| {
            let mut roots = vec![F::ONE; 2 * width];
            let children = forest.internal.last().unwrap();
            let (left, right) = children.split_at(children.len() / 2);
            for (i, (&left, &right)) in left.iter().zip(right).enumerate() {
                roots[forest.lanes.index(i)] = left * right;
            }
            for tree in trees {
                tree.root(&mut roots);
            }
            roots
        });
    let mut layer = FoldedLayer::new(roots.as_deref_mut());
    layer.reduce(exchange, masks, &mut claim, &mut point)?;
    let (joined, coordinate) = finish_layer(exchange, masks, 0, layer.finish(), &claim)?;
    let mut extra = ExtraLanes {
        coordinate,
        trees,
        witness_products,
    };
    let (point, claim) = reduce_forest(exchange, shape, forest, point, joined, masks, &mut extra)?;
    Some((point, extra.coordinate, claim))
}

fn reduce_forest(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    mut forest: Option<Forest<'_>>,
    mut point: Vec<F>,
    mut claim: Affine,
    masks: &mut MaskState<'_>,
    extra: &mut ExtraLanes,
) -> Option<(Vec<F>, Affine)> {
    let column_and_fold = shape.columns_log + FOLD_LOG;
    // The omitted lanes all have constant-one leaves. Only the prover
    // materializes their complement.
    let lanes = forest.as_ref().map_or(
        ActiveLanes::full(shape.columns_log, ARITHMETIC_FOLDS),
        |forest| forest.lanes,
    );
    let packed_lanes = Some(lanes);
    let reuse_products = matches!(extra.witness_products, WitnessProducts::Reuse);
    for depth in 0..shape.rows_log {
        let branch = extra.coordinate;
        let mut auxiliary = extra.trees.as_deref_mut().map(|trees| {
            let mut lanes = point[..column_and_fold].to_vec();
            lanes.push(branch);
            auxiliary::Layer::new(trees, depth, depth + 1 == shape.rows_log, &lanes)
        });
        let mut row_round = |point: &mut [F], i: usize, coefficients: Option<[F; 2]>| {
            let y = point[i];
            let coefficients = coefficients.map(|coefficients| {
                let correction = auxiliary
                    .as_ref()
                    .unwrap()
                    .correction(&point[column_and_fold..i], y == F::ZERO);
                let weight = F::ONE + branch;
                [
                    coefficients[0] * weight + branch + correction[0],
                    coefficients[1] * weight + correction[1],
                ]
            });
            let at = reduce_round(exchange, masks, &mut claim, y, coefficients)?;
            if let Some(auxiliary) = &mut auxiliary {
                auxiliary.bind(i - column_and_fold, at);
            }
            point[i] = at;
            Some(at)
        };
        let mut rounds = point.len();
        let packed = if depth + 1 == shape.rows_log && reuse_products {
            let tail = rounds - 3;
            let cross = forest
                .as_ref()
                .map(|forest| leaf_cross::CrossSums::new(forest, &point[..tail]));
            let mut challenges = [F::ZERO; 3];
            for i in 0..3 {
                rounds -= 1;
                let end = usize::from(point[rounds] == F::ZERO);
                let coefficients = cross
                    .as_ref()
                    .map(|cross| cross.round(&challenges[..i], &point[tail..rounds], end));
                challenges[i] = row_round(&mut point, rounds, coefficients)?;
            }
            Some(PackedLayer::bound_leaves(challenges[0], challenges[1]).bind_leaves(challenges[2]))
        } else if depth + 1 == shape.rows_log {
            rounds -= 1;
            let coefficients = forest.as_ref().map(|forest| {
                forest.leaf_round(&point[..rounds], usize::from(point[rounds] == F::ZERO))
            });
            let challenge = row_round(&mut point, rounds, coefficients)?;
            rounds -= 1;
            let coefficients = forest.as_ref().map(|forest| {
                forest.leaf_second_round(
                    &point[..rounds],
                    usize::from(point[rounds] == F::ZERO),
                    challenge,
                )
            });
            let second = row_round(&mut point, rounds, coefficients)?;
            Some(PackedLayer::bound_leaves(challenge, second))
        } else if depth + 2 == shape.rows_log {
            rounds -= 1;
            let y = point[rounds];
            let coefficients = forest
                .as_ref()
                .map(|forest| forest.pair_round(&point[..rounds], usize::from(y == F::ZERO)));
            let challenge = row_round(&mut point, rounds, coefficients)?;
            Some(PackedLayer::BoundPairs(challenge))
        } else if depth + 3 == shape.rows_log {
            Some(PackedLayer::QuarterProducts)
        } else if depth + 4 == shape.rows_log {
            Some(PackedLayer::EighthProducts)
        } else {
            None
        };
        let cached_products = packed.filter(|layer| {
            reuse_products
                && matches!(
                    layer,
                    PackedLayer::QuarterProducts | PackedLayer::EighthProducts
                )
        });
        let mut children = if let Some(layer) = cached_products {
            forest.as_mut().map(|forest| match layer {
                PackedLayer::EighthProducts => forest
                    .eighth_products
                    .take()
                    .expect("retained witness products"),
                _ => forest.materialize_packed_rows(layer),
            })
        } else if let Some(mut packed) = packed {
            if let PackedLayer::BoundLeaves { .. } = packed {
                // Stream the remaining packed leaf rounds before allocating
                // the reduced table. The lookup can hold four groups.
                while let PackedLayer::BoundLeaves { groups: 1 | 2, .. } = packed {
                    rounds -= 1;
                    let coefficients = forest.as_ref().map(|forest| {
                        forest.packed_round(packed, &point[..rounds], point[rounds] == F::ZERO)
                    });
                    let at = row_round(&mut point, rounds, coefficients)?;
                    packed = packed.bind_leaves(at);
                }
                forest
                    .as_ref()
                    .map(|forest| forest.materialize_packed_rows(packed))
            } else {
                // Stream the first round over the source rows. Only materialize
                // the half-sized layer once the challenge is known.
                rounds -= 1;
                let coefficients = forest.as_ref().map(|forest| {
                    forest.packed_round(packed, &point[..rounds], point[rounds] == F::ZERO)
                });
                let at = row_round(&mut point, rounds, coefficients)?;
                forest.as_ref().map(|forest| {
                    let stride = packed.rows(shape) / 4;
                    forest.fold_packed_rows(
                        packed,
                        2 * stride,
                        |row| {
                            let lo = row + (row & stride);
                            [lo, lo + stride]
                        },
                        |lo, hi| interpolate(lo, hi, at),
                    )
                })
            }
        } else {
            forest
                .as_mut()
                .map(|forest| forest.internal.pop().expect("retained product layer"))
        };
        let mut layer = FoldedLayer::new(children.as_deref_mut());
        // One row round would spend as much on the lane weights as it saves.
        if rounds - column_and_fold >= 2 {
            layer.scale_lanes(&point[..column_and_fold], lanes);
        }
        for i in (column_and_fold..rounds).rev() {
            let coefficients = layer.coefficients(&point[..i], point[i] == F::ZERO, packed_lanes);
            layer.pending = Some(row_round(&mut point, i, coefficients)?);
        }
        let mut padded = layer.pad(lanes);
        if let Some(auxiliary) = auxiliary {
            let witness_lanes = padded.as_mut().unwrap();
            let width = shape.columns() * FOLD_LANES;
            let mut lanes = vec![F::ONE; 4 * width];
            let (left, right) = lanes.split_at_mut(2 * width);
            left[..width].copy_from_slice(&witness_lanes[..width]);
            right[..width].copy_from_slice(&witness_lanes[width..]);
            auxiliary.add_to_children(left, right);
            padded = Some(lanes);
        }
        let mut layer = FoldedLayer::new(padded.as_deref_mut());
        let mut lane_point = point[..column_and_fold].to_vec();
        lane_point.push(extra.coordinate);
        layer.reduce(exchange, masks, &mut claim, &mut lane_point)?;
        extra.coordinate = lane_point[column_and_fold];
        point[..column_and_fold].copy_from_slice(&lane_point[..column_and_fold]);
        // The layer that joined the two blocks of lanes had depth zero.
        let (joined, next) = finish_layer(exchange, masks, 1 + depth, layer.finish(), &claim)?;
        claim = joined;
        point.push(next);
    }
    Some((point, claim))
}

fn finish_layer(
    exchange: &mut Exchange<'_>,
    masks: &mut MaskState<'_>,
    depth: usize,
    clear: Option<[F; 2]>,
    claim: &Affine,
) -> Option<(Affine, F)> {
    let [mut left, right] = masks.children(exchange, depth, clear)?;
    masks.product(exchange, depth, &left, &right, claim)?;
    let next = exchange.scalar()?;
    left.scale(F::ONE + next);
    left.add_scaled(&right, next);
    Some((left, next))
}

struct FoldedLayer<'a> {
    children: Option<(&'a mut [F], &'a mut [F])>,
    pending: Option<F>,
    /// The inverses of the lane weights that the left children carry.
    scaled: Option<Vec<F>>,
    /// The lane weights, until the first row round has applied them.
    unscaled: Option<Vec<F>>,
}

impl<'a> FoldedLayer<'a> {
    fn new(children: Option<&'a mut [F]>) -> Self {
        Self {
            children: children.map(|values| values.split_at_mut(values.len() / 2)),
            pending: None,
            scaled: None,
            unscaled: None,
        }
    }

    /// Have the left children carry the weights of their lanes at
    /// `lane_point`, which stays fixed while the row coordinates are reduced.
    /// The first row round multiplies them in as it reads the children. Each
    /// row round then leaves the lane weights out of its sums, and
    /// [`Self::pad`] divides them out again. A zero weight has no inverse, so
    /// the layer then stays as it is.
    fn scale_lanes(&mut self, lane_point: &[F], lanes: ActiveLanes) {
        if self.children.is_none() {
            return;
        }
        let mut weights = equality_table(lane_point);
        lanes.compact(&mut weights);
        if let Some(inverses) = batch_inverse(&weights) {
            self.scaled = Some(inverses);
            self.unscaled = Some(weights);
        }
    }

    /// Reduce every coordinate of a lane point, from the last to the first.
    fn reduce(
        &mut self,
        exchange: &mut Exchange<'_>,
        masks: &mut MaskState<'_>,
        claim: &mut Affine,
        point: &mut [F],
    ) -> Option<()> {
        for i in (0..point.len()).rev() {
            let y = point[i];
            let coefficients = self.coefficients(&point[..i], y == F::ZERO, None);
            let challenge = reduce_round(exchange, masks, claim, y, coefficients)?;
            self.pending = Some(challenge);
            point[i] = challenge;
        }
        Some(())
    }

    fn coefficients(
        &mut self,
        tail: &[F],
        send_one: bool,
        packed_lanes: Option<ActiveLanes>,
    ) -> Option<[F; 2]> {
        let (left, right) = self.children.take()?;
        let weights = match packed_lanes {
            Some(lanes) if self.scaled.is_some() => RoundWeights::rows(tail, send_one, lanes),
            _ => RoundWeights::new(tail, send_one, packed_lanes),
        };
        let lane_weights = self.unscaled.take();
        let (round, left, right) = match (self.pending, lane_weights) {
            (None, Some(lanes)) => (weights.scale_and_evaluate(left, right, &lanes), left, right),
            (None, None) => (weights.evaluate(left, right), left, right),
            (Some(at), None) => weights.fold_round(left, right, at),
            (Some(_), Some(_)) => unreachable!("the first row round of a layer has no challenge"),
        };
        self.children = Some((left, right));
        Some(round)
    }

    /// Unused fold lanes stay implicit until only one row remains.
    /// Apply the last row challenge and restore the unit entries before
    /// reducing the fold and column coordinates.
    fn pad(self, lanes: ActiveLanes) -> Option<Vec<F>> {
        let (left, right) = self.children?;
        let active = lanes.count();
        let width = lanes.full_columns * FOLD_LANES;
        let mut padded = vec![F::ONE; 2 * width];
        for (row, child) in padded.chunks_exact_mut(width).zip([left, right]) {
            if let Some(at) = self.pending {
                let (lo, hi) = child.split_at(active);
                debug_assert_eq!(hi.len(), active);
                for (i, (&lo, &hi)) in lo.iter().zip(hi).enumerate() {
                    row[lanes.index(i)] = interpolate(lo, hi, at);
                }
            } else {
                for (i, &value) in child.iter().enumerate() {
                    row[lanes.index(i)] = value;
                }
            }
        }
        // Weights that no row round applied are not there to divide out.
        if let (Some(inverses), None) = (&self.scaled, &self.unscaled) {
            for (i, &inverse) in inverses.iter().enumerate() {
                padded[lanes.index(i)] *= inverse;
            }
        }
        Some(padded)
    }

    fn finish(self) -> Option<[F; 2]> {
        let evaluate = |values: &[F]| {
            self.pending
                .map_or(values[0], |at| interpolate(values[0], values[1], at))
        };
        let (left, right) = self.children?;
        Some([evaluate(left), evaluate(right)])
    }
}

/// For q = sum eq(y_tail, x_tail) L R, the incoming claim is
/// (1+y) q(0) + y q(1). Send q's leading coefficient and the endpoint
/// whose complement has nonzero weight.
fn reduce_round(
    exchange: &mut Exchange<'_>,
    masks: &mut MaskState<'_>,
    claim: &mut Affine,
    y: F,
    coefficients: Option<[F; 2]>,
) -> Option<F> {
    let endpoint = masks.round_field(exchange, || coefficients.unwrap()[0])?;
    let high = masks.round_field(exchange, || coefficients.unwrap()[1])?;
    let x = exchange.scalar()?;
    let (prior_weight, endpoint_weight) = if y == F::ZERO {
        (F::ONE + x, x)
    } else {
        let prior_weight = x * y.inverse();
        (prior_weight, F::ONE + x + (F::ONE + y) * prior_weight)
    };
    claim.scale(prior_weight);
    claim.add_scaled(&endpoint, endpoint_weight);
    claim.add_scaled(&high, x * (F::ONE + x));
    Some(x)
}

fn add_round([a, b]: [F; 2], [c, d]: [F; 2]) -> [F; 2] {
    [a + c, b + d]
}

fn unit_lane_weight(fold_point: &[F], active_folds: usize) -> F {
    // The upper two of the four fold lanes hold only ones.
    debug_assert_eq!(active_folds, 2);
    fold_point[1]
}

struct RoundWeights {
    low: Vec<F>,
    high: Vec<F>,
    send_one: bool,
    constant: F,
    /// The entries of a block whose left values already carry their low
    /// weights, in which case `low` is empty.
    scaled: usize,
}

/// The inverse of each value, or `None` if one of them is zero.
fn batch_inverse(values: &[F]) -> Option<Vec<F>> {
    let mut product = F::ONE;
    let mut inverses: Vec<F> = values
        .iter()
        .map(|&value| {
            let prefix = product;
            product *= value;
            prefix
        })
        .collect();
    if product == F::ZERO {
        return None;
    }
    let mut inverse = product.inverse();
    for (prefix, &value) in inverses.iter_mut().zip(values).rev() {
        *prefix *= inverse;
        inverse *= value;
    }
    Some(inverses)
}

impl RoundWeights {
    fn new(tail: &[F], send_one: bool, packed_lanes: Option<ActiveLanes>) -> Self {
        let lanes = packed_lanes.unwrap_or(ActiveLanes::full(0, ARITHMETIC_FOLDS));
        let columns_log = lanes.full_columns.ilog2() as usize;
        let row_log = columns_log + FOLD_LOG;
        let row_round = packed_lanes.is_some() && tail.len() >= row_log;
        let mut split = tail.len().div_ceil(2);
        if row_round && (lanes.columns != lanes.full_columns || split > columns_log) {
            // Keep the fold coordinates together. A truncated column
            // interval also needs all column coordinates on the same side.
            split = split.max(row_log);
        }
        let mut low = equality_table(&tail[..split]);
        let mut high = equality_table(&tail[split..]);
        let constant = if row_round {
            // Unit lanes contribute only to the endpoint.
            if split >= row_log {
                lanes.compact(&mut low);
            } else {
                ActiveLanes::full(columns_log - split, lanes.folds).compact(&mut high);
            }
            lanes.unit_weight(&tail[..row_log])
        } else {
            F::ZERO
        };
        Self {
            low,
            high,
            send_one,
            constant,
            scaled: 0,
        }
    }

    /// The weights of a row round over left values that carry the weights
    /// of their lanes. A block is one row of the active lanes.
    fn rows(tail: &[F], send_one: bool, lanes: ActiveLanes) -> Self {
        let row_log = lanes.full_columns.ilog2() as usize + FOLD_LOG;
        Self {
            low: Vec::new(),
            high: equality_table(&tail[row_log..]),
            send_one,
            constant: lanes.unit_weight(&tail[..row_log]),
            scaled: lanes.count(),
        }
    }

    /// Entries of a block.
    fn size(&self) -> usize {
        if self.scaled != 0 {
            self.scaled
        } else {
            self.low.len()
        }
    }

    fn block(&self, high: F, mut load: impl FnMut(usize) -> [F; 4]) -> [F; 2] {
        let mut endpoint = ProductSum::default();
        let mut quadratic = ProductSum::default();
        for i in 0..self.scaled {
            let [a0, a1, b0, b1] = load(i);
            let (a, b) = if self.send_one { (a1, b1) } else { (a0, b0) };
            endpoint.add(a, b);
            quadratic.add(a0 + a1, b0 + b1);
        }
        for (i, &w) in self.low.iter().enumerate() {
            let [a0, a1, b0, b1] = load(i);
            let (a, b) = if self.send_one { (a1, b1) } else { (a0, b0) };
            endpoint.add(w, a * b);
            quadratic.add(w, (a0 + a1) * (b0 + b1));
        }
        [endpoint.sum() * high, quadratic.sum() * high]
    }

    fn evaluate(&self, a: &[F], b: &[F]) -> [F; 2] {
        let half = a.len() / 2;
        let mut coefficients = (&self.high)
            .into_par_iter()
            .enumerate()
            .map(|(block, &high)| {
                let start = block * self.size();
                self.block(high, |j| {
                    let i = start + j;
                    [a[i], a[i + half], b[i], b[i + half]]
                })
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap();
        coefficients[0] += self.constant;
        coefficients
    }

    /// [`Self::evaluate`] for the first round of [`Self::rows`], which also
    /// multiplies each value of `a` by the weight of its lane.
    fn scale_and_evaluate(&self, a: &mut [F], b: &[F], lanes: &[F]) -> [F; 2] {
        let size = self.size();
        assert_eq!(size, lanes.len());
        let half = a.len() / 2;
        let (a0, a1) = a.split_at_mut(half);
        let (b0, b1) = b.split_at(half);
        #[cfg(feature = "multicore")]
        let blocks = a0
            .par_chunks_exact_mut(size)
            .zip(a1.par_chunks_exact_mut(size))
            .zip(b0.par_chunks_exact(size))
            .zip(b1.par_chunks_exact(size));
        #[cfg(not(feature = "multicore"))]
        let blocks = a0
            .chunks_exact_mut(size)
            .zip(a1.chunks_exact_mut(size))
            .zip(b0.chunks_exact(size))
            .zip(b1.chunks_exact(size));
        let mut coefficients = blocks
            .enumerate()
            .map(|(block, (((a0, a1), b0), b1))| {
                self.block(self.high[block], |i| {
                    a0[i] *= lanes[i];
                    a1[i] *= lanes[i];
                    [a0[i], a1[i], b0[i], b1[i]]
                })
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap();
        coefficients[0] += self.constant;
        coefficients
    }

    /// Apply the previous challenge while accumulating this round's
    /// coefficients, retaining only the folded halves for the next round.
    fn fold_round<'a>(
        &self,
        left: &'a mut [F],
        right: &'a mut [F],
        challenge: F,
    ) -> ([F; 2], &'a mut [F], &'a mut [F]) {
        let half = left.len() / 2;
        let (left, left_hi) = left.split_at_mut(half);
        let (right, right_hi) = right.split_at_mut(half);
        let (a0, a1) = left.split_at_mut(half / 2);
        let (a2, a3) = left_hi.split_at(half / 2);
        let (b0, b1) = right.split_at_mut(half / 2);
        let (b2, b3) = right_hi.split_at(half / 2);
        let size = self.size();
        #[cfg(feature = "multicore")]
        let blocks = a0
            .par_chunks_exact_mut(size)
            .zip(a1.par_chunks_exact_mut(size))
            .zip(b0.par_chunks_exact_mut(size))
            .zip(b1.par_chunks_exact_mut(size));
        #[cfg(not(feature = "multicore"))]
        let blocks = a0
            .chunks_exact_mut(size)
            .zip(a1.chunks_exact_mut(size))
            .zip(b0.chunks_exact_mut(size))
            .zip(b1.chunks_exact_mut(size));
        let mut coefficients = blocks
            .enumerate()
            .map(|(block, (((a0, a1), b0), b1))| {
                let start = block * size;
                self.block(self.high[block], |i| {
                    let j = start + i;
                    a0[i] = interpolate(a0[i], a2[j], challenge);
                    a1[i] = interpolate(a1[i], a3[j], challenge);
                    b0[i] = interpolate(b0[i], b2[j], challenge);
                    b1[i] = interpolate(b1[i], b3[j], challenge);
                    [a0[i], a1[i], b0[i], b1[i]]
                })
            })
            .the_best_reduce(|| [F::ZERO; 2], add_round)
            .unwrap();
        coefficients[0] += self.constant;
        (coefficients, left, right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_products_match_the_dense_terminal_evaluation() {
        for mode in [WitnessProducts::Stream, WitnessProducts::Reuse] {
            joined_products_with_column_prefix(4, mode);
            joined_products_with_column_prefix(3, mode);
        }
    }

    fn joined_products_with_column_prefix(active_columns: usize, mode: WitnessProducts) {
        let shape = Shape::new(7, 2).unwrap();
        let width = shape.columns() * FOLD_LANES;
        let active = shape.columns() * ARITHMETIC_FOLDS;
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words.iter_mut().enumerate() {
            *word = (17 + i as u64).wrapping_mul(0xa2b6_0434_7e5a_a946);
        }
        let images: [_; ARITHMETIC_FOLDS] = std::array::from_fn(|fold| {
            (0..shape.rows())
                .map(|row| F::from_bits((1 + row + fold * 73) as u128 * 0x1_5566_ee88_ac75))
                .collect::<Vec<_>>()
        });
        let mut dense = vec![vec![F::ONE; shape.rows()]; 2 * width];
        for (lane, column) in dense[..active].iter_mut().enumerate() {
            let (fold, col) = (lane / shape.columns(), lane % shape.columns());
            for (row, value) in column.iter_mut().enumerate() {
                if col < active_columns && witness.bit(col * shape.rows() + row) {
                    *value = images[fold][row];
                }
            }
        }
        let positions = [(active, 128), (width + 1, 13), (width + active, 37)];
        for (lane, len) in positions {
            for (i, v) in dense[lane][..len].iter_mut().enumerate() {
                *v = F::from_bits((i as u128 + 3) * 0x1253_fe11_6071);
            }
        }
        let trees =
            positions.map(|(lane, len)| AuxiliaryTree::new(lane, dense[lane][..len].to_vec()));
        let mut exchange = Exchange {
            transcript: super::super::Blake3Transcript::with_domain("combined GKR test"),
            wire: super::super::Wire::new(),
            compact_work: true,
        };
        let lane_log = shape.columns_log + FOLD_LOG;
        let challenge = exchange.challenge(lane_log).unwrap();
        let root = equality_table(&challenge)
            .into_iter()
            .zip(dense[..width].iter().zip(&dense[width..]))
            .fold(F::ZERO, |sum, (w, (left, right))| {
                sum + w * left
                    .iter()
                    .chain(right)
                    .fold(F::ONE, |product, &v| product * v)
            });
        // As in the opening, one more layer joins the two blocks of lanes.
        let layout = MaskLayout::new(shape).with_tree(lane_log + shape.rows_log, 1);
        let mut pads: Vec<_> = (0..layout.words())
            .map(|i| F::from_bits((i as u128 + 5) * 0x2f17_93a1_44d5))
            .collect();
        layout.prepare(&mut pads);
        let mut masks = MaskState::new(layout, Some(&pads));
        let (point, branch, reduced) = reduce_witness_with_auxiliary(
            &mut exchange,
            shape,
            active_columns,
            &images,
            Some((&witness, trees.into())),
            challenge,
            Affine::public(root),
            &mut masks,
            mode,
        )
        .unwrap();
        let mut lane_point = point[..lane_log].to_vec();
        lane_point.push(branch);
        let row_weights = equality_table(&point[lane_log..]);
        let expected = equality_table(&lane_point)
            .into_iter()
            .zip(dense)
            .fold(F::ZERO, |sum, (weight, lane)| {
                sum + weight * super::super::dot(&lane, &row_weights)
            });
        // The announced value and the weighted pads give the clear claim.
        let (announced, weights) = masks.finish(&mut exchange, reduced).unwrap();
        assert_eq!(announced + super::super::dot(&pads, &weights), expected);
    }

    // Scaling the left children by their lane weights must leave every row
    // round and the padded children as they are without it.
    #[test]
    fn scaled_lanes_give_the_same_rounds_and_children() {
        let mut seed = 0x1319_8a2e_0370_7344_u128;
        let mut next = || {
            seed = seed
                .wrapping_mul(0x2545_f491_4f6c_dd1d_0000_0001)
                .wrapping_add(0x9e37_79b9_7f4a_7c15);
            F::from_bits(seed ^ (seed >> 57))
        };
        for (columns_log, active_columns, row_log) in [(2, 4, 3), (3, 5, 4), (0, 1, 2)] {
            let lanes = ActiveLanes {
                columns: active_columns,
                ..ActiveLanes::full(columns_log, ARITHMETIC_FOLDS)
            };
            let lane_log = columns_log + FOLD_LOG;
            let children: Vec<F> = (0..lanes.count() << (row_log + 1))
                .map(|_| next())
                .collect();
            let point: Vec<F> = (0..lane_log + row_log).map(|_| next()).collect();
            let challenges: Vec<F> = (0..row_log).map(|_| next()).collect();
            let run = |scale: bool, point: &[F]| {
                let mut children = children.clone();
                let mut layer = FoldedLayer::new(Some(&mut children));
                if scale {
                    layer.scale_lanes(&point[..lane_log], lanes);
                }
                let scaled = layer.scaled.is_some();
                let mut rounds = Vec::new();
                for (i, &challenge) in (lane_log..point.len()).rev().zip(&challenges) {
                    let send_one = (i - lane_log).is_multiple_of(2);
                    rounds.push(layer.coefficients(&point[..i], send_one, Some(lanes)));
                    layer.pending = Some(challenge);
                }
                (rounds, layer.pad(lanes), scaled)
            };
            let (expected, padded, _) = run(false, &point);
            let (rounds, scaled_padded, scaled) = run(true, &point);
            assert!(scaled);
            assert_eq!(rounds, expected);
            assert_eq!(scaled_padded, padded);

            // A zero lane weight has no inverse. The layer stays unscaled.
            let mut boolean = point.clone();
            boolean[0] = F::ZERO;
            let (expected, padded, _) = run(false, &boolean);
            let (rounds, unscaled_padded, scaled) = run(true, &boolean);
            assert!(!scaled);
            assert_eq!(rounds, expected);
            assert_eq!(unscaled_padded, padded);
        }
    }

    #[test]
    fn batch_inverse_inverts_each_value_and_refuses_zero() {
        let values: Vec<F> = (1..40u128)
            .map(|i| F::from_bits(i * 0x7f4a_7c15_9e37_79b9))
            .collect();
        let inverses = batch_inverse(&values).unwrap();
        for (&value, &inverse) in values.iter().zip(&inverses) {
            assert_eq!(value * inverse, F::ONE);
        }
        assert_eq!(batch_inverse(&[]), Some(Vec::new()));
        let mut values = values;
        values[17] = F::ZERO;
        assert_eq!(batch_inverse(&values), None);
    }

    #[test]
    fn row_weights_match_dense_active_lanes() {
        for columns_log in 0..=8 {
            let width = 1 << columns_log;
            for row_log in 0..=4 {
                let point: Vec<_> = (0..columns_log + FOLD_LOG + row_log)
                    .map(|i| F::from_bits((i + 1) as u128 * 0x39f2_b4c6_ad72))
                    .collect();
                let weights = RoundWeights::new(
                    &point,
                    false,
                    Some(ActiveLanes::full(columns_log, ARITHMETIC_FOLDS)),
                );
                let dense = equality_table(&point);
                let mut active = dense
                    .chunks_exact(width * FOLD_LANES)
                    .flat_map(|row| row[..width * ARITHMETIC_FOLDS].iter().copied());
                for &high in &weights.high {
                    for &low in &weights.low {
                        assert_eq!(active.next(), Some(high * low));
                    }
                }
                assert_eq!(active.next(), None);
                assert_eq!(
                    weights.constant,
                    dense
                        .chunks_exact(width * FOLD_LANES)
                        .fold(F::ZERO, |sum, row| {
                            row[width * ARITHMETIC_FOLDS..]
                                .iter()
                                .fold(sum, |sum, value| sum + *value)
                        }),
                );
            }
        }
    }

    #[test]
    fn packed_leaf_round_matches_dense_products() {
        for columns_log in [0, 2, 3, 4, 5, 6, 7] {
            let shape = Shape::new(7, columns_log).unwrap();
            let mut witness = Packed::new(1 << shape.log_bits());
            for (i, word) in witness.words.iter_mut().enumerate() {
                *word = (17 + i as u64).wrapping_mul(0xa2b6_0434_7e5a_a946);
            }
            let images: [_; ARITHMETIC_FOLDS] = std::array::from_fn(|fold| {
                (0..shape.rows())
                    .map(|row| F::from_bits((1 + row + fold * 73) as u128 * 0x1_5566_ee88_ac75))
                    .collect::<Vec<_>>()
            });
            let forest = Forest::new(
                shape,
                &images,
                &witness,
                shape.columns(),
                WitnessProducts::Stream,
            );
            let quarter = shape.rows() / 4;
            let tail: Vec<_> = (0..shape.log_bits() + FOLD_LOG - 2)
                .map(|i| F::from_bits((1 + i) as u128 * 0x8514_fc42))
                .collect();
            let eq = equality_table(&tail);
            let width = shape.columns();
            for end in [0, 1] {
                let mut dense = [F::ZERO; 2];
                for row in 0..quarter {
                    for fold in 0..FOLD_LANES {
                        for col in 0..width {
                            let [a, b, c, d] = std::array::from_fn(|offset| {
                                let row = row + offset * quarter;
                                if witness.bit(col * shape.rows() + row) {
                                    images.get(fold).map_or(F::ONE, |image| image[row])
                                } else {
                                    F::ONE
                                }
                            });
                            let index = (row * FOLD_LANES + fold) * width + col;
                            let product = if end == 0 { a * c } else { b * d };
                            dense[0] += product * eq[index];
                            dense[1] += (a + b) * (c + d) * eq[index];
                        }
                    }
                }
                assert_eq!(
                    forest.leaf_round(&tail, end),
                    dense,
                    "columns_log={columns_log}"
                );
            }

            let tail = &tail[..tail.len() - 1];
            let first = F::from_bits(0x8713_fa28);
            let next = F::from_bits(0xa319_a040);
            let leaf_tables = forest.bind_leaf_tables(first);
            let check = |tables: &[F], rounds: [[F; 2]; 2]| {
                let active = width * ARITHMETIC_FOLDS;
                let dense_width = width * FOLD_LANES;
                let mut padded = vec![F::ONE; tables.len() / active * dense_width];
                for (row, input) in padded
                    .chunks_exact_mut(dense_width)
                    .zip(tables.chunks_exact(active))
                {
                    row[..active].copy_from_slice(input);
                }
                let dense_stride = padded.len() / 4;
                let weights = equality_table(tail);
                for end in [0, 1] {
                    let mut expected = [F::ZERO; 2];
                    for (i, &weight) in weights.iter().enumerate() {
                        let [a, b, c, d] = std::array::from_fn(|j| padded[j * dense_stride + i]);
                        let product = if end == 0 { a * c } else { b * d };
                        expected[0] += weight * product;
                        expected[1] += weight * (a + b) * (c + d);
                    }
                    assert_eq!(rounds[end], expected, "columns_log={columns_log}");
                }
                let stride = tables.len() / 4;
                (0..stride)
                    .map(|i| interpolate(tables[i], tables[i + stride], next))
                    .chain(
                        (2 * stride..3 * stride)
                            .map(|i| interpolate(tables[i], tables[i + stride], next)),
                    )
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                forest.materialize_packed_rows(PackedLayer::bound_leaves(first, next)),
                check(
                    &leaf_tables,
                    [0, 1].map(|end| forest.leaf_second_round(tail, end, first))
                ),
            );

            let mut bound = PackedLayer::bound_leaves(first, next);
            let mut dense_leaves = forest.materialize_packed_rows(bound);
            for at in [first, next] {
                let stride = dense_leaves.len() / 4;
                dense_leaves = (0..stride)
                    .chain(2 * stride..3 * stride)
                    .map(|i| interpolate(dense_leaves[i], dense_leaves[i + stride], at))
                    .collect();
                bound = bound.bind_leaves(at);
                assert_eq!(forest.materialize_packed_rows(bound), dense_leaves);
            }

            // The streamed round sees the same four quarters as the
            // materialized layer, including the implicit fourth fold lane.
            for layer in [
                PackedLayer::QuarterProducts,
                PackedLayer::BoundPairs(first),
                PackedLayer::bound_leaves(first, next),
            ] {
                let packed = forest.materialize_packed_rows(layer);
                let (left, right) = packed.split_at(packed.len() / 2);
                for send_one in [false, true] {
                    let point = &tail[..tail.len() - 1];
                    let weights = RoundWeights::new(
                        point,
                        send_one,
                        Some(ActiveLanes::full(columns_log, ARITHMETIC_FOLDS)),
                    );
                    assert_eq!(
                        forest.packed_round(layer, point, send_one),
                        weights.evaluate(left, right)
                    );
                }
            }

            let half = shape.rows() / 2;
            let pair_tables =
                forest.leaf_layer(half, [0, half], |row| row, |[a, b]| [F::ONE, a, b, a * b]);
            assert_eq!(
                forest.materialize_packed_rows(PackedLayer::BoundPairs(next)),
                check(&pair_tables, [0, 1].map(|end| forest.pair_round(tail, end))),
            );
        }
    }
}
