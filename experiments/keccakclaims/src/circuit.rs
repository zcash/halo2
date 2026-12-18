//! EXPERIMENT (Keccak claims): the Keccak part of the verifier core as a
//! circuit part. The code is in `experiments/verifier/src/keccak.rs`: the
//! verifier circuit calls it in its core.

pub use verifier::keccak::{keccak_core, KeccakOut, Layer, DOMAIN};
