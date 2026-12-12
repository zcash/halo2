//! EXPERIMENT (deferred claims): the lookup projection as a claim.
//!
//! `project` adds the weights of a lookup to the slot weights and computes
//! one constant for each lookup. The core takes the constant from the
//! proof. `settle` runs the projection.

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use super::{append_projection, sample, Batch, Claim};
use crate::plonk::bitz::{circuit::relation::IndexedLookup, transcript::Blake3Transcript};

/// The challenges of the reduction of one lookup.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct LookupPoint {
    shift: Fp,
    compress: [Fp; 4],
    point: Vec<Fp>,
}

impl LookupPoint {
    /// The number of field elements of the point.
    pub(in crate::plonk::bitz::proof) fn len(&self) -> usize {
        5 + self.point.len()
    }
}

/// The steps of `project` without the projection. `constants` holds the
/// constant of each lookup, as the proof claims it. Return the target, the
/// batch challenge and the points of the lookups.
pub(in crate::plonk::bitz::proof) fn core_target(
    claims: &[Claim],
    constants: &[Fp],
    transcript: &mut Blake3Transcript,
) -> Option<(Fp, Option<Fp>, Vec<LookupPoint>)> {
    if claims.len() != constants.len() {
        return None;
    }
    if claims.is_empty() {
        return Some((Fp::ZERO, None, Vec::new()));
    }
    let eta = sample(transcript);
    let mut power = eta;
    let mut target = Fp::ZERO;
    for (claim, &constant) in claims.iter().zip(constants) {
        target += power * claim.sum + power * eta * (constant - claim.denominator);
        crate::plonk::bitz::counters::fp_square();
        power *= eta.square();
    }
    let points = claims
        .iter()
        .map(|claim| LookupPoint {
            shift: claim.shift,
            compress: claim.compress,
            point: claim.point.clone(),
        })
        .collect();
    Some((target, Some(eta), points))
}

/// The projection of `project` at given challenges. It adds the weights to
/// `batch.words` and the constant of each lookup to `batch.lookups`.
pub(in crate::plonk::bitz::proof) fn settle(
    lookups: &[IndexedLookup],
    points: &[LookupPoint],
    eta: Option<Fp>,
    batch: &mut Batch,
) -> Option<()> {
    if lookups.len() != points.len() || eta.is_some() == lookups.is_empty() {
        return None;
    }
    let Some(eta) = eta else {
        return Some(());
    };
    let mut power = eta;
    for (lookup, point) in lookups.iter().zip(points) {
        let constant = append_projection(
            lookup,
            batch,
            power,
            eta * power,
            point.shift,
            point.compress,
            &point.point,
        )?;
        batch.lookups.push(constant);
        crate::plonk::bitz::counters::fp_square();
        power *= eta.square();
    }
    Some(())
}
