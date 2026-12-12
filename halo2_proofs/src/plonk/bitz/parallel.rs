//! EXPERIMENT (engineering pass): helpers that spread work over the threads
//! of the rayon pool and keep each result equal to the result of the serial
//! code.
//!
//! Each helper here gives the same value for each number of threads. The
//! tests compare each helper with its serial form.

use std::ops::Range;

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

/// The most nonces of one task of a parallel nonce search. A search of
/// `bits` bits needs about `2^bits` tries, and one try costs 50 to 100 ns.
/// A task of 512 tries costs 25 to 50 microseconds, much more than the cost
/// of a task in the pool.
const CHUNK: u64 = 512;

/// The fewest nonces of one task.
const MIN_CHUNK: u64 = 64;

/// A search with fewer bits stays on one thread. A search of 10 bits ends
/// after about 1,000 tries (80 microseconds); a round of tasks on many
/// threads tries many more nonces than that, and the Keccak GKR of a note
/// step became slower (42 to 64 ms of nonce search on 15 threads). The
/// tests take the parallel path for each search.
const PARALLEL_BITS: u32 = if cfg!(test) { 1 } else { 12 };

/// A loop with fewer items stays in one piece: its work is shorter than
/// the cost of a few tasks in the pool. The tests split their short loops
/// too, so they take the parallel paths.
const PARALLEL_ITEMS: usize = if cfg!(test) { 16 } else { 1 << 14 };

/// The number of pieces of a loop of `items` items: four for each thread of
/// the pool, so a thread that ends early takes another piece. One piece
/// for a short loop or for one thread.
pub(super) fn parts(items: usize) -> usize {
    #[cfg(feature = "multicore")]
    {
        let threads = maybe_rayon::current_num_threads();
        if threads > 1 && items >= PARALLEL_ITEMS {
            return 4 * threads;
        }
    }
    let _ = items;
    1
}

/// The first nonce of a search, in rising order, as the serial search
/// finds it.
///
/// `search` takes a range of nonces that starts at a multiple of its length.
/// The length is a power of two from 64 to 512. It returns the first nonce of that range that
/// passes the check, or `None`. With more than one thread, the ranges of a
/// round run in parallel and the round keeps the hit of the first range
/// that has one. Each range before that range has no hit, and the hit is
/// the first of its range, so the result is the first hit of all nonces:
/// the nonce of the serial search.
pub(super) fn first_hit(bits: u32, search: impl Fn(Range<u64>) -> Option<u64> + Sync) -> u64 {
    #[cfg(feature = "multicore")]
    {
        let threads = maybe_rayon::current_num_threads() as u64;
        if threads > 1 && bits >= PARALLEL_BITS {
            // Two tasks for each thread in a round: a thread that ends
            // early takes another task. A round covers about the expected
            // number of tries, `2^bits`. A task size is a power of two from
            // 64 to 512, so it divides `2^32` (no task crosses a block of
            // `2^32` nonces) and it is a multiple of four (the batched
            // searches try four nonces at once).
            let tasks = 2 * threads;
            let expected = 1u64.checked_shl(bits).unwrap_or(u64::MAX);
            let chunk = (expected / tasks)
                .clamp(MIN_CHUNK, CHUNK)
                .next_power_of_two()
                .min(CHUNK);
            let mut start = 0u64;
            loop {
                let hit = (0..tasks).into_par_iter().find_map_first(|task| {
                    let first = start + task * chunk;
                    search(first..first + chunk)
                });
                if let Some(nonce) = hit {
                    return nonce;
                }
                start += tasks * chunk;
            }
        }
    }
    let _ = bits;
    (0..)
        .step_by(CHUNK as usize)
        .find_map(|first: u64| search(first..first + CHUNK))
        .expect("a proof of work exists in the nonce domain")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A check with hits at a few places.
    fn hits(at: &'static [u64]) -> impl Fn(Range<u64>) -> Option<u64> + Sync {
        move |range: Range<u64>| range.into_iter().find(|nonce| at.contains(nonce))
    }

    #[test]
    fn the_parallel_search_finds_the_first_hit() {
        let cases: [&'static [u64]; 5] = [
            &[0],
            &[7, 3],
            &[CHUNK - 1, CHUNK],
            &[5 * CHUNK + 3, 2 * CHUNK + 9, 40 * CHUNK],
            &[1_000_003, 1_000_001],
        ];
        for threads in [1, 2, 3, 8] {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            for at in cases {
                let first = *at.iter().min().unwrap();
                for bits in [0, PARALLEL_BITS, 8, 20] {
                    assert_eq!(pool.install(|| first_hit(bits, hits(at))), first);
                }
            }
        }
    }
}
