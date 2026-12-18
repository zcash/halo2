//! EXPERIMENT (recursion): public access to the opening parts of the
//! native verifier, for the gadget tests.

use super::{
    beep::Policy,
    commitment::{self, NovelBasis},
    Exchange, Wire, F,
};
use crate::plonk::bitz::recursion_api::NativeTranscript;

/// The message exchange of the opening: sent field elements and challenges
/// with their work.
pub struct NativeExchange<'a>(Exchange<'a>);

impl std::fmt::Debug for NativeExchange<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeExchange")
    }
}

impl<'a> NativeExchange<'a> {
    /// The prover side. It collects the proof bytes.
    pub fn prover(transcript: NativeTranscript, compact_work: bool) -> Self {
        Self(Exchange {
            transcript: transcript.0,
            wire: Wire::new(),
            compact_work,
            // The gadgets follow the round format of the default profile.
            gkr_coefficients: false,
            silent_work: false,
        })
    }

    /// The verifier side. It reads the proof bytes.
    pub fn verifier(transcript: NativeTranscript, proof: &'a [u8], compact_work: bool) -> Self {
        Self(Exchange {
            transcript: transcript.0,
            wire: Wire::Verify(proof),
            compact_work,
            // The gadgets follow the round format of the default profile.
            gkr_coefficients: false,
            silent_work: false,
        })
    }

    /// Send (prover) or read (verifier) one field element and absorb it.
    pub fn field(&mut self, value: Option<u128>) -> Option<u128> {
        self.0
            .field(|| F::from_bits(value.expect("the prover gives the value")))
            .map(F::bits)
    }

    /// A block of challenges, after its work nonce.
    pub fn challenge(&mut self, coordinates: usize) -> Option<Vec<u128>> {
        Some(
            self.0
                .challenge(coordinates)?
                .into_iter()
                .map(F::bits)
                .collect(),
        )
    }

    /// One challenge, after its work nonce.
    pub fn scalar(&mut self) -> Option<u128> {
        self.0.scalar().map(F::bits)
    }

    /// The proof bytes of the prover side.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0.into_bytes()
    }
}

/// The Merkle leaf hash of an opened row of a commitment without salt.
pub fn merkle_leaf(row: &[u128]) -> [u8; 32] {
    let row: Vec<_> = row.iter().copied().map(F::from_bits).collect();
    commitment::hash_leaf(&row)
}

/// The Merkle leaf hash of an opened row with its salt.
pub fn merkle_salted_leaf(row: &[u128], salt: &[u8; 32]) -> [u8; 32] {
    let row: Vec<_> = row.iter().copied().map(F::from_bits).collect();
    commitment::hash_salted_leaf(&row, salt)
}

/// The Merkle multiproof check of the verifier.
pub fn merkle_verify(
    root: [u8; 32],
    leaves: usize,
    positions: &[usize],
    hashes: &[[u8; 32]],
    siblings: &[[u8; 32]],
) -> bool {
    commitment::verify(root, leaves, positions, hashes, siblings)
}

/// EXPERIMENT (recursion transcript): the Merkle check of the verifier for
/// a proof with a fixed shape: one full path below the cap for each position.
pub fn merkle_verify_paths(
    root: [u8; 32],
    leaves: usize,
    cap: &[[u8; 32]],
    positions: &[usize],
    hashes: &[[u8; 32]],
    siblings: &[[u8; 32]],
) -> bool {
    commitment::verify_paths(root, leaves, cap, positions, hashes, siblings)
}

/// EXPERIMENT (first recursion, SHA3): the Merkle leaf hash of an opened
/// row without salt. With `sha3` it is the leaf hash of the switch `sha3l`.
pub fn merkle_leaf_with(sha3: bool, row: &[u128]) -> [u8; 32] {
    let row: Vec<_> = row.iter().copied().map(F::from_bits).collect();
    commitment::TreeHashes {
        sha3_leaves: sha3,
        sha3_nodes: false,
    }
    .leaf(&row)
}

/// EXPERIMENT (first recursion, SHA3): `merkle_verify_paths` with the node
/// hash of the switch `sha3n` when `sha3` is set.
pub fn merkle_verify_paths_with(
    sha3: bool,
    root: [u8; 32],
    leaves: usize,
    cap: &[[u8; 32]],
    positions: &[usize],
    hashes: &[[u8; 32]],
    siblings: &[[u8; 32]],
) -> bool {
    commitment::TreeHashes {
        sha3_leaves: false,
        sha3_nodes: sha3,
    }
    .verify_paths(root, leaves, cap, positions, hashes, siblings)
}

/// The values of the `1 << log` basis polynomials of the code at a point.
pub fn novel_basis_at(log: usize, point: u128) -> Vec<u128> {
    NovelBasis::new(log)
        .at(log, F::from_bits(point))
        .into_iter()
        .map(F::bits)
        .collect()
}

/// The first code of a BEEP opening without masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeepInitialCode {
    /// Logarithm of the number of committed field elements.
    pub message_log: usize,
    /// Logarithm of the number of field elements in a Merkle leaf.
    pub lanes_log: usize,
    /// Logarithm of the inverse rate.
    pub log_inv_rate: usize,
    /// Number of Merkle leaves.
    pub positions: usize,
    /// Logarithm of the length of the final message.
    pub final_log: usize,
}

/// The first code that the policy selects for `1 << packed_log` elements.
pub fn beep_initial_code(
    packed_log: usize,
    inverse_rate_logs: [usize; 2],
    query_work: usize,
    second_fold_log: usize,
) -> Option<BeepInitialCode> {
    let policy = Policy::new(
        packed_log,
        inverse_rate_logs,
        query_work,
        second_fold_log,
        None,
    )?;
    let code = policy.initial_params();
    Some(BeepInitialCode {
        message_log: code.message_log,
        lanes_log: code.lanes_log,
        log_inv_rate: code.log_inv_rate,
        positions: code.positions(),
        final_log: policy.final_log(),
    })
}

pub use super::beep::recursion_api::{BeepLayout, BeepLevelLayout};

/// EXPERIMENT (first recursion): the sparse lift of a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparseLiftLayout {
    /// Logarithm of the number of rows of the lift grid: the bits of a block.
    pub rows_log: usize,
    /// Logarithm of the number of columns of the lift grid.
    pub columns_log: usize,
    /// The live block numbers on the opening grid, in increasing order.
    pub blocks: Vec<u32>,
    /// The digest of the block list. The transcripts absorb it.
    pub frame: [u8; 32],
}

impl super::SparseLift {
    pub(in crate::plonk::bitz) fn recursion_layout(&self) -> SparseLiftLayout {
        SparseLiftLayout {
            rows_log: self.shape.rows_log,
            columns_log: self.shape.columns_log,
            blocks: self.blocks.clone(),
            frame: self.frame,
        }
    }
}

impl Policy {
    pub(in crate::plonk::bitz) fn beep_layout(&self) -> Option<BeepLayout> {
        self.recursion_layout()
    }
}
