//! EXPERIMENT (Keccak GKR): the prover of one layer.
//!
//! The sum of a layer is over `N * 1600` cells. The prover does not build a
//! table of field elements of that size. The rounds of the permutation
//! index run in two parts:
//!
//! - The first rounds read the states as bits. For a group of eight
//!   permutations, the round polynomials depend on the states only through
//!   the 36 values `sum_s P(s) (u(s') v(s'') + v(s') u(s''))` for two states
//!   `u`, `v` of the group, and through 8 linear values. Each is a sum of
//!   weights at the one bits of a bit vector: 200 table reads.
//! - Then one row of 1600 field elements for each group remains. The later
//!   rounds fold these rows.

use std::time::{Duration, Instant};

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

use super::{
    eq_table, layer_end, layers, read_inputs, read_lane, state_dot, Channel, Check, Gf,
    KeccakGkrError, Packed, Permutations, ProductSum, DENSE_CELLS, DENSE_ROUNDS, LANES, ROUNDS,
    SLICES, STATE_BITS,
};

/// The rounds that read the states as bits. A group has `2^3` permutations:
/// one byte holds one bit of each.
const PACKED_ROUNDS: usize = 3;

/// The states of all permutations: for each round, the input of chi.
pub(super) struct States {
    layers: Vec<Vec<[u64; LANES]>>,
    /// The outputs in the witness, and the outputs of the inputs.
    committed: Vec<[u64; LANES]>,
    computed: Vec<[u64; LANES]>,
}

impl States {
    /// Read the inputs from the witness and run each permutation. A
    /// permutation above the count has the input zero.
    pub(super) fn new(
        keccak: &Permutations,
        start: usize,
        witness: &Packed,
        check: Check,
    ) -> Result<Self, KeccakGkrError> {
        let count = keccak.len();
        let size = count.next_power_of_two();
        let mut states: Vec<_> = (0..ROUNDS).map(|_| Vec::with_capacity(size)).collect();
        let mut computed = Vec::with_capacity(size);
        let mut push = |input: &[u64; LANES]| {
            let (rounds, output) = layers(input);
            for (layer, state) in states.iter_mut().zip(rounds) {
                layer.push(state);
            }
            computed.push(output);
        };
        read_inputs(keccak, start, witness)
            .iter()
            .for_each(&mut push);
        (count..size).for_each(|_| push(&[0; LANES]));
        let mut committed: Vec<[u64; LANES]> = keccak
            .outputs
            .iter()
            .map(|&first| {
                std::array::from_fn(|lane| read_lane(witness, start + first as usize + 64 * lane))
            })
            .collect();
        committed.extend_from_slice(&computed[count..]);
        if check == Check::Refuse && committed != computed {
            return Err(KeccakGkrError::Unsatisfied);
        }
        Ok(Self {
            layers: states,
            committed,
            computed,
        })
    }

    pub(super) fn layer(&self, round: usize) -> &[[u64; LANES]] {
        &self.layers[round]
    }

    /// The multilinear extension of the outputs at `(tau, p)`. `cells` is
    /// the table `eq(p, .)`.
    pub(super) fn output_claim(&self, tau: &[Gf], cells: &[Gf], check: Check) -> Gf {
        let outputs = match check {
            Check::ClaimComputed => &self.computed,
            Check::Refuse | Check::ClaimCommitted => &self.committed,
        };
        let mut sum = ProductSum::default();
        for (output, &weight) in outputs.iter().zip(&eq_table(tau)) {
            sum.add(weight, state_dot(cells, output));
        }
        sum.sum()
    }
}

/// The time of each part of the layers, for the trace.
#[derive(Default)]
pub(super) struct Parts {
    pub(super) bits: Duration,
    pub(super) rows: Duration,
    pub(super) folds: Duration,
    pub(super) dense: Duration,
}

/// The end of the sumcheck of a layer.
pub(super) struct LayerEnd {
    /// The point of the permutation index.
    pub(super) instance: Vec<Gf>,
    /// The point of z (six coordinates) and y (three).
    pub(super) dense: Vec<Gf>,
    /// The values of `w` at this point for each `x`.
    pub(super) slices: [Gf; SLICES],
}

/// For each byte of a state, the sum of the weights at each subset of its
/// eight bits.
struct ByteTables(Vec<[Gf; 256]>);

impl ByteTables {
    fn new(weights: &[Gf]) -> Self {
        Self(weights.chunks(8).map(subset_sums).collect())
    }

