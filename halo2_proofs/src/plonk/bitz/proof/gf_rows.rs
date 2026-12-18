//! EXPERIMENT (GF rows): one sumcheck for all products of words in GF(2^128).
//!
//! Row `j` states `A_j * B_j = C_j`. Each operand is a linear form over
//! committed words. A word is the field element `sum_i bit_i * X^i`.
//!
//! 1. The verifier samples `tau`. With `e_j = eq(tau, j)`, the statement
//!    becomes `sum_j e_j * A_j * B_j = sum_j e_j * C_j`.
//! 2. The prover sends `linear`, the right side.
//! 3. A sumcheck over the row index proves `sum_j A_j * (e_j * B_j) = linear`.
//!    It ends at a point `r` with the two values `left = sum_j eq(r, j) * A_j`
//!    and `right = sum_j eq(r, j) * e_j * B_j`. The verifier checks that
//!    their product is the last claim of the sumcheck.
//! 4. The verifier samples `eta`. The three values are linear in the words.
//!    The claim `eta * linear + eta^2 * left + eta^3 * right` is one linear
//!    claim on the committed bits: bit `i` of a word with the weight `u` has
//!    the weight `u * X^i`. This claim joins the claim of the bit gates.

use std::fmt;

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, ProductSum, F128 as Gf},
    circuit::{binary_circuit::gf::WORD_BITS, relation::Packed},
    pcs::{Shape, SumClaimGf},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    binary_sumcheck::{BitSums, ColumnSums},
    proof_encoding::{read_rounds, take, write_rounds},
    sumcheck::{
        absorb, arity, check_work, combine, grind, prove_dot, replay, Round, SumcheckField,
    },
};

/// A failure of the product-row prover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GfRowsError {
    /// A word is outside the grid of the opening.
    Shape,
    /// The witness does not satisfy a product row.
    Unsatisfied,
    /// The profile masks the bit gates. It has no masked product rows.
    MaskedProfile,
    /// The circuit has product rows and no committed bit.
    NoWords,
}

impl fmt::Display for GfRowsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shape => "GF word rows do not fit the opening shape",
            Self::Unsatisfied => "the witness does not satisfy a GF word row",
            Self::MaskedProfile => "GF word rows need a profile with clear binary gates",
            Self::NoWords => "GF word rows need a committed word",
        })
    }
}

pub(super) struct GfRowsProof {
    batch_nonce: u64,
    linear: Gf,
    rounds: Vec<Round<Gf>>,
    values: [Gf; 2],
    combine_nonce: u64,
    /// EXPERIMENT (row claims): the public constant of the projection.
    /// Only the prover sets it, for the switch `defer`.
    constant: Gf,
}

const DOMAIN: &[u8] = b"GF word rows v1";

impl GfRowsProof {
    /// Prove all product rows. Add the linear claim on the bits to `claim`.
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        witness: &Packed,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Result<Self, GfRowsError> {
        let rows = &relation.gf_rows;
        transcript.absorb_slice(DOMAIN);
        let batch_nonce = grind(transcript);
        let weights = batch_weights(relation, transcript);
        let words: Vec<_> = rows
            .words
            .iter()
            .map(|&slot| read_word(witness, start + slot as usize))
            .collect();
        let mut left = Vec::with_capacity(rows.rows.len());
        let mut right = Vec::with_capacity(rows.rows.len());
        let mut linear = ProductSum::default();
        for (row, &weight) in rows.rows.iter().zip(&weights) {
            let [a, b, c] = row
                .forms
                .each_ref()
                .map(|form| rows.evaluate(form, |word| words[word]));
            left.push(a);
            right.push(weight * b);
            linear.add(weight, c);
        }
        drop(words);
        let linear = linear.sum();
        absorb(transcript, linear);

        #[cfg(test)]
        let sumcheck = if tests::UNCHECKED_PROVER.get() {
            Ok(tests::prove_dot_unchecked(left, right, linear, transcript))
        } else {
            prove_dot(left, right, linear, transcript)
        };
        #[cfg(not(test))]
        let sumcheck = prove_dot(left, right, linear, transcript);
        // The sumcheck has one failure: the last claim is not the product.
        let (rounds, point, values) = sumcheck.map_err(|_| GfRowsError::Unsatisfied)?;
        values.iter().for_each(|&value| absorb(transcript, value));
        let combine_nonce = grind(transcript);
        let eta = Gf::challenge(transcript);
        let before = claim.target();
        project(
            relation, start, shape, &weights, &point, eta, linear, values, claim,
        )
        .ok_or(GfRowsError::Shape)?;
        // The projection adds the terminal values and the constant.
        let constant = claim.target() + before + eta * combine(linear, values, eta);
        Ok(Self {
            batch_nonce,
            linear,
            rounds,
            values,
            combine_nonce,
            constant,
        })
    }

