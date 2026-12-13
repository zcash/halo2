//! Circuit checks and their reductions to claims on the packed witness.

pub(in crate::plonk::hinoki) mod binary_sumcheck;
mod bit_sumcheck;
pub(super) mod fp64_bit_sumcheck;
mod indexed_lookup;
pub(in crate::plonk::hinoki) mod masked_pallas;
mod pallas_gate_sumcheck;
pub(super) mod sumcheck;
