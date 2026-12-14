//! Domain-separated BLAKE3 transcripts for the circuit and its opening.

use super::{
    binary_field::F128,
    counters::{self, Event, Hash, Stream},
    sha3::{
        meter::{self, Work},
        Sponge,
    },
};

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(super) mod blake3_neon;

/// The domain of the circuit transcript.
const CIRCUIT_DOMAIN: &str = "Halo2 BitZ circuit proof v1";

/// The second field is the input length, for the counters.
pub(super) struct Blake3Transcript(Mode, Stream);

// The running hasher stays inline, as before the second mode.
#[allow(clippy::large_enum_variant)]
enum Mode {
    /// One running hash of all earlier bytes.
    Running(blake3::Hasher),
    /// EXPERIMENT (recursion transcript): a chained state of 32 bytes.
    Chained(Box<Chain>),
    /// EXPERIMENT (hash roles): one Keccak sponge, with the step format of
    /// the chained state.
    Sponge(Box<Sponge>),
}

/// EXPERIMENT (hash roles): the format of a transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Running,
    Chained,
    Sponge,
}

/// EXPERIMENT (recursion transcript, switch `rtx`): a transcript with a
/// chained state of 32 bytes. Each compression is one BLAKE3 keyed hash of
/// at most 64 bytes. The key is the state.
///
/// A step is the list of the bytes that the transcript absorbs between two
/// outputs. The transcript cuts a step into blocks of at most 64 bytes.
///
/// - A block that is not the last block of its step:
///   `state = keyed_hash(state, block)`, the 32-byte hash.
/// - The last block of a step: `out = keyed_hash(state, block)` with a long
///   output. Bytes 32 to 63 of `out` are the next state. Bytes 0 to 31 and
///   the bytes from 64 are the challenge bytes of the step, in this order.
/// - The first state is `derive_key(domain, "chained transcript v1")`.
/// - A work check absorbs the nonce (8 bytes) and the bit count (1 byte) as
///   the last bytes of a step. The first 8 challenge bytes of that step, as
///   a little-endian integer, must have `bits` leading zeros. When the
///   open block cannot hold these 9 bytes, the block closes first. So the
///   search for a nonce costs one compression for each try.
///
/// The transcript does not frame a message with a tag or a length. The
/// length of each message is fixed by the key and by earlier challenges.
/// Bytes that the transcript absorbs after its last output cost nothing.
struct Chain {
    state: [u8; 32],
    /// The open block of the open step.
    block: [u8; BLOCK],
    len: usize,
    /// The blocks of the open step that are already in the state. The
    /// counters get them when the step closes.
    settled: u64,
    /// The challenge bytes of the last step. `None` while a step is open.
    output: Option<Output>,
}

struct Output {
    /// Bytes 0 to 31 of the output.
    head: [u8; 32],
    /// The output from byte 64.
    tail: blake3::OutputReader,
    /// The number of challenge bytes that are read.
    read: usize,
    /// The number of these bytes that a work check reads first.
    work: usize,
    /// The output compressions after the first, as given to the counters
    /// for the transcript and for the work.
    counted: [i64; 2],
}

const BLOCK: usize = 64;
/// A work check absorbs the nonce and the bit count.
const WORK_BYTES: usize = 9;
/// A work check reads this number of challenge bytes.
const WORK_WORD: usize = 8;

impl Chain {
    fn new(domain: &str) -> Self {
        Self {
            state: blake3::derive_key(domain, b"chained transcript v1"),
            block: [0; BLOCK],
            len: 0,
            settled: 0,
            output: None,
        }
    }

    /// Move the open block into the state. More bytes of the step follow.
    fn settle(&mut self) {
        self.state = *blake3::keyed_hash(&self.state, &self.block[..self.len]).as_bytes();
        self.len = 0;
        self.settled += 1;
    }

    fn absorb(&mut self, mut message: &[u8]) {
        if message.is_empty() {
            return;
        }
        self.output = None;
        while !message.is_empty() {
            if self.len == BLOCK {
                self.settle();
            }
            let take = (BLOCK - self.len).min(message.len());
            self.block[self.len..self.len + take].copy_from_slice(&message[..take]);
            self.len += take;
            message = &message[take..];
        }
    }

