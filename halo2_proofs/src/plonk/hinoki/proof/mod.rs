//! Hinoki key generation, proof construction, verification, and encoding.
//! The Pallas gate and lookup reductions feed a digit bridge with private
//! column sums. A shared masked GKR and BEEP opening authenticates the
//! bridge, the prime fingerprints, and the binary hash constraints.

mod keygen;
#[cfg(feature = "unstable-hinoki-fingerprint")]
pub(in crate::plonk::hinoki) use keygen::CIRCUIT_DIGEST_CONTEXT;
mod proof_encoding;
mod prover;
pub(super) mod reductions;
#[cfg(test)]
mod tests;
mod verifier;

use std::fmt;

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    hinoki::{
        circuit::relation::Relation,
        fp64_field::Fq2,
        pcs::{
            bitz, BinaryMasks, Binding, MaskedCircuit, Opening, PairedProof, Policy, Root, Shape,
        },
        transcript::Blake3Transcript,
    },
    prover::witness::AdviceSelection,
};

use self::reductions::{
    fp64_bit_sumcheck, masked_pallas,
    sumcheck::{arity, eq_table, sample_eq},
};

// This tag is part of the transcript of existing fp64 proofs.
const TRANSCRIPT_TAG: &[u8] = b"Halo2 BitZ masked Akita bridge v1";

/// The BLAKE3 key derivation context of the key digest.
pub(in crate::plonk::hinoki) const KEY_DIGEST_CONTEXT: &str = "zcash/halo2-hinoki/key/v1";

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
    advice_selection: AdviceSelection,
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
    /// The digest of the compiled relation, which every proof's transcript binds.
    /// It covers neither the domain nor the opening parameters, so it does not
    /// fix the security level. Use [`Self::key_digest`] to pin a verifier.
    pub fn circuit_digest(&self) -> [u8; 32] {
        self.digest
    }

    /// A digest of everything verification takes from this key: the domain,
    /// the compiled relation, the witness grid, and the opening parameters.
    pub fn key_digest(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new_derive_key(KEY_DIGEST_CONTEXT);
        self.key_input(&mut h);
        *h.finalize().as_bytes()
    }

    /// Write what the circuit digest hashes: the compiled circuit.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    pub(in crate::plonk::hinoki) fn circuit_input(&self, h: &mut impl super::DigestInput) {
        keygen::relation_input(&self.relation, h);
    }

    /// Write what the key digest hashes.
    pub(in crate::plonk::hinoki) fn key_input(&self, h: &mut impl super::DigestInput) {
        h.update(&(self.domain.len() as u64).to_le_bytes());
        h.update(self.domain);
        h.update(&self.digest);
        h.update(&[self.shape.log_rows() as u8, self.shape.log_bits() as u8]);
        h.update(&self.beep.frame());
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

    /// What verification takes from this key, as a fixture records it.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    #[cfg_attr(docsrs, doc(cfg(feature = "unstable-hinoki-fingerprint")))]
    pub fn capture_key(&self) -> crate::plonk::hinoki::fingerprint::KeyCapture {
        crate::plonk::hinoki::fingerprint::KeyCapture {
            domain: self.domain.to_vec(),
            circuit_digest: self.digest,
            key_digest: self.key_digest(),
            log_rows: self.shape.log_rows(),
            log_bits: self.shape.log_bits(),
            beep_frame: self.beep.frame(),
            packed_words: self.beep.packed_words(),
            data_words: self.beep.data_words(),
            compact_work: self.relation.compact_opening_work(),
        }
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
            let value = relation.coefficient(equation.constant);
            if value != Fp::ZERO {
                constant += weight * value;
            }
            for (slot, coefficient) in relation.terms(&equation.linear) {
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

struct Batch {
    equations: Vec<Fp>,
    coordinate_mix: Fp,
    words: Vec<Fp>,
    constant: Fp,
}
