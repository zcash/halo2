//! The Pallas PIOP checks the compiled circuit relation and opens its packed witness.

mod binary;
#[cfg(test)]
mod binary_tests;
mod bit_sumcheck;
mod codec;
mod factored_sumcheck;
mod lookup;
mod sumcheck;

use std::fmt;

use crate::plonk::{
    assigned::evaluate_columns_vartime,
    keygen::assembly::assemble,
    prover::witness::{synthesize_selected_advice, AdviceSelection},
    Circuit, ConstraintSystem,
};
use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use crate::multicore::TheBestReduce;

use self::{
    binary::BinaryProof,
    bit_sumcheck::BitChunks,
    sumcheck::{
        absorb, arity, check_work, combine, eq_table, grind, prove_dot, replay, sample, sample_eq,
        Round,
    },
};

use crate::plonk::bitz::{
    circuit::relation::{linear_value, Product, Relation, Value},
    pcs::{
        Binding, CommittedWitness, Opening, PairedProof, Policy, Root, RowExponents, Shape,
        ARITHMETIC_FOLDS, FIRST_FOLD_LOG, OPENING_RADIX,
    },
    transcript::Blake3Transcript,
    BinaryCircuit, InstanceShape,
};

/// A compiled circuit relation and opening profile.
pub struct Key {
    relation: Relation,
    advice_selection: AdviceSelection,
    domain: &'static [u8],
    factored: Option<factored_sumcheck::Layout>,
    chunks: BitChunks,
    digest: [u8; 32],
    shape: Shape,
    beep: Policy,
}

/// Parameters for the witness commitment and its opening.
#[derive(Clone, Copy, Debug)]
pub struct OpeningProfile<'a> {
    /// Opening profile, such as `beep:6` for initial inverse rate 64.
    pub ladder: &'a str,
    /// Base-two logarithm of the witness grid's row count.
    pub row_log: Option<usize>,
    /// Number of variables folded in BEEP’s second round.
    pub recursive_k: usize,
    /// Proof-of-work bits before the opening queries.
    pub query_grinding: usize,
    /// Base-two logarithm of the final table length, or zero for automatic BEEP sizing.
    pub final_log: usize,
}

/// The circuit checks and packed-witness opening for one proof.
pub struct Proof {
    root: Root,
    witness_binding: Binding,
    batch_nonce: u64,
    linear: Fp,
    products: ProductProof,
    lookups: Vec<lookup::Proof>,
    combine_nonce: u64,
    bits: Vec<Round>,
    evaluation: Fp,
    binary: Option<BinaryProof>,
    opening: PairedProof,
}

enum ProductProof {
    Quadratic { rounds: Vec<Round>, values: [Fp; 2] },
    Factored(factored_sumcheck::Proof),
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Key")
            .field("digest", &self.digest)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Proof {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Proof")
            .field("root", &self.root.0)
            .finish_non_exhaustive()
    }
}

