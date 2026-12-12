//! EXPERIMENT (row claims): the row point of a claim as plain values.
//!
//! The claim of a key with product rows holds the challenges of its
//! product-row proof. An outer proof that verifies the core of such a
//! proof has them as public values, after the values of `ClaimValues`.

use super::{recursion_api::ClaimValues, Claims};
use crate::plonk::bitz::{
    binary_field::F128,
    proof::{gf_rows::deferred::RowPoint, Key},
};

/// The challenges of the product-row proof of a claim. A field element is
/// a `u128`: bit `i` is the coefficient of X^i.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowClaimValues {
    /// The batch point of the rows.
    pub tau: Vec<u128>,
    /// The point of the row sumcheck.
    pub r: Vec<u128>,
    /// The challenge that joins the three terminal claims.
    pub eta: u128,
}

impl Claims {
    /// The row point of the claim on the gate matrix. `None` for a key
    /// without product rows.
    pub fn row_values(&self) -> Option<RowClaimValues> {
        let bits = |values: &[F128]| values.iter().map(|value| value.bits()).collect();
        let rows = self.gates.as_ref()?.rows.as_ref()?;
        Some(RowClaimValues {
            tau: bits(&rows.tau),
            r: bits(&rows.r),
            eta: rows.eta.bits(),
        })
    }
}

impl Key {
    /// Number of product rows over GF(2^128) of the circuit.
    pub fn gf_row_count(&self) -> usize {
        self.relation.binary.gf_rows.rows.len()
    }

    /// `Key::claims_from_values` for a key with product rows. No core has
    /// checked the claims. `Key::settle` tells if they are true.
    pub fn claims_from_values_with_rows(
        &self,
        values: &ClaimValues,
        rows: &RowClaimValues,
    ) -> Claims {
        let fields = |values: &[u128]| values.iter().copied().map(F128::from_bits).collect();
        let mut claims = self.claims_from_values(values);
        if let Some(claim) = &mut claims.gates {
            claim.rows = Some(RowPoint {
                tau: fields(&rows.tau),
                r: fields(&rows.r),
                eta: F128::from_bits(rows.eta),
            });
        }
        claims
    }
}