    /// Check the sumcheck. Add the linear claim on the bits to `claim`.
    /// The opening then checks the joined claim against the commitment.
    pub(super) fn verify(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Option<()> {
        transcript.absorb_slice(DOMAIN);
        check_work(transcript, self.batch_nonce)?;
        let weights = batch_weights(relation, transcript);
        absorb(transcript, self.linear);
        let (last, point) = replay(
            &self.rounds,
            arity(relation.gf_rows.rows.len()),
            self.linear,
            transcript,
        )?;
        let [left, right] = self.values;
        if left * right != last {
            return None;
        }
        self.values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        project(
            relation,
            start,
            shape,
            &weights,
            &point,
            eta,
            self.linear,
            self.values,
            claim,
        )
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        bytes.extend_from_slice(&self.linear.to_bytes());
        write_rounds(bytes, &self.rounds);
        for value in self.values {
            bytes.extend_from_slice(&value.to_bytes());
        }
        bytes.extend_from_slice(&self.combine_nonce.to_le_bytes());
    }

    pub(super) fn read(bytes: &mut &[u8], relation: &BinaryCircuit) -> Option<Self> {
        let batch_nonce = u64::from_le_bytes(take(bytes)?);
        let linear = Gf::from_bytes(take(bytes)?);
        let rounds = read_rounds(bytes, arity(relation.gf_rows.rows.len()))?;
        let values = [Gf::from_bytes(take(bytes)?), Gf::from_bytes(take(bytes)?)];
        let combine_nonce = u64::from_le_bytes(take(bytes)?);
        Some(Self {
            batch_nonce,
            linear,
            rounds,
            values,
            combine_nonce,
            constant: Gf::ZERO,
        })
    }
}

fn batch_weights(relation: &BinaryCircuit, transcript: &mut Blake3Transcript) -> Vec<Gf> {
    let point: Vec<_> = (0..arity(relation.gf_rows.rows.len()))
        .map(|_| Gf::challenge(transcript))
        .collect();
    eq_table(&point)
}

/// Read the 128 witness bits that start at `bit` as one field element.
pub(super) fn read_word(witness: &Packed, bit: usize) -> Gf {
    let index = bit / 64;
    let shift = bit % 64;
    let limb = |i: usize| u128::from(witness.words.get(index + i).copied().unwrap_or(0));
    let low = limb(0) | (limb(1) << 64);
    Gf::from_bits(if shift == 0 {
        low
    } else {
        (low >> shift) | (limb(2) << (WORD_BITS - shift))
    })
}

/// Multiply by X in the field of `binary_field.rs`.
#[inline(always)]
pub(super) fn times_x(value: Gf) -> Gf {
    let bits = value.bits();
    Gf::from_bits((bits << 1) ^ (0x87 * (bits >> 127)))
}

/// Add `eta * (linear + eta * left + eta^2 * right)` to the claim, as
/// weights on the bits of the words and constants on the target.
#[allow(clippy::too_many_arguments)]
fn project(
    relation: &BinaryCircuit,
    start: usize,
    shape: &Shape,
    weights: &[Gf],
    point: &[Gf],
    eta: Gf,
    linear: Gf,
    values: [Gf; 2],
    claim: &mut SumClaimGf,
) -> Option<()> {
    let (mut sums, target) = ColumnSums::new(claim, shape);
    *target += project_into(
        relation, start, weights, point, eta, linear, values, &mut sums,
    )?;
    // EXPERIMENT (prover memory): a claim with lazy rows keeps the second
    // run of the projection.
    if let Some(lazy) = claim.lazy_rows() {
        let (weights, point) = (weights.to_vec(), point.to_vec());
        lazy.record(Box::new(move |relation, start, low| {
            project_into(relation, start, &weights, &point, eta, linear, values, low).map(|_| ())
        }));
    }
    Some(())
}

/// EXPERIMENT (prover memory): `project` into any place for the weights
/// of the bits. Return the part of the target.
#[allow(clippy::too_many_arguments)]
fn project_into<S: BitSums + ?Sized>(
    relation: &BinaryCircuit,
    start: usize,
    weights: &[Gf],
    point: &[Gf],
    eta: Gf,
    linear: Gf,
    values: [Gf; 2],
    sums: &mut S,
) -> Option<Gf> {
    let rows = &relation.gf_rows;
    let point_weights = eq_table(point);
    let eta_squared = eta * eta;
    let eta_cubed = eta_squared * eta;
    let mut target = eta * combine(linear, values, eta);
    // First the weight of each word, then the weight of each of its bits.
    let mut word_weights = vec![Gf::ZERO; rows.words.len()];
    for ((row, &weight), &at_point) in rows.rows.iter().zip(weights).zip(&point_weights) {
        let coefficients = [
            eta_squared * at_point,
            eta_cubed * at_point * weight,
            eta * weight,
        ];
        for (form, coefficient) in row.forms.iter().zip(coefficients) {
            target += coefficient * form.constant;
            for (word, constant) in rows.terms(form) {
                word_weights[word] += coefficient * constant;
            }
        }
    }
    for (&slot, &weight) in rows.words.iter().zip(&word_weights) {
        sums.add_word(start + slot as usize, weight)?;
    }
    Some(target)
}

/// EXPERIMENT (row claims): the verifier core and the claim of the rows.
pub(super) mod deferred;
/// EXPERIMENT (masked last proof): the product rows of a masked profile.
pub(in crate::plonk::bitz) mod masked;

#[cfg(test)]
pub(super) mod tests;
