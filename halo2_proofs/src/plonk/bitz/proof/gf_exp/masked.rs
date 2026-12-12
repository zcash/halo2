//! EXPERIMENT (masked last proof): the GKR of the exponent rows with masks.
//!
//! This is the protocol of `gf_exp.rs` in the form of the masked GKR of
//! the lift (`pcs/gkr.rs` with `pcs/gkr/masking.rs`). It runs in the
//! exchange of the opening, after the masked gates and the masked rows.
//!
//! The prover commits to `85 + 14 * n` pad words beside the witness, where
//! `2^n` is the padded number of rows. Each sent value is a clear value
//! plus one pad:
//!
//! - `root` has one pad.
//! - Each of the two coefficients of a round has one pad. Layer `d` has
//!   `n + d` rounds, for `d` from 0 to 6.
//! - The two values of the layer below have the pads `a` and `b` of a
//!   product triple `(a, b, a * b)`. A second triple checks the first one.
//!   Each of the seven layers has its own two triples.
//!
//! The verifier keeps each value as a sent element plus a linear form in
//! the pads. Each layer check and the joined claim are then linear in the
//! pads and in the witness bits. The opening checks them against the
//! commitment.
//!
//! This file holds no proof of zero knowledge.

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, ProductSum, F128 as Gf},
    circuit::relation::Packed,
    pcs::{CircuitMasks, Exchange, MaskState, MaskedCircuit, Shape, SumClaimGf},
    BinaryCircuit,
};

use super::{
    super::{
        gf_rows::read_word,
        sumcheck::{arity, fold},
    },
    below, ExpPoint, GfExpError, TREE,
};

const DOMAIN: &[u8] = b"masked GF exponent rows v1";

/// The pad words of the exponent rows of a circuit.
pub(in crate::plonk::bitz) fn layout(relation: &BinaryCircuit) -> CircuitMasks {
    CircuitMasks::for_forest(arity(relation.gf_exps.rows.len()), TREE)
}

/// The layers of the forest, from the leaves up to the layer below the
/// roots, then the roots.
fn forest(relation: &BinaryCircuit, start: usize, witness: &Packed) -> (Vec<Vec<Gf>>, Vec<Gf>) {
    let exps = &relation.gf_exps;
    let log = arity(exps.rows.len());
    let mut leaves = vec![Gf::ONE; 1 << (log + TREE)];
    for (j, row) in exps.rows.iter().enumerate() {
        let squares = &exps.squares[row.base as usize];
        for (i, (&slot, &square)) in exps.exponent(row).iter().zip(squares).enumerate() {
            if witness.bit(start + slot as usize) {
                leaves[j + (i << log)] = square;
            }
        }
    }
    let mut forest = vec![leaves];
    for _ in 0..TREE {
        let children = forest.last().expect("the leaves");
        let (low, high) = children.split_at(children.len() / 2);
        forest.push(low.iter().zip(high).map(|(&a, &b)| a * b).collect());
    }
    let roots = forest.pop().expect("the roots");
    (forest, roots)
}

/// Tell if the witness satisfies each exponent row. The masked prover has
/// no last check of its own: it calls this before the opening.
pub(in crate::plonk::bitz::proof) fn check(
    relation: &BinaryCircuit,
    start: usize,
    witness: &Packed,
) -> Result<(), GfExpError> {
    #[cfg(test)]
    if super::UNCHECKED_PROVER.get() {
        return Ok(());
    }
    let exps = &relation.gf_exps;
    let satisfied = exps.rows.iter().all(|row| {
        let squares = &exps.squares[row.base as usize];
        let power = exps
            .exponent(row)
            .iter()
            .zip(squares)
            .filter(|(&slot, _)| witness.bit(start + slot as usize))
            .fold(Gf::ONE, |power, (_, &square)| power * square);
        read_word(witness, start + row.word as usize) == power
    });
    satisfied.then_some(()).ok_or(GfExpError::Unsatisfied)
}

