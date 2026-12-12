//! EXPERIMENT (masked last proof): the product-row sumcheck with masks.
//!
//! This is the protocol of `gf_rows.rs` in the form of the masked gate
//! sumcheck (`binary_sumcheck::masked_circuit`). It runs in the exchange of the
//! opening, after the masked gates.
//!
//! The prover commits to `7 + 2 * n` pad words beside the witness, where
//! `2^n` is the padded number of rows. Each sent value is a clear value
//! plus one pad:
//!
//! - `linear` has one pad.
//! - Each of the two coefficients of a round has one pad.
//! - `left` and `right` have the pads `a` and `b` of a product triple
//!   `(a, b, a * b)`. A second triple checks the first one.
//!
//! The verifier does not read a pad. It keeps each value as a sent element
//! plus a linear form in the pads. The check `left * right = last claim`
//! and the joined claim are then linear in the pads and in the witness
//! bits. The opening checks them against the commitment.
//!
//! This file holds no proof of zero knowledge.

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, F128 as Gf},
    circuit::relation::Packed,
    pcs::{CircuitMasks, Exchange, MaskState, MaskedCircuit, Shape, SumClaimGf},
    BinaryCircuit,
};

use super::{
    super::sumcheck::{arity, dot_round, fold_dot_round},
    project, read_word, GfRowsError,
};

const DOMAIN: &[u8] = b"masked GF word rows v1";

/// The pad words of the product rows of a circuit.
pub(in crate::plonk::bitz) fn layout(relation: &BinaryCircuit) -> CircuitMasks {
    CircuitMasks::for_circuit(arity(relation.gf_rows.rows.len()))
}

/// The two tables of the sumcheck and the batched right side: for each
/// row `A_j`, `e_j * B_j`, and the sum of `e_j * C_j`.
fn tables(
    relation: &BinaryCircuit,
    start: usize,
    witness: &Packed,
    weights: &[Gf],
) -> (Vec<Gf>, Vec<Gf>, Gf) {
    let rows = &relation.gf_rows;
    let words: Vec<_> = rows
        .words
        .iter()
        .map(|&slot| read_word(witness, start + slot as usize))
        .collect();
    let mut left = Vec::with_capacity(rows.rows.len());
    let mut right = Vec::with_capacity(rows.rows.len());
    let mut linear = Gf::ZERO;
    for (row, &weight) in rows.rows.iter().zip(weights) {
        let [a, b, c] = row
            .forms
            .each_ref()
            .map(|form| rows.evaluate(form, |word| words[word]));
        left.push(a);
        right.push(weight * b);
        linear += weight * c;
    }
    (left, right, linear)
}

/// Tell if the witness satisfies each product row. The masked prover has
/// no last check of its own: it calls this before the opening.
pub(in crate::plonk::bitz::proof) fn check(
    relation: &BinaryCircuit,
    start: usize,
    witness: &Packed,
) -> Result<(), GfRowsError> {
    #[cfg(test)]
    if super::tests::UNCHECKED_PROVER.get() {
        return Ok(());
    }
    let rows = &relation.gf_rows;
    let word = |word: usize| read_word(witness, start + rows.words[word] as usize);
    let satisfied = rows.rows.iter().all(|row| {
        let [a, b, c] = row.forms.each_ref().map(|form| rows.evaluate(form, word));
        a * b == c
    });
    satisfied.then_some(()).ok_or(GfRowsError::Unsatisfied)
}

/// Run the masked sumcheck of the product rows. Add the linear claim on
/// the bits to `claim`. Return the weights of the claim on the pad words.
/// The prover gives the witness and its pad words.
pub(in crate::plonk::bitz) fn reduce(
    exchange: &mut Exchange<'_>,
    circuit: &MaskedCircuit<'_>,
    shape: &Shape,
    layout: CircuitMasks,
    prover: Option<(&Packed, &[Gf])>,
    claim: &mut SumClaimGf,
) -> Option<Vec<Gf>> {
    let relation = circuit.relation;
    // The projection reads the bits at `start + slot`.
    if circuit.separated.is_some() {
        return None;
    }
    exchange.transcript.absorb_slice(DOMAIN);
    let rounds = arity(relation.gf_rows.rows.len());
    let tau = if rounds == 0 {
        Vec::new()
    } else {
        exchange.challenge(rounds)?
    };
    let weights = eq_table(&tau);
    let mut masks = MaskState::new(Some((layout, prover.map(|(_, pads)| pads))));
    let (mut tables, first) = match prover {
        Some((witness, _)) => {
            let (left, right, linear) = tables(relation, circuit.start, witness, &weights);
            (Some((left, right)), Some(linear))
        }
        None => (None, None),
    };
    let mut linear = masks.round_field(exchange, || first.unwrap())?;
    let mut last = linear.clone();
    let mut coefficients = tables.as_ref().map(|(left, right)| dot_round(left, right));
    let mut point = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let constant = masks.round_field(exchange, || coefficients.unwrap()[0])?;
        let quadratic = masks.round_field(exchange, || coefficients.unwrap()[1])?;
        let x = exchange.scalar()?;
        // The next claim is `c0 + x * claim + c2 * x * (x + 1)`.
        last.scale(x);
        last.add_scaled(&constant, Gf::ONE);
        last.add_scaled(&quadratic, x * (Gf::ONE + x));
        point.push(x);
        coefficients = tables
            .as_mut()
            .map(|(left, right)| fold_dot_round(left, right, x));
    }
    let ends = tables.as_ref().map(|(left, right)| [left[0], right[0]]);
    drop(tables);
    let [left, right] = masks.children(exchange, 0, ends)?;
    masks.product(exchange, 0, &left, &right, &last)?;
    let eta = exchange.scalar()?;
    // The joined claim `eta * linear + eta^2 * left + eta^3 * right`.
    let eta_squared = eta * eta;
    linear.scale(eta);
    linear.add_scaled(&left, eta_squared);
    linear.add_scaled(&right, eta_squared * eta);
    let (target, mask_weights) = masks.finish(exchange, linear)?;
    *claim.unit_columns().1 += target;
    // The projection adds the public weights and the public constants. The
    // three values are in the target above.
    project(
        relation,
        circuit.start,
        shape,
        &weights,
        &point,
        eta,
        Gf::ZERO,
        [Gf::ZERO; 2],
        claim,
    )?;
    Some(mask_weights)
}
