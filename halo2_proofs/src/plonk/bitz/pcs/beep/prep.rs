//! EXPERIMENT (verifier prep): switches that a recursive verifier needs.
//!
//! The ladder of a profile takes the switches as a suffix. An example is
//! `beep:6-8+noweights`. The frame of the policy binds the switches into
//! each transcript. Without a suffix, the environment variable
//! `HALO2_BITZ_PREP` gives the switches, in the same form without the first
//! `+`. The variable is for tests and measurements.

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::plonk::bitz) struct Prep {
    /// A1 (`noweights`): the BEEP transcript does not absorb the weight vector.
    pub(super) no_weights: bool,
    /// A2 (`gkrcoef`): a GKR round sends the linear and the quadratic
    /// coefficient. The verifier then needs no inverse.
    pub(super) gkr_coefficients: bool,
    /// A3 (`cap<c>`): the proof has a fixed shape. Each query has a full
    /// Merkle path below a cap of `2^c` nodes. The proof holds the cap one
    /// time for each tree. A query position can occur more than one time.
    pub(super) cap_log: Option<u8>,
    /// A6 (`third=<f>/<r>`): BEEP has a third level. It folds `f` variables
    /// under a code of rate `2^-r`. The message can then have `2^20` words.
    pub(super) third: Option<(u8, u8)>,
    /// EXPERIMENT (recursion transcript, `rtx`): each transcript has a
    /// chained state of 32 bytes. A work check is a part of the step that
    /// absorbs the message. The ring switch transcript absorbs a digest of
    /// the product reduction in place of its bytes.
    pub(super) chained_transcript: bool,
    /// EXPERIMENT (recursion transcript, `hints`): the BEEP transcript does
    /// not absorb the opened rows, the salts, the caps and the Merkle paths.
    /// An absorbed root binds them.
    pub(super) hint_openings: bool,
    /// EXPERIMENT (deferred claims, `defer`): the verifier has a core and a
    /// settle step. The proof holds the claimed values of the public matrix.
    pub(super) defer: bool,
    /// EXPERIMENT (deferred claims, `deferp`): the core also takes the
    /// values of the Pallas matrix work from the proof. It needs `defer`.
    pub(super) defer_pallas: bool,
    /// EXPERIMENT (deferred claims, `lift<b>`): the lift uses blocks of
    /// `2^b` bits. Its grid is then independent of the opening grid.
    pub(super) lift_rows: Option<u8>,
    /// EXPERIMENT (hash roles, `sha3l`): a Merkle leaf is SHA3-256 of a tag
    /// byte and the row. BLAKE3 is the default of each role.
    pub(super) sha3_leaves: bool,
    /// EXPERIMENT (hash roles, `sha3n`): a Merkle node is SHA3-256.
    pub(super) sha3_nodes: bool,
    /// EXPERIMENT (hash roles, `sha3t`): each transcript is one Keccak
    /// sponge. It has the step format of `rtx`. The switch `sha3` selects
    /// SHA3 for the three roles.
    pub(super) sha3_transcript: bool,
}

/// A failure to read the switches of a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::plonk::bitz) enum PrepError {
    /// The text names a switch that does not exist.
    UnknownSwitch(String),
    /// The value of a switch is not a number in its range.
    InvalidValue(String),
    /// The ladder form `~p-q` (explicit Johnson slacks, a query count for
    /// distinct positions) is used with a switch that it excludes.
    DistinctQueryBound(&'static str),
}

impl fmt::Display for PrepError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSwitch(name) => write!(formatter, "unknown BEEP switch `{name}`"),
            Self::InvalidValue(switch) => {
                write!(formatter, "invalid value in BEEP switch `{switch}`")
            }
            Self::DistinctQueryBound(switch) => write!(
                formatter,
                "the ladder form `~p-q` excludes the BEEP switch `{switch}`"
            ),
        }
    }
}

impl Prep {
    const VARIABLE: &'static str = "HALO2_BITZ_PREP";
    /// The largest cap is `2^10` nodes.
    const MAX_CAP_LOG: u8 = 10;

    /// Split `ladder` at the first `+`. Return the ladder and its switches.
    /// A ladder without a suffix takes the switches of the variable.
    pub(in crate::plonk::bitz) fn for_ladder(ladder: &str) -> Result<(&str, Self), PrepError> {
        match ladder.split_once('+') {
            Some((ladder, switches)) => Ok((ladder, Self::parse(switches)?)),
            None => Ok((ladder, Self::from_env()?)),
        }
    }

