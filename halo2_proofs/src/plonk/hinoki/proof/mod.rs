//! Hinoki key generation, proof construction, verification, and encoding.
//! The Pallas gate and lookup reductions feed a digit bridge with private
//! column sums. A shared masked GKR and BEEP opening authenticates the
//! bridge, the prime fingerprints, and the binary hash constraints.

mod proof_encoding;
pub(super) mod reductions;
#[cfg(test)]
mod tests;

use std::fmt;

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    assigned::evaluate_columns_vartime,
    hinoki::{
        circuit::{
            layouter::{collect, witness, SegmentSlots},
            relation::{Packed, Relation, Value},
        },
        fp64_field::Fq2,
        pcs::{
            bitz::{self, COLUMNS},
            BinaryMasks, Binding, CommittedWitness, MaskedCircuit, Opening, PairedProof, Policy,
            Root, Shape,
        },
        transcript::Blake3Transcript,
        InstanceShape,
    },
    Circuit, ConstraintSystem,
};

use self::{
    proof_encoding::{read_stream, take, write_stream},
    reductions::{
        fp64_bit_sumcheck, masked_pallas,
        sumcheck::{arity, check_work, eq_table, grind, sample_eq},
    },
};

// This tag is part of the transcript of existing fp64 proofs.
const TRANSCRIPT_TAG: &[u8] = b"Halo2 BitZ masked Akita bridge v1";

/// Parameters for the witness commitment and its opening.
#[derive(Clone, Copy, Debug)]
pub struct OpeningProfile<'a> {
    /// Compact masked BEEP schedule, such as `beep-mask-pallas-compact:6-8`
    /// for inverse rates 64 and 256. Append `~p-q` to set Johnson slacks
    /// `2^-p` and `2^-q` for the finite list and distinct-query bounds.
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

/// Key for masked fp64 proofs with prime fingerprints.
pub struct HinokiKey {
    relation: Relation,
    /// The segments of the binary circuit, in the order in which the circuit
    /// opens them.
    segments: Vec<SegmentSlots>,
    /// The number of advice cells that the circuit assigns.
    assigned_advice: usize,
    domain: &'static [u8],
    digest: [u8; 32],
    shape: Shape,
    beep: Policy,
    binary_masks: BinaryMasks,
    pallas: masked_pallas::Layout,
    bits: fp64_bit_sumcheck::Layout,
    opening: bitz::Layout,
}

/// Masked fp64 proof, including the shared packed witness opening.
pub struct HinokiProof {
    root: Root,
    binding: Binding,
    nonce: u64,
    pallas: Vec<u8>,
    bits: fp64_bit_sumcheck::Proof,
    opening: PairedProof,
}

impl fmt::Debug for HinokiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HinokiKey")
            .field("packed_words", &self.packed_words())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for HinokiProof {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HinokiProof")
            .finish_non_exhaustive()
    }
}

impl HinokiKey {
    /// Compile a compact masked proof of `circuit`, with the columns that only
    /// the binary circuit reads outside the arithmetic opening.
    ///
    /// The circuit is synthesized without its floor planner: Hinoki gives a
    /// circuit no rows. The binary circuit is the one that the segments of the
    /// circuit build.
    pub fn from_circuit<C: Circuit<Fp>>(
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let rows = profile
            .row_log
            .and_then(|log| 1usize.checked_shl(log.try_into().ok()?))
            .ok_or("separated binary layout requires an explicit opening row log")?;
        Self::compile(circuit, domain, instance_shape, profile, true, Some(rows))
    }

    /// Compile a proof of `circuit`, substituting linear definitions of advice
    /// if `eliminate_linear_advice` is set, and with the binary circuit in
    /// columns of `separate_at` rows of its own if that is given.
    fn compile<C: Circuit<Fp>>(
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let collected = collect(circuit, config).map_err(debug_error)?;
        let segments = collected.segments.clone();
        let assigned_advice = collected.advice_cells;
        let relation = Relation::compile_collected(
            &cs,
            collected,
            instance_shape,
            eliminate_linear_advice,
            separate_at,
        )?;
        Ok(Self {
            segments,
            assigned_advice,
            ..Self::from_relation(relation, domain, profile)?
        })
    }

