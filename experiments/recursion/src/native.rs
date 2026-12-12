//! Native values for the tests and for the workload: the witness side of
//! the gadgets. Where the verifier code is reachable, the functions call it
//! through `halo2_proofs::plonk::bitz::recursion_api`.

use halo2_proofs::plonk::bitz::{
    gf128_mul, keccak_f1600,
    recursion_api::{beep_initial_code, gf128_inverse},
    BinaryCircuitBuilder, BinaryWire,
};

use crate::{
    merkle::{HashKind, NODE_DOMAIN},
    sha3::{NODE_TAG, RATE_BYTES, SPONGE_SUFFIX, WORK_BYTES},
};

/// A deterministic word for each index.
pub fn sample(index: u64) -> u128 {
    let digest = blake3::hash(&index.to_le_bytes());
    u128::from_le_bytes(digest.as_bytes()[..16].try_into().expect("16 bytes"))
}

/// Deterministic bytes for each index.
pub fn sample_bytes(index: u64, len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    blake3::Hasher::new()
        .update(b"recursion experiment bytes")
        .update(&index.to_le_bytes())
        .finalize_xof()
        .fill(&mut bytes);
    bytes
}

/// The inverse of a nonzero element.
pub fn inverse(value: u128) -> u128 {
    gf128_inverse(value).expect("a nonzero element")
}

/// The bytes of bits, the lowest bit of each byte first.
pub fn bytes_of(bits: &[bool]) -> Vec<u8> {
    bits.chunks(8)
        .map(|byte| {
            byte.iter()
                .enumerate()
                .fold(0u8, |value, (i, &bit)| value | (u8::from(bit) << i))
        })
        .collect()
}

/// The slots of committed wires.
pub fn slots(builder: &BinaryCircuitBuilder, wires: &[BinaryWire]) -> Vec<usize> {
    wires
        .iter()
        .map(|wire| builder.wire_index(wire).expect("a committed slot"))
        .collect()
}

/// The bytes that evaluated bits hold at the given slots.
pub fn read_bytes(bits: &[bool], slots: &[usize]) -> Vec<u8> {
    bytes_of(&slots.iter().map(|&slot| bits[slot]).collect::<Vec<_>>())
}

/// The word that evaluated bits hold at 128 slots.
pub fn read_word(bits: &[bool], slots: &[usize]) -> u128 {
    slots
        .iter()
        .enumerate()
        .fold(0, |value, (i, &slot)| value | (u128::from(bits[slot]) << i))
}

/// The hash of two child hashes (`hash_node` in `pcs/commitment.rs`, which
/// is private). A test checks it against the native multiproof check.
pub fn node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut block = [0; 64];
    block[..32].copy_from_slice(left);
    block[32..].copy_from_slice(right);
    blake3::derive_key(NODE_DOMAIN, &block)
}

/// The root of a path from a leaf hash.
pub fn path_root(leaf: [u8; 32], position: usize, siblings: &[[u8; 32]]) -> [u8; 32] {
    siblings
        .iter()
        .enumerate()
        .fold(leaf, |hash, (level, sibling)| {
            if (position >> level) & 1 == 0 {
                node_hash(&hash, sibling)
            } else {
                node_hash(sibling, &hash)
            }
        })
}

/// EXPERIMENT (recursion transcript): a Merkle tree over all rows of a
/// code word, as the native commitment builds it. `levels[0]` holds the
/// leaf hashes.
pub struct Tree {
    levels: Vec<Vec<[u8; 32]>>,
}

impl Tree {
    /// The tree over `1 << depth` leaf hashes.
    pub fn new(depth: usize, leaf: impl Fn(usize) -> [u8; 32]) -> Self {
        Self::with_nodes(HashKind::Blake3, depth, leaf)
    }

    /// The tree with the node hash of the given kind.
    pub fn with_nodes(kind: HashKind, depth: usize, leaf: impl Fn(usize) -> [u8; 32]) -> Self {
        let mut levels = vec![(0..1usize << depth).map(leaf).collect::<Vec<_>>()];
        for _ in 0..depth {
            let below = levels.last().expect("a level");
            let level = below
                .chunks_exact(2)
                .map(|pair| match kind {
                    HashKind::Blake3 => node_hash(&pair[0], &pair[1]),
                    HashKind::Sha3 => sha3_tagged(NODE_TAG, &[&pair[0], &pair[1]]),
                })
                .collect();
            levels.push(level);
        }
        Self { levels }
    }

    /// The root.
    pub fn root(&self) -> [u8; 32] {
        self.levels[self.levels.len() - 1][0]
    }

    /// The `1 << cap_log` nodes of the cap, from left to right.
    pub fn cap(&self, cap_log: usize) -> &[[u8; 32]] {
        &self.levels[self.levels.len() - 1 - cap_log]
    }

