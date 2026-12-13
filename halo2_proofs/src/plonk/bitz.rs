//! Experimental BitZ + BEEP prover over the Pallas base field.
//!
//! The prover checks the relation with sumcheck and opens the packed witness
//! using the BitZ GKR reduction and BEEP. This implementation is for synthetic
//! witnesses and needs a complete soundness and zero-knowledge analysis.

mod binary_field;
mod circuit;
mod pcs;
mod proof;
mod transcript;

pub use proof::{Key, OpeningProfile};
