//! EXPERIMENT (deferred claims): the binary gate verifier as a core and a
//! claim, and the fold of the claims of several proofs.
//!
//! # The gate matrix
//!
//! `project` writes the terminal claims of the gate sumcheck as weights on
//! the witness bits. For the batch point `z` of the gates, the point `rho`
//! of the product sumcheck and the challenge `eta`, bit `b` has the weight
//!
//! `L(b) = sum_i eq(z, i) A(i, b) + eta sum_p eq(rho, p) B(p, b)
//!        + eta^2 sum_p eq(rho, p) eq(z, gate(p)) C(p, b)`.
//!
//! `A`, `B` and `C` are fixed matrices over GF(2). Row `i` of `A` is the
//! output and the linear form of gate `i`. Rows `p` of `B` and `C` are the
//! operands of product `p`. The constant terms give the public constant
//! `K(z, rho, eta)` in the same way.
//!
//! The verifier needs `G(z, rho, eta, r)`, the multilinear extension of `L`
//! at the point `r` of the bit sumcheck, and `K(z, rho, eta)`. Both are
//! values of fixed polynomials of the circuit at challenge points. The
//! core takes them from the proof. `Matrix::values` computes them (settle).
//!
//! # The fold
//!
//! `fold` reduces claims on the matrix of one circuit to one claim. An
//! input is the claim of a proof or the claim of an earlier fold. The bit
//! index has one more variable: index `2^log_bits` holds the constant
//! `K`. A claim is then `scale * L'(point) = value` for the extended
//! weight vector `L'` of its gate point. A proof gives two such claims
//! and a fold gives one, so a fold can take the result of a fold.
//!
//! Three sumchecks bind the bits, then the products, then the gates.
//! `check_fold` does about `log bits + log products + log gates` products
//! for each input and does not read the matrix.
//!
//! # The product rows (EXPERIMENT, row claims)
//!
//! For a circuit with product rows over GF(2^128), the weight vector of an
//! input is the sum of the gate part and of the row part
//! (`gf_rows/deferred.rs`). The row part has the form of the gate part:
//! three fixed matrices, one at the point `tau`, one at the point `r` and
//! one at both points. So the fold runs the two last sumchecks a second
//! time, over the row index: first at `r`, then at `tau`. The prover sends
//! the sum of the row parts before the sumcheck over the products. The
//! one claim of the fold holds a gate point and a row point.
//!
//! # The Keccak permutations (EXPERIMENT, Keccak claims)
//!
//! For a circuit with Keccak permutations, the weight vector of an input
//! also has the part of the permutations (`keccak/deferred.rs`): the
//! output bits at one point of the cube of the permutation index and of
//! the state, and the bits of `L(input)` at a second point. This is the
//! form of a side with the third matrix zero. So the fold runs the two
//! sumchecks of a side a third time, over that cube.
//!
//! An input also holds open equations on the fixed matrix `L` of the
//! linear layer: 23 for a proof, one for a fold. Two more sumchecks over
//! the state cube reduce them to one value of the matrix: first over the
//! rows, then over the columns (`fold_layers`, `check_layers`).

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

use super::{
    absorb, arity, check_work, combine, eq_table, interpolate, project_slots, replay,
    BinaryCircuit, BinaryProof, BitSums, GateWeights, Gf, ProductSum, Shape, SlotSums,
    SumcheckField,
};
use crate::plonk::bitz::{
    binary_field::dot,
    circuit::binary_circuit::{gf::WORD_BITS, keccak::STATE_BITS, Affine, Wire},
    counters::{self, Phase},
    proof::{
        gf_exp::{self, ExpPoint},
        gf_rows::{deferred::RowPoint, times_x},
        keccak::deferred::{self as keccak, KeccakPoint, LayerClaim},
    },
    transcript::Blake3Transcript,
};

/// The challenges of one binary gate proof.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct GatePoint {
    /// The batch point of the gates.
    pub(in crate::plonk::bitz::proof) z: Vec<Gf>,
    /// The point of the product sumcheck.
    pub(in crate::plonk::bitz::proof) rho: Vec<Gf>,
    /// The challenge that joins the three terminal claims.
    pub(in crate::plonk::bitz::proof) eta: Gf,
}

impl BinaryProof {
    pub(in crate::plonk::bitz::proof) fn constant(&self) -> Gf {
        self.constant
    }

    pub(in crate::plonk::bitz::proof) fn set_constant(&mut self, constant: Gf) {
        self.constant = constant;
    }

    /// The steps of `verify` without the projection. Return the challenges
    /// and the target of the claim on the witness bits. The target holds the
    /// constant that the proof claims.
    pub(in crate::plonk::bitz::proof) fn verify_core(
        &self,
        relation: &BinaryCircuit,
        transcript: &mut Blake3Transcript,
    ) -> Option<(GatePoint, Gf)> {
        check_work(transcript, self.batch_nonce)?;
        let z: Vec<_> = (0..arity(relation.gates.len()))
            .map(|_| Gf::challenge(transcript))
            .collect();
        absorb(transcript, self.linear);
        let (claim, rho) = replay(
            &self.products,
            arity(relation.products.len()),
            self.linear,
            transcript,
        )?;
        let [left, right] = self.product_values;
        if left * right != claim
            || (relation.products.is_empty() && self.product_values != [Gf::ZERO; 2])
        {
            return None;
        }
        self.product_values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        let target = combine(self.linear, self.product_values, eta) + self.constant;
        Some((GatePoint { z, rho, eta }, target))
    }
}

/// The gate matrix of a circuit on its opening grid.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz::proof) struct Matrix<'a> {
    pub(in crate::plonk::bitz::proof) relation: &'a BinaryCircuit,
    pub(in crate::plonk::bitz::proof) start: usize,
    pub(in crate::plonk::bitz::proof) shape: Shape,
    /// The digest of the relation. It is the name of the matrix.
    pub(in crate::plonk::bitz::proof) key: &'a [u8; 32],
}

impl Matrix<'_> {
    /// The weights of the bit gates at `gates`, plus the weights of the
    /// product rows at `rows`, plus the weights of the Keccak permutations
    /// at `keccak`, plus the weights of the exponent rows at `exps`. A
    /// circuit with product rows needs `rows`, a circuit with
    /// permutations needs `keccak`, and a circuit with exponent rows
    /// needs `exps`. The exponent rows add no constant.
    #[cfg(test)]
    fn claim(
        &self,
        gates: &GatePoint,
        rows: Option<&RowPoint>,
        keccak: Option<&KeccakPoint>,
        exps: Option<&ExpPoint>,
    ) -> Option<crate::plonk::bitz::pcs::SumClaimGf> {
        if gates.z.len() != arity(self.relation.gates.len())
            || gates.rho.len() != arity(self.relation.products.len())
            || rows.is_some() == self.relation.gf_rows.is_empty()
            || keccak.is_some() == self.relation.keccak.is_empty()
            || exps.is_some() == self.relation.gf_exps.is_empty()
        {
            return None;
        }
        let _scope = counters::enter(Phase::BinaryGates);
        let weights = GateWeights::Short(eq_prefix(&gates.z, self.relation.gates.len(), Gf::ONE));
        let mut claim = super::project(
            self.relation,
            self.start,
            &self.shape,
            &weights,
            &gates.rho,
            gates.eta,
            Gf::ZERO,
            // A key with separated binary columns has no split verifier.
            None,
        )?;
        // EXPERIMENT (row claims): the product rows add their weights.
        if let Some(rows) = rows {
            let _scope = counters::enter(Phase::GfRows);
            rows.project(self.relation, self.start, &self.shape, &mut claim)?;
        }
        // EXPERIMENT (Keccak claims): the permutations add their weights.
        if let Some(keccak) = keccak {
            let _scope = counters::enter(Phase::Keccak);
            keccak.project(self.relation, self.start, &self.shape, &mut claim)?;
        }
        // EXPERIMENT (exponent rows): the exponent rows add their weights.
        if let Some(exps) = exps {
            let _scope = counters::enter(Phase::GfExp);
            exps.project(self.relation, self.start, &self.shape, &mut claim)?;
        }
        Some(claim)
    }

    /// The values `G(z, rho, eta, point)` and `K(z, rho, eta)`. This is
    /// the public work that the core does not do. With product rows,
    /// each value is the sum of the gate part and of the row part. With
    /// Keccak permutations, the part of the permutations is in the sum too.
    pub(in crate::plonk::bitz::proof) fn values(
        &self,
        gates: &GatePoint,
        rows: Option<&RowPoint>,
        keccak: Option<&KeccakPoint>,
        exps: Option<&ExpPoint>,
        point: &[Gf],
    ) -> Option<(Gf, Gf)> {
        // EXPERIMENT (prover memory): no table of the weights. The value at
        // the point is linear in the weights. A term of the bit `b` goes
        // to the sum of its block with the equality weight of its low
        // coordinates. The blocks then take the weights of the high
        // coordinates. The sum is the value of `claim` at the point.
        let bits = self.shape.log_bits();
        if point.len() != bits {
            return None;
        }
        let (low, high) = point.split_at(bits.div_ceil(2));
        let bound = eq_table(low);
        let mut sums = LowSink::new(self.start, low.len(), &bound, 1 << high.len());
        let constant = self.project_into(gates, rows, keccak, exps, &mut sums)?;
        let _scope = counters::enter(Phase::RingSwitch);
        Some((dot(&sums.finish(), &eq_table(high)), constant))
    }

    /// EXPERIMENT (prover memory): the weights of `claim` into any place
    /// for the weights of the bits. Return the constant `K`. The terms
    /// are the terms of `claim`. No table of the weights exists.
    fn project_into<S: SlotSums + BitSums>(
        &self,
        gates: &GatePoint,
        rows: Option<&RowPoint>,
        keccak: Option<&KeccakPoint>,
        exps: Option<&ExpPoint>,
        sums: &mut S,
    ) -> Option<Gf> {
        let relation = self.relation;
        if gates.z.len() != arity(relation.gates.len())
            || gates.rho.len() != arity(relation.products.len())
            || rows.is_some() == relation.gf_rows.is_empty()
            || keccak.is_some() == relation.keccak.is_empty()
            || exps.is_some() == relation.gf_exps.is_empty()
            || self.start.checked_add(relation.bits)? > 1 << self.shape.log_bits()
        {
            return None;
        }
        let mut constant = {
            let _scope = counters::enter(Phase::BinaryGates);
            let weights = GateWeights::Short(eq_prefix(&gates.z, relation.gates.len(), Gf::ONE));
            project_slots(relation, &weights, &gates.rho, gates.eta, sums)
        };
        if let Some(rows) = rows {
            let _scope = counters::enter(Phase::GfRows);
            constant += rows.project_into(relation, self.start, sums)?;
        }
        if let Some(keccak) = keccak {
            let _scope = counters::enter(Phase::Keccak);
            constant += keccak.project_into(relation, self.start, sums)?;
        }
        if let Some(exps) = exps {
            let _scope = counters::enter(Phase::GfExp);
            exps.project_into(relation, self.start, sums)?;
        }
        Some(constant)
    }

    /// The number of variables of the row index. `None` without rows.
    fn row_arity(&self) -> Option<usize> {
        let rows = &self.relation.gf_rows;
        (!rows.is_empty()).then(|| arity(rows.rows.len()))
    }

    /// EXPERIMENT (Keccak claims): the number of variables of the cube of
    /// the permutation index and of the state. `None` without permutations.
    fn keccak_arity(&self) -> Option<usize> {
        KeccakPoint::variables(self.relation)
    }

    /// EXPERIMENT (SHA3 line): the number of variables of the index of
    /// the exponent rows. `None` without exponent rows.
    fn exp_arity(&self) -> Option<usize> {
        let exps = &self.relation.gf_exps;
        (!exps.is_empty()).then(|| arity(exps.rows.len()))
    }

    /// EXPERIMENT (row claims): the transposed map of the product rows.
    /// `bits` gives a value to each bit of the opening grid, and `constant`
    /// is the value of the constant one. Return the value of the forms
    /// `C`, `A` and `B` of each row. A word has the value
    /// `sum_i X^i * bits[first bit + i]`.
    fn row_forms(&self, bits: &SplitEq, constant: Gf) -> [Vec<Gf>; 3] {
        let rows = &self.relation.gf_rows;
        let words: Vec<_> = rows
            .words
            .iter()
            .map(|&slot| bits.word(self.start + slot as usize))
            .collect();
        let value = |form: usize| -> Vec<Gf> {
            rows.rows
                .iter()
                .map(|row| {
                    let form = &row.forms[form];
                    rows.terms(form)
                        .fold(form.constant * constant, |sum, (word, coefficient)| {
                            sum + coefficient * words[word]
                        })
                })
                .collect()
        };
        [value(2), value(0), value(1)]
    }

    /// The transposed map. `bits` gives a value to each bit of the opening
    /// grid, and `constant` is the value of the constant one. Return the
    /// value of each row of `A`, and of each row of `B` and `C`.
    fn forms(&self, bits: &SplitEq, constant: Gf) -> (Vec<Gf>, Vec<Gf>, Vec<Gf>) {
        let relation = self.relation;
        // The sum of the wires of a form, after the terms that `sum` holds.
        let value = |affine: &Affine, derived: &[Gf], mut sum: ProductSum| {
            let mut plain = if affine.constant() {
                constant
            } else {
                Gf::ZERO
            };
            for wire in relation.wires(affine) {
                match wire {
                    Wire::Witness(slot) => bits.add(&mut sum, self.start + slot as usize),
                    Wire::Derived(index) => plain += derived[index as usize],
                }
            }
            plain + sum.sum()
        };
        // A derived wire reads only the derived wires before it.
        let mut derived = Vec::with_capacity(relation.derived.len());
        for affine in &relation.derived {
            let next = value(affine, &derived, ProductSum::default());
            derived.push(next);
        }
        // EXPERIMENT (engineering pass): the gates run in pieces on the
        // threads of the pool. A gate reads only the derived values, so
        // the value of each gate is the serial value. A piece writes its
        // outputs and the operands of its product gates at their places,
        // which the count of the product gates before the piece gives.
        let gates = &relation.gates;
        let parts = crate::plonk::bitz::parallel::parts(gates.len());
        let size = gates.len().div_ceil(parts).max(1);
        let products_before: Vec<usize> = gates
            .chunks(size)
            .scan(0, |count, piece| {
                let before = *count;
                *count += piece.iter().filter(|gate| gate.product.is_some()).count();
                Some(before)
            })
            .collect();
        let mut outputs = vec![Gf::ZERO; gates.len()];
        let mut left = vec![Gf::ZERO; relation.products.len()];
        let mut right = vec![Gf::ZERO; relation.products.len()];
        let mut jobs = Vec::with_capacity(products_before.len());
        {
            let (mut left_rest, mut right_rest) = (&mut left[..], &mut right[..]);
            for ((piece, outputs), (index, &before)) in gates
                .chunks(size)
                .zip(outputs.chunks_mut(size))
                .zip(products_before.iter().enumerate())
            {
                let count = products_before
                    .get(index + 1)
                    .map_or(left_rest.len(), |&next| next - before);
                let (piece_left, later_left) = left_rest.split_at_mut(count);
                let (piece_right, later_right) = right_rest.split_at_mut(count);
                left_rest = later_left;
                right_rest = later_right;
                jobs.push((piece, outputs, piece_left, piece_right));
            }
        }
        let run = |(piece, outputs, left, right): (&[_], &mut [Gf], &mut [Gf], &mut [Gf])| {
            let mut product = 0;
            for (gate, output) in piece.iter().zip(outputs) {
                let gate: &crate::plonk::bitz::circuit::binary_circuit::Gate = gate;
                let mut sum = ProductSum::default();
                bits.add(&mut sum, self.start + gate.output as usize);
                *output = value(&gate.linear, &derived, sum);
                if let Some([a, b]) = &gate.product {
                    left[product] = value(a, &derived, ProductSum::default());
                    right[product] = value(b, &derived, ProductSum::default());
                    product += 1;
                }
            }
        };
        #[cfg(feature = "multicore")]
        jobs.into_par_iter().for_each(run);
        #[cfg(not(feature = "multicore"))]
        jobs.into_iter().for_each(run);
        (outputs, left, right)
    }
}

