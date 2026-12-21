//! EXPERIMENT (SHA3 line): the GKR of the exponent rows of a child as a
//! circuit part.
//!
//! `exp_core` runs the steps of `GfExpProof::verify_core` of the backend
//! (`proof/gf_exp.rs`) on wires, in the main transcript after the
//! product-row sumcheck. A child with exponent rows `c = g^e` proves all
//! rows with one GKR on product trees of depth 7.
//!
//! The format of the proof for `n` variables of the row index:
//!
//! - a work nonce, then the batch point `tau`: `n` challenges;
//! - `root`: the sum of `eq(tau, j) * c_j` over the rows (16 bytes);
//! - for each of the 7 layers: `n + d` rounds of two coefficients (32
//!   bytes), a work nonce and one challenge, then the two values of the
//!   layer below (32 bytes), a work nonce and one challenge;
//! - a work nonce and the challenge `eta`.
//!
//! A work nonce has 8 bytes. A work check is 10 zero bits.
//!
//! The circuit checks the end of each layer: the product of the two
//! values is the last claim of the sumcheck. The claim on the leaves is
//! linear in the committed bits. It goes out in the target of the claim
//! on the witness bits, with the point of the rows.

use recursion::GadgetError;

use crate::dual::{Gf, Reader, Tx, V};

/// The domain text of the proof of the exponent rows.
pub const DOMAIN: &[u8] = b"GF exponent rows v1";
/// The depth of a product tree: an exponent has at most 2^7 bits.
pub const TREE: usize = 7;

/// What the part gives (`ExpPoint` in `proof/gf_exp.rs`).
#[derive(Clone, Debug)]
pub struct ExpOut {
    /// The batch point of the rows.
    pub tau: Vec<Gf>,
    /// The point of the leaf claim: the row index, then the bit index.
    pub leaf: Vec<Gf>,
    /// The challenge that joins the root claim and the leaf claim.
    pub eta: Gf,
    /// `eta * root + eta^2 * (leaf claim + 1)`: the part of the rows in
    /// the target of the claim on the witness bits.
    pub target: Gf,
}

impl ExpOut {
    /// Each value of the claim, in the order of `ExpClaimValues`: the
    /// batch point, the leaf point, `eta`.
    pub fn claim(&self) -> Vec<&Gf> {
        self.tau
            .iter()
            .chain(&self.leaf)
            .chain([&self.eta])
            .collect()
    }
}

/// Read one element of GF(2^128) and absorb it.
fn sent(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    v.part("exps rounds");
    let (value, bytes) = proof.gf(v)?;
    tx.absorb(v, &bytes)?;
    v.part("exps transcript");
    Ok(value)
}

/// One challenge, after its work nonce.
fn challenge(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    v.part("exps rounds");
    tx.circuit_work(v, "exps work", &proof.take(8)?)?;
    let field = tx.field(v)?;
    v.part("exps transcript");
    Ok(field)
}

/// The sum of `eq(point, j)` over `j < count` (`below` in
/// `proof/gf_exp.rs`). One row for each coordinate.
fn below(v: &mut V, point: &[Gf], count: usize) -> Result<Gf, GadgetError> {
    if count >> point.len() != 0 {
        return Ok(v.constant(1));
    }
    let mut sum = v.constant(0);
    let mut prefix = v.constant(1);
    // The indices below `count` share its high bits up to a bit that is
    // one in `count` and zero in the index.
    for (k, x) in point.iter().enumerate().rev() {
        let zero = v.plus_one(x)?;
        if count >> k & 1 == 1 {
            let term = v.mul(&prefix, &zero)?;
            sum = v.add(&sum, &term)?;
            prefix = v.mul(&prefix, x)?;
        } else {
            prefix = v.mul(&prefix, &zero)?;
        }
    }
    Ok(sum)
}

/// The GKR of the exponent rows. `count` is the number of rows of the
/// child key. The proof reader must hold `32 + 40 (7 n + 28)` bytes for
/// `n` variables of the row index.
pub fn exp_core(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    count: usize,
) -> Result<ExpOut, GadgetError> {
    let log = crate::map::arity(count);
    tx.absorb_constant(v, DOMAIN)?;
    v.part("exps transcript");
    v.part("exps rounds");
    tx.circuit_work(v, "exps work", &proof.take(8)?)?;
    let tau = tx.fields(v, log)?;
    v.part("exps transcript");
    let root = sent(v, tx, proof)?;
    // The claim on the roots of the trees at `tau`: an index without a
    // row has the root one.
    let weight = below(v, &tau, count)?;
    let mut value = v.add(&root, &weight)?;
    value = v.plus_one(&value)?;
    let mut point = tau.clone();
    for _ in 0..TREE {
        for y in point.iter_mut() {
            let linear = sent(v, tx, proof)?;
            let high = sent(v, tx, proof)?;
            let x = challenge(v, tx, proof)?;
            // claim + (x + y) * linear + (x^2 + y) * high
            let first = v.add(&x, y)?;
            let square = v.mul(&x, &x)?;
            let second = v.add(&square, y)?;
            let partial = v.mul_add(&first, &linear, &value)?;
            value = v.mul_add(&second, &high, &partial)?;
            *y = x;
        }
        // The two values of the layer below. The native core checks the
        // product before it absorbs them.
        v.part("exps rounds");
        let (left, left_bytes) = proof.gf(v)?;
        let (right, right_bytes) = proof.gf(v)?;
        v.check_mul("exps layer end", &left, &right, &value)?;
        tx.absorb(v, &left_bytes)?;
        tx.absorb(v, &right_bytes)?;
        v.part("exps transcript");
        let next = challenge(v, tx, proof)?;
        let sum = v.add(&left, &right)?;
        value = v.mul_add(&next, &sum, &left)?;
        point.push(next);
    }
    let eta = challenge(v, tx, proof)?;
    // target = eta * (root + eta * (value + 1))
    let leaf = v.plus_one(&value)?;
    let inner = v.mul_add(&eta, &leaf, &root)?;
    let target = v.mul(&eta, &inner)?;
    v.part("exps rounds");
    Ok(ExpOut {
        tau,
        leaf: point,
        eta,
        target,
    })
}
