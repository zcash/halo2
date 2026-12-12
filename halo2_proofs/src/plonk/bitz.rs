//! Experimental BitZ + BEEP prover over the Pallas base field.
//!
//! The prover checks the compiled relation with sumcheck and opens the packed witness
//! using the BitZ GKR reduction and BEEP. This implementation is for synthetic
//! witnesses and needs a complete soundness and zero-knowledge analysis.
//!
//! Upstream retired this path in `07f9a8d5`, `5723e47c` and `ef10e505`: the
//! GF(2^128) BEEP opening, its clear and masked profiles, the three-fold integer
//! opening and LogUp. This branch keeps it as a separate module, because the
//! recursion is built on it. The module [`super::hinoki`] does not change.

mod binary_field;
mod circuit;
mod counters;
mod fp64_field;
mod instance;
/// EXPERIMENT (prover memory): the heap probe.
pub mod memprobe;
/// EXPERIMENT (engineering pass): parallel helpers with serial results.
mod parallel;
mod pcs;
mod proof;
/// EXPERIMENT (recursion): native verifier parts for the gadget tests.
pub mod recursion_api;
/// EXPERIMENT (hash roles): native SHA3 for the tree and the transcript.
mod sha3;
mod transcript;

pub use circuit::binary_circuit::gf::{gf128_mul, GfLinear, GfRowError, GfWord};
pub use circuit::binary_circuit::keccak::{keccak_f1600, KeccakError};
pub use circuit::binary_circuit::{
    BinaryCircuit, BinaryCircuitBuilder, BinaryWire, CircuitCounts, XorAssignError,
};
pub use circuit::layout::CellAddress;
pub use circuit::synthesis::{advice_column_index, CircuitLayout};
pub use instance::{InstanceShape, InstanceValue};
/// EXPERIMENT (Pallas fold): the fold of the claims on the Pallas matrix work.
pub use proof::deferred::pallas_fold::{
    FoldedPallasClaim, FoldedPallasValues, PallasFoldError, PallasFoldInput, PallasFoldProof,
};
/// EXPERIMENT (random start claim): the failure of a start claim.
pub use proof::deferred::start_claim::StartClaimError;
pub use proof::deferred::{Claims, DeferError, FoldInput, FoldProof, FoldedClaim};
pub use proof::fp64_proof::{Fp64Key, Fp64Proof};
#[doc(hidden)]
pub use proof::fp64_proof::{Fp64Key as AkitaKey, Fp64Proof as AkitaProof};
pub use proof::{Key, OpeningProfile, Proof};