/// EXPERIMENT (prover memory): the values `scale * eq(point, i)` of the
/// indices `i` of a cube, as two short tables. The value of an index is
/// the product of one entry of each table. The table of all values has
/// 16 bytes for each witness bit. The two tables have `2 * sqrt` entries.
pub(in crate::plonk::bitz::proof) struct SplitEq {
    /// eq of the low coordinates.
    lo: Vec<Gf>,
    /// `scale` times eq of the high coordinates.
    hi: Vec<Gf>,
    split: usize,
}

impl SplitEq {
    pub(in crate::plonk::bitz::proof) fn new(point: &[Gf], scale: Gf) -> Self {
        let split = point.len().div_ceil(2);
        let (lo, hi) = point.split_at(split);
        Self {
            lo: eq_table(lo),
            hi: scaled_eq_table(hi, scale),
            split,
        }
    }

    /// Add the value of `index` to a sum of products.
    #[inline(always)]
    pub(in crate::plonk::bitz::proof) fn add(&self, sum: &mut ProductSum, index: usize) {
        sum.add(
            self.lo[index & (self.lo.len() - 1)],
            self.hi[index >> self.split],
        );
    }

    /// The value of `index`.
    #[inline]
    pub(in crate::plonk::bitz::proof) fn at(&self, index: usize) -> Gf {
        self.lo[index & (self.lo.len() - 1)] * self.hi[index >> self.split]
    }

    /// The value of a word: `sum_i X^i * value(first + i)`.
    pub(in crate::plonk::bitz::proof) fn word(&self, first: usize) -> Gf {
        let mut bit = first + WORD_BITS;
        // The rule of Horner, from the last run of the word to the first.
        // A run has one entry of the high table.
        let mut value = Gf::ZERO;
        while bit > first {
            let block = (bit - 1) >> self.split;
            let start = first.max(block << self.split);
            let mask = self.lo.len() - 1;
            let mut run = Gf::ZERO;
            for index in (start..bit).rev() {
                run = times_x(run) + self.lo[index & mask];
                value = times_x(value);
            }
            // `value` holds the later runs times X^(length of this run).
            value += run * self.hi[block];
            bit = start;
        }
        value
    }

    /// The values of the indices from `first` on.
    pub(in crate::plonk::bitz::proof) fn fill(&self, first: usize, values: &mut [Gf]) {
        let mask = self.lo.len() - 1;
        for (i, value) in values.iter_mut().enumerate() {
            let index = first + i;
            *value = self.lo[index & mask] * self.hi[index >> self.split];
        }
    }
}

/// The open claim of one proof: `scale * G(gates, point) = value` and
/// `K(gates) = constant`. For a circuit with product rows, `G` and `K`
/// are the sums of the gate part at `gates` and of the row part at `rows`.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct GateClaim {
    pub(in crate::plonk::bitz::proof) gates: GatePoint,
    /// EXPERIMENT (row claims): the challenges of the product-row proof.
    pub(in crate::plonk::bitz::proof) rows: Option<RowPoint>,
    /// EXPERIMENT (Keccak claims): the challenges of the Keccak proof and
    /// its open equations on the linear layer.
    pub(in crate::plonk::bitz::proof) keccak: Option<KeccakPoint>,
    /// EXPERIMENT (exponent rows): the challenges of the exponent-row proof.
    pub(in crate::plonk::bitz::proof) exps: Option<ExpPoint>,
    pub(in crate::plonk::bitz::proof) point: Vec<Gf>,
    pub(in crate::plonk::bitz::proof) scale: Gf,
    pub(in crate::plonk::bitz::proof) value: Gf,
    pub(in crate::plonk::bitz::proof) constant: Gf,
    /// The digest of the relation of the key that made the claim.
    pub(in crate::plonk::bitz::proof) key: [u8; 32],
}

impl GateClaim {
    /// Evaluate the matrix and compare.
    pub(in crate::plonk::bitz::proof) fn settle(&self, matrix: &Matrix<'_>) -> bool {
        self.key == *matrix.key
            && self
                .keccak
                .as_ref()
                .is_none_or(|point| point.layers_hold(false))
            && matrix
                .values(
                    &self.gates,
                    self.rows.as_ref(),
                    self.keccak.as_ref(),
                    self.exps.as_ref(),
                    &self.point,
                )
                .is_some_and(|(weight, constant)| {
                    self.scale * weight == self.value && constant == self.constant
                })
    }
}

/// The one claim of a fold: `L'(gates)(point) = value`. The point has one
/// coordinate for each bit variable and one more, `y`. The value of the
/// extended weight vector at the point is
/// `(1 + y) G(gates, bits) + y eq(bits, 0) K(gates)`.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct FoldedClaim {
    pub(in crate::plonk::bitz::proof) gates: GatePoint,
    /// EXPERIMENT (row claims): the point of the product rows.
    pub(in crate::plonk::bitz::proof) rows: Option<RowPoint>,
    /// EXPERIMENT (Keccak claims): the point of the Keccak permutations
    /// and the one open equation on the linear layer.
    pub(in crate::plonk::bitz::proof) keccak: Option<KeccakPoint>,
    /// EXPERIMENT (SHA3 line): the point of the exponent rows.
    pub(in crate::plonk::bitz::proof) exps: Option<ExpPoint>,
    pub(in crate::plonk::bitz::proof) point: Vec<Gf>,
    pub(in crate::plonk::bitz::proof) value: Gf,
    /// The digest of the relation of the key that checked the fold.
    pub(in crate::plonk::bitz::proof) key: [u8; 32],
}

impl FoldedClaim {
    /// Evaluate the matrix and compare.
    pub(in crate::plonk::bitz::proof) fn settle(&self, matrix: &Matrix<'_>) -> bool {
        let Some((&y, bits)) = self.point.split_last() else {
            return false;
        };
        self.key == *matrix.key
            && self
                .keccak
                .as_ref()
                .is_none_or(|point| point.layers_hold(true))
            && matrix
                .values(
                    &self.gates,
                    self.rows.as_ref(),
                    self.keccak.as_ref(),
                    self.exps.as_ref(),
                    bits,
                )
                .is_some_and(|(weight, constant)| {
                    (Gf::ONE + y) * weight + constant_weight(bits, y) * constant == self.value
                })
    }
}

/// The weight of the constant at an extended point: eq of the point with
/// the index `2^log_bits`.
fn constant_weight(bits: &[Gf], y: Gf) -> Gf {
    bits.iter().fold(y, |all, &x| all * (x + Gf::ONE))
}

/// One input of a fold.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz::proof) enum FoldInput<'a> {
    Proof(&'a GateClaim),
    Folded(&'a FoldedClaim),
}

/// One equation `scale * L'(point) = value` of an input.
struct Entry {
    /// `None` is the index of the constant.
    point: Option<Vec<Gf>>,
    scale: Gf,
    value: Gf,
}

impl FoldInput<'_> {
    fn gates(&self) -> &GatePoint {
        match self {
            Self::Proof(claim) => &claim.gates,
            Self::Folded(claim) => &claim.gates,
        }
    }

    fn rows(&self) -> Option<&RowPoint> {
        match self {
            Self::Proof(claim) => claim.rows.as_ref(),
            Self::Folded(claim) => claim.rows.as_ref(),
        }
    }

    /// The input holds a point of the product rows.
    pub(in crate::plonk::bitz::proof) fn has_rows(&self) -> bool {
        self.rows().is_some()
    }

    fn keccak(&self) -> Option<&KeccakPoint> {
        match self {
            Self::Proof(claim) => claim.keccak.as_ref(),
            Self::Folded(claim) => claim.keccak.as_ref(),
        }
    }

    /// The input holds a point of the Keccak permutations.
    pub(in crate::plonk::bitz::proof) fn has_keccak(&self) -> bool {
        self.keccak().is_some()
    }

    fn exps(&self) -> Option<&ExpPoint> {
        match self {
            Self::Proof(claim) => claim.exps.as_ref(),
            Self::Folded(claim) => claim.exps.as_ref(),
        }
    }

    /// The input holds a point of the exponent rows.
    pub(in crate::plonk::bitz::proof) fn has_exps(&self) -> bool {
        self.exps().is_some()
    }

    fn key(&self) -> &[u8; 32] {
        match self {
            Self::Proof(claim) => &claim.key,
            Self::Folded(claim) => &claim.key,
        }
    }

    /// The equations of the input on the extended bit cube.
    fn entries(&self, bits: usize) -> Option<Vec<Entry>> {
        match self {
            Self::Proof(claim) => (claim.point.len() == bits).then(|| {
                let mut point = claim.point.clone();
                point.push(Gf::ZERO);
                vec![
                    Entry {
                        point: Some(point),
                        scale: claim.scale,
                        value: claim.value,
                    },
                    Entry {
                        point: None,
                        scale: Gf::ONE,
                        value: claim.constant,
                    },
                ]
            }),
            Self::Folded(claim) => (claim.point.len() == bits + 1).then(|| {
                vec![Entry {
                    point: Some(claim.point.clone()),
                    scale: Gf::ONE,
                    value: claim.value,
                }]
            }),
        }
    }

    /// All bytes of the input: its kind, its key and each field element.
    fn bytes(&self) -> Vec<u8> {
        let gates = self.gates();
        let (kind, fields): (u8, Vec<Gf>) = match self {
            Self::Proof(claim) => (
                0,
                claim
                    .point
                    .iter()
                    .copied()
                    .chain([claim.scale, claim.value, claim.constant])
                    .collect(),
            ),
            Self::Folded(claim) => (
                1,
                claim.point.iter().copied().chain([claim.value]).collect(),
            ),
        };
        let mut bytes = vec![kind];
        bytes.extend_from_slice(self.key());
        for field in gates
            .z
            .iter()
            .chain(&gates.rho)
            .chain([&gates.eta])
            .chain(&fields)
        {
            bytes.extend_from_slice(&field.to_bytes());
        }
        // EXPERIMENT (row claims): the point of the product rows.
        if let Some(rows) = self.rows() {
            for field in rows.tau.iter().chain(&rows.r).chain([&rows.eta]) {
                bytes.extend_from_slice(&field.to_bytes());
            }
        }
        // EXPERIMENT (Keccak claims): the point of the permutations and
        // each open equation on the linear layer.
        if let Some(keccak) = self.keccak() {
            for field in keccak.fields() {
                bytes.extend_from_slice(&field.to_bytes());
            }
        }
        // EXPERIMENT (SHA3 line): the point of the exponent rows.
        if let Some(exps) = self.exps() {
            for field in exps.tau.iter().chain(&exps.leaf).chain([&exps.eta]) {
                bytes.extend_from_slice(&field.to_bytes());
            }
        }
        bytes
    }
}

/// The proof bytes and the transcript of a fold.
enum Bytes<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

struct Io<'a> {
    transcript: Blake3Transcript,
    bytes: Bytes<'a>,
}

impl<'a> Io<'a> {
    /// The work for one challenge. It is the work of `Exchange::scalar`.
    const WORK_BITS: u32 = 2;

