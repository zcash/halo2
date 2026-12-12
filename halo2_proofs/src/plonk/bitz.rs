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
mod pcs;
mod proof;
/// EXPERIMENT (recursion): native verifier parts for the gadget tests.
pub mod recursion_api;
mod transcript;

pub use circuit::binary_circuit::gf::{gf128_mul, GfLinear, GfRowError, GfWord};
pub use circuit::binary_circuit::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
pub use circuit::layout::CellAddress;
pub use circuit::synthesis::{advice_column_index, CircuitLayout};
pub use instance::{InstanceShape, InstanceValue};
pub use proof::deferred::{Claims, DeferError, FoldInput, FoldProof, FoldedClaim};
pub use proof::fp64_proof::{Fp64Key, Fp64Proof};
#[doc(hidden)]
pub use proof::fp64_proof::{Fp64Key as AkitaKey, Fp64Proof as AkitaProof};
pub use proof::{Key, OpeningProfile, Proof};
