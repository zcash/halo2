//! Experimental masked Akita bit sumcheck for a compiled Hinoki relation.
//! The Pallas gate and lookup reductions feed a digit bridge with private
//! column sums. A shared masked GKR and BEEP opening authenticates the
//! bridge, the Akita fingerprint, and the binary hash constraints.

mod bits;

use std::fmt;

use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    bitz::{
        akita::COLUMNS,
        circuit::relation::{Packed, Relation},
        pcs::{akita, BinaryMasks, Binding, CommittedWitness, Opening, PairedProof, Root},
        BinaryCircuit, InstanceShape, OpeningProfile,
    },
    Circuit, ConstraintSystem,
};

use super::{
    assemble,
    codec::{read_stream, take, write_stream},
    debug_error, masked_pallas, stage,
    sumcheck::{arity, check_work, grind},
    Key,
};

const TRANSCRIPT_TAG: &[u8] = b"Halo2 BitZ masked Akita bridge v1";

/// Experimental key for a masked Akita bit sumcheck and prime fingerprints.
pub struct AkitaKey {
    native: Key,
    pallas: masked_pallas::Layout,
    bits: bits::Layout,
    opening: akita::Layout,
}

/// Experimental Akita proof, including the shared packed witness opening.
pub struct AkitaProof {
    root: Root,
    binding: Binding,
    nonce: u64,
    pallas: Vec<u8>,
    bits: bits::Proof,
    opening: PairedProof,
}

impl fmt::Debug for AkitaKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AkitaKey")
            .field("packed_words", &self.packed_words())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for AkitaProof {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AkitaProof").finish_non_exhaustive()
    }
}

impl AkitaKey {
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
        let relation =
            Relation::compile_binary(&data, instance_shape, binary, true, Some(rows), None)?;
        Self::from_hinoki(Key::from_relation(relation, domain, profile)?).map_err(String::from)
    }

    /// Reuse a compiled circuit and the compact masked BEEP rate and fold
    /// schedule. Reserve fresh committed pads for the small-field bridge.
    pub fn from_hinoki(mut native: Key) -> Result<Self, &'static str> {
        let pallas = native
            .masks_pallas_arithmetic()
            .ok_or("Akita requires masked Pallas gates")?;
        let bits = bits::Layout::new(&native.relation, native.shape.log_bits())
            .ok_or("Akita bridge column bound exceeds the small field")?;
        let active_columns =
            native
                .relation
                .separated_binary
                .as_ref()
                .map_or(native.shape.columns(), |placement| {
                    placement
                        .arithmetic_bits
                        .div_ceil(native.shape.rows())
                        .max(1)
                });
        let opening = akita::Layout::new(
            native.shape,
            native.relation.bits,
            pallas,
            bits.column_bits,
            active_columns,
        )
        .ok_or("Akita bridge pads or product trees do not fit the witness geometry")?;
        let binary_arity = (native.relation.binary.bits != 0)
            .then(|| arity(native.relation.binary.products.len()));
        let masks = BinaryMasks::new(native.relation.bits, native.shape, true, binary_arity)
            .with_akita(opening);
        native.beep = native
            .beep
            .with_compact_active_words(native.shape.log_packed_len(), masks.committed_words())
            .ok_or("Akita requires the compact masked BEEP schedule with room for all pads")?;
        native.binary_masks = Some(masks);
        Ok(Self {
            native,
            pallas,
            bits,
            opening,
        })
    }

    /// Number of packed words in the masked BEEP commitment domain.
    pub fn packed_words(&self) -> usize {
        self.native.beep.packed_words()
    }

    /// Arithmetic opening columns and the total columns in the commitment grid.
    pub fn opening_columns(&self) -> (usize, usize) {
        (self.opening.active_columns(), self.native.shape.columns())
    }

    /// Synthesize and prove using the masked Akita path.
    pub fn prove_circuit_with_binary<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<AkitaProof, String> {
        let key = &self.native;
        let advice = key.circuit_advice(circuit, instance)?;
        let (mut witness, values, operands) =
            key.relation.witness_from_advice(instance, inputs, |cell| {
                advice[key
                    .advice_selection
                    .rank(cell)
                    .expect("compiled advice read")]
            })?;
        drop(advice);
        stage("Akita witness");
        witness.words.resize((1 << key.shape.log_bits()) / 64, 0);
        let padding = self
            .opening
            .pad(&witness)
            .ok_or("could not allocate Akita bridge pads")?;
        let commitment = CommittedWitness::new(&key.beep, &padding.witness, key.binary_masks)
            .ok_or("could not commit to the masked Akita witness")?;
        let root = commitment.root();
        let binding = commitment.binding(&key.beep);
        stage("Akita commit");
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
        stage("Akita Pallas reductions");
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
            .ok_or("masked Akita bit sumcheck failed")?;
        drop(batch);
        drop(arithmetic_witness);
        stage("Akita bit sumcheck");
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(key, &terminal);
        let claim = open_claim(&bits, &terminal, &bridge, &rows, &columns);
        let opening = self
            .opening(root, &binding, context, Some(&operands))
            .prove_akita(
                self.opening,
                &claim,
                &witness,
                &padding.witness,
                &commitment,
            )
            .ok_or("masked Akita bridge or packed witness opening failed")?;
        stage("Akita opening");
        Ok(AkitaProof {
            root,
            binding,
            nonce,
            pallas,
            bits,
            opening,
        })
    }

    /// Verify all bridge constraints together with the masked witness opening.
    pub fn verify(&self, instance: &[&[Fp]], proof: &AkitaProof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &AkitaProof) -> Option<()> {
        let key = &self.native;
        key.accepts_instance(instance).then_some(())?;
        let mut transcript = key.transcript(instance, proof.root, &proof.binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        check_work(&mut transcript, proof.nonce)?;
        let mut batch = key.batch(instance, &mut transcript);
        let bridge = masked_pallas::verify(
            self.pallas,
            &key.relation,
            &mut batch,
            &proof.pallas,
            &mut transcript,
        )?;
        let terminal = self.bits.verify(
            &batch.words,
            key.shape.log_bits(),
            &proof.bits,
            &mut transcript,
        )?;
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(key, &terminal);
        let claim = open_claim(&proof.bits, &terminal, &bridge, &rows, &columns);
        self.opening(proof.root, &proof.binding, context, None)
            .verify_akita(self.opening, &claim, &proof.opening)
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
            compact_work: !key.relation.lookups.is_empty(),
            binary_masks: key.binary_masks,
            binary_circuit: key.masked_circuit(operands),
        }
    }
}

