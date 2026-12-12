//! EXPERIMENT (verifier prep, V): operation counters for one verification.
//!
//! The cargo feature `unstable-bitz-counters` turns the counters on. Without
//! the feature, each function in this file is empty and each type has no
//! size, so the calls cost nothing.
//!
//! `Key::verify` clears the counters when it starts. When the environment
//! variable `HALO2_BITZ_COUNT` is set, it prints one line for each phase
//! when it ends.
//!
//! # What a count means
//!
//! - `gf_mul`: products in GF(2^128). This includes each product that a
//!   `ProductSum` adds before its one reduction.
//! - `gf_sq`: squarings in GF(2^128).
//! - `gf_inv`: inversions in GF(2^128). The products and the squarings
//!   inside an inversion are in `gf_inv_ops`, not in `gf_mul` or `gf_sq`.
//! - `fp_mul`, `fp_sq`, `fp_inv`: the same for the Pallas base field. These
//!   need the feature `unstable-bitz-counters-pallas` and a patched
//!   `pasta_curves` (see `experiments/README.md`). The patch counts the `*`
//!   operators, `Field::square`, the steps of `pow_vartime` and the
//!   inversions. The inherent `Fp::square` is a `const fn` and cannot count,
//!   so each of its five callers in the verifier calls `fp_square` here. A
//!   change of representation (bytes or integers to `Fp` and back) is not a
//!   multiplication in these counts.
//! - `hash_*`: calls of the BLAKE3 compression function, by purpose.
//! - `fq_mul`: products in the Akita base field (the prime `2^64 - 59`). A
//!   product in the quadratic extension is three of them. A product of an
//!   element with a public digit of 20 bits also counts as one.
//! - `prime_mul`: products modulo a prime of 64 bits that the transcript
//!   gives (the fingerprints of the Akita bridge): the residues of the
//!   Pallas coefficients and the steps of the primality tests.
//! - `prime_tests`: the candidates that the verifier tests for primality.
//!
//! A table read and an XOR are not products. The verifier does some linear
//! maps over GF(2) with tables (`BitLinearMap`). They are not in the counts.
//!
//! # How the compressions are counted
//!
//! The `blake3` crate has no counter. This file computes the count from the
//! input lengths with the rules of BLAKE3:
//!
//! - A block has 64 bytes. A chunk has 1,024 bytes. An input of `L` bytes
//!   has `B = max(1, ceil(L / 64))` blocks and `C = max(1, ceil(L / 1024))`
//!   chunks. One hash of `L` bytes with an output of at most 64 bytes costs
//!   `B + C - 1` compressions: one for each block and one for each parent
//!   node of the chunk tree.
//! - A transcript is one long input. The verifier takes an output from it
//!   many times. For an input that continues, a compression is final when
//!   more input cannot change it: each block but the last one, and each
//!   parent node whose two subtrees are complete. Their number at length
//!   `L` is `(B - 1) + (C - 1 - popcount(C - 1))`.
//! - An output at length `L` costs `1 + popcount(C - 1)` more compressions:
//!   the last block, and the merges along the right edge of the tree. An
//!   output longer than 64 bytes costs one more for each 64 bytes after
//!   the first 64.
//! - The key of a derive-key hasher is a constant for each domain text. Its
//!   two compressions are not in the counts.

#[cfg(feature = "unstable-bitz-counters")]
pub(super) use enabled::*;

#[cfg(not(feature = "unstable-bitz-counters"))]
pub(super) use disabled::*;

