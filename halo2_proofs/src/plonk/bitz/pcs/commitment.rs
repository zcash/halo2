//! Interleaved Reed–Solomon encoding on binary subspaces and BLAKE3
//! multiproofs. A Merkle leaf contains all lanes at a single evaluation point.

use std::sync::LazyLock;

use maybe_rayon::prelude::*;

use crate::plonk::bitz::{
    binary_field::{ProductSum, F128 as F},
    counters::{self, Phase},
    sha3::{
        self,
        meter::{self, Work},
    },
};

pub(in crate::plonk::bitz) type Hash = [u8; 32];

#[derive(Clone, Copy)]
pub(super) struct Code {
    pub(super) message_log: usize,
    pub(super) lanes_log: usize,
    pub(super) log_inv_rate: usize,
    /// EXPERIMENT (hash roles): the hashes of the tree of this code.
    pub(super) hashes: TreeHashes,
}

/// EXPERIMENT (hash roles): the hash of the leaves and the hash of the
/// nodes of a Merkle tree. Each is BLAKE3 (the default) or SHA3-256 with a
/// tag byte (`sha3.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::plonk::bitz) struct TreeHashes {
    pub(in crate::plonk::bitz) sha3_leaves: bool,
    pub(in crate::plonk::bitz) sha3_nodes: bool,
}

/// The bytes of a row after `prefix`: 16 bytes for each element.
fn row_bytes(prefix: &[u8], row: &[F]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(prefix.len() + 16 * row.len());
    bytes.extend_from_slice(prefix);
    for value in row {
        bytes.extend_from_slice(&value.to_bytes());
    }
    bytes
}

impl TreeHashes {
    pub(super) fn leaf(self, row: &[F]) -> Hash {
        if !self.sha3_leaves {
            return hash_leaf(row);
        }
        let message = row_bytes(&[sha3::LEAF_TAG], row);
        counters::compressions(
            counters::Hash::MerkleLeaf,
            sha3::permutations(message.len()),
        );
        sha3::sha3_256(&message)
    }

    pub(super) fn salted_leaf(self, row: &[F], salt: &Hash) -> Hash {
        if !self.sha3_leaves {
            return hash_salted_leaf(row, salt);
        }
        let mut prefix = vec![sha3::SALTED_LEAF_TAG];
        prefix.extend_from_slice(salt);
        let message = row_bytes(&prefix, row);
        counters::compressions(
            counters::Hash::MerkleLeaf,
            sha3::permutations(message.len()),
        );
        sha3::sha3_256(&message)
    }

    pub(super) fn node(self, left: &Hash, right: &Hash) -> Hash {
        if !self.sha3_nodes {
            return hash_node(left, right);
        }
        counters::compressions(counters::Hash::MerkleNode, 1);
        let mut message = [sha3::NODE_TAG; 65];
        message[1..33].copy_from_slice(left);
        message[33..].copy_from_slice(right);
        sha3::sha3_256(&message)
    }

    /// Hash two rows at a time, so that two Keccak states run together.
    fn sha3_pairs(count: usize, message: impl Fn(usize) -> Vec<u8> + Sync) -> Vec<Hash> {
        let mut hashes = vec![[0; 32]; count];
        let pair = |(index, hashes): (usize, &mut [Hash])| {
            let first = message(2 * index);
            if hashes.len() == 2 {
                hashes.copy_from_slice(&sha3::sha3_256_two([&first, &message(2 * index + 1)]));
            } else {
                hashes[0] = sha3::sha3_256(&first);
            }
        };
        #[cfg(feature = "multicore")]
        hashes.par_chunks_mut(2).enumerate().for_each(pair);
        #[cfg(not(feature = "multicore"))]
        hashes.chunks_mut(2).enumerate().for_each(pair);
        hashes
    }

    fn leaves(self, codeword: &[F], lanes: usize) -> Vec<Hash> {
        let start = std::time::Instant::now();
        let count = codeword.len() / lanes;
        let hashes = if self.sha3_leaves {
            Self::sha3_pairs(count, |row| {
                row_bytes(&[sha3::LEAF_TAG], &codeword[row * lanes..][..lanes])
            })
        } else {
            hash_leaves(codeword, lanes)
        };
        meter::add(
            Work::Leaves,
            count as u64,
            (16 * codeword.len()) as u64,
            start,
        );
        hashes
    }

