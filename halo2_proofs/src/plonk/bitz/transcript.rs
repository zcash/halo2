//! Domain-separated BLAKE3 transcripts for the circuit and its opening.

use std::ops::Range;

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

use super::binary_field::F128;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(super) mod blake3_neon;

pub(super) struct Blake3Transcript(blake3::Hasher);

impl Blake3Transcript {
    pub(super) fn new() -> Self {
        Self::with_domain("Halo2 BitZ circuit proof v1")
    }

    pub(super) fn with_domain(domain: &str) -> Self {
        Self(blake3::Hasher::new_derive_key(domain))
    }

    pub(super) fn absorb_slice(&mut self, message: &[u8]) {
        self.0
            .update(&[0])
            .update(&(message.len() as u64).to_le_bytes())
            .update(message);
    }

    pub(super) fn fill_sampling_bytes(&mut self, bytes: &mut [u8]) {
        self.0
            .update(&[1])
            .update(&(bytes.len() as u64).to_le_bytes());
        self.0.finalize_xof().fill(bytes);
        self.0.update(bytes);
    }

    pub(super) fn field(&mut self) -> F128 {
        let mut bytes = [0; 16];
        self.fill_sampling_bytes(&mut bytes);
        F128::from_bytes(bytes)
    }

    pub(super) fn fields(&mut self, count: usize) -> Vec<F128> {
        (0..count).map(|_| self.field()).collect()
    }

    fn work_seed(digest: &[u8; 32], bits: u32) -> blake3::Hasher {
        let mut seed = blake3::Hasher::new_derive_key("Halo2 BitZ opening proof of work v1");
        seed.update(digest).update(&bits.to_le_bytes());
        seed
    }

    fn valid_work(seed: &blake3::Hasher, nonce: u64, bits: u32) -> bool {
        let hash = seed.clone().update(&nonce.to_le_bytes()).finalize();
        u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap()).leading_zeros() >= bits
    }

    pub(super) fn grind(&mut self, bits: u32) -> u64 {
        let digest = self.0.finalize();
        let seed = Self::work_seed(digest.as_bytes(), bits);
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        let batched = (12..=32)
            .contains(&bits)
            .then(|| blake3_neon::first_nonce(digest.as_bytes(), bits));
        #[cfg(not(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        )))]
        let batched = None;
        let nonce = batched.unwrap_or_else(|| {
            first_hit(bits, |range| {
                range
                    .into_iter()
                    .find(|&nonce| Self::valid_work(&seed, nonce, bits))
            })
        });
        debug_assert!(Self::valid_work(&seed, nonce, bits));
        self.absorb_slice(&nonce.to_le_bytes());
        nonce
    }

    pub(super) fn check_work(&mut self, nonce: u64, bits: u32) -> Option<()> {
        let seed = Self::work_seed(self.0.finalize().as_bytes(), bits);
        Self::valid_work(&seed, nonce, bits).then(|| {
            self.absorb_slice(&nonce.to_le_bytes());
        })
    }
}

/// The most nonces in one task of a parallel nonce search. One try costs
/// 50 to 100 ns, so a task costs far more than its scheduling.
const MAX_SEARCH_TASK: u64 = 512;

/// The fewest nonces in one task of a parallel nonce search.
#[cfg(feature = "multicore")]
const MIN_SEARCH_TASK: u64 = 64;

/// A search with less work stays on one thread. It ends after about 2^bits
/// tries, and a round of parallel tasks would try many more nonces than
/// that. Test builds search in parallel from one bit, so that the small test
/// statements take the parallel path.
#[cfg(feature = "multicore")]
const PARALLEL_SEARCH_BITS: u32 = if cfg!(test) { 1 } else { 12 };