    /// Close the step. Return the number of its compressions.
    fn close(&mut self) -> u64 {
        let mut tail = blake3::Hasher::new_keyed(&self.state)
            .update(&self.block[..self.len])
            .finalize_xof();
        let mut first = [0; BLOCK];
        tail.fill(&mut first);
        let (head, state) = first.split_at(32);
        self.state.copy_from_slice(state);
        self.output = Some(Output {
            head: head.try_into().unwrap(),
            tail,
            read: 0,
            work: 0,
            counted: [0; 2],
        });
        self.len = 0;
        let compressions = std::mem::take(&mut self.settled) + 1;
        counters::compressions(Hash::Transcript, compressions);
        compressions
    }

    fn squeeze(&mut self, bytes: &mut [u8]) {
        if self.output.is_none() {
            self.close();
        }
        let output = self.output.as_mut().unwrap();
        let start = output.read.min(output.head.len());
        let from_head = bytes.len().min(output.head.len() - start);
        let (first, rest) = bytes.split_at_mut(from_head);
        first.copy_from_slice(&output.head[start..start + from_head]);
        output.tail.fill(rest);
        output.read += bytes.len();
        if cfg!(feature = "unstable-bitz-counters") {
            // The first 32 bytes come with the step. Each next 64 bytes
            // cost one compression. The work word shifts the other bytes.
            let more = |bytes: usize| bytes.saturating_sub(32).div_ceil(BLOCK) as i64;
            let plain = more(output.read - output.work.min(output.read));
            let counted = [plain, more(output.read) - plain];
            counters::adjust(Hash::Transcript, counted[0] - output.counted[0]);
            counters::adjust(Hash::Grinding, counted[1] - output.counted[1]);
            output.counted = counted;
        }
    }

    /// Open the last block of a step that ends with a work check.
    fn align(&mut self) {
        if self.len + WORK_BYTES > BLOCK {
            self.settle();
        }
    }

    fn check_work(&mut self, nonce: u64, bits: u32) -> bool {
        // Without the work check, the open step has this number of
        // compressions. A step with no bytes can read more of the last output.
        let fresh = self.settled == 0 && self.output.is_none();
        let plain = self.settled + u64::from(self.len > 0 || fresh);
        self.align();
        self.absorb(&nonce.to_le_bytes());
        self.absorb(&[bits as u8]);
        let extra = (self.close() - plain) as i64;
        counters::adjust(Hash::Transcript, -extra);
        counters::adjust(Hash::Grinding, extra);
        self.output.as_mut().unwrap().work = WORK_WORD;
        let mut word = [0; WORK_WORD];
        self.squeeze(&mut word);
        u64::from_le_bytes(word).leading_zeros() >= bits
    }

    fn grind(&mut self, bits: u32) -> u64 {
        self.align();
        let at = self.len;
        let mut block = [0; BLOCK];
        block[..at].copy_from_slice(&self.block[..at]);
        block[at + WORK_WORD] = bits as u8;
        let len = at + WORK_BYTES;
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        let batched = (4..=32)
            .contains(&bits)
            .then(|| blake3_neon::first_keyed_nonce(&self.state, &block, at, len, bits));
        #[cfg(not(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        )))]
        let batched = None;
        // The portable search also gives ranges of nonces to the threads of
        // the pool. The result is the first nonce in rising order.
        let nonce = batched.unwrap_or_else(|| {
            let key = self.state;
            super::parallel::first_hit(bits, |range| {
                let mut block = block;
                range.into_iter().find(|nonce: &u64| {
                    block[at..at + WORK_WORD].copy_from_slice(&nonce.to_le_bytes());
                    let mut word = [0; WORK_WORD];
                    blake3::Hasher::new_keyed(&key)
                        .update(&block[..len])
                        .finalize_xof()
                        .fill(&mut word);
                    u64::from_le_bytes(word).leading_zeros() >= bits
                })
            })
        });
        let valid = self.check_work(nonce, bits);
        assert!(valid, "the nonce search and the work check agree");
        nonce
    }
}

impl Blake3Transcript {
    pub(super) fn new() -> Self {
        Self::with_domain(CIRCUIT_DOMAIN)
    }

    pub(super) fn with_domain(domain: &str) -> Self {
        Self(
            Mode::Running(blake3::Hasher::new_derive_key(domain)),
            Stream::new(),
        )
    }

