//! Experimental BitZ + BEEP prover over the Pallas base field.
//!
//! The prover checks the compiled relation with sumcheck and opens the packed witness
//! using the BitZ GKR reduction and BEEP. This implementation is for synthetic
//! witnesses and needs a complete soundness and zero-knowledge analysis.

mod akita;
mod binary_field;
mod circuit;
mod instance;
mod pcs;
mod proof;
mod tanuki;
mod transcript;

pub use circuit::binary::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
pub use circuit::layout::CellAddress;
pub use circuit::synthesis::{advice_column_index, CircuitLayout};
pub use instance::{InstanceShape, InstanceValue};
pub use proof::akita::{AkitaKey, AkitaProof};
pub use proof::tanuki::{TanukiKey, TanukiProof};
pub use proof::{Key, OpeningProfile, Proof};
pub use tanuki::{TanukiWordBuilder, TanukiWordCircuit};
