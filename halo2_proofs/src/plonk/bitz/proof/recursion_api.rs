//! EXPERIMENT (recursion): public access to the sumcheck parts of the
//! native verifier, for the gadget tests.

use super::sumcheck::{check_work, grind, prove_round, replay, Round};
use crate::plonk::bitz::{binary_field::F128, recursion_api::NativeTranscript};

/// Find and absorb the nonce of a challenge of the circuit transcript.
pub fn circuit_grind(transcript: &mut NativeTranscript) -> u64 {
    grind(&mut transcript.0)
}

/// Check and absorb the nonce of a challenge of the circuit transcript.
pub fn circuit_check_work(transcript: &mut NativeTranscript, nonce: u64) -> bool {
    check_work(&mut transcript.0, nonce).is_some()
}

/// The prover side of one round with the coefficients `[c0, c2]`.
/// Return the nonce and the challenge.
pub fn quadratic_round(coefficients: [u128; 2], transcript: &mut NativeTranscript) -> (u64, u128) {
    let (round, at) = prove_round(coefficients.map(F128::from_bits), &mut transcript.0);
    (round.nonce, at.bits())
}

/// The verifier side of a sumcheck with rounds `([c0, c2], nonce)`.
/// Return the last claim and the point.
pub fn replay_quadratic(
    rounds: &[([u128; 2], u64)],
    claim: u128,
    transcript: &mut NativeTranscript,
) -> Option<(u128, Vec<u128>)> {
    let rounds: Vec<_> = rounds
        .iter()
        .map(|&(coefficients, nonce)| Round {
            coefficients: coefficients.map(F128::from_bits),
            nonce,
        })
        .collect();
    let (claim, point) = replay(
        &rounds,
        rounds.len(),
        F128::from_bits(claim),
        &mut transcript.0,
    )?;
    Some((claim.bits(), point.into_iter().map(F128::bits).collect()))
}

/// EXPERIMENT (exponent rows): the point of the exponent rows of a claim.
pub use super::deferred::exp_values::ExpClaimValues;
/// EXPERIMENT (Keccak claims): the Keccak point of a claim.
pub use super::deferred::keccak_values::{KeccakClaimValues, KeccakLayerValues};
pub use super::deferred::recursion_api::{
    ClaimValues, FoldedClaimValues, FoldedKeccakValues, GateClaimValues, PallasClaimValues,
};
/// EXPERIMENT (row claims): the row point of a claim.
pub use super::deferred::row_values::RowClaimValues;
/// EXPERIMENT (Keccak claims): the Keccak GKR alone, for a circuit test.
pub use super::keccak::recursion_api::{keccak_gkr_core, keccak_gkr_prove, KeccakCore};
use super::Key;
pub use crate::plonk::bitz::pcs::recursion_api::{BeepLayout, SparseLiftLayout};

/// EXPERIMENT (first recursion): the fixed numbers of a key that a circuit
/// needs to verify a proof of the key. The clear profile only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyLayout {
    /// The domain bytes of the key. The circuit transcript absorbs them first.
    pub domain: Vec<u8>,
    /// The digest of the relation.
    pub digest: [u8; 32],
    /// Logarithm of the rows of the opening grid.
    pub rows_log: usize,
    /// Logarithm of the columns of the opening grid.
    pub columns_log: usize,
    /// The sparse lift, when the key has one.
    pub sparse: Option<SparseLiftLayout>,
    /// The BEEP opening.
    pub beep: BeepLayout,
    /// The opening exchange uses 16-bit nonces (a key with lookups).
    pub compact_work: bool,
    /// The verifier has a core and a settle step (switch `defer`).
    pub defers: bool,
    /// The core takes the Pallas matrix values from the proof (`deferp`).
    pub defers_pallas: bool,
    /// Number of instance columns.
    pub instance_columns: usize,
    /// Number of equations of the Pallas relation.
    pub equations: usize,
    /// Number of product terms of the Pallas relation.
    pub products: usize,
    /// The product sumcheck has the factored form.
    pub factored: bool,
    /// Number of lookups.
    pub lookups: usize,
    /// The public cells: the equation, the instance column and the row.
    pub public: Vec<(usize, usize, usize)>,
    /// Number of variables of the Pallas bit sumcheck.
    pub bit_log: usize,
    /// The key has an ordinary binary gate proof.
    pub binary: bool,
    /// Number of bit gates.
    pub gates: usize,
    /// Number of bit gates with a product.
    pub gate_products: usize,
    /// The proof holds a product-row sumcheck.
    pub gf_rows: bool,
    /// EXPERIMENT (second level): number of product rows over GF(2^128).
    /// The product-row sumcheck has `arity` of it rounds.
    pub gf_row_count: usize,
    /// EXPERIMENT (SHA3 line): number of Keccak permutations. A key with
    /// permutations has a Keccak proof after the product-row sumcheck.
    pub keccak_count: usize,
    /// EXPERIMENT (exponent rows): number of exponent rows over
    /// GF(2^128). When it is not zero, the proof holds their GKR after the
    /// product-row sumcheck.
    pub gf_exp_count: usize,
}

impl Key {
    /// EXPERIMENT (prover memory): the sizes of the binary circuit of
    /// this key. A prover that builds the circuit again with a builder
    /// that stores no circuit (`BinaryCircuitBuilder::slots_only`) compares
    /// the counts of its build with these counts.
    pub fn binary_counts(&self) -> crate::plonk::bitz::CircuitCounts {
        self.relation.binary.counts()
    }

    /// The numbers that a verifier circuit needs. `None` for a masked profile.
    pub fn recursion_layout(&self) -> Option<KeyLayout> {
        if self.binary_masks.is_some() {
            return None;
        }
        let relation = &self.relation;
        Some(KeyLayout {
            domain: self.domain.to_vec(),
            digest: self.digest,
            rows_log: self.shape.log_rows(),
            columns_log: self.shape.log_bits() - self.shape.log_rows(),
            sparse: self.sparse.as_ref().map(|lift| lift.recursion_layout()),
            beep: self.beep.beep_layout()?,
            compact_work: !relation.lookups.is_empty(),
            defers: self.defers(),
            defers_pallas: self.defers_pallas(),
            instance_columns: relation.instance_columns,
            equations: relation.equations.len(),
            products: relation.products.len(),
            factored: self.factored.is_some(),
            lookups: relation.lookups.len(),
            public: relation
                .public
                .iter()
                .map(|&(equation, cell)| {
                    let index = cell as usize - relation.advice_len;
                    (equation, index / relation.rows, index % relation.rows)
                })
                .collect(),
            bit_log: self.bit_log(),
            binary: self.ordinary_binary_proof(),
            gates: relation.binary.gates.len(),
            gate_products: relation.binary.products.len(),
            gf_rows: self.has_gf_rows(),
            gf_row_count: relation.binary.gf_rows.rows.len(),
            keccak_count: relation.binary.keccak.len(),
            gf_exp_count: relation.binary.gf_exps.rows.len(),
        })
    }
}
