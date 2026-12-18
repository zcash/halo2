//! The scalar BEEP opening, with two groups of folds and a dense
//! public basis for its packed inner-product claim.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::commitment::{self, Code, Hash, NovelBasis, Oracle};
use crate::plonk::bitz::{
    binary_field::{dot, equality_table, interpolate, ProductSum, F128 as F},
    counters::{self, Phase},
    transcript::Blake3Transcript,
};

pub(super) mod closed;
mod compact_mask;
mod prep;
/// EXPERIMENT (first recursion): the shape of an opening, for a circuit.
pub(in crate::plonk::bitz) mod recursion_api;
/// EXPERIMENT (review of the query bounds): the error of each round.
#[cfg(test)]
mod review;
mod witness_masking;
#[cfg(test)]
pub(in crate::plonk::bitz) use self::witness_masking::FIXED_SEED;

use prep::{Prep, PrepError};

const FIELD_BITS: usize = 128;
const TARGET: usize = 128;
const JOHNSON_SLACK: f64 = 1.0 / 256.0;
const MIN_SLACK_LOG: u8 = 8;
const MAX_SLACK_LOG: u8 = 14;
const FIRST_FOLD_LOG: usize = 4;
const BINDING_SAMPLES: usize = 2;
/// EXPERIMENT (verifier prep, A6): the switch `third=` adds a third level.
const MAX_LEVELS: usize = 3;
/// The largest message has `2^18` words with two levels.
const MAX_PACKED_LOG: usize = 18;
/// EXPERIMENT (verifier prep, A6): the largest message with three levels.
const MAX_PACKED_LOG_THIRD: usize = 20;
/// EXPERIMENT (query bounds): the shares of the query stages in the ladder
/// form `~p-q`, for two and for three levels (`Policy::query_share_bits`).
/// The query stage of a level has an error of `2^-(TARGET + bits)` or less.
const QUERY_SHARE_BITS: [&[usize]; MAX_LEVELS - 1] = [&[1, 1], &[2, 1, 2]];
const BINDING_BYTES: usize = BINDING_SAMPLES * size_of::<F>();
pub(in crate::plonk::bitz) struct Binding {
    pub(in crate::plonk::bitz) mixer_seed: Option<Hash>,
    pub(in crate::plonk::bitz) values: [u8; BINDING_BYTES],
}

impl Binding {
    pub(in crate::plonk::bitz) fn absorb(&self, transcript: &mut Blake3Transcript) {
        if let Some(seed) = &self.mixer_seed {
            transcript.absorb_slice(seed);
        }
        transcript.absorb_slice(&self.values);
    }
}

#[derive(Clone, Copy, Debug)]
struct Level {
    lanes_log: usize,
    inverse_rate_log: usize,
}

/// The inputs of a policy. `Request::build` makes the policy for given switches.
#[derive(Clone, Copy, Debug)]
pub(in crate::plonk::bitz) struct Request {
    packed_log: usize,
    inverse_rate_logs: [usize; 2],
    query_work: usize,
    second_fold_log: usize,
    active_words: Option<usize>,
    compact: bool,
    /// The Johnson slacks of the ladder form `~p-q`. Only a compact
    /// request has them.
    slack_logs: Option<[u8; 2]>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::plonk::bitz) struct Policy {
    packed_log: usize,
    /// The first `level_count` entries are the levels of the opening.
    levels: [Level; MAX_LEVELS],
    level_count: usize,
    query_work: usize,
    slack_logs: Option<[u8; 2]>,
    active_words: Option<usize>,
    compact_mask: bool,
    first_masked_samples: Option<usize>,
    /// EXPERIMENT (verifier prep): the switches of this policy.
    prep: Prep,
}

struct Security {
    positions: usize,
    bad_positions: usize,
    list: usize,
    fold_work: usize,
    batch_work: usize,
    queries: usize,
    fold_sample_bits: usize,
}

fn ceil_log2(x: usize) -> usize {
    usize::BITS as usize - (x - 1).leading_zeros() as usize
}

impl Request {
    /// Make the policy of these inputs with the given switches.
    pub(in crate::plonk::bitz) fn build(self, prep: Prep) -> Option<Policy> {
        Policy::build(self, prep)
    }
}