    /// EXPERIMENT (recursion transcript): the transcript of the circuit
    /// proof. `chained` selects the chained state.
    pub(super) fn circuit(chained: bool) -> Self {
        Self::with_mode(CIRCUIT_DOMAIN, chained)
    }

    /// EXPERIMENT (recursion transcript): `chained` selects the chained state.
    pub(super) fn with_mode(domain: &str, chained: bool) -> Self {
        if chained {
            Self(Mode::Chained(Box::new(Chain::new(domain))), Stream::new())
        } else {
            Self::with_domain(domain)
        }
    }

    /// EXPERIMENT (hash roles): a transcript of the given format.
    pub(super) fn with_kind(domain: &str, kind: Kind) -> Self {
        match kind {
            Kind::Running => Self::with_domain(domain),
            Kind::Chained => Self::with_mode(domain, true),
            Kind::Sponge => Self(Mode::Sponge(Box::new(Sponge::new(domain))), Stream::new()),
        }
    }

    /// EXPERIMENT (hash roles): the circuit transcript of the given format.
    pub(super) fn circuit_kind(kind: Kind) -> Self {
        match kind {
            Kind::Sponge => Self::with_kind(CIRCUIT_DOMAIN, kind),
            Kind::Running | Kind::Chained => Self::circuit(kind == Kind::Chained),
        }
    }

    /// The transcript has the step format: a work check is a part of the
    /// step that absorbs the nonce. The sponge has this format too.
    pub(super) fn is_chained(&self) -> bool {
        matches!(self.0, Mode::Chained(_) | Mode::Sponge(_))
    }

    pub(super) fn absorb_slice(&mut self, message: &[u8]) {
        counters::event(Event::Absorbs, 1);
        counters::event(Event::AbsorbBytes, message.len() as u64);
        match &mut self.0 {
            Mode::Running(hasher) => {
                self.1.absorb(Hash::Transcript, 9 + message.len());
                hasher
                    .update(&[0])
                    .update(&(message.len() as u64).to_le_bytes())
                    .update(message);
            }
            Mode::Chained(chain) => chain.absorb(message),
            Mode::Sponge(sponge) => sponge.absorb(message),
        }
    }

    pub(super) fn fill_sampling_bytes(&mut self, bytes: &mut [u8]) {
        counters::event(Event::Squeezes, 1);
        counters::event(Event::SqueezeBytes, bytes.len() as u64);
        match &mut self.0 {
            Mode::Running(hasher) => {
                hasher
                    .update(&[1])
                    .update(&(bytes.len() as u64).to_le_bytes());
                hasher.finalize_xof().fill(bytes);
                hasher.update(bytes);
                self.1.absorb(Hash::Transcript, 9);
                self.1.output(Hash::Transcript, bytes.len());
                self.1.absorb(Hash::Transcript, bytes.len());
            }
            Mode::Chained(chain) => chain.squeeze(bytes),
            Mode::Sponge(sponge) => sponge.squeeze(bytes),
        }
    }

    pub(super) fn field(&mut self) -> F128 {
        let mut bytes = [0; 16];
        self.fill_sampling_bytes(&mut bytes);
        F128::from_bytes(bytes)
    }

    pub(super) fn fields(&mut self, count: usize) -> Vec<F128> {
        (0..count).map(|_| self.field()).collect()
    }

    /// Draw the bits of a query position. The caller keeps the low bits.
    /// EXPERIMENT (recursion transcript): the chained state draws 4 bytes.
    pub(super) fn position(&mut self) -> usize {
        if self.is_chained() {
            let mut bytes = [0; 4];
            self.fill_sampling_bytes(&mut bytes);
            u32::from_le_bytes(bytes) as usize
        } else {
            self.field().bits() as usize
        }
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
        // EXPERIMENT (hash roles): count the tries and the time for the trace.
        let start = std::time::Instant::now();
        let nonce = self.search(bits);
        meter::add(Work::Grinds, 1, nonce + 1, start);
        nonce
    }

