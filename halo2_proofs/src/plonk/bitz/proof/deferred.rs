//! EXPERIMENT (deferred claims): the verifier as a core and a settle step,
//! and the fold of the claims of several proofs.
//!
//! The profile switch `defer` selects the split. Only the clear profile
//! `beep:` has it. With the switch:
//!
//! - The proof holds two more values: the constant of the binary gate
//!   projection, and the value of all bit weights at the point of the
//!   ring-switch sumcheck. For a circuit with product rows over GF(2^128),
//!   each of the two values is the sum of the part of the bit gates and of
//!   the part of the rows (EXPERIMENT, row claims).
//! - `Key::verify_core` does each check that does not read the gate
//!   matrix of the circuit. It returns the claims on the matrix.
//! - `Key::settle` evaluates the matrix and checks the claims.
//! - `Key::verify` runs both. It accepts and rejects as before.
//!
//! A proof whose claims are not settled proves nothing. `Key::fold` and
//! `Key::check_fold` reduce the claims of several proofs of one key to
//! one claim, and `Key::settle_folded` checks that claim.

use std::fmt;

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use super::{
    binary_sumcheck::deferred::{
        self as gates, FoldInput as GateInput, FoldedClaim as FoldedGates, GateClaim, Matrix,
    },
    gf_exp::ExpPoint,
    gf_rows::deferred::RowPoint,
    indexed_lookup::deferred::{self as lookups, LookupPoint},
    keccak::deferred::KeccakPoint,
    sumcheck::{absorb, arity, check_work, combine, eq_table, replay, sample},
    Batch, ClearPallasProof, Key, PallasProof, ProductProof, Proof,
};
use crate::plonk::bitz::{
    binary_field::F128,
    counters::{self, Phase},
    pcs::{ArithmeticClaim, Opening},
    transcript::Blake3Transcript,
};

/// EXPERIMENT (exponent rows): the point of the exponent rows as plain values.
pub(in crate::plonk::bitz) mod exp_values;
/// EXPERIMENT (Keccak claims): the Keccak point of a claim as plain values.
pub(in crate::plonk::bitz) mod keccak_values;
/// EXPERIMENT (Pallas fold): the fold of the claims on the Pallas matrix work.
pub(in crate::plonk::bitz) mod pallas_fold;
/// EXPERIMENT (first recursion): the claims as plain values.
pub(in crate::plonk::bitz) mod recursion_api;
/// EXPERIMENT (row claims): the row point of a claim as plain values.
pub(in crate::plonk::bitz) mod row_values;
/// EXPERIMENT (random start claim): a true claim of a fold at a random point.
pub(in crate::plonk::bitz) mod start_claim;

/// The values of the Pallas matrix work that the proof claims, with the
/// switch `deferp`.
#[derive(Clone)]
pub(super) struct PallasValues {
    /// The batched constants of the equations, without the public inputs.
    constant: Fp,
    /// The constant of each lookup projection.
    lookups: Vec<Fp>,
    /// The value of the bit weights at the point of the bit sumcheck.
    weight: Fp,
}

impl PallasValues {
    pub(super) fn fields(&self) -> impl Iterator<Item = Fp> + '_ {
        std::iter::once(self.constant)
            .chain(self.lookups.iter().copied())
            .chain([self.weight])
    }

    pub(super) fn from_fields(mut fields: Vec<Fp>) -> Option<Self> {
        let weight = fields.pop()?;
        let mut fields = fields.into_iter();
        Some(Self {
            constant: fields.next()?,
            lookups: fields.collect(),
            weight,
        })
    }

    fn absorb(&self, transcript: &mut Blake3Transcript) {
        for value in self.fields() {
            absorb(transcript, value);
        }
    }

    /// The prover sets the weight and binds the values.
    pub(super) fn send(&mut self, weight: Fp, transcript: &mut Blake3Transcript) {
        self.weight = weight;
        self.absorb(transcript);
    }
}

/// The claim on the Pallas matrix work of one proof: the challenges and
/// the values. The bit weights are a function of the relation and of
/// these challenges.
#[derive(Clone)]
pub(super) struct PallasClaim {
    /// The batch point of the equations.
    tau: Vec<Fp>,
    /// The point of the product sumcheck, and the challenge that joins
    /// its terminal values.
    products: Vec<Fp>,
    eta: Fp,
    /// The batch challenge and the points of the lookups.
    lookup_eta: Option<Fp>,
    lookups: Vec<LookupPoint>,
    /// The point of the bit sumcheck.
    bits: Vec<Fp>,
    values: PallasValues,
}