    /// The leaf hash at a position.
    pub fn leaf(&self, position: usize) -> [u8; 32] {
        self.levels[0][position]
    }

    /// The first `length` siblings of the path from a leaf.
    pub fn path(&self, position: usize, length: usize) -> Vec<[u8; 32]> {
        (0..length)
            .map(|level| self.levels[level][(position >> level) ^ 1])
            .collect()
    }
}

/// The normalizers of the subspace polynomials and their inverses
/// (`NovelBasis::new` in `pcs/commitment.rs`).
pub fn novel_basis_constants(log: usize) -> (Vec<u128>, Vec<u128>) {
    let mut normalizers: Vec<u128> = Vec::with_capacity(log);
    for i in 0..log {
        let mut value = 1u128 << i;
        for &norm in &normalizers {
            value = gf128_mul(value, value ^ norm);
        }
        normalizers.push(value);
    }
    let inverses = normalizers.iter().map(|&value| inverse(value)).collect();
    (normalizers, inverses)
}

/// One level of the BEEP opening without masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeepLevel {
    /// Field elements in one Merkle leaf.
    pub lanes: usize,
    /// Bytes of one Merkle leaf.
    pub leaf_bytes: usize,
    /// Depth of the Merkle tree.
    pub depth: usize,
    /// Number of opened rows.
    pub queries: usize,
}

/// The two levels of the BEEP opening and the logarithm of the final
/// message, for a clear profile.
///
/// The first code comes from the native `Policy` (`beep_initial_code`).
/// `Policy::params` and `Policy::security` are private, so the second code
/// and the query counts are computed here with the same formulas
/// (`pcs/beep.rs`, `security`).
pub fn beep_levels(
    packed_log: usize,
    inverse_rate_logs: [usize; 2],
    query_work: usize,
    second_fold_log: usize,
) -> Option<([BeepLevel; 2], usize)> {
    const TARGET: usize = 128;
    const JOHNSON_SLACK: f64 = 1.0 / 256.0;
    let first = beep_initial_code(packed_log, inverse_rate_logs, query_work, second_fold_log)?;
    let queries = |positions: usize, log_inv_rate: usize| {
        let rate = 2.0f64.powi(-(log_inv_rate as i32));
        let agreement = rate.sqrt() + JOHNSON_SLACK;
        let bad_positions = ((1.0 - agreement) * positions as f64).floor() as usize;
        let miss = 1.0 - bad_positions as f64 / positions as f64;
        (((TARGET - query_work) as f64) / -miss.log2()).ceil() as usize + 1
    };
    let level = |positions: usize, lanes_log: usize, log_inv_rate: usize| BeepLevel {
        lanes: 1 << lanes_log,
        leaf_bytes: 16 << lanes_log,
        depth: positions.ilog2() as usize,
        queries: queries(positions, log_inv_rate),
    };
    let second_log = first.message_log - first.lanes_log;
    let second_positions = 1 << (second_log - second_fold_log + inverse_rate_logs[1]);
    Some((
        [
            level(first.positions, first.lanes_log, first.log_inv_rate),
            level(second_positions, second_fold_log, inverse_rate_logs[1]),
        ],
        first.final_log,
    ))
}

/// Apply Keccak-f[1600] to a state of 200 bytes.
fn permute(state: &mut [u8; 200]) {
    let mut lanes: [u64; 25] = std::array::from_fn(|lane| {
        u64::from_le_bytes(state[8 * lane..][..8].try_into().expect("8 bytes"))
    });
    keccak_f1600(&mut lanes);
    for (bytes, lane) in state.chunks_exact_mut(8).zip(lanes) {
        bytes.copy_from_slice(&lane.to_le_bytes());
    }
}

/// SHA3-256, with the permutation of `halo2_proofs`. A test compares it
/// with the `sha3` crate.
pub fn sha3_256(message: &[u8]) -> [u8; 32] {
    let mut state = [0u8; 200];
    let mut blocks = message.chunks_exact(RATE_BYTES);
    for block in &mut blocks {
        state.iter_mut().zip(block).for_each(|(s, b)| *s ^= b);
        permute(&mut state);
    }
    let rest = blocks.remainder();
    state.iter_mut().zip(rest).for_each(|(s, b)| *s ^= b);
    state[rest.len()] ^= 0x06;
    state[RATE_BYTES - 1] ^= 0x80;
    permute(&mut state);
    state[..32].try_into().expect("32 bytes")
}

/// SHA3-256 of one tag byte and the parts: the Merkle hashes of `sha3.rs`.
pub fn sha3_tagged(tag: u8, parts: &[&[u8]]) -> [u8; 32] {
    let mut message = vec![tag];
    parts
        .iter()
        .for_each(|part| message.extend_from_slice(part));
    sha3_256(&message)
}

