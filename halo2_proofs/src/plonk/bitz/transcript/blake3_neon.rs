//! Four independent BLAKE3 hashes in one NEON compression.

#![allow(unsafe_code)]

use core::arch::aarch64::{
    uint32x4_t, vaddq_u32, vdupq_n_u32, veorq_u32, vgetq_lane_u32, vreinterpretq_u32_u64,
    vreinterpretq_u64_u32, vshlq_n_u32, vsriq_n_u32, vzip1q_u32, vzip1q_u64, vzip2q_u32,
    vzip2q_u64,
};

/// BLAKE3's derive-key context hash for "Halo2 BitZ opening proof of work v1".
const KEY: [u32; 8] = [
    0xceb2b879, 0x23a72035, 0xe797b7a3, 0x36abf90d, 0xbdad17f5, 0x41a9541a, 0x360a4b04, 0x6590a607,
];
const IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const ROOT: u32 = 8;
const DERIVE_KEY_CONTEXT: u32 = 32;
const DERIVE_KEY_MATERIAL: u32 = 64;
const SCHEDULE: [[usize; 16]; 7] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8],
    [3, 4, 10, 12, 13, 2, 7, 14, 6, 5, 9, 0, 11, 15, 8, 1],
    [10, 7, 12, 9, 14, 3, 13, 15, 4, 0, 11, 2, 5, 8, 1, 6],
    [12, 13, 9, 11, 15, 10, 14, 8, 7, 2, 5, 3, 0, 1, 6, 4],
    [9, 14, 11, 5, 8, 12, 15, 1, 13, 3, 0, 10, 2, 6, 4, 7],
    [11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13],
];

#[inline(always)]
fn mix_half<const DL: i32, const DR: i32, const BL: i32, const BR: i32>(
    v: &mut [uint32x4_t; 16],
    [a, b, c, d]: [usize; 4],
    message: uint32x4_t,
) {
    // SAFETY: this module is compiled only with the NEON target feature.
    unsafe {
        v[a] = vaddq_u32(vaddq_u32(v[a], v[b]), message);
        let rotated_d = veorq_u32(v[d], v[a]);
        v[d] = vsriq_n_u32::<DR>(vshlq_n_u32::<DL>(rotated_d), rotated_d);
        v[c] = vaddq_u32(v[c], v[d]);
        let rotated_b = veorq_u32(v[b], v[c]);
        v[b] = vsriq_n_u32::<BR>(vshlq_n_u32::<BL>(rotated_b), rotated_b);
    }
}

#[inline(always)]
fn mix(v: &mut [uint32x4_t; 16], indices: [usize; 4], x: uint32x4_t, y: uint32x4_t) {
    mix_half::<16, 16, 20, 12>(v, indices, x);
    mix_half::<24, 8, 25, 7>(v, indices, y);
}

#[inline(always)]
fn mix_columns<const R: usize>(v: &mut [uint32x4_t; 16], m: &[uint32x4_t; 16]) {
    let s = SCHEDULE[R];
    mix(v, [0, 4, 8, 12], m[s[0]], m[s[1]]);
    mix(v, [1, 5, 9, 13], m[s[2]], m[s[3]]);
    mix(v, [2, 6, 10, 14], m[s[4]], m[s[5]]);
    mix(v, [3, 7, 11, 15], m[s[6]], m[s[7]]);
}

#[inline(always)]
fn round<const R: usize>(v: &mut [uint32x4_t; 16], m: &[uint32x4_t; 16]) {
    let s = SCHEDULE[R];
    mix_columns::<R>(v, m);
    mix(v, [0, 5, 10, 15], m[s[8]], m[s[9]]);
    mix(v, [1, 6, 11, 12], m[s[10]], m[s[11]]);
    mix(v, [2, 7, 8, 13], m[s[12]], m[s[13]]);
    mix(v, [3, 4, 9, 14], m[s[14]], m[s[15]]);
}

#[inline(always)]
fn remaining_rounds(state: &mut [uint32x4_t; 16], block: &[uint32x4_t; 16]) {
    round::<1>(state, block);
    round::<2>(state, block);
    round::<3>(state, block);
    round::<4>(state, block);
    round::<5>(state, block);
    round::<6>(state, block);
}