    /// The transcript absorbs the name of the matrix, its sizes and each
    /// input in full. An input of another key is a failure.
    fn new(
        mut transcript: Blake3Transcript,
        matrix: &Matrix<'_>,
        inputs: &[FoldInput<'_>],
        bytes: Bytes<'a>,
    ) -> Option<Self> {
        let relation = matrix.relation;
        let gates = arity(relation.gates.len());
        let products = arity(relation.products.len());
        // EXPERIMENT (row claims): each input of a circuit with product
        // rows holds a row point, and no other input holds one.
        let rows = matrix.row_arity();
        // EXPERIMENT (Keccak claims): the same rule for the Keccak point.
        let permutations = matrix.keccak_arity();
        // EXPERIMENT (SHA3 line): the same rule for the exponent rows.
        let exps = matrix.exp_arity();
        if inputs.is_empty()
            || inputs.iter().any(|input| {
                input.key() != matrix.key
                    || input.gates().z.len() != gates
                    || input.gates().rho.len() != products
                    || input.rows().map(|point| (point.tau.len(), point.r.len()))
                        != rows.map(|rows| (rows, rows))
                    || input
                        .exps()
                        .map(|point| (point.tau.len(), point.leaf.len()))
                        != exps.map(|rows| (rows, rows + gf_exp::TREE))
                    || input.keccak().is_some() != permutations.is_some()
                    || input.keccak().is_some_and(|point| {
                        !point.fits(relation)
                            || !point.has_shape(matches!(input, FoldInput::Folded(_)))
                    })
            })
        {
            return None;
        }
        transcript.absorb_slice(matrix.key);
        transcript.absorb_slice(&[matrix.shape.log_bits() as u8, gates as u8, products as u8]);
        if let Some(rows) = rows {
            transcript.absorb_slice(&[rows as u8]);
        }
        if let Some(permutations) = permutations {
            transcript.absorb_slice(b"keccak");
            transcript.absorb_slice(&[permutations as u8]);
        }
        if let Some(exps) = exps {
            transcript.absorb_slice(b"exps");
            transcript.absorb_slice(&[exps as u8]);
        }
        transcript.absorb_slice(&(inputs.len() as u64).to_le_bytes());
        for input in inputs {
            transcript.absorb_slice(&input.bytes());
        }
        Some(Self { transcript, bytes })
    }

    /// Send (prover) or read (verifier) one field element and absorb it.
    fn field(&mut self, produce: impl FnOnce() -> Gf) -> Option<Gf> {
        let value = match &mut self.bytes {
            Bytes::Prove(bytes) => {
                let value = produce();
                bytes.extend_from_slice(&value.to_bytes());
                value
            }
            Bytes::Verify(bytes) => {
                let (value, rest) = bytes.split_at_checked(size_of::<Gf>())?;
                *bytes = rest;
                Gf::from_bytes(value.try_into().ok()?)
            }
        };
        self.transcript.absorb_slice(&value.to_bytes());
        Some(value)
    }

    /// One challenge, after its work nonce.
    fn challenge(&mut self) -> Option<Gf> {
        match &mut self.bytes {
            Bytes::Prove(bytes) => {
                let nonce = self.transcript.grind(Self::WORK_BITS);
                bytes.extend_from_slice(&u16::try_from(nonce).ok()?.to_le_bytes());
            }
            Bytes::Verify(bytes) => {
                let (nonce, rest) = bytes.split_at_checked(2)?;
                *bytes = rest;
                let nonce = u64::from(u16::from_le_bytes(nonce.try_into().ok()?));
                self.transcript.check_work(nonce, Self::WORK_BITS)?;
            }
        }
        Some(self.transcript.field())
    }
}

/// The powers `x, x^2, ...` of a challenge.
fn powers(x: Gf, count: usize) -> Vec<Gf> {
    let mut power = Gf::ONE;
    (0..count)
        .map(|_| {
            power *= x;
            power
        })
        .collect()
}

/// eq(a, b) for two points.
fn eq_at(a: &[Gf], b: &[Gf]) -> Gf {
    a.iter()
        .zip(b)
        .fold(Gf::ONE, |all, (&x, &y)| all * (x + y + Gf::ONE))
}

/// The table of `scale * eq(point, .)`.
fn scaled_eq_table(point: &[Gf], scale: Gf) -> Vec<Gf> {
    let mut weights = Vec::with_capacity(1 << point.len());
    weights.push(scale);
    for &x in point {
        for i in 0..weights.len() {
            let hi = weights[i] * x;
            weights[i] += hi;
            weights.push(hi);
        }
    }
    weights
}

/// The first `len` entries of the table of `scale * eq(point, .)`. This
/// costs about `len` products: it binds the high coordinates first.
pub(in crate::plonk::bitz::proof) fn eq_prefix(point: &[Gf], len: usize, scale: Gf) -> Vec<Gf> {
    let len = len.min(1 << point.len());
    if len == 0 {
        return Vec::new();
    }
    // EXPERIMENT (row claims): one buffer for all levels. A level grows in
    // place from its last entry down, so no entry is read after its place
    // is written. The products are the products of the form with one
    // buffer for each level.
    let mut table = vec![Gf::ZERO; len];
    table[0] = scale;
    for (i, &x) in point.iter().enumerate().rev() {
        let size = len.div_ceil(1 << i);
        for parent in (0..size.div_ceil(2)).rev() {
            let lo = table[parent];
            let hi = lo * x;
            if 2 * parent + 1 < size {
                table[2 * parent + 1] = hi;
            }
            table[2 * parent] = lo + hi;
        }
    }
    table
}

/// The number of rounds that the prover runs on sums over the high bits.
const SMALL_ROUNDS: usize = 8;

/// EXPERIMENT (prover memory): the two passes that the prover of a
/// sumcheck makes over one multilinear table. A table can be a vector in
/// memory. It can also be a rule that gives each term of each entry: the
/// two passes are linear in the table, so a term goes to its sum at once
/// and no vector of the entries exists.
///
/// EXPERIMENT (engineering pass): a table is `Send` and `Sync`, so the
/// passes over the tables of several groups run on the threads of the pool.
trait Passes: Send + Sync {
    /// For each vector of `high`, the sums over the high bits: entry `u`
    /// is the sum of `table[u + 2^low * h] * high[h]`.
    fn high_sums(&self, low: usize, high: &[Vec<Gf>]) -> Option<Vec<Vec<Gf>>>;

    /// The table with its `low` low bits bound: entry `h` is the sum of
    /// `table[u + 2^low * h] * weights[u]`. The result has `len` entries.
    fn fold_low(&self, low: usize, weights: &[Gf], len: usize) -> Option<Vec<Gf>>;
}

/// A multilinear table in memory. Each entry after `values` is zero.
struct Table {
    values: Vec<Gf>,
}

impl Table {
    fn plain(values: Vec<Gf>) -> Self {
        Self { values }
    }
}

impl Passes for Table {
    fn high_sums(&self, low: usize, high: &[Vec<Gf>]) -> Option<Vec<Vec<Gf>>> {
        high.iter()
            .map(|high| {
                let empty = || -> Vec<ProductSum> {
                    (0..1 << low).map(|_| ProductSum::default()).collect()
                };
                let add = |mut sums: Vec<ProductSum>, (values, &weight): (&[Gf], &Gf)| {
                    if weight != Gf::ZERO {
                        for (sum, &value) in sums.iter_mut().zip(values) {
                            sum.add(value, weight);
                        }
                    }
                    sums
                };
                // EXPERIMENT (engineering pass): the blocks of the table
                // run on the threads of the pool, each into its own sums.
                // The sums are XOR sums, so the merge gives the serial sums.
                #[cfg(feature = "multicore")]
                let sums = self
                    .values
                    .par_chunks(1 << low)
                    .zip(high.par_iter())
                    .with_min_len(1 << 10)
                    .fold(empty, add)
                    .reduce(empty, merge_sums);
                #[cfg(not(feature = "multicore"))]
                let sums = self.values.chunks(1 << low).zip(high).fold(empty(), add);
                (self.values.len().div_ceil(1 << low) <= high.len())
                    .then(|| sums.into_iter().map(ProductSum::sum).collect())
            })
            .collect()
    }

    fn fold_low(&self, low: usize, weights: &[Gf], len: usize) -> Option<Vec<Gf>> {
        let mut folded = vec![Gf::ZERO; len];
        let fold = |(values, target): (&[Gf], &mut Gf)| {
            let mut sum = ProductSum::default();
            for (&value, &weight) in values.iter().zip(weights) {
                sum.add(value, weight);
            }
            *target = sum.sum();
        };
        // EXPERIMENT (engineering pass): each entry of the result is its
        // own sum, so the entries run on the threads of the pool.
        #[cfg(feature = "multicore")]
        self.values
            .par_chunks(1 << low)
            .zip(folded.par_iter_mut())
            .with_min_len(1 << 10)
            .for_each(fold);
        #[cfg(not(feature = "multicore"))]
        self.values.chunks(1 << low).zip(&mut folded).for_each(fold);
        (self.values.len().div_ceil(1 << low) <= len).then_some(folded)
    }
}

/// EXPERIMENT (engineering pass): the merge of two vectors of partial XOR
/// sums.
#[cfg(feature = "multicore")]
fn merge_sums(mut left: Vec<ProductSum>, right: Vec<ProductSum>) -> Vec<ProductSum> {
    for (left, right) in left.iter_mut().zip(&right) {
        left.merge(right);
    }
    left
}

/// EXPERIMENT (prover memory): two tables of the Keccak side on the cube
/// of the permutation index (high bits) and of the state (low bits). A
/// state cube has 2^12 cells and 1600 of them hold a bit. This table holds
/// the 1600 values of each permutation, in the order of the state bits.
/// The cell of the state bit `64 * (x + 5 * y) + z` is `z + 64 * x + 512 * y`.
pub(in crate::plonk::bitz::proof) struct StateTable {
    /// The values of the permutations of the circuit.
    pub(in crate::plonk::bitz::proof) states: Vec<Gf>,
    /// The values of each permutation above the count. Empty: all zero.
    pub(in crate::plonk::bitz::proof) tail: Vec<Gf>,
    /// The number of state cubes of the table.
    pub(in crate::plonk::bitz::proof) cubes: usize,
}

impl StateTable {
    /// The pieces of the table that hold values: the index of the piece
    /// of 2^8 entries, and its first values. The other values are zero.
    /// The 256 cells with `y` and `x < 4` are four lanes of the state in
    /// order. The 256 cells with `y` and `x >= 4` start with one lane.
    fn pieces(&self) -> impl Iterator<Item = (usize, &[Gf])> + '_ {
        const PIECE: usize = 1 << SMALL_ROUNDS;
        (0..self.cubes).flat_map(move |index| {
            let state = self
                .states
                .get(STATE_BITS * index..STATE_BITS * (index + 1))
                .unwrap_or(&self.tail);
            let pieces = (keccak::CUBE / PIECE) * index;
            (0..if state.is_empty() { 0 } else { 5 }).flat_map(move |y| {
                [
                    (pieces + 2 * y, &state[320 * y..320 * y + 256]),
                    (pieces + 2 * y + 1, &state[320 * y + 256..320 * y + 320]),
                ]
            })
        })
    }
}

impl Passes for StateTable {
    fn high_sums(&self, low: usize, high: &[Vec<Gf>]) -> Option<Vec<Vec<Gf>>> {
        if low != SMALL_ROUNDS {
            return None;
        }
        high.iter()
            .map(|high| {
                let mut sums: Vec<_> = (0..1 << low).map(|_| ProductSum::default()).collect();
                for (piece, values) in self.pieces() {
                    let weight = *high.get(piece)?;
                    if weight != Gf::ZERO {
                        for (sum, &value) in sums.iter_mut().zip(values) {
                            sum.add(value, weight);
                        }
                    }
                }
                Some(sums.into_iter().map(ProductSum::sum).collect())
            })
            .collect()
    }

    fn fold_low(&self, low: usize, weights: &[Gf], len: usize) -> Option<Vec<Gf>> {
        if low != SMALL_ROUNDS {
            return None;
        }
        let mut folded = vec![Gf::ZERO; len];
        for (piece, values) in self.pieces() {
            let mut sum = ProductSum::default();
            for (&value, &weight) in values.iter().zip(weights) {
                sum.add(value, weight);
            }
            *folded.get_mut(piece)? = sum.sum();
        }
        Some(folded)
    }
}

/// EXPERIMENT (engineering pass): a table of the Keccak side that each
/// pass makes and drops after. The values are the values of
/// `keccak::state_form`, so each pass gives the sums of the table in memory.
/// A note step has two such tables of 97 MiB each; in memory they lived
/// through the whole sumcheck of the gates.
struct LazyState<'a> {
    relation: &'a BinaryCircuit,
    start: usize,
    bits: &'a SplitEq,
    constant: Gf,
    form: keccak::StateForm,
}

impl LazyState<'_> {
    fn table(&self) -> StateTable {
        keccak::state_form(
            self.relation,
            self.start,
            self.bits,
            self.constant,
            self.form,
        )
    }
}

impl Passes for LazyState<'_> {
    fn high_sums(&self, low: usize, high: &[Vec<Gf>]) -> Option<Vec<Vec<Gf>>> {
        self.table().high_sums(low, high)
    }

    fn fold_low(&self, low: usize, weights: &[Gf], len: usize) -> Option<Vec<Gf>> {
        self.table().fold_low(low, weights, len)
    }
}

/// EXPERIMENT (prover memory): the first pass over a weight vector of the
/// bits with no table. A term `weight` of the bit `b` adds
/// `weight * high[b >> low]` to the sum `b mod 2^low`.
struct HighSink<'a> {
    /// The first bit of the circuit slots.
    start: usize,
    low: usize,
    high: &'a [Vec<Gf>],
    /// The vectors of `high` that are not zero on the bits of the grid.
    active: Vec<usize>,
    sums: Vec<Vec<ProductSum>>,
    /// Sums of terms that need no product.
    plain: Vec<Vec<Gf>>,
}

impl<'a> HighSink<'a> {
    fn new(start: usize, low: usize, log_bits: usize, high: &'a [Vec<Gf>]) -> Self {
        let grid = (1usize << log_bits) >> low;
        Self {
            start,
            low,
            high,
            active: (0..high.len())
                .filter(|&k| high[k].iter().take(grid).any(|&x| x != Gf::ZERO))
                .collect(),
            sums: high
                .iter()
                .map(|_| (0..1 << low).map(|_| ProductSum::default()).collect())
                .collect(),
            plain: high.iter().map(|_| vec![Gf::ZERO; 1 << low]).collect(),
        }
    }

