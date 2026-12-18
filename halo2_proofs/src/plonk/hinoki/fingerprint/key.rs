//! The key as a file, for a model of the verifier that verifies with it.
//!
//! A Hinoki key holds the compiled circuit, which is far too large for a Lean fixture: hundreds of
//! megabytes for the Recovery circuit. Its digests are small, and a fixture carries them. The key
//! file carries what the digests hash, so that a model can load the key and check it against the
//! digests in a fixture:
//!
//! ```text
//! b"hinoki key v1\n"
//! the length of the key digest's input, in 8 bytes, little-endian, then that input
//! the length of the circuit digest's input, in 8 bytes, little-endian, then that input
//! ```
//!
//! The key digest is BLAKE3 in key derivation mode with the context
//! `"zcash/halo2-hinoki/key/v1"`, and its input is the length of the transcript domain in 8 bytes,
//! the domain, the circuit digest, the base-two logarithms of the numbers of rows and of bits of
//! the witness grid in one byte each, and the 6-byte frame of the opening parameters. The circuit
//! digest uses the context `"zcash/halo2-bitz/native-pallas-key/v1"`, and its input is the
//! compiled circuit, in the encoding that `relation_digest` in `proof/keygen.rs` writes.
//!
//! Everything else that the verifier takes from the key, the layouts of its reductions and the
//! parameters of each level of the opening, is a function of these two inputs.

use crate::plonk::hinoki::{
    proof::{CIRCUIT_DIGEST_CONTEXT, KEY_DIGEST_CONTEXT},
    HinokiKey,
};

/// The first bytes of a key file.
pub const KEY_FILE_MAGIC: &[u8] = b"hinoki key v1\n";

impl HinokiKey {
    /// The key as a file: what its two digests hash, each behind its length (see the module
    /// docs). It panics unless each input hashes to the key's digest, so a file exists only for
    /// inputs that are this key's.
    pub fn export_key(&self) -> Vec<u8> {
        let mut key = Vec::new();
        self.key_input(&mut key);
        assert_eq!(
            blake3::derive_key(KEY_DIGEST_CONTEXT, &key),
            self.key_digest(),
            "the key's input must hash to the key digest"
        );
        let mut circuit = Vec::new();
        self.circuit_input(&mut circuit);
        assert_eq!(
            blake3::derive_key(CIRCUIT_DIGEST_CONTEXT, &circuit),
            self.circuit_digest(),
            "the circuit's input must hash to the circuit digest"
        );
        let mut file = Vec::with_capacity(KEY_FILE_MAGIC.len() + 16 + key.len() + circuit.len());
        file.extend_from_slice(KEY_FILE_MAGIC);
        for input in [&key, &circuit] {
            file.extend_from_slice(&(input.len() as u64).to_le_bytes());
            file.extend_from_slice(input);
        }
        file
    }
}