impl Policy {
    /// The profile builds its policy with `Policy::request`. The tests use this.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::plonk::bitz) fn new(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: Option<usize>,
    ) -> Option<Self> {
        Self::request(
            packed_log,
            inverse_rate_logs,
            query_work,
            second_fold_log,
            active_words,
        )
        .build(Prep::from_env().ok()?)
    }

    /// EXPERIMENT (verifier prep): the inputs of `Policy::new`. A switch can
    /// allow inputs that have no policy without it.
    pub(in crate::plonk::bitz) fn request(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: Option<usize>,
    ) -> Request {
        Request {
            packed_log,
            inverse_rate_logs,
            query_work,
            second_fold_log,
            active_words,
            compact: false,
            slack_logs: None,
        }
    }

    /// EXPERIMENT (verifier prep): the inputs of `Policy::new_compact`.
    pub(in crate::plonk::bitz) fn compact_request(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: usize,
        slack_logs: Option<[u8; 2]>,
    ) -> Request {
        Request {
            compact: true,
            slack_logs,
            ..Self::request(
                packed_log,
                inverse_rate_logs,
                query_work,
                second_fold_log,
                Some(active_words),
            )
        }
    }

    /// EXPERIMENT (verifier prep): split the switches from the ladder of a profile.
    pub(in crate::plonk::bitz) fn split_ladder(ladder: &str) -> Result<(&str, Prep), PrepError> {
        Prep::for_ladder(ladder)
    }

    /// EXPERIMENT (deferred claims): the block size that the switches give to the lift.
    pub(in crate::plonk::bitz) fn lift_rows(prep: Prep) -> Option<usize> {
        prep.lift_rows.map(usize::from)
    }

    /// EXPERIMENT (verifier prep, A2): the form of the GKR round messages.
    pub(in crate::plonk::bitz) fn gkr_coefficients(&self) -> bool {
        self.prep.gkr_coefficients
    }

    /// EXPERIMENT (published proof size): the exchanges send short work nonces.
    pub(in crate::plonk::bitz) fn short_work(&self) -> bool {
        self.prep.short_work
    }

    /// EXPERIMENT (published proof size): the masked lift sends the sums
    /// of the live columns only.
    pub(in crate::plonk::bitz) fn live_sums(prep: Prep) -> bool {
        prep.live_sums
    }

    /// EXPERIMENT (published proof size): the query work that the switches
    /// give, in bits.
    pub(in crate::plonk::bitz) fn query_work(prep: Prep) -> Option<usize> {
        prep.query_work.map(usize::from)
    }

    /// EXPERIMENT (published proof size): a masked block checks the
    /// products of its pads in one batch.
    pub(in crate::plonk::bitz) fn batched_pads(prep: Prep) -> bool {
        prep.batched_pads
    }

    /// EXPERIMENT (deferred claims): the verifier has a core and a settle
    /// step. Only the clear profile has this split.
    pub(in crate::plonk::bitz) fn defers(&self) -> bool {
        self.prep.defer && self.active_words.is_none()
    }

    /// EXPERIMENT (deferred claims): the core also defers the Pallas matrix work.
    pub(in crate::plonk::bitz) fn defers_pallas(&self) -> bool {
        self.defers() && self.prep.defer_pallas
    }

    /// EXPERIMENT (recursion transcript): a transcript in the mode of this policy.
    pub(in crate::plonk::bitz) fn transcript(&self, domain: &str) -> Blake3Transcript {
        Blake3Transcript::with_kind(domain, self.prep.transcript_kind())
    }

    /// EXPERIMENT (recursion transcript): the circuit transcript in the
    /// mode of this policy.
    pub(in crate::plonk::bitz) fn circuit_transcript(&self) -> Blake3Transcript {
        Blake3Transcript::circuit_kind(self.prep.transcript_kind())
    }

    fn build(request: Request, prep: Prep) -> Option<Self> {
        let Request {
            packed_log,
            inverse_rate_logs,
            query_work,
            second_fold_log,
            active_words,
            compact,
            slack_logs,
        } = request;
        if compact {
            return Self::build_compact(request, prep);
        }
        if active_words.is_some() {
            // Try to fit the low-degree masks in the old padding. With
            // fewer lanes each one gets a larger share of those coefficients.
            [
                (1, FIRST_FOLD_LOG),
                (1, FIRST_FOLD_LOG - 1),
                (1, FIRST_FOLD_LOG - 2),
                (2, FIRST_FOLD_LOG),
            ]
            .into_iter()
            .find_map(|(extra_log, first_fold_log)| {
                Self::at_geometry(
                    packed_log + extra_log,
                    inverse_rate_logs,
                    query_work,
                    first_fold_log,
                    second_fold_log,
                    active_words,
                    false,
                    prep,
                    slack_logs,
                )
            })
        } else {
            Self::at_geometry(
                packed_log,
                inverse_rate_logs,
                query_work,
                FIRST_FOLD_LOG,
                second_fold_log,
                None,
                false,
                prep,
                slack_logs,
            )
        }
    }

    /// Select the compact masking profile and check that its mask
    /// budget covers the number of disclosed linear functions.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::plonk::bitz) fn new_compact(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: usize,
        slack_logs: Option<[u8; 2]>,
    ) -> Option<Self> {
        Self::compact_request(
            packed_log,
            inverse_rate_logs,
            query_work,
            second_fold_log,
            active_words,
            slack_logs,
        )
        .build(Prep::from_env().ok()?)
    }

    fn build_compact(request: Request, prep: Prep) -> Option<Self> {
        let Request {
            packed_log,
            inverse_rate_logs,
            query_work,
            second_fold_log,
            ..
        } = request;
        let active_words = request.active_words?;
        let log = packed_log.max(ceil_log2(
            active_words.checked_add(compact_mask::PAD_WORDS)?,
        ));
        let policy = Self::at_geometry(
            log,
            inverse_rate_logs,
            query_work,
            FIRST_FOLD_LOG,
            second_fold_log,
            Some(active_words),
            true,
            prep,
            request.slack_logs,
        )?;
        let layout = policy.compact_layout()?;
        let hidden_pads_per_lane =
            compact_mask::PAD_WORDS - compact_mask::PAD_WORDS.div_ceil(layout.final_lanes);
        if active_words.div_ceil(layout.final_lanes) > hidden_pads_per_lane
            || policy.view_count() > compact_mask::PAD_WORDS
        {
            return None;
        }
        Some(policy)
    }

    pub(in crate::plonk::bitz) fn packed_words(&self) -> usize {
        1 << self.packed_log
    }

    pub(in crate::plonk::bitz) fn with_compact_active_words(
        &self,
        packed_log: usize,
        active_words: usize,
    ) -> Option<Self> {
        self.uses_compact_mask().then_some(())?;
        // EXPERIMENT (verifier prep): the compact profile has two levels.
        // The new policy keeps the switches of this one.
        let [first, second] = self.levels() else {
            return None;
        };
        Self::compact_request(
            packed_log,
            [first.inverse_rate_log, second.inverse_rate_log],
            self.query_work,
            second.lanes_log,
            active_words,
            self.slack_logs,
        )
        .build(self.prep)
    }

    fn view_count(&self) -> usize {
        let mut log = self.packed_log;
        let mut views = BINDING_SAMPLES;
        for (level, geometry) in self.levels().iter().enumerate() {
            let params = self.params(level, log);
            let security = self.security(&params, level);
            for _ in 0..geometry.lanes_log {
                log -= 1;
                views += 2 * security.fold_samples(log) + 2;
            }
            let final_level = level + 1 == self.level_count;
            views += security.queries * (params.lanes() - usize::from(final_level));
            views += if final_level {
                1 << log
            } else {
                self.security(&self.params(level + 1, log), level + 1)
                    .binding_samples(log)
            };
        }
        views
    }

    pub(in crate::plonk::bitz) fn uses_compact_mask(&self) -> bool {
        self.compact_mask
    }

    fn compact_layout(&self) -> Option<compact_mask::Layout> {
        self.compact_mask.then(|| compact_mask::Layout {
            words: 1 << self.packed_log,
            active: self
                .active_words
                .expect("compact masking occupies data words"),
            final_lanes: 1 << (self.packed_log - self.final_log()),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn at_geometry(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        first_fold_log: usize,
        second_fold_log: usize,
        active_words: Option<usize>,
        compact_mask: bool,
        prep: Prep,
        slack_logs: Option<[u8; 2]>,
    ) -> Option<Self> {
        // EXPERIMENT (query bounds): the ladder form `~p-q` has one slack
        // for each level. A third level gives its slack in its switch.
        if prep.check_slack_form(slack_logs.is_some()).is_err()
            || prep
                .third_slack_log
                .is_some_and(|log| !(MIN_SLACK_LOG..=MAX_SLACK_LOG).contains(&log))
        {
            return None;
        }
        let [first, second] = inverse_rate_logs;
        // EXPERIMENT (verifier prep, A6): the third level has the limits of
        // the second level. Its parameters come from the same formulas.
        let third = match prep.third {
            Some((fold, rate)) => {
                let level = Level {
                    lanes_log: fold.into(),
                    inverse_rate_log: rate.into(),
                };
                if !(3..=4).contains(&level.lanes_log) || !(5..=8).contains(&level.inverse_rate_log)
                {
                    return None;
                }
                Some(level)
            }
            None => None,
        };
        let max_packed_log = if third.is_some() {
            MAX_PACKED_LOG_THIRD
        } else {
            MAX_PACKED_LOG
        };
        if !(10..=max_packed_log).contains(&packed_log)
            || !(4..=7).contains(&first)
            || !(5..=8).contains(&second)
            || !(3..=4).contains(&second_fold_log)
            || query_work > 24
            || slack_logs.is_some_and(|logs| {
                logs.iter()
                    .any(|log| !(MIN_SLACK_LOG..=MAX_SLACK_LOG).contains(log))
            })
        {
            return None;
        }
        let mut policy = Self {
            packed_log,
            levels: [
                Level {
                    lanes_log: first_fold_log,
                    inverse_rate_log: first,
                },
                Level {
                    lanes_log: second_fold_log,
                    inverse_rate_log: second,
                },
                third.unwrap_or(Level {
                    lanes_log: 0,
                    inverse_rate_log: 0,
                }),
            ],
            level_count: 2 + usize::from(third.is_some()),
            query_work,
            slack_logs,
            active_words,
            compact_mask,
            first_masked_samples: None,
            prep,
        };
        let initial = policy.security(&policy.initial_params(), 0);
        let next = policy.security(&policy.params(1, packed_log - first_fold_log), 1);
        if initial.binding_samples(packed_log) > BINDING_SAMPLES
            || initial.queries > initial.positions
            || next.queries > next.positions
        {
            return None;
        }
        if let Some(level) = third {
            // The third level needs a message of two rows or more for each lane.
            let log = (packed_log - first_fold_log).checked_sub(second_fold_log)?;
            if log <= level.lanes_log {
                return None;
            }
            let last = policy.security(&policy.params(2, log), 2);
            if last.queries > last.positions {
                return None;
            }
        }
        // The initial evaluations, the first DEEP round, and the first row
        // queries each use one point per even lane. Its random low-degree
        // coefficients must cover all of these points jointly.
        if let Some(active) = active_words.filter(|_| !compact_mask) {
            let padding = (1usize << (packed_log - 1)).checked_sub(active)?;
            let masks_per_lane = padding >> (first_fold_log - 1);
            let available = masks_per_lane.checked_sub(initial.queries + BINDING_SAMPLES)?;
            let half_log = packed_log - 1;
            if initial.fold_samples(half_log) > available {
                let minimum = initial.masked_fold_samples(half_log);
                if minimum > available {
                    return None;
                }
                policy.first_masked_samples = Some(minimum);
            }
        }
        Some(policy)
    }

    pub(super) fn initial_params(&self) -> Code {
        self.params(0, self.packed_log)
    }

    fn levels(&self) -> &[Level] {
        &self.levels[..self.level_count]
    }

    pub(in crate::plonk::bitz) fn final_log(&self) -> usize {
        self.packed_log
            - self
                .levels()
                .iter()
                .map(|level| level.lanes_log)
                .sum::<usize>()
    }

    pub(super) fn prepare_message(&self, words: Vec<F>) -> Option<(Vec<F>, Option<Hash>)> {
        if let Some(layout) = self.compact_layout() {
            let seed = witness_masking::random_seed()?;
            Some((layout.mask(&words, &seed)?, Some(seed)))
        } else if let Some(active) = self.active_words {
            Some((
                witness_masking::pad(words, active, 1 << (self.packed_log - 1))?,
                None,
            ))
        } else {
            Some((words, None))
        }
    }

    pub(super) fn commit(&self, params: Code, message: &[F]) -> Option<Oracle> {
        if self.active_words.is_some() {
            Some(params.commit_salted(message, witness_masking::random_seed()?))
        } else if stream_commit() {
            Some(params.commit_streamed(message))
        } else {
            Some(params.commit(message))
        }
    }

    /// The transcripts absorb this frame. It has six bytes when no switch
    /// of `Prep` is on. Then the transcripts are the same as before.
    pub(in crate::plonk::bitz) fn frame(&self) -> Vec<u8> {
        let mut rates = [0, 1].map(|level| self.levels[level].inverse_rate_log as u8);
        if let Some(logs) = self.slack_logs {
            for (rate, log) in rates.iter_mut().zip(logs) {
                // Rate logs fit in the low nibble. The high nibble binds
                // the explicit Johnson slack and selects the finite bound.
                *rate |= (1 + log - MIN_SLACK_LOG) << 4;
            }
        }
        let mut frame = vec![
            self.packed_log as u8
                | (u8::from(self.active_words.is_some()) << 7)
                | (u8::from(self.compact_mask) << 6),
            self.query_work as u8,
            self.levels[0].lanes_log as u8,
            rates[0],
            self.levels[1].lanes_log as u8,
            rates[1],
        ];
        self.prep.extend_frame(&mut frame);
        frame
    }

    fn bind_policy(&self, challenger: &mut Blake3Transcript, root: Hash, seed: Option<&Hash>) {
        challenger.absorb_slice(&root);
        challenger.absorb_slice(&self.frame());
        if let Some(active) = self.active_words {
            challenger.absorb_slice(&(active as u64).to_le_bytes());
        }
        if let Some(seed) = seed {
            challenger.absorb_slice(seed);
        }
    }

    fn binding_rows(&self, root: Hash, basis: &NovelBasis, seed: Option<&Hash>) -> Vec<Vec<F>> {
        let mut challenger = self.transcript("Halo2 BEEP witness binding v1");
        self.bind_policy(&mut challenger, root, seed);
        challenger
            .fields(BINDING_SAMPLES)
            .into_iter()
            .map(|z| {
                let _scope = counters::enter(Phase::BeepWeights);
                if self.active_words.is_some() {
                    witness_masking::evaluation(basis, self.packed_log, self.levels[0].lanes_log, z)
                } else {
                    basis.at(self.packed_log, z)
                }
            })
            .collect()
    }

    /// Openings must authenticate these samples. Absorb them before the
    /// first circuit challenge so that the circuit uses one list candidate.
    pub(super) fn bind(&self, root: Hash, message: &[F], mixer_seed: Option<Hash>) -> Binding {
        let rows = self.binding_rows(root, &NovelBasis::new(self.packed_log), mixer_seed.as_ref());
        let mut values = [0; BINDING_BYTES];
        for (dst, row) in values.chunks_exact_mut(16).zip(rows) {
            dst.copy_from_slice(&dot(message, &row).to_bytes());
        }
        Binding { mixer_seed, values }
    }

    fn params(&self, level: usize, log: usize) -> Code {
        Code {
            message_log: log,
            lanes_log: self.levels[level].lanes_log,
            log_inv_rate: self.levels[level].inverse_rate_log,
            hashes: self.prep.tree_hashes(),
        }
    }

    /// EXPERIMENT (query bounds): the Johnson slack of a level in the
    /// ladder form `~p-q`. The ladder gives the slacks of the first two
    /// levels. The switch `third=<f>/<r>~<s>` gives the slack of the third.
    fn slack_log(&self, level: usize) -> Option<u8> {
        let logs = self.slack_logs?;
        match logs.get(level) {
            Some(&log) => Some(log),
            None => self.prep.third_slack_log,
        }
    }

    /// EXPERIMENT (query bounds): the query stage of `level` gets the share
    /// `2^-bits` of the target error budget. The shares of the levels of
    /// one policy sum to one or less, so the sum of the stage errors is
    /// `2^-TARGET` or less. Two levels have a half each, as before.
    ///
    /// With three levels the second level has the half. A query at rate
    /// `2^-8` gives almost four bits, so 28 queries give almost 112 bits.
    /// The half needs 111 bits there, and a quarter needs 112 bits. Each
    /// split with a sum of one or less is correct. This one gives the
    /// smallest counts for the ladders in use.
    fn query_share_bits(&self, level: usize) -> usize {
        QUERY_SHARE_BITS[self.level_count - 2][level]
    }

    fn security(&self, params: &Code, level: usize) -> Security {
        let positions = params.positions();
        let rate = 2.0f64.powi(-(params.log_inv_rate as i32));
        let agreement = rate.sqrt() + JOHNSON_SLACK;
        let legacy_bad_positions = ((1.0 - agreement) * positions as f64).floor() as usize;
        let legacy_list = (1.0 / (agreement * agreement - rate)).ceil() as usize;
        // `at_geometry` makes sure that each level of the form has a slack.
        let slack_log = self.slack_log(level);
        let (bad_positions, list) = slack_log.map_or((legacy_bad_positions, legacy_list), |log| {
            johnson(params, log)
        });
        // Retain the conservative DEEP schedule when it covers the new
        // list. Each sample contributes at least FIELD_BITS - half_log bits.
        let legacy_sample_bits = TARGET
            + 3 * (FIELD_BITS + ceil_log2(legacy_list))
            + 2 * ceil_log2(legacy_bad_positions + 1);
        let fold_sample_bits = if self.slack_logs.is_some() {
            legacy_sample_bits.max(Security::minimum_fold_sample_bits(bad_positions, list))
        } else {
            legacy_sample_bits
        };
        let work = self.query_work;
        let queries = if self.slack_logs.is_some() {
            // Give each of the query stages its share of the target error
            // budget (a half each with two levels). Use the bound for
            // sampling without replacement.
            //
            // EXPERIMENT (query bounds): the switch `cap` draws positions
            // with repeats. Then the bound is the one for independent
            // positions.
            let required_bits = TARGET + self.query_share_bits(level) - work;
            let agreement = positions - bad_positions;
            if self.prep.cap_log.is_some() {
                repeated_queries(positions, agreement, required_bits)
            } else {
                distinct_queries(positions, agreement, required_bits)
            }
        } else {
            let miss = 1.0 - bad_positions as f64 / positions as f64;
            (((TARGET - work) as f64) / -miss.log2()).ceil() as usize + 1
        };
        Security {
            positions,
            bad_positions,
            list,
            queries,
            fold_work: ceil_log2(bad_positions + 1 + 2 * list),
            batch_work: ceil_log2(list),
            fold_sample_bits,
        }
    }
}

/// Bound the interleaved RS list at an integer agreement threshold. Two
/// distinct interleaved codewords agree at at most `dimension - 1` rows,
/// since they differ in at least one degree-bounded lane.
fn johnson(params: &Code, slack_log: u8) -> (usize, usize) {
    let positions = params.positions() as u128;
    let dimension = positions >> params.log_inv_rate;
    let square = positions * dimension;
    let root = square.isqrt();
    let agreement = root + u128::from(root * root != square) + positions.div_ceil(1 << slack_log);
    let overlap = dimension - 1;
    // Take an agreement set of size `agreement` per candidate. For L
    // candidates the incidence counts sum to L * agreement, and their
    // squares sum to at most L * agreement + L * (L - 1) * overlap.
    // Cauchy-Schwarz gives this upper bound on L.
    let list = positions * (agreement - overlap) / (agreement * agreement - positions * overlap);
    ((positions - agreement) as usize, list as usize)
}

/// Bound the chance that every distinct query lands in an agreement set.
/// The running upper bound is `mantissa / 2^(PRECISION + exponent)`.
fn distinct_queries(positions: usize, agreement: usize, required_bits: usize) -> usize {
    const PRECISION: u32 = u64::BITS;
    let unit = 1u128 << PRECISION;
    let mut mantissa = unit;
    let mut exponent = 0;
    for i in 0..agreement {
        // The next conditional probability is (agreement - i)/(positions - i).
        // Round upward before normalizing so the bound stays conservative.
        mantissa = (mantissa * (agreement - i) as u128).div_ceil((positions - i) as u128);
        let shift = PRECISION - mantissa.ilog2();
        mantissa <<= shift;
        exponent += shift as usize;
        if exponent > required_bits || (exponent == required_bits && mantissa == unit) {
            return i + 1;
        }
    }
    agreement + 1
}

/// EXPERIMENT (query bounds): bound the chance that every independent
/// uniform query lands in an agreement set. Each query does so with the
/// chance `agreement / positions`. The arithmetic is the one of
/// `distinct_queries`: the running upper bound is
/// `mantissa / 2^(PRECISION + exponent)`, and each step rounds upward.
fn repeated_queries(positions: usize, agreement: usize, required_bits: usize) -> usize {
    const PRECISION: u32 = u64::BITS;
    let unit = 1u128 << PRECISION;
    let mut mantissa = unit;
    let mut exponent = 0;
    // A set of all positions never reaches the bound. The count is then
    // above the number of positions, and `at_geometry` refuses the policy.
    for count in 1..=positions {
        mantissa = (mantissa * agreement as u128).div_ceil(positions as u128);
        if mantissa == 0 {
            return count;
        }
        let shift = PRECISION - mantissa.ilog2();
        mantissa <<= shift;
        exponent += shift as usize;
        if exponent > required_bits || (exponent == required_bits && mantissa == unit) {
            return count;
        }
    }
    positions + 1
}

pub(super) fn random_fields(count: usize) -> Option<Vec<F>> {
    witness_masking::fields(count)
}

impl Security {
    fn minimum_fold_sample_bits(bad_positions: usize, list: usize) -> usize {
        // BEEP Theorem 4.6 bounds the DEEP error by
        // (|F| L)^3 * epsilon / (b+1)^2. Round the numerator's
        // logarithms up and the denominator's logarithm down.
        TARGET + 3 * (FIELD_BITS + ceil_log2(list)) - 2 * (bad_positions + 1).ilog2() as usize
    }

    fn masked_fold_samples(&self, half_log: usize) -> usize {
        Self::minimum_fold_sample_bits(self.bad_positions, self.list)
            .div_ceil(FIELD_BITS - half_log)
    }

    fn fold_samples(&self, half_log: usize) -> usize {
        self.fold_sample_bits.div_ceil(FIELD_BITS - half_log)
    }

    fn binding_samples(&self, log: usize) -> usize {
        (TARGET + 2 * ceil_log2(self.list)).div_ceil(FIELD_BITS - log)
    }
}

enum Wire<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

struct Transcript<'a> {
    challenger: Blake3Transcript,
    wire: Wire<'a>,
    grinding: Option<[Duration; 3]>,
    /// EXPERIMENT (recursion transcript, `hints`): do not absorb the
    /// opened rows, the salts, the caps and the Merkle paths.
    hint_openings: bool,
    /// EXPERIMENT (published proof size): the switch `shortwork`.
    short_work: bool,
    /// EXPERIMENT (query bounds): the bytes of each part of the proof, for
    /// a measurement. Only the prover fills it (`SIZE_CENSUS`).
    census: Option<Census>,
}

/// EXPERIMENT (query bounds): the prover prints the bytes of each part of
/// the opening when this variable is set. It changes no proof byte.
const SIZE_CENSUS: &str = "HALO2_BITZ_SIZE_CENSUS";

/// The parts of the opening that the census counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The answers of the samples out of the domain, for each fold.
    FoldSamples,
    /// The two coefficients of the sumcheck round of each fold.
    Sumcheck,
    /// The nonces of the proof-of-work checks.
    Work,
    /// The root of the next level and its binding values.
    Switch,
    /// The last message.
    FinalMessage,
    /// The opened rows.
    Rows,
    /// The cap and the Merkle paths.
    Paths,
    /// The salts of the opened rows.
    Salts,
}