    /// A term at any index of the extended cube.
    fn add_any(&mut self, index: usize, weight: Gf) -> Option<()> {
        let mask = (1 << self.low) - 1;
        for (sums, high) in self.sums.iter_mut().zip(self.high) {
            sums[index & mask].add(weight, *high.get(index >> self.low)?);
        }
        Some(())
    }

    fn finish(self) -> Vec<Vec<Gf>> {
        self.sums
            .into_iter()
            .zip(self.plain)
            .map(|(sums, plain)| {
                sums.into_iter()
                    .zip(plain)
                    .map(|(sum, plain)| sum.sum() + plain)
                    .collect()
            })
            .collect()
    }
}

impl BitSums for HighSink<'_> {
    #[inline(always)]
    fn add_bit(&mut self, bit: usize, weight: Gf) -> Option<()> {
        let mask = (1 << self.low) - 1;
        for &k in &self.active {
            self.sums[k][bit & mask].add(weight, *self.high[k].get(bit >> self.low)?);
        }
        Some(())
    }

    fn add_scaled(&mut self, first: usize, scale: Gf, weights: &[Gf]) -> Option<()> {
        let size = 1usize << self.low;
        let mut bit = first;
        let mut rest = weights;
        // A run has one entry of each vector of `high`.
        while !rest.is_empty() {
            let offset = bit & (size - 1);
            let (run, next) = rest.split_at(rest.len().min(size - offset));
            for &k in &self.active {
                let scale = scale * *self.high[k].get(bit >> self.low)?;
                for (sum, &weight) in self.sums[k][offset..].iter_mut().zip(run) {
                    sum.add(scale, weight);
                }
            }
            bit += run.len();
            rest = next;
        }
        Some(())
    }

    fn add_word(&mut self, first: usize, mut weight: Gf) -> Option<()> {
        let size = 1usize << self.low;
        let end = first + WORD_BITS;
        let mut bit = first;
        while bit < end {
            let offset = bit & (size - 1);
            let run = (end - bit).min(size - offset);
            for &k in &self.active {
                let mut term = weight * *self.high[k].get(bit >> self.low)?;
                for target in &mut self.plain[k][offset..offset + run] {
                    *target += term;
                    term = times_x(term);
                }
            }
            for _ in 0..run {
                weight = times_x(weight);
            }
            bit += run;
        }
        Some(())
    }
}

impl SlotSums for HighSink<'_> {
    #[inline(always)]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        // `Matrix::project_into` checks that each slot is on the grid, and
        // each vector of `high` covers the grid.
        let bit = self.start + slot as usize;
        let mask = (1 << self.low) - 1;
        for &k in &self.active {
            self.sums[k][bit & mask].add(coefficient, self.high[k][bit >> self.low]);
        }
    }
}

/// EXPERIMENT (prover memory): the second pass over a weight vector of
/// the bits with no table. A term `weight` of the bit `b` adds
/// `weight * bound[b mod 2^low]` to the entry `b >> low`.
struct LowSink<'a> {
    start: usize,
    low: usize,
    bound: &'a [Gf],
    folded: Vec<ProductSum>,
}

impl<'a> LowSink<'a> {
    fn new(start: usize, low: usize, bound: &'a [Gf], len: usize) -> Self {
        Self {
            start,
            low,
            bound,
            folded: (0..len).map(|_| ProductSum::default()).collect(),
        }
    }

    fn finish(self) -> Vec<Gf> {
        self.folded.into_iter().map(ProductSum::sum).collect()
    }
}

impl BitSums for LowSink<'_> {
    #[inline(always)]
    fn add_bit(&mut self, bit: usize, weight: Gf) -> Option<()> {
        let mask = (1 << self.low) - 1;
        self.folded
            .get_mut(bit >> self.low)?
            .add(weight, self.bound[bit & mask]);
        Some(())
    }

    fn add_scaled(&mut self, first: usize, scale: Gf, weights: &[Gf]) -> Option<()> {
        let size = 1usize << self.low;
        let mut bit = first;
        let mut rest = weights;
        while !rest.is_empty() {
            let offset = bit & (size - 1);
            let (run, next) = rest.split_at(rest.len().min(size - offset));
            let mut sum = ProductSum::default();
            for (&weight, &bound) in run.iter().zip(&self.bound[offset..]) {
                sum.add(weight, bound);
            }
            self.folded.get_mut(bit >> self.low)?.add(scale, sum.sum());
            bit += run.len();
            rest = next;
        }
        Some(())
    }

    fn add_word(&mut self, first: usize, mut weight: Gf) -> Option<()> {
        let size = 1usize << self.low;
        let end = first + WORD_BITS;
        let mut bit = first;
        while bit < end {
            let offset = bit & (size - 1);
            let run = (end - bit).min(size - offset);
            // The rule of Horner: the sum of `X^i * bound[offset + i]`.
            let bound = self.bound[offset..offset + run]
                .iter()
                .rev()
                .fold(Gf::ZERO, |value, &bound| times_x(value) + bound);
            self.folded.get_mut(bit >> self.low)?.add(weight, bound);
            for _ in 0..run {
                weight = times_x(weight);
            }
            bit += run;
        }
        Some(())
    }
}

impl SlotSums for LowSink<'_> {
    #[inline(always)]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        // `Matrix::project_into` checks that each slot is on the grid, and
        // `fold_low` checks that the entries cover the grid.
        let bit = self.start + slot as usize;
        let mask = (1 << self.low) - 1;
        self.folded[bit >> self.low].add(coefficient, self.bound[bit & mask]);
    }
}

/// EXPERIMENT (prover memory): the extended weight vector of one input of
/// a fold, with no table: the weight of each bit of the opening grid, and
/// the constant at the index `2^log_bits`. Each pass runs the projection
/// of the gates, of the product rows, of the permutations and of the
/// exponent rows, and each term goes to its sum.
struct Projected<'a> {
    matrix: &'a Matrix<'a>,
    input: FoldInput<'a>,
}

impl Projected<'_> {
    fn project<S: SlotSums + BitSums>(&self, sums: &mut S) -> Option<Gf> {
        self.matrix.project_into(
            self.input.gates(),
            self.input.rows(),
            self.input.keccak(),
            self.input.exps(),
            sums,
        )
    }
}

impl Passes for Projected<'_> {
    fn high_sums(&self, low: usize, high: &[Vec<Gf>]) -> Option<Vec<Vec<Gf>>> {
        let bits = self.matrix.shape.log_bits();
        if high.iter().any(|high| high.len() << low <= 1 << bits) {
            return None;
        }
        let mut sums = HighSink::new(self.matrix.start, low, bits, high);
        let constant = self.project(&mut sums)?;
        sums.add_any(1 << bits, constant)?;
        Some(sums.finish())
    }

    fn fold_low(&self, low: usize, weights: &[Gf], len: usize) -> Option<Vec<Gf>> {
        let bits = self.matrix.shape.log_bits();
        if len << low <= 1 << bits || weights.len() != 1 << low {
            return None;
        }
        let mut sums = LowSink::new(self.matrix.start, low, weights, len);
        let constant = self.project(&mut sums)?;
        sums.add_bit(1 << bits, constant)?;
        Some(sums.finish())
    }
}

/// A table and the weights of its entries. Both have the same length.
struct Pair {
    table: Vec<Gf>,
    weights: Vec<Gf>,
}

impl Pair {
    /// The constant and the quadratic coefficient of the round polynomial.
    fn round(&self) -> [Gf; 2] {
        let mut constant = ProductSum::default();
        let mut quadratic = ProductSum::default();
        for (a, b) in self.table.chunks_exact(2).zip(self.weights.chunks_exact(2)) {
            constant.add(a[0], b[0]);
            quadratic.add(a[0] + a[1], b[0] + b[1]);
        }
        [constant.sum(), quadratic.sum()]
    }

    fn bind(&mut self, x: Gf) {
        for values in [&mut self.table, &mut self.weights] {
            for i in 0..values.len() / 2 {
                values[i] = interpolate(values[2 * i], values[2 * i + 1], x);
            }
            values.truncate(values.len() / 2);
        }
    }
}

/// The weights `coefficient * eq(point, .)`.
struct Weight {
    coefficient: Gf,
    point: Vec<Gf>,
}

/// Where the prover gets a table from.
enum Source<'a> {
    /// A table that several weights or several steps use.
    Shared(&'a dyn Passes),
    /// Table `j` of the function that the sumcheck gets. The prover can
    /// compute it again.
    Made(usize),
}

/// One table with the weights of its entries. The summand of the
/// sumcheck is the table times the sum of its weights.
struct Group<'a> {
    source: Source<'a>,
    weights: Vec<Weight>,
}

/// A group after the first pass over its table: for each weight, the
/// sums over the high bits and the weights of the low bits.
struct Prepared<'a> {
    group: Group<'a>,
    kept: Option<Box<dyn Passes + 'a>>,
    small: Vec<Pair>,
}

type Make<'a, 'b> = &'a (dyn Fn(usize) -> Option<Box<dyn Passes + 'b>> + Sync);

impl<'a> Prepared<'a> {
    /// The first pass. With `keep`, a made table stays in memory for the
    /// second pass. Without it, the second pass computes the table again.
    fn new(variables: usize, group: Group<'a>, make: Make<'_, 'a>, keep: bool) -> Option<Self> {
        let low = variables.min(SMALL_ROUNDS);
        let made = match group.source {
            Source::Made(j) => Some(make(j)?),
            Source::Shared(_) => None,
        };
        let table = match &group.source {
            Source::Shared(table) => *table,
            Source::Made(_) => made.as_deref()?,
        };
        let points = group
            .weights
            .iter()
            .map(|weight| {
                (weight.point.len() == variables)
                    .then(|| weight.point.split_at_checked(low))
                    .flatten()
            })
            .collect::<Option<Vec<_>>>()?;
        let high: Vec<_> = points.iter().map(|(_, rest)| eq_table(rest)).collect();
        let small = table
            .high_sums(low, &high)?
            .into_iter()
            .zip(&points)
            .zip(&group.weights)
            .map(|((table, (first, _)), weight)| Pair {
                table,
                weights: scaled_eq_table(first, weight.coefficient),
            })
            .collect();
        Some(Self {
            group,
            kept: if keep { made } else { None },
            small,
        })
    }

    /// The sum of the summand of this group over the cube.
    fn sum(&self) -> Gf {
        self.small
            .iter()
            .fold(Gf::ZERO, |sum, pair| sum + dot(&pair.table, &pair.weights))
    }
}

/// EXPERIMENT (engineering pass): the first pass of several groups, each
/// on a thread of the pool. The result keeps the order of the jobs, and
/// each group is the group of `Prepared::new` on one thread.
fn prepare_all<'a>(jobs: Vec<(usize, Group<'a>, Make<'_, 'a>, bool)>) -> Option<Vec<Prepared<'a>>> {
    let prepare = |(variables, group, make, keep): (usize, Group<'a>, Make<'_, 'a>, bool)| {
        Prepared::new(variables, group, make, keep)
    };
    #[cfg(feature = "multicore")]
    let prepared = jobs.into_par_iter().map(prepare).collect();
    #[cfg(not(feature = "multicore"))]
    let prepared = jobs.into_iter().map(prepare).collect();
    prepared
}

/// Send the messages of `count` rounds and bind each pair.
fn rounds(io: &mut Io<'_>, pairs: &mut [Pair], count: usize) -> Option<Vec<Gf>> {
    let mut point = Vec::with_capacity(count);
    for _ in 0..count {
        let [constant, quadratic] = pairs
            .iter()
            .map(Pair::round)
            .fold([Gf::ZERO; 2], |[a, b], [c, d]| [a + c, b + d]);
        io.field(|| constant)?;
        io.field(|| quadratic)?;
        let x = io.challenge()?;
        pairs.iter_mut().for_each(|pair| pair.bind(x));
        point.push(x);
    }
    Some(point)
}

/// The prover of one sumcheck of the fold, on `variables` bits. The first
/// rounds run on the sums over the high bits. Then one pass over each
/// table binds its low bits at the challenges of these rounds, and the
/// other rounds run on the short tables.
///
/// Return the point and the value of each table at the point.
fn prove_sum<'a>(
    io: &mut Io<'_>,
    variables: usize,
    groups: Vec<Prepared<'a>>,
    make: Make<'_, 'a>,
) -> Option<(Vec<Gf>, Vec<Gf>)> {
    let low = variables.min(SMALL_ROUNDS);
    let mut spans = Vec::with_capacity(groups.len());
    let mut small = Vec::new();
    let mut sources = Vec::with_capacity(groups.len());
    for group in groups {
        spans.push(small.len()..small.len() + group.small.len());
        small.extend(group.small);
        sources.push((group.group, group.kept));
    }
    let mut point = rounds(io, &mut small, low)?;
    if low == variables {
        let values = spans
            .iter()
            .map(|span| small.get(span.start).map(|pair| pair.table[0]))
            .collect::<Option<_>>()?;
        return Some((point, values));
    }
    let bound = eq_table(&point);
    let len = 1 << (variables - low);
    let second_pass = |((group, kept), span): (
        (Group<'a>, Option<Box<dyn Passes + 'a>>),
        std::ops::Range<usize>,
    )| {
        let made = match (&group.source, kept) {
            (Source::Made(_), Some(table)) => Some(table),
            (Source::Made(j), None) => Some(make(*j)?),
            (Source::Shared(_), _) => None,
        };
        let table = match &group.source {
            Source::Shared(table) => *table,
            Source::Made(_) => made.as_deref()?,
        };
        let mut weights = vec![Gf::ZERO; len];
        for (weight, pair) in group.weights.iter().zip(&small[span]) {
            // The bound weights of the first rounds are one value.
            let scaled = scaled_eq_table(&weight.point[low..], pair.weights[0]);
            for (sum, value) in weights.iter_mut().zip(scaled) {
                *sum += value;
            }
        }
        Some(Pair {
            table: table.fold_low(low, &bound, len)?,
            weights,
        })
    };
    // EXPERIMENT (engineering pass): the second pass of each group runs on
    // a thread of the pool. The pairs keep the order of the groups.
    let sources: Vec<_> = sources.into_iter().zip(spans).collect();
    #[cfg(feature = "multicore")]
    let mut pairs: Vec<Pair> = sources
        .into_par_iter()
        .map(second_pass)
        .collect::<Option<_>>()?;
    #[cfg(not(feature = "multicore"))]
    let mut pairs: Vec<Pair> = sources
        .into_iter()
        .map(second_pass)
        .collect::<Option<_>>()?;
    point.extend(rounds(io, &mut pairs, variables - low)?);
    Some((point, pairs.iter().map(|pair| pair.table[0]).collect()))
}

