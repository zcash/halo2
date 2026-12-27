//! Interleaved Reed–Solomon encoding on binary subspaces and BLAKE3
//! multiproofs. A Merkle leaf contains all lanes at a single evaluation point.

use std::sync::LazyLock;

use maybe_rayon::prelude::*;

use crate::plonk::hinoki::binary_field::{independent_products, ProductSum, F128 as F};

pub(in crate::plonk::hinoki) type Hash = [u8; 32];

#[derive(Clone, Copy)]
pub(super) struct Code {
    pub(super) message_log: usize,
    pub(super) lanes_log: usize,
    pub(super) log_inv_rate: usize,
}

impl Code {
    pub(super) fn positions(self) -> usize {
        1 << (self.message_log - self.lanes_log + self.log_inv_rate)
    }

    pub(super) fn lanes(self) -> usize {
        1 << self.lanes_log
    }

    #[cfg(test)]
    fn commit(self, message: &[F]) -> Oracle {
        assert_eq!(message.len(), 1 << self.message_log);
        let log = self.message_log - self.lanes_log;
        let basis = NovelBasis::new(log);
        let twiddles = basis.twiddles(log);
        let mut codeword = vec![F::ZERO; self.positions() * self.lanes()];
        let transform = |coset: usize, block: &mut [F]| {
            block.copy_from_slice(message);
            let offset = F::from_bits((coset * (message.len() / self.lanes())) as u128);
            basis.evaluate_coset(block, self.lanes(), offset, &twiddles);
        };
        #[cfg(feature = "multicore")]
        codeword
            .par_chunks_mut(message.len())
            .enumerate()
            .for_each(|(i, block)| transform(i, block));
        #[cfg(not(feature = "multicore"))]
        codeword
            .chunks_mut(message.len())
            .enumerate()
            .for_each(|(i, block)| transform(i, block));

        let leaves = hash_leaves(&codeword, self.lanes());
        Oracle::new(self, RowSource::Encoded(codeword), leaves)
    }

    /// Hash each coset as it is encoded. Keep the message and salt seed so
    /// sampled rows can be regenerated after the root is bound.
    pub(super) fn commit_salted(self, message: &[F], seed: Hash) -> Oracle {
        assert_eq!(message.len(), 1 << self.message_log);
        let log = self.message_log - self.lanes_log;
        let rows_per_coset = 1 << log;
        let basis = NovelBasis::new(log);
        let twiddles = basis.twiddles(log);
        let mut leaves = vec![[0; 32]; self.positions()];
        let scratch = || (vec![F::ZERO; message.len()], vec![[0; 32]; rows_per_coset]);
        let hash_coset = |(block, salts): &mut (Vec<F>, Vec<Hash>),
                          (coset, leaves): (usize, &mut [Hash])| {
            let first_row = coset * rows_per_coset;
            block.copy_from_slice(message);
            basis.evaluate_coset(
                block,
                self.lanes(),
                F::from_bits(first_row as u128),
                &twiddles,
            );

            let mut stream = blake3::Hasher::new_keyed(&seed).finalize_xof();
            stream.set_position((first_row * size_of::<Hash>()) as u64);
            stream.fill(salts.as_flattened_mut());
            hash_salted_leaves(block, salts, self.lanes(), leaves);
        };
        #[cfg(feature = "multicore")]
        leaves
            .par_chunks_mut(rows_per_coset)
            .enumerate()
            .for_each_init(scratch, hash_coset);
        #[cfg(not(feature = "multicore"))]
        {
            let mut scratch = scratch();
            for coset in leaves.chunks_mut(rows_per_coset).enumerate() {
                hash_coset(&mut scratch, coset);
            }
        }

        Oracle::new(
            self,
            RowSource::Salted {
                message: message.to_vec(),
                seed,
            },
            leaves,
        )
    }

