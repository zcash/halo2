//! EXPERIMENT (first recursion): a circuit that verifies a Hinoki proof.
//!
//! The inner statement is a small hash statement (`inner`). The module
//! `map` gives the place of each value in the proof bytes. The circuit
//! (`core`) reads the proof bytes as private input wires and runs the
//! checks of `Key::verify_core`.

pub mod beep;
pub mod child;
pub mod closed;
pub mod core;
pub mod dual;
pub mod exps;
pub mod fold;
pub mod inner;
pub mod keccak;
pub mod lift;
pub mod line;
pub mod map;
pub mod outer;
pub mod pallas;
pub mod pfold;
pub mod step;