/// The verifier of one sumcheck: the point and the last claim.
fn check_sum(io: &mut Io<'_>, variables: usize, mut claim: Gf) -> Option<(Vec<Gf>, Gf)> {
    let sent = || -> Gf { unreachable!("the verifier reads each message") };
    let mut point = Vec::with_capacity(variables);
    for _ in 0..variables {
        let constant = io.field(sent)?;
        let quadratic = io.field(sent)?;
        let x = io.challenge()?;
        claim = constant + x * (claim + (x + Gf::ONE) * quadratic);
        point.push(x);
    }
    Some((point, claim))
}

/// The prover keeps the tables of the inputs in memory when they need
/// less than this number of bytes. Else it computes each table two times.
const KEEP_BYTES: usize = 1 << 29;

/// The claim of one input on one side of the fold. A side is a triple of
/// matrices: the bit gates, or the product rows. The weights of the three
/// sums of the input are `scale`, `scale * eta` and `scale * eta^2`.
struct SidePoint<'a> {
    scale: Gf,
    eta: Gf,
    /// The point of the first index: the products, or the rows at `r`.
    first: &'a [Gf],
    /// The point of the second index: the gates, or the rows at `tau`.
    second: &'a [Gf],
}

/// The checks of the two sumchecks of one side. `claim` is the sum of the
/// two sums over the first index, and `output_sum` is the sum over the
/// second index that the prover sent. Return the two points and the
/// values of the three matrices: the one of the second index, then the
/// two of the first index.
fn check_side(
    io: &mut Io<'_>,
    [first, second]: [usize; 2],
    points: &[SidePoint<'_>],
    claim: Gf,
    output_sum: Gf,
) -> Option<(Vec<Gf>, Vec<Gf>, [Gf; 3])> {
    let sent = || -> Gf { unreachable!("the verifier reads each message") };
    let (first_point, last) = check_sum(io, first, claim)?;
    let left_value = io.field(sent)?;
    let first_eq: Vec<_> = points
        .iter()
        .map(|point| eq_at(point.first, &first_point))
        .collect();
    let left_weight = points
        .iter()
        .zip(&first_eq)
        .fold(Gf::ZERO, |sum, (point, &at)| {
            sum + point.scale * point.eta * at
        });
    let right_sum = last + left_value * left_weight;
    let omega = io.challenge()?;
    let (second_point, last) = check_sum(io, second, output_sum + omega * right_sum)?;
    let output_value = io.field(sent)?;
    let right_value = io.field(sent)?;
    let mut output_weight = Gf::ZERO;
    let mut right_weight = Gf::ZERO;
    for (point, &first_eq) in points.iter().zip(&first_eq) {
        let at = point.scale * eq_at(point.second, &second_point);
        output_weight += at;
        right_weight += at * point.eta * point.eta * first_eq;
    }
    if last != output_value * output_weight + omega * right_value * right_weight {
        return None;
    }
    Some((
        first_point,
        second_point,
        [output_value, left_value, right_value],
    ))
}

/// One side of the fold for the prover: the rows of its three matrices at
/// the point of the bits.
struct Side<'a> {
    /// The number of variables of the first and of the second index.
    variables: [usize; 2],
    /// The values of the matrix of the second index.
    outputs: Box<dyn Passes + 'a>,
    /// The number of entries of the second index that hold a value.
    rows: usize,
    /// The values of the two matrices of the first index.
    left: Box<dyn Passes + 'a>,
    right: Vec<Gf>,
    /// The entry of the second index that an entry of the first index
    /// belongs to: the gate of a product. `None` is the same index.
    owner: Option<&'a [u32]>,
    points: Vec<SidePoint<'a>>,
    /// Keep the tables of the inputs between the two passes.
    keep: bool,
}

impl Side<'_> {
    fn owner(&self, index: usize) -> usize {
        self.owner.map_or(index, |owner| owner[index] as usize)
    }

    /// Table `j` of the first sumcheck. The right operand of input `j`
    /// has its own table, because the weight of an entry of the first
    /// index holds the weight of its entry of the second index.
    fn made(&self, j: usize) -> Option<Box<dyn Passes + '_>> {
        // EXPERIMENT (Keccak claims): a side with no third matrix.
        if self.right.is_empty() {
            self.points.get(j)?;
            return Some(Box::new(Table::plain(Vec::new())));
        }
        // EXPERIMENT (prover memory): the weight of an owner is a product
        // of two entries of short tables. No table of all owners exists.
        let weights = SplitEq::new(self.points.get(j)?.second, Gf::ONE);
        // EXPERIMENT (engineering pass): each entry is its own product, so
        // the entries run on the threads of the pool, in order.
        #[cfg(feature = "multicore")]
        let right = self.right.par_iter().enumerate();
        #[cfg(not(feature = "multicore"))]
        let right = self.right.iter().enumerate();
        Some(Box::new(Table::plain(
            right
                .map(|(index, &value)| value * weights.at(self.owner(index)))
                .collect(),
        )))
    }

    /// The first pass over each table of the two sumchecks.
    fn prepare(&self) -> Option<PreparedSide<'_>> {
        let [first, second] = self.variables;
        let outputs = Group {
            source: Source::Shared(&*self.outputs),
            weights: self
                .points
                .iter()
                .map(|point| Weight {
                    coefficient: point.scale,
                    point: point.second.to_vec(),
                })
                .collect(),
        };
        let make = |j: usize| self.made(j);
        let left = Group {
            source: Source::Shared(&*self.left),
            weights: self
                .points
                .iter()
                .map(|point| Weight {
                    coefficient: point.scale * point.eta,
                    point: point.first.to_vec(),
                })
                .collect(),
        };
        // EXPERIMENT (engineering pass): the first pass of each group runs
        // on a thread of the pool, in the order of the serial code: the
        // outputs, the left operands, then the table of each input.
        let mut jobs: Vec<(usize, Group<'_>, Make<'_, '_>, bool)> = vec![
            (second, outputs, &no_table, false),
            (first, left, &no_table, false),
        ];
        for (j, point) in self.points.iter().enumerate() {
            let group = Group {
                source: Source::Made(j),
                weights: vec![Weight {
                    coefficient: point.scale * point.eta * point.eta,
                    point: point.first.to_vec(),
                }],
            };
            jobs.push((first, group, &make, self.keep));
        }
        let mut groups = prepare_all(jobs)?;
        let outputs = groups.remove(0);
        Some(PreparedSide {
            side: self,
            outputs,
            first: groups,
        })
    }
}

/// A side after the first pass over its tables.
struct PreparedSide<'a> {
    side: &'a Side<'a>,
    outputs: Prepared<'a>,
    first: Vec<Prepared<'a>>,
}

impl PreparedSide<'_> {
    /// The sum over the second index of the first matrix. The prover
    /// sends it before the sumcheck over the first index.
    fn output_sum(&self) -> Gf {
        self.outputs.sum()
    }

    /// The sum of the two sums over the first index.
    fn first_sum(&self) -> Gf {
        self.first
            .iter()
            .fold(Gf::ZERO, |sum, group| sum + group.sum())
    }

    /// The two sumchecks of the side: over the first index, then over the
    /// second index. Return what `check_side` returns.
    /// `error` is zero for an honest prover. A forced prover gives the
    /// difference of the claim of the verifier and of the true sum. Then
    /// the value of the outputs takes the difference, so that the end
    /// check of the verifier passes.
    fn prove(
        self,
        io: &mut Io<'_>,
        mark: &mut dyn FnMut(&str),
        error: Gf,
    ) -> Option<(Vec<Gf>, Vec<Gf>, [Gf; 3])> {
        let side = self.side;
        let [first, second] = side.variables;
        let make = |j: usize| side.made(j);
        let (first_point, values) = prove_sum(io, first, self.first, &make)?;
        mark("first index: rounds and second pass");
        let left_value = values[0];
        io.field(|| left_value)?;
        let omega = io.challenge()?;
        // EXPERIMENT (prover memory): a side with no third matrix has an
        // empty table here, not a table of zeros. The weight of an entry
        // of the first index is a product of two entries of short tables.
        let mut right_rows = Vec::new();
        if !side.right.is_empty() {
            right_rows.resize(side.rows, Gf::ZERO);
            let weights = SplitEq::new(&first_point, Gf::ONE);
            for (index, &value) in side.right.iter().enumerate() {
                right_rows[side.owner(index)] = value * weights.at(index);
            }
        }
        let right_rows = Table::plain(right_rows);
        let right_group = Group {
            source: Source::Shared(&right_rows),
            weights: side
                .points
                .iter()
                .map(|point| Weight {
                    coefficient: omega
                        * point.scale
                        * point.eta
                        * point.eta
                        * eq_at(point.first, &first_point),
                    point: point.second.to_vec(),
                })
                .collect(),
        };
        let right_group = Prepared::new(second, right_group, &no_table, false)?;
        let (second_point, values) =
            prove_sum(io, second, vec![self.outputs, right_group], &no_table)?;
        mark("second index");
        let (mut output_value, right_value) = (values[0], values[1]);
        if error != Gf::ZERO {
            // A round multiplies the difference by its challenge.
            let shift = first_point
                .iter()
                .chain(&second_point)
                .fold(omega * error, |all, &x| all * x);
            let weight = side.points.iter().fold(Gf::ZERO, |sum, point| {
                sum + point.scale * eq_at(point.second, &second_point)
            });
            if weight != Gf::ZERO {
                output_value += shift * weight.inverse();
            }
        }
        io.field(|| output_value)?;
        io.field(|| right_value)?;
        Some((
            first_point,
            second_point,
            [output_value, left_value, right_value],
        ))
    }
}

/// The claims of the inputs on the bit gates, with the weight of each input.
fn gate_points<'a>(inputs: &'a [FoldInput<'a>], nu: &[Gf]) -> Vec<SidePoint<'a>> {
    inputs
        .iter()
        .zip(nu)
        .map(|(input, &nu)| SidePoint {
            scale: nu,
            eta: input.gates().eta,
            first: &input.gates().rho,
            second: &input.gates().z,
        })
        .collect()
}

/// EXPERIMENT (row claims): the claims of the inputs on the product rows.
/// The weights of the three sums of a row point are `eta`, `eta^2` and
/// `eta^3`: the forms `C` at `tau`, `A` at `r`, and `B` at both.
fn row_points<'a>(inputs: &'a [FoldInput<'a>], nu: &[Gf]) -> Option<Vec<SidePoint<'a>>> {
    inputs
        .iter()
        .zip(nu)
        .map(|(input, &nu)| {
            let rows = input.rows()?;
            Some(SidePoint {
                scale: nu * rows.eta,
                eta: rows.eta,
                first: &rows.r,
                second: &rows.tau,
            })
        })
        .collect()
}

/// EXPERIMENT (Keccak claims): the claims of the inputs on the Keccak
/// permutations. `cubes` holds the two points of each input on the cube
/// of the permutation index and of the state. The weights of the sums of
/// a Keccak point are `eta` for the output bits and `eta^2` for the bits
/// of `L(input)`. The third matrix of this side is zero.
fn keccak_points<'a>(
    inputs: &[FoldInput<'_>],
    cubes: &'a [[Vec<Gf>; 2]],
    nu: &[Gf],
) -> Option<Vec<SidePoint<'a>>> {
    inputs
        .iter()
        .zip(cubes)
        .zip(nu)
        .map(|((input, [first, second]), &nu)| {
            let eta = input.keccak()?.eta;
            Some(SidePoint {
                scale: nu * eta,
                eta,
                first,
                second,
            })
        })
        .collect()
}

/// The two points of each input on the cube of the Keccak side.
fn keccak_cubes(inputs: &[FoldInput<'_>]) -> Option<Vec<[Vec<Gf>; 2]>> {
    inputs
        .iter()
        .map(|input| Some(input.keccak()?.cube_points()))
        .collect()
}

/// EXPERIMENT (SHA3 line): the claims of the inputs on the exponent rows.
/// The first index is the leaf index (the row, then the bit) and the
/// second index is the row. The weights of the two sums of a point are
/// `eta` for the words and `eta^2` for the exponent bits. The third
/// matrix of this side is zero, as for the Keccak side.
fn exp_points<'a>(inputs: &'a [FoldInput<'a>], nu: &[Gf]) -> Option<Vec<SidePoint<'a>>> {
    inputs
        .iter()
        .zip(nu)
        .map(|(input, &nu)| {
            let exps = input.exps()?;
            Some(SidePoint {
                scale: nu * exps.eta,
                eta: exps.eta,
                first: &exps.leaf,
                second: &exps.tau,
            })
        })
        .collect()
}

/// The open equations of all inputs on the linear layer of Keccak.
fn layer_claims<'a>(inputs: &[FoldInput<'a>]) -> Vec<&'a LayerClaim> {
    inputs
        .iter()
        .filter_map(|input| match input {
            FoldInput::Proof(claim) => claim.keccak.as_ref(),
            FoldInput::Folded(claim) => claim.keccak.as_ref(),
        })
        .flat_map(|point| &point.layers)
        .collect()
}

