//! EXPERIMENT (hash roles): native SHA3 for the Merkle leaves, the Merkle
//! nodes and the transcript of a profile.
//!
//! A circuit that verifies a proof must compute the hashes of that proof.
//! With SHA3 by GKR (`proof/keccak.rs`) a Keccak permutation is cheap in a
//! circuit. So a profile can select SHA3 for each of three roles, with the
//! ladder switches `sha3l`, `sha3n` and `sha3t` (`pcs/beep/prep.rs`).
//! BLAKE3 is the default for each role.
//!
//! The formats are the formats of the gadgets in `experiments/recursion`:
//!
//! - A leaf is `SHA3-256(0x00 | row)`, a node is `SHA3-256(0x01 | left |
//!   right)`, a salted leaf is `SHA3-256(0x02 | salt | row)`.
//! - The transcript is one sponge with the rate of 136 bytes (`Sponge`).
//!
//! The permutation is written here, because the crate takes no new
//! dependency. On AArch64 with the SHA3 instructions, two states run in one
//! NEON register. The environment variable `HALO2_BITZ_KECCAK_PORTABLE`
//! selects the portable code, for measurements.

use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    LazyLock,
};

use super::circuit::binary_circuit::keccak::{LANES, ROTATIONS, ROUND_CONSTANTS};

/// The rate of SHA3-256 and of the transcript sponge, in bytes.
pub(super) const RATE: usize = 136;
/// The padding byte of SHA3: the suffix 01, then the first padding bit.
const SHA3_SUFFIX: u8 = 0x06;
/// The padding byte of the transcript sponge: the suffix of SHAKE.
const SPONGE_SUFFIX: u8 = 0x1f;

pub(super) const LEAF_TAG: u8 = 0;
pub(super) const NODE_TAG: u8 = 1;
pub(super) const SALTED_LEAF_TAG: u8 = 2;

type State = [u64; LANES];

/// The lane that the step pi gives the lane `x + 5 * y`: `(y, 2x + 3y)`.
const MOVED: [usize; LANES] = {
    let mut moved = [0; LANES];
    let mut lane = 0;
    while lane < LANES {
        let (x, y) = (lane % 5, lane / 5);
        moved[lane] = y + 5 * ((2 * x + 3 * y) % 5);
        lane += 1;
    }
    moved
};

static PORTABLE: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("HALO2_BITZ_KECCAK_PORTABLE").is_some());

/// Keccak-f\[1600\] in place, in plain Rust.
fn permute_portable(state: &mut State) {
    for &constant in &ROUND_CONSTANTS {
        let mut parity = [0u64; 5];
        for x in 0..5 {
            parity[x] = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20];
        }
        let mut moved = [0u64; LANES];
        for x in 0..5 {
            let mix = parity[(x + 4) % 5] ^ parity[(x + 1) % 5].rotate_left(1);
            for y in 0..5 {
                let lane = x + 5 * y;
                moved[MOVED[lane]] = (state[lane] ^ mix).rotate_left(ROTATIONS[lane]);
            }
        }
        for y in 0..5 {
            for x in 0..5 {
                state[x + 5 * y] =
                    moved[x + 5 * y] ^ (!moved[(x + 1) % 5 + 5 * y] & moved[(x + 2) % 5 + 5 * y]);
            }
        }
        state[0] ^= constant;
    }
}