    /// The sum of the weights at the one bits of a state.
    #[inline]
    fn sum(&self, state: &[u64; LANES]) -> Gf {
        let mut sum = Gf::ZERO;
        for (tables, lane) in self.0.chunks_exact(8).zip(state) {
            for (table, byte) in tables.iter().zip(lane.to_le_bytes()) {
                sum += table[usize::from(byte)];
            }
        }
        sum
    }
}

/// The sum of each subset of at most eight values. Bit `i` of the index
/// selects the value `i`.
fn subset_sums(values: &[Gf]) -> [Gf; 256] {
    let mut table = [Gf::ZERO; 256];
    for (i, &value) in values.iter().enumerate() {
        let width = 1 << i;
        for mask in 0..width {
            table[width + mask] = table[mask] + value;
        }
    }
    table
}

/// Transpose a matrix of 8 by 8 bits. Bit `8 * row + column` is one entry.
#[inline]
fn transpose(mut matrix: u64) -> u64 {
    let mut swap = (matrix ^ (matrix >> 7)) & 0x00aa_00aa_00aa_00aa;
    matrix ^= swap ^ (swap << 7);
    swap = (matrix ^ (matrix >> 14)) & 0x0000_cccc_0000_cccc;
    matrix ^= swap ^ (swap << 14);
    swap = (matrix ^ (matrix >> 28)) & 0x0000_0000_f0f0_f0f0;
    matrix ^ swap ^ (swap << 28)
}

/// The state read at `x + by` in place of `x`.
#[inline]
fn shifted(state: &[u64; LANES], by: usize) -> [u64; LANES] {
    std::array::from_fn(|lane| state[(lane % 5 + by) % 5 + lane - lane % 5])
}

/// The value `sum c_i^2 G_ii + sum_{i<j} c_i c_j G_ij` of a symmetric form.
/// `terms` holds the indices in increasing order with their coefficients.
fn quadratic(gram: &[Gf], size: usize, terms: &[(usize, Gf)]) -> Gf {
    let mut sum = ProductSum::default();
    for (position, &(i, left)) in terms.iter().enumerate() {
        sum.add(left * left, gram[i * size + i]);
        for &(j, right) in &terms[position + 1..] {
            sum.add(left * right, gram[i * size + j]);
        }
    }
    sum.sum()
}

/// For two rows of field elements `low` and `high`, with `d = low + high`:
/// `sum_s P(s) low(s') low(s'')` and `sum_s P(s) d(s') d(s'')`, where `s'`
/// and `s''` are `s` at `x + 1` and `x + 2`.
#[inline]
fn pair_products(weights: &[Gf], low: &[Gf], high: &[Gf]) -> (Gf, Gf) {
    let mut at_zero = ProductSum::default();
    let mut square = ProductSum::default();
    for y in 0..5 {
        let range = 320 * y..320 * (y + 1);
        let (weights, low, high) = (&weights[range.clone()], &low[range.clone()], &high[range]);
        for z in 0..64 {
            let a: [Gf; SLICES] = std::array::from_fn(|x| low[64 * x + z]);
            let d: [Gf; SLICES] = std::array::from_fn(|x| a[x] + high[64 * x + z]);
            for x in 0..SLICES {
                let weight = weights[64 * x + z];
                let (next, after) = ((x + 1) % SLICES, (x + 2) % SLICES);
                at_zero.add(weight, a[next] * a[after]);
                square.add(weight, d[next] * d[after]);
            }
        }
    }
    (at_zero.sum(), square.sum())
}