/// The number of variables of the state cube of Keccak.
const STATE: usize = keccak::CUBE.ilog2() as usize;

/// EXPERIMENT (Keccak claims): reduce the open equations on the matrix `L`
/// to one. Equation `m` is `value_m = sum_s eq(point_m, s) T_m(s)`, with
/// the row table `T_m = L w_m + scale_m L(rc)`.
///
/// 1. A sumcheck over the rows binds `s` in the sum of all equations.
///    The prover sends the value of each row table at the point.
/// 2. Without the part of the round constant, that value is
///    `sum_c L~(rows, c) w_m(c)`. A sumcheck over the columns binds `c`
///    in the sum of these values. The prover sends the value of the
///    matrix at the two points. That value is the one open equation.
fn fold_layers(io: &mut Io<'_>, claims: &[&LayerClaim]) -> Option<LayerClaim> {
    let _scope = counters::enter(Phase::KeccakLayers);
    let lambda = powers(io.challenge()?, claims.len());
    let mut pairs: Vec<_> = claims
        .iter()
        .zip(&lambda)
        .map(|(claim, &lambda)| Pair {
            table: claim.row_table(),
            weights: scaled_eq_table(&claim.point, lambda),
        })
        .collect();
    let rows = rounds(io, &mut pairs, STATE)?;
    for pair in &pairs {
        io.field(|| pair.table[0])?;
    }
    let nu = powers(io.challenge()?, claims.len());
    let mut weights = vec![Gf::ZERO; keccak::CUBE];
    for (claim, &nu) in claims.iter().zip(&nu) {
        for (sum, weight) in weights.iter_mut().zip(claim.column_table()) {
            *sum += nu * weight;
        }
    }
    let mut pair = [Pair {
        table: keccak::matrix_row(&rows),
        weights,
    }];
    let columns = rounds(io, &mut pair, STATE)?;
    let value = pair[0].table[0];
    io.field(|| value)?;
    Some(LayerClaim::at(rows, &columns, value))
}

/// The checks of `fold_layers`. This reads no entry of the matrix `L`
/// but the cells of the round constants.
fn check_layers(io: &mut Io<'_>, claims: &[&LayerClaim]) -> Option<LayerClaim> {
    let _scope = counters::enter(Phase::KeccakLayers);
    let sent = || -> Gf { unreachable!("the verifier reads each message") };
    let lambda = powers(io.challenge()?, claims.len());
    let sum = claims
        .iter()
        .zip(&lambda)
        .fold(Gf::ZERO, |sum, (claim, &lambda)| sum + lambda * claim.value);
    let (rows, last) = check_sum(io, STATE, sum)?;
    let values: Vec<_> = claims
        .iter()
        .map(|_| io.field(sent))
        .collect::<Option<_>>()?;
    let expected = claims
        .iter()
        .zip(&lambda)
        .zip(&values)
        .fold(Gf::ZERO, |sum, ((claim, &lambda), &value)| {
            sum + lambda * eq_at(&claim.point, &rows) * value
        });
    if last != expected {
        return None;
    }
    let constants = keccak::constant_weights(&rows);
    let nu = powers(io.challenge()?, claims.len());
    let sum = claims
        .iter()
        .zip(&nu)
        .zip(&values)
        .fold(Gf::ZERO, |sum, ((claim, &nu), &value)| {
            let constant = claim
                .round
                .map_or(Gf::ZERO, |round| claim.scale() * constants[round]);
            sum + nu * (value + constant)
        });
    let (columns, last) = check_sum(io, STATE, sum)?;
    let value = io.field(sent)?;
    let weight = claims.iter().zip(&nu).fold(Gf::ZERO, |sum, (claim, &nu)| {
        sum + nu * claim.column_value(&columns)
    });
    if last != value * weight {
        return None;
    }
    Some(LayerClaim::at(rows, &columns, value))
}

fn no_table<'a>(_: usize) -> Option<Box<dyn Passes + 'a>> {
    None
}

