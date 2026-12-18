//! EXPERIMENT (Keccak claims): the Keccak point of a claim as plain values.
//!
//! The claim of a key with Keccak permutations holds the challenges of its
//! Keccak proof and the open equations on the linear layer of Keccak. An
//! outer proof that verifies the core of such a proof has them as public
//! values, after the values of `ClaimValues`.

use super::Claims;
use crate::plonk::bitz::{
    binary_field::F128,
    proof::{
        keccak::deferred::{KeccakPoint, LayerClaim},
        Key,
    },
};

/// One open equation on the linear layer of Keccak. A field element is a
/// `u128`: bit `i` is the coefficient of X^i.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeccakLayerValues {
    /// The round of the constant of the equation.
    pub round: usize,
    /// The point on the state cube: z, then x, then y.
    pub point: Vec<u128>,
    /// The point of the sumcheck: z, then y.
    pub dense: Vec<u128>,
    /// The coefficient of each x.
    pub lanes: [u128; 5],
    /// The value of the equation.
    pub value: u128,
}

/// The challenges of the Keccak proof of a claim, and its open equations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeccakClaimValues {
    /// The point of the claim on the output bits: the permutation index,
    /// then the state cube.
    pub output: [Vec<u128>; 2],
    /// The point of the claim on the input bits.
    pub input: [Vec<u128>; 2],
    /// The challenge that joins the two claims.
    pub eta: u128,
    /// The open equations, from round 22 down to round 0.
    pub layers: Vec<KeccakLayerValues>,
}

impl Claims {
    /// The Keccak point of the claim on the gate matrix. `None` for a key
    /// without Keccak permutations.
    pub fn keccak_values(&self) -> Option<KeccakClaimValues> {
        KeccakClaimValues::of(self.gates.as_ref()?.keccak.as_ref()?)
    }
}

impl KeccakClaimValues {
    /// The plain values of a point of a proof.
    pub(in crate::plonk::bitz::proof) fn of(keccak: &KeccakPoint) -> Option<Self> {
        let bits = |values: &Vec<F128>| values.iter().map(|value| value.bits()).collect();
        Some(KeccakClaimValues {
            output: keccak.output.each_ref().map(bits),
            input: keccak.input.each_ref().map(bits),
            eta: keccak.eta.bits(),
            layers: keccak
                .layers
                .iter()
                .map(|layer| {
                    Some(KeccakLayerValues {
                        round: layer.round?,
                        point: bits(&layer.point),
                        dense: bits(&layer.dense),
                        lanes: layer.lanes.map(|lane| lane.bits()),
                        value: layer.value.bits(),
                    })
                })
                .collect::<Option<_>>()?,
        })
    }
}

impl Key {
    /// Number of Keccak permutations of the circuit.
    pub fn keccak_count(&self) -> usize {
        self.relation.binary.keccak.len()
    }

    /// Add the Keccak point to claims from plain values (the result of
    /// `Key::claims_from_values` or of `Key::claims_from_values_with_rows`).
    /// No core has checked the claims. `Key::settle` tells if they are true.
    pub fn claims_with_keccak(&self, mut claims: Claims, keccak: &KeccakClaimValues) -> Claims {
        let fields = |values: &Vec<u128>| values.iter().copied().map(F128::from_bits).collect();
        if let Some(claim) = &mut claims.gates {
            claim.keccak = Some(KeccakPoint {
                output: keccak.output.each_ref().map(fields),
                input: keccak.input.each_ref().map(fields),
                eta: F128::from_bits(keccak.eta),
                layers: keccak
                    .layers
                    .iter()
                    .map(|layer| LayerClaim {
                        round: Some(layer.round),
                        point: fields(&layer.point),
                        dense: fields(&layer.dense),
                        lanes: layer.lanes.map(F128::from_bits),
                        value: F128::from_bits(layer.value),
                    })
                    .collect(),
            });
        }
        claims
    }
}