    /// Write the hash of each salted row into `leaves`.
    fn salted_leaves(self, codeword: &[F], salts: &[Hash], lanes: usize, leaves: &mut [Hash]) {
        let start = std::time::Instant::now();
        if self.sha3_leaves {
            leaves.copy_from_slice(&Self::sha3_pairs(salts.len(), |row| {
                let mut prefix = vec![sha3::SALTED_LEAF_TAG];
                prefix.extend_from_slice(&salts[row]);
                row_bytes(&prefix, &codeword[row * lanes..][..lanes])
            }));
        } else {
            hash_salted_leaves(codeword, salts, lanes, leaves);
        }
        let bytes = 16 * codeword.len() + 32 * salts.len();
        meter::add(Work::Leaves, salts.len() as u64, bytes as u64, start);
    }

    fn parents(self, children: &[Hash]) -> Vec<Hash> {
        let start = std::time::Instant::now();
        let hashes = if self.sha3_nodes {
            Self::sha3_pairs(children.len() / 2, |node| {
                let mut message = vec![sha3::NODE_TAG];
                message.extend_from_slice(children[2 * node..][..2].as_flattened());
                message
            })
        } else {
            hash_parents(children)
        };
        meter::add(
            Work::Nodes,
            hashes.len() as u64,
            64 * hashes.len() as u64,
            start,
        );
        hashes
    }

    /// The Merkle multiproof check with the node hash of this tree.
    pub(super) fn verify(
        self,
        root: Hash,
        leaves: usize,
        positions: &[usize],
        hashes: &[Hash],
        siblings: &[Hash],
    ) -> bool {
        verify_with(
            |left, right| self.node(left, right),
            root,
            leaves,
            positions,
            hashes,
            siblings,
        )
    }

    /// The check of full paths below a cap with the node hash of this tree.
    pub(super) fn verify_paths(
        self,
        root: Hash,
        leaves: usize,
        cap: &[Hash],
        positions: &[usize],
        hashes: &[Hash],
        siblings: &[Hash],
    ) -> bool {
        verify_paths_with(
            |left, right| self.node(left, right),
            root,
            leaves,
            cap,
            positions,
            hashes,
            siblings,
        )
    }
}

impl Code {
    pub(super) fn positions(self) -> usize {
        1 << (self.message_log - self.lanes_log + self.log_inv_rate)
    }

    pub(super) fn lanes(self) -> usize {
        1 << self.lanes_log
    }

    pub(super) fn commit(self, message: &[F]) -> Oracle {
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

        let leaves = self.hashes.leaves(&codeword, self.lanes());
        Oracle::new(self, RowSource::Encoded(codeword), leaves)
    }

    /// EXPERIMENT (prover memory): `commit` without the codeword. Encode one
    /// coset at a time in one block of the size of the message, hash its
    /// rows, and keep the message. `Oracle::rows` then computes each opened
    /// row from the message. The leaves, the root and the rows are the
    /// leaves, the root and the rows of `commit`.
    pub(super) fn commit_streamed(self, message: &[F]) -> Oracle {
        assert_eq!(message.len(), 1 << self.message_log);
        let log = self.message_log - self.lanes_log;
        let rows_per_coset = 1 << log;
        let basis = NovelBasis::new(log);
        let twiddles = basis.twiddles(log);
        let mut leaves = vec![[0; 32]; self.positions()];
        let scratch = || vec![F::ZERO; message.len()];
        let hash_coset = |block: &mut Vec<F>, (coset, leaves): (usize, &mut [Hash])| {
            block.copy_from_slice(message);
            basis.evaluate_coset(
                block,
                self.lanes(),
                F::from_bits((coset * rows_per_coset) as u128),
                &twiddles,
            );
            leaves.copy_from_slice(&self.hashes.leaves(block, self.lanes()));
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
        Oracle::new(self, RowSource::Streamed(message.to_vec()), leaves)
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
            self.hashes
                .salted_leaves(block, salts, self.lanes(), leaves);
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
        let _scope = counters::enter(Phase::Constants);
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
        let mut value = point;
        for i in 0..log {
            let normalized = value * self.inverses[i];
            for j in 0..output.len() {
                output.push(output[j] * normalized);
            }
            value *= value + self.normalizers[i];
        }
        output
    }

    /// EXPERIMENT (deferred claims): entry `j` of `at(log, point)` is the
    /// product of the factors of the set bits of `j`.
    pub(super) fn factors(&self, log: usize, point: F) -> Vec<F> {
        let mut value = point;
        (0..log)
            .map(|i| {
                let normalized = value * self.inverses[i];
                if i + 1 < log {
                    value *= value + self.normalizers[i];
                }
                normalized
            })
            .collect()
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
                    for k in 0..n {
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
                    for (a, b) in low.iter_mut().zip(high) {
                        *a += *b * twiddle;
                        *b += *a;
                    }
                }
            }
        }
    }
}