    fn search(&mut self, bits: u32) -> u64 {
        let hasher = match &mut self.0 {
            Mode::Running(hasher) => hasher,
            Mode::Chained(chain) => return chain.grind(bits),
            Mode::Sponge(sponge) => return sponge.grind(bits),
        };
        let digest = hasher.finalize();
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
        // The portable search also gives ranges of nonces to the threads of
        // the pool. The result is the first nonce in rising order.
        let nonce = batched.unwrap_or_else(|| {
            super::parallel::first_hit(bits, |range| {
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
        counters::event(Event::WorkChecks, 1);
        let hasher = match &mut self.0 {
            Mode::Running(hasher) => hasher,
            Mode::Chained(chain) => return chain.check_work(nonce, bits).then_some(()),
            Mode::Sponge(sponge) => return sponge.check_work(nonce, bits).then_some(()),
        };
        // The digest of the transcript, then one hash of the digest, the
        // bit count and the nonce.
        self.1.output(Hash::Grinding, 32);
        counters::one_hash(Hash::Grinding, 32 + 4 + 8);
        let seed = Self::work_seed(hasher.finalize().as_bytes(), bits);
        Self::valid_work(&seed, nonce, bits).then(|| {
            self.absorb_slice(&nonce.to_le_bytes());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chained transcript, written again from its rules with the plain
    /// BLAKE3 functions.
    struct Reference {
        state: [u8; 32],
    }

    impl Reference {
        fn new(domain: &str) -> Self {
            Self {
                state: blake3::derive_key(domain, b"chained transcript v1"),
            }
        }

        /// One step: its bytes, then `output` challenge bytes.
        fn step(&mut self, mut bytes: &[u8], output: usize) -> Vec<u8> {
            while bytes.len() > BLOCK {
                self.state = *blake3::keyed_hash(&self.state, &bytes[..BLOCK]).as_bytes();
                bytes = &bytes[BLOCK..];
            }
            let mut out = vec![0; BLOCK + output];
            blake3::Hasher::new_keyed(&self.state)
                .update(bytes)
                .finalize_xof()
                .fill(&mut out);
            self.state.copy_from_slice(&out[32..BLOCK]);
            let mut challenge = out[..32].to_vec();
            challenge.extend_from_slice(&out[BLOCK..]);
            challenge.truncate(output);
            challenge
        }
    }

    fn message(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    fn squeeze(transcript: &mut Blake3Transcript, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        transcript.fill_sampling_bytes(&mut bytes);
        bytes
    }

    #[test]
    fn chained_transcript_follows_its_rules() {
        let mut transcript = Blake3Transcript::with_mode("chained test", true);
        let mut reference = Reference::new("chained test");
        assert!(transcript.is_chained());
        // Steps of many lengths, with outputs of many lengths. Each step
        // absorbs its bytes in two calls: a step has no message frames.
        for (i, (len, output)) in [
            (0, 16),
            (32, 16),
            (64, 32),
            (65, 33),
            (128, 64),
            (200, 100),
            (1, 0),
            (4096, 624),
            (63, 4),
        ]
        .into_iter()
        .enumerate()
        {
            let bytes = message(len, i as u8);
            let (first, second) = bytes.split_at(len / 3);
            transcript.absorb_slice(first);
            transcript.absorb_slice(second);
            // Read the output in two parts.
            let mut challenge = squeeze(&mut transcript, output / 2);
            challenge.extend(squeeze(&mut transcript, output - output / 2));
            assert_eq!(challenge, reference.step(&bytes, output), "step {i}");
        }
        // A field element is 16 challenge bytes. A position is 4 bytes.
        transcript.absorb_slice(b"last");
        let challenge = reference.step(b"last", 20);
        assert_eq!(transcript.field().to_bytes()[..], challenge[..16]);
        assert_eq!(
            transcript.position(),
            u32::from_le_bytes(challenge[16..].try_into().unwrap()) as usize
        );
    }

    #[test]
    fn chained_transcript_binds_messages_and_step_limits() {
        let run = |steps: &[&[u8]]| {
            let mut transcript = Blake3Transcript::with_mode("chained test", true);
            for step in steps {
                transcript.absorb_slice(step);
                squeeze(&mut transcript, 16);
            }
            squeeze(&mut transcript, 16)
        };
        let block = message(64, 1);
        let other = message(64, 2);
        let joined = [&block[..], &other[..]].concat();
        let base = run(&[&block, &other]);
        // Another domain, a changed byte, and a moved step limit.
        let mut domain = Blake3Transcript::with_mode("chained test 2", true);
        domain.absorb_slice(&block);
        assert_ne!(squeeze(&mut domain, 16), run(&[&block]));
        let mut changed = other.clone();
        changed[63] ^= 1;
        assert_ne!(run(&[&block, &changed]), base);
        assert_ne!(run(&[&joined]), base);
        assert_ne!(run(&[&joined, &[]]), base);
        assert_ne!(run(&[&block[..32], &joined[32..]]), base);
        // The same steps give the same challenge.
        assert_eq!(run(&[&block, &other]), base);
    }

    #[test]
    fn chained_work_is_part_of_the_step() {
        // The open block has `len % 64` bytes before the nonce.
        for len in [0usize, 16, 32, 55, 56, 64, 100, 192, 4096] {
            for bits in [0u32, 2, 5, 10, 14] {
                let start = || {
                    let mut transcript = Blake3Transcript::with_mode("chained work test", true);
                    transcript.absorb_slice(b"start");
                    squeeze(&mut transcript, 16);
                    transcript.absorb_slice(&message(len, bits as u8));
                    transcript
                };
                let mut prover = start();
                let nonce = prover.grind(bits);
                let mut verifier = start();
                assert!(verifier.check_work(nonce, bits).is_some());
                let challenge = squeeze(&mut prover, 40);
                assert_eq!(squeeze(&mut verifier, 40), challenge);

                // The rules: the nonce and the bit count end the step. A
                // block that cannot hold them closes first.
                let mut reference = Reference::new("chained work test");
                reference.step(b"start", 16);
                let mut bytes = message(len, bits as u8);
                if !len.is_multiple_of(BLOCK) && len % BLOCK + WORK_BYTES > BLOCK {
                    let (blocks, last) = bytes.split_at(len - len % BLOCK);
                    let mut state = reference.state;
                    for block in blocks.chunks(BLOCK).chain([last]) {
                        state = *blake3::keyed_hash(&state, block).as_bytes();
                    }
                    reference.state = state;
                    bytes.clear();
                }
                bytes.extend_from_slice(&nonce.to_le_bytes());
                bytes.push(bits as u8);
                let output = reference.step(&bytes, 48);
                let word = u64::from_le_bytes(output[..8].try_into().unwrap());
                assert!(word.leading_zeros() >= bits);
                assert_eq!(output[8..], challenge[..]);

                // Another bit count gives another step.
                let mut other = start();
                if other.check_work(nonce, bits + 1).is_some() {
                    assert_ne!(squeeze(&mut other, 40), challenge);
                }
            }
        }
        // A nonce without the work fails.
        let mut transcript = Blake3Transcript::with_mode("chained work test", true);
        let failures = (0..64u64)
            .filter(|&nonce| {
                let mut transcript = Blake3Transcript::with_mode("chained work test", true);
                transcript.check_work(nonce, 12).is_none()
            })
            .count();
        assert!(failures >= 60);
        let nonce = transcript.grind(12);
        assert!(Blake3Transcript::with_mode("chained work test", true)
            .check_work(nonce, 12)
            .is_some());
    }

    /// A measurement, not a check: print the time of one try of the nonce
    /// search in each format. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn work_search_speed() {
        const BITS: u32 = 16;
        for (name, chained, len) in [
            ("running", false, 32),
            ("chained", true, 32),
            ("chained, nonce in its own block", true, 64),
        ] {
            let start = std::time::Instant::now();
            let mut tries = 0;
            for search in 0..64 {
                let mut transcript = Blake3Transcript::with_mode("work speed test", chained);
                transcript.absorb_slice(&message(len, search));
                // The search starts at zero. So the nonce plus one is the
                // number of tries.
                tries += transcript.grind(BITS) + 1;
            }
            println!(
                "work_search format={name} tries={tries} ns_per_try={:.1}",
                start.elapsed().as_secs_f64() * 1e9 / tries as f64
            );
        }
    }

    #[test]
    fn running_transcript_is_the_default() {
        let mut default = Blake3Transcript::with_domain("mode test");
        let mut running = Blake3Transcript::with_mode("mode test", false);
        let mut chained = Blake3Transcript::with_mode("mode test", true);
        assert!(!default.is_chained() && !running.is_chained());
        for transcript in [&mut default, &mut running, &mut chained] {
            transcript.absorb_slice(b"message");
        }
        let challenge = squeeze(&mut default, 16);
        assert_eq!(squeeze(&mut running, 16), challenge);
        assert_ne!(squeeze(&mut chained, 16), challenge);
    }
}