use crate::plonk::bitz::akita::field::Fq2;

fn opening_weights(key: &Key, terminal: &bits::Terminal) -> ([Vec<u128>; 2], Vec<Fq2>) {
    let (row, col) = terminal.point.split_at(key.shape.log_rows());
    let row = bits::eq_table(row);
    let columns = bits::eq_table(col)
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
    bits: &'a bits::Proof,
    terminal: &'a bits::Terminal,
    pallas: &'a masked_pallas::Claim,
    rows: &'a [Vec<u128>; 2],
    columns: &'a [Fq2],
) -> akita::Claim<'a> {
    akita::Claim {
        rows,
        columns,
        terminal: terminal.value,
        round_weights: &terminal.round_weights,
        bridge_weights: &terminal.bridge_weights,
        announced_columns: &bits.columns,
        bridge: akita::Bridge::Pallas {
            target: pallas.announced,
            weights: &pallas.weights,
        },
    }
}

impl AkitaProof {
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
    pub fn from_bytes(key: &AkitaKey, mut bytes: &[u8]) -> Option<Self> {
        let proof = Self {
            root: Root(take(&mut bytes)?),
            binding: Binding {
                mixer_seed: Some(take(&mut bytes)?),
                values: take(&mut bytes)?,
            },
            nonce: u64::from_le_bytes(take(&mut bytes)?),
            pallas: read_stream(&mut bytes)?,
            bits: bits::Proof::read(&mut bytes, key.native.shape.log_bits())?,
            opening: PairedProof {
                reduction: read_stream(&mut bytes)?,
                opening: read_stream(&mut bytes)?,
            },
        };
        bytes.is_empty().then_some(proof)
    }
}
