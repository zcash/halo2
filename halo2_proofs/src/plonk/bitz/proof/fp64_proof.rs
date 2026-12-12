//! Masked bit sumcheck over the quadratic extension of the fp64 field.
//! The Pallas gate and lookup reductions feed a digit bridge with private
//! column sums. A shared masked GKR and BEEP opening authenticates the
//! bridge, the prime fingerprints, and the binary hash constraints.

use std::fmt;

use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    bitz::{
        circuit::relation::{Packed, Relation},
        counters::{self, Phase},
        fp64_field::Fq2,
        pcs::{
            fp64_opening::{self, COLUMNS},
            BinaryMasks, Binding, CommittedWitness, Opening, PairedProof, Root,
        },
        BinaryCircuit, InstanceShape, OpeningProfile,
    },
    Circuit, ConstraintSystem,
};

use super::{
    assemble, debug_error, fp64_bit_sumcheck, masked_pallas,
    proof_encoding::{read_stream, take, write_stream},
    stage,
    sumcheck::{arity, check_work, eq_table, grind},
    Key,
};

// This tag is part of the transcript of existing fp64 proofs.
const TRANSCRIPT_TAG: &[u8] = b"Halo2 BitZ masked Akita bridge v1";

/// Key for masked fp64 proofs with prime fingerprints.
pub struct Fp64Key {
    native: Key,
    pallas: masked_pallas::Layout,
    bits: fp64_bit_sumcheck::Layout,
    opening: fp64_opening::Layout,
}

/// Masked fp64 proof, including the shared packed witness opening.
pub struct Fp64Proof {
    root: Root,
    binding: Binding,
    nonce: u64,
    pallas: Vec<u8>,
    bits: fp64_bit_sumcheck::Proof,
    opening: PairedProof,
}

impl fmt::Debug for Fp64Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fp64Key")
            .field("packed_words", &self.packed_words())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Fp64Proof {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Fp64Proof").finish_non_exhaustive()
    }
}

