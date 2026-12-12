//! EXPERIMENT (first recursion): the claims of the verifier core as
//! plain values.
//!
//! An outer proof that verifies the core of an inner proof has the
//! claims of the inner proof as public values. The last verifier builds
//! the claims again from these values and runs `Key::settle`.
//!
//! `Key::claims_from_values` makes claims that no core has checked. They
//! mean something only when another proof binds them to a core.

use pasta_curves::pallas::Base as Fp;

use super::{Claims, GateClaim, PallasClaim, PallasValues};
use crate::plonk::bitz::{
    binary_field::F128,
    proof::{binary_sumcheck::deferred::GatePoint, Key},
};

/// The claim on the gate matrix. A field element is a `u128`: bit `i` is
/// the coefficient of X^i.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateClaimValues {
    /// The batch point of the gates.
    pub z: Vec<u128>,
    /// The point of the product sumcheck.
    pub rho: Vec<u128>,
    /// The challenge that joins the terminal claims.
    pub eta: u128,
    /// The point of the ring-switch sumcheck.
    pub point: Vec<u128>,
    /// The batch challenge of the binary claim.
    pub scale: u128,
    /// The claimed value of `scale` times the binary weights at `point`.
    pub value: u128,
    /// The claimed constant of the gate projection.
    pub constant: u128,
}

/// The claim on the Pallas matrix work of a key without lookups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PallasClaimValues {
    /// The batch point of the equations.
    pub tau: Vec<Fp>,
    /// The point of the product sumcheck.
    pub products: Vec<Fp>,
    /// The challenge that joins the terminal values.
    pub eta: Fp,
    /// The point of the bit sumcheck.
    pub bits: Vec<Fp>,
    /// The claimed batched constants of the equations.
    pub constant: Fp,
    /// The claimed value of the bit weights at the point.
    pub weight: Fp,
}

/// The claims of one proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimValues {
    /// The claim on the gate matrix.
    pub gates: Option<GateClaimValues>,
    /// The claim on the Pallas matrix work (switch `deferp`).
    pub pallas: Option<PallasClaimValues>,
}

impl Claims {
    /// The claims as plain values. `None` when the key has lookups.
    pub fn values(&self) -> Option<ClaimValues> {
        let bits = |values: &[F128]| values.iter().map(|value| value.bits()).collect();
        let gates = self.gates.as_ref().map(|claim| GateClaimValues {
            z: bits(&claim.gates.z),
            rho: bits(&claim.gates.rho),
            eta: claim.gates.eta.bits(),
            point: bits(&claim.point),
            scale: claim.scale.bits(),
            value: claim.value.bits(),
            constant: claim.constant.bits(),
        });
        let pallas = match &self.pallas {
            Some(claim) => {
                if claim.lookup_eta.is_some()
                    || !claim.lookups.is_empty()
                    || !claim.values.lookups.is_empty()
                {
                    return None;
                }
                Some(PallasClaimValues {
                    tau: claim.tau.clone(),
                    products: claim.products.clone(),
                    eta: claim.eta,
                    bits: claim.bits.clone(),
                    constant: claim.values.constant,
                    weight: claim.values.weight,
                })
            }
            None => None,
        };
        Some(ClaimValues { gates, pallas })
    }
}

impl Key {
    /// Claims on the matrices of this key from plain values. No core has
    /// checked them. `Key::settle` tells if they are true.
    pub fn claims_from_values(&self, values: &ClaimValues) -> Claims {
        let fields = |values: &[u128]| values.iter().copied().map(F128::from_bits).collect();
        Claims {
            gates: values.gates.as_ref().map(|claim| GateClaim {
                gates: GatePoint {
                    z: fields(&claim.z),
                    rho: fields(&claim.rho),
                    eta: F128::from_bits(claim.eta),
                },
                rows: None,
                exps: None,
                point: fields(&claim.point),
                scale: F128::from_bits(claim.scale),
                value: F128::from_bits(claim.value),
                constant: F128::from_bits(claim.constant),
                key: self.digest,
            }),
            pallas: values.pallas.as_ref().map(|claim| PallasClaim {
                tau: claim.tau.clone(),
                products: claim.products.clone(),
                eta: claim.eta,
                lookup_eta: None,
                lookups: Vec::new(),
                bits: claim.bits.clone(),
                values: PallasValues {
                    constant: claim.constant,
                    lookups: Vec::new(),
                    weight: claim.weight,
                },
            }),
        }
    }
}

/// EXPERIMENT (second level): the claim of a fold as plain values, for a
/// circuit that checks a fold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedClaimValues {
    /// The point of the gates.
    pub z: Vec<u128>,
    /// The point of the products.
    pub rho: Vec<u128>,
    /// The challenge that joins the three values of the gate matrices.
    pub eta: u128,
    /// The point of the bits, with one more coordinate for the constant.
    pub point: Vec<u128>,
    /// The claimed value of the extended weight vector at the point.
    pub value: u128,
    /// The point of the product rows: tau, r and eta.
    pub rows: Option<(Vec<u128>, Vec<u128>, u128)>,
}

impl super::FoldedClaim {
    /// The claim as plain values.
    pub fn values(&self) -> FoldedClaimValues {
        let bits = |values: &[F128]| values.iter().map(|value| value.bits()).collect();
        let claim = &self.0;
        FoldedClaimValues {
            z: bits(&claim.gates.z),
            rho: bits(&claim.gates.rho),
            eta: claim.gates.eta.bits(),
            point: bits(&claim.point),
            value: claim.value.bits(),
            rows: claim
                .rows
                .as_ref()
                .map(|rows| (bits(&rows.tau), bits(&rows.r), rows.eta.bits())),
        }
    }
}

impl Key {
    /// A folded claim on the matrices of this key from plain values. No
    /// fold check has made it. `Key::settle_folded` tells if it is true.
    pub fn folded_claim_from_values(&self, values: &FoldedClaimValues) -> super::FoldedClaim {
        let fields = |values: &[u128]| values.iter().copied().map(F128::from_bits).collect();
        super::FoldedClaim(
            crate::plonk::bitz::proof::binary_sumcheck::deferred::FoldedClaim {
                gates: GatePoint {
                    z: fields(&values.z),
                    rho: fields(&values.rho),
                    eta: F128::from_bits(values.eta),
                },
                rows: values.rows.as_ref().map(|(tau, r, eta)| {
                    crate::plonk::bitz::proof::gf_rows::deferred::RowPoint {
                        tau: fields(tau),
                        r: fields(r),
                        eta: F128::from_bits(*eta),
                    }
                }),
                point: fields(&values.point),
                value: F128::from_bits(values.value),
                key: self.digest,
            },
        )
    }
}
