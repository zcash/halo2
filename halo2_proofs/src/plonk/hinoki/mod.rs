//! Hinoki proves Pallas circuits with a packed bit witness and a BitZ + BEEP opening.
//!
//! The prover checks the compiled relation with sumcheck and opens the packed witness
//! using the BitZ GKR reduction and BEEP. This implementation is experimental
//! and needs a complete soundness and zero-knowledge analysis.

mod binary_field;
mod circuit;
mod fp64_field;
mod instance;
mod pcs;
mod proof;
pub(crate) mod transcript;

pub use crate::circuit::binary::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
pub use instance::{InstanceShape, InstanceValue};
pub use pcs::QueriedRows;
pub use proof::{
    ArithmeticCost, BinaryCost, CircuitCost, CommitmentCost, HinokiKey, HinokiProof,
    OpeningProfile, ProofSize,
};