/// Keccak-f\[1600\] on `2 * P` states, two in each NEON register, with the
/// SHA3 instructions (EOR3, RAX1, XAR, BCAX). The registers run side by side.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "sha3",
    target_endian = "little"
))]
#[allow(unsafe_code)]
#[inline(always)]
fn permute_neon<const P: usize>(states: [[&mut State; 2]; P]) {
    use core::arch::aarch64::*;
    // SAFETY: the configured target has NEON and the SHA3 instructions.
    unsafe {
        let mut state: [[uint64x2_t; LANES]; P] = std::array::from_fn(|pair| {
            std::array::from_fn(|lane| {
                vcombine_u64(
                    vcreate_u64(states[pair][0][lane]),
                    vcreate_u64(states[pair][1][lane]),
                )
            })
        });
        for &constant in &ROUND_CONSTANTS {
            let mut moved = [[vdupq_n_u64(0); LANES]; P];
            for (state, moved) in state.iter().zip(&mut moved) {
                let parity: [uint64x2_t; 5] = std::array::from_fn(|x| {
                    veor3q_u64(
                        veor3q_u64(state[x], state[x + 5], state[x + 10]),
                        state[x + 15],
                        state[x + 20],
                    )
                });
                let mix: [uint64x2_t; 5] =
                    std::array::from_fn(|x| vrax1q_u64(parity[(x + 4) % 5], parity[(x + 1) % 5]));
                // XAR rotates the XOR of its inputs to the right: 64 less the
                // rotation of the lane. The test compares with the plain code.
                moved[MOVED[0]] = veorq_u64(state[0], mix[0]);
                macro_rules! rotate {
                    ($($lane:literal => $right:literal),*) => {
                        $(moved[MOVED[$lane]] =
                            vxarq_u64::<$right>(state[$lane], mix[$lane % 5]);)*
                    };
                }
                rotate!(
                    1 => 63, 2 => 2, 3 => 36, 4 => 37, 5 => 28, 6 => 20, 7 => 58, 8 => 9,
                    9 => 44, 10 => 61, 11 => 54, 12 => 21, 13 => 39, 14 => 25, 15 => 23,
                    16 => 19, 17 => 49, 18 => 43, 19 => 56, 20 => 46, 21 => 62, 22 => 3,
                    23 => 8, 24 => 50
                );
            }
            for (state, moved) in state.iter_mut().zip(&moved) {
                for y in 0..5 {
                    for x in 0..5 {
                        state[x + 5 * y] = vbcaxq_u64(
                            moved[x + 5 * y],
                            moved[(x + 2) % 5 + 5 * y],
                            moved[(x + 1) % 5 + 5 * y],
                        );
                    }
                }
                state[0] = veorq_u64(state[0], vdupq_n_u64(constant));
            }
        }
        for (pair, targets) in states.into_iter().enumerate() {
            let [first, second] = targets;
            for lane in 0..LANES {
                first[lane] = vgetq_lane_u64::<0>(state[pair][lane]);
                second[lane] = vgetq_lane_u64::<1>(state[pair][lane]);
            }
        }
    }
}

/// Apply the permutation to four states. Only the tests use it: the
/// nonce search was not faster with it.
#[cfg(test)]
fn permute_four(states: &mut [State; 4]) {
    let [a, b, c, d] = states;
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "sha3",
        target_endian = "little"
    ))]
    if !*PORTABLE {
        return permute_neon([[a, b], [c, d]]);
    }
    for state in [a, b, c, d] {
        permute_portable(state);
    }
}

/// Apply the permutation to two states.
#[inline]
fn permute_two(first: &mut State, second: &mut State) {
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "sha3",
        target_endian = "little"
    ))]
    if !*PORTABLE {
        return permute_neon([[first, second]]);
    }
    permute_portable(first);
    permute_portable(second);
}

/// Apply the permutation to one state.
#[inline]
pub(super) fn permute(state: &mut State) {
    permute_portable(state);
}

#[inline]
fn xor_byte(state: &mut State, at: usize, byte: u8) {
    state[at / 8] ^= u64::from(byte) << (8 * (at % 8));
}

/// XOR bytes into the state from the byte position `at`.
#[inline]
fn xor_bytes(state: &mut State, mut at: usize, mut bytes: &[u8]) {
    while !at.is_multiple_of(8) && !bytes.is_empty() {
        xor_byte(state, at, bytes[0]);
        at += 1;
        bytes = &bytes[1..];
    }
    let mut lanes = bytes.chunks_exact(8);
    for lane in &mut lanes {
        state[at / 8] ^= u64::from_le_bytes(lane.try_into().unwrap());
        at += 8;
    }
    for (i, &byte) in lanes.remainder().iter().enumerate() {
        xor_byte(state, at + i, byte);
    }
}

fn digest(state: &State) -> [u8; 32] {
    let mut hash = [0; 32];
    for (bytes, lane) in hash.chunks_exact_mut(8).zip(state) {
        bytes.copy_from_slice(&lane.to_le_bytes());
    }
    hash
}