/// Run the sumcheck of one layer. `states` holds the state `w` of each
/// permutation. The claim is
/// `sum = sum_h eq(tau, h) sum_s P(s) (a + c + b * c)`.
pub(super) fn layer(
    states: &[[u64; LANES]],
    tau: &[Gf],
    weights: &[Gf],
    mut sum: Gf,
    sink: &mut impl Channel,
    parts: &mut Parts,
    check: Check,
) -> Result<LayerEnd, KeccakGkrError> {
    let log = tau.len();
    let packed = PACKED_ROUNDS.min(log);
    let group = 1usize << packed;
    let mut clock = Instant::now();
    let mut mark = |part: &mut Duration, grind: Duration| {
        let now = Instant::now();
        *part += now.duration_since(clock);
        *part = part.saturating_sub(grind);
        clock = now;
    };
    let grind_before = sink.grind();

    // The linear terms a + c: the cell s has the weight P(s) + P(s at x - 2).
    let linear_weights: Vec<_> = (0..STATE_BITS)
        .map(|cell| {
            let (lane, z) = (cell / 64, cell % 64);
            let before = (lane % 5 + 3) % 5 + lane - lane % 5;
            weights[cell] + weights[64 * before + z]
        })
        .collect();
    let product_tables = ByteTables::new(weights);
    let linear_tables = ByteTables::new(&linear_weights);

    // The values of each group, with the weight of the group.
    let group_weights = eq_table(&tau[packed..]);
    // EXPERIMENT (engineering pass): the blocks run on the threads of the
    // pool. Each value is the serial value, and the sums are XOR sums, so
    // the merge of the partial sums gives the serial sums.
    #[cfg(feature = "multicore")]
    let linear_values: Vec<Gf> = states
        .par_iter()
        .map(|state| linear_tables.sum(state))
        .collect();
    #[cfg(not(feature = "multicore"))]
    let linear_values: Vec<Gf> = states
        .iter()
        .map(|state| linear_tables.sum(state))
        .collect();
    let empty = || -> (Vec<ProductSum>, Vec<ProductSum>) {
        (
            (0..group * group).map(|_| ProductSum::default()).collect(),
            (0..group).map(|_| ProductSum::default()).collect(),
        )
    };
    let add_block =
        |(mut gram, mut linear): (Vec<ProductSum>, Vec<ProductSum>),
         ((block, values), &weight): ((&[[u64; LANES]], &[Gf]), &Gf)| {
            let next: Vec<_> = block.iter().map(|state| shifted(state, 1)).collect();
            let after: Vec<_> = block.iter().map(|state| shifted(state, 2)).collect();
            for i in 0..group {
                linear[i].add(weight, values[i]);
                let bits = std::array::from_fn(|lane| next[i][lane] & after[i][lane]);
                gram[i * group + i].add(weight, product_tables.sum(&bits));
                for j in i + 1..group {
                    let bits = std::array::from_fn(|lane| {
                        (next[i][lane] & after[j][lane]) ^ (next[j][lane] & after[i][lane])
                    });
                    gram[i * group + j].add(weight, product_tables.sum(&bits));
                }
            }
            (gram, linear)
        };
    #[cfg(feature = "multicore")]
    let (gram, linear) = states
        .par_chunks_exact(group)
        .zip(linear_values.par_chunks_exact(group))
        .zip(group_weights.par_iter())
        .with_min_len(8)
        .fold(empty, add_block)
        .reduce(
            empty,
            |(mut gram, mut linear), (other_gram, other_linear)| {
                for (sum, other) in gram.iter_mut().zip(&other_gram) {
                    sum.merge(other);
                }
                for (sum, other) in linear.iter_mut().zip(&other_linear) {
                    sum.merge(other);
                }
                (gram, linear)
            },
        );
    #[cfg(not(feature = "multicore"))]
    let (gram, linear) = states
        .chunks_exact(group)
        .zip(linear_values.chunks_exact(group))
        .zip(&group_weights)
        .fold(empty(), add_block);
    let gram: Vec<_> = gram.into_iter().map(ProductSum::sum).collect();
    let linear: Vec<_> = linear.into_iter().map(ProductSum::sum).collect();
    drop((product_tables, linear_tables));

    // The first rounds: each round polynomial is a form in the values above.
    let mut instance = Vec::with_capacity(log);
    let mut bound = vec![Gf::ONE];
    for round in 0..packed {
        let half = 1usize << round;
        let (mut at_zero, mut at_one, mut square) = (Gf::ZERO, Gf::ZERO, Gf::ZERO);
        for (block, &weight) in eq_table(&tau[round + 1..packed]).iter().enumerate() {
            let base = 2 * half * block;
            let terms: Vec<_> = (0..2 * half).map(|i| (base + i, bound[i % half])).collect();
            let (low, high) = terms.split_at(half);
            let value = |terms: &[(usize, Gf)]| {
                terms
                    .iter()
                    .fold(quadratic(&gram, group, terms), |sum, &(i, c)| {
                        sum + c * linear[i]
                    })
            };
            at_zero += weight * value(low);
            at_one += weight * value(high);
            square += weight * quadratic(&gram, group, &terms);
        }
        let first = at_zero + at_one + square;
        sink.send(first);
        sink.send(square);
        let at = sink.challenge()?;
        // The verifier takes q(0) from the claim.
        let constant = sum + tau[round] * (first + square);
        debug_assert!(check != Check::Refuse || constant == at_zero);
        sum = constant + at * (first + at * square);
        instance.push(at);
        bound = eq_table(&instance);
    }
    mark(&mut parts.bits, sink.grind() - grind_before);
    let grind_before = sink.grind();

    // One row of field elements for each group: the states of the group
    // at the point of the first rounds.
    let subsets = subset_sums(&bound);
    let mut rows = vec![Gf::ZERO; (states.len() >> packed) * STATE_BITS];
    let fill = |(row, block): (&mut [Gf], &[[u64; LANES]])| {
        for (lane, cells) in row.chunks_exact_mut(64).enumerate() {
            for (byte, cells) in cells.chunks_exact_mut(8).enumerate() {
                let matrix = block.iter().enumerate().fold(0u64, |matrix, (i, state)| {
                    matrix | (((state[lane] >> (8 * byte)) & 0xff) << (8 * i))
                });
                for (cell, index) in cells.iter_mut().zip(transpose(matrix).to_le_bytes()) {
                    *cell = subsets[usize::from(index)];
                }
            }
        }
    };
    let row_value = |values: &[Gf]| {
        let mut value = ProductSum::default();
        for (&value_i, &at) in values.iter().zip(&bound) {
            value.add(value_i, at);
        }
        value.sum()
    };
    // EXPERIMENT (engineering pass): each row is its own work, so the rows
    // run on the threads of the pool, in order.
    #[cfg(feature = "multicore")]
    let mut row_linear: Vec<Gf> = {
        rows.par_chunks_exact_mut(STATE_BITS)
            .zip(states.par_chunks_exact(group))
            .for_each(fill);
        linear_values
            .par_chunks_exact(group)
            .map(row_value)
            .collect()
    };
    #[cfg(not(feature = "multicore"))]
    let mut row_linear: Vec<Gf> = {
        rows.chunks_exact_mut(STATE_BITS)
            .zip(states.chunks_exact(group))
            .for_each(fill);
        linear_values.chunks_exact(group).map(row_value).collect()
    };
    drop(linear_values);
    mark(&mut parts.rows, Duration::ZERO);

    // The later rounds fold the rows.
    for round in packed..log {
        let pairs = row_linear.len() / 2;
        let pair_weights = eq_table(&tau[round + 1..]);
        let add_pair = |(mut at_zero, mut square): (ProductSum, ProductSum), pair: usize| {
            let weight = pair_weights[pair];
            let (low, high) = rows[2 * pair * STATE_BITS..][..2 * STATE_BITS].split_at(STATE_BITS);
            let (zero, two) = pair_products(weights, low, high);
            at_zero.add(weight, zero + row_linear[2 * pair]);
            square.add(weight, two);
            (at_zero, square)
        };
        // EXPERIMENT (engineering pass): the pairs run on the threads of
        // the pool. The sums are XOR sums, so the merge gives the serial
        // sums.
        #[cfg(feature = "multicore")]
        let (at_zero, square) = (0..pair_weights.len())
            .into_par_iter()
            .fold(|| (ProductSum::default(), ProductSum::default()), add_pair)
            .reduce(
                || (ProductSum::default(), ProductSum::default()),
                |(mut a, mut b), (c, d)| {
                    a.merge(&c);
                    b.merge(&d);
                    (a, b)
                },
            );
        #[cfg(not(feature = "multicore"))]
        let (at_zero, square) =
            (0..pair_weights.len()).fold((ProductSum::default(), ProductSum::default()), add_pair);
        let (at_zero, square) = (at_zero.sum(), square.sum());
        // The claim is q(0) + tau * (q_1 + q_2). It gives q_1.
        let first = if tau[round] != Gf::ZERO {
            (sum + at_zero) * tau[round].inverse() + square
        } else {
            let mut at_one = ProductSum::default();
            for (pair, &weight) in pair_weights.iter().enumerate() {
                let high = &rows[(2 * pair + 1) * STATE_BITS..][..STATE_BITS];
                let (one, _) = pair_products(weights, high, high);
                at_one.add(weight, one + row_linear[2 * pair + 1]);
            }
            at_zero + at_one.sum() + square
        };
        sink.send(first);
        sink.send(square);
        let at = sink.challenge()?;
        let constant = sum + tau[round] * (first + square);
        sum = constant + at * (first + at * square);
        instance.push(at);
        // EXPERIMENT (engineering pass): with more than one thread, the
        // folded rows go to a new buffer of half the size, so the pairs run
        // on the threads of the pool. Each folded entry is the serial value.
        #[cfg(feature = "multicore")]
        if maybe_rayon::current_num_threads() > 1 && pairs > 1 {
            let mut folded = vec![Gf::ZERO; pairs * STATE_BITS];
            folded
                .par_chunks_exact_mut(STATE_BITS)
                .zip(rows.par_chunks_exact(2 * STATE_BITS))
                .for_each(|(target, pair)| {
                    let (low, high) = pair.split_at(STATE_BITS);
                    for ((target, &low), &high) in target.iter_mut().zip(low).zip(high) {
                        *target = low + at * (low + high);
                    }
                });
            rows = folded;
        }
        let serial = rows.len() > pairs * STATE_BITS;
        for pair in 0..pairs {
            if serial {
                for cell in 0..STATE_BITS {
                    let low = rows[2 * pair * STATE_BITS + cell];
                    let high = rows[(2 * pair + 1) * STATE_BITS + cell];
                    rows[pair * STATE_BITS + cell] = low + at * (low + high);
                }
            }
            let (low, high) = (row_linear[2 * pair], row_linear[2 * pair + 1]);
            row_linear[pair] = low + at * (low + high);
        }
        rows.truncate(pairs * STATE_BITS);
        row_linear.truncate(pairs);
    }
    mark(&mut parts.folds, sink.grind() - grind_before);
    let grind_before = sink.grind();

    // The rounds of z and y. For each x, a table on the cube of z and y.
    let spread = |table: &[Gf]| -> Vec<Vec<Gf>> {
        (0..SLICES)
            .map(|x| {
                let mut cells = vec![Gf::ZERO; DENSE_CELLS];
                for y in 0..5 {
                    cells[64 * y..64 * (y + 1)].copy_from_slice(&table[64 * (x + 5 * y)..][..64]);
                }
                cells
            })
            .collect()
    };
    let mut values = spread(&rows);
    let mut cell_weights = spread(weights);
    let mut dense = Vec::with_capacity(DENSE_ROUNDS);
    for _ in 0..DENSE_ROUNDS {
        let mut constant = ProductSum::default();
        let mut square = ProductSum::default();
        let mut cube = ProductSum::default();
        for x in 0..SLICES {
            let (a, b, c) = (
                &values[x],
                &values[(x + 1) % SLICES],
                &values[(x + 2) % SLICES],
            );
            for (i, p) in cell_weights[x].chunks_exact(2).enumerate() {
                let (a0, a1, b0, b1, c0, c1) = (
                    a[2 * i],
                    a[2 * i + 1],
                    b[2 * i],
                    b[2 * i + 1],
                    c[2 * i],
                    c[2 * i + 1],
                );
                let (dp, db, dc) = (p[0] + p[1], b0 + b1, c0 + c1);
                let (low, high, top) = (b0 * c0, b1 * c1, db * dc);
                // The weight times (a + c + b * c), as a polynomial in the
                // variable of the round.
                constant.add(p[0], a0 + c0 + low);
                square.add(dp, a0 + a1 + dc + low + high + top);
                square.add(p[0], top);
                cube.add(dp, top);
            }
        }
        let (constant, square, cube) = (constant.sum(), square.sum(), cube.sum());
        for value in [constant, square, cube] {
            sink.send(value);
        }
        let at = sink.challenge()?;
        // The sum rule q(0) + q(1) = claim gives the linear coefficient.
        let first = sum + square + cube;
        sum = constant + at * (first + at * (square + at * cube));
        dense.push(at);
        for table in values.iter_mut().chain(&mut cell_weights) {
            for i in 0..table.len() / 2 {
                table[i] = table[2 * i] + at * (table[2 * i] + table[2 * i + 1]);
            }
            table.truncate(table.len() / 2);
        }
    }
    let slices: [Gf; SLICES] = std::array::from_fn(|x| values[x][0]);
    let folded: [Gf; SLICES] = std::array::from_fn(|x| cell_weights[x][0]);
    mark(&mut parts.dense, sink.grind() - grind_before);
    if check == Check::Refuse && sum != layer_end(&folded, &slices) {
        return Err(KeccakGkrError::Unsatisfied);
    }
    Ok(LayerEnd {
        instance,
        dense,
        slices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bit_matrix_transpose_matches_the_definition() {
        let mut matrix = 0x0123_4567_89ab_cdefu64;
        for _ in 0..50 {
            matrix = matrix.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23) ^ 0x55;
            let expected = (0..64).fold(0u64, |result, bit| {
                let (row, column) = (bit / 8, bit % 8);
                result | (((matrix >> bit) & 1) << (8 * column + row))
            });
            assert_eq!(transpose(matrix), expected);
        }
    }
}