impl PallasClaim {
    fn field_elements(&self) -> usize {
        self.tau.len()
            + self.products.len()
            + 1
            + usize::from(self.lookup_eta.is_some())
            + self.lookups.iter().map(LookupPoint::len).sum::<usize>()
            + self.bits.len()
            + self.values.lookups.len()
            + 2
    }
}

/// eq(point, index) for one index.
fn eq_index(point: &[Fp], index: usize) -> Fp {
    point.iter().enumerate().fold(Fp::ONE, |all, (i, &at)| {
        all * if index >> i & 1 == 1 {
            at
        } else {
            Fp::ONE - at
        }
    })
}

/// The number of field elements of the point of the product rows.
fn row_fields(rows: &RowPoint) -> usize {
    rows.tau.len() + rows.r.len() + 1
}

/// The number of field elements of the point of the exponent rows.
fn exp_fields(exps: &ExpPoint) -> usize {
    exps.tau.len() + exps.leaf.len() + 1
}

/// The claims that `Key::verify_core` leaves open.
pub struct Claims {
    /// The claim on the gate matrix. A key without binary gates has none.
    gates: Option<GateClaim>,
    /// The claim on the Pallas matrix work, with the switch `deferp`.
    pallas: Option<PallasClaim>,
}

impl fmt::Debug for Claims {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Claims").finish_non_exhaustive()
    }
}

impl Claims {
    /// The number of field elements of the claims: the points and the values.
    pub fn field_elements(&self) -> usize {
        self.gates.as_ref().map_or(0, |claim| {
            claim.gates.z.len()
                + claim.gates.rho.len()
                + claim.point.len()
                + 4
                + claim.rows.as_ref().map_or(0, row_fields)
                + claim.keccak.as_ref().map_or(0, KeccakPoint::field_elements)
                + claim.exps.as_ref().map_or(0, exp_fields)
        })
    }

    /// The number of Pallas field elements of the Pallas claim.
    pub fn pallas_field_elements(&self) -> usize {
        self.pallas.as_ref().map_or(0, PallasClaim::field_elements)
    }
}

#[cfg(test)]
impl Claims {
    /// The claim on the gate matrix, for a test that changes it.
    pub(super) fn gate_claim_mut(&mut self) -> &mut GateClaim {
        self.gates.as_mut().expect("a gate claim")
    }

    /// The claim on the gate matrix.
    pub(super) fn gate_claim(&self) -> &GateClaim {
        self.gates.as_ref().expect("a gate claim")
    }
}

/// The proof of a fold.
#[derive(Clone, Debug)]
pub struct FoldProof(Vec<u8>);

impl FoldProof {
    /// The bytes of the proof.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// A proof from its bytes. `Key::check_fold` checks them.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

/// The one claim of a fold.
pub struct FoldedClaim(FoldedGates);

impl fmt::Debug for FoldedClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FoldedClaim")
            .finish_non_exhaustive()
    }
}

impl FoldedClaim {
    /// The number of field elements of the claim.
    pub fn field_elements(&self) -> usize {
        self.0.gates.z.len()
            + self.0.gates.rho.len()
            + self.0.point.len()
            + 2
            + self.0.rows.as_ref().map_or(0, row_fields)
            + self
                .0
                .keccak
                .as_ref()
                .map_or(0, KeccakPoint::field_elements)
    }
}

/// One input of a fold: the claims of a proof, or the claim of a fold.
#[derive(Clone, Copy, Debug)]
pub enum FoldInput<'a> {
    /// The claims that `Key::verify_core` returned for one proof.
    Proof(&'a Claims),
    /// The claim that `Key::check_fold` or `Key::fold` returned.
    Folded(&'a FoldedClaim),
}

impl<'a> From<&'a Claims> for FoldInput<'a> {
    fn from(claims: &'a Claims) -> Self {
        Self::Proof(claims)
    }
}

impl<'a> From<&'a FoldedClaim> for FoldInput<'a> {
    fn from(claim: &'a FoldedClaim) -> Self {
        Self::Folded(claim)
    }
}

/// A failure of the split verifier or of the fold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferError {
    /// The profile of the key has no split. It needs the clear profile
    /// `beep:` with the switch `defer`.
    NoSplit,
    /// The core rejects the proof.
    Rejected,
    /// A fold needs one claim or more, and each claim needs a gate matrix.
    NoClaims,
    /// A claim comes from a key with another relation.
    OtherKey,
    /// EXPERIMENT (row claims): the circuit has product rows and a claim
    /// has no row point, or the claim has one and the circuit has no rows.
    RowPoint,
    /// EXPERIMENT (Keccak claims): the circuit has Keccak permutations and
    /// a claim has no Keccak point, or the claim has one and the circuit
    /// has no permutation.
    KeccakPoint,
    /// EXPERIMENT (exponent rows): the circuit has exponent rows and a
    /// claim has no point for them, or the claim has one and the circuit
    /// has no exponent row.
    ExponentRows,
    /// The prover cannot fold the claims. One of them has a wrong shape.
    FoldFailed,
    /// The fold proof does not fit the claims.
    FoldRejected,
}