/// Return the first nonce, in rising order, that `search` accepts.
///
/// `search` takes a range of nonces and returns the first accepted nonce of
/// that range, or `None`. A range starts at a multiple of its length, and its
/// length is a power of two from 64 to 512, so a range is a multiple of four
/// and never crosses a block of 2^32 nonces.
///
/// With more than one thread, each round searches `2 * threads` ranges in
/// parallel and keeps the hit of the first range that has one. Each earlier
/// range has no hit, and the hit is the first of its range, so the result is
/// the nonce of the serial search for every number of threads.
fn first_hit(bits: u32, search: impl Fn(Range<u64>) -> Option<u64> + Sync) -> u64 {
    #[cfg(feature = "multicore")]
    {
        let threads = crate::multicore::current_num_threads() as u64;
        if threads > 1 && bits >= PARALLEL_SEARCH_BITS {
            // A round covers about the expected number of tries, 2^bits.
            let tasks = 2 * threads;
            let expected = 1u64.checked_shl(bits).unwrap_or(u64::MAX);
            let task = (expected / tasks)
                .clamp(MIN_SEARCH_TASK, MAX_SEARCH_TASK)
                .next_power_of_two()
                .min(MAX_SEARCH_TASK);
            let mut start = 0u64;
            loop {
                let hit = (0..tasks).into_par_iter().find_map_first(|i| {
                    let first = start + i * task;
                    search(first..first + task)
                });
                if let Some(nonce) = hit {
                    return nonce;
                }
                start += tasks * task;
            }
        }
    }
    // One thread, or little work: the serial search.
    #[cfg(not(feature = "multicore"))]
    let _ = bits;
    (0..)
        .step_by(MAX_SEARCH_TASK as usize)
        .find_map(|first: u64| search(first..first + MAX_SEARCH_TASK))
        .expect("proof of work exists in the nonce domain")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A search with hits at the given nonces only.
    fn hits(at: &'static [u64]) -> impl Fn(Range<u64>) -> Option<u64> + Sync {
        move |range: Range<u64>| range.into_iter().find(|nonce| at.contains(nonce))
    }

    #[test]
    fn a_parallel_search_finds_the_first_hit() {
        let cases: [&'static [u64]; 5] = [
            &[0],
            &[7, 3],
            &[MAX_SEARCH_TASK - 1, MAX_SEARCH_TASK],
            &[5 * MAX_SEARCH_TASK + 3, 137, 40 * MAX_SEARCH_TASK],
            &[1_000_003, 1_000_001],
        ];
        for threads in [1, 2, 3, 8] {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            for at in cases {
                let first = *at.iter().min().unwrap();
                for bits in [0, 1, 8, 12, 20] {
                    assert_eq!(pool.install(|| first_hit(bits, hits(at))), first);
                }
            }
        }
    }

    #[test]
    fn work_nonces_do_not_depend_on_the_number_of_threads() {
        for bits in [0u32, 1, 3, 8, 11, 12, 13, 14] {
            let mut serial = Blake3Transcript::with_domain("work nonce test");
            serial.absorb_slice(&bits.to_le_bytes());
            let digest = serial.0.finalize();
            let seed = Blake3Transcript::work_seed(digest.as_bytes(), bits);
            let least = (0..)
                .find(|&nonce| Blake3Transcript::valid_work(&seed, nonce, bits))
                .unwrap();
            for threads in [1, 2, 3, 8] {
                let pool = maybe_rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap();
                let mut transcript = Blake3Transcript::with_domain("work nonce test");
                transcript.absorb_slice(&bits.to_le_bytes());
                assert_eq!(pool.install(|| transcript.grind(bits)), least);
                #[cfg(all(
                    target_arch = "aarch64",
                    target_feature = "neon",
                    target_endian = "little"
                ))]
                assert_eq!(
                    pool.install(|| blake3_neon::first_nonce(digest.as_bytes(), bits)),
                    least
                );
                // The portable search, which builds without NEON use.
                let portable = pool.install(|| {
                    first_hit(bits, |range| {
                        range
                            .into_iter()
                            .find(|&nonce| Blake3Transcript::valid_work(&seed, nonce, bits))
                    })
                });
                assert_eq!(portable, least);
            }
        }
    }
}