impl Key {
    /// Compile a circuit from native static synthesis.
    pub fn from_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_circuit(k, circuit, domain, None, profile)
    }

    /// Compile a circuit with declared public-input lengths and value bounds.
    pub fn from_circuit_with_shape<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: InstanceShape,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::compile_circuit(k, circuit, domain, Some(instance_shape), profile)
    }

    /// Compile a circuit and binary gates that share one committed witness.
    pub fn from_circuit_with_binary<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile_with_binary(&data, instance_shape, binary)?;
        Self::from_relation(relation, domain, profile)
    }

    fn compile_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile(&data, instance_shape)?;
        Self::from_relation(relation, domain, profile)
    }

    /// Return the digest of the compiled circuit relation.
    pub fn circuit_digest(&self) -> [u8; 32] {
        self.digest
    }

    /// Check the shape and encoding of the public inputs for this circuit.
    pub fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        self.relation.accepts_instance(instance)
    }

    pub(super) fn from_relation(
        relation: Relation,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let log = arity(relation.bits).max(20);
        let (shape, beep) = Self::opening_profile(log, profile)?;
        let digest = relation_digest(&relation);
        let factored = relation
            .factored
            .then(|| factored_sumcheck::Layout::new(&relation.products));
        let chunks = BitChunks::new(&relation, log);
        let advice_selection =
            AdviceSelection::new(relation.rows, relation.advice_len, relation.advice_cells());
        println!(
            "native relation equations={} linear_terms={} products={} slots={} packed_bits={} padded_bits={}",
            relation.equations.len(),
            relation
                .equations
                .iter()
                .map(|e| e.linear.len())
                .sum::<usize>(),
            relation.products.len(),
            relation.slots.len(),
            relation.bits,
            1usize << log,
        );
        if let Some(layout) = &factored {
            println!(
                "Pallas factored sumcheck degree={} rounds={} terminal_values={}",
                layout.degree, layout.rounds, layout.terminals,
            );
        }
        Ok(Self {
            relation,
            advice_selection,
            domain,
            factored,
            chunks,
            digest,
            shape,
            beep,
        })
    }

    /// Select a new opening profile for the compiled relation.
    pub fn select_opening_profile(&mut self, profile: OpeningProfile<'_>) -> Result<(), String> {
        let (shape, beep) = Self::opening_profile(self.shape.log_bits(), profile)?;
        self.shape = shape;
        self.beep = beep;
        Ok(())
    }

    fn opening_profile(log: usize, profile: OpeningProfile<'_>) -> Result<(Shape, Policy), String> {
        let log_rows = profile
            .row_log
            .unwrap_or_else(|| (log.div_ceil(2).max(16) + 2).min(log - 1));
        let log_columns = log
            .checked_sub(log_rows)
            .ok_or("row log exceeds witness arity")?;
        let shape = Shape::new(log_rows, log_columns).ok_or("invalid BitZ witness shape")?;
        let rates = profile
            .ladder
            .strip_prefix("beep:")
            .ok_or("expected a BEEP profile")?;
        let (first, second) = rates
            .split_once('-')
            .map_or((rates, None), |(first, second)| (first, Some(second)));
        let first: usize = first.parse().map_err(debug_error)?;
        let second = match second {
            Some(second) => second.parse().map_err(debug_error)?,
            None => first.checked_add(1).ok_or("invalid BEEP parameters")?,
        };
        let packed_log = shape.log_packed_len();
        let second_fold_log = profile.recursive_k;
        let policy = Policy::new(
            packed_log,
            [first, second],
            profile.query_grinding,
            second_fold_log,
        )
        .ok_or("invalid BEEP parameters")?;
        if profile.final_log != 0
            && packed_log.checked_sub(FIRST_FOLD_LOG + second_fold_log) != Some(profile.final_log)
        {
            return Err("invalid BEEP final message length".into());
        }
        Ok((shape, policy))
    }

    /// Synthesize and prove a circuit with the layout used to construct this key.
    pub fn prove_circuit<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<Proof, String> {
        self.prove_circuit_with_binary(circuit, instance, &[])
    }

    /// Prove the circuit and binary gates against one committed witness.
    pub fn prove_circuit_with_binary<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<Proof, String> {
        self.prove_inner(self.circuit_advice(circuit, instance)?, instance, inputs)
    }

    fn circuit_advice<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<Vec<Fp>, String> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance or advice shape".into());
        }
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let advice = synthesize_selected_advice(
            self.relation.rows.trailing_zeros(),
            circuit,
            instance,
            config,
            cs.constants,
            cs.num_advice_columns,
            self.relation.usable_rows_end,
            &self.advice_selection,
        )
        .map_err(|err| err.to_string())?;
        let [advice] = evaluate_columns_vartime(vec![advice])
            .try_into()
            .expect("one column of selected advice");
        Ok(advice)
    }

    fn prove_inner(
        &self,
        advice: Vec<Fp>,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<Proof, String> {
        let (mut witness, values, binary_operands) =
            self.relation
                .witness_from_advice(instance, inputs, |cell| {
                    advice[self
                        .advice_selection
                        .rank(cell)
                        .expect("compiled advice read")]
                })?;
        drop(advice);
        stage("witness");
        witness.words.resize((1 << self.shape.log_bits()) / 64, 0);
        let commitment = CommittedWitness::new(&self.beep, &witness);
        let root = commitment.root();
        let witness_binding = commitment.binding(&self.beep);
        stage("commit");
        let mut transcript = self.transcript(instance, root, &witness_binding);
        let batch_nonce = grind(&mut transcript);
        let mut batch = self.batch(instance, &mut transcript);
        let linear = (&batch.words)
            .into_par_iter()
            .zip(&values)
            .map(|(&weight, &value)| weight * value)
            .the_best_reduce(|| Fp::ZERO, |a, b| a + b)
            .unwrap_or(Fp::ZERO);
        absorb(&mut transcript, linear);

        let terms = &self.relation.products;
        let initial = Fp::ZERO - batch.constant - linear;
        let (products, product_point) = if let Some(layout) = &self.factored {
            let (proof, point) =
                layout.prove(terms, &batch.equations, &values, initial, &mut transcript)?;
            (ProductProof::Factored(proof), point)
        } else {
            let mut left = vec![Fp::ZERO; terms.len().max(1)];
            let mut right = vec![Fp::ZERO; terms.len().max(1)];
            left.par_iter_mut()
                .zip(&mut right)
                .zip(terms)
                .for_each(|((a, b), term)| {
                    *a = linear_value(&term.factors.left, &values);
                    *b = batch.equations[term.equation]
                        * term.factors.coefficient
                        * linear_value(&term.factors.right, &values);
                });
            let (rounds, point, terminal) = prove_dot(left, right, initial, &mut transcript)?;
            for value in terminal {
                absorb(&mut transcript, value);
            }
            (
                ProductProof::Quadratic {
                    rounds,
                    values: terminal,
                },
                point,
            )
        };
        stage("product sumcheck");
        let (lookups, lookup_claims): (Vec<_>, Vec<_>) = self
            .relation
            .lookups
            .iter()
            .map(|lookup| lookup::Proof::prove(lookup, &values, &mut transcript))
            .collect::<Option<Vec<_>>>()
            .ok_or("indexed lookup reduction failed")?
            .into_iter()
            .unzip();
        if !lookups.is_empty() {
            stage("lookup reduction");
        }

        let combine_nonce = grind(&mut transcript);
        let eta = sample(&mut transcript);
        let claim = self
            .project_products(linear, &products, &product_point, eta, &mut batch)
            .ok_or("wrong Pallas sumcheck mode")?;
        let claim = claim
            + lookup::project(
                &self.relation.lookups,
                &lookup_claims,
                &mut transcript,
                &mut batch,
            )
            .ok_or("invalid indexed lookup claim")?;
        let weights = self.chunks.word_weights(&batch.words);
        let (bits, point, [_, evaluation]) =
            self.chunks
                .prove(&weights, &witness, claim, &mut transcript)?;
        stage("bit sumcheck");
        absorb(&mut transcript, evaluation);
        let (binary, binary_claim) = if self.relation.binary.bits != 0 {
            let (proof, claim) = BinaryProof::prove(
                &self.relation.binary,
                self.relation.binary_start,
                binary_operands,
                &self.shape,
                &mut transcript,
            )?;
            stage("binary sumcheck");
            (Some(proof), Some(claim))
        } else {
            (None, None)
        };
        let (weights, _, context) = self.opening(&point, &mut transcript);
        let opening = Opening {
            shape: self.shape,
            policy: &self.beep,
            root,
            binding: &witness_binding,
            context,
            compact_work: !self.relation.lookups.is_empty(),
        }
        .prove(&weights, binary_claim, &witness, &commitment)
        .ok_or("BitZ witness opening failed")?;
        stage("opening");
        Ok(Proof {
            root,
            witness_binding,
            batch_nonce,
            linear,
            products,
            lookups,
            combine_nonce,
            bits,
            evaluation,
            binary,
            opening,
        })
    }

    /// Verify a proof against the circuit's public inputs.
    pub fn verify(&self, instance: &[&[Fp]], proof: &Proof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &Proof) -> Option<()> {
        if !self.accepts_instance(instance)
            || (self.relation.binary.bits != 0) != proof.binary.is_some()
            || self.relation.lookups.len() != proof.lookups.len()
        {
            return None;
        }
        let mut transcript = self.transcript(instance, proof.root, &proof.witness_binding);
        check_work(&mut transcript, proof.batch_nonce)?;
        let mut batch = self.batch(instance, &mut transcript);
        absorb(&mut transcript, proof.linear);
        let initial = Fp::ZERO - batch.constant - proof.linear;
        let product_point = match (&self.factored, &proof.products) {
            (Some(layout), ProductProof::Factored(proof)) => {
                layout.verify(proof, initial, &mut transcript)?
            }
            (None, ProductProof::Quadratic { rounds, values }) => {
                let (claim, point) = replay(
                    rounds,
                    arity(self.relation.products.len()),
                    initial,
                    &mut transcript,
                )?;
                if values[0] * values[1] != claim
                    || (self.relation.products.is_empty() && *values != [Fp::ZERO; 2])
                {
                    return None;
                }
                for &value in values {
                    absorb(&mut transcript, value);
                }
                point
            }
            _ => return None,
        };
        let lookup_claims = self
            .relation
            .lookups
            .iter()
            .zip(&proof.lookups)
            .map(|(lookup, proof)| proof.verify(lookup, &mut transcript))
            .collect::<Option<Vec<_>>>()?;
        check_work(&mut transcript, proof.combine_nonce)?;
        let eta = sample(&mut transcript);
        let initial = self.project_products(
            proof.linear,
            &proof.products,
            &product_point,
            eta,
            &mut batch,
        )?;
        let initial = initial
            + lookup::project(
                &self.relation.lookups,
                &lookup_claims,
                &mut transcript,
                &mut batch,
            )?;
        let (claim, point) = replay(&proof.bits, self.shape.log_bits(), initial, &mut transcript)?;
        let weights = self.chunks.word_weights(&batch.words);
        if self.chunks.evaluate(&weights, &point) * proof.evaluation != claim {
            return None;
        }
        absorb(&mut transcript, proof.evaluation);
        let binary_claim = match &proof.binary {
            Some(binary) => Some(binary.verify(
                &self.relation.binary,
                self.relation.binary_start,
                &self.shape,
                &mut transcript,
            )?),
            None => None,
        };
        let (weights, columns, context) = self.opening(&point, &mut transcript);
        let folds = Opening {
            shape: self.shape,
            policy: &self.beep,
            root: proof.root,
            binding: &proof.witness_binding,
            context,
            compact_work: !self.relation.lookups.is_empty(),
        }
        .verify(&weights, binary_claim, &proof.opening)?;
        let radix = Fp::from_u128(OPENING_RADIX);
        let evaluation = columns
            .iter()
            .enumerate()
            .fold(Fp::ZERO, |sum, (i, &weight)| {
                let value = folds
                    .iter()
                    .rev()
                    .fold(Fp::ZERO, |sum, f| sum * radix + Fp::from_u128(f[i]));
                sum + weight * value
            });
        (evaluation == proof.evaluation).then_some(())
    }

    fn project_products(
        &self,
        linear: Fp,
        proof: &ProductProof,
        point: &[Fp],
        eta: Fp,
        batch: &mut Batch,
    ) -> Option<Fp> {
        let terms = &self.relation.products;
        match (&self.factored, proof) {
            (Some(layout), ProductProof::Factored(proof)) => {
                Some(linear + layout.project(proof, terms, point, eta, batch))
            }
            (None, ProductProof::Quadratic { values, .. }) => {
                batch.project(terms, point, eta);
                Some(combine(linear, *values, eta))
            }
            _ => None,
        }
    }

    fn transcript(&self, instance: &[&[Fp]], root: Root, binding: &Binding) -> Blake3Transcript {
        let mut transcript = Blake3Transcript::new();
        transcript.absorb_slice(self.domain);
        transcript.absorb_slice(&self.digest);
        transcript.absorb_slice(&(self.shape.log_rows() as u64).to_le_bytes());
        for column in instance {
            transcript.absorb_slice(&(column.len() as u64).to_le_bytes());
            for value in *column {
                transcript.absorb_slice(value.to_repr().as_ref());
            }
        }
        transcript.absorb_slice(&root.0);
        transcript.absorb_slice(&self.beep.frame());
        transcript.absorb_slice(binding);
        transcript
    }

    fn batch(&self, instance: &[&[Fp]], transcript: &mut Blake3Transcript) -> Batch {
        let relation = &self.relation;
        let equations = sample_eq(transcript, arity(relation.equations.len()));
        let mut words = vec![Fp::ZERO; relation.slots.len()];
        let mut constant = Fp::ZERO;
        for (equation, &weight) in relation.equations.iter().zip(&equations) {
            constant += weight * equation.constant;
            for &(slot, coefficient) in &equation.linear {
                words[slot as usize] += weight * coefficient;
            }
        }
        for &(equation, cell) in &relation.public {
            constant -= equations[equation] * relation.public_cell(instance, cell);
        }
        Batch {
            equations,
            words,
            constant,
        }
    }

    fn opening(
        &self,
        point: &[Fp],
        transcript: &mut Blake3Transcript,
    ) -> (RowExponents, Vec<Fp>, [u8; 32]) {
        let (r, c) = point.split_at(self.shape.log_rows());
        let rows = eq_table(r);
        let columns = eq_table(c);
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let digits: Vec<_> = (&rows)
            .into_par_iter()
            .map(|&value| digits(value))
            .collect();
        let weights = std::array::from_fn(|coordinate| {
            digits.iter().map(|digits| digits[coordinate]).collect()
        });
        (weights, columns, context)
    }
}