    pub(super) fn from_env() -> Result<Self, PrepError> {
        match std::env::var(Self::VARIABLE) {
            Ok(text) => Self::parse(&text),
            Err(_) => Ok(Self::default()),
        }
    }

    fn parse(text: &str) -> Result<Self, PrepError> {
        let mut prep = Self::default();
        for switch in text.split('+').filter(|switch| !switch.is_empty()) {
            let invalid = || PrepError::InvalidValue(switch.into());
            match switch {
                "noweights" => prep.no_weights = true,
                "gkrcoef" => prep.gkr_coefficients = true,
                "rtx" => prep.chained_transcript = true,
                "hints" => prep.hint_openings = true,
                "defer" => prep.defer = true,
                "deferp" => prep.defer_pallas = true,
                "sha3l" => prep.sha3_leaves = true,
                "sha3n" => prep.sha3_nodes = true,
                "sha3t" => prep.sha3_transcript = true,
                "sha3" => {
                    (prep.sha3_leaves, prep.sha3_nodes, prep.sha3_transcript) = (true, true, true);
                }
                _ => {
                    if let Some(level) = switch.strip_prefix("third=") {
                        let (fold, rate) = level.split_once('/').ok_or_else(invalid)?;
                        let fold = fold.parse().map_err(|_| invalid())?;
                        let rate = rate.parse().map_err(|_| invalid())?;
                        prep.third = Some((fold, rate));
                    } else if let Some(rows) = switch.strip_prefix("lift") {
                        let rows: u8 = rows.parse().map_err(|_| invalid())?;
                        if !(7..=27).contains(&rows) {
                            return Err(invalid());
                        }
                        prep.lift_rows = Some(rows);
                    } else if let Some(cap_log) = switch.strip_prefix("cap") {
                        let cap_log: u8 = cap_log.parse().map_err(|_| invalid())?;
                        if cap_log > Self::MAX_CAP_LOG {
                            return Err(invalid());
                        }
                        prep.cap_log = Some(cap_log);
                    } else {
                        return Err(PrepError::UnknownSwitch(switch.into()));
                    }
                }
            }
        }
        Ok(prep)
    }

    /// EXPERIMENT (hash roles): the format of each transcript.
    pub(in crate::plonk::bitz) fn transcript_kind(self) -> crate::plonk::bitz::transcript::Kind {
        use crate::plonk::bitz::transcript::Kind;
        if self.sha3_transcript {
            Kind::Sponge
        } else if self.chained_transcript {
            Kind::Chained
        } else {
            Kind::Running
        }
    }

    /// EXPERIMENT (hash roles): the hashes of the Merkle trees.
    pub(in crate::plonk::bitz) fn tree_hashes(
        self,
    ) -> crate::plonk::bitz::pcs::commitment::TreeHashes {
        crate::plonk::bitz::pcs::commitment::TreeHashes {
            sha3_leaves: self.sha3_leaves,
            sha3_nodes: self.sha3_nodes,
        }
    }

    /// The ladder form `~p-q` counts the queries with the bound for
    /// distinct positions, and it has one slack for each of two levels.
    /// `cap` draws positions with repeats. `third` adds a level. Return the
    /// name of the first switch that excludes the form.
    pub(in crate::plonk::bitz) fn check_distinct_query_bound(self) -> Result<(), PrepError> {
        if self.cap_log.is_some() {
            return Err(PrepError::DistinctQueryBound("cap"));
        }
        if self.third.is_some() {
            return Err(PrepError::DistinctQueryBound("third"));
        }
        Ok(())
    }

    pub(super) fn allows_distinct_query_bound(self) -> bool {
        self.check_distinct_query_bound().is_ok()
    }