/// SHA3-256 of two messages of the same length.
pub(super) fn sha3_256_two(messages: [&[u8]; 2]) -> [[u8; 32]; 2] {
    debug_assert_eq!(messages[0].len(), messages[1].len());
    let mut states = [[0u64; LANES]; 2];
    let [mut first, mut second] = messages;
    while first.len() >= RATE {
        xor_bytes(&mut states[0], 0, &first[..RATE]);
        xor_bytes(&mut states[1], 0, &second[..RATE]);
        let [a, b] = &mut states;
        permute_two(a, b);
        (first, second) = (&first[RATE..], &second[RATE..]);
    }
    for (state, rest) in states.iter_mut().zip([first, second]) {
        xor_bytes(state, 0, rest);
        xor_byte(state, rest.len(), SHA3_SUFFIX);
        xor_byte(state, RATE - 1, 0x80);
    }
    let [a, b] = &mut states;
    permute_two(a, b);
    [digest(&states[0]), digest(&states[1])]
}

/// SHA3-256 of one message.
pub(super) fn sha3_256(message: &[u8]) -> [u8; 32] {
    let mut state = [0u64; LANES];
    let mut blocks = message.chunks_exact(RATE);
    for block in &mut blocks {
        xor_bytes(&mut state, 0, block);
        permute(&mut state);
    }
    let rest = blocks.remainder();
    xor_bytes(&mut state, 0, rest);
    xor_byte(&mut state, rest.len(), SHA3_SUFFIX);
    xor_byte(&mut state, RATE - 1, 0x80);
    permute(&mut state);
    digest(&state)
}

/// The number of permutations of SHA3-256 for a message of `len` bytes.
pub(super) const fn permutations(len: usize) -> u64 {
    (len / RATE + 1) as u64
}

/// A transcript as one sponge: the state of Keccak with the rate of 136
/// bytes. It has the step format of the chained transcript.
///
/// - `absorb` XORs bytes into the rate. A full block is permuted.
/// - An output closes the open block: the byte `0x1f` after the data, the
///   bit `0x80` on the last rate byte, one permutation. Then it reads the
///   rate from its start. More outputs read on. An output of at most 136
///   bytes does not cross two blocks: when the rest of the block is too
///   short, the block closes again.
/// - An absorb after an output starts at the first rate byte.
/// - A work check absorbs the nonce (8 bytes) and the bit count (1 byte),
///   then reads 8 bytes. As a little-endian integer they must have `bits`
///   leading zeros. When the open block cannot hold the 9 bytes and the
///   padding byte, the block closes first. So the search for a nonce costs one permutation for
///   each try, and the 8 challenges after a work check cost no permutation.
///
/// The transcript does not frame a message with a tag or a length, as the
/// chained transcript. One absorb and one output give SHAKE256.
#[derive(Clone)]
pub(super) struct Sponge {
    state: State,
    /// The bytes of the open block that hold absorbed data.
    absorbed: usize,
    /// The bytes of the block that an output can still read.
    available: usize,
}

/// A work check absorbs the nonce and the bit count.
const WORK_BYTES: usize = 9;

impl Sponge {
    pub(super) fn new(domain: &str) -> Self {
        let mut sponge = Self {
            state: [0; LANES],
            absorbed: 0,
            available: 0,
        };
        sponge.absorb(domain.as_bytes());
        sponge
    }

    fn permute(&mut self) {
        super::counters::compressions(super::counters::Hash::Transcript, 1);
        permute(&mut self.state);
        self.absorbed = 0;
    }

    pub(super) fn absorb(&mut self, mut message: &[u8]) {
        if message.is_empty() {
            return;
        }
        self.available = 0;
        while !message.is_empty() {
            let take = (RATE - self.absorbed).min(message.len());
            xor_bytes(&mut self.state, self.absorbed, &message[..take]);
            self.absorbed += take;
            message = &message[take..];
            if self.absorbed == RATE {
                self.permute();
            }
        }
    }

    /// Pad the open block and permute. An output can read the new block.
    fn close(&mut self) {
        xor_byte(&mut self.state, self.absorbed, SPONGE_SUFFIX);
        xor_byte(&mut self.state, RATE - 1, 0x80);
        self.permute();
        self.available = RATE;
    }

