//! EXPERIMENT (verifier prep): switches that a recursive verifier needs.
//!
//! The ladder of a profile takes the switches as a suffix. An example is
//! `beep:6-8+noweights`. The frame of the policy binds the switches into
//! each transcript. Without a suffix, the environment variable
//! `HALO2_BITZ_PREP` gives the switches, in the same form without the first
//! `+`. The variable is for tests and measurements.

use std::fmt;

use super::{MAX_SLACK_LOG, MIN_SLACK_LOG};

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
    /// EXPERIMENT (query bounds, `third=<f>/<r>~<s>`): the Johnson slack
    /// `2^-s` of the third level. The ladder form `~p-q` needs it, and
    /// only this form takes it.
    pub(super) third_slack_log: Option<u8>,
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
    /// EXPERIMENT (published proof size, `shortwork`): the exchanges of the
    /// opening send no nonce for work of 3 bits or less, and a nonce of two
    /// bytes for more work.
    pub(super) short_work: bool,
    /// EXPERIMENT (published proof size, `padbatch`): each masked block
    /// checks the products of its pads with one polynomial identity at a
    /// random point, in place of one second triple for each product.
    pub(super) batched_pads: bool,
    /// EXPERIMENT (published proof size, `qwork<b>`): the proof of work
    /// before the query positions of each level has `b` bits, in place of
    /// the number of the key. The frame of the policy holds the number.
    /// More bits cost prover time.
    pub(super) query_work: Option<u8>,
    /// EXPERIMENT (published proof size, `livesums`): the masked lift
    /// sends the three sums of a column only when the column holds a live
    /// block of the sparse lift.
    pub(super) live_sums: bool,
}

/// A failure to read the switches of a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::plonk::bitz) enum PrepError {
    /// The text names a switch that does not exist.
    UnknownSwitch(String),
    /// The value of a switch is not a number in its range.
    InvalidValue(String),
    /// The ladder form `~p-q` has one Johnson slack for each level. The
    /// switch `third` gives no slack for its level.
    ThirdLevelWithoutSlack,
    /// The switch `third` gives a Johnson slack, but the ladder does not
    /// have the form `~p-q`.
    ThirdSlackWithoutLadderForm,
}

impl fmt::Display for PrepError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSwitch(name) => write!(formatter, "unknown BEEP switch `{name}`"),
            Self::InvalidValue(switch) => {
                write!(formatter, "invalid value in BEEP switch `{switch}`")
            }
            Self::ThirdLevelWithoutSlack => write!(
                formatter,
                "the ladder form `~p-q` needs a slack for the third level: `third=<f>/<r>~<s>`"
            ),
            Self::ThirdSlackWithoutLadderForm => write!(
                formatter,
                "the slack of `third=<f>/<r>~<s>` needs the ladder form `~p-q`"
            ),
        }
    }
}