/// The two coefficients of one round, as `prove_layer` computes them.
fn round(left: &[Gf], right: &[Gf], weights: &[Gf]) -> [Gf; 2] {
    let mut at_zero = ProductSum::default();
    let mut at_one = ProductSum::default();
    let mut high = ProductSum::default();
    for ((a, b), &weight) in left.chunks_exact(2).zip(right.chunks_exact(2)).zip(weights) {
        at_zero.add(weight, a[0] * b[0]);
        at_one.add(weight, a[1] * b[1]);
        high.add(weight, (a[0] + a[1]) * (b[0] + b[1]));
    }
    let high = high.sum();
    [at_zero.sum() + at_one.sum() + high, high]
}

/// Run the masked GKR of the exponent rows. Add the linear claim on the
/// bits to `claim`. Return the weights of the claim on the pad words. The
/// prover gives the witness and its pad words.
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
    let exps = &relation.gf_exps;
    let count = exps.rows.len();
    let log = arity(count);
    exchange.transcript.absorb_slice(DOMAIN);
    let tau = if log == 0 {
        Vec::new()
    } else {
        exchange.challenge(log)?
    };
    let mut masks = MaskState::new(Some((layout, prover.map(|(_, pads)| pads))));
    let (mut forest, first) = match prover {
        Some((witness, _)) => {
            let (forest, roots) = forest(relation, circuit.start, witness);
            // The claim on the words is the claim on the roots: the caller
            // checked that each word is the root of its row.
            let mut root = ProductSum::default();
            for (&weight, &power) in eq_table(&tau).iter().zip(&roots).take(count) {
                root.add(weight, power);
            }
            (Some(forest), Some(root.sum()))
        }
        None => (None, None),
    };
    let root = masks.round_field(exchange, || first.unwrap())?;
    // The claim on layer 0 at `tau`: `root` and the indices without a row.
    let mut value = root.clone();
    value.add_public(Gf::ONE + below(&tau, count));
    let mut point = tau.clone();
    for depth in 0..TREE {
        let mut tables = forest.as_mut().map(|forest| {
            let mut left = forest.pop().expect("a layer");
            let right = left.split_off(left.len() / 2);
            (left, right)
        });
        let coordinates = point.len();
        // The equality weights of the coordinates after the current one.
        let mut weights = tables
            .is_some()
            .then(|| eq_table(&point[coordinates.min(1)..]));
        for i in 0..coordinates {
            let coefficients = tables
                .as_ref()
                .zip(weights.as_ref())
                .map(|((left, right), weights)| round(left, right, weights));
            let linear = masks.round_field(exchange, || coefficients.unwrap()[0])?;
            let high = masks.round_field(exchange, || coefficients.unwrap()[1])?;
            let x = exchange.scalar()?;
            let y = point[i];
            // The next claim is `claim + (x + y) * linear + (x^2 + y) * high`.
            value.add_scaled(&linear, x + y);
            value.add_scaled(&high, x * x + y);
            point[i] = x;
            if let Some((left, right)) = &mut tables {
                *left = fold(std::mem::take(left), x);
                *right = fold(std::mem::take(right), x);
            }
            if let Some(weights) = weights.as_mut().filter(|_| i + 1 < coordinates) {
                *weights = weights.chunks_exact(2).map(|w| w[0] + w[1]).collect();
            }
        }
        let ends = tables.map(|(left, right)| [left[0], right[0]]);
        let [left, right] = masks.children(exchange, depth, ends)?;
        masks.product(exchange, depth, &left, &right, &value)?;
        let next = exchange.scalar()?;
        // The claim on the layer below: `left + next * (left + right)`.
        value = left;
        value.scale(Gf::ONE + next);
        value.add_scaled(&right, next);
        point.push(next);
    }
    let eta = exchange.scalar()?;
    // The joined claim `eta * root + eta^2 * (value + 1)`: the leaf claim
    // without its constant one is `value + 1`.
    let eta_squared = eta * eta;
    let mut joined = root;
    joined.scale(eta);
    joined.add_scaled(&value, eta_squared);
    joined.add_public(eta_squared);
    let (target, mask_weights) = masks.finish(exchange, joined)?;
    *claim.unit_columns().1 += target;
    let exp = ExpPoint {
        tau,
        leaf: point,
        eta,
    };
    exp.project(relation, circuit.start, shape, claim)?;
    Some(mask_weights)
}