    fn evaluate_rows(self, message: &[F], positions: &[usize]) -> Vec<F> {
        let lanes = self.lanes();
        let log = self.message_log - self.lanes_log;
        let basis = NovelBasis::new(log);
        let evaluate = |position: usize, log, coefficients: &[F], output: &mut [F]| {
            let weights = basis.at(log, F::from_bits(position as u128));
            let mut sums: Vec<_> = (0..lanes).map(|_| ProductSum::default()).collect();
            for (words, weight) in coefficients.chunks_exact(lanes).zip(weights) {
                for (sum, &word) in sums.iter_mut().zip(words) {
                    sum.add(word, weight);
                }
            }
            for (value, sum) in output.iter_mut().zip(sums) {
                *value = sum.sum();
            }
        };
        let mut ordered: Vec<_> = positions.iter().copied().zip(0..positions.len()).collect();
        ordered.sort_unstable();
        let mut values = vec![F::ZERO; positions.len() * lanes];
        let mut folded = Vec::new();
        for queries in ordered.chunk_by(|a, b| a.0 >> log == b.0 >> log) {
            if log == 0 || queries.len() == 1 {
                for &(position, index) in queries {
                    evaluate(
                        position,
                        log,
                        message,
                        &mut values[index * lanes..][..lanes],
                    );
                }
                continue;
            }
            // The highest basis coordinate is constant on each half of
            // this coset. Share its contraction across the queried rows.
            let half = 1 << (log - 1);
            let mut upper_half = queries[0].0 & half != 0;
            let at = basis.subspace(log - 1, F::from_bits(queries[0].0 as u128));
            let (lo, hi) = message.split_at(message.len() / 2);
            folded.clear();
            folded.extend(lo.iter().zip(hi).map(|(&a, &b)| a + b * at));
            for &(position, index) in queries {
                if (position & half != 0) != upper_half {
                    for (value, &coefficient) in folded.iter_mut().zip(hi) {
                        *value += coefficient;
                    }
                    upper_half = !upper_half;
                }
                evaluate(
                    position,
                    log - 1,
                    &folded,
                    &mut values[index * lanes..][..lanes],
                );
            }
        }
        values
    }
}

/// The normalized subspace polynomial S_i is zero on the span of
/// 1, X, ..., X^(i-1), and S_i(X^i) is one. The basis polynomial with index j
/// is the product of S_i over the set bits i of j.
pub(super) struct NovelBasis {
    normalizers: Vec<F>,
    inverses: Vec<F>,
}

impl NovelBasis {
    pub(super) fn new(log: usize) -> Self {
        let mut normalizers = Vec::with_capacity(log);
        for i in 0..log {
            let mut value = F::from_bits(1 << i);
            for &norm in &normalizers {
                value *= value + norm;
            }
            normalizers.push(value);
        }
        let inverses = normalizers.iter().map(|v| v.inverse()).collect();
        Self {
            normalizers,
            inverses,
        }
    }

    pub(super) fn at(&self, log: usize, point: F) -> Vec<F> {
        self.scaled_at(log, point, F::ONE)
    }

    pub(super) fn scaled_at(&self, log: usize, point: F, weight: F) -> Vec<F> {
        let mut output = Vec::with_capacity(1 << log);
        output.push(weight);
        for factor in self.factors(log, point) {
            for j in 0..output.len() {
                output.push(output[j] * factor);
            }
        }
        output
    }