    fn from_relation(
        relation: Relation,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let shape = Self::witness_shape(relation.bits, profile)?;
        let pallas = masked_pallas::Layout::new(&relation);
        let (bits, opening) = fp64_bit_sumcheck::Layout::with_opening(&relation, shape, pallas)?;
        let shape = opening.shape;
        let binary_arity =
            (relation.binary.bits != 0).then(|| arity(relation.binary.products.len()));
        let binary_masks = BinaryMasks::new(opening, binary_arity);
        let beep = Self::opening_policy(profile, shape, binary_masks.committed_words())?;
        if profile.final_log != 0 && beep.final_log() != profile.final_log {
            return Err("invalid BEEP final message length".into());
        }
        let digest = relation_digest(&relation);
        Ok(Self {
            relation,
            segments: vec![],
            assigned_advice: 0,
            domain,
            digest,
            shape,
            beep,
            binary_masks,
            pallas,
            bits,
            opening,
        })
    }

    fn witness_shape(bits: usize, profile: OpeningProfile<'_>) -> Result<Shape, &'static str> {
        let log = arity(bits).max(20);
        let log_rows = profile
            .row_log
            .unwrap_or_else(|| (log.div_ceil(2).max(16) + 2).min(log - 1));
        let log_columns = log
            .checked_sub(log_rows)
            .ok_or("row log exceeds witness arity")?;
        Shape::new(log_rows, log_columns).ok_or("invalid BitZ witness shape")
    }

    fn opening_policy(
        profile: OpeningProfile<'_>,
        shape: Shape,
        active_words: usize,
    ) -> Result<Policy, String> {
        let rates = profile
            .ladder
            .strip_prefix("beep-mask-pallas-compact:")
            .ok_or("fp64 requires the compact masked BEEP schedule")?;
        let (rates, slack_logs) = match rates.split_once('~') {
            Some((rates, logs)) => {
                let (first, second) = logs.split_once('-').ok_or("expected two Johnson slacks")?;
                (
                    rates,
                    Some([
                        first.parse().map_err(debug_error)?,
                        second.parse().map_err(debug_error)?,
                    ]),
                )
            }
            None => (rates, None),
        };
        let (first, second) = rates
            .split_once('-')
            .map_or((rates, None), |(first, second)| (first, Some(second)));
        let first: usize = first.parse().map_err(debug_error)?;
        let second = match second {
            Some(second) => second.parse().map_err(debug_error)?,
            None => first.checked_add(1).ok_or("invalid BEEP parameters")?,
        };
        Policy::new_compact(
            shape.log_packed_len(),
            [first, second],
            profile.query_grinding,
            profile.recursive_k,
            active_words,
            slack_logs,
        )
        .ok_or_else(|| "invalid BEEP parameters".into())
    }

    /// The digest of the compiled relation, which every proof's transcript binds.
    pub fn circuit_digest(&self) -> [u8; 32] {
        self.digest
    }

    /// Check the shape and encoding of the public inputs for this circuit.
    pub fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        self.relation.accepts_instance(instance)
    }

    /// Number of packed words in the masked BEEP commitment domain.
    pub fn packed_words(&self) -> usize {
        self.beep.packed_words()
    }

    /// Arithmetic opening columns and the total columns in the commitment grid.
    pub fn opening_columns(&self) -> (usize, usize) {
        (self.opening.active_columns(), self.shape.columns())
    }

    /// Synthesize `circuit` and prove it, for a key that
    /// [`Self::from_circuit`] made of the same circuit.
    pub fn prove_circuit<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<HinokiProof, String> {
        stage("fp64 synthesis start");
        if !self.accepts_instance(instance) {
            return Err("wrong instance or advice shape".into());
        }
        let config = C::configure(&mut ConstraintSystem::default());
        let witness = witness(
            circuit,
            config,
            instance,
            &self.relation.binary,
            &self.segments,
        )
        .map_err(|err| err.to_string())?;
        if witness.advice.len() != self.assigned_advice {
            return Err("the circuit is not the circuit of the key".into());
        }
        let [advice] = evaluate_columns_vartime(vec![witness.advice])
            .try_into()
            .expect("one column of advice");
        stage("fp64 synthesis");
        // A cell that the circuit does not assign has a free value.
        self.prove_witness(instance, &witness.inputs, |cell| {
            advice.get(cell).copied().unwrap_or(Fp::ZERO)
        })
    }