const NODE_DOMAIN: &str = "Halo2 BitZ codeword Merkle node v1";
const LEAF_DOMAIN: &str = "Halo2 BitZ codeword Merkle leaf v1";
const SALTED_LEAF_DOMAIN: &str = "Halo2 BitZ salted codeword Merkle leaf v1";
static NODE_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(NODE_DOMAIN));
static LEAF_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(LEAF_DOMAIN));
static SALTED_LEAF_HASHER: LazyLock<blake3::Hasher> =
    LazyLock::new(|| blake3::Hasher::new_derive_key(SALTED_LEAF_DOMAIN));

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
    use super::{Hash, LazyLock, F, LEAF_DOMAIN, NODE_DOMAIN, SALTED_LEAF_DOMAIN};
    use crate::plonk::bitz::transcript::blake3_neon::DerivedKey;
    use maybe_rayon::prelude::*;

    static NODE_KEY: LazyLock<DerivedKey> = LazyLock::new(|| DerivedKey::new(NODE_DOMAIN));
    static LEAF_KEY: LazyLock<DerivedKey> = LazyLock::new(|| DerivedKey::new(LEAF_DOMAIN));
    static SALTED_LEAF_KEY: LazyLock<DerivedKey> =
        LazyLock::new(|| DerivedKey::new(SALTED_LEAF_DOMAIN));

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
    counters::compressions(counters::Hash::MerkleNode, 1);
    let mut block = [0; 64];
    block[..32].copy_from_slice(left);
    block[32..].copy_from_slice(right);
    *NODE_HASHER.clone().update(&block).finalize().as_bytes()
}

pub(super) fn hash_leaf(row: &[F]) -> Hash {
    counters::one_hash(counters::Hash::MerkleLeaf, size_of_val(row));
    hash_row(LEAF_HASHER.clone(), row)
}

