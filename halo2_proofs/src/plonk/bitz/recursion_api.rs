//! EXPERIMENT (recursion): public access to parts of the native verifier.
//!
//! The gadgets of `experiments/recursion` compare their outputs with these
//! functions. Each function calls the code that the verifier runs. Field
//! elements are `u128` values: bit `i` is the coefficient of X^i.

pub use super::pcs::recursion_api::*;
pub use super::proof::recursion_api::*;

use super::{binary_field::F128, transcript::Blake3Transcript};

/// The transcript of the verifier.
pub struct NativeTranscript(pub(super) Blake3Transcript);

impl std::fmt::Debug for NativeTranscript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeTranscript")
    }
}

impl NativeTranscript {
    /// The transcript of the circuit proof.
    pub fn new() -> Self {
        Self(Blake3Transcript::new())
    }

    /// A transcript with the given domain string.
    pub fn with_domain(domain: &str) -> Self {
        Self(Blake3Transcript::with_domain(domain))
    }

    /// EXPERIMENT (recursion transcript): a transcript with a chained
    /// state (switch `rtx`) and the given domain string.
    pub fn chained(domain: &str) -> Self {
        Self(Blake3Transcript::with_mode(domain, true))
    }

    /// EXPERIMENT (hash roles): a transcript as one Keccak sponge (switch
    /// `sha3t`) with the given domain string.
    pub fn sponge(domain: &str) -> Self {
        Self(Blake3Transcript::with_kind(
            domain,
            crate::plonk::bitz::transcript::Kind::Sponge,
        ))
    }

    /// Draw the bits of a query position.
    pub fn position(&mut self) -> usize {
        self.0.position()
    }

    /// Absorb one message with its tag and its length.
    pub fn absorb(&mut self, message: &[u8]) {
        self.0.absorb_slice(message);
    }

    /// Squeeze bytes. The transcript absorbs them again.
    pub fn fill(&mut self, bytes: &mut [u8]) {
        self.0.fill_sampling_bytes(bytes);
    }

    /// Squeeze one element of GF(2^128).
    pub fn field(&mut self) -> u128 {
        self.0.field().bits()
    }

    /// Find and absorb a nonce for the work of the opening.
    pub fn grind(&mut self, bits: u32) -> u64 {
        self.0.grind(bits)
    }

    /// Check and absorb a nonce for the work of the opening.
    pub fn check_work(&mut self, nonce: u64, bits: u32) -> bool {
        self.0.check_work(nonce, bits).is_some()
    }
}

impl Default for NativeTranscript {
    fn default() -> Self {
        Self::new()
    }
}

/// The values eq(point, j) for each index j.
pub fn equality_table(point: &[u128]) -> Vec<u128> {
    let point: Vec<_> = point.iter().copied().map(F128::from_bits).collect();
    super::binary_field::equality_table(&point)
        .into_iter()
        .map(F128::bits)
        .collect()
}

/// The inverse of a nonzero element of GF(2^128). Zero gives `None`.
pub fn gf128_inverse(value: u128) -> Option<u128> {
    (value != 0).then(|| F128::from_bits(value).inverse().bits())
}
