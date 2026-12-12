//! The scalar BEEP opening, with two groups of folds and a dense
//! public basis for its packed inner-product claim.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::commitment::{self, Code, Hash, NovelBasis, Oracle};
use crate::plonk::bitz::{
    binary_field::{dot, equality_table, interpolate, ProductSum, F128 as F},
    transcript::Blake3Transcript,
};

mod compact_mask;
mod witness_masking;

#[cfg(test)]
pub(in crate::plonk::bitz) use witness_masking::with_test_seeds;

const FIELD_BITS: usize = 128;
const TARGET: usize = 128;
const JOHNSON_SLACK: f64 = 1.0 / 256.0;
const MIN_SLACK_LOG: u8 = 8;
const MAX_SLACK_LOG: u8 = 14;
const FIRST_FOLD_LOG: usize = 4;
const BINDING_SAMPLES: usize = 2;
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

#[derive(Clone, Copy, Debug)]
pub(in crate::plonk::bitz) struct Policy {
    packed_log: usize,
    levels: [Level; 2],
    query_work: usize,
    slack_logs: Option<[u8; 2]>,
    active_words: Option<usize>,
    compact_mask: bool,
    first_masked_samples: Option<usize>,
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

impl Policy {
    pub(in crate::plonk::bitz) fn new(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: Option<usize>,
    ) -> Option<Self> {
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
                    None,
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
                None,
            )
        }
    }

    /// Select the compact masking profile and check that its mask
    /// budget covers the number of disclosed linear functions.
    pub(in crate::plonk::bitz) fn new_compact(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        active_words: usize,
        slack_logs: Option<[u8; 2]>,
    ) -> Option<Self> {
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
            slack_logs,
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
        Self::new_compact(
            packed_log,
            self.levels.map(|level| level.inverse_rate_log),
            self.query_work,
            self.levels[1].lanes_log,
            active_words,
            self.slack_logs,
        )
    }

    fn view_count(&self) -> usize {
        let mut log = self.packed_log;
        let mut views = BINDING_SAMPLES;
        for (level, geometry) in self.levels.iter().enumerate() {
            let params = self.params(level, log);
            let security = self.security(&params, level);
            for _ in 0..geometry.lanes_log {
                log -= 1;
                views += 2 * security.fold_samples(log) + 2;
            }
            let final_level = level + 1 == self.levels.len();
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

    fn at_geometry(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        first_fold_log: usize,
        second_fold_log: usize,
        active_words: Option<usize>,
        compact_mask: bool,
        slack_logs: Option<[u8; 2]>,
    ) -> Option<Self> {
        let [first, second] = inverse_rate_logs;
        if !(10..=18).contains(&packed_log)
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
            ],
            query_work,
            slack_logs,
            active_words,
            compact_mask,
            first_masked_samples: None,
        };
        let initial = policy.security(&policy.initial_params(), 0);
        let next = policy.security(&policy.params(1, packed_log - first_fold_log), 1);
        if initial.binding_samples(packed_log) > BINDING_SAMPLES
            || initial.queries > initial.positions
            || next.queries > next.positions
        {
            return None;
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

    pub(in crate::plonk::bitz) fn final_log(&self) -> usize {
        self.packed_log
            - self
                .levels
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
        } else {
            Some(params.commit(message))
        }
    }

    pub(in crate::plonk::bitz) fn frame(&self) -> [u8; 6] {
        let mut rates = self.levels.map(|level| level.inverse_rate_log as u8);
        if let Some(logs) = self.slack_logs {
            for (rate, log) in rates.iter_mut().zip(logs) {
                // Rate logs fit in the low nibble. The high nibble binds
                // the explicit Johnson slack and selects the finite bound.
                *rate |= (1 + log - MIN_SLACK_LOG) << 4;
            }
        }
        [
            self.packed_log as u8
                | (u8::from(self.active_words.is_some()) << 7)
                | (u8::from(self.compact_mask) << 6),
            self.query_work as u8,
            self.levels[0].lanes_log as u8,
            rates[0],
            self.levels[1].lanes_log as u8,
            rates[1],
        ]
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
        let mut challenger = Blake3Transcript::with_domain("Halo2 BEEP witness binding v1");
        self.bind_policy(&mut challenger, root, seed);
        challenger
            .fields(BINDING_SAMPLES)
            .into_iter()
            .map(|z| {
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
        }
    }

    fn security(&self, params: &Code, level: usize) -> Security {
        let positions = params.positions();
        let rate = 2.0f64.powi(-(params.log_inv_rate as i32));
        let agreement = rate.sqrt() + JOHNSON_SLACK;
        let legacy_bad_positions = ((1.0 - agreement) * positions as f64).floor() as usize;
        let legacy_list = (1.0 / (agreement * agreement - rate)).ceil() as usize;
        let (bad_positions, list) = self
            .slack_logs
            .map_or((legacy_bad_positions, legacy_list), |logs| {
                johnson(params, logs[level])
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
            // Give each of the two query stages half of the target error
            // budget, using the bound for sampling without replacement.
            distinct_queries(positions, positions - bad_positions, TARGET + 1 - work)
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
}

enum Work {
    Fold,
    Batch,
    Query,
}

impl<'a> Transcript<'a> {
    fn new(wire: Wire<'a>) -> Self {
        Self {
            challenger: Blake3Transcript::with_domain("Halo2 BEEP opening v1"),
            wire,
            grinding: None,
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
        let bytes = self.fixed(len, || produce().into_iter().map(F::to_bytes).collect())?;
        let values: Vec<_> = bytes.iter().copied().map(F::from_bytes).collect();
        for &value in &values {
            self.challenger.absorb_slice(&value.to_bytes());
        }
        Some(values)
    }

    /// The revealed terminal polynomial fixes one linear combination of
    /// each queried row. Omit one lane with nonzero weight on the wire and
    /// absorb the full reconstructed row in both transcript directions.
    fn final_rows(
        &mut self,
        count: usize,
        fold_basis: &[F],
        produce: impl FnOnce() -> Vec<F>,
        expected: impl Fn(usize) -> F,
    ) -> Option<Vec<F>> {
        let width = fold_basis.len();
        let omitted = fold_basis.iter().position(|&weight| weight != F::ZERO)?;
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
        for &value in &values {
            self.challenger.absorb_slice(&value.to_bytes());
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
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let start = self.grinding.is_some().then(Instant::now);
                let nonce = self.challenger.grind(bits as u32);
                if let (Some(start), Some(grinding)) = (start, &mut self.grinding) {
                    grinding[phase as usize] += start.elapsed();
                }
                bytes.extend_from_slice(&nonce.to_le_bytes());
                Some(())
            }
            Wire::Verify(bytes) => {
                let (prefix, rest) = bytes.split_at_checked(8)?;
                *bytes = rest;
                let nonce = u64::from_le_bytes(prefix.try_into().ok()?);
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
            indices.insert(self.challenger.field().bits() as usize & (positions - 1));
        }
        indices.into_iter().collect()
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
    for &weight in &weights {
        transcript.challenger.absorb_slice(&weight.to_bytes());
    }
    transcript.challenger.absorb_slice(&target.to_bytes());
    let pins = policy.binding_rows(root, &basis, binding.mixer_seed.as_ref());
    let pin_claims: Vec<_> = binding
        .values
        .chunks_exact(16)
        .map(|chunk| F::from_bytes(chunk.try_into().unwrap()))
        .collect();
    transcript.work(initial.batch_work, Work::Batch)?;
    let gamma = transcript.points(pins.len() + 1);
    let mut claim = gamma[0] * target + dot(&gamma[1..], &pin_claims);
    batch_weights(&mut weights, &gamma, &pins);

    for (level, geometry) in policy.levels.iter().enumerate() {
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
            let polynomial = transcript.fields(2, || {
                let message = &witness.as_ref().unwrap().message;
                let mut coefficients: [ProductSum; 2] = Default::default();
                for (f, w) in message.chunks_exact(2).zip(weights.chunks_exact(2)) {
                    coefficients[0].add(f[0], w[0]);
                    coefficients[1].add(f[1] + f[0], w[1] + w[0]);
                }
                coefficients.map(ProductSum::sum).to_vec()
            })?;
            transcript.work(security.fold_work, Work::Fold)?;
            let x = transcript.challenger.field();
            if first_masked_fold && x == F::ZERO {
                return None;
            }
            fold_point.push(x);
            // The constant term and quadratic coefficient determine the
            // linear term through h(0) + h(1) = claim.
            claim = polynomial[0] + x * (claim + (x + F::ONE) * polynomial[1]);
            bind_low(&mut weights, x);
            if let Some(state) = &mut witness {
                bind_low(&mut state.message, x);
            }

            transcript.work(security.batch_work, Work::Batch)?;
            let gamma = transcript.points(evaders.len() + 1);
            claim *= gamma[0];
            for (pair, &coeff) in answers.chunks_exact(2).zip(&gamma[1..]) {
                claim += coeff * interpolate(pair[0], pair[1], x);
            }
            batch_weights(&mut weights, &gamma, &evaders);
        }

        let (next, final_message) = if level + 1 == policy.levels.len() {
            let message =
                transcript.fields(1 << log, || witness.as_ref().unwrap().message.clone())?;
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
                .map(|z| basis.at(log, z))
                .collect();
            let pin_claims = transcript.fields(pins.len(), || {
                let message = &witness.as_ref().unwrap().message;
                pins.iter().map(|row| dot(message, row)).collect()
            })?;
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
        let indices = transcript.positions(security.queries, security.positions);
        let width = params.lanes();
        let fold_basis = equality_table(&fold_point);
        let query_values = || witness.as_ref().unwrap().oracle().rows(&indices);
        let opened = if let Some(message) = &final_message {
            transcript.final_rows(security.queries, &fold_basis, query_values, |j| {
                dot(message, &basis.at(log, F::from_bits(indices[j] as u128)))
            })?
        } else {
            transcript.fields(security.queries * width, query_values)?
        };
        let hash_count = commitment::sibling_count(&indices, security.positions);
        let siblings = transcript.hashes(hash_count, || {
            witness.as_ref().unwrap().oracle().open(&indices)
        })?;
        let leaf_hashes: Vec<_> = if policy.active_words.is_some() {
            let salts = transcript.hashes(indices.len(), || {
                witness.as_ref().unwrap().oracle().salts(&indices)
            })?;
            opened
                .chunks_exact(width)
                .zip(&salts)
                .map(|(row, salt)| commitment::hash_salted_leaf(row, salt))
                .collect()
        } else {
            opened
                .chunks_exact(width)
                .map(commitment::hash_leaf)
                .collect()
        };
        if !commitment::verify(root, security.positions, &indices, &leaf_hashes, &siblings) {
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
        let gamma = transcript.points(1 + pin_claims.len() + indices.len());
        let (pin_coefficients, query_coefficients) = gamma[1..].split_at(pin_claims.len());
        claim = gamma[0] * claim
            + dot(pin_coefficients, &pin_claims)
            + dot(query_coefficients, &folded_queries);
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
    let mut transcript = Transcript::new(Wire::Prove(Vec::new()));
    transcript.grinding = start.map(|_| [Duration::ZERO; 3]);
    prove_or_verify(policy, claim, &mut transcript, Some(witness))?;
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

pub(super) fn verify(policy: &Policy, claim: PackedClaim<'_>, proof: &[u8]) -> bool {
    let mut transcript = Transcript::new(Wire::Verify(proof));
    prove_or_verify(policy, claim, &mut transcript, None).is_some()
        && matches!(transcript.wire, Wire::Verify([]))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut prover = Transcript::new(Wire::Prove(Vec::new()));
        assert_eq!(
            prover.final_rows(2, &weights, || values.clone(), expected),
            Some(values.clone())
        );
        let Wire::Prove(encoded) = prover.wire else {
            unreachable!()
        };
        assert_eq!(encoded.len(), 6 * size_of::<F>());
        let mut verifier = Transcript::new(Wire::Verify(&encoded));
        assert_eq!(
            verifier.final_rows(2, &weights, || unreachable!(), expected),
            Some(values.clone())
        );
        assert!(matches!(verifier.wire, Wire::Verify([])));
        assert_eq!(prover.challenger.field(), verifier.challenger.field());
        let mut truncated = Transcript::new(Wire::Verify(&encoded[..encoded.len() - 1]));
        assert!(truncated
            .final_rows(2, &weights, || unreachable!(), expected)
            .is_none());
    }
}