    /// The tensor factors of `at(log, point)`: S_0(point), ...,
    /// S_(log-1)(point). Entry j of that vector is the product of the
    /// factors at the set bits of j.
    pub(super) fn factors(&self, log: usize, point: F) -> impl Iterator<Item = F> + '_ {
        let mut value = point;
        self.inverses[..log]
            .iter()
            .zip(&self.normalizers)
            .map(move |(&inverse, &norm)| {
                let factor = value * inverse;
                value *= value + norm;
                factor
            })
    }

    fn subspace(&self, i: usize, mut point: F) -> F {
        for &norm in &self.normalizers[..i] {
            point *= point + norm;
        }
        point * self.inverses[i]
    }

    fn twiddles(&self, log: usize) -> Vec<Vec<F>> {
        (0..log)
            .map(|i| {
                let mut values = Vec::with_capacity(1 << (log - i - 1));
                values.push(F::ZERO);
                for bit in i + 1..log {
                    let delta = self.subspace(i, F::from_bits(1 << bit));
                    for j in 0..values.len() {
                        values.push(values[j] + delta);
                    }
                }
                values
            })
            .collect()
    }

    fn evaluate_coset(&self, values: &mut [F], lanes: usize, mut offset: F, twiddles: &[Vec<F>]) {
        let shifts: Vec<_> = self
            .normalizers
            .iter()
            .zip(&self.inverses)
            .map(|(&norm, &inverse)| {
                let shift = offset * inverse;
                offset *= offset + norm;
                shift
            })
            .collect();

        // Combine consecutive butterflies so each four-lane group is read
        // once per two stages. The cosets share the twiddles by linearity.
        let mut stages = (0..twiddles.len()).rev();
        while let Some(i) = stages.next() {
            let block_width = lanes << (i + 1);
            if let Some(j) = stages.next() {
                let n = block_width / 4;
                for (k, block) in values.chunks_exact_mut(block_width).enumerate() {
                    let high = twiddles[i][k] + shifts[i];
                    let low_left = twiddles[j][2 * k] + shifts[j];
                    let low_right = twiddles[j][2 * k + 1] + shifts[j];
                    let (left, right) = block.split_at_mut(2 * n);
                    let (a, b) = left.split_at_mut(n);
                    let (c, d) = right.split_at_mut(n);
                    let processed = if AARCH64_FFT_BATCHES {
                        fused_butterfly_batches(a, b, c, d, [high, low_left, low_right])
                    } else {
                        0
                    };
                    for k in processed..n {
                        let upper_a = a[k] + c[k] * high;
                        let upper_b = b[k] + d[k] * high;
                        let upper_c = upper_a + c[k];
                        let upper_d = upper_b + d[k];
                        a[k] = upper_a + upper_b * low_left;
                        b[k] = a[k] + upper_b;
                        c[k] = upper_c + upper_d * low_right;
                        d[k] = c[k] + upper_d;
                    }
                }
            } else {
                for (block, &twiddle) in values.chunks_exact_mut(block_width).zip(&twiddles[i]) {
                    let (low, high) = block.split_at_mut(block_width / 2);
                    let twiddle = twiddle + shifts[i];
                    let processed = if AARCH64_FFT_BATCHES {
                        let (low, _) = low.as_chunks_mut::<FFT_BATCH>();
                        let (high, _) = high.as_chunks_mut::<FFT_BATCH>();
                        let processed = low.len() * FFT_BATCH;
                        for (low, high) in low.iter_mut().zip(high) {
                            let scaled = independent_products(*high, [twiddle; FFT_BATCH]);
                            for ((a, b), product) in low.iter_mut().zip(high).zip(scaled) {
                                *a += product;
                                *b += *a;
                            }
                        }
                        processed
                    } else {
                        0
                    };
                    for (a, b) in low[processed..].iter_mut().zip(&mut high[processed..]) {
                        *a += *b * twiddle;
                        *b += *a;
                    }
                }
            }
        }
    }
}

/// Enable the batched FFT when the build target guarantees PMULL and EOR3.
const AARCH64_FFT_BATCHES: bool = cfg!(all(
    target_arch = "aarch64",
    target_feature = "aes",
    target_feature = "sha3",
    target_endian = "little"
));

const FFT_BATCH: usize = 4;

// A group shares its three twiddles. Issue the independent PMULL products for
// each step before reducing them, then store both fused stages together.
#[inline]
fn fused_butterfly_batches(
    a: &mut [F],
    b: &mut [F],
    c: &mut [F],
    d: &mut [F],
    [high, low_left, low_right]: [F; 3],
) -> usize {
    let (a, _) = a.as_chunks_mut::<FFT_BATCH>();
    let (b, _) = b.as_chunks_mut::<FFT_BATCH>();
    let (c, _) = c.as_chunks_mut::<FFT_BATCH>();
    let (d, _) = d.as_chunks_mut::<FFT_BATCH>();
    let processed = a.len() * FFT_BATCH;
    for (((a, b), c), d) in a.iter_mut().zip(b).zip(c).zip(d) {
        let high_c = independent_products(*c, [high; FFT_BATCH]);
        let high_d = independent_products(*d, [high; FFT_BATCH]);
        let upper_a: [F; FFT_BATCH] = core::array::from_fn(|i| a[i] + high_c[i]);
        let upper_b: [F; FFT_BATCH] = core::array::from_fn(|i| b[i] + high_d[i]);
        let upper_c: [F; FFT_BATCH] = core::array::from_fn(|i| upper_a[i] + c[i]);
        let upper_d: [F; FFT_BATCH] = core::array::from_fn(|i| upper_b[i] + d[i]);
        let left = independent_products(upper_b, [low_left; FFT_BATCH]);
        let right = independent_products(upper_d, [low_right; FFT_BATCH]);
        for i in 0..FFT_BATCH {
            a[i] = upper_a[i] + left[i];
            b[i] = a[i] + upper_b[i];
            c[i] = upper_c[i] + right[i];
            d[i] = c[i] + upper_d[i];
        }
    }
    processed
}