    fn prove_witness(
        &self,
        instance: &[&[Fp]],
        inputs: &[bool],
        advice: impl Fn(usize) -> Fp,
    ) -> Result<HinokiProof, String> {
        let (mut witness, values, operands) = self
            .relation
            .witness_from_advice(instance, inputs, advice)?;
        stage("fp64 witness");
        witness.words.resize((1 << self.shape.log_bits()) / 64, 0);
        let padding = self
            .opening
            .pad(&witness)
            .ok_or("could not allocate fp64 bridge pads")?;
        let commitment = CommittedWitness::new(&self.beep, &padding.witness, self.binary_masks)
            .ok_or("could not commit to the masked fp64 witness")?;
        let root = commitment.root();
        let binding = commitment.binding(&self.beep);
        stage("fp64 commit");
        let mut transcript = self.transcript(instance, root, &binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        let nonce = grind(&mut transcript);
        let mut batch = self.batch(instance, &mut transcript);
        let (pallas, bridge) = masked_pallas::prove(
            self.pallas,
            &self.relation,
            &values,
            &mut batch,
            &padding.arithmetic,
            &mut transcript,
        )
        .ok_or("masked Pallas gate and lookup checks failed")?;
        drop(values);
        stage("fp64 Pallas reductions");
        let column_start = self.opening.column_start() / 64;
        let arithmetic_witness =
            (self.opening.active_columns() < self.shape.columns()).then(|| {
                let mut words = witness.words.clone();
                words[self.opening.active_columns() * self.shape.rows() / 64..].fill(0);
                Packed { words }
            });
        let (bits, terminal) = self
            .bits
            .prove(
                &batch.words,
                arithmetic_witness.as_ref().unwrap_or(&witness),
                &padding.witness.words[column_start..column_start + COLUMNS],
                &padding.rounds,
                &mut transcript,
            )
            .ok_or("masked fp64 bit sumcheck failed")?;
        drop(batch);
        drop(arithmetic_witness);
        stage("fp64 bit sumcheck");
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(self, &terminal);
        let claim = open_claim(&bits, &terminal, &bridge, &rows, &columns);
        let opening = self
            .opening(root, &binding, context, Some(&operands))
            .prove(
                self.opening,
                &claim,
                &witness,
                &padding.witness,
                &commitment,
            )
            .ok_or("masked fp64 bridge or packed witness opening failed")?;
        stage("fp64 opening");
        Ok(HinokiProof {
            root,
            binding,
            nonce,
            pallas,
            bits,
            opening,
        })
    }

    /// Verify all bridge constraints together with the masked witness opening.
    pub fn verify(&self, instance: &[&[Fp]], proof: &HinokiProof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &HinokiProof) -> Option<()> {
        self.accepts_instance(instance).then_some(())?;
        let mut transcript = self.transcript(instance, proof.root, &proof.binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        check_work(&mut transcript, proof.nonce)?;
        let mut batch = self.batch(instance, &mut transcript);
        let bridge = masked_pallas::verify(
            self.pallas,
            &self.relation,
            &mut batch,
            &proof.pallas,
            &mut transcript,
        )?;
        let terminal = self.bits.verify(
            &batch.words,
            self.shape.log_bits(),
            &proof.bits,
            &mut transcript,
        )?;
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(self, &terminal);
        let claim = open_claim(&proof.bits, &terminal, &bridge, &rows, &columns);
        self.opening(proof.root, &proof.binding, context, None)
            .verify(self.opening, &claim, &proof.opening)
    }

    fn opening<'a>(
        &'a self,
        root: Root,
        binding: &'a Binding,
        context: [u8; 32],
        operands: Option<&'a [[bool; 2]]>,
    ) -> Opening<'a> {
        Opening {
            shape: self.shape,
            policy: &self.beep,
            root,
            binding,
            context,
            compact_work: self.relation.compact_opening_work(),
            binary_masks: self.binary_masks,
            binary_circuit: self.masked_circuit(operands),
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
        transcript.absorb_slice(b"masked binary reduction v1");
        binding.absorb(&mut transcript);
        transcript
    }

    fn batch(&self, instance: &[&[Fp]], transcript: &mut Blake3Transcript) -> Batch {
        let relation = &self.relation;
        let (equations, coordinate_mix) = sample_eq(transcript, arity(relation.equations.len()));
        let mut words = vec![Fp::ZERO; relation.slots.len()];
        let mut constant = Fp::ZERO;
        for (equation, &weight) in relation.equations.iter().zip(&equations) {
            if equation.constant != Fp::ZERO {
                constant += weight * equation.constant;
            }
            for &(slot, coefficient) in &equation.linear {
                if coefficient == Fp::ONE {
                    words[slot as usize] += weight;
                } else if coefficient == -Fp::ONE {
                    words[slot as usize] -= weight;
                } else {
                    words[slot as usize] += weight * coefficient;
                }
            }
        }
        for product in &relation.bit_products {
            words[product.output as usize] -= equations[product.equation];
        }
        for &(equation, cell) in &relation.public {
            constant -= equations[equation] * relation.public_cell(instance, cell);
        }
        Batch {
            equations,
            coordinate_mix,
            words,
            constant,
        }
    }

    fn masked_circuit<'a>(
        &'a self,
        operands: Option<&'a [[bool; 2]]>,
    ) -> Option<MaskedCircuit<'a>> {
        (self.relation.binary.bits != 0).then_some(MaskedCircuit {
            relation: &self.relation.binary,
            start: self.relation.binary_start,
            separated: self.relation.separated_binary.as_ref(),
            operands,
        })
    }
}

