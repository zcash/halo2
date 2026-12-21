//! Domain-separated BLAKE3 transcripts for the circuit and its opening.

use super::binary_field::F128;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
pub(super) mod blake3_neon;

pub(super) struct Blake3Transcript(blake3::Hasher);

// Keep the staging buffer at 12.5 KiB even for large opening weight tables.
const FIELDS_PER_BATCH: usize = 512;

const HEADER_LEN: usize = 1 + size_of::<u64>();

// Each absorbed value starts with the absorb marker and its byte length.
// The batched path can reuse the same header for every field.
fn absorb_header(len: usize) -> [u8; HEADER_LEN] {
    let mut header = [0; HEADER_LEN];
    header[1..].copy_from_slice(&(len as u64).to_le_bytes());
    header
}

impl Blake3Transcript {
    pub(super) fn new() -> Self {
        Self::with_domain("Halo2 BitZ circuit proof v1")
    }

    pub(super) fn with_domain(domain: &str) -> Self {
        Self(blake3::Hasher::new_derive_key(domain))
    }

    pub(super) fn absorb_slice(&mut self, message: &[u8]) {
        self.0.update(&absorb_header(message.len())).update(message);
    }

    /// Equivalent to a separate `absorb_slice` for each field, in order.
    pub(super) fn absorb_fields(&mut self, fields: &[F128]) {
        if fields.len() < FIELDS_PER_BATCH {
            for field in fields {
                self.absorb_slice(&field.to_bytes());
            }
            return;
        }

        // Reuse each field's absorb marker and length across batches. Only the
        // payload changes. Hash just the populated frames of the final batch.
        const FIELD_LEN: usize = size_of::<F128>();
        let mut frame = [0; HEADER_LEN + FIELD_LEN];
        frame[..HEADER_LEN].copy_from_slice(&absorb_header(FIELD_LEN));
        let mut frames = vec![frame; FIELDS_PER_BATCH];
        for chunk in fields.chunks(FIELDS_PER_BATCH) {
            let used = &mut frames[..chunk.len()];
            for (frame, field) in used.iter_mut().zip(chunk) {
                frame[HEADER_LEN..].copy_from_slice(&field.to_bytes());
            }
            self.0.update(used.as_flattened());
        }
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
            (0..)
                .find(|&nonce| Self::valid_work(&seed, nonce, bits))
                .unwrap()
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

/// Gathers short writes so that the hasher compresses whole blocks at a time.
/// The digest is that of the same bytes written directly.
pub(in crate::plonk::hinoki) struct BufferedHasher<'a> {
    hash: &'a mut blake3::Hasher,
    pending: Vec<u8>,
}

impl<'a> BufferedHasher<'a> {
    const FLUSH_BYTES: usize = 1 << 22;

    pub(in crate::plonk::hinoki) fn new(hash: &'a mut blake3::Hasher) -> Self {
        Self {
            hash,
            pending: Vec::with_capacity(Self::FLUSH_BYTES + 64),
        }
    }

    #[inline]
    pub(in crate::plonk::hinoki) fn update(&mut self, bytes: &[u8]) -> &mut Self {
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= Self::FLUSH_BYTES {
            self.flush();
        }
        self
    }

    /// Write a large block without copying it.
    pub(in crate::plonk::hinoki) fn update_block(&mut self, bytes: &[u8]) {
        self.flush();
        #[cfg(feature = "multicore")]
        self.hash.update_rayon(bytes);
        #[cfg(not(feature = "multicore"))]
        self.hash.update(bytes);
    }

    /// The hasher, with every byte written so far.
    pub(in crate::plonk::hinoki) fn hasher(&mut self) -> &mut blake3::Hasher {
        self.flush();
        self.hash
    }

    fn flush(&mut self) {
        #[cfg(feature = "multicore")]
        self.hash.update_rayon(&self.pending);
        #[cfg(not(feature = "multicore"))]
        self.hash.update(&self.pending);
        self.pending.clear();
    }
}

impl Drop for BufferedHasher<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn individual_absorption_keeps_marker_and_little_endian_byte_length() {
        let mut transcript = Blake3Transcript::with_domain("test absorption");
        let mut expected = blake3::Hasher::new_derive_key("test absorption");
        for message in [&[][..], &[7; 16], &[9; 257]] {
            transcript.absorb_slice(message);
            expected.update(&[0]);
            expected.update(&(message.len() as u64).to_le_bytes());
            expected.update(message);
        }
        assert_eq!(transcript.0.finalize(), expected.finalize());
    }

    // Captured at e450c865 by absorbing 513 individual little-endian fields.
    #[test]
    fn batched_fields_match_original_challenges() {
        let mut transcript = Blake3Transcript::new();
        let fields: Vec<_> = (0..513).map(F128::from_bits).collect();
        transcript.absorb_fields(&fields);
        assert_eq!(
            transcript.fields(4),
            [
                0xf6bbf69fd8265d55f1dc4701a9e93a3e,
                0x944fcccc2fde56154315f73e5d831db8,
                0x9f4629c21bb3f2842353a73a9376c4a7,
                0xa2783f282b2f97d471af07edc476f4ef,
            ]
            .map(F128::from_bits)
        );
    }

    #[test]
    fn batched_fields_preserve_individual_frames_and_challenges() {
        let batch = FIELDS_PER_BATCH;
        for len in [
            0,
            1,
            batch - 1,
            batch,
            batch + 1,
            2 * batch,
            2 * batch + 7,
            1 << 17,
        ] {
            let fields: Vec<_> = (0..len)
                .map(|i| F128::from_bits((i as u128).wrapping_mul(u128::MAX / 37)))
                .collect();
            let mut individual = Blake3Transcript::new();
            let mut batched = Blake3Transcript::new();
            individual.absorb_slice(b"before");
            batched.absorb_slice(b"before");
            for field in &fields {
                individual.absorb_slice(&field.to_bytes());
            }
            batched.absorb_fields(&fields);
            assert_eq!(individual.0.finalize(), batched.0.finalize());
            individual.absorb_slice(b"after");
            batched.absorb_slice(b"after");
            assert_eq!(individual.fields(4), batched.fields(4));
        }
    }
}