/// The part of the verifier that an operation belongs to.
#[cfg_attr(not(feature = "unstable-bitz-counters"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// The Pallas transcript start and the batch of the equations.
    PallasBatch = 0,
    /// The Pallas gate and lookup reductions and their projections.
    PallasGates,
    /// The Pallas bit sumcheck and the bit weights at its point.
    PallasBits,
    /// The binary gate sumcheck and its projection on the witness.
    BinaryGates,
    /// The integer folds: row digits, row images, sums, recomposition.
    Lift,
    /// The GKR rounds of the product trees and their mask checks.
    Gkr,
    /// The batch of the claims, the bit sumcheck and the trace packing.
    RingSwitch,
    /// BEEP: all work on the dense public weight vector.
    BeepWeights,
    /// BEEP: transcript, claims, row folds, Merkle paths, final product.
    Beep,
    /// Tables that do not depend on the proof or on the relation.
    Constants,
    /// EXPERIMENT (first recursion, SHA3): the sumcheck of the product
    /// rows over GF(2^128) and its projection on the witness.
    GfRows,
    /// EXPERIMENT (first recursion, SHA3): the Keccak GKR and the weights
    /// of its two claims on the bits.
    Keccak,
    /// EXPERIMENT (Keccak claims): the weights of the linear layer of
    /// Keccak at the end of each layer of the GKR.
    KeccakLayers,
    /// EXPERIMENT (exponent rows): the GKR of the exponent rows over
    /// GF(2^128) and its projection on the witness.
    GfExp,
    /// EXPERIMENT (upstream merge 3): the Akita bit sumcheck over the
    /// small field and the bit weights at its point.
    AkitaBits,
}

/// The purpose of a BLAKE3 compression.
#[cfg_attr(not(feature = "unstable-bitz-counters"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hash {
    /// Absorb a message or draw a challenge.
    Transcript = 0,
    /// Check a proof of work.
    Grinding,
    /// Hash an opened row to a Merkle leaf.
    MerkleLeaf,
    /// Hash two Merkle nodes.
    MerkleNode,
    /// The stream that places the pads of the compact mask.
    MixerStream,
}

/// EXPERIMENT (recursion transcript): an event of a transcript. The events
/// give the accounting of the transcript compressions.
#[cfg_attr(not(feature = "unstable-bitz-counters"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    /// A call that absorbs a message.
    Absorbs = 12,
    /// The bytes of the absorbed messages, without frames.
    AbsorbBytes,
    /// A call that draws challenge bytes.
    Squeezes,
    /// The drawn challenge bytes.
    SqueezeBytes,
    /// The transcript compressions that make an output.
    OutputCompressions,
    /// A check of a proof of work.
    WorkChecks,
}

#[cfg(feature = "unstable-bitz-counters")]
mod enabled {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

    use super::{Event, Hash, Phase};

    const PHASES: [(Phase, &str); 15] = [
        (Phase::PallasBatch, "pallas_batch"),
        (Phase::PallasGates, "pallas_gates"),
        (Phase::PallasBits, "pallas_bits"),
        (Phase::BinaryGates, "binary_gates"),
        (Phase::Lift, "lift"),
        (Phase::Gkr, "gkr"),
        (Phase::RingSwitch, "ring_switch"),
        (Phase::BeepWeights, "beep_weights"),
        (Phase::Beep, "beep"),
        (Phase::Constants, "constants"),
        (Phase::GfRows, "gf_rows"),
        (Phase::Keccak, "keccak"),
        (Phase::KeccakLayers, "keccak_layers"),
        (Phase::GfExp, "gf_exp"),
        (Phase::AkitaBits, "akita_bits"),
    ];
    const KINDS: [&str; 21] = [
        "gf_mul",
        "gf_sq",
        "gf_inv",
        "gf_inv_ops",
        "fp_mul",
        "fp_sq",
        "fp_inv",
        "hash_transcript",
        "hash_grinding",
        "hash_leaf",
        "hash_node",
        "hash_mixer",
        "tx_absorbs",
        "tx_absorb_bytes",
        "tx_squeezes",
        "tx_squeeze_bytes",
        "tx_output_compressions",
        "work_checks",
        "fq_mul",
        "prime_mul",
        "prime_tests",
    ];
    const GF_MUL: usize = 0;
    const GF_SQ: usize = 1;
    const GF_INV: usize = 2;
    const GF_INV_OPS: usize = 3;
    const FP: usize = 4;
    const HASH: usize = 7;
    const FQ_MUL: usize = 18;
    const PRIME_MUL: usize = 19;
    const PRIME_TESTS: usize = 20;