#[derive(Default)]
struct Census {
    /// The length of the proof at the last mark.
    marked: usize,
    /// The bytes of each part of each level.
    parts: Vec<(usize, Part, usize)>,
}

enum Work {
    Fold,
    Batch,
    Query,
}

/// EXPERIMENT (published proof size): the largest work, in bits, whose
/// nonce the switch `shortwork` writes in four bytes.
const SHORT_WORK_BITS: usize = 24;

impl<'a> Transcript<'a> {
    fn new(policy: &Policy, wire: Wire<'a>) -> Self {
        Self {
            challenger: policy.transcript("Halo2 BEEP opening v1"),
            wire,
            grinding: None,
            hint_openings: policy.prep.hint_openings,
            short_work: policy.prep.short_work,
            census: None,
        }
    }

    /// EXPERIMENT (query bounds): give the bytes since the last mark to a
    /// part of a level.
    fn mark(&mut self, level: usize, part: Part) {
        if let (Some(census), Wire::Prove(bytes)) = (&mut self.census, &self.wire) {
            let added = bytes.len() - census.marked;
            census.marked = bytes.len();
            match census
                .parts
                .iter_mut()
                .find(|(at, name, _)| (*at, *name) == (level, part))
            {
                Some((_, _, sum)) => *sum += added,
                None => census.parts.push((level, part, added)),
            }
        }
    }