/// Decompose a Pallas residue in the radix used by the integer BitZ folds.
/// Their exact integer row sums can be recombined with these radix powers.
fn digits(value: Fp) -> [u128; ARITHMETIC_FOLDS] {
    let repr = value.to_repr();
    let lo = u128::from_le_bytes(repr[..16].try_into().unwrap());
    let hi = u128::from_le_bytes(repr[16..].try_into().unwrap());
    let bits = OPENING_RADIX.trailing_zeros();
    let mask = OPENING_RADIX - 1;
    [
        lo & mask,
        ((lo >> bits) | (hi << (128 - bits))) & mask,
        hi >> (2 * bits - 128),
    ]
}

struct Batch {
    equations: Vec<Fp>,
    words: Vec<Fp>,
    constant: Fp,
}

impl Batch {
    fn project(&mut self, products: &[Product], point: &[Fp], eta: Fp) {
        let eta2 = eta * eta;
        for (term, w) in products.iter().zip(eq_table(point)) {
            let left = eta * w;
            let right = eta2 * w * self.equations[term.equation] * term.factors.coefficient;
            for &(slot, coefficient) in &term.factors.left {
                self.words[slot as usize] += left * coefficient;
            }
            for &(slot, coefficient) in &term.factors.right {
                self.words[slot as usize] += right * coefficient;
            }
        }
    }
}

