//! Where the inputs of the key's digests go.

/// A sink for the bytes that a digest of the key hashes: a BLAKE3 hasher, or, to export those
/// bytes, a list of them. The functions that serialize the key write through this, so the two
/// cannot diverge.
pub(crate) trait DigestInput {
    /// Append `bytes` to the input.
    fn update(&mut self, bytes: &[u8]) -> &mut Self;
}

impl DigestInput for blake3::Hasher {
    fn update(&mut self, bytes: &[u8]) -> &mut Self {
        blake3::Hasher::update(self, bytes)
    }
}

#[cfg(feature = "unstable-hinoki-fingerprint")]
impl DigestInput for Vec<u8> {
    fn update(&mut self, bytes: &[u8]) -> &mut Self {
        self.extend_from_slice(bytes);
        self
    }
}