    fn fixed<const N: usize>(
        &mut self,
        count: usize,
        produce: impl FnOnce() -> Vec<[u8; N]>,
    ) -> Option<Vec<[u8; N]>> {
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let values = produce();
                assert_eq!(values.len(), count);
                for value in &values {
                    bytes.extend_from_slice(value);
                }
                Some(values)
            }
            Wire::Verify(bytes) => {
                let (prefix, rest) = bytes.split_at_checked(count.checked_mul(N)?)?;
                *bytes = rest;
                Some(
                    prefix
                        .chunks_exact(N)
                        .map(|chunk| chunk.try_into().unwrap())
                        .collect(),
                )
            }
        }
    }

    fn fields(&mut self, len: usize, produce: impl FnOnce() -> Vec<F>) -> Option<Vec<F>> {
        let values = self.hint_fields(len, produce)?;
        for &value in &values {
            self.challenger.absorb_slice(&value.to_bytes());
        }
        Some(values)
    }

    /// Read field elements. The transcript does not absorb them.
    fn hint_fields(&mut self, len: usize, produce: impl FnOnce() -> Vec<F>) -> Option<Vec<F>> {
        let bytes = self.fixed(len, || produce().into_iter().map(F::to_bytes).collect())?;
        Some(bytes.iter().copied().map(F::from_bytes).collect())
    }

    /// The rows that a query opens. A Merkle path binds each row to an
    /// absorbed root. EXPERIMENT (recursion transcript, `hints`): the
    /// transcript then does not absorb the rows.
    fn opened_rows(&mut self, len: usize, produce: impl FnOnce() -> Vec<F>) -> Option<Vec<F>> {
        if self.hint_openings {
            self.hint_fields(len, produce)
        } else {
            self.fields(len, produce)
        }
    }

    /// Salts, caps and Merkle paths. The check against an absorbed root
    /// binds them. EXPERIMENT (recursion transcript, `hints`): the
    /// transcript then does not absorb them.
    fn opening_hashes(
        &mut self,
        len: usize,
        produce: impl FnOnce() -> Vec<Hash>,
    ) -> Option<Vec<Hash>> {
        if self.hint_openings {
            self.fixed(len, produce)
        } else {
            self.hashes(len, produce)
        }
    }

    /// The revealed terminal polynomial fixes one linear combination of
    /// each queried row. Omit one lane with nonzero weight on the wire and
    /// absorb the full reconstructed row in both transcript directions.
    ///
    /// EXPERIMENT (verifier prep, A3): with `fixed_lane`, the omitted lane
    /// is lane zero. A zero weight on lane zero is a failure.
    fn final_rows(
        &mut self,
        count: usize,
        fold_basis: &[F],
        fixed_lane: bool,
        produce: impl FnOnce() -> Vec<F>,
        expected: impl Fn(usize) -> F,
    ) -> Option<Vec<F>> {
        let width = fold_basis.len();
        let omitted = if fixed_lane {
            (fold_basis[0] != F::ZERO).then_some(0)?
        } else {
            fold_basis.iter().position(|&weight| weight != F::ZERO)?
        };
        let values = match &mut self.wire {
            Wire::Prove(bytes) => {
                let values = produce();
                for row in values.chunks_exact(width) {
                    for (lane, value) in row.iter().enumerate() {
                        if lane != omitted {
                            bytes.extend_from_slice(&value.to_bytes());
                        }
                    }
                }
                values
            }
            Wire::Verify(bytes) => {
                let (encoded, rest) =
                    bytes.split_at_checked(count * (width - 1) * size_of::<F>())?;
                *bytes = rest;
                let inverse = fold_basis[omitted].inverse();
                let mut fields = encoded.chunks_exact(size_of::<F>());
                let mut values = vec![F::ZERO; count * width];
                for (i, row) in values.chunks_exact_mut(width).enumerate() {
                    for (lane, value) in row.iter_mut().enumerate() {
                        if lane != omitted {
                            *value = F::from_bytes(fields.next()?.try_into().ok()?);
                        }
                    }
                    row[omitted] = (expected(i) + dot(row, fold_basis)) * inverse;
                }
                values
            }
        };
        if !self.hint_openings {
            for &value in &values {
                self.challenger.absorb_slice(&value.to_bytes());
            }
        }
        Some(values)
    }

    fn hashes(&mut self, len: usize, produce: impl FnOnce() -> Vec<Hash>) -> Option<Vec<Hash>> {
        let hashes = self.fixed(len, produce)?;
        for root in &hashes {
            self.challenger.absorb_slice(root);
        }
        Some(hashes)
    }

    fn work(&mut self, bits: usize, phase: Work) -> Option<()> {
        // EXPERIMENT (published proof size, `shortwork`): a nonce of four
        // bytes for work of `SHORT_WORK_BITS` bits or less. The transcript
        // absorbs the nonce as a u64, as before.
        let short = self.short_work && bits <= SHORT_WORK_BITS;
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let start = self.grinding.is_some().then(Instant::now);
                let nonce = self.challenger.grind(bits as u32);
                if let (Some(start), Some(grinding)) = (start, &mut self.grinding) {
                    grinding[phase as usize] += start.elapsed();
                }
                if short {
                    // A search of `SHORT_WORK_BITS` bits or less ends
                    // below 2^32 but for a chance of `e^-256`.
                    bytes.extend_from_slice(&u32::try_from(nonce).ok()?.to_le_bytes());
                } else {
                    bytes.extend_from_slice(&nonce.to_le_bytes());
                }
                Some(())
            }
            Wire::Verify(bytes) => {
                let nonce = if short {
                    let (prefix, rest) = bytes.split_at_checked(4)?;
                    *bytes = rest;
                    u64::from(u32::from_le_bytes(prefix.try_into().ok()?))
                } else {
                    let (prefix, rest) = bytes.split_at_checked(8)?;
                    *bytes = rest;
                    u64::from_le_bytes(prefix.try_into().ok()?)
                };
                self.challenger.check_work(nonce, bits as u32)
            }
        }
    }

    fn points(&mut self, count: usize) -> Vec<F> {
        self.challenger.fields(count)
    }

    fn positions(&mut self, count: usize, positions: usize) -> Vec<usize> {
        let mut indices = BTreeSet::new();
        while indices.len() < count {
            indices.insert(self.challenger.position() & (positions - 1));
        }
        indices.into_iter().collect()
    }

    /// EXPERIMENT (verifier prep, A3): draw exactly `count` positions. Keep
    /// the order of the draws. A position can repeat. The query count of
    /// `Policy::security` is the bound for independent uniform positions.
    fn repeated_positions(&mut self, count: usize, positions: usize) -> Vec<usize> {
        (0..count)
            .map(|_| self.challenger.position() & (positions - 1))
            .collect()
    }
}

fn batch_weights(weights: &mut [F], gamma: &[F], rows: &[Vec<F>]) {
    let (&weight, coefficients) = gamma.split_first().unwrap();
    assert_eq!(coefficients.len(), rows.len());
    debug_assert!(rows.iter().all(|row| row.len() == weights.len()));
    for (i, entry) in weights.iter_mut().enumerate() {
        let mut sum = ProductSum::default();
        sum.add(weight, *entry);
        for (&coefficient, row) in coefficients.iter().zip(rows) {
            sum.add(coefficient, row[i]);
        }
        *entry = sum.sum();
    }
}

fn bind_low(values: &mut Vec<F>, x: F) {
    for i in 0..values.len() / 2 {
        values[i] = interpolate(values[2 * i], values[2 * i + 1], x);
    }
    values.truncate(values.len() / 2);
}

struct Witness<'a> {
    message: Vec<F>,
    initial: &'a Oracle,
    switched: Option<Oracle>,
}

impl Witness<'_> {
    fn oracle(&self) -> &Oracle {
        self.switched.as_ref().unwrap_or(self.initial)
    }
}

pub(super) struct PackedClaim<'a> {
    pub root: Hash,
    pub binding: &'a Binding,
    pub context: [u8; 32],
    pub weights: Vec<F>,
    pub target: F,
}