impl Fp64Key {
    /// Compile a compact masked proof with hash-only columns outside the
    /// arithmetic opening. Keep the word additions in the arithmetic prefix
    /// and check hash bindings as bit equalities in the binary opening.
    pub fn from_circuit_with_separated_binary<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let rows = profile
            .row_log
            .and_then(|log| 1usize.checked_shl(log.try_into().ok()?))
            .ok_or("separated binary layout requires an explicit opening row log")?;
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile_binary(&data, instance_shape, binary, true, Some(rows))?;
        let shape = Key::witness_shape(relation.bits, profile)?;
        let pallas = masked_pallas::Layout::new(&relation);
        let (bits, opening) = fp64_bit_sumcheck::Layout::with_opening(&relation, shape, pallas)?;
        let native = Key::from_relation(relation, domain, profile, Some(opening))?;
        Ok(Self {
            native,
            pallas,
            bits,
            opening,
        })
    }

    /// Reuse a compiled circuit and the compact masked BEEP rate and fold
    /// schedule. Reserve fresh committed pads for the small-field bridge.
    pub fn from_hinoki(native: Key) -> Result<Self, &'static str> {
        // EXPERIMENT (sparse lift): an fp64 key does not use the sparse lift.
        let mut native = native.without_sparse_lift();
        let pallas = native
            .masks_pallas_arithmetic()
            .ok_or("fp64 requires masked Pallas gates")?;
        native.chunks = None;
        let (bits, opening) =
            fp64_bit_sumcheck::Layout::with_opening(&native.relation, native.shape, pallas)?;
        native.shape = opening.shape;
        let binary_arity = (native.relation.binary.bits != 0)
            .then(|| arity(native.relation.binary.products.len()));
        let masks = BinaryMasks::new(native.relation.bits, native.shape, true, binary_arity)
            .with_fp64(opening);
        native.beep = native
            .beep
            .with_compact_active_words(native.shape.log_packed_len(), masks.committed_words())
            .ok_or("fp64 requires the compact masked BEEP schedule with room for all pads")?;
        Key::check_final_log(native.requested_final_log, &native.beep)?;
        native.binary_masks = Some(masks);
        Ok(Self {
            native,
            pallas,
            bits,
            opening,
        })
    }

    /// The digest of the compiled relation, which every proof's transcript binds.
    pub fn circuit_digest(&self) -> [u8; 32] {
        self.native.circuit_digest()
    }

    /// Check the shape and encoding of the public inputs for this circuit.
    pub fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        self.native.accepts_instance(instance)
    }

    /// Number of packed words in the masked BEEP commitment domain.
    pub fn packed_words(&self) -> usize {
        self.native.beep.packed_words()
    }

    /// Arithmetic opening columns and the total columns in the commitment grid.
    pub fn opening_columns(&self) -> (usize, usize) {
        (self.opening.active_columns(), self.native.shape.columns())
    }

    /// Synthesize and prove using the masked fp64 path.
    pub fn prove_circuit_with_binary<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<Fp64Proof, String> {
        let key = &self.native;
        stage("fp64 synthesis start");
        let advice = key.circuit_advice(circuit, instance)?;
        stage("fp64 synthesis");
        let (mut witness, values, operands) =
            key.relation.witness_from_advice(instance, inputs, |cell| {
                advice[key
                    .advice_selection
                    .rank(cell)
                    .expect("compiled advice read")]
            })?;
        drop(advice);
        stage("fp64 witness");
        witness.words.resize((1 << key.shape.log_bits()) / 64, 0);
        let padding = self
            .opening
            .pad(&witness)
            .ok_or("could not allocate fp64 bridge pads")?;
        let commitment = CommittedWitness::new(&key.beep, &padding.witness, key.binary_masks)
            .ok_or("could not commit to the masked fp64 witness")?;
        let root = commitment.root();
        let binding = commitment.binding(&key.beep);
        stage("fp64 commit");
        let mut transcript = key.transcript(instance, root, &binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        let nonce = grind(&mut transcript);
        let mut batch = key.batch(instance, &mut transcript);
        let (pallas, bridge) = masked_pallas::prove(
            self.pallas,
            &key.relation,
            &values,
            &mut batch,
            &padding.arithmetic,
            &mut transcript,
        )
        .ok_or("masked Pallas gate and lookup checks failed")?;
        drop(values);
        stage("fp64 Pallas reductions");
        let column_start = self.opening.column_start() / 64;
        let arithmetic_witness = (self.opening.active_columns() < key.shape.columns()).then(|| {
            let mut words = witness.words.clone();
            words[self.opening.active_columns() * key.shape.rows() / 64..].fill(0);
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
        let (rows, columns) = opening_weights(key, &terminal);
        let claim = open_claim(&bits, &terminal, &bridge, &rows, &columns);
        let opening = self
            .opening(root, &binding, context, Some(&operands))
            .prove_fp64(
                self.opening,
                &claim,
                &witness,
                &padding.witness,
                &commitment,
            )
            .ok_or("masked fp64 bridge or packed witness opening failed")?;
        stage("fp64 opening");
        Ok(Fp64Proof {
            root,
            binding,
            nonce,
            pallas,
            bits,
            opening,
        })
    }

    /// Verify all bridge constraints together with the masked witness opening.
    pub fn verify(&self, instance: &[&[Fp]], proof: &Fp64Proof) -> bool {
        counters::start();
        let accepted = self.verify_inner(instance, proof).is_some();
        counters::finish(accepted);
        accepted
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &Fp64Proof) -> Option<()> {
        let key = &self.native;
        key.accepts_instance(instance).then_some(())?;
        let mut transcript = key.transcript(instance, proof.root, &proof.binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        check_work(&mut transcript, proof.nonce)?;
        let mut batch = key.batch(instance, &mut transcript);
        counters::phase(Phase::PallasGates);
        let bridge = masked_pallas::verify(
            self.pallas,
            &key.relation,
            &mut batch,
            &proof.pallas,
            &mut transcript,
        )?;
        counters::phase(Phase::AkitaBits);
        let terminal = self.bits.verify(
            &batch.words,
            key.shape.log_bits(),
            &proof.bits,
            &mut transcript,
        )?;
        counters::phase(Phase::Lift);
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(key, &terminal);
        let claim = open_claim(&proof.bits, &terminal, &bridge, &rows, &columns);
        self.opening(proof.root, &proof.binding, context, None)
            .verify_fp64(self.opening, &claim, &proof.opening)
    }

    fn opening<'a>(
        &'a self,
        root: Root,
        binding: &'a Binding,
        context: [u8; 32],
        operands: Option<&'a [[bool; 2]]>,
    ) -> Opening<'a> {
        let key = &self.native;
        Opening {
            shape: key.shape,
            policy: &key.beep,
            root,
            binding,
            context,
            compact_work: key.relation.compact_opening_work(),
            binary_masks: key.binary_masks,
            binary_circuit: key.masked_circuit(operands, None),
            sparse: None,
            lazy_circuit: None,
            lazy_witness: None,
        }
    }
}

fn opening_weights(
    key: &Key,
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
) -> fp64_opening::Claim<'a> {
    fp64_opening::Claim {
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

impl Fp64Proof {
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
    pub fn from_bytes(key: &Fp64Key, mut bytes: &[u8]) -> Option<Self> {
        let proof = Self {
            root: Root(take(&mut bytes)?),
            binding: Binding {
                mixer_seed: Some(take(&mut bytes)?),
                values: take(&mut bytes)?,
            },
            nonce: u64::from_le_bytes(take(&mut bytes)?),
            pallas: read_stream(&mut bytes)?,
            bits: fp64_bit_sumcheck::Proof::read(&mut bytes, key.native.shape.log_bits())?,
            opening: PairedProof {
                reduction: read_stream(&mut bytes)?,
                opening: read_stream(&mut bytes)?,
            },
        };
        bytes.is_empty().then_some(proof)
    }
}