fn stage(name: &str) {
    if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
        eprintln!("full_bitz completed {name}");
    }
}

fn debug_error(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

fn relation_digest(relation: &Relation) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("zcash/halo2-bitz/native-pallas-key/v1");
    let number = |h: &mut blake3::Hasher, x: usize| {
        h.update(&(x as u64).to_le_bytes());
    };
    for n in [
        relation.bits,
        relation.rows,
        relation.advice_len,
        relation.slots.len(),
        relation.equations.len(),
        relation.products.len(),
        relation.public.len(),
        relation.instance_columns,
    ] {
        number(&mut h, n);
    }
    for slot in &relation.slots {
        number(&mut h, slot.bit);
        number(&mut h, slot.width);
    }
    for equation in &relation.equations {
        h.update(equation.constant.to_repr().as_ref());
        number(&mut h, equation.linear.len());
        for &(slot, coefficient) in &equation.linear {
            h.update(&slot.to_le_bytes())
                .update(coefficient.to_repr().as_ref());
        }
    }
    if relation.factored {
        h.update(b"factored Pallas gates v1");
    }
    for term in &relation.products {
        number(&mut h, term.equation);
        if relation.factored {
            number(&mut h, term.factors.len());
        }
        for form in term.factors.forms() {
            number(&mut h, form.len());
            for &(slot, coefficient) in form {
                h.update(&slot.to_le_bytes())
                    .update(coefficient.to_repr().as_ref());
            }
        }
        h.update(term.factors.coefficient.to_repr().as_ref());
    }
    for &(equation, cell) in &relation.public {
        number(&mut h, equation);
        h.update(&cell.to_le_bytes());
    }
    if !relation.lookups.is_empty() {
        h.update(b"Pallas indexed LogUp v1");
        number(&mut h, relation.lookups.len());
        for lookup in &relation.lookups {
            let columns = lookup.kind.columns();
            if columns == 4 {
                h.update(b"tagged lookup");
            }
            number(&mut h, lookup.table.len());
            for row in &lookup.table {
                for value in &row[..columns] {
                    h.update(value.to_repr().as_ref());
                }
            }
            number(&mut h, lookup.inputs.len());
            for row in &lookup.inputs {
                for value in &row[..columns] {
                    match value {
                        Value::Constant(value) => h.update(&[0]).update(&value.to_repr()),
                        Value::Var(slot) => h.update(&[1]).update(&slot.to_le_bytes()),
                    };
                }
            }
            for &slot in &lookup.counts {
                h.update(&slot.to_le_bytes());
            }
        }
    }
    if let Some(instance_shape) = &relation.instance_shape {
        instance_shape.bind(&mut h);
    }
    if relation.binary.bits != 0 {
        h.update(b"binary circuit placement v1");
        number(&mut h, relation.binary_start);
        relation.binary.absorb(&mut h);
    }
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value as CircuitValue},
        plonk::{
            Advice, Assigned, Column, ConstraintSystem, Error, Expression, Instance, Selector,
        },
        poly::Rotation,
    };

    #[derive(Clone)]
    struct StaticConfig {
        advice: Column<Advice>,
        public: Column<Instance>,
        selector: Selector,
        fixed: Column<crate::plonk::Fixed>,
    }

    struct StaticCircuit;

    impl Circuit<Fp> for StaticCircuit {
        type Config = StaticConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
            let config = StaticConfig {
                advice: cs.advice_column(),
                public: cs.instance_column(),
                selector: cs.selector(),
                fixed: cs.fixed_column(),
            };
            cs.enable_equality(config.advice);
            cs.enable_equality(config.public);
            cs.enable_equality(config.fixed);
            cs.enable_constant(config.fixed);
            cs.create_gate("fixed sum", |meta| {
                let q = meta.query_selector(config.selector);
                let a = meta.query_advice(config.advice, Rotation::cur());
                let f = meta.query_fixed(config.fixed);
                let witness = meta.query_advice(config.advice, Rotation::next());
                [
                    q.clone() * (a - f),
                    q * (witness.clone() * witness - Expression::Constant(Fp::from(4))),
                ]
            });
            config
        }

        fn synthesize(
            &self,
            config: StaticConfig,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cell = layouter.assign_region(
                || "static rows",
                |mut region| {
                    config.selector.enable(&mut region, 0)?;
                    let fixed = region.assign_fixed(
                        || "rational fixed",
                        config.fixed,
                        0,
                        || CircuitValue::known(Assigned::Rational(Fp::from(6), Fp::from(2))),
                    )?;
                    let advice = region.assign_advice_from_constant(
                        || "constant advice",
                        config.advice,
                        0,
                        Fp::from(3),
                    )?;
                    region.assign_advice(
                        || "square root",
                        config.advice,
                        1,
                        || CircuitValue::known(Fp::from(2)),
                    )?;
                    region.constrain_equal(fixed.cell(), advice.cell())?;
                    Ok(advice)
                },
            )?;
            layouter.constrain_instance(cell.cell(), config.public, 2)
        }
    }

    struct PublicIncrementCircuit(Fp);

    impl Circuit<Fp> for PublicIncrementCircuit {
        type Config = (Column<Advice>, Column<Instance>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(Fp::ZERO)
        }

        fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
            let advice = cs.advice_column();
            let public = cs.instance_column();
            let selector = cs.selector();
            cs.create_gate("public increment", |meta| {
                let q = meta.query_selector(selector);
                let a = meta.query_advice(advice, Rotation::cur());
                let p = meta.query_instance(public, Rotation(1));
                [
                    q.clone() * (a.clone() - p.clone() - Expression::Constant(Fp::ONE)),
                    q * (a * p - Expression::Constant(Fp::from(6))),
                ]
            });
            (advice, public, selector)
        }

        fn synthesize(
            &self,
            (advice, _, selector): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "public increment",
                |mut region| {
                    selector.enable(&mut region, 0)?;
                    region.assign_advice(
                        || "incremented input",
                        advice,
                        0,
                        || CircuitValue::known(self.0),
                    )?;
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn circuit_layout_reports_assigned_advice_locations() {
        let circuit = StaticCircuit;
        let mut locations = Vec::new();
        crate::plonk::bitz::CircuitLayout::from_circuit(4, &circuit, |index, name, address| {
            locations.push((index, name.to_owned(), address));
        })
        .unwrap();
        assert_eq!(
            locations,
            [
                (0, "static rows".to_owned(), (0, 0)),
                (0, "static rows".to_owned(), (0, 1)),
            ]
        );
    }

    #[test]
    fn direct_circuit_proof_round_trip_and_invalid_input() {
        let circuit = StaticCircuit;
        let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
        let instance: &[&[Fp]] = &[&column];
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let key = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        let other_domain_key =
            Key::from_circuit(4, &circuit, b"other test circuit", profile).unwrap();
        assert_eq!(key.circuit_digest(), other_domain_key.circuit_digest());
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        assert!(!other_domain_key.verify(instance, &proof));
        assert!(key.verify(instance, &proof));
        let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(instance, &decoded));

        let invalid = [Fp::ZERO, Fp::ZERO, Fp::from(4)];
        assert!(!key.verify(&[&invalid], &proof));
        assert!(key.prove_circuit(&circuit, &[&[Fp::from(3)]]).is_err());
        assert!(key
            .prove_circuit_with_binary(&circuit, instance, &[true])
            .is_err());

        let mut builder = crate::plonk::bitz::BinaryCircuitBuilder::new();
        builder.input().unwrap();
        let binary_key = Key::from_circuit_with_binary(
            4,
            &circuit,
            b"test circuit",
            None,
            builder.build(),
            profile,
        )
        .unwrap();
        assert_ne!(key.circuit_digest(), binary_key.circuit_digest());
        assert!(!binary_key.verify(instance, &proof));
        assert!(binary_key.prove_circuit(&circuit, instance).is_err());
        assert!(binary_key
            .prove_circuit_with_binary(&circuit, instance, &[true, false])
            .is_err());
        let mut extra = decoded;
        extra.binary = BinaryProof::read(&mut &[0u8; 64][..], &binary_key.relation.binary);
        assert!(extra.binary.is_some());
        assert!(!key.verify(instance, &extra));
        assert!(Proof::from_bytes(&key, &extra.to_bytes()).is_none());
    }

    #[test]
    fn instance_shape_reduces_widths_and_rejects_invalid_inputs() {
        use crate::plonk::bitz::InstanceValue::{Field, Signed, Unsigned};

        let circuit = PublicIncrementCircuit(Fp::from(3));
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        let unshaped = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        let key = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Unsigned(0), Unsigned(2), Field, Signed(64)]]),
            profile,
        )
        .unwrap();
        let widths = |key: &Key| {
            key.relation
                .slots
                .iter()
                .map(|slot| slot.width)
                .collect::<Vec<_>>()
        };
        assert_eq!(widths(&unshaped), [Fp::NUM_BITS as usize; 2]);
        let mut narrow = widths(&key);
        narrow.sort_unstable();
        assert_eq!(narrow, [2, 3]);
        assert_eq!(key.relation.bits, 5);
        assert!(key.relation.bits < unshaped.relation.bits);
        assert_eq!(key.relation.products.len(), 1);

        let column = [Fp::ZERO, Fp::from(2), -Fp::ONE, -Fp::ONE];
        let instance: &[&[Fp]] = &[&column];
        let proof = key.prove_circuit(&circuit, instance).unwrap();
        assert!(key.verify(instance, &proof));
        let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(instance, &decoded));

        let invalid = [
            [Fp::ONE, column[1], column[2], column[3]],
            [column[0], Fp::from(4), column[2], column[3]],
            [column[0], -Fp::ONE, column[2], column[3]],
            [column[0], column[1], column[2], Fp::from(1u64 << 63)],
        ];
        for column in &invalid {
            let instance: &[&[Fp]] = &[column];
            assert!(!key.accepts_instance(instance));
            assert!(key.prove_circuit(&circuit, instance).is_err());
            assert!(!key.verify(instance, &proof));
        }
        let longer = [column[0], column[1], column[2], column[3], Fp::ZERO];
        assert!(unshaped.accepts_instance(&[&column[..3]]));
        assert!(unshaped.accepts_instance(&[&longer]));
        for instance in [&[&column[..3]][..], &[&longer[..]][..], &[][..]] {
            assert!(!key.accepts_instance(instance));
            assert!(key.prove_circuit(&circuit, instance).is_err());
            assert!(!key.verify(instance, &proof));
        }
    }

    #[test]
    fn instance_shape_dimensions_and_descriptor_are_bound_to_key() {
        use crate::plonk::bitz::InstanceValue::{Field, Signed};

        let circuit = PublicIncrementCircuit(Fp::ONE);
        let profile = OpeningProfile {
            ladder: "beep:6-8",
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        };
        for shape in [
            InstanceShape::new(Vec::<Vec<_>>::new()),
            InstanceShape::new([[Field], [Field]]),
            InstanceShape::new([vec![Field; 17]]),
        ] {
            assert!(
                Key::from_circuit_with_shape(4, &circuit, b"test circuit", shape, profile).is_err()
            );
        }
        let unshaped = Key::from_circuit(4, &circuit, b"test circuit", profile).unwrap();
        let field = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Field, Field]]),
            profile,
        )
        .unwrap();
        let signed = Key::from_circuit_with_shape(
            4,
            &circuit,
            b"test circuit",
            InstanceShape::new([[Field, Signed(64)]]),
            profile,
        )
        .unwrap();
        assert_eq!(field.relation.bits, unshaped.relation.bits);
        assert_eq!(signed.relation.bits, unshaped.relation.bits);
        assert_ne!(field.circuit_digest(), unshaped.circuit_digest());
        assert_ne!(field.circuit_digest(), signed.circuit_digest());
    }

    #[test]
    fn opening_digits_reconstruct_the_pallas_residue() {
        let radix = Fp::from_u128(OPENING_RADIX);
        assert_eq!(digits(radix), [0, 1, 0]);
        assert_eq!(digits(radix.square()), [0, 0, 1]);
        for value in [Fp::ZERO, Fp::ONE, -Fp::ONE, Fp::from_u128(u128::MAX)] {
            let limbs = digits(value);
            assert!(limbs.iter().all(|&limb| limb < OPENING_RADIX));
            let reconstructed = limbs
                .into_iter()
                .rev()
                .fold(Fp::ZERO, |sum, limb| sum * radix + Fp::from_u128(limb));
            assert_eq!(reconstructed, value);
        }
    }
}