fn prove_or_verify(
    policy: &Policy,
    statement: PackedClaim<'_>,
    transcript: &mut Transcript<'_>,
    mut witness: Option<Witness<'_>>,
) -> Option<()> {
    let PackedClaim {
        mut root,
        binding,
        context,
        mut weights,
        target,
    } = statement;
    if binding.mixer_seed.is_some() != policy.uses_compact_mask() {
        return None;
    }
    if let Some(layout) = policy.compact_layout() {
        let _scope = counters::enter(Phase::BeepWeights);
        weights = layout.extend_weights(&weights, binding.mixer_seed.as_ref()?)?;
    } else if let Some(active) = policy.active_words {
        weights = witness_masking::extend_weights(&weights, active, 1 << (policy.packed_log - 1));
    }
    if weights.len() != 1 << policy.packed_log {
        return None;
    }
    let basis = NovelBasis::new(policy.packed_log);
    let mut log = policy.packed_log;
    let mut params = policy.params(0, log);
    let initial = policy.security(&params, 0);
    policy.bind_policy(
        &mut transcript.challenger,
        root,
        binding.mixer_seed.as_ref(),
    );
    transcript.challenger.absorb_slice(&binding.values);
    transcript.challenger.absorb_slice(&context);
    // EXPERIMENT (verifier prep, A1): the context is a digest of the
    // transcript that fixes the weights. The frame binds the switch.
    if !policy.prep.no_weights {
        for &weight in &weights {
            transcript.challenger.absorb_slice(&weight.to_bytes());
        }
    }
    transcript.challenger.absorb_slice(&target.to_bytes());
    let pins = policy.binding_rows(root, &basis, binding.mixer_seed.as_ref());
    let pin_claims: Vec<_> = binding
        .values
        .chunks_exact(16)
        .map(|chunk| F::from_bytes(chunk.try_into().unwrap()))
        .collect();
    transcript.work(initial.batch_work, Work::Batch)?;
    transcript.mark(0, Part::Work);
    let gamma = transcript.points(pins.len() + 1);
    let mut claim = gamma[0] * target + dot(&gamma[1..], &pin_claims);
    counters::scope(Phase::BeepWeights, || {
        batch_weights(&mut weights, &gamma, &pins)
    });

    for (level, geometry) in policy.levels().iter().enumerate() {
        let security = policy.security(&params, level);
        let mut fold_point = Vec::with_capacity(geometry.lanes_log);
        for fold in 0..geometry.lanes_log {
            log -= 1;
            let first_masked_fold = policy.active_words.is_some() && level == 0 && fold == 0;
            let samples = if first_masked_fold {
                policy
                    .first_masked_samples
                    .unwrap_or_else(|| security.fold_samples(log))
            } else {
                security.fold_samples(log)
            };
            let evaders: Vec<_> = transcript
                .points(samples)
                .into_iter()
                .map(|z| {
                    let _scope = counters::enter(Phase::BeepWeights);
                    if first_masked_fold {
                        witness_masking::evaluation(&basis, log, geometry.lanes_log - 1, z)
                    } else {
                        basis.at(log, z)
                    }
                })
                .collect();
            let answers = transcript.fields(2 * evaders.len(), || {
                let message = &witness.as_ref().unwrap().message;
                evaders
                    .iter()
                    .flat_map(|evader| {
                        let mut sums: [ProductSum; 2] = Default::default();
                        for (pair, &b) in message.chunks_exact(2).zip(evader) {
                            sums[0].add(pair[0], b);
                            sums[1].add(pair[1], b);
                        }
                        sums.map(ProductSum::sum)
                    })
                    .collect()
            })?;
            transcript.mark(level, Part::FoldSamples);
            let polynomial = transcript.fields(2, || {
                let message = &witness.as_ref().unwrap().message;
                let mut coefficients: [ProductSum; 2] = Default::default();
                for (f, w) in message.chunks_exact(2).zip(weights.chunks_exact(2)) {
                    coefficients[0].add(f[0], w[0]);
                    coefficients[1].add(f[1] + f[0], w[1] + w[0]);
                }
                coefficients.map(ProductSum::sum).to_vec()
            })?;
            transcript.mark(level, Part::Sumcheck);
            transcript.work(security.fold_work, Work::Fold)?;
            let x = transcript.challenger.field();
            if first_masked_fold && x == F::ZERO {
                return None;
            }
            fold_point.push(x);
            // The constant term and quadratic coefficient determine the
            // linear term through h(0) + h(1) = claim.
            claim = polynomial[0] + x * (claim + (x + F::ONE) * polynomial[1]);
            counters::scope(Phase::BeepWeights, || bind_low(&mut weights, x));
            if let Some(state) = &mut witness {
                bind_low(&mut state.message, x);
            }

            transcript.work(security.batch_work, Work::Batch)?;
            transcript.mark(level, Part::Work);
            let gamma = transcript.points(evaders.len() + 1);
            claim *= gamma[0];
            for (pair, &coeff) in answers.chunks_exact(2).zip(&gamma[1..]) {
                claim += coeff * interpolate(pair[0], pair[1], x);
            }
            counters::scope(Phase::BeepWeights, || {
                batch_weights(&mut weights, &gamma, &evaders)
            });
        }

        let (next, final_message) = if level + 1 == policy.level_count {
            let message =
                transcript.fields(1 << log, || witness.as_ref().unwrap().message.clone())?;
            transcript.mark(level, Part::FinalMessage);
            if dot(&weights, &message) != claim {
                return None;
            }
            (None, Some(message))
        } else {
            let new_params = policy.params(level + 1, log);
            let new_security = policy.security(&new_params, level + 1);
            let new_oracle = match &witness {
                Some(state) => Some(policy.commit(new_params, &state.message)?),
                None => None,
            };
            let new_root = transcript.hashes(1, || vec![new_oracle.as_ref().unwrap().root()])?[0];
            let pins: Vec<_> = transcript
                .points(new_security.binding_samples(log))
                .into_iter()
                .map(|z| counters::scope(Phase::BeepWeights, || basis.at(log, z)))
                .collect();
            let pin_claims = transcript.fields(pins.len(), || {
                let message = &witness.as_ref().unwrap().message;
                pins.iter().map(|row| dot(message, row)).collect()
            })?;
            transcript.mark(level, Part::Switch);
            (
                Some((
                    new_params,
                    new_security,
                    new_root,
                    new_oracle,
                    pins,
                    pin_claims,
                )),
                None,
            )
        };

        transcript.work(policy.query_work, Work::Query)?;
        transcript.mark(level, Part::Work);
        // EXPERIMENT (verifier prep, A3): the cap of this tree, if the
        // proof has a fixed shape. A small tree has a small cap.
        let cap_log = policy
            .prep
            .cap_log
            .map(|cap_log| usize::from(cap_log).min(security.positions.ilog2() as usize));
        let indices = if cap_log.is_some() {
            transcript.repeated_positions(security.queries, security.positions)
        } else {
            transcript.positions(security.queries, security.positions)
        };
        let width = params.lanes();
        let fold_basis = equality_table(&fold_point);
        let query_values = || witness.as_ref().unwrap().oracle().rows(&indices);
        let opened = if let Some(message) = &final_message {
            let fixed_lane = cap_log.is_some();
            transcript.final_rows(
                security.queries,
                &fold_basis,
                fixed_lane,
                query_values,
                |j| dot(message, &basis.at(log, F::from_bits(indices[j] as u128))),
            )?
        } else {
            transcript.opened_rows(security.queries * width, query_values)?
        };
        transcript.mark(level, Part::Rows);
        let (cap, siblings) = if let Some(cap_log) = cap_log {
            // The root is the cap of one node. The proof does not repeat it.
            let cap = if cap_log == 0 {
                vec![root]
            } else {
                transcript.opening_hashes(1 << cap_log, || {
                    witness.as_ref().unwrap().oracle().cap(cap_log)
                })?
            };
            let length = security.positions.ilog2() as usize - cap_log;
            let siblings = transcript.opening_hashes(indices.len() * length, || {
                witness
                    .as_ref()
                    .unwrap()
                    .oracle()
                    .open_paths(&indices, cap_log)
            })?;
            (Some(cap), siblings)
        } else {
            let hash_count = commitment::sibling_count(&indices, security.positions);
            let siblings = transcript.opening_hashes(hash_count, || {
                witness.as_ref().unwrap().oracle().open(&indices)
            })?;
            (None, siblings)
        };
        transcript.mark(level, Part::Paths);
        let leaf_hashes: Vec<_> = if policy.active_words.is_some() {
            let salts = transcript.opening_hashes(indices.len(), || {
                witness.as_ref().unwrap().oracle().salts(&indices)
            })?;
            transcript.mark(level, Part::Salts);
            opened
                .chunks_exact(width)
                .zip(&salts)
                .map(|(row, salt)| policy.prep.tree_hashes().salted_leaf(row, salt))
                .collect()
        } else {
            opened
                .chunks_exact(width)
                .map(|row| policy.prep.tree_hashes().leaf(row))
                .collect()
        };
        let authentic = match &cap {
            Some(cap) => policy.prep.tree_hashes().verify_paths(
                root,
                security.positions,
                cap,
                &indices,
                &leaf_hashes,
                &siblings,
            ),
            None => policy.prep.tree_hashes().verify(
                root,
                security.positions,
                &indices,
                &leaf_hashes,
                &siblings,
            ),
        };
        if !authentic {
            return None;
        }
        if final_message.is_some() && witness.is_none() {
            // The reconstructed lanes already enforce the fold relation.
            return Some(());
        }
        let folded_queries: Vec<_> = opened
            .chunks_exact(width)
            .map(|row| dot(row, &fold_basis))
            .collect();
        if let Some(message) = final_message {
            return indices
                .iter()
                .zip(folded_queries)
                .all(|(&i, expected)| {
                    dot(&message, &basis.at(log, F::from_bits(i as u128))) == expected
                })
                .then_some(());
        }
        let (new_params, new_security, new_root, new_oracle, pins, pin_claims) = next?;
        transcript.work(new_security.batch_work, Work::Batch)?;
        transcript.mark(level, Part::Work);
        let gamma = transcript.points(1 + pin_claims.len() + indices.len());
        let (pin_coefficients, query_coefficients) = gamma[1..].split_at(pin_claims.len());
        claim = gamma[0] * claim
            + dot(pin_coefficients, &pin_claims)
            + dot(query_coefficients, &folded_queries);
        let _scope = counters::enter(Phase::BeepWeights);
        batch_weights(&mut weights, &gamma[..1 + pins.len()], &pins);
        for (&coeff, i) in query_coefficients.iter().zip(indices) {
            for (weight, value) in
                weights
                    .iter_mut()
                    .zip(basis.scaled_at(log, F::from_bits(i as u128), coeff))
            {
                *weight += value;
            }
        }
        params = new_params;
        root = new_root;
        if let Some(state) = &mut witness {
            state.switched = Some(new_oracle?);
        }
    }
    None
}