    static COUNTS: [[AtomicU64; KINDS.len()]; PHASES.len()] =
        [const { [const { AtomicU64::new(0) }; KINDS.len()] }; PHASES.len()];
    static PHASE: AtomicUsize = AtomicUsize::new(Phase::Constants as usize);
    static INVERSION: AtomicBool = AtomicBool::new(false);
    static GRINDING: AtomicBool = AtomicBool::new(false);
    /// EXPERIMENT (Keccak GKR): with `HALO2_BITZ_IO`, print each absorb and
    /// each output of a transcript, for `experiments/sponge_counts.py`.
    static IO: AtomicBool = AtomicBool::new(false);
    static ONE_HASH: AtomicBool = AtomicBool::new(false);

    fn io(event: std::fmt::Arguments<'_>) {
        if IO.load(Relaxed) && !ONE_HASH.load(Relaxed) {
            println!("bitz_io {event}");
        }
    }
    static PALLAS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

    #[inline(always)]
    fn add(kind: usize, count: u64) {
        COUNTS[PHASE.load(Relaxed)][kind].fetch_add(count, Relaxed);
    }

    #[cfg(feature = "unstable-bitz-counters-pallas")]
    fn pallas_totals() -> [u64; 3] {
        pasta_curves::opcount::fp()
    }

    #[cfg(not(feature = "unstable-bitz-counters-pallas"))]
    fn pallas_totals() -> [u64; 3] {
        [0; 3]
    }

    /// Give the Pallas operations since the last call to the current phase.
    fn flush_pallas() {
        for ((last, total), kind) in PALLAS.iter().zip(pallas_totals()).zip(FP..) {
            add(kind, total - last.swap(total, Relaxed));
        }
    }

    /// Restores the phase of the caller when it goes out of scope.
    pub(in crate::plonk::bitz) struct Scope(usize);

    impl Drop for Scope {
        fn drop(&mut self) {
            flush_pallas();
            PHASE.store(self.0, Relaxed);
        }
    }

    /// Count in `phase` until the result goes out of scope.
    pub(in crate::plonk::bitz) fn enter(phase: Phase) -> Scope {
        flush_pallas();
        Scope(PHASE.swap(phase as usize, Relaxed))
    }

    /// Count in `phase` from now on.
    pub(in crate::plonk::bitz) fn phase(phase: Phase) {
        std::mem::forget(enter(phase));
    }

