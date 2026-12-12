//! EXPERIMENT (row claims): the product-row verifier as a core and a claim.
//!
//! # The row matrix
//!
//! `project` writes the three terminal claims of the row sumcheck as
//! weights on the witness bits. Row `j` has the forms `A_j`, `B_j` and
//! `C_j`. For the batch point `tau`, the point `r` of the row sumcheck and
//! the challenge `eta`, bit `b` has the weight
//!
//! `R(b) = eta sum_j eq(tau, j) C(j, b) + eta^2 sum_j eq(r, j) A(j, b)
//!        + eta^3 sum_j eq(r, j) eq(tau, j) B(j, b)`.
//!
//! `A`, `B` and `C` are fixed matrices over GF(2^128). The entry of row
//! `j` at bit `i` of a word is the coefficient of the word in the form of
//! row `j`, times `X^i`. The constants of the forms give the public
//! constant of the rows in the same way.
//!
//! The verifier needs the value of `R` at the point of the bit sumcheck
//! of the opening, and the constant. Both are values of fixed polynomials
//! of the circuit at challenge points. The core takes them from the proof,
//! in one sum with the values of the bit gates. `RowPoint::project`
//! computes them (settle).

// The projection into the rows of a claim has only tests as users.
#[cfg_attr(not(test), allow(unused_imports))]
use super::{
    absorb, arity, check_work, combine, eq_table, project, project_into, replay, BinaryCircuit,
    BitSums, Blake3Transcript, Gf, GfRowsProof, Shape, SumClaimGf, SumcheckField, DOMAIN,
};

/// The challenges of one product-row proof.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct RowPoint {
    /// The batch point of the rows.
    pub(in crate::plonk::bitz::proof) tau: Vec<Gf>,
    /// The point of the row sumcheck.
    pub(in crate::plonk::bitz::proof) r: Vec<Gf>,
    /// The challenge that joins the three terminal claims.
    pub(in crate::plonk::bitz::proof) eta: Gf,
}

impl GfRowsProof {
    /// The constant of the row projection. Only the prover sets it. The
    /// proof bytes hold it in one sum with the constant of the bit gates.
    pub(in crate::plonk::bitz::proof) fn constant(&self) -> Gf {
        self.constant
    }

    /// The steps of `verify` without the projection. Return the challenges
    /// and the part of the rows in the target of the claim on the witness
    /// bits, without the constant of the rows.
    pub(in crate::plonk::bitz::proof) fn verify_core(
        &self,
        relation: &BinaryCircuit,
        transcript: &mut Blake3Transcript,
    ) -> Option<(RowPoint, Gf)> {
        let rounds = arity(relation.gf_rows.rows.len());
        transcript.absorb_slice(DOMAIN);
        check_work(transcript, self.batch_nonce)?;
        let tau: Vec<_> = (0..rounds).map(|_| Gf::challenge(transcript)).collect();
        absorb(transcript, self.linear);
        let (last, r) = replay(&self.rounds, rounds, self.linear, transcript)?;
        let [left, right] = self.values;
        if left * right != last {
            return None;
        }
        self.values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        let target = eta * combine(self.linear, self.values, eta);
        Some((RowPoint { tau, r, eta }, target))
    }
}

impl RowPoint {
    /// EXPERIMENT (prover memory): `project` into any place for the
    /// weights of the bits. Return the constant of the rows.
    pub(in crate::plonk::bitz::proof) fn project_into<S: BitSums + ?Sized>(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        sums: &mut S,
    ) -> Option<Gf> {
        let rounds = arity(relation.gf_rows.rows.len());
        if self.tau.len() != rounds || self.r.len() != rounds {
            return None;
        }
        project_into(
            relation,
            start,
            &eq_table(&self.tau),
            &self.r,
            self.eta,
            Gf::ZERO,
            [Gf::ZERO; 2],
            sums,
        )
    }

    /// Add the weights of the rows at this point to a claim on the witness
    /// bits, and the constant of the rows to its target. This is the
    /// public work that the core does not do.
    #[cfg(test)]
    pub(in crate::plonk::bitz::proof) fn project(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
    ) -> Option<()> {
        let rounds = arity(relation.gf_rows.rows.len());
        if self.tau.len() != rounds || self.r.len() != rounds {
            return None;
        }
        project(
            relation,
            start,
            shape,
            &eq_table(&self.tau),
            &self.r,
            self.eta,
            Gf::ZERO,
            [Gf::ZERO; 2],
            claim,
        )
    }
}