pub(super) fn prove(
    policy: &Policy,
    claim: PackedClaim<'_>,
    message: &[F],
    oracle: &Oracle,
) -> Option<Vec<u8>> {
    let start = std::env::var_os("HALO2_BITZ_OPENING_TIMINGS")
        .is_some()
        .then(Instant::now);
    let witness = Witness {
        message: message.to_vec(),
        initial: oracle,
        switched: None,
    };
    let mut transcript = Transcript::new(policy, Wire::Prove(Vec::new()));
    transcript.grinding = start.map(|_| [Duration::ZERO; 3]);
    transcript.census = std::env::var_os(SIZE_CENSUS).map(|_| Census::default());
    prove_or_verify(policy, claim, &mut transcript, Some(witness))?;
    if let Some(census) = &transcript.census {
        let mut log = policy.packed_log;
        for (level, geometry) in policy.levels().iter().enumerate() {
            let security = policy.security(&policy.params(level, log), level);
            log -= geometry.lanes_log;
            eprintln!(
                "beep_census level={level} positions_log={} lanes_log={} rate_log={} queries={} list={} fold_work={} batch_work={}",
                security.positions.ilog2(),
                geometry.lanes_log,
                geometry.inverse_rate_log,
                security.queries,
                security.list,
                security.fold_work,
                security.batch_work,
            );
        }
        for (level, part, bytes) in &census.parts {
            eprintln!("beep_census level={level} part={part:?} bytes={bytes}");
        }
        eprintln!("beep_census total bytes={}", census.marked);
    }
    if let (Some(start), Some([fold, batch, query])) = (start, transcript.grinding) {
        eprintln!(
            "beep_opening total_ms={:.3} fold_grind_ms={:.3} batch_grind_ms={:.3} query_grind_ms={:.3}",
            start.elapsed().as_secs_f64() * 1e3,
            fold.as_secs_f64() * 1e3,
            batch.as_secs_f64() * 1e3,
            query.as_secs_f64() * 1e3,
        );
    }
    let Wire::Prove(proof) = transcript.wire else {
        unreachable!()
    };
    Some(proof)
}

/// EXPERIMENT (prover memory): the clear commitment does not keep the
/// codeword (`Code::commit_streamed`). The proof bytes do not change. The
/// opening computes each queried row from the message again.
/// `HALO2_BITZ_STREAM_COMMIT=0` selects the commitment that keeps the
/// codeword, for measurements.
fn stream_commit() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("HALO2_BITZ_STREAM_COMMIT").is_none_or(|value| value != "0")
    })
}