    /// Add the switches to the frame of the policy. Add nothing when each
    /// switch is off.
    pub(super) fn extend_frame(self, frame: &mut Vec<u8>) {
        if self != Self::default() {
            frame.extend_from_slice(b"+prep v1");
            frame.push(
                u8::from(self.no_weights)
                    | (u8::from(self.gkr_coefficients) << 1)
                    | (u8::from(self.chained_transcript) << 2)
                    | (u8::from(self.hint_openings) << 3)
                    | (u8::from(self.defer) << 4)
                    | (u8::from(self.defer_pallas) << 5),
            );
            frame.push(self.cap_log.map_or(0, |cap_log| cap_log + 1));
            let (fold, rate) = self.third.unwrap_or((0, 0));
            frame.extend([fold, rate]);
            // The frame of the other switches does not change.
            if let Some(rows) = self.lift_rows {
                frame.extend([b'l', rows]);
            }
            // EXPERIMENT (hash roles): the hash of each role, in the same
            // way: the frame of the other switches does not change.
            let hashes = u8::from(self.sha3_leaves)
                | (u8::from(self.sha3_nodes) << 1)
                | (u8::from(self.sha3_transcript) << 2);
            if hashes != 0 {
                frame.extend([b'h', hashes]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_switches_of_a_ladder() {
        let (ladder, prep) = Prep::for_ladder("beep:6-8+noweights").unwrap();
        assert_eq!(ladder, "beep:6-8");
        assert!(prep.no_weights && !prep.gkr_coefficients);
        let (_, both) = Prep::for_ladder("beep:6-8+noweights+gkrcoef").unwrap();
        assert!(both.no_weights && both.gkr_coefficients);
        assert_eq!(Prep::for_ladder("beep:6+cap5").unwrap().1.cap_log, Some(5));
        assert!(Prep::for_ladder("beep:6+defer").unwrap().1.defer);
        let (_, more) = Prep::for_ladder("beep:6+defer+deferp+lift11").unwrap();
        assert!(more.defer_pallas);
        assert_eq!(more.lift_rows, Some(11));
        assert_eq!(
            Prep::for_ladder("beep:6+third=3/8").unwrap().1.third,
            Some((3, 8))
        );
        assert_eq!(
            Prep::for_ladder("beep:6+third=3"),
            Err(PrepError::InvalidValue("third=3".into()))
        );
        assert_eq!(
            Prep::for_ladder("beep:6+cap11"),
            Err(PrepError::InvalidValue("cap11".into()))
        );
        assert_eq!(
            Prep::for_ladder("beep:6+other"),
            Err(PrepError::UnknownSwitch("other".into()))
        );
        let (_, recursion) = Prep::for_ladder("beep:6-8+rtx+hints").unwrap();
        assert!(recursion.chained_transcript && recursion.hint_openings);
        let (_, chained) = Prep::for_ladder("beep:6-8+rtx").unwrap();
        assert!(chained.chained_transcript && !chained.hint_openings);
        // Each setting has its own frame, and each frame has one length.
        let frames: Vec<_> = [prep, both, recursion, chained]
            .map(|prep| {
                let mut frame = Vec::new();
                prep.extend_frame(&mut frame);
                frame
            })
            .to_vec();
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(frame.len(), frames[0].len());
            assert!(frames[..i].iter().all(|other| other != frame));
        }
        // EXPERIMENT (hash roles): each role has its switch and its frame.
        use crate::plonk::bitz::transcript::Kind;
        let roles: Vec<_> = ["sha3l", "sha3n", "sha3t", "sha3", "rtx+sha3t"]
            .map(|text| Prep::parse(text).unwrap())
            .to_vec();
        assert!(roles[0].sha3_leaves && !roles[0].sha3_nodes && !roles[0].sha3_transcript);
        assert!(roles[1].tree_hashes().sha3_nodes && !roles[1].tree_hashes().sha3_leaves);
        assert_eq!(roles[2].transcript_kind(), Kind::Sponge);
        assert!(roles[3].sha3_leaves && roles[3].sha3_nodes && roles[3].sha3_transcript);
        assert_eq!(roles[4].transcript_kind(), Kind::Sponge);
        assert_eq!(chained.transcript_kind(), Kind::Chained);
        assert_eq!(Prep::default().transcript_kind(), Kind::Running);
        assert_eq!(Prep::default().tree_hashes(), Default::default());
        let role_frames: Vec<_> = roles
            .iter()
            .map(|prep| {
                let mut frame = Vec::new();
                prep.extend_frame(&mut frame);
                frame
            })
            .collect();
        for (i, frame) in role_frames.iter().enumerate() {
            // A hash choice adds two bytes to the frame.
            assert_eq!(frame.len(), frames[0].len() + 2);
            assert!(role_frames[..i].iter().all(|other| other != frame));
            assert!(frames.iter().all(|other| other != frame));
        }
        let mut frame = Vec::new();
        Prep::default().extend_frame(&mut frame);
        assert!(frame.is_empty());
        prep.extend_frame(&mut frame);
        assert!(!frame.is_empty());
    }
}
