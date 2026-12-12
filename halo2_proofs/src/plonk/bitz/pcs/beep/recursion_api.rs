//! EXPERIMENT (first recursion): the fixed shape of a BEEP opening of the
//! clear profile, for a circuit that verifies it.
//!
//! Each number here is a number that `closed::run` computes from the
//! policy. A circuit needs them when it is built.

use super::Policy;

/// The shape of one level of the opening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeepLevelLayout {
    /// Logarithm of the number of field elements in a Merkle leaf. The
    /// level folds this number of variables.
    pub lanes_log: usize,
    /// Logarithm of the number of Merkle leaves.
    pub positions_log: usize,
    /// Number of opened rows.
    pub queries: usize,
    /// Work bits before each fold challenge.
    pub fold_work: usize,
    /// Work bits before each batch challenge.
    pub batch_work: usize,
    /// The number of sample points of each fold of the level.
    pub fold_samples: Vec<usize>,
    /// The number of binding samples of the root of this level. The first
    /// level has the two samples of the witness binding.
    pub binding_samples: usize,
}

/// The shape of a BEEP opening of the clear profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeepLayout {
    /// Logarithm of the number of packed words.
    pub packed_log: usize,
    /// The frame that each transcript absorbs.
    pub frame: Vec<u8>,
    /// Work bits before the query positions.
    pub query_work: usize,
    /// The switch `cap<c>`.
    pub cap_log: Option<usize>,
    /// The switch `noweights`.
    pub no_weights: bool,
    /// The switch `hints`.
    pub hint_openings: bool,
    /// The switch `rtx`.
    pub chained_transcript: bool,
    /// The switch `gkrcoef`.
    pub gkr_coefficients: bool,
    /// EXPERIMENT (first recursion, SHA3): the switch `sha3l`. A Merkle
    /// leaf is SHA3-256 of a tag byte and the row.
    pub sha3_leaves: bool,
    /// The switch `sha3n`. A Merkle node is SHA3-256.
    pub sha3_nodes: bool,
    /// The switch `sha3t`. Each transcript is one Keccak sponge.
    pub sha3_transcript: bool,
    /// The levels, in order.
    pub levels: Vec<BeepLevelLayout>,
    /// Logarithm of the length of the last message.
    pub final_log: usize,
}

impl Policy {
    /// The shape of the opening. `None` when the profile has masks.
    pub(in crate::plonk::bitz) fn recursion_layout(&self) -> Option<BeepLayout> {
        if self.active_words.is_some() || self.compact_mask {
            return None;
        }
        let mut log = self.packed_log;
        let mut levels = Vec::new();
        for (level, geometry) in self.levels().iter().enumerate() {
            let params = self.params(level, log);
            let security = self.security(&params, level);
            let binding_samples = if level == 0 {
                super::BINDING_SAMPLES
            } else {
                security.binding_samples(log)
            };
            let fold_samples = (0..geometry.lanes_log)
                .map(|_| {
                    log -= 1;
                    security.fold_samples(log)
                })
                .collect();
            levels.push(BeepLevelLayout {
                lanes_log: geometry.lanes_log,
                positions_log: security.positions.ilog2() as usize,
                queries: security.queries,
                fold_work: security.fold_work,
                batch_work: security.batch_work,
                fold_samples,
                binding_samples,
            });
        }
        Some(BeepLayout {
            packed_log: self.packed_log,
            frame: self.frame(),
            query_work: self.query_work,
            cap_log: self.prep.cap_log.map(usize::from),
            no_weights: self.prep.no_weights,
            hint_openings: self.prep.hint_openings,
            chained_transcript: self.prep.chained_transcript,
            gkr_coefficients: self.prep.gkr_coefficients,
            sha3_leaves: self.prep.sha3_leaves,
            sha3_nodes: self.prep.sha3_nodes,
            sha3_transcript: self.prep.sha3_transcript,
            levels,
            final_log: log,
        })
    }
}
