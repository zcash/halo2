//! Domain-separated BLAKE3 transcripts for the circuit and its opening.

use super::binary_field::F128;
#[cfg(feature = "unstable-hinoki-fingerprint")]
use super::fingerprint::capture;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(super) mod blake3_neon;

pub(super) struct Blake3Transcript(
    blake3::Hasher,
    /// The handle of this transcript in the capture that is recording, if one is.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    Option<usize>,
);

impl Blake3Transcript {
    pub(super) fn new() -> Self {
        Self::with_domain("Halo2 BitZ circuit proof v1")
    }

    pub(super) fn with_domain(domain: &str) -> Self {
        Self(
            blake3::Hasher::new_derive_key(domain),
            #[cfg(feature = "unstable-hinoki-fingerprint")]
            capture::transcript(domain),
        )
    }

    /// Feed the hasher. A capture that is recording gets the same bytes.
    fn feed(&mut self, bytes: &[u8]) {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::feed(self.1, bytes);
        self.0.update(bytes);
    }

    pub(super) fn absorb_slice(&mut self, message: &[u8]) {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::absorb(self.1, message.len());
        self.feed(&[0]);
        self.feed(&(message.len() as u64).to_le_bytes());
        self.feed(message);
    }

    pub(super) fn fill_sampling_bytes(&mut self, bytes: &mut [u8]) {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::sample(self.1, bytes.len());
        self.feed(&[1]);
        self.feed(&(bytes.len() as u64).to_le_bytes());
        self.0.finalize_xof().fill(bytes);
        self.feed(bytes);
    }

    /// The handle of this transcript in the capture that is recording, if one is.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    pub(super) fn capture_handle(&self) -> Option<usize> {
        self.1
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
            (0..)
                .find(|&nonce| Self::valid_work(&seed, nonce, bits))
                .unwrap()
        });
        debug_assert!(Self::valid_work(&seed, nonce, bits));
        self.absorb_slice(&nonce.to_le_bytes());
        nonce
    }

    pub(super) fn check_work(&mut self, nonce: u64, bits: u32) -> Option<()> {
        let digest = self.0.finalize();
        let seed = Self::work_seed(digest.as_bytes(), bits);
        let accepted = Self::valid_work(&seed, nonce, bits);
        // One event stands for the whole check, so the nonce's own event is left out.
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        let _event = capture::work(
            self.1,
            bits,
            nonce,
            digest.as_bytes(),
            || {
                *seed
                    .clone()
                    .update(&nonce.to_le_bytes())
                    .finalize()
                    .as_bytes()
            },
            accepted,
        );
        accepted.then(|| {
            self.absorb_slice(&nonce.to_le_bytes());
        })
    }
}