const NODE_DOMAIN: &str = "Halo2 BitZ codeword Merkle node v1";
#[cfg(test)]
const LEAF_DOMAIN: &str = "Halo2 BitZ codeword Merkle leaf v1";
const SALTED_LEAF_DOMAIN: &str = "Halo2 BitZ salted codeword Merkle leaf v1";
static NODE_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(NODE_DOMAIN));
#[cfg(test)]
static LEAF_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(LEAF_DOMAIN));
static SALTED_LEAF_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(SALTED_LEAF_DOMAIN));

#[cfg(test)]
fn hash_leaves(codeword: &[F], lanes: usize) -> Vec<Hash> {
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if matches!(lanes, 8 | 16) && codeword.len().is_multiple_of(4 * lanes) {
        return batch::leaves(codeword, lanes);
    }
    codeword.par_chunks_exact(lanes).map(hash_leaf).collect()
}

fn hash_salted_leaves(codeword: &[F], salts: &[Hash], lanes: usize, leaves: &mut [Hash]) {
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if matches!(lanes, 4 | 8 | 16) && salts.len().is_multiple_of(4) {
        batch::salted_leaves(codeword, salts, lanes, leaves);
        return;
    }
    codeword
        .par_chunks_exact(lanes)
        .zip(salts.into_par_iter())
        .zip(leaves.par_iter_mut())
        .for_each(|((row, salt), leaf)| *leaf = hash_salted_leaf(row, salt));
}

fn hash_parents(children: &[Hash]) -> Vec<Hash> {
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if children.len().is_multiple_of(8) {
        return batch::parents(children);
    }
    children
        .par_chunks_exact(2)
        .map(|pair| hash_node(&pair[0], &pair[1]))
        .collect()
}

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
mod batch {
    #[cfg(test)]
    use super::LEAF_DOMAIN;
    use super::{Hash, LazyLock, F, NODE_DOMAIN, SALTED_LEAF_DOMAIN};
    use crate::plonk::hinoki::transcript::blake3_neon::DerivedKey;
    use maybe_rayon::prelude::*;

    static NODE_KEY: LazyLock<DerivedKey> = LazyLock::new(|| DerivedKey::new(NODE_DOMAIN));
    #[cfg(test)]
    static LEAF_KEY: LazyLock<DerivedKey> = LazyLock::new(|| DerivedKey::new(LEAF_DOMAIN));
    static SALTED_LEAF_KEY: LazyLock<DerivedKey> =
        LazyLock::new(|| DerivedKey::new(SALTED_LEAF_DOMAIN));

    #[cfg(test)]
    pub(super) fn leaves(codeword: &[F], lanes: usize) -> Vec<Hash> {
        let batches: Vec<_> = codeword
            .par_chunks_exact(4 * lanes)
            .map(|rows| {
                LEAF_KEY.hash_four(lanes / 4, |word| {
                    std::array::from_fn(|row| rows[row * lanes + word].bits())
                })
            })
            .collect();
        batches.into_flattened()
    }

    pub(super) fn salted_leaves(codeword: &[F], salts: &[Hash], lanes: usize, leaves: &mut [Hash]) {
        codeword
            .par_chunks_exact(4 * lanes)
            .zip(salts.par_chunks_exact(4))
            .zip(leaves.as_chunks_mut::<4>().0.par_iter_mut())
            .for_each(|((rows, salts), leaves)| {
                leaves.copy_from_slice(&SALTED_LEAF_KEY.hash_four_words(lanes + 2, |word| {
                    std::array::from_fn(|row| {
                        if word < 2 {
                            let start = 16 * word;
                            u128::from_le_bytes(salts[row][start..start + 16].try_into().unwrap())
                        } else {
                            rows[row * lanes + word - 2].bits()
                        }
                    })
                }));
            });
    }