#[inline(always)]
fn initial_state(chaining: [uint32x4_t; 8], bytes: u32, flags: u32) -> [uint32x4_t; 16] {
    // SAFETY: the module is compiled only when NEON is enabled.
    unsafe {
        let mut state = [vdupq_n_u32(0); 16];
        state[..8].copy_from_slice(&chaining);
        for (dst, word) in state[8..12].iter_mut().zip(IV) {
            *dst = vdupq_n_u32(word);
        }
        state[14] = vdupq_n_u32(bytes);
        state[15] = vdupq_n_u32(flags);
        state
    }
}

#[inline(always)]
fn compress(
    chaining: [uint32x4_t; 8],
    block: &[uint32x4_t; 16],
    bytes: u32,
    flags: u32,
) -> [uint32x4_t; 8] {
    let mut state = initial_state(chaining, bytes, flags);
    round::<0>(&mut state, block);
    remaining_rounds(&mut state, block);
    // SAFETY: the module is compiled only when NEON is enabled.
    unsafe { std::array::from_fn(|i| veorq_u32(state[i], state[i + 8])) }
}

#[inline(always)]
fn transpose([a, b, c, d]: [uint32x4_t; 4]) -> [uint32x4_t; 4] {
    // SAFETY: the module is compiled only when NEON is enabled.
    unsafe {
        let ab_lo = vreinterpretq_u64_u32(vzip1q_u32(a, b));
        let ab_hi = vreinterpretq_u64_u32(vzip2q_u32(a, b));
        let cd_lo = vreinterpretq_u64_u32(vzip1q_u32(c, d));
        let cd_hi = vreinterpretq_u64_u32(vzip2q_u32(c, d));
        [
            vreinterpretq_u32_u64(vzip1q_u64(ab_lo, cd_lo)),
            vreinterpretq_u32_u64(vzip2q_u64(ab_lo, cd_lo)),
            vreinterpretq_u32_u64(vzip1q_u64(ab_hi, cd_hi)),
            vreinterpretq_u32_u64(vzip2q_u64(ab_hi, cd_hi)),
        ]
    }
}

pub(in crate::plonk::bitz) struct DerivedKey([u32; 8]);

