//! The round checks of the sumchecks of the verifier, over GF(2^128) words.
//!
//! Formats of the native code (field GF(2^128)):
//! - quadratic `[c0, c2]`: `replay` in `proof/sumcheck.rs` (bit gates, GF
//!   rows), `message_round` in `pcs/ring_switch.rs`, the fold polynomial in
//!   `pcs/beep.rs`. The round polynomial has degree 2.
//! - GKR `[endpoint, high]`: `reduce_round` in `pcs/gkr.rs`. The summand is
//!   `eq * L * R` (degree 3). The sent polynomial `q` has degree 2 and the
//!   claim is `(1 + y) q(0) + y q(1)`.
//! - the end of a GKR layer: `finish_layer` in `pcs/gkr.rs`.
//!
//! The sumchecks over the Pallas field (`replay` with Pallas elements,
//! `factored_sumcheck.rs`, `lookup.rs`) are not here: they need the Pallas
//! side of the circuit.

use halo2_proofs::plonk::bitz::{BinaryWire, GfLinear, GfWord};

use crate::{
    field::{mul, mul_add, one},
    transcript::Challenger,
    Circuit, GadgetError,
};

/// The quadratic round: `c0 + x * (claim + c2 * (x + 1))`. Two rows.
pub fn quadratic_round(
    circuit: &mut Circuit,
    claim: &GfLinear,
    c0: &GfLinear,
    c2: &GfLinear,
    x: &GfLinear,
) -> Result<GfLinear, GadgetError> {
    let high = mul(circuit, c2, &x.clone().plus(&one())?)?;
    mul_add(circuit, x, &claim.clone().plus(&high)?, c0)
}

/// The GKR round (`reduce_round`). The native code computes
/// `x / y * claim + (1 + x + (1 + y) * x / y) * endpoint + x * (1 + x) * high`.
/// The circuit takes `1 / y` as the witness word `y_inverse` and checks
/// `y * y_inverse = 1`. Six rows. The case `y = 0` has no witness.
#[allow(clippy::too_many_arguments)]
pub fn gkr_round(
    circuit: &mut Circuit,
    claim: &GfLinear,
    endpoint: &GfLinear,
    high: &GfLinear,
    x: &GfLinear,
    y: &GfLinear,
    y_inverse: &GfLinear,
) -> Result<GfLinear, GadgetError> {
    circuit.builder.gf_enforce(y, y_inverse, &one())?;
    let prior_weight = mul(circuit, x, y_inverse)?;
    // The claim is prior * (claim + (1 + y) * endpoint) + (1 + x) * (endpoint + x * high).
    let scaled = mul(circuit, &one().plus(y)?, endpoint)?;
    let prior = mul(circuit, &prior_weight, &claim.clone().plus(&scaled)?)?;
    let tail = mul_add(circuit, x, high, endpoint)?;
    mul_add(circuit, &one().plus(x)?, &tail, &prior)
}

/// The end of a GKR layer (`finish_layer`): check `left * right = claim`,
/// then give `(1 + next) * left + next * right`. Two rows.
pub fn gkr_layer_end(
    circuit: &mut Circuit,
    claim: &GfLinear,
    left: &GfLinear,
    right: &GfLinear,
    next: &GfLinear,
) -> Result<GfLinear, GadgetError> {
    circuit.builder.gf_enforce(left, right, claim)?;
    mul_add(circuit, next, &left.clone().plus(right)?, left)
}

/// The last check of a product sumcheck: `left * right = claim`. One row.
pub fn product_end(
    circuit: &mut Circuit,
    claim: &GfLinear,
    left: &GfLinear,
    right: &GfLinear,
) -> Result<(), GadgetError> {
    Ok(circuit.builder.gf_enforce(left, right, claim)?)
}

/// One round of `replay` (`proof/sumcheck.rs`) with the circuit transcript:
/// absorb the two coefficients, check the work nonce, squeeze the challenge,
/// update the claim. Return the new claim and the challenge.
pub fn replay_round(
    circuit: &mut Circuit,
    transcript: &mut (impl Challenger + ?Sized),
    claim: &GfLinear,
    coefficients: &[GfWord; 2],
    nonce: &[BinaryWire],
) -> Result<(GfLinear, GfWord), GadgetError> {
    for coefficient in coefficients {
        transcript.absorb_word(circuit, coefficient)?;
    }
    transcript.circuit_check_work(circuit, nonce)?;
    let x = transcript.field(circuit)?;
    let [c0, c2] = coefficients.each_ref().map(GfLinear::word);
    let claim = quadratic_round(circuit, claim, &c0, &c2, &GfLinear::word(&x))?;
    Ok((claim, x))
}

/// One quadratic round of the opening exchange (`message_round` in
/// `pcs/ring_switch.rs`): absorb the two coefficients, then one challenge
/// with its work nonce. Return the new claim and the challenge.
pub fn exchange_round(
    circuit: &mut Circuit,
    transcript: &mut (impl Challenger + ?Sized),
    claim: &GfLinear,
    coefficients: &[GfWord; 2],
    nonce: &[BinaryWire],
) -> Result<(GfLinear, GfWord), GadgetError> {
    for coefficient in coefficients {
        transcript.absorb_word(circuit, coefficient)?;
    }
    let x = transcript.exchange_challenge(circuit, nonce, 1)?.remove(0);
    let [c0, c2] = coefficients.each_ref().map(GfLinear::word);
    let claim = quadratic_round(circuit, claim, &c0, &c2, &GfLinear::word(&x))?;
    Ok((claim, x))
}

/// One GKR round of the opening exchange (`reduce_round` in `pcs/gkr.rs`,
/// clear profile): absorb the endpoint and the leading coefficient, then
/// one challenge with its work nonce. `y` is the coordinate of the earlier
/// point and `y_inverse` its inverse, given as a witness.
#[allow(clippy::too_many_arguments)]
pub fn gkr_exchange_round(
    circuit: &mut Circuit,
    transcript: &mut (impl Challenger + ?Sized),
    claim: &GfLinear,
    sent: &[GfWord; 2],
    nonce: &[BinaryWire],
    y: &GfLinear,
    y_inverse: &GfLinear,
) -> Result<(GfLinear, GfWord), GadgetError> {
    for value in sent {
        transcript.absorb_word(circuit, value)?;
    }
    let x = transcript.exchange_challenge(circuit, nonce, 1)?.remove(0);
    let [endpoint, high] = sent.each_ref().map(GfLinear::word);
    let claim = gkr_round(
        circuit,
        claim,
        &endpoint,
        &high,
        &GfLinear::word(&x),
        y,
        y_inverse,
    )?;
    Ok((claim, x))
}
