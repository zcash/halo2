//! EXPERIMENT (deferred claims): the terminal claim of the factored
//! sumcheck without the projection on the slots.

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use super::{Layout, Proof};

impl Layout {
    /// The value that `project` returns: the terminal values of the proof
    /// with the powers of `eta`. `project_factors` gives the same powers.
    pub(in crate::plonk::bitz::proof) fn terminal_claim(&self, proof: &Proof, eta: Fp) -> Fp {
        let mut claim = Fp::ZERO;
        let mut power = Fp::ONE;
        let degrees = self.groups.iter().map(|group| group.degree).sum::<usize>();
        for value in &proof.values[..degrees.min(proof.values.len())] {
            power *= eta;
            claim += *value * power;
        }
        claim
    }
}
