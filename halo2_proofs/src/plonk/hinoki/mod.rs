//! Hinoki proves Pallas circuits with a packed bit witness and a BitZ + BEEP opening.
//!
//! The prover checks the compiled relation with sumcheck and opens the packed witness
//! using the BitZ GKR reduction and BEEP. This implementation is experimental
//! and needs a complete soundness and zero-knowledge analysis.

mod binary_field;
mod circuit;
mod digest_input;
#[cfg(feature = "unstable-hinoki-fingerprint")]
#[cfg_attr(docsrs, doc(cfg(feature = "unstable-hinoki-fingerprint")))]
pub mod fingerprint;
mod fp64_field;
mod instance;
mod pcs;
mod proof;
mod transcript;

pub use circuit::binary_circuit::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
pub use circuit::layout::CellAddress;
pub use circuit::synthesis::{advice_column_index, CircuitLayout};
pub use instance::{InstanceShape, InstanceValue};
pub use proof::{HinokiKey, HinokiProof, OpeningProfile};

use digest_input::DigestInput;