pub(super) fn verify(policy: &Policy, claim: PackedClaim<'_>, proof: &[u8]) -> bool {
    let _scope = counters::enter(Phase::Beep);
    let mut transcript = Transcript::new(policy, Wire::Verify(proof));
    prove_or_verify(policy, claim, &mut transcript, None).is_some()
        && matches!(transcript.wire, Wire::Verify([]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Commit to a message and open one claim with the policy `prover`.
    /// Return the proof and the result of the policy `verifier`.
    fn open_with(prover: &Policy, verifier: &Policy, wrong_weight: bool) -> (Vec<u8>, bool) {
        let len = 1usize << prover.packed_log;
        let active = prover.active_words.unwrap_or(len);
        let mut words: Vec<_> = (0..active as u128)
            .map(|i| F::from_bits((i + 3) * 0x9912_ab43_dc67_8fc2_aa52_1829))
            .collect();
        words.resize(len, F::ZERO);
        let mut weights: Vec<_> = (0..active as u128)
            .map(|i| F::from_bits((i + 7) * 0x1253_fe11_6071))
            .collect();
        weights.resize(len, F::ZERO);
        let target = dot(&words, &weights);
        let (message, seed) = prover.prepare_message(words).unwrap();
        let oracle = prover.commit(prover.initial_params(), &message).unwrap();
        let binding = prover.bind(oracle.root(), &message, seed);
        let claim = |weights: Vec<F>| PackedClaim {
            root: oracle.root(),
            binding: &binding,
            context: [5; 32],
            weights,
            target,
        };
        let proof = prove(prover, claim(weights.clone()), &message, &oracle).unwrap();
        if wrong_weight {
            weights[1] += F::ONE;
        }
        let accepted = verify(verifier, claim(weights), &proof);
        (proof, accepted)
    }

    /// Check a proof of `open_with` for a clear policy again.
    fn reopen(policy: &Policy, proof: &[u8]) -> bool {
        let len = 1usize << policy.packed_log;
        let words: Vec<_> = (0..len as u128)
            .map(|i| F::from_bits((i + 3) * 0x9912_ab43_dc67_8fc2_aa52_1829))
            .collect();
        let weights: Vec<_> = (0..len as u128)
            .map(|i| F::from_bits((i + 7) * 0x1253_fe11_6071))
            .collect();
        let target = dot(&words, &weights);
        let (message, seed) = policy.prepare_message(words).unwrap();
        let oracle = policy.commit(policy.initial_params(), &message).unwrap();
        let binding = policy.bind(oracle.root(), &message, seed);
        let claim = PackedClaim {
            root: oracle.root(),
            binding: &binding,
            context: [5; 32],
            weights,
            target,
        };
        verify(policy, claim, proof)
    }

    /// EXPERIMENT (verifier prep, A1): the opening without the weight vector
    /// in the transcript. A changed weight must fail. A verifier with
    /// another switch setting must fail.
    #[test]
    fn opens_without_the_weight_vector_in_the_transcript() {
        let prep = Prep {
            no_weights: true,
            ..Prep::default()
        };
        for active in [None, Some(900)] {
            let request = Policy::request(10, [4, 5], 0, 4, active);
            let old = request.build(Prep::default()).unwrap();
            let new = request.build(prep).unwrap();
            assert_ne!(old.frame(), new.frame());
            assert!(open_with(&old, &old, false).1);
            assert!(open_with(&new, &new, false).1);
            assert!(!open_with(&new, &new, true).1);
            assert!(!open_with(&old, &new, false).1);
            assert!(!open_with(&new, &old, false).1);
        }
    }

    /// EXPERIMENT (recursion transcript): the opening with the chained
    /// transcript, alone, with hints and with the other switches. Another
    /// switch setting must fail. A changed proof byte must fail, also in
    /// the parts that the transcript does not absorb.
    #[test]
    fn opens_with_the_chained_transcript() {
        let chained = Prep {
            chained_transcript: true,
            ..Prep::default()
        };
        let hints = Prep {
            hint_openings: true,
            ..chained
        };
        let all = Prep {
            no_weights: true,
            gkr_coefficients: true,
            cap_log: Some(3),
            ..hints
        };
        for active in [None, Some(900)] {
            let request = Policy::request(10, [4, 5], 0, 4, active);
            let old = request.build(Prep::default()).unwrap();
            let mut frames = vec![old.frame()];
            for prep in [chained, hints, all] {
                let new = request.build(prep).unwrap();
                assert!(!frames.contains(&new.frame()));
                frames.push(new.frame());
                let (proof, accepted) = open_with(&new, &new, false);
                assert!(accepted);
                assert!(!open_with(&new, &new, true).1);
                assert!(!open_with(&old, &new, false).1);
                assert!(!open_with(&new, &old, false).1);
                // The same switches with the running transcript must fail.
                let running = request
                    .build(Prep {
                        chained_transcript: false,
                        ..prep
                    })
                    .unwrap();
                assert!(!open_with(&running, &new, false).1);
                assert!(!open_with(&new, &running, false).1);
                // The last bytes are Merkle paths or salts. The bytes
                // before them are opened rows. A clear proof is
                // deterministic, so the claim of the first run still holds.
                if active.is_none() {
                    assert!(reopen(&new, &proof));
                    let step = (proof.len() / 97).max(1);
                    for at in (0..proof.len()).step_by(step).chain([proof.len() - 1]) {
                        let mut changed = proof.clone();
                        changed[at] ^= 1;
                        assert!(!reopen(&new, &changed), "byte {at}");
                    }
                }
            }
        }
    }

    /// EXPERIMENT (verifier prep, A3): the proof with a fixed shape. Its
    /// length depends only on the policy.
    #[test]
    fn opens_with_a_fixed_proof_shape() {
        for active in [None, Some(900)] {
            let request = Policy::request(10, [4, 5], 0, 4, active);
            let old = request.build(Prep::default()).unwrap();
            let mut lengths = Vec::new();
            for cap_log in [0, 3, 10] {
                let prep = Prep {
                    cap_log: Some(cap_log),
                    ..Prep::default()
                };
                let new = request.build(prep).unwrap();
                let (proof, accepted) = open_with(&new, &new, false);
                assert!(accepted);
                assert_eq!(open_with(&new, &new, false).0.len(), proof.len());
                assert!(!open_with(&new, &new, true).1);
                assert!(!open_with(&old, &new, false).1);
                assert!(!open_with(&new, &old, false).1);
                lengths.push(proof.len());
            }
            assert!(lengths[0] > lengths[1]);
        }
    }

    /// EXPERIMENT (verifier prep, A6): the opening with a third level, in
    /// the clear, masked and compact profiles, alone and with a fixed shape.
    #[test]
    fn opens_with_a_third_level() {
        let third = Prep {
            third: Some((3, 5)),
            ..Prep::default()
        };
        let fixed = Prep {
            cap_log: Some(2),
            ..third
        };
        let requests = [
            Policy::request(13, [4, 5], 0, 3, None),
            Policy::request(13, [4, 5], 0, 3, Some(7000)),
            Policy::compact_request(14, [4, 5], 18, 3, 5000, None),
        ];
        for request in requests {
            let old = request.build(Prep::default()).unwrap();
            for prep in [third, fixed] {
                let new = request.build(prep).unwrap();
                assert_eq!(new.levels().len(), 3);
                assert_eq!(new.final_log(), old.final_log() - 3);
                assert!(open_with(&new, &new, false).1);
                assert!(!open_with(&new, &new, true).1);
                assert!(!open_with(&old, &new, false).1);
                assert!(!open_with(&new, &old, false).1);
            }
        }
        // The third level has the limits of the second level.
        let request = Policy::request(13, [4, 5], 0, 3, None);
        for (fold, rate) in [(2, 5), (5, 5), (3, 4), (3, 9)] {
            let prep = Prep {
                third: Some((fold, rate)),
                ..Prep::default()
            };
            assert!(request.build(prep).is_none());
        }
        // A message of 2^19 or 2^20 words needs the third level.
        for packed_log in [19, 20] {
            assert!(Policy::new(packed_log, [6, 8], 18, 3, None).is_none());
            let request = Policy::request(packed_log, [6, 8], 18, 3, None);
            let prep = Prep {
                third: Some((3, 8)),
                ..Prep::default()
            };
            assert!(request.build(Prep::default()).is_none());
            assert!(request.build(prep).is_some());
        }
    }

    #[test]
    fn compact_recovery_geometry_matches_the_size_model() {
        let policy = Policy::new_compact(16, [6, 7], 18, 4, 33_427, None).unwrap();
        let first = policy.initial_params();
        let second = policy.params(1, 12);
        assert_eq!(first.message_log, 16);
        assert_eq!(policy.final_log(), 8);
        assert_eq!(policy.security(&first, 0).queries, 39);
        assert_eq!(policy.security(&second, 1).queries, 34);
        assert_eq!(policy.view_count(), 1496);
    }

    #[test]
    fn smaller_compact_profile_counts_distinct_queries_and_mask_views() {
        let legacy = Policy::new_compact(15, [6, 8], 18, 3, 30_000, None).unwrap();
        let smaller = Policy::new_compact(15, [6, 8], 18, 3, 30_000, Some([14, 10]))
            .unwrap()
            .with_compact_active_words(15, 30_100)
            .unwrap();
        assert_eq!(legacy.frame(), [0xcf, 18, 4, 6, 3, 8]);
        assert_eq!(smaller.frame(), [0xcf, 18, 4, 0x76, 3, 0x38]);
        assert_eq!(smaller.packed_words(), legacy.packed_words());
        assert_eq!(smaller.final_log(), legacy.final_log());
        assert_eq!(legacy.view_count(), 1182);
        assert_eq!(smaller.view_count(), 1136);

        let first = smaller.security(&smaller.initial_params(), 0);
        let second = smaller.security(&smaller.params(1, 11), 1);
        assert_eq!((first.queries, second.queries), (37, 28));
        assert_eq!((first.list, second.list), (4780, 430));
        assert_eq!((first.fold_work, second.fold_work), (17, 16));
        assert_eq!((first.batch_work, second.batch_work), (13, 9));
        assert_eq!(
            [14, 13, 12, 11].map(|log| first.fold_samples(log)),
            [6, 6, 5, 5]
        );
        assert_eq!([10, 9, 8].map(|log| second.fold_samples(log)), [5, 5, 5]);
        assert!(Policy::new_compact(15, [6, 8], 18, 3, 30_000, Some([15, 10])).is_none());
    }

    /// EXPERIMENT (upstream merge 4, query bounds): the switches that do
    /// not change the levels keep the query counts of the form `~p-q`.
    #[test]
    fn the_other_switches_keep_the_query_counts_of_the_ladder_form() {
        let request = Policy::compact_request(15, [6, 8], 18, 3, 30_000, Some([14, 10]));
        let queries = |policy: &Policy| {
            let first = policy.security(&policy.initial_params(), 0);
            let second = policy.security(&policy.params(1, 11), 1);
            (first.queries, second.queries)
        };
        let plain = request.build(Prep::default()).unwrap();
        assert_eq!(queries(&plain), (37, 28));
        let other = Prep {
            no_weights: true,
            gkr_coefficients: true,
            chained_transcript: true,
            hint_openings: true,
            ..Prep::default()
        };
        let switched = request.build(other).unwrap();
        assert_eq!(queries(&switched), (37, 28));
        assert_ne!(switched.frame(), plain.frame());
        assert_eq!(switched.frame()[..6], plain.frame()[..]);
        // Without the form, the switch `cap` works as before.
        let cap = Prep {
            cap_log: Some(5),
            ..Prep::default()
        };
        let legacy = Policy::compact_request(15, [6, 8], 18, 3, 30_000, None);
        assert_eq!(queries(&legacy.build(cap).unwrap()), (39, 30));
    }

    /// The security of each level of a policy, in the order of the levels.
    fn level_security(policy: &Policy) -> Vec<Security> {
        let mut log = policy.packed_log;
        policy
            .levels()
            .iter()
            .enumerate()
            .map(|(level, geometry)| {
                let security = policy.security(&policy.params(level, log), level);
                log -= geometry.lanes_log;
                security
            })
            .collect()
    }

    /// The sum of the query stage errors of a policy, as a base-two
    /// logarithm. Floating point, as a check that does not use the code of
    /// `distinct_queries` and `repeated_queries`.
    fn query_error_log2(policy: &Policy) -> f64 {
        level_security(policy)
            .iter()
            .map(|security| {
                let agreement = security.positions - security.bad_positions;
                let stage: f64 = (0..security.queries)
                    .map(|i| {
                        let i = if policy.prep.cap_log.is_some() { 0 } else { i };
                        ((agreement - i) as f64 / (security.positions - i) as f64).log2()
                    })
                    .sum();
                2f64.powf(stage - policy.query_work as f64 + TARGET as f64)
            })
            .sum::<f64>()
            .log2()
            - TARGET as f64
    }

    /// EXPERIMENT (query bounds): the shares of the query stages sum to one
    /// or less, for each number of levels.
    #[test]
    fn the_query_shares_stay_in_the_error_budget() {
        for (shares, levels) in QUERY_SHARE_BITS.iter().zip(2..) {
            assert_eq!(shares.len(), levels);
            // The sum of `2^-bits`, in units of `2^-8`.
            let sum: usize = shares.iter().map(|&bits| 256 >> bits).sum();
            assert!(sum <= 256, "{shares:?}");
        }
        assert_eq!(QUERY_SHARE_BITS[0], [1, 1]);
    }

    /// EXPERIMENT (query bounds): the ladder form `~p-q` with a third
    /// level. Each level has its slack and its list. The sum of the three
    /// query stage errors is `2^-TARGET` or less.
    #[test]
    fn the_ladder_form_takes_a_third_level() {
        let third = |slack| Prep {
            third: Some((4, 8)),
            third_slack_log: slack,
            ..Prep::default()
        };
        // The geometry of the last proof of the line: 2^18 words.
        let legacy = Policy::compact_request(18, [6, 8], 18, 3, 170_000, None)
            .build(third(None))
            .unwrap();
        let request = Policy::compact_request(18, [6, 8], 18, 3, 170_000, Some([14, 14]));
        let policy = request.build(third(Some(14))).unwrap();
        let counts = |policy: &Policy| {
            level_security(policy)
                .iter()
                .map(|security| security.queries)
                .collect::<Vec<_>>()
        };
        assert_eq!(counts(&legacy), [39, 30, 30]);
        assert_eq!(counts(&policy), [38, 28, 28]);
        let security = level_security(&policy);
        assert_eq!(
            security
                .iter()
                .map(|security| security.positions)
                .collect::<Vec<_>>(),
            [1 << 20, 1 << 19, 1 << 15]
        );
        assert_eq!(
            security
                .iter()
                .map(|security| security.list)
                .collect::<Vec<_>>(),
            [6748, 6148, 1538]
        );
        assert_eq!(
            security
                .iter()
                .map(|security| (security.fold_work, security.batch_work))
                .collect::<Vec<_>>(),
            [(20, 13), (19, 13), (16, 11)]
        );
        assert!(query_error_log2(&policy) <= -(TARGET as f64));
        assert!(query_error_log2(&legacy) <= -(TARGET as f64));
        // One query less at a level breaks the budget of that level.
        for (level, security) in security.iter().enumerate() {
            let agreement = (security.positions - security.bad_positions) as f64;
            let bits = -(agreement / security.positions as f64).log2();
            let required = (TARGET + policy.query_share_bits(level) - policy.query_work) as f64;
            assert!(
                (security.queries - 1) as f64 * bits < required,
                "level {level}"
            );
        }
        // The frame binds the three slacks.
        let other = request.build(third(Some(10))).unwrap();
        assert_ne!(policy.frame(), other.frame());
        assert_eq!(policy.frame()[..6], [0xd2, 18, 4, 0x76, 3, 0x78]);
        assert_eq!(policy.frame()[16..18], [4, 0x78]);
        assert_eq!(other.frame()[16..18], [4, 0x38]);
        assert_eq!(legacy.frame()[16..18], [4, 8]);
        // The form needs the slack of the third level, in its range. The
        // slack needs the form.
        assert!(request.build(third(None)).is_none());
        assert!(request.build(third(Some(7))).is_none());
        assert!(request.build(third(Some(15))).is_none());
        assert!(Policy::compact_request(18, [6, 8], 18, 3, 170_000, None)
            .build(third(Some(14)))
            .is_none());
        // Two levels keep the counts of upstream.
        let two = Policy::compact_request(15, [6, 8], 18, 3, 30_000, Some([14, 10]))
            .build(Prep::default())
            .unwrap();
        assert_eq!(counts(&two), [37, 28]);
        assert!(query_error_log2(&two) <= -(TARGET as f64));
    }

    /// EXPERIMENT (query bounds): an opening in the ladder form with a
    /// third level. A verifier with another slack, or without the form,
    /// must fail.
    #[test]
    fn opens_with_a_third_level_in_the_ladder_form() {
        let third = |slack| Prep {
            third: Some((3, 5)),
            third_slack_log: slack,
            ..Prep::default()
        };
        let request = Policy::compact_request(14, [4, 5], 18, 3, 5000, Some([14, 12]));
        let new = request.build(third(Some(10))).unwrap();
        assert_eq!(new.levels().len(), 3);
        assert!(query_error_log2(&new) <= -(TARGET as f64));
        assert!(open_with(&new, &new, false).1);
        assert!(!open_with(&new, &new, true).1);
        let others = [
            request.build(third(Some(11))).unwrap(),
            Policy::compact_request(14, [4, 5], 18, 3, 5000, Some([14, 11]))
                .build(third(Some(10)))
                .unwrap(),
            Policy::compact_request(14, [4, 5], 18, 3, 5000, None)
                .build(third(None))
                .unwrap(),
            request.build(Prep::default()).unwrap(),
        ];
        for other in &others {
            assert_ne!(other.frame(), new.frame());
            assert!(!open_with(&new, other, false).1);
            assert!(!open_with(other, &new, false).1);
        }
    }

    /// EXPERIMENT (published proof size): the opening with the switch
    /// `shortwork`. Its work nonces have four bytes. A verifier with the
    /// other form must refuse the proof, and a wrong weight must fail.
    #[test]
    fn opens_with_short_work_nonces() {
        let third = |short_work| Prep {
            third: Some((3, 5)),
            third_slack_log: Some(10),
            short_work,
            ..Prep::default()
        };
        let request = Policy::compact_request(14, [4, 5], 18, 3, 5000, Some([14, 12]));
        let (long, short) = (
            request.build(third(false)).unwrap(),
            request.build(third(true)).unwrap(),
        );
        assert_ne!(long.frame(), short.frame());
        assert!(open_with(&long, &long, false).1);
        assert!(open_with(&short, &short, false).1);
        assert!(!open_with(&short, &short, true).1);
        assert!(!open_with(&short, &long, false).1);
        assert!(!open_with(&long, &short, false).1);
    }

    /// EXPERIMENT (query bounds): the ladder form with the switch `cap`.
    /// The positions repeat, so the count is the bound for independent
    /// positions. It is never below the count for distinct positions.
    #[test]
    fn the_ladder_form_counts_repeated_positions_under_a_cap() {
        let cap = Prep {
            cap_log: Some(2),
            ..Prep::default()
        };
        for (request, third) in [
            (
                Policy::compact_request(15, [6, 8], 18, 3, 30_000, Some([14, 10])),
                None,
            ),
            (
                Policy::compact_request(14, [4, 5], 18, 3, 5000, Some([14, 12])),
                Some((3, 5)),
            ),
        ] {
            let third = Prep {
                third,
                third_slack_log: third.map(|_| 10),
                ..Prep::default()
            };
            let distinct = request.build(third).unwrap();
            let repeated = request
                .build(Prep {
                    cap_log: cap.cap_log,
                    ..third
                })
                .unwrap();
            for (a, b) in level_security(&distinct)
                .iter()
                .zip(level_security(&repeated))
            {
                assert_eq!((a.bad_positions, a.list), (b.bad_positions, b.list));
                assert!(b.queries >= a.queries);
            }
            assert!(query_error_log2(&repeated) <= -(TARGET as f64));
            assert_ne!(distinct.frame(), repeated.frame());
        }
        let request = Policy::compact_request(14, [4, 5], 18, 3, 5000, Some([14, 12]));
        let plain = request.build(Prep::default()).unwrap();
        let fixed = request.build(cap).unwrap();
        let (proof, accepted) = open_with(&fixed, &fixed, false);
        assert!(accepted);
        assert_eq!(open_with(&fixed, &fixed, false).0.len(), proof.len());
        assert!(!open_with(&fixed, &fixed, true).1);
        assert!(!open_with(&plain, &fixed, false).1);
        assert!(!open_with(&fixed, &plain, false).1);
    }

    #[test]
    fn repeated_query_bound_handles_exact_thresholds_and_exhaustion() {
        assert_eq!(repeated_queries(16, 8, 1), 1);
        assert_eq!(repeated_queries(16, 8, 2), 2);
        assert_eq!(repeated_queries(16, 1, 10), 3);
        assert_eq!(repeated_queries(16, 4, 10), 5);
        assert_eq!(repeated_queries(16, 0, 10), 1);
        assert_eq!(repeated_queries(16, 16, 1), 17);
        // The count is the smallest one, but for the upward rounding.
        for (positions, agreement, bits) in [
            (1usize << 20, 131_136usize, 112usize),
            (1 << 19, 32_800, 111),
            (1 << 15, 2050, 112),
            (1 << 17, 16_392, 111),
        ] {
            let count = repeated_queries(positions, agreement, bits);
            let query_bits = -(agreement as f64 / positions as f64).log2();
            assert!(count as f64 * query_bits >= bits as f64);
            assert!((count - 1) as f64 * query_bits < bits as f64 + 1e-6);
            assert!(count >= distinct_queries(positions, agreement, bits));
        }
    }

    #[test]
    fn distinct_query_bound_handles_exact_thresholds_and_exhaustion() {
        assert_eq!(distinct_queries(16, 8, 1), 1);
        assert_eq!(distinct_queries(16, 8, 2), 2);
        assert_eq!(distinct_queries(16, 1, 10), 2);
    }

    #[test]
    fn masked_geometry_uses_the_proven_deep_budget_when_padding_is_tight() {
        let policy = Policy::new(15, [6, 7], 16, 4, Some((1 << 15) - 4 * 46)).unwrap();
        assert_eq!(policy.packed_log, 16);
        assert_eq!(policy.levels[0].lanes_log, 3);
        assert_eq!(policy.first_masked_samples, Some(5));
    }

    #[test]
    fn final_rows_reconstruct_the_same_transcript() {
        let weights = [F::ZERO, F::from_bits(11), F::from_bits(3), F::ONE];
        let values: Vec<_> = (1..=8).map(F::from_bits).collect();
        let expected = |i: usize| dot(&values[i * 4..(i + 1) * 4], &weights);
        let policy = Policy::new(10, [4, 5], 0, 4, None).unwrap();
        let mut prover = Transcript::new(&policy, Wire::Prove(Vec::new()));
        assert_eq!(
            prover.final_rows(2, &weights, false, || values.clone(), expected),
            Some(values.clone())
        );
        let Wire::Prove(encoded) = prover.wire else {
            unreachable!()
        };
        assert_eq!(encoded.len(), 6 * size_of::<F>());
        let mut verifier = Transcript::new(&policy, Wire::Verify(&encoded));
        assert_eq!(
            verifier.final_rows(2, &weights, false, || unreachable!(), expected),
            Some(values.clone())
        );
        assert!(matches!(verifier.wire, Wire::Verify([])));
        assert_eq!(prover.challenger.field(), verifier.challenger.field());
        let mut truncated = Transcript::new(&policy, Wire::Verify(&encoded[..encoded.len() - 1]));
        assert!(truncated
            .final_rows(2, &weights, false, || unreachable!(), expected)
            .is_none());
        // EXPERIMENT (verifier prep, A3): lane zero has a zero weight here.
        let mut fixed = Transcript::new(&policy, Wire::Prove(Vec::new()));
        assert!(fixed
            .final_rows(2, &weights, true, || values.clone(), expected)
            .is_none());
    }
}