/// The root of a path from a leaf hash, with the node hash of the kind.
pub fn path_root_with(
    kind: HashKind,
    leaf: [u8; 32],
    position: usize,
    siblings: &[[u8; 32]],
) -> [u8; 32] {
    let node = |left: &[u8; 32], right: &[u8; 32]| match kind {
        HashKind::Blake3 => node_hash(left, right),
        HashKind::Sha3 => sha3_tagged(NODE_TAG, &[left, right]),
    };
    siblings
        .iter()
        .enumerate()
        .fold(leaf, |hash, (level, sibling)| {
            if (position >> level) & 1 == 0 {
                node(&hash, sibling)
            } else {
                node(sibling, &hash)
            }
        })
}

/// A transcript as one sponge: the state of Keccak, the rate of 136 bytes.
/// This is a second copy of the rules of the native transcript of the
/// switch `sha3t` (`Sponge` in `halo2_proofs/src/plonk/bitz/sha3.rs`). A
/// test compares the two.
///
/// - `absorb` XORs bytes into the rate. A full block is permuted.
/// - An output closes the open block (the byte 0x1f after the data, the bit
///   0x80 on the last rate byte, one permutation) and reads the rate from
///   its start. More outputs read on. An output of at most 136 bytes does
///   not cross two blocks.
/// - An absorb after an output starts at the first rate byte.
/// - A work check absorbs the nonce (8 bytes) and the bit count (1 byte),
///   then reads 8 bytes. As a little-endian integer they have `bits`
///   leading zeros. When the open block cannot hold the 9 bytes and the
///   padding byte, the block closes first.
///
/// One absorb of a message and one output give SHAKE256 of the message.
#[derive(Clone)]
pub struct Sponge {
    state: [u8; 200],
    absorbed: usize,
    available: usize,
}

impl Sponge {
    /// A sponge that has absorbed the domain bytes.
    pub fn new(domain: &[u8]) -> Self {
        let mut sponge = Self {
            state: [0; 200],
            absorbed: 0,
            available: 0,
        };
        sponge.absorb(domain);
        sponge
    }

    pub fn absorb(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.available = 0;
        for byte in bytes {
            self.state[self.absorbed] ^= byte;
            self.absorbed += 1;
            if self.absorbed == RATE_BYTES {
                permute(&mut self.state);
                self.absorbed = 0;
            }
        }
    }

    fn close(&mut self) {
        self.state[self.absorbed] ^= SPONGE_SUFFIX;
        self.state[RATE_BYTES - 1] ^= 0x80;
        permute(&mut self.state);
        self.absorbed = 0;
        self.available = RATE_BYTES;
    }

    pub fn squeeze(&mut self, bytes: usize) -> Vec<u8> {
        if self.available < bytes.min(RATE_BYTES) {
            self.close();
        }
        let mut output = Vec::with_capacity(bytes);
        while output.len() < bytes {
            if self.available == 0 {
                self.close();
            }
            let start = RATE_BYTES - self.available;
            let take = self.available.min(bytes - output.len());
            output.extend_from_slice(&self.state[start..start + take]);
            self.available -= take;
        }
        output
    }

    /// One element of GF(2^128).
    pub fn field(&mut self) -> u128 {
        u128::from_le_bytes(self.squeeze(16).try_into().expect("16 bytes"))
    }

    /// Check a work nonce. Return `false` for a wrong nonce.
    pub fn check_work(&mut self, nonce: u64, work_bits: usize) -> bool {
        if self.absorbed + WORK_BYTES >= RATE_BYTES {
            self.close();
        }
        self.absorb(&nonce.to_le_bytes());
        self.absorb(&[work_bits as u8]);
        let work = u64::from_le_bytes(self.squeeze(8).try_into().expect("8 bytes"));
        work.leading_zeros() as usize >= work_bits
    }

    /// A block of challenges after a work check. Return `None` for a wrong
    /// nonce. Up to 8 challenges come from the block of the work check.
    pub fn challenge(
        &mut self,
        nonce: u64,
        work_bits: usize,
        coordinates: usize,
    ) -> Option<Vec<u128>> {
        self.check_work(nonce, work_bits)
            .then(|| (0..coordinates).map(|_| self.field()).collect())
    }

    /// Search the nonce of a challenge block, then draw the challenges.
    pub fn grind(&mut self, work_bits: usize, coordinates: usize) -> (u64, Vec<u128>) {
        (0u64..)
            .find_map(|nonce| {
                let mut next = self.clone();
                let challenges = next.challenge(nonce, work_bits, coordinates)?;
                *self = next;
                Some((nonce, challenges))
            })
            .expect("a nonce")
    }
}