/// Reduce the inputs, claims on the matrix of one circuit, to one claim.
pub(in crate::plonk::bitz::proof) fn fold(
    matrix: &Matrix<'_>,
    transcript: Blake3Transcript,
    inputs: &[FoldInput<'_>],
) -> Option<(Vec<u8>, FoldedClaim)> {
    fold_with(matrix, transcript, inputs, false)
}

/// EXPERIMENT (random start claim): the prover of a fold. With `forced`,
/// for negative tests, the prover makes the end check of the bits and the
/// end check of the gate side pass also when an input claim has a false
/// value: it moves the difference into the value that it sends for the
/// first input and into the value of the outputs of the gates. The claim
/// of such a fold is false. For true inputs the difference is zero and
/// the proof is the honest proof.
pub(in crate::plonk::bitz::proof) fn fold_with(
    matrix: &Matrix<'_>,
    transcript: Blake3Transcript,
    inputs: &[FoldInput<'_>],
    forced: bool,
) -> Option<(Vec<u8>, FoldedClaim)> {
    let relation = matrix.relation;
    let bits = matrix.shape.log_bits();
    let gates = arity(relation.gates.len());
    let products = arity(relation.products.len());
    let mut io = Io::new(transcript, matrix, inputs, Bytes::Prove(Vec::new()))?;
    // EXPERIMENT: print the time of each part of the prover.
    let trace = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
    let mut last = std::time::Instant::now();
    let mut mark = |name: &str| {
        // EXPERIMENT (prover memory): the memory of the part that ends here.
        crate::plonk::bitz::memprobe::mark(name);
        if trace {
            eprintln!(
                "  fold_part {name} ms={:.1}",
                last.elapsed().as_secs_f64() * 1e3
            );
        }
        last = std::time::Instant::now();
    };
    let entries: Vec<_> = inputs
        .iter()
        .map(|input| input.entries(bits))
        .collect::<Option<_>>()?;
    let keep = |entries: usize| inputs.len() * entries * size_of::<Gf>() <= KEEP_BYTES;

    // The bits. Each input has its own extended weight vector.
    let lambdas = powers(io.challenge()?, entries.iter().map(Vec::len).sum());
    let mut lambda = lambdas.iter().copied();
    let unit: Vec<_> = (0..=bits)
        .map(|i| if i == bits { Gf::ONE } else { Gf::ZERO })
        .collect();
    // EXPERIMENT (prover memory): the weight vector of an input is not a
    // table. Each pass runs the projection and sums each term at once.
    let make = |j: usize| -> Option<Box<dyn Passes + '_>> {
        Some(Box::new(Projected {
            matrix,
            input: *inputs.get(j)?,
        }))
    };
    let groups: Vec<Group<'_>> = entries
        .iter()
        .enumerate()
        .map(|(j, entries)| {
            let weights = entries
                .iter()
                .map(|entry| {
                    Some(Weight {
                        coefficient: lambda.next()? * entry.scale,
                        point: entry.point.clone().unwrap_or_else(|| unit.clone()),
                    })
                })
                .collect::<Option<_>>()?;
            Some(Group {
                source: Source::Made(j),
                weights,
            })
        })
        .collect::<Option<_>>()?;
    // EXPERIMENT (engineering pass): the first pass of each input runs on
    // a thread of the pool. The groups keep their order.
    let groups = prepare_all(
        groups
            .into_iter()
            .map(|group| (bits + 1, group, &make as Make<'_, '_>, true))
            .collect(),
    )?;
    mark("bits: weight vectors and first pass");
    // For a forced prover: the claimed sum of the inputs minus the true sum.
    let error = if forced {
        let claimed = entries
            .iter()
            .flatten()
            .zip(&lambdas)
            .fold(Gf::ZERO, |sum, (entry, &lambda)| sum + lambda * entry.value);
        groups.iter().fold(claimed, |sum, group| sum + group.sum())
    } else {
        Gf::ZERO
    };
    let (point, mut weights) = prove_sum(&mut io, bits + 1, groups, &make)?;
    mark("bits: rounds and second pass");
    let mut shift = Gf::ZERO;
    if error != Gf::ZERO {
        // A round multiplies the difference by its challenge. The first
        // input takes it, with its weight in the end check of the verifier.
        let (&y, low) = point.split_last()?;
        let at = entries[0]
            .iter()
            .zip(&lambdas)
            .fold(Gf::ZERO, |sum, (entry, &lambda)| {
                let eq = match &entry.point {
                    Some(point_of_entry) => eq_at(point_of_entry, &point),
                    None => constant_weight(low, y),
                };
                sum + lambda * entry.scale * eq
            });
        if at != Gf::ZERO {
            shift = point.iter().fold(error, |all, &x| all * x) * at.inverse();
            weights[0] += shift;
        }
    }
    for &weight in &weights {
        io.field(|| weight)?;
    }
    let nu = powers(io.challenge()?, inputs.len());
    // The difference of the claim of the gate side for a forced prover.
    let side_error = nu[0] * shift;

    // The rows of the three matrices at the point of the bits.
    let (&y, low) = point.split_last()?;
    // EXPERIMENT (prover memory): the value of each bit at the point is a
    // product of two entries of short tables. The table of all values had
    // 16 bytes for each witness bit.
    if matrix.start + relation.bits > 1 << bits {
        return None;
    }
    let assignment = SplitEq::new(low, Gf::ONE + y);
    let constant = constant_weight(low, y);
    // EXPERIMENT (Keccak claims): the forms of the permutations at the point.
    // EXPERIMENT (engineering pass): the first passes of the Keccak side
    // run here, before the forms of the gates exist. They read the point
    // and the challenges drawn before, and no message, so their sums are
    // the sums of the order before. The sum goes to the transcript at its
    // place below. The two tables of the side are made at each pass and
    // dropped after it (`LazyState`).
    let cubes = match matrix.keccak_arity() {
        Some(_) => keccak_cubes(inputs)?,
        None => Vec::new(),
    };
    let keccak_side = match matrix.keccak_arity() {
        Some(variables) => {
            let lazy = |form| LazyState {
                relation,
                start: matrix.start,
                bits: &assignment,
                constant,
                form,
            };
            Some(Side {
                variables: [variables, variables],
                rows: 0,
                outputs: Box::new(lazy(keccak::StateForm::Outputs)),
                left: Box::new(lazy(keccak::StateForm::Inputs)),
                right: Vec::new(),
                owner: None,
                points: keccak_points(inputs, &cubes, &nu)?,
                keep: true,
            })
        }
        None => None,
    };
    let keccak_prepared = match &keccak_side {
        Some(side) => {
            let _scope = counters::enter(Phase::Keccak);
            Some(side.prepare()?)
        }
        None => None,
    };
    let (outputs, left, right) = matrix.forms(&assignment, constant);
    // EXPERIMENT (row claims): the forms of the product rows at the point.
    let row_side = match matrix.row_arity() {
        Some(rows) => {
            let _scope = counters::enter(Phase::GfRows);
            let [outputs, left, right] = matrix.row_forms(&assignment, constant);
            Some(Side {
                variables: [rows, rows],
                rows: outputs.len(),
                outputs: Box::new(Table::plain(outputs)),
                left: Box::new(Table::plain(left)),
                right,
                owner: None,
                points: row_points(inputs, &nu)?,
                keep: keep(relation.gf_rows.rows.len()),
            })
        }
        None => None,
    };
    // EXPERIMENT (SHA3 line): the forms of the exponent rows at the point.
    let exp_side = match matrix.exp_arity() {
        Some(rows) => {
            let _scope = counters::enter(Phase::GfExp);
            let [outputs, left] = gf_exp::forms(relation, matrix.start, &assignment);
            Some(Side {
                variables: [rows + gf_exp::TREE, rows],
                rows: outputs.len(),
                outputs: Box::new(Table::plain(outputs)),
                left: Box::new(Table::plain(left)),
                right: Vec::new(),
                owner: None,
                points: exp_points(inputs, &nu)?,
                keep: true,
            })
        }
        None => None,
    };
    let gate_side = Side {
        variables: [products, gates],
        rows: outputs.len(),
        outputs: Box::new(Table::plain(outputs)),
        left: Box::new(Table::plain(left)),
        right,
        owner: Some(&relation.products),
        points: gate_points(inputs, &nu),
        keep: keep(relation.products.len()),
    };
    // The first pass of the sumcheck over the gates gives the sum that
    // the prover sends before the sumcheck over the products.
    let gate_prepared = gate_side.prepare()?;
    let output_sum = gate_prepared.output_sum();
    io.field(|| output_sum)?;
    mark("rows of the matrices and first passes");
    // The sum of the row parts of the inputs.
    let row_prepared = match &row_side {
        Some(side) => {
            let _scope = counters::enter(Phase::GfRows);
            let side = side.prepare()?;
            let sum = side.output_sum() + side.first_sum();
            io.field(|| sum)?;
            mark("product rows: first passes");
            Some(side)
        }
        None => None,
    };
    // The sum of the Keccak parts of the inputs (first passes above).
    let keccak_prepared = match { keccak_prepared } {
        Some(side) => {
            let _scope = counters::enter(Phase::Keccak);
            let sum = side.output_sum() + side.first_sum();
            io.field(|| sum)?;
            mark("keccak: first passes");
            Some(side)
        }
        None => None,
    };
    // The sum of the parts of the exponent rows of the inputs.
    let exp_prepared = match &exp_side {
        Some(side) => {
            let _scope = counters::enter(Phase::GfExp);
            let side = side.prepare()?;
            let sum = side.output_sum() + side.first_sum();
            io.field(|| sum)?;
            mark("exponent rows: first passes");
            Some(side)
        }
        None => None,
    };

    // The products, then the gates.
    let (product_point, gate_point, [output_value, left_value, right_value]) =
        gate_prepared.prove(&mut io, &mut mark, side_error)?;
    // EXPERIMENT (engineering pass): the forms of the gates (180 MiB on a
    // note step) are not read after this point. Before, they lived to the
    // end of the fold.
    drop(gate_side);
    let eta = io.challenge()?;
    let mut value = combine(output_value, [left_value, right_value], eta);

    // The product rows: the index at `r`, then the index at `tau`.
    // The block moves the whole option, so its side can be dropped below.
    let rows = match { row_prepared } {
        Some(side) => {
            let _scope = counters::enter(Phase::GfRows);
            let output_sum = side.output_sum();
            io.field(|| output_sum)?;
            let (r, tau, [linear, left, right]) = side.prove(&mut io, &mut mark, Gf::ZERO)?;
            let eta = io.challenge()?;
            value += eta * combine(linear, [left, right], eta);
            Some(RowPoint { tau, r, eta })
        }
        None => None,
    };
    // The permutations: the cube at the input point, then at the output
    // point. Then the open equations on the linear layer.
    // The block moves the whole option, so its side can be dropped below.
    let keccak = match { keccak_prepared } {
        Some(side) => {
            let _scope = counters::enter(Phase::Keccak);
            let output_sum = side.output_sum();
            io.field(|| output_sum)?;
            let (input, output, [outputs, inputs_value, none]) =
                side.prove(&mut io, &mut mark, Gf::ZERO)?;
            let eta = io.challenge()?;
            value += eta * combine(outputs, [inputs_value, none], eta);
            let layer = fold_layers(&mut io, &layer_claims(inputs))?;
            mark("keccak: linear layer");
            Some(KeccakPoint::folded(&input, &output, eta, layer))
        }
        None => None,
    };
    // The exponent rows: the leaf index, then the row index.
    drop(row_side);
    drop(keccak_side);
    let exps = match exp_prepared {
        Some(side) => {
            let _scope = counters::enter(Phase::GfExp);
            let output_sum = side.output_sum();
            io.field(|| output_sum)?;
            let (leaf, tau, [words, leaves, none]) = side.prove(&mut io, &mut mark, Gf::ZERO)?;
            let eta = io.challenge()?;
            value += eta * combine(words, [leaves, none], eta);
            Some(ExpPoint { tau, leaf, eta })
        }
        None => None,
    };
    let Bytes::Prove(proof) = io.bytes else {
        unreachable!()
    };
    Some((
        proof,
        FoldedClaim {
            gates: GatePoint {
                z: gate_point,
                rho: product_point,
                eta,
            },
            rows,
            keccak,
            exps,
            point,
            value,
            key: *matrix.key,
        },
    ))
}

/// Check a fold. Return its one claim.
pub(in crate::plonk::bitz::proof) fn check_fold(
    matrix: &Matrix<'_>,
    transcript: Blake3Transcript,
    inputs: &[FoldInput<'_>],
    proof: &[u8],
) -> Option<FoldedClaim> {
    let sent = || -> Gf { unreachable!("the verifier reads each message") };
    let relation = matrix.relation;
    let bits = matrix.shape.log_bits();
    let gates = arity(relation.gates.len());
    let products = arity(relation.products.len());
    let mut io = Io::new(transcript, matrix, inputs, Bytes::Verify(proof))?;
    let entries: Vec<_> = inputs
        .iter()
        .map(|input| input.entries(bits))
        .collect::<Option<_>>()?;

    // The bits.
    let lambda = powers(io.challenge()?, entries.iter().map(Vec::len).sum());
    let sum = entries
        .iter()
        .flatten()
        .zip(&lambda)
        .fold(Gf::ZERO, |sum, (entry, &lambda)| sum + lambda * entry.value);
    let (point, last) = check_sum(&mut io, bits + 1, sum)?;
    let weights: Vec<_> = inputs
        .iter()
        .map(|_| io.field(sent))
        .collect::<Option<_>>()?;
    let (&y, low) = point.split_last()?;
    let constant = constant_weight(low, y);
    let mut lambda = lambda.into_iter();
    let mut expected = Gf::ZERO;
    for (entries, &weight) in entries.iter().zip(&weights) {
        let mut at = Gf::ZERO;
        for entry in entries {
            let eq = match &entry.point {
                Some(point_of_entry) => eq_at(point_of_entry, &point),
                None => constant,
            };
            at += lambda.next()? * entry.scale * eq;
        }
        expected += at * weight;
    }
    if last != expected {
        return None;
    }
    let nu = powers(io.challenge()?, inputs.len());
    let sum = nu
        .iter()
        .zip(&weights)
        .fold(Gf::ZERO, |sum, (&nu, &weight)| sum + nu * weight);
    let output_sum = io.field(sent)?;
    // EXPERIMENT (row claims): the sum of the row parts of the inputs.
    let row_sum = match matrix.row_arity() {
        Some(_) => Some(io.field(sent)?),
        None => None,
    };
    // EXPERIMENT (Keccak claims): the sum of the Keccak parts of the inputs.
    let keccak_sum = match matrix.keccak_arity() {
        Some(_) => Some(io.field(sent)?),
        None => None,
    };
    // EXPERIMENT (SHA3 line): the sum of the parts of the exponent rows.
    let exp_sum = match matrix.exp_arity() {
        Some(_) => Some(io.field(sent)?),
        None => None,
    };

    // The products, then the gates.
    let claim = sum
        + output_sum
        + row_sum.unwrap_or(Gf::ZERO)
        + keccak_sum.unwrap_or(Gf::ZERO)
        + exp_sum.unwrap_or(Gf::ZERO);
    let (product_point, gate_point, [output_value, left_value, right_value]) = check_side(
        &mut io,
        [products, gates],
        &gate_points(inputs, &nu),
        claim,
        output_sum,
    )?;
    let eta = io.challenge()?;
    let mut value = combine(output_value, [left_value, right_value], eta);

    // The product rows: the index at `r`, then the index at `tau`.
    let rows = match (matrix.row_arity(), row_sum) {
        (Some(rows), Some(row_sum)) => {
            let _scope = counters::enter(Phase::GfRows);
            let output_sum = io.field(sent)?;
            let (r, tau, [linear, left, right]) = check_side(
                &mut io,
                [rows, rows],
                &row_points(inputs, &nu)?,
                row_sum + output_sum,
                output_sum,
            )?;
            let eta = io.challenge()?;
            value += eta * combine(linear, [left, right], eta);
            Some(RowPoint { tau, r, eta })
        }
        _ => None,
    };
    // The permutations, then the open equations on the linear layer.
    let keccak = match (matrix.keccak_arity(), keccak_sum) {
        (Some(variables), Some(keccak_sum)) => {
            let _scope = counters::enter(Phase::Keccak);
            let cubes = keccak_cubes(inputs)?;
            let output_sum = io.field(sent)?;
            let (input, output, [outputs, inputs_value, none]) = check_side(
                &mut io,
                [variables, variables],
                &keccak_points(inputs, &cubes, &nu)?,
                keccak_sum + output_sum,
                output_sum,
            )?;
            let eta = io.challenge()?;
            value += eta * combine(outputs, [inputs_value, none], eta);
            let layer = check_layers(&mut io, &layer_claims(inputs))?;
            Some(KeccakPoint::folded(&input, &output, eta, layer))
        }
        _ => None,
    };
    // The exponent rows: the leaf index, then the row index.
    let exps = match (matrix.exp_arity(), exp_sum) {
        (Some(rows), Some(exp_sum)) => {
            let _scope = counters::enter(Phase::GfExp);
            let output_sum = io.field(sent)?;
            let (leaf, tau, [words, leaves, none]) = check_side(
                &mut io,
                [rows + gf_exp::TREE, rows],
                &exp_points(inputs, &nu)?,
                exp_sum + output_sum,
                output_sum,
            )?;
            let eta = io.challenge()?;
            value += eta * combine(words, [leaves, none], eta);
            Some(ExpPoint { tau, leaf, eta })
        }
        _ => None,
    };
    if !matches!(io.bytes, Bytes::Verify([])) {
        return None;
    }
    Some(FoldedClaim {
        gates: GatePoint {
            z: gate_point,
            rho: product_point,
            eta,
        },
        rows,
        keccak,
        exps,
        point,
        value,
        key: *matrix.key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::{binary_field::equality_table, BinaryCircuitBuilder};

    fn tx() -> Blake3Transcript {
        Blake3Transcript::with_domain("fold test")
    }

    fn field(seed: u128) -> Gf {
        Gf::from_bits(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835) | 1)
    }

    fn circuit() -> BinaryCircuit {
        let mut builder = BinaryCircuitBuilder::new();
        let mut wires: Vec<_> = (0..40).map(|_| builder.input().unwrap()).collect();
        for i in 0..300usize {
            let a = &wires[(7 * i + 1) % wires.len()];
            let b = &wires[(11 * i + 3) % wires.len()];
            let next = match i % 3 {
                0 => builder.and(a, b).unwrap(),
                1 => builder.xor(a, b).unwrap(),
                _ => {
                    let c = builder
                        .xor(a, &crate::plonk::bitz::BinaryWire::constant(true))
                        .unwrap();
                    builder.and(&c, b).unwrap()
                }
            };
            wires.push(next);
        }
        builder.build()
    }

    fn claim(matrix: &Matrix<'_>, seed: u128) -> GateClaim {
        let relation = matrix.relation;
        let random = |count: usize, tag: u128| -> Vec<Gf> {
            (0..count as u128)
                .map(|i| field(seed * 1000 + tag * 100 + i))
                .collect()
        };
        let gates = GatePoint {
            z: random(arity(relation.gates.len()), 1),
            rho: random(arity(relation.products.len()), 2),
            eta: field(seed + 7),
        };
        let point = random(matrix.shape.log_bits(), 3);
        let scale = field(seed + 9);
        let (weight, constant) = matrix.values(&gates, None, None, None, &point).unwrap();
        GateClaim {
            gates,
            rows: None,
            keccak: None,
            exps: None,
            point,
            scale,
            value: scale * weight,
            constant,
            key: *matrix.key,
        }
    }

    #[test]
    fn prefix_of_an_equality_table() {
        let point: Vec<_> = (0..7).map(|i| field(i + 50)).collect();
        let full = equality_table(&point);
        for len in [0, 1, 2, 3, 17, 64, 100, 127, 128, 500] {
            let scale = field(len as u128 + 3);
            let prefix = eq_prefix(&point, len, scale);
            assert_eq!(prefix.len(), len.min(128));
            assert!(prefix.iter().zip(&full).all(|(&a, &b)| a == scale * b));
        }
    }

    #[test]
    fn fold_reduces_claims_to_one_true_claim() {
        let relation = circuit();
        assert!(!relation.products.is_empty());
        // The two shapes put the bits at an offset in the table, with
        // more and with less than one block of the first rounds.
        for (start, shape) in [
            (37, Shape::new(7, 3).unwrap()),
            (1300, Shape::new(9, 3).unwrap()),
        ] {
            let key = [5; 32];
            let matrix = Matrix {
                relation: &relation,
                start,
                shape,
                key: &key,
            };
            for count in [1, 2, 5] {
                let claims: Vec<_> = (0..count).map(|j| claim(&matrix, j + 1)).collect();
                assert!(claims.iter().all(|claim| claim.settle(&matrix)));
                assert_ne!(claims[0].constant, Gf::ZERO);
                let inputs: Vec<_> = claims.iter().map(FoldInput::Proof).collect();
                let (proof, folded) = fold(&matrix, tx(), &inputs).unwrap();
                assert!(folded.settle(&matrix));
                let checked = check_fold(&matrix, tx(), &inputs, &proof).unwrap();
                assert_eq!(checked.value, folded.value);
                assert_eq!(checked.point, folded.point);
                assert!(checked.settle(&matrix));

                // A false claim gives a false folded claim, or the fold fails.
                for change in 0..4 {
                    let mut wrong = claims.clone();
                    let last = wrong.last_mut().unwrap();
                    match change {
                        0 => last.value += Gf::ONE,
                        1 => last.constant += Gf::ONE,
                        2 => last.point[0] += Gf::ONE,
                        _ => last.gates.eta += Gf::ONE,
                    }
                    assert!(!wrong.last().unwrap().settle(&matrix));
                    let wrong: Vec<_> = wrong.iter().map(FoldInput::Proof).collect();
                    // The honest proof does not fit the changed claims.
                    assert!(check_fold(&matrix, tx(), &wrong, &proof)
                        .is_none_or(|folded| !folded.settle(&matrix)));
                    // A prover that runs the protocol on the false claims.
                    if let Some((proof, _)) = fold(&matrix, tx(), &wrong) {
                        assert!(check_fold(&matrix, tx(), &wrong, &proof)
                            .is_none_or(|folded| !folded.settle(&matrix)));
                    }
                }
                // A changed proof byte fails.
                let mut changed = proof.clone();
                changed[3] ^= 1;
                assert!(check_fold(&matrix, tx(), &inputs, &changed)
                    .is_none_or(|folded| !folded.settle(&matrix)));
                // A claim of another key is a failure.
                let mut other = claims.clone();
                other[0].key = [6; 32];
                let other: Vec<_> = other.iter().map(FoldInput::Proof).collect();
                assert!(fold(&matrix, tx(), &other).is_none());
                assert!(check_fold(&matrix, tx(), &other, &proof).is_none());
            }
        }
    }

    /// EXPERIMENT (row claims): for a circuit without product rows, the
    /// fold proof is the proof of the code before the row claims.
    #[test]
    fn fold_without_rows_gives_the_earlier_proof_bytes() {
        let relation = circuit();
        let key = [5; 32];
        let matrix = Matrix {
            relation: &relation,
            start: 1300,
            shape: Shape::new(9, 3).unwrap(),
            key: &key,
        };
        let claims: Vec<_> = (0..3).map(|j| claim(&matrix, j + 1)).collect();
        let inputs: Vec<_> = claims.iter().map(FoldInput::Proof).collect();
        let (proof, _) = fold(&matrix, tx(), &inputs).unwrap();
        let digest = blake3::hash(&proof).to_hex();
        assert_eq!((proof.len(), &digest[..16]), EARLIER_FOLD, "{digest}");
    }

    /// The length and the digest of the fold proof of the test above, from
    /// the code of commit `90eabc25`.
    const EARLIER_FOLD: (usize, &str) = (1106, "717d99a8ce9ceb1f");

    /// The circuit of `circuit` with `rows` product rows on its bits.
    /// Rows read input bits and gate outputs, and each form has a constant.
    fn circuit_with_rows(rows: usize, gates: bool) -> BinaryCircuit {
        use crate::plonk::bitz::GfLinear;
        let mut builder = BinaryCircuitBuilder::new();
        let mut wires: Vec<_> = (0..300).map(|_| builder.input().unwrap()).collect();
        if gates {
            for i in 0..300usize {
                let a = &wires[(7 * i + 1) % wires.len()];
                let b = &wires[(11 * i + 3) % wires.len()];
                // Each gate output is the next slot: the slots are contiguous.
                let next = if i % 3 == 0 {
                    let c = builder.xor(a, &wires[i % 40]).unwrap();
                    builder.and(&c, b).unwrap()
                } else {
                    let c = builder
                        .xor(a, &crate::plonk::bitz::BinaryWire::constant(true))
                        .unwrap();
                    builder.and(&c, b).unwrap()
                };
                wires.push(next);
            }
        }
        // Words at bit offsets that are not multiples of 128.
        let word = |builder: &BinaryCircuitBuilder, index: usize| {
            let start = (37 * index) % (wires.len() - 128);
            builder.gf_word(&wires[start..start + 128]).unwrap()
        };
        let mut last = word(&builder, 0);
        for row in 0..rows {
            let a = GfLinear::word(&word(&builder, 2 * row + 1))
                .plus_word(field(row as u128 + 70).bits(), &last)
                .unwrap()
                .plus(&GfLinear::constant(field(row as u128 + 80).bits()))
                .unwrap();
            let b = GfLinear::word(&word(&builder, 2 * row + 2))
                .plus(&GfLinear::constant(row as u128 % 3))
                .unwrap();
            let d = GfLinear::constant(field(row as u128 + 90).bits());
            last = builder.gf_mul_add(&a, &b, &d).unwrap();
        }
        builder.build()
    }

    fn row_claim(matrix: &Matrix<'_>, seed: u128) -> GateClaim {
        let relation = matrix.relation;
        let random = |count: usize, tag: u128| -> Vec<Gf> {
            (0..count as u128)
                .map(|i| field(seed * 1000 + tag * 100 + i))
                .collect()
        };
        let gates = GatePoint {
            z: random(arity(relation.gates.len()), 1),
            rho: random(arity(relation.products.len()), 2),
            eta: field(seed + 7),
        };
        let rows = arity(relation.gf_rows.rows.len());
        let rows = RowPoint {
            tau: random(rows, 4),
            r: random(rows, 5),
            eta: field(seed + 11),
        };
        let point = random(matrix.shape.log_bits(), 3);
        let scale = field(seed + 9);
        let (weight, constant) = matrix
            .values(&gates, Some(&rows), None, None, &point)
            .unwrap();
        GateClaim {
            gates,
            rows: Some(rows),
            keccak: None,
            exps: None,
            point,
            scale,
            value: scale * weight,
            constant,
            key: *matrix.key,
        }
    }

    /// EXPERIMENT (row claims): the fold of claims that hold a row point.
    #[test]
    fn fold_reduces_claims_with_product_rows() {
        // Rows and gates, rows alone, one row, and a number of rows that
        // is more than one block of the first rounds.
        for (rows, gates) in [(21, true), (21, false), (1, true), (700, false)] {
            let relation = circuit_with_rows(rows, gates);
            assert_eq!(relation.gf_rows.rows.len(), rows);
            assert_eq!(relation.gates.is_empty(), !gates);
            let key = [7; 32];
            let matrix = Matrix {
                relation: &relation,
                start: 1300,
                shape: Shape::new(9, 9).unwrap(),
                key: &key,
            };
            for count in [1, 2, 3] {
                let claims: Vec<_> = (0..count).map(|j| row_claim(&matrix, j + 1)).collect();
                assert!(claims.iter().all(|claim| claim.settle(&matrix)));
                assert_ne!(claims[0].constant, Gf::ZERO);
                let inputs: Vec<_> = claims.iter().map(FoldInput::Proof).collect();
                let (proof, folded) = fold(&matrix, tx(), &inputs).unwrap();
                assert!(folded.rows.is_some());
                assert!(folded.settle(&matrix));
                let checked = check_fold(&matrix, tx(), &inputs, &proof).unwrap();
                assert_eq!(checked.value, folded.value);
                assert_eq!(checked.point, folded.point);
                assert!(checked.settle(&matrix));
                // The folded claim is false with another row point.
                let mut wrong = checked.clone();
                wrong.rows.as_mut().unwrap().eta += Gf::ONE;
                assert!(!wrong.settle(&matrix));

                // A false claim gives a false folded claim, or the fold fails.
                for change in 0..7 {
                    let mut wrong = claims.clone();
                    let last = wrong.last_mut().unwrap();
                    let rows = last.rows.as_mut().unwrap();
                    match change {
                        0 => last.value += Gf::ONE,
                        1 => last.constant += Gf::ONE,
                        2 => last.point[0] += Gf::ONE,
                        3 => rows.eta += Gf::ONE,
                        // A circuit with one row has no row coordinate.
                        4 if rows.tau.is_empty() => continue,
                        4 => rows.tau[0] += Gf::ONE,
                        5 if rows.r.is_empty() => continue,
                        5 => *rows.r.last_mut().unwrap() += Gf::ONE,
                        _ => last.gates.eta += Gf::ONE,
                    }
                    // Without gates, the gate challenge has no weight.
                    if change == 6 && !gates {
                        continue;
                    }
                    assert!(!wrong.last().unwrap().settle(&matrix), "change {change}");
                    let wrong: Vec<_> = wrong.iter().map(FoldInput::Proof).collect();
                    // The honest proof does not fit the changed claims.
                    assert!(check_fold(&matrix, tx(), &wrong, &proof)
                        .is_none_or(|folded| !folded.settle(&matrix)));
                    // A prover that runs the protocol on the false claims.
                    if let Some((proof, _)) = fold(&matrix, tx(), &wrong) {
                        assert!(check_fold(&matrix, tx(), &wrong, &proof)
                            .is_none_or(|folded| !folded.settle(&matrix)));
                    }
                }
                // Each changed proof byte fails: each value and each round.
                for at in (0..proof.len()).step_by(3) {
                    let mut changed = proof.clone();
                    changed[at] ^= 1;
                    let folded = check_fold(&matrix, tx(), &inputs, &changed);
                    if at + 2 < proof.len() {
                        assert!(
                            folded.is_none_or(|folded| !folded.settle(&matrix)),
                            "byte {at}"
                        );
                    } else {
                        // The last two bytes are the work nonce of the last
                        // challenge. Another nonce with enough work gives
                        // another challenge and another true claim.
                        assert!(folded.is_none_or(|folded| {
                            folded.rows.as_ref().map(|rows| rows.eta)
                                != checked.rows.as_ref().map(|rows| rows.eta)
                                && folded.settle(&matrix)
                        }));
                    }
                }
                // A claim without its row point is a failure.
                let mut other = claims.clone();
                other[0].rows = None;
                let other: Vec<_> = other.iter().map(FoldInput::Proof).collect();
                assert!(fold(&matrix, tx(), &other).is_none());
                assert!(check_fold(&matrix, tx(), &other, &proof).is_none());

                // A chain: the folded claim and the claim of a proof.
                let next = row_claim(&matrix, count + 30);
                let chain = [FoldInput::Folded(&checked), FoldInput::Proof(&next)];
                let (proof, _) = fold(&matrix, tx(), &chain).unwrap();
                let running = check_fold(&matrix, tx(), &chain, &proof).unwrap();
                assert!(running.settle(&matrix));
                let mut wrong = checked.clone();
                wrong.value += Gf::ONE;
                let wrong = [FoldInput::Folded(&wrong), FoldInput::Proof(&next)];
                assert!(check_fold(&matrix, tx(), &wrong, &proof)
                    .is_none_or(|folded| !folded.settle(&matrix)));
            }
        }
        // A claim with a row point does not fit a circuit without rows.
        let relation = circuit();
        let with_rows = circuit_with_rows(3, true);
        let key = [7; 32];
        let shape = Shape::new(9, 9).unwrap();
        let rows = Matrix {
            relation: &with_rows,
            start: 0,
            shape,
            key: &key,
        };
        let plain = Matrix {
            relation: &relation,
            start: 0,
            shape,
            key: &key,
        };
        let mut claim = claim(&plain, 3);
        claim.rows = row_claim(&rows, 3).rows;
        assert!(!claim.settle(&plain));
        assert!(fold(&plain, tx(), &[FoldInput::Proof(&claim)]).is_none());
    }

    /// EXPERIMENT (prover memory): the two passes over the weight vector
    /// of an input with no table give the sums of the passes over the
    /// table of the weights. The split equality table gives the values of
    /// the whole table.
    #[test]
    fn passes_without_a_table_match_the_table() {
        let relation = circuit_with_rows(21, true);
        let key = [7; 32];
        // The words cross the pieces of the first rounds and the columns.
        for (start, shape) in [
            (1300, Shape::new(9, 9).unwrap()),
            (37, Shape::new(7, 5).unwrap()),
        ] {
            let matrix = Matrix {
                relation: &relation,
                start,
                shape,
                key: &key,
            };
            let claim = row_claim(&matrix, 4);
            let bits = shape.log_bits();
            let dense = matrix
                .claim(&claim.gates, claim.rows.as_ref(), None, None)
                .unwrap();
            // The value at a point with no table is the value of the table.
            let at: Vec<_> = (0..bits as u128).map(|i| field(500 + i)).collect();
            assert_eq!(
                matrix
                    .values(&claim.gates, claim.rows.as_ref(), None, None, &at)
                    .unwrap(),
                (dense.evaluate(shape, &at).unwrap(), dense.target())
            );
            let mut values = dense.dense(shape);
            values.push(dense.target());
            let table = Table::plain(values);
            let projected = Projected {
                matrix: &matrix,
                input: FoldInput::Proof(&claim),
            };
            let low = SMALL_ROUNDS;
            let random = |count: usize, tag: u128| -> Vec<Gf> {
                (0..count as u128).map(|i| field(tag * 1000 + i)).collect()
            };
            // One vector that is zero on the grid, as the unit point gives.
            let mut unit = vec![Gf::ZERO; 1 << (bits + 1 - low)];
            unit[1 << (bits - low)] = field(77);
            let high = vec![random(1 << (bits + 1 - low), 1), unit];
            assert_eq!(
                projected.high_sums(low, &high).unwrap(),
                table.high_sums(low, &high).unwrap()
            );
            let bound = random(1 << low, 2);
            let len = 1 << (bits + 1 - low);
            assert_eq!(
                projected.fold_low(low, &bound, len).unwrap(),
                table.fold_low(low, &bound, len).unwrap()
            );
            // A vector that does not cover the constant is a failure.
            assert!(projected.fold_low(low, &bound, len / 2).is_none());
            assert!(projected.high_sums(low, &[random(len / 2, 3)]).is_none());
        }
        let point: Vec<_> = (0..11).map(|i| field(i + 300)).collect();
        let scale = field(9);
        let split = SplitEq::new(&point, scale);
        let full = equality_table(&point);
        assert!((0..full.len()).all(|i| split.at(i) == scale * full[i]));
        let mut run = vec![Gf::ZERO; 300];
        split.fill(60, &mut run);
        assert!(run.iter().zip(&full[60..]).all(|(&a, &b)| a == scale * b));
        for first in [0, 1, 37, 63, 64, 1000, 1920] {
            let word = full[first..first + WORD_BITS]
                .iter()
                .rev()
                .fold(Gf::ZERO, |value, &bit| times_x(value) + scale * bit);
            assert_eq!(split.word(first), word, "{first}");
        }
    }

    /// A fold takes the claim of an earlier fold. A chain of folds of two
    /// inputs gives one true claim.
    #[test]
    fn fold_of_a_folded_claim() {
        let relation = circuit();
        let key = [9; 32];
        let matrix = Matrix {
            relation: &relation,
            start: 37,
            shape: Shape::new(7, 3).unwrap(),
            key: &key,
        };
        let claims: Vec<_> = (0..4).map(|j| claim(&matrix, j + 20)).collect();
        let first = [FoldInput::Proof(&claims[0]), FoldInput::Proof(&claims[1])];
        let (proof, mut running) = fold(&matrix, tx(), &first).unwrap();
        assert!(check_fold(&matrix, tx(), &first, &proof).is_some());
        for next in &claims[2..] {
            let inputs = [FoldInput::Folded(&running), FoldInput::Proof(next)];
            let (proof, folded) = fold(&matrix, tx(), &inputs).unwrap();
            let checked = check_fold(&matrix, tx(), &inputs, &proof).unwrap();
            assert_eq!(checked.value, folded.value);
            // A false running claim gives a false claim, or the check fails.
            let mut wrong = running.clone();
            wrong.value += Gf::ONE;
            let wrong = [FoldInput::Folded(&wrong), FoldInput::Proof(next)];
            assert!(check_fold(&matrix, tx(), &wrong, &proof)
                .is_none_or(|folded| !folded.settle(&matrix)));
            running = checked;
        }
        assert!(running.settle(&matrix));
        // Two folded claims fold to one.
        let other = [FoldInput::Proof(&claims[3]), FoldInput::Proof(&claims[0])];
        let (_, other) = fold(&matrix, tx(), &other).unwrap();
        let inputs = [FoldInput::Folded(&running), FoldInput::Folded(&other)];
        let (proof, _) = fold(&matrix, tx(), &inputs).unwrap();
        assert!(check_fold(&matrix, tx(), &inputs, &proof)
            .unwrap()
            .settle(&matrix));
    }
}