impl fmt::Display for DeferError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoSplit => "the profile has no core and settle split",
            Self::Rejected => "the verifier core rejects the proof",
            Self::NoClaims => "a fold needs one claim or more on a gate matrix",
            Self::OtherKey => "a claim comes from a key with another relation",
            Self::RowPoint => "a claim and the circuit do not agree on the product rows",
            Self::KeccakPoint => "a claim and the circuit do not agree on the Keccak permutations",
            Self::ExponentRows => "a claim and the circuit do not agree on the exponent rows",
            Self::FoldFailed => "the claims have a wrong shape for a fold",
            Self::FoldRejected => "the fold proof does not fit the claims",
        })
    }
}

impl std::error::Error for DeferError {}

impl Key {
    /// The verifier of this key has a core and a settle step.
    ///
    /// EXPERIMENT (Keccak claims): a key with Keccak permutations has a
    /// split too. The core runs the rounds of the Keccak GKR
    /// (`keccak/deferred.rs`).
    pub fn defers(&self) -> bool {
        self.beep.defers() && self.binary_masks.is_none()
    }

    /// The transcript of a fold, in the transcript mode of the profile.
    fn fold_transcript(&self) -> Blake3Transcript {
        self.beep.transcript("Halo2 BitZ deferred claim fold v1")
    }