pub(super) fn hash_salted_leaf(row: &[F], salt: &Hash) -> Hash {
    counters::one_hash(
        counters::Hash::MerkleLeaf,
        size_of_val(salt) + size_of_val(row),
    );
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
    Encoded(Vec<F>),
    /// EXPERIMENT (prover memory): the message of `commit_streamed`.
    Streamed(Vec<F>),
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
            levels.push(code.hashes.parents(levels.last().unwrap()));
        }
        Self {
            code,
            source,
            levels,
        }
    }

    pub(super) fn rows(&self, positions: &[usize]) -> Vec<F> {
        match &self.source {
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
            RowSource::Streamed(message) | RowSource::Salted { message, .. } => {
                self.code.evaluate_rows(message, positions)
            }
        }
    }

    pub(super) fn salts(&self, positions: &[usize]) -> Vec<Hash> {
        let RowSource::Salted { seed, .. } = &self.source else {
            unreachable!("salted commitment");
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

impl Oracle {
    /// EXPERIMENT (verifier prep, A3): the `2^cap_log` nodes below the root.
    pub(super) fn cap(&self, cap_log: usize) -> Vec<Hash> {
        self.levels[self.levels.len() - 1 - cap_log].clone()
    }

    /// EXPERIMENT (verifier prep, A3): for each position, in the given
    /// order, the siblings from the leaf up to the cap.
    pub(super) fn open_paths(&self, positions: &[usize], cap_log: usize) -> Vec<Hash> {
        let length = self.levels.len() - 1 - cap_log;
        positions
            .iter()
            .flat_map(|&position| {
                (0..length).map(move |level| self.levels[level][(position >> level) ^ 1])
            })
            .collect()
    }
}

/// EXPERIMENT (verifier prep, A3): check one full path below the cap for
/// each position. The positions can be in any order and can repeat. The
/// number of node hashes depends only on the sizes:
/// `positions.len() * (log2(leaves) - cap_log) + 2^cap_log - 1`.
pub(super) fn verify_paths(
    root: Hash,
    leaves: usize,
    cap: &[Hash],
    positions: &[usize],
    hashes: &[Hash],
    siblings: &[Hash],
) -> bool {
    verify_paths_with(hash_node, root, leaves, cap, positions, hashes, siblings)
}

/// EXPERIMENT (hash roles): `verify_paths` with the given node hash.
fn verify_paths_with(
    hash_node: impl Fn(&Hash, &Hash) -> Hash,
    root: Hash,
    leaves: usize,
    cap: &[Hash],
    positions: &[usize],
    hashes: &[Hash],
    siblings: &[Hash],
) -> bool {
    let height = leaves.ilog2() as usize;
    if !cap.len().is_power_of_two() || cap.len() > leaves {
        return false;
    }
    let length = height - cap.len().ilog2() as usize;
    if positions.len() != hashes.len()
        || siblings.len() != positions.len() * length
        || positions.iter().any(|&position| position >= leaves)
    {
        return false;
    }
    // The cap hashes to the root.
    let mut level = cap.to_vec();
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|pair| hash_node(&pair[0], &pair[1]))
            .collect();
    }
    let mut valid = level[0] == root;
    // Do the same work for each path. Do not stop at the first failure.
    for (i, (&position, &leaf)) in positions.iter().zip(hashes).enumerate() {
        let mut hash = leaf;
        for (level, sibling) in siblings[i * length..(i + 1) * length].iter().enumerate() {
            hash = if (position >> level) & 1 == 0 {
                hash_node(&hash, sibling)
            } else {
                hash_node(sibling, &hash)
            };
        }
        valid &= hash == cap[position >> length];
    }
    valid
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

pub(super) fn verify(
    root: Hash,
    leaves: usize,
    positions: &[usize],
    hashes: &[Hash],
    siblings: &[Hash],
) -> bool {
    verify_with(hash_node, root, leaves, positions, hashes, siblings)
}

/// EXPERIMENT (hash roles): `verify` with the given node hash.
fn verify_with(
    hash_node: impl Fn(&Hash, &Hash) -> Hash,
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
    use crate::plonk::bitz::binary_field::dot;

    #[test]
    fn encoding_and_multiproofs() {
        let code = Code {
            message_log: 6,
            lanes_log: 2,
            log_inv_rate: 2,
            hashes: TreeHashes::default(),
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
        // EXPERIMENT (prover memory): the commitment without the codeword
        // has the same root, the same rows and the same Merkle paths.
        let streamed = code.commit_streamed(&message);
        assert_eq!(streamed.root(), oracle.root());
        assert_eq!(streamed.rows(&all_positions), codeword);
        let some = [0, 1, 3, 5, 17, 18, 19, 63];
        assert_eq!(streamed.rows(&some), oracle.rows(&some));
        assert_eq!(streamed.open(&some), oracle.open(&some));
        assert_eq!(
            streamed.open_paths(&[63, 5, 17, 5, 0], 2),
            oracle.open_paths(&[63, 5, 17, 5, 0], 2)
        );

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

        // EXPERIMENT (verifier prep, A3): full paths below a cap, with a
        // position that repeats and positions that are not in order.
        let positions = [63, 5, 17, 5, 0];
        let opened: Vec<_> = positions
            .iter()
            .map(|&pos| hash_leaf(&codeword[pos * 4..][..4]))
            .collect();
        for cap_log in 0..=6 {
            let cap = oracle.cap(cap_log);
            let mut paths = oracle.open_paths(&positions, cap_log);
            assert_eq!(cap.len(), 1 << cap_log);
            assert_eq!(paths.len(), positions.len() * (6 - cap_log));
            let check = |cap: &[Hash], opened: &[Hash], paths: &[Hash]| {
                verify_paths(
                    oracle.root(),
                    code.positions(),
                    cap,
                    &positions,
                    opened,
                    paths,
                )
            };
            assert!(check(&cap, &opened, &paths));
            let mut wrong = opened.clone();
            wrong[3][0] ^= 1;
            assert!(!check(&cap, &wrong, &paths));
            if cap_log > 0 {
                let mut wrong = cap.clone();
                wrong[1][0] ^= 1;
                assert!(!check(&wrong, &opened, &paths));
            }
            if let Some(last) = paths.last_mut() {
                last[0] ^= 1;
                assert!(!check(&cap, &opened, &paths));
            }
            assert!(!check(&cap[..cap.len() / 2], &opened, &paths));
        }
    }

    #[test]
    fn salted_streaming_matches_materialized_rows_and_leaves() {
        for lanes_log in 0..=4 {
            for rows_log in [0, 3] {
                let code = Code {
                    message_log: rows_log + lanes_log,
                    lanes_log,
                    log_inv_rate: 2,
                    hashes: TreeHashes::default(),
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