    pub(super) fn parents(children: &[Hash]) -> Vec<Hash> {
        let batches: Vec<_> = children
            .par_chunks_exact(8)
            .map(|pairs| {
                NODE_KEY.hash_four(1, |word| {
                    let start = (word % 2) * 16;
                    std::array::from_fn(|i| {
                        let child = &pairs[2 * i + word / 2];
                        u128::from_le_bytes(child[start..start + 16].try_into().unwrap())
                    })
                })
            })
            .collect();
        batches.into_flattened()
    }
}

fn hash_node(left: &Hash, right: &Hash) -> Hash {
    let mut block = [0; 64];
    block[..32].copy_from_slice(left);
    block[32..].copy_from_slice(right);
    *NODE_HASHER.clone().update(&block).finalize().as_bytes()
}

#[cfg(test)]
fn hash_leaf(row: &[F]) -> Hash {
    hash_row(LEAF_HASHER.clone(), row)
}

pub(super) fn hash_salted_leaf(row: &[F], salt: &Hash) -> Hash {
    let mut hash = SALTED_LEAF_HASHER.clone();
    hash.update(salt);
    hash_row(hash, row)
}

fn hash_row(mut hash: blake3::Hasher, row: &[F]) -> Hash {
    let mut bytes = [0; 256];
    for fields in row.chunks(16) {
        for (&value, dst) in fields.iter().zip(bytes.chunks_exact_mut(16)) {
            dst.copy_from_slice(&value.to_bytes());
        }
        hash.update(&bytes[..16 * fields.len()]);
    }
    *hash.finalize().as_bytes()
}

enum RowSource {
    #[cfg(test)]
    Encoded(Vec<F>),
    Salted {
        message: Vec<F>,
        seed: Hash,
    },
}

pub(super) struct Oracle {
    code: Code,
    source: RowSource,
    levels: Vec<Vec<Hash>>,
}

impl Oracle {
    fn new(code: Code, source: RowSource, leaves: Vec<Hash>) -> Self {
        let mut levels = vec![leaves];
        while levels.last().unwrap().len() > 1 {
            levels.push(hash_parents(levels.last().unwrap()));
        }
        Self {
            code,
            source,
            levels,
        }
    }

    pub(super) fn rows(&self, positions: &[usize]) -> Vec<F> {
        match &self.source {
            #[cfg(test)]
            RowSource::Encoded(codeword) => {
                let lanes = self.code.lanes();
                positions
                    .iter()
                    .flat_map(|&position| {
                        codeword[position * lanes..(position + 1) * lanes]
                            .iter()
                            .copied()
                    })
                    .collect()
            }
            RowSource::Salted { message, .. } => self.code.evaluate_rows(message, positions),
        }
    }

    pub(super) fn salts(&self, positions: &[usize]) -> Vec<Hash> {
        let seed = match &self.source {
            RowSource::Salted { seed, .. } => seed,
            #[cfg(test)]
            RowSource::Encoded(_) => unreachable!("salted commitment"),
        };
        let mut stream = blake3::Hasher::new_keyed(seed).finalize_xof();
        positions
            .iter()
            .map(|&position| {
                let mut salt = [0; 32];
                stream.set_position((position * size_of::<Hash>()) as u64);
                stream.fill(&mut salt);
                salt
            })
            .collect()
    }

    pub(super) fn root(&self) -> Hash {
        self.levels.last().unwrap()[0]
    }

    pub(super) fn open(&self, positions: &[usize]) -> Vec<Hash> {
        let mut siblings = Vec::new();
        walk(
            positions,
            self.levels.len() - 1,
            |level, position, paired| {
                if !paired {
                    siblings.push(self.levels[level][position ^ 1]);
                }
            },
        );
        siblings
    }
}

/// Traverse sorted distinct positions from the leaves up. Each visited
/// sibling pair contributes one parent, with the left child first if both
/// children are present.
fn walk(positions: &[usize], height: usize, mut visit: impl FnMut(usize, usize, bool)) {
    let mut active = positions.to_vec();
    for level in 0..height {
        let mut i = 0;
        let mut parents = Vec::with_capacity(active.len());
        while let Some(&position) = active.get(i) {
            let paired = position & 1 == 0 && active.get(i + 1) == Some(&(position + 1));
            visit(level, position, paired);
            parents.push(position / 2);
            i += 1 + usize::from(paired);
        }
        active = parents;
    }
}