    fn matrix(&self) -> Matrix<'_> {
        Matrix {
            relation: &self.relation.binary,
            start: self.relation.binary_start,
            shape: self.shape,
            key: &self.digest,
        }
    }

    /// The core also takes the values of the Pallas matrix work from the proof.
    pub fn defers_pallas(&self) -> bool {
        self.defers() && self.beep.defers_pallas()
    }

    /// The prover side: the values of the Pallas matrix work of a proof.
    /// The weight is set after the bit sumcheck.
    pub(super) fn pallas_values(&self, instance: &[&[Fp]], batch: &Batch) -> Option<PallasValues> {
        let relation = &self.relation;
        self.defers_pallas().then(|| PallasValues {
            // `batch.constant` holds the public inputs. Take them out.
            constant: relation
                .public
                .iter()
                .fold(batch.constant, |sum, &(equation, cell)| {
                    sum + batch.equations[equation] * relation.public_cell(instance, cell)
                }),
            lookups: batch.lookups.clone(),
            weight: Fp::ZERO,
        })
    }

    /// The steps of `batch`, `verify_clear_pallas` and the bit sumcheck
    /// without the work on the relation. The core reads the three kinds
    /// of values from the proof. Return the claim and the evaluation of
    /// the witness.
    fn pallas_core(
        &self,
        instance: &[&[Fp]],
        proof: &Proof,
        clear: &ClearPallasProof,
        transcript: &mut Blake3Transcript,
    ) -> Option<(PallasClaim, Fp)> {
        let relation = &self.relation;
        let sent = proof.pallas_values.as_ref()?;
        if relation.lookups.len() != clear.lookups.len() {
            return None;
        }
        // The point of `sample_eq` in `batch`.
        let tau: Vec<_> = (0..arity(relation.equations.len()))
            .map(|_| sample(transcript))
            .collect();
        // The public inputs: one equality weight for each public cell.
        let public = relation
            .public
            .iter()
            .fold(Fp::ZERO, |sum, &(equation, cell)| {
                sum + eq_index(&tau, equation) * relation.public_cell(instance, cell)
            });
        let constant = sent.constant - public;
        counters::phase(Phase::PallasGates);
        absorb(transcript, clear.linear);
        let initial = Fp::ZERO - constant - clear.linear;
        let (products, terminal) = match (&self.factored, &clear.products) {
            (Some(layout), ProductProof::Factored(proof)) => {
                (layout.verify(proof, initial, transcript)?, None)
            }
            (None, ProductProof::Quadratic { rounds, values }) => {
                let (claim, point) =
                    replay(rounds, arity(relation.products.len()), initial, transcript)?;
                if values[0] * values[1] != claim
                    || (relation.products.is_empty() && *values != [Fp::ZERO; 2])
                {
                    return None;
                }
                for &value in values {
                    absorb(transcript, value);
                }
                (point, Some(*values))
            }
            _ => return None,
        };
        let lookup_claims = relation
            .lookups
            .iter()
            .zip(&clear.lookups)
            .map(|(lookup, proof)| proof.verify(lookup, transcript))
            .collect::<Option<Vec<_>>>()?;
        check_work(transcript, clear.combine_nonce)?;
        let eta = sample(transcript);
        let claim = match (&self.factored, &clear.products, terminal) {
            (Some(layout), ProductProof::Factored(proof), _) => {
                clear.linear + layout.terminal_claim(proof, eta)
            }
            (None, _, Some(values)) => combine(clear.linear, values, eta),
            _ => return None,
        };
        let (target, lookup_eta, lookup_points) =
            lookups::core_target(&lookup_claims, &sent.lookups, transcript)?;
        counters::phase(Phase::PallasBits);
        let (claim, bits) = replay(&proof.bits, self.bit_log(), claim + target, transcript)?;
        let evaluation = proof.evaluation?;
        if sent.weight * evaluation != claim {
            return None;
        }
        sent.absorb(transcript);
        Some((
            PallasClaim {
                tau,
                products,
                eta,
                lookup_eta,
                lookups: lookup_points,
                bits,
                values: sent.clone(),
            },
            evaluation,
        ))
    }

    /// The Pallas matrix work at the challenges of a claim: the code of
    /// `batch`, of the projections and of the bit weights.
    fn settle_pallas(&self, claim: &PallasClaim) -> Option<()> {
        let relation = &self.relation;
        if claim.tau.len() != arity(relation.equations.len()) || claim.bits.len() != self.bit_log()
        {
            return None;
        }
        // The split is for the clear profile. The batched bit products and
        // the shared selections exist only in a separated layout, which
        // needs the masked binary sumcheck. The terminal claim of the core
        // does not read their values.
        if !relation.bit_products.is_empty() || !relation.selections.is_empty() {
            return None;
        }
        counters::phase(Phase::PallasBatch);
        let equations = eq_table(&claim.tau);
        let coordinate_mix = claim.tau.first().copied().unwrap_or(Fp::ZERO);
        let mut words = vec![Fp::ZERO; relation.slots.len()];
        let mut constant = Fp::ZERO;
        for (equation, &weight) in relation.equations.iter().zip(&equations) {
            constant += weight * equation.constant;
            for &(slot, coefficient) in &equation.linear {
                words[slot as usize] += weight * coefficient;
            }
        }
        let mut batch = Batch {
            equations,
            coordinate_mix,
            words,
            constant,
            lookups: Vec::new(),
        };
        counters::phase(Phase::PallasGates);
        match &self.factored {
            Some(layout) => {
                if claim.products.len() != layout.rounds {
                    return None;
                }
                layout.project_factors(relation, &claim.products, claim.eta, &mut batch, |_, _| {});
            }
            None => {
                if claim.products.len() != arity(relation.products.len()) {
                    return None;
                }
                batch.project(&relation.products, &claim.products, claim.eta);
            }
        }
        lookups::settle(
            &relation.lookups,
            &claim.lookups,
            claim.lookup_eta,
            &mut batch,
        )?;
        counters::phase(Phase::PallasBits);
        let chunks = self.chunks.as_ref()?;
        let weight = chunks.evaluate(&chunks.word_weights(&batch.words), &claim.bits);
        (batch.constant == claim.values.constant
            && batch.lookups == claim.values.lookups
            && weight == claim.values.weight)
            .then_some(())
    }

    /// The value of `chunks.evaluate(word_weights(slots), point)`.
    fn bit_weight(&self, slots: &[Fp], point: &[Fp]) -> Option<Fp> {
        let chunks = self.chunks.as_ref()?;
        Some(if chunks.prefers_closed_form() {
            chunks.evaluate_closed(slots, point)
        } else {
            chunks.evaluate(&chunks.word_weights(slots), point)
        })
    }

    /// The steps of `verify_inner` for the clear profile, without the
    /// work on the gate matrix.
    pub(super) fn core(&self, instance: &[&[Fp]], proof: &Proof) -> Option<Claims> {
        if !self.defers()
            || !proof.deferred
            || !self.accepts_instance(instance)
            || self.ordinary_binary_proof() != proof.binary.is_some()
            || self.has_gf_rows() != proof.gf_rows.is_some()
            || self.has_keccak() != proof.keccak.is_some()
            || self.has_gf_exps() != proof.gf_exps.is_some()
        {
            return None;
        }
        let mut transcript = self.transcript(instance, proof.root, &proof.witness_binding);
        check_work(&mut transcript, proof.batch_nonce)?;
        let PallasProof::Clear(clear) = &proof.pallas else {
            return None;
        };
        let (pallas, point, evaluation) = if self.defers_pallas() {
            let (claim, evaluation) = self.pallas_core(instance, proof, clear, &mut transcript)?;
            (Some(claim.clone()), claim.bits, evaluation)
        } else {
            if proof.pallas_values.is_some() {
                return None;
            }
            let mut batch = self.batch(instance, &mut transcript);
            counters::phase(Phase::PallasGates);
            let initial = self.verify_clear_pallas(clear, &mut batch, &mut transcript)?;
            counters::phase(Phase::PallasBits);
            let (claim, point) = replay(&proof.bits, self.bit_log(), initial, &mut transcript)?;
            let weight = self.bit_weight(&batch.words, &point)?;
            let evaluation = proof.evaluation?;
            if weight * evaluation != claim {
                return None;
            }
            (None, point, evaluation)
        };
        absorb(&mut transcript, evaluation);
        counters::phase(Phase::BinaryGates);
        let binary = match &proof.binary {
            Some(binary) => Some(binary.verify_core(&self.relation.binary, &mut transcript)?),
            None => None,
        };
        // EXPERIMENT (row claims): the round checks of the product rows.
        // Their terminal values and their constant join the target of the
        // bit gates. The proof holds the two constants as one sum.
        let (binary, rows) = match (&proof.gf_rows, binary) {
            (None, binary) => (binary, None),
            (Some(_), None) => return None,
            (Some(gf_rows), Some((gates, target))) => {
                counters::phase(Phase::GfRows);
                let (point, rows_target) =
                    gf_rows.verify_core(&self.relation.binary, &mut transcript)?;
                (
                    Some((gates, target + rows_target + gf_rows.constant())),
                    Some((point, gf_rows.constant())),
                )
            }
        };
        // EXPERIMENT (exponent rows): the round checks of the GKR. The two
        // terminal claims join the target. The rows have no constant.
        let (binary, exps) = match (&proof.gf_exps, binary) {
            (None, binary) => (binary, None),
            (Some(_), None) => return None,
            (Some(gf_exps), Some((gates, target))) => {
                counters::phase(Phase::GfExp);
                let (point, exp_target) =
                    gf_exps.verify_core(&self.relation.binary, &mut transcript)?;
                (Some((gates, target + exp_target)), Some(point))
            }
        };
        // EXPERIMENT (Keccak claims): the rounds of the Keccak GKR. The two
        // claimed values and the constant join the same target. The proof
        // holds the constant in the same sum.
        let (binary, keccak) = match (&proof.keccak, binary) {
            (None, binary) => (binary, None),
            (Some(_), None) => return None,
            (Some(keccak), Some((gates, target))) => {
                counters::phase(Phase::Keccak);
                let (point, keccak_target) =
                    keccak.verify_core(&self.relation.binary, &mut transcript)?;
                (
                    Some((gates, target + keccak_target + keccak.constant())),
                    Some((point, keccak.constant())),
                )
            }
        };
        counters::phase(Phase::Lift);
        let (weights, columns, context) = self.opening(&point, Fp::ONE, &mut transcript);
        let arithmetic = ArithmeticClaim {
            rows: &weights,
            columns: &columns,
            value: evaluation,
            pallas_masks: &[],
        };
        let core = Opening {
            shape: self.shape,
            policy: &self.beep,
            root: proof.root,
            binding: &proof.witness_binding,
            context,
            compact_work: !self.relation.lookups.is_empty(),
            binary_masks: None,
            binary_circuit: None,
            sparse: self.sparse.as_ref(),
            lazy_circuit: None,
            lazy_witness: None,
        }
        .verify_core(
            &arithmetic,
            binary.as_ref().map(|(_, target)| *target),
            &proof.opening,
        )?;
        let gates = match (binary, core.claim, &proof.binary) {
            (Some((gates, _)), Some(claim), Some(binary)) => {
                let (rows, constant) = rows.unzip();
                let (keccak, keccak_constant) = keccak.unzip();
                Some(GateClaim {
                    gates,
                    rows,
                    keccak,
                    exps,
                    point: claim.point,
                    scale: claim.scale,
                    value: claim.value,
                    constant: binary.constant()
                        + constant.unwrap_or(F128::ZERO)
                        + keccak_constant.unwrap_or(F128::ZERO),
                    key: self.digest,
                })
            }
            (None, None, None) => None,
            _ => return None,
        };
        Some(Claims { gates, pallas })
    }

    pub(super) fn settle_claims(&self, claims: &Claims) -> bool {
        claims
            .pallas
            .as_ref()
            .is_none_or(|claim| self.settle_pallas(claim).is_some())
            && claims
                .gates
                .as_ref()
                .is_none_or(|claim| claim.settle(&self.matrix()))
    }

    /// Check a proof without the work on the gate matrix of the circuit.
    /// The result is the list of claims on the matrix. The proof is valid
    /// only if `settle` accepts the claims.
    pub fn verify_core(&self, instance: &[&[Fp]], proof: &Proof) -> Result<Claims, DeferError> {
        if !self.defers() {
            return Err(DeferError::NoSplit);
        }
        counters::start();
        let claims = self.core(instance, proof);
        counters::report("core", claims.is_some());
        claims.ok_or(DeferError::Rejected)
    }

    /// Evaluate the gate matrix and check the claims of one proof.
    pub fn settle(&self, claims: &Claims) -> bool {
        counters::start();
        let accepted = self.settle_claims(claims);
        counters::report("settle", accepted);
        accepted
    }

    /// The inputs of a fold as claims on the gate matrix of this key.
    fn gate_inputs<'a>(&self, inputs: &[FoldInput<'a>]) -> Result<Vec<GateInput<'a>>, DeferError> {
        if inputs.is_empty() {
            return Err(DeferError::NoClaims);
        }
        inputs
            .iter()
            .map(|input| {
                let (input, key) = match input {
                    FoldInput::Proof(claims) => {
                        let claim = claims.gates.as_ref().ok_or(DeferError::NoClaims)?;
                        (GateInput::Proof(claim), claim.key)
                    }
                    FoldInput::Folded(claim) => (GateInput::Folded(&claim.0), claim.0.key),
                };
                if key != self.digest {
                    Err(DeferError::OtherKey)
                } else if input.has_rows() != self.has_gf_rows() {
                    Err(DeferError::RowPoint)
                } else if input.has_keccak() != self.has_keccak() {
                    Err(DeferError::KeccakPoint)
                } else if input.has_exps() != self.has_gf_exps() {
                    Err(DeferError::ExponentRows)
                } else {
                    Ok(input)
                }
            })
            .collect()
    }

    /// Reduce the claims of several proofs of this key, or the claims of
    /// earlier folds, to one claim.
    pub fn fold(&self, inputs: &[FoldInput<'_>]) -> Result<(FoldProof, FoldedClaim), DeferError> {
        if !self.defers() {
            return Err(DeferError::NoSplit);
        }
        let inputs = self.gate_inputs(inputs)?;
        counters::start();
        counters::phase(Phase::BinaryGates);
        let folded = gates::fold(&self.matrix(), self.fold_transcript(), &inputs);
        counters::report("fold", folded.is_some());
        let (proof, claim) = folded.ok_or(DeferError::FoldFailed)?;
        Ok((FoldProof(proof), FoldedClaim(claim)))
    }

    /// Check a fold. The result is the one claim that stays open. This
    /// reads no entry of the gate matrix.
    pub fn check_fold(
        &self,
        inputs: &[FoldInput<'_>],
        proof: &FoldProof,
    ) -> Result<FoldedClaim, DeferError> {
        if !self.defers() {
            return Err(DeferError::NoSplit);
        }
        let inputs = self.gate_inputs(inputs)?;
        counters::start();
        counters::phase(Phase::BinaryGates);
        let folded = gates::check_fold(&self.matrix(), self.fold_transcript(), &inputs, &proof.0);
        counters::report("check_fold", folded.is_some());
        folded.map(FoldedClaim).ok_or(DeferError::FoldRejected)
    }

    /// Evaluate the gate matrix and check the claim of a fold.
    pub fn settle_folded(&self, claim: &FoldedClaim) -> bool {
        counters::start();
        let accepted = claim.0.settle(&self.matrix());
        counters::report("settle_folded", accepted);
        accepted
    }

    /// The sizes of the gate matrix: the logarithm of the bits of the
    /// opening grid, of the gates and of the products, then the number of
    /// gates and of products.
    pub fn gate_matrix_sizes(&self) -> [usize; 5] {
        let relation = &self.relation.binary;
        [
            self.shape.log_bits(),
            super::sumcheck::arity(relation.gates.len()),
            super::sumcheck::arity(relation.products.len()),
            relation.gates.len(),
            relation.products.len(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        plonk::{
            bitz::{binary_field::F128, BinaryCircuitBuilder, BinaryWire, OpeningProfile},
            Advice, Circuit, Column, ConstraintSystem, Error, Instance,
        },
    };

    /// Three advice cells for two input bits and their AND. The third cell
    /// is public.
    #[derive(Default)]
    struct Cells([bool; 3]);

    impl Circuit<Fp> for Cells {
        type Config = (Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let advice = meta.advice_column();
            let instance = meta.instance_column();
            meta.enable_equality(advice);
            meta.enable_equality(instance);
            (advice, instance)
        }

        fn synthesize(
            &self,
            (advice, instance): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let output = layouter.assign_region(
                || "bits",
                |mut region| {
                    let mut last = None;
                    for row in 0..3 {
                        let value = Fp::from(u64::from(self.0[row]));
                        let cell =
                            region.assign_advice(|| "bit", advice, row, || Value::known(value))?;
                        last = Some(cell.cell());
                    }
                    Ok(last.unwrap())
                },
            )?;
            layouter.constrain_instance(output, instance, 0)
        }
    }

    fn key(ladder: &str) -> Key {
        let mut builder = BinaryCircuitBuilder::new();
        let a = builder.input().unwrap();
        let b = builder.input().unwrap();
        let c = builder.and(&a, &b).unwrap();
        // Gates with a constant, so that the projection has a constant.
        let mut wire = builder.xor(&c, &BinaryWire::constant(true)).unwrap();
        for _ in 0..40 {
            let not = builder.xor(&wire, &BinaryWire::constant(true)).unwrap();
            let and = builder.and(&not, &a).unwrap();
            wire = builder.xor(&and, &b).unwrap();
        }
        for (row, bit) in [a, b, c].into_iter().enumerate() {
            builder.bind((0, row), &[bit]).unwrap();
        }
        Key::from_circuit_with_binary(
            4,
            &Cells::default(),
            b"deferred test",
            None,
            builder.build(),
            OpeningProfile {
                ladder,
                row_log: None,
                recursive_k: 3,
                query_grinding: 0,
                final_log: 0,
            },
        )
        .unwrap()
    }

    fn prove(key: &Key, a: bool, b: bool) -> ([Fp; 1], Proof) {
        let instance = [Fp::from(u64::from(a & b))];
        let proof = key
            .prove_circuit_with_binary(&Cells([a, b, a & b]), &[&instance], &[a, b])
            .unwrap();
        (instance, Proof::from_bytes(key, &proof.to_bytes()).unwrap())
    }

    #[test]
    fn core_and_settle_accept_and_reject_as_the_whole_verifier() {
        for ladder in [
            "beep:6-8+defer",
            "beep:6-8+noweights+gkrcoef+cap5+defer",
            "beep:6-8+rtx+hints+defer+deferp",
            "beep:6-8+defer+deferp+lift7",
        ] {
            let key = key(ladder);
            assert!(key.defers());
            let (instance, mut proof) = prove(&key, true, true);
            assert!(key.verify(&[&instance], &proof));
            assert!(!key.verify(&[&[Fp::ZERO]], &proof));
            assert_eq!(
                key.verify_core(&[&[Fp::ZERO]], &proof).unwrap_err(),
                DeferError::Rejected
            );
            let mut claims = key.verify_core(&[&instance], &proof).unwrap();
            assert!(key.settle(&claims));
            // The claim has a constant that is not zero in this circuit.
            let gates = claims.gates.as_mut().unwrap();
            assert_ne!(gates.constant, F128::ZERO);
            // A false claimed value fails in settle.
            gates.value += F128::ONE;
            assert!(!key.settle(&claims));
            let gates = claims.gates.as_mut().unwrap();
            gates.value += F128::ONE;
            gates.constant += F128::ONE;
            assert!(!key.settle(&claims));
            // The values of the Pallas side, with the switch `deferp`.
            assert_eq!(key.defers_pallas(), ladder.contains("deferp"));
            if key.defers_pallas() {
                assert!(claims.pallas_field_elements() > 0);
                let mut claims = key.verify_core(&[&instance], &proof).unwrap();
                assert!(key.settle(&claims));
                claims.pallas.as_mut().unwrap().values.weight += Fp::ONE;
                assert!(!key.settle(&claims));
                let pallas = claims.pallas.as_mut().unwrap();
                pallas.values.weight -= Fp::ONE;
                pallas.values.constant += Fp::ONE;
                assert!(!key.settle(&claims));
                // A false value in the proof fails in the core or in settle.
                for change in 0..2 {
                    let (_, mut proof) = prove(&key, true, true);
                    let values = proof.pallas_values.as_mut().unwrap();
                    if change == 0 {
                        values.weight += Fp::ONE;
                    } else {
                        values.constant += Fp::ONE;
                    }
                    assert!(!key.verify(&[&instance], &proof));
                    assert!(!key
                        .verify_core(&[&instance], &proof)
                        .is_ok_and(|claims| key.settle(&claims)));
                }
            } else {
                assert_eq!(claims.pallas_field_elements(), 0);
            }
            // A false constant in the proof fails in the core or in settle.
            let binary = proof.binary.as_mut().unwrap();
            binary.set_constant(binary.constant() + F128::ONE);
            assert!(!key.verify(&[&instance], &proof));
            assert!(!key
                .verify_core(&[&instance], &proof)
                .is_ok_and(|claims| key.settle(&claims)));
        }
    }

    #[test]
    fn a_key_without_the_switch_has_no_split() {
        for ladder in ["beep:6-8+cap5", "beep-mask-gkr:6-8+defer"] {
            let key = key(ladder);
            assert!(!key.defers());
            let (instance, proof) = prove(&key, true, false);
            assert!(key.verify(&[&instance], &proof));
            assert_eq!(
                key.verify_core(&[&instance], &proof).unwrap_err(),
                DeferError::NoSplit
            );
        }
    }

    /// EXPERIMENT (engineering pass): the fold proof and its claim do not
    /// depend on the number of threads.
    #[test]
    fn a_fold_has_the_same_bytes_for_each_number_of_threads() {
        let key = key("beep:6-8+gkrcoef+defer");
        let proofs = [(true, true), (false, true)].map(|(a, b)| prove(&key, a, b));
        let claims: Vec<_> = proofs
            .iter()
            .map(|(instance, proof)| key.verify_core(&[instance], proof).unwrap())
            .collect();
        let inputs: Vec<FoldInput<'_>> = claims.iter().map(FoldInput::from).collect();
        let fold = |threads: usize| {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let (proof, folded) = key.fold(&inputs).unwrap();
                (proof.as_bytes().to_vec(), folded.values())
            })
        };
        let one = fold(1);
        for threads in [2, 3, 8] {
            let other = fold(threads);
            assert!(other.0 == one.0, "{threads} threads");
            assert!(other.1 == one.1, "{threads} threads");
        }
    }

    #[test]
    fn fold_of_the_claims_of_several_proofs() {
        let key = key("beep:6-8+gkrcoef+defer");
        let proofs = [(true, true), (true, false), (false, false)].map(|(a, b)| prove(&key, a, b));
        let claims: Vec<_> = proofs
            .iter()
            .map(|(instance, proof)| key.verify_core(&[instance], proof).unwrap())
            .collect();
        let claims: Vec<FoldInput<'_>> = claims.iter().map(FoldInput::from).collect();
        let (proof, folded) = key.fold(&claims).unwrap();
        assert!(key.settle_folded(&folded));
        let checked = key.check_fold(&claims, &proof).unwrap();
        assert!(key.settle_folded(&checked));
        // A fold of the folded claim and of the claims of a proof.
        let chain = [FoldInput::from(&checked), claims[0]];
        let (next, _) = key.fold(&chain).unwrap();
        let next = key.check_fold(&chain, &next).unwrap();
        assert!(key.settle_folded(&next));
        // A key with another relation does not take the claims.
        let other = {
            let mut builder = BinaryCircuitBuilder::new();
            let a = builder.input().unwrap();
            let b = builder.input().unwrap();
            let c = builder.and(&a, &b).unwrap();
            builder.and(&c, &a).unwrap();
            for (row, bit) in [a, b, c].into_iter().enumerate() {
                builder.bind((0, row), &[bit]).unwrap();
            }
            Key::from_circuit_with_binary(
                4,
                &Cells::default(),
                b"deferred test",
                None,
                builder.build(),
                OpeningProfile {
                    ladder: "beep:6-8+gkrcoef+defer",
                    row_log: None,
                    recursive_k: 3,
                    query_grinding: 0,
                    final_log: 0,
                },
            )
            .unwrap()
        };
        assert_eq!(other.fold(&claims).unwrap_err(), DeferError::OtherKey);
        assert_eq!(
            other.check_fold(&claims, &proof).unwrap_err(),
            DeferError::OtherKey
        );
        // The proof of a fold fits one list of claims, in one order.
        let other = [claims[1], claims[0], claims[2]];
        assert!(!key
            .check_fold(&other, &proof)
            .is_ok_and(|claim| key.settle_folded(&claim)));
        assert!(!key
            .check_fold(&claims[..2], &proof)
            .is_ok_and(|claim| key.settle_folded(&claim)));
        assert_eq!(key.fold(&[]).unwrap_err(), DeferError::NoClaims);
    }
}