    pub(super) fn squeeze(&mut self, mut bytes: &mut [u8]) {
        if self.available < bytes.len().min(RATE) {
            self.close();
        }
        while !bytes.is_empty() {
            if self.available == 0 {
                self.close();
            }
            let take = self.available.min(bytes.len());
            let start = RATE - self.available;
            let (now, later) = bytes.split_at_mut(take);
            for (i, byte) in now.iter_mut().enumerate() {
                *byte = (self.state[(start + i) / 8] >> (8 * ((start + i) % 8))) as u8;
            }
            self.available -= take;
            bytes = later;
        }
    }

    /// Open a block that can hold the bytes of a work check and the
    /// padding byte after them.
    fn align(&mut self) {
        if self.absorbed + WORK_BYTES >= RATE {
            self.close();
        }
    }

    pub(super) fn check_work(&mut self, nonce: u64, bits: u32) -> bool {
        self.align();
        self.absorb(&nonce.to_le_bytes());
        self.absorb(&[bits as u8]);
        let mut word = [0; 8];
        self.squeeze(&mut word);
        u64::from_le_bytes(word).leading_zeros() >= bits
    }

    pub(super) fn grind(&mut self, bits: u32) -> u64 {
        self.align();
        // The closed block without the nonce.
        let at = self.absorbed;
        let mut base = self.state;
        xor_byte(&mut base, at + 8, bits as u8);
        xor_byte(&mut base, at + WORK_BYTES, SPONGE_SUFFIX);
        xor_byte(&mut base, RATE - 1, 0x80);
        let with = |nonce: u64| {
            let mut state = base;
            let shift = 8 * (at % 8);
            state[at / 8] ^= nonce << shift;
            if shift != 0 {
                state[at / 8 + 1] ^= nonce >> (64 - shift);
            }
            state
        };
        // Two states together. Four states together were slower in a
        // proof (105 ns against 83 ns for each try).
        // EXPERIMENT (engineering pass): the ranges of nonces run on the
        // threads of the pool. The result is the first nonce in rising
        // order, as before. A range starts at an even nonce.
        let nonce = super::parallel::first_hit(bits, |range| {
            range.step_by(2).find_map(|nonce: u64| {
                let (mut even, mut odd) = (with(nonce), with(nonce + 1));
                permute_two(&mut even, &mut odd);
                if even[0].leading_zeros() >= bits {
                    Some(nonce)
                } else {
                    (odd[0].leading_zeros() >= bits).then_some(nonce + 1)
                }
            })
        });
        let valid = self.check_work(nonce, bits);
        assert!(valid, "the nonce search and the work check agree");
        nonce
    }
}

/// EXPERIMENT (hash roles): counts and times of the native hash work of the
/// prover, for the trace.
pub(super) mod meter {
    use super::{AtomicU64, Relaxed};

    #[derive(Clone, Copy)]
    pub(in crate::plonk::bitz) enum Work {
        Leaves = 0,
        Nodes,
        Grinds,
    }

    const NAMES: [&str; 3] = ["leaves", "nodes", "nonce searches"];
    /// For each kind: calls, hashed bytes or tries, nanoseconds.
    static TOTALS: [[AtomicU64; 3]; 3] = [const { [const { AtomicU64::new(0) }; 3] }; 3];

    /// Add `calls` units with `amount` bytes or tries since `start`.
    pub(in crate::plonk::bitz) fn add(
        work: Work,
        calls: u64,
        amount: u64,
        start: std::time::Instant,
    ) {
        let totals = &TOTALS[work as usize];
        totals[0].fetch_add(calls, Relaxed);
        totals[1].fetch_add(amount, Relaxed);
        totals[2].fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    }