impl Prep {
    const VARIABLE: &'static str = "HALO2_BITZ_PREP";
    /// The largest cap is `2^10` nodes.
    const MAX_CAP_LOG: u8 = 10;
    /// The largest query work of the switch `qwork<b>`, in bits. One
    /// search of 30 bits takes about `2^30` hashes.
    const MAX_QUERY_WORK: u8 = 30;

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
                "shortwork" => prep.short_work = true,
                "padbatch" => prep.batched_pads = true,
                "livesums" => prep.live_sums = true,
                "sha3" => {
                    (prep.sha3_leaves, prep.sha3_nodes, prep.sha3_transcript) = (true, true, true);
                }
                _ => {
                    if let Some(level) = switch.strip_prefix("third=") {
                        let (fold, rate) = level.split_once('/').ok_or_else(invalid)?;
                        // EXPERIMENT (query bounds): `~<s>` after the rate
                        // is the Johnson slack of the third level.
                        let (rate, slack) = match rate.split_once('~') {
                            Some((rate, slack)) => (rate, Some(slack)),
                            None => (rate, None),
                        };
                        let fold = fold.parse().map_err(|_| invalid())?;
                        let rate = rate.parse().map_err(|_| invalid())?;
                        prep.third = Some((fold, rate));
                        prep.third_slack_log = match slack {
                            Some(slack) => {
                                let slack: u8 = slack.parse().map_err(|_| invalid())?;
                                if !(MIN_SLACK_LOG..=MAX_SLACK_LOG).contains(&slack) {
                                    return Err(invalid());
                                }
                                Some(slack)
                            }
                            None => None,
                        };
                    } else if let Some(rows) = switch.strip_prefix("lift") {
                        let rows: u8 = rows.parse().map_err(|_| invalid())?;
                        if !(7..=27).contains(&rows) {
                            return Err(invalid());
                        }
                        prep.lift_rows = Some(rows);
                    } else if let Some(bits) = switch.strip_prefix("qwork") {
                        let bits: u8 = bits.parse().map_err(|_| invalid())?;
                        if bits > Self::MAX_QUERY_WORK {
                            return Err(invalid());
                        }
                        prep.query_work = Some(bits);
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

    /// EXPERIMENT (query bounds): the ladder form `~p-q` has one Johnson
    /// slack for each level. With the form, a third level needs its slack.
    /// Without the form, a third level takes no slack. `ladder_form` tells
    /// if the ladder has the form.
    pub(in crate::plonk::bitz) fn check_slack_form(
        self,
        ladder_form: bool,
    ) -> Result<(), PrepError> {
        match (ladder_form, self.third, self.third_slack_log) {
            (true, Some(_), None) => Err(PrepError::ThirdLevelWithoutSlack),
            (false, _, Some(_)) => Err(PrepError::ThirdSlackWithoutLadderForm),
            _ => Ok(()),
        }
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
            let (fold, mut rate) = self.third.unwrap_or((0, 0));
            if let Some(log) = self.third_slack_log {
                // As in the frame of the first two levels: the rate log is
                // in the low half of the byte, the slack in the high half.
                rate |= (1 + log.saturating_sub(MIN_SLACK_LOG)) << 4;
            }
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
            // EXPERIMENT (published proof size): the forms of the masked
            // exchanges, in the same way.
            let forms = u8::from(self.short_work)
                | (u8::from(self.batched_pads) << 1)
                | (u8::from(self.live_sums) << 2);
            if forms != 0 {
                frame.extend([b'w', forms]);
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
        // EXPERIMENT (query bounds): the slack of the third level.
        let (_, slack) = Prep::for_ladder("beep:6+third=4/8~14").unwrap();
        assert_eq!(slack.third, Some((4, 8)));
        assert_eq!(slack.third_slack_log, Some(14));
        let (_, plain) = Prep::for_ladder("beep:6+third=4/8").unwrap();
        assert_eq!(plain.third_slack_log, None);
        for text in ["third=4/8~7", "third=4/8~15", "third=4/8~", "third=4/8~x"] {
            assert_eq!(
                Prep::parse(text),
                Err(PrepError::InvalidValue(text.into())),
                "{text}"
            );
        }
        assert_eq!(slack.check_slack_form(true), Ok(()));
        assert_eq!(plain.check_slack_form(false), Ok(()));
        assert_eq!(Prep::default().check_slack_form(true), Ok(()));
        assert_eq!(
            plain.check_slack_form(true),
            Err(PrepError::ThirdLevelWithoutSlack)
        );
        assert_eq!(
            slack.check_slack_form(false),
            Err(PrepError::ThirdSlackWithoutLadderForm)
        );
        // The frame binds the slack. The frame without a slack is the old one.
        let frame_of = |prep: Prep| {
            let mut frame = Vec::new();
            prep.extend_frame(&mut frame);
            frame
        };
        let other = Prep {
            third_slack_log: Some(10),
            ..slack
        };
        assert_eq!(frame_of(plain)[10..12], [4, 8]);
        assert_eq!(frame_of(slack)[10..12], [4, 0x78]);
        assert_eq!(frame_of(other)[10..12], [4, 0x38]);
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
        // EXPERIMENT (published proof size): the forms of the masked
        // exchanges have their own frames.
        assert!(Prep::parse("livesums").unwrap().live_sums);
        let forms: Vec<_> = ["shortwork", "padbatch", "shortwork+padbatch"]
            .map(|text| {
                let prep = Prep::parse(text).unwrap();
                let mut frame = Vec::new();
                prep.extend_frame(&mut frame);
                (prep, frame)
            })
            .to_vec();
        assert_eq!(Prep::parse("qwork24").unwrap().query_work, Some(24));
        assert_eq!(
            Prep::parse("qwork31"),
            Err(PrepError::InvalidValue("qwork31".into()))
        );
        assert!(forms[0].0.short_work && !forms[0].0.batched_pads);
        assert!(!forms[1].0.short_work && forms[1].0.batched_pads);
        assert!(forms[2].0.short_work && forms[2].0.batched_pads);
        for (i, (_, frame)) in forms.iter().enumerate() {
            assert_eq!(frame.len(), frames[0].len() + 2);
            assert!(forms[..i].iter().all(|(_, other)| other != frame));
            assert!(role_frames.iter().all(|other| other != frame));
        }
        let mut frame = Vec::new();
        Prep::default().extend_frame(&mut frame);
        assert!(frame.is_empty());
        prep.extend_frame(&mut frame);
        assert!(!frame.is_empty());
    }
}