fn opening_weights(
    key: &HinokiKey,
    terminal: &fp64_bit_sumcheck::Terminal,
) -> ([Vec<u128>; 2], Vec<Fq2>) {
    let (row, col) = terminal.point.split_at(key.shape.log_rows());
    let row = eq_table(row);
    let columns = eq_table(col)
        .into_iter()
        .map(|w| w * terminal.weight)
        .collect();
    let rows = [
        row.iter().map(|w| w.coordinates()[0]).collect(),
        row.iter().map(|w| w.coordinates()[1]).collect(),
    ];
    (rows, columns)
}

fn open_claim<'a>(
    bits: &'a fp64_bit_sumcheck::Proof,
    terminal: &'a fp64_bit_sumcheck::Terminal,
    pallas: &'a masked_pallas::Claim,
    rows: &'a [Vec<u128>; 2],
    columns: &'a [Fq2],
) -> bitz::Claim<'a> {
    bitz::Claim {
        rows,
        columns,
        terminal: terminal.value,
        round_weights: &terminal.round_weights,
        bridge_weights: &terminal.bridge_weights,
        announced_columns: &bits.columns,
        pallas_target: pallas.announced,
        pallas_weights: &pallas.weights,
    }
}

impl HinokiProof {
    /// Serialize the masked proof.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.root.0.to_vec();
        bytes.extend_from_slice(&self.binding.mixer_seed.expect("compact BEEP mixer seed"));
        bytes.extend_from_slice(&self.binding.values);
        bytes.extend_from_slice(&self.nonce.to_le_bytes());
        write_stream(&mut bytes, &self.pallas);
        self.bits.write(&mut bytes);
        write_stream(&mut bytes, &self.opening.reduction);
        write_stream(&mut bytes, &self.opening.opening);
        bytes
    }

    /// Decode the proof according to the key's witness geometry.
    pub fn from_bytes(key: &HinokiKey, mut bytes: &[u8]) -> Option<Self> {
        let proof = Self {
            root: Root(take(&mut bytes)?),
            binding: Binding {
                mixer_seed: Some(take(&mut bytes)?),
                values: take(&mut bytes)?,
            },
            nonce: u64::from_le_bytes(take(&mut bytes)?),
            pallas: read_stream(&mut bytes)?,
            bits: fp64_bit_sumcheck::Proof::read(&mut bytes, key.shape.log_bits())?,
            opening: PairedProof {
                reduction: read_stream(&mut bytes)?,
                opening: read_stream(&mut bytes)?,
            },
        };
        bytes.is_empty().then_some(proof)
    }
}

struct Batch {
    equations: Vec<Fp>,
    coordinate_mix: Fp,
    words: Vec<Fp>,
    constant: Fp,
}

pub(super) fn stage(name: &str) {
    if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("benchmark clock")
            .as_nanos();
        eprintln!("full_bitz completed {name} ns={ns}");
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
        relation.instance_rows,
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
        if let Some(placement) = &relation.separated_binary {
            placement.absorb(&mut h);
        }
    }
    if !relation.bit_products.is_empty() {
        h.update(b"batched Pallas bit products v1");
        number(&mut h, relation.bit_products.len());
        for product in &relation.bit_products {
            number(&mut h, product.equation);
            for slot in [product.output, product.left, product.right] {
                h.update(&slot.to_le_bytes());
            }
        }
    }
    if !relation.selections.is_empty() {
        h.update(b"shared Pallas point selection v2");
        number(&mut h, relation.selections.len());
        for selection in &relation.selections {
            selection.absorb(&mut h);
        }
    }
    *h.finalize().as_bytes()
}