pub(super) fn sibling_count(positions: &[usize], leaves: usize) -> usize {
    let mut count = 0;
    walk(positions, leaves.ilog2() as usize, |_, _, paired| {
        count += usize::from(!paired);
    });
    count
}

/// Bounds for distinct queries before their positions are known. If
/// `A[i]` nodes at height `i` cover queries, the proof supplies
/// `2 * A[i+1] - A[i]` siblings there. Summing over heights gives
/// `2 + sum(A[1..height]) - queries` since the root count is one.
pub(super) fn sibling_bounds(queries: usize, leaves: usize) -> (usize, usize) {
    debug_assert!(leaves.is_power_of_two() && leaves > 1 && (1..=leaves).contains(&queries));
    let mut min = 2;
    let mut max = 2;
    for i in 1..leaves.ilog2() {
        // Each active node covers at most 2^i queries.
        min += queries.div_ceil(1 << i);
        max += queries.min(leaves >> i);
    }
    (min - queries, max - queries)
}

pub(super) fn verify(
    root: Hash,
    leaves: usize,
    positions: &[usize],
    hashes: &[Hash],
    siblings: &[Hash],
) -> bool {
    if positions.is_empty()
        || positions.len() != hashes.len()
        || positions.last().is_some_and(|&pos| pos >= leaves)
        || !positions.windows(2).all(|w| w[0] < w[1])
        || siblings.len() != sibling_count(positions, leaves)
    {
        return false;
    }
    let mut input: std::collections::VecDeque<_> = hashes.iter().copied().collect();
    let mut siblings = siblings.iter();
    walk(positions, leaves.ilog2() as usize, |_, position, paired| {
        let hash = input.pop_front().unwrap();
        let sibling = if paired {
            input.pop_front().unwrap()
        } else {
            *siblings.next().unwrap()
        };
        let parent = if position & 1 == 0 {
            hash_node(&hash, &sibling)
        } else {
            hash_node(&sibling, &hash)
        };
        input.push_back(parent);
    });
    input.front() == Some(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::hinoki::binary_field::dot;

    #[test]
    fn sibling_bounds_match_all_small_multiproofs() {
        for leaves in [2, 4, 8] {
            let mut bounds = vec![(usize::MAX, 0); leaves + 1];
            for mask in 1..(1usize << leaves) {
                let positions: Vec<_> = (0..leaves).filter(|i| mask >> i & 1 == 1).collect();
                let count = sibling_count(&positions, leaves);
                let (min, max) = &mut bounds[positions.len()];
                *min = (*min).min(count);
                *max = (*max).max(count);
            }
            for (queries, observed) in bounds.into_iter().enumerate().skip(1) {
                assert_eq!(sibling_bounds(queries, leaves), observed);
            }
        }
    }

    #[test]
    fn cosets_match_direct_evaluation_for_odd_and_even_stage_counts() {
        for log in 1..=4 {
            let basis = NovelBasis::new(log);
            let twiddles = basis.twiddles(log);
            for lanes in [1, 2, 4, 8, 16] {
                let input: Vec<_> = (0..lanes << log)
                    .map(|i| {
                        F::from_bits((i as u128 + 1).wrapping_mul(0x9912_ab43_dc67_8fc2_aa52_1829))
                    })
                    .collect();
                for offset in [0, 3 << log].map(F::from_bits) {
                    let mut actual = input.clone();
                    basis.evaluate_coset(&mut actual, lanes, offset, &twiddles);
                    for (i, row) in actual.chunks_exact(lanes).enumerate() {
                        let weights = basis.at(log, offset + F::from_bits(i as u128));
                        for (lane, &value) in row.iter().enumerate() {
                            let expected = input[lane..]
                                .iter()
                                .step_by(lanes)
                                .zip(&weights)
                                .fold(F::ZERO, |sum, (&coefficient, &weight)| {
                                    sum + coefficient * weight
                                });
                            assert_eq!(value, expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn encoding_and_multiproofs() {
        let code = Code {
            message_log: 6,
            lanes_log: 2,
            log_inv_rate: 2,
        };
        let message: Vec<_> = (0..64).map(|i| F::from_bits(i * 193 + 71)).collect();
        let oracle = code.commit(&message);
        let all_positions: Vec<_> = (0..code.positions()).collect();
        let codeword = oracle.rows(&all_positions);
        let basis = NovelBasis::new(4);
        for position in 0..code.positions() {
            let weights = basis.at(4, F::from_bits(position as u128));
            for lane in 0..code.lanes() {
                let coefficients: Vec<_> = message
                    .iter()
                    .skip(lane)
                    .step_by(code.lanes())
                    .copied()
                    .collect();
                assert_eq!(
                    codeword[position * code.lanes() + lane],
                    dot(&coefficients, &weights)
                );
            }
        }
        let positions = [0, 1, 3, 5, 17, 18, 19, 63];
        let opened: Vec<_> = positions
            .iter()
            .map(|&pos| hash_leaf(&codeword[pos * 4..][..4]))
            .collect();
        let mut proof = oracle.open(&positions);
        assert!(verify(
            oracle.root(),
            code.positions(),
            &positions,
            &opened,
            &proof
        ));
        proof[0][0] ^= 1;
        assert!(!verify(
            oracle.root(),
            code.positions(),
            &positions,
            &opened,
            &proof
        ));
    }

    #[test]
    fn salted_streaming_matches_materialized_rows_and_leaves() {
        for lanes_log in 0..=4 {
            for rows_log in [0, 3] {
                let code = Code {
                    message_log: rows_log + lanes_log,
                    lanes_log,
                    log_inv_rate: 2,
                };
                let positions: Vec<_> = (0..code.positions()).collect();
                let message: Vec<_> = (0..1 << code.message_log)
                    .map(|i: u128| F::from_bits((i + 1) * 0x9912_ab43_dc67_8fc2_aa52_1829))
                    .collect();
                let encoded = code.commit(&message).rows(&positions);
                let seed = [0x49; 32];
                let mut stream = blake3::Hasher::new_keyed(&seed).finalize_xof();
                let salts: Vec<_> = positions
                    .iter()
                    .map(|_| {
                        let mut salt = [0; 32];
                        stream.fill(&mut salt);
                        salt
                    })
                    .collect();
                let expected_leaves: Vec<_> = encoded
                    .chunks_exact(code.lanes())
                    .zip(&salts)
                    .map(|(row, salt)| hash_salted_leaf(row, salt))
                    .collect();

                let streamed = code.commit_salted(&message, seed);
                assert_eq!(streamed.levels[0], expected_leaves);
                assert_eq!(streamed.rows(&positions), encoded);
                let scattered = [1, 0, code.positions() - 1, 1, code.positions() / 2];
                let expected: Vec<_> = scattered
                    .iter()
                    .flat_map(|&position| &encoded[position * code.lanes()..][..code.lanes()])
                    .copied()
                    .collect();
                assert_eq!(streamed.rows(&scattered), expected);
                assert_eq!(streamed.salts(&positions), salts);

                let queried = [0, code.positions() / 2, code.positions() - 1];
                let leaves: Vec<_> = queried.iter().map(|&i| expected_leaves[i]).collect();
                assert!(verify(
                    streamed.root(),
                    code.positions(),
                    &queried,
                    &leaves,
                    &streamed.open(&queried),
                ));
            }
        }
    }
}
#[test]
fn batched_merkle_hashes_match_individual_hashes() {
    let salts: Vec<Hash> = (0u8..16)
        .map(|i| std::array::from_fn(|j| i.wrapping_mul(29).wrapping_add(j as u8)))
        .collect();
    for lanes in [4, 8, 16] {
        let codeword: Vec<_> = (0..16 * lanes)
            .map(|i| F::from_bits((1 + i) as u128 * 0x9912_ab43_dc67_8fc2_aa52_1829))
            .collect();
        let leaves = hash_leaves(&codeword, lanes);
        let expected: Vec<_> = codeword.chunks_exact(lanes).map(hash_leaf).collect();
        assert_eq!(leaves, expected);
        let expected: Vec<_> = codeword
            .chunks_exact(lanes)
            .zip(&salts)
            .map(|(row, salt)| hash_salted_leaf(row, salt))
            .collect();
        let mut actual = vec![[0; 32]; salts.len()];
        hash_salted_leaves(&codeword, &salts, lanes, &mut actual);
        assert_eq!(actual, expected);
        let parents: Vec<_> = leaves
            .chunks_exact(2)
            .map(|pair| hash_node(&pair[0], &pair[1]))
            .collect();
        assert_eq!(hash_parents(&leaves), parents);
    }
}
