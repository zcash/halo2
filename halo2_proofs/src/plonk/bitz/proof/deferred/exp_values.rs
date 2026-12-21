//! EXPERIMENT (exponent rows): the point of the exponent rows of a claim
//! as plain values.
//!
//! The claim of a key with exponent rows holds the challenges of its
//! exponent-row proof. An outer proof that verifies the core of such a
//! proof has them as public values, after the values of `ClaimValues`.

use super::Claims;
use crate::plonk::bitz::{
    binary_field::F128,
    proof::{gf_exp::ExpPoint, Key},
};

/// The challenges of the exponent-row proof of a claim. A field element
/// is a `u128`: bit `i` is the coefficient of X^i.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpClaimValues {
    /// The batch point of the rows.
    pub tau: Vec<u128>,
    /// The point of the leaf claim: the row index, then the 7 coordinates
    /// of the bit index.
    pub leaf: Vec<u128>,
    /// The challenge that joins the root claim and the leaf claim.
    pub eta: u128,
}

impl Claims {
    /// The point of the exponent rows of the claim on the gate matrix.
    /// `None` for a key without exponent rows.
    pub fn exp_values(&self) -> Option<ExpClaimValues> {
        let bits = |values: &[F128]| values.iter().map(|value| value.bits()).collect();
        let exps = self.gates.as_ref()?.exps.as_ref()?;
        Some(ExpClaimValues {
            tau: bits(&exps.tau),
            leaf: bits(&exps.leaf),
            eta: exps.eta.bits(),
        })
    }

    /// Set the point of the exponent rows of the claim on the gate
    /// matrix. No core has checked it. `Key::settle` tells if the claims
    /// are true.
    pub fn with_exp_values(mut self, exps: &ExpClaimValues) -> Self {
        let fields = |values: &[u128]| values.iter().copied().map(F128::from_bits).collect();
        if let Some(claim) = &mut self.gates {
            claim.exps = Some(ExpPoint {
                tau: fields(&exps.tau),
                leaf: fields(&exps.leaf),
                eta: F128::from_bits(exps.eta),
            });
        }
        self
    }
}

impl Key {
    /// Number of exponent rows over GF(2^128) of the circuit.
    pub fn gf_exp_count(&self) -> usize {
        self.relation.binary.gf_exps.rows.len()
    }
}