    /// Print the totals since the last report, and clear them.
    pub(in crate::plonk::bitz) fn report() {
        let trace = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
        for (name, totals) in NAMES.iter().zip(&TOTALS) {
            let [calls, amount, nanos] = [0, 1, 2].map(|i| totals[i].swap(0, Relaxed));
            if trace {
                eprintln!(
                    "hash_part {name} calls={calls} amount={amount} ms={:.3}",
                    nanos as f64 / 1e6
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::keccak_f1600;

    fn message(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed))
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_fast_permutations_match_the_permutation_of_the_circuit() {
        let mut state: State =
            std::array::from_fn(|lane| (lane as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        for _ in 0..4 {
            let mut expected = state;
            keccak_f1600(&mut expected);
            let mut portable = state;
            permute_portable(&mut portable);
            assert_eq!(portable, expected);
            let mut other: State = std::array::from_fn(|lane| !state[lane].rotate_left(7));
            let mut expected_other = other;
            keccak_f1600(&mut expected_other);
            let mut pair = state;
            permute_two(&mut pair, &mut other);
            assert_eq!((pair, other), (expected, expected_other));
            let mut four = [0u64, !0u64, 5, 9].map(|seed| -> State {
                std::array::from_fn(|lane| state[lane] ^ seed.rotate_left(lane as u32))
            });
            four[0] = state;
            let expected_four = four.map(|mut state| {
                keccak_f1600(&mut state);
                state
            });
            permute_four(&mut four);
            assert_eq!(four, expected_four);
            state = expected;
        }
    }

    #[test]
    fn sha3_256_matches_the_known_answers() {
        assert_eq!(
            hex(&sha3_256(b"")),
            "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
        );
        assert_eq!(
            hex(&sha3_256(b"abc")),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        assert_eq!(
            hex(&sha3_256(&[0xa3; 200])),
            "79f38adec5c20307a98ef76e8324afbfd46cfd81b22e3973c65fa1bd9de31787"
        );
        for len in [0, 1, 64, 135, 136, 137, 257, 272, 289, 500] {
            let (a, b) = (message(len, 1), message(len, 2));
            assert_eq!(
                sha3_256_two([&a, &b]),
                [sha3_256(&a), sha3_256(&b)],
                "{len}"
            );
            assert_eq!(permutations(len), (len as u64 + 1).div_ceil(RATE as u64));
        }
    }

    /// The sponge, written again from its rules on a state of bytes.
    struct Reference {
        state: [u8; 200],
        absorbed: usize,
        available: usize,
    }

    impl Reference {
        fn permute(&mut self) {
            let mut lanes: State = std::array::from_fn(|lane| {
                u64::from_le_bytes(self.state[8 * lane..][..8].try_into().unwrap())
            });
            keccak_f1600(&mut lanes);
            for (bytes, lane) in self.state.chunks_exact_mut(8).zip(lanes) {
                bytes.copy_from_slice(&lane.to_le_bytes());
            }
            self.absorbed = 0;
        }

        fn absorb(&mut self, bytes: &[u8]) {
            if !bytes.is_empty() {
                self.available = 0;
            }
            for byte in bytes {
                self.state[self.absorbed] ^= byte;
                self.absorbed += 1;
                if self.absorbed == RATE {
                    self.permute();
                }
            }
        }

        fn close(&mut self) {
            self.state[self.absorbed] ^= 0x1f;
            self.state[RATE - 1] ^= 0x80;
            self.permute();
            self.available = RATE;
        }

        fn squeeze(&mut self, len: usize) -> Vec<u8> {
            if self.available < len.min(RATE) {
                self.close();
            }
            let mut output = Vec::new();
            while output.len() < len {
                if self.available == 0 {
                    self.close();
                }
                output.push(self.state[RATE - self.available]);
                self.available -= 1;
            }
            output
        }
    }

    #[test]
    fn the_sponge_follows_its_rules() {
        let mut sponge = Sponge::new("sponge test");
        let mut reference = Reference {
            state: [0; 200],
            absorbed: 0,
            available: 0,
        };
        reference.absorb(b"sponge test");
        let mut seed = 0x1234_5678_9abc_def1u64;
        for step in 0..200 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = [0, 1, 8, 16, 32, 120, 135, 136, 137, 300][(seed % 10) as usize];
            if seed & 0x100 == 0 {
                let bytes = message(len, step as u8);
                sponge.absorb(&bytes);
                reference.absorb(&bytes);
            } else {
                let mut bytes = vec![0; len];
                sponge.squeeze(&mut bytes);
                assert_eq!(bytes, reference.squeeze(len), "step {step}");
            }
        }
    }

    #[test]
    fn a_work_check_is_one_step_and_the_search_agrees() {
        for (absorbed, bits) in [
            (0, 1),
            (5, 6),
            (100, 9),
            (117, 8),
            (118, 8),
            (119, 8),
            (126, 10),
            (127, 10),
            (135, 12),
            (300, 4),
        ] {
            let make = || {
                let mut sponge = Sponge::new("work test");
                sponge.absorb(&message(absorbed, 3));
                sponge
            };
            let mut prover = make();
            let nonce = prover.grind(bits);
            let mut verifier = make();
            assert!(verifier.check_work(nonce, bits));
            // The rules: close when the 9 bytes do not fit, absorb, read 8 bytes.
            let mut reference = Reference {
                state: [0; 200],
                absorbed: 0,
                available: 0,
            };
            reference.absorb(b"work test");
            reference.absorb(&message(absorbed, 3));
            if reference.absorbed + WORK_BYTES >= RATE {
                reference.close();
            }
            reference.absorb(&nonce.to_le_bytes());
            reference.absorb(&[bits as u8]);
            let word = reference.squeeze(8);
            assert!(u64::from_le_bytes(word.try_into().unwrap()).leading_zeros() >= bits);
            // The eight challenges after the check are in the same block.
            let (mut a, mut b) = ([0; 128], [0; 128]);
            prover.squeeze(&mut a);
            verifier.squeeze(&mut b);
            assert_eq!(a.to_vec(), reference.squeeze(128));
            assert_eq!(a, b);
            assert_eq!(reference.available, 0);
            // No smaller nonce passes.
            assert!((0..nonce).all(|other| !make().check_work(other, bits)));
        }
    }

    /// The speed of the permutation, one thread. Run it with
    /// `-- --ignored --nocapture sha3::tests::native_speed`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn native_speed() {
        let time = |name: &str, units: u64, work: &mut dyn FnMut()| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let start = std::time::Instant::now();
                work();
                best = best.min(start.elapsed().as_secs_f64() * 1e9 / units as f64);
            }
            println!("keccak_speed {name} ns={best:.1}");
        };
        const ROUNDS: u64 = 400_000;
        let mut a: State = std::array::from_fn(|lane| lane as u64);
        let mut b: State = std::array::from_fn(|lane| !(lane as u64));
        time("permutation, portable, one state", ROUNDS, &mut || {
            (0..ROUNDS).for_each(|_| permute_portable(&mut a));
        });
        time(
            "permutation, two states together, for each state",
            2 * ROUNDS,
            &mut || {
                (0..ROUNDS).for_each(|_| permute_two(&mut a, &mut b));
            },
        );
        let mut four = [a, b, a, b];
        time(
            "permutation, four states together, for each state",
            4 * ROUNDS,
            &mut || {
                (0..ROUNDS).for_each(|_| permute_four(&mut four));
            },
        );
        let rows = [message(257, 1), message(257, 2)];
        let mut sink = 0u8;
        time(
            "SHA3-256 of 257 bytes (a leaf), one at a time",
            ROUNDS,
            &mut || {
                (0..ROUNDS).for_each(|i| sink ^= sha3_256(&rows[(i & 1) as usize])[0]);
            },
        );
        time(
            "SHA3-256 of 257 bytes (a leaf), two together, for each",
            ROUNDS,
            &mut || {
                (0..ROUNDS / 2).for_each(|_| sink ^= sha3_256_two([&rows[0], &rows[1]])[1][0]);
            },
        );
        let nodes = [message(65, 3), message(65, 4)];
        time(
            "SHA3-256 of 65 bytes (a node), two together, for each",
            ROUNDS,
            &mut || {
                (0..ROUNDS / 2).for_each(|_| sink ^= sha3_256_two([&nodes[0], &nodes[1]])[1][0]);
            },
        );
        let key = blake3::derive_key("speed", b"key");
        let block = message(64, 5);
        time(
            "BLAKE3 keyed hash of 64 bytes (one compression)",
            ROUNDS,
            &mut || {
                (0..ROUNDS).for_each(|_| sink ^= blake3::keyed_hash(&key, &block).as_bytes()[0]);
            },
        );
        let row = message(256, 6);
        time(
            "BLAKE3 keyed hash of 256 bytes (a leaf)",
            ROUNDS,
            &mut || {
                (0..ROUNDS).for_each(|_| sink ^= blake3::keyed_hash(&key, &row).as_bytes()[0]);
            },
        );
        std::hint::black_box((sink, a, b));
    }
}