impl DerivedKey {
    /// Derive the chaining value for a context that fits in a single block.
    pub(in crate::plonk::bitz) fn new(context: &str) -> Self {
        assert!(context.len() <= 64);
        let mut bytes = [0; 64];
        bytes[..context.len()].copy_from_slice(context.as_bytes());
        // SAFETY: the module is compiled only when NEON is enabled.
        unsafe {
            let block = std::array::from_fn(|i| {
                vdupq_n_u32(u32::from_le_bytes(
                    bytes[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            });
            let cv = compress(
                IV.map(|word| vdupq_n_u32(word)),
                &block,
                context.len() as u32,
                CHUNK_START | CHUNK_END | ROOT | DERIVE_KEY_CONTEXT,
            );
            Self(cv.map(|word| vgetq_lane_u32::<0>(word)))
        }
    }

    /// Hash four equal-length inputs in derive-key mode. Each input consists
    /// of full 64-byte blocks in a single BLAKE3 chunk. `load` supplies the
    /// corresponding 16-byte word from each of the four inputs.
    pub(in crate::plonk::bitz) fn hash_four(
        &self,
        blocks: usize,
        load: impl Fn(usize) -> [u128; 4],
    ) -> [[u8; 32]; 4] {
        self.hash_four_words(4 * blocks, load)
    }

    /// Each input consists of the same number of 16-byte words, up to one
    /// chunk. The final block is zero-padded and uses its actual byte length.
    pub(in crate::plonk::bitz) fn hash_four_words(
        &self,
        words: usize,
        load: impl Fn(usize) -> [u128; 4],
    ) -> [[u8; 32]; 4] {
        assert!((1..=64).contains(&words));
        let blocks = words.div_ceil(4);
        // SAFETY: NEON is enabled. Each u128 and uint32x4_t contains the same
        // 16 bytes, and the target is little-endian.
        unsafe {
            let mut cv = self.0.map(|word| vdupq_n_u32(word));
            for i in 0..blocks {
                let used = (words - 4 * i).min(4);
                let lanes: [[uint32x4_t; 4]; 4] = std::array::from_fn(|j| {
                    if j < used {
                        transpose(std::mem::transmute::<[u128; 4], [uint32x4_t; 4]>(load(
                            4 * i + j,
                        )))
                    } else {
                        [vdupq_n_u32(0); 4]
                    }
                });
                let block = std::array::from_fn(|j| lanes[j / 4][j % 4]);
                let mut flags = DERIVE_KEY_MATERIAL;
                if i == 0 {
                    flags |= CHUNK_START;
                }
                if i + 1 == blocks {
                    flags |= CHUNK_END | ROOT;
                }
                cv = compress(cv, &block, (16 * used) as u32, flags);
            }
            let low = transpose(cv[..4].try_into().unwrap());
            let high = transpose(cv[4..].try_into().unwrap());
            std::array::from_fn(|i| {
                std::mem::transmute::<[uint32x4_t; 2], [u8; 32]>([low[i], high[i]])
            })
        }
    }
}

struct WorkBlock {
    state: [uint32x4_t; 16],
    block: [uint32x4_t; 16],
}

impl WorkBlock {
    fn new(prefix: &[u32; 9], nonce_high: u32) -> Self {
        // SAFETY: the module is compiled only when NEON is enabled.
        unsafe {
            let mut block = [vdupq_n_u32(0); 16];
            for (slot, &word) in block.iter_mut().zip(prefix) {
                *slot = vdupq_n_u32(word);
            }
            block[10] = vdupq_n_u32(nonce_high);
            let mut state = initial_state(
                KEY.map(|word| vdupq_n_u32(word)),
                44,
                CHUNK_START | CHUNK_END | ROOT | DERIVE_KEY_MATERIAL,
            );
            // The low nonce word occurs only in the second half of the
            // first diagonal mix. Finish the independent steps once.
            mix_columns::<0>(&mut state, &block);
            mix_half::<16, 16, 20, 12>(&mut state, [0, 5, 10, 15], block[8]);
            mix(&mut state, [1, 6, 11, 12], block[10], block[11]);
            mix(&mut state, [2, 7, 8, 13], block[12], block[13]);
            mix(&mut state, [3, 4, 9, 14], block[14], block[15]);
            Self { state, block }
        }
    }

    #[inline]
    fn words(&self, nonce_low: u32) -> [u32; 4] {
        debug_assert!(nonce_low.is_multiple_of(4));
        // SAFETY: NEON is enabled, and the lanes are four consecutive
        // little-endian u32s.
        unsafe {
            let mut state = self.state;
            let mut block = self.block;
            block[9] = std::mem::transmute::<[u32; 4], uint32x4_t>([
                nonce_low,
                nonce_low + 1,
                nonce_low + 2,
                nonce_low + 3,
            ]);
            mix_half::<24, 8, 25, 7>(&mut state, [0, 5, 10, 15], block[9]);
            remaining_rounds(&mut state, &block);
            // The leading-zero count of a little-endian u64 begins with
            // its upper word.
            std::mem::transmute(veorq_u32(state[1], state[9]))
        }
    }
}

fn prefix(digest: &[u8; 32], bits: u32) -> [u32; 9] {
    let mut words = [0; 9];
    for (slot, bytes) in words.iter_mut().zip(digest.chunks_exact(4)) {
        *slot = u32::from_le_bytes(bytes.try_into().unwrap());
    }
    words[8] = bits;
    words
}

pub(super) fn first_nonce(digest: &[u8; 32], bits: u32) -> u64 {
    debug_assert!(bits <= 32);
    let prefix = prefix(digest, bits);
    let ceiling = u32::MAX.checked_shr(bits).unwrap_or(0);
    // EXPERIMENT (engineering pass): the ranges of nonces run on the
    // threads of the pool. The result is the first nonce in rising order,
    // as before. A range starts at a multiple of four and stays in one
    // block of `2^32` nonces.
    crate::plonk::bitz::parallel::first_hit(bits, |range| {
        // The high word of each nonce of the range. The cast keeps the
        // 32 high bits, so it loses nothing.
        let block = WorkBlock::new(&prefix, (range.start >> 32) as u32);
        range.step_by(4).find_map(|nonce| {
            // The low word: the cast keeps the 32 low bits on purpose.
            let words = block.words(nonce as u32);
            let i = words.iter().position(|&w| w <= ceiling)?;
            Some(nonce + i as u64)
        })
    })
}

/// EXPERIMENT (recursion transcript): the first nonce for the work of a
/// step of the chained transcript.
///
/// The step ends with one block of `len` bytes. The nonce is the 8 bytes at
/// `at`. The hash is the BLAKE3 keyed hash of the block with the key `key`.
/// The first 8 output bytes, as a little-endian integer, must have `bits`
/// leading zeros. Each try is one compression. Four tries run together.
pub(super) fn first_keyed_nonce(
    key: &[u8; 32],
    block: &[u8; 64],
    at: usize,
    len: usize,
    bits: u32,
) -> u64 {
    const KEYED_HASH: u32 = 16;
    debug_assert!(bits <= 32 && at + 8 <= len && len <= 64);
    let flags = KEYED_HASH | CHUNK_START | CHUNK_END | ROOT;
    let ceiling = u32::MAX.checked_shr(bits).unwrap_or(0);
    // SAFETY: the module is compiled only when NEON is enabled.
    let chaining: [uint32x4_t; 8] = std::array::from_fn(|i| unsafe {
        vdupq_n_u32(u32::from_le_bytes(
            key[4 * i..4 * i + 4].try_into().unwrap(),
        ))
    });
    // Only the words that hold the nonce change between two tries.
    let load = |lanes: &[[u8; 64]; 4], words: &mut [[u32; 4]; 16], word: usize| {
        for (lane, bytes) in lanes.iter().enumerate() {
            words[word][lane] =
                u32::from_le_bytes(bytes[4 * word..4 * word + 4].try_into().unwrap());
        }
    };
    // EXPERIMENT (engineering pass): the ranges of nonces run on the
    // threads of the pool. The result is the first nonce in rising order,
    // as before. A range starts at a multiple of four.
    crate::plonk::bitz::parallel::first_hit(bits, |range| {
        let mut lanes = [*block; 4];
        let mut words = [[0u32; 4]; 16];
        (0..16).for_each(|word| load(&lanes, &mut words, word));
        range.step_by(4).find_map(|base| {
            for (lane, bytes) in lanes.iter_mut().enumerate() {
                bytes[at..at + 8].copy_from_slice(&(base + lane as u64).to_le_bytes());
            }
            (at / 4..=(at + 7) / 4).for_each(|word| load(&lanes, &mut words, word));
            // SAFETY: a vector holds four little-endian u32 lanes.
            let message =
                words.map(|word| unsafe { std::mem::transmute::<[u32; 4], uint32x4_t>(word) });
            let output = compress(chaining, &message, len as u32, flags);
            // The leading-zero count of a little-endian u64 begins with its
            // upper word. That is the second output word.
            // SAFETY: as above.
            let upper: [u32; 4] = unsafe { std::mem::transmute(output[1]) };
            let i = upper.iter().position(|&word| word <= ceiling)?;
            Some(base + i as u64)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// EXPERIMENT (recursion transcript): the batched search finds the
    /// first nonce that the BLAKE3 keyed hash accepts.
    #[test]
    fn keyed_nonce_matches_blake3() {
        for (at, bits) in [
            (0usize, 6u32),
            (5, 9),
            (32, 12),
            (41, 10),
            (55, 14),
            (17, 0),
        ] {
            let key = *blake3::hash(&[at as u8, bits as u8]).as_bytes();
            let mut block = [0u8; 64];
            for (i, byte) in block[..at].iter_mut().enumerate() {
                *byte = i as u8 + 1;
            }
            block[at + 8] = bits as u8;
            let len = at + 9;
            let valid = |nonce: u64| {
                let mut bytes = block;
                bytes[at..at + 8].copy_from_slice(&nonce.to_le_bytes());
                let mut word = [0; 8];
                blake3::Hasher::new_keyed(&key)
                    .update(&bytes[..len])
                    .finalize_xof()
                    .fill(&mut word);
                u64::from_le_bytes(word).leading_zeros() >= bits
            };
            let nonce = first_keyed_nonce(&key, &block, at, len, bits);
            assert!(valid(nonce));
            assert!((0..nonce).all(|earlier| !valid(earlier)));
        }
    }

    #[test]
    fn nonce_digest_matches_blake3() {
        for bits in [0u32, 12, 16, 20, 24, 32] {
            let digest = blake3::hash(&bits.to_le_bytes());
            let seed = super::super::Blake3Transcript::work_seed(digest.as_bytes(), bits);
            let prefix = prefix(digest.as_bytes(), bits);
            for base in [0, 16, u32::MAX as u64 - 3, 1 << 32, u64::MAX - 3] {
                let block = WorkBlock::new(&prefix, (base >> 32) as u32);
                for (offset, word) in block.words(base as u32).into_iter().enumerate() {
                    let nonce = base + offset as u64;
                    let hash = seed.clone().update(&nonce.to_le_bytes()).finalize();
                    assert_eq!(
                        word,
                        u32::from_le_bytes(hash.as_bytes()[4..8].try_into().unwrap())
                    );
                }
            }
        }
    }
}