    /// Count in `phase` during `work`.
    pub(in crate::plonk::bitz) fn scope<T>(phase: Phase, work: impl FnOnce() -> T) -> T {
        let _scope = enter(phase);
        work()
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn gf_mul() {
        let kind = if INVERSION.load(Relaxed) {
            GF_INV_OPS
        } else {
            GF_MUL
        };
        add(kind, 1);
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn gf_square() {
        let kind = if INVERSION.load(Relaxed) {
            GF_INV_OPS
        } else {
            GF_SQ
        };
        add(kind, 1);
    }

    /// Count one call of the inherent `Fp::square`. That function is a
    /// `const fn`, so the patched `pasta_curves` cannot count it.
    #[inline(always)]
    pub(in crate::plonk::bitz) fn fp_square() {
        if cfg!(feature = "unstable-bitz-counters-pallas") {
            add(FP + 1, 1);
        }
    }

    /// EXPERIMENT (upstream merge 3): products in the Akita base field.
    #[inline(always)]
    pub(in crate::plonk::bitz) fn fq_mul(count: u64) {
        add(FQ_MUL, count);
    }

    /// EXPERIMENT (upstream merge 3): one product modulo a fingerprint prime.
    #[inline(always)]
    pub(in crate::plonk::bitz) fn prime_mul() {
        add(PRIME_MUL, 1);
    }

    /// EXPERIMENT (upstream merge 3): one candidate of the prime search.
    #[inline(always)]
    pub(in crate::plonk::bitz) fn prime_test() {
        add(PRIME_TESTS, 1);
    }

    /// Count one inversion. Its inner operations go to `gf_inv_ops`.
    pub(in crate::plonk::bitz) fn gf_inverse<T>(work: impl FnOnce() -> T) -> T {
        add(GF_INV, 1);
        INVERSION.store(true, Relaxed);
        let result = work();
        INVERSION.store(false, Relaxed);
        result
    }

    pub(in crate::plonk::bitz) fn compressions(purpose: Hash, count: u64) {
        let purpose = if GRINDING.load(Relaxed) && purpose == Hash::Transcript {
            Hash::Grinding
        } else {
            purpose
        };
        add(HASH + purpose as usize, count);
    }

    /// Count an event of a transcript. A work check hides the events of
    /// the transcript calls inside it.
    pub(in crate::plonk::bitz) fn event(event: Event, count: u64) {
        if event == Event::WorkChecks || !GRINDING.load(Relaxed) {
            add(event as usize, count);
        }
    }

    /// Change a count by a signed amount. The chained transcript moves a
    /// compression between two purposes with this.
    pub(in crate::plonk::bitz) fn adjust(purpose: Hash, count: i64) {
        add(HASH + purpose as usize, count as u64);
    }

    /// Count the transcript compressions of `work` as a check of a proof of work.
    pub(in crate::plonk::bitz) fn grinding<T>(work: impl FnOnce() -> T) -> T {
        GRINDING.store(true, Relaxed);
        let result = work();
        GRINDING.store(false, Relaxed);
        result
    }

    /// The compressions of one hash of `len` bytes with a short output.
    pub(in crate::plonk::bitz) fn one_hash(purpose: Hash, len: usize) {
        ONE_HASH.store(true, Relaxed);
        let mut stream = Stream::new();
        stream.absorb(purpose, len);
        stream.output(purpose, 32);
        ONE_HASH.store(false, Relaxed);
    }

    fn blocks(len: u64) -> u64 {
        len.div_ceil(64).max(1)
    }

    fn chunks(len: u64) -> u64 {
        len.div_ceil(1024).max(1)
    }

    /// The compressions that more input cannot change, at length `len`.
    fn settled(len: u64) -> u64 {
        let complete = chunks(len) - 1;
        blocks(len) - 1 + complete - u64::from(complete.count_ones())
    }

    /// The length of one BLAKE3 input that continues.
    #[derive(Clone, Copy)]
    pub(in crate::plonk::bitz) struct Stream(u64);

    impl Stream {
        pub(in crate::plonk::bitz) fn new() -> Self {
            Self(0)
        }

        pub(in crate::plonk::bitz) fn absorb(&mut self, purpose: Hash, len: usize) {
            io(format_args!("a {len}"));
            let next = self.0 + len as u64;
            compressions(purpose, settled(next) - settled(self.0));
            self.0 = next;
        }

        pub(in crate::plonk::bitz) fn output(&self, purpose: Hash, len: usize) {
            let work = purpose == Hash::Grinding || GRINDING.load(Relaxed);
            io(format_args!(
                "o {} {len}",
                if work { "work" } else { "challenge" }
            ));
            let merges = u64::from((chunks(self.0) - 1).count_ones());
            let more = (len as u64).div_ceil(64).max(1) - 1;
            compressions(purpose, 1 + merges + more);
            if purpose == Hash::Transcript {
                event(Event::OutputCompressions, 1 + merges + more);
            }
        }
    }

    /// Clear the counters at the start of a verification.
    pub(in crate::plonk::bitz) fn start() {
        flush_pallas();
        for kind in COUNTS.iter().flatten() {
            kind.store(0, Relaxed);
        }
        PHASE.store(Phase::PallasBatch as usize, Relaxed);
        IO.store(std::env::var_os("HALO2_BITZ_IO").is_some(), Relaxed);
        io(format_args!("start"));
    }

    /// Print the counters at the end of a verification.
    pub(in crate::plonk::bitz) fn finish(accepted: bool) {
        report("verify", accepted);
    }

    /// EXPERIMENT (deferred claims): print the counters of the step `label`.
    pub(in crate::plonk::bitz) fn report(label: &str, accepted: bool) {
        flush_pallas();
        PHASE.store(Phase::Constants as usize, Relaxed);
        if std::env::var_os("HALO2_BITZ_COUNT").is_none() {
            return;
        }
        println!("bitz_count {label} accepted={accepted}");
        let mut total = [0u64; KINDS.len()];
        let line = |name: &str, counts: &[u64; KINDS.len()]| {
            let fields: Vec<_> = KINDS
                .iter()
                .zip(counts)
                .map(|(kind, count)| format!("{kind}={}", *count as i64))
                .collect();
            println!("bitz_count phase={name} {}", fields.join(" "));
        };
        for ((_, name), counts) in PHASES.iter().zip(&COUNTS) {
            let counts = std::array::from_fn(|kind| counts[kind].load(Relaxed));
            for (sum, count) in total.iter_mut().zip(counts) {
                *sum = sum.wrapping_add(count);
            }
            line(name, &counts);
        }
        line("total", &total);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Compare the model with the count of blocks and parent nodes of
        /// one BLAKE3 hash, and check that a split input gives the same sum.
        #[test]
        fn stream_counts_follow_the_blake3_rules() {
            let one_hash = |len: u64| settled(len) + 1 + u64::from((chunks(len) - 1).count_ones());
            for (len, expected) in [
                (0, 1),
                (1, 1),
                (64, 1),
                (65, 2),
                (1024, 16),
                (1025, 18),
                (2048, 33),
                (2049, 35),
                (3072, 50),
                (3_276_800, 54_399),
            ] {
                assert_eq!(one_hash(len), expected, "len={len}");
                assert_eq!(blocks(len) + chunks(len) - 1, expected);
            }
            for len in [1, 63, 64, 65, 1023, 1024, 1025, 5000] {
                for split in [0, 1, 64, 1000] {
                    if split <= len {
                        assert_eq!(
                            settled(split) + (settled(len) - settled(split)),
                            settled(len)
                        );
                    }
                }
            }
        }
    }
}

#[cfg(not(feature = "unstable-bitz-counters"))]
mod disabled {
    use super::{Event, Hash, Phase};

    pub(in crate::plonk::bitz) struct Scope;

    #[inline(always)]
    pub(in crate::plonk::bitz) fn enter(_: Phase) -> Scope {
        Scope
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn phase(_: Phase) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn scope<T>(_: Phase, work: impl FnOnce() -> T) -> T {
        work()
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn gf_mul() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn gf_square() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn fp_square() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn fq_mul(_: u64) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn prime_mul() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn prime_test() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn gf_inverse<T>(work: impl FnOnce() -> T) -> T {
        work()
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn compressions(_: Hash, _: u64) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn event(_: Event, _: u64) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn adjust(_: Hash, _: i64) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn grinding<T>(work: impl FnOnce() -> T) -> T {
        work()
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn one_hash(_: Hash, _: usize) {}

    #[derive(Clone, Copy)]
    pub(in crate::plonk::bitz) struct Stream;

    impl Stream {
        #[inline(always)]
        pub(in crate::plonk::bitz) fn new() -> Self {
            Self
        }

        #[inline(always)]
        pub(in crate::plonk::bitz) fn absorb(&mut self, _: Hash, _: usize) {}

        #[inline(always)]
        pub(in crate::plonk::bitz) fn output(&self, _: Hash, _: usize) {}
    }

    #[inline(always)]
    pub(in crate::plonk::bitz) fn start() {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn finish(_: bool) {}

    #[inline(always)]
    pub(in crate::plonk::bitz) fn report(_: &str, _: bool) {}
}
