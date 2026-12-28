//! The scalar BEEP opening, with two groups of folds and a dense
//! public basis for its packed inner-product claim.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use rand::{rngs::SysRng, TryRng};

use super::commitment::{self, Code, Hash, NovelBasis, Oracle};
use crate::plonk::hinoki::{
    binary_field::{dot, equality_table, interpolate, ProductSum, F128 as F},
    transcript::Blake3Transcript,
};

mod compact_mask;

const FIELD_BITS: usize = 128;
const TARGET: usize = 128;
// Without explicit slacks the agreement fraction is sqrt(rate) + 2^-8.
const JOHNSON_SLACK_LOG: u32 = 8;
const MIN_SLACK_LOG: u8 = 8;
const MAX_SLACK_LOG: u8 = 14;
const FIRST_FOLD_LOG: usize = 4;
// The transcript frame binds both the masked and compact profile flags.
const COMPACT_MASK_FLAGS: u8 = 0b1100_0000;
const BINDING_SAMPLES: usize = 2;
const BINDING_BYTES: usize = BINDING_SAMPLES * size_of::<F>();
pub(in crate::plonk::hinoki) struct Binding {
    pub(in crate::plonk::hinoki) mixer_seed: Hash,
    pub(in crate::plonk::hinoki) values: [u8; BINDING_BYTES],
}

impl Binding {
    pub(in crate::plonk::hinoki) fn absorb(&self, transcript: &mut Blake3Transcript) {
        transcript.absorb_slice(&self.mixer_seed);
        transcript.absorb_slice(&self.values);
    }
}

#[derive(Clone, Copy, Debug)]
struct Level {
    lanes_log: usize,
    inverse_rate_log: usize,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::plonk::hinoki) struct Policy {
    packed_log: usize,
    levels: [Level; 2],
    query_work: usize,
    slack_logs: Option<[u8; 2]>,
    data_words: usize,
}

/// The rows of one codeword that an opening proof queries.
///
/// The proof sends a salt for each queried row, and the siblings of one Merkle
/// multiproof for all of them. The number of siblings depends on which rows the
/// transcript draws: rows that share a subtree share the siblings above it.
/// Rows that are spread evenly need close to the most siblings, so a proof of
/// random queries is near its greatest length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueriedRows {
    /// The number of rows of the codeword, which are the leaves of its tree.
    pub rows: usize,
    /// The number of distinct rows that the proof queries.
    pub queries: usize,
    /// The fewest siblings that a multiproof of the queries holds.
    pub min_siblings: usize,
    /// The most siblings that a multiproof of the queries holds.
    pub max_siblings: usize,
}

impl QueriedRows {
    const HASH_BYTES: usize = size_of::<Hash>();

    fn min_hashes(&self) -> usize {
        self.queries + self.min_siblings
    }

    fn max_hashes(&self) -> usize {
        self.queries + self.max_siblings
    }

    /// The length in bytes of the salts of the queried rows.
    pub fn salt_bytes(&self) -> usize {
        self.queries * Self::HASH_BYTES
    }

    /// The length in bytes of the fewest siblings of the multiproof.
    pub fn min_bytes(&self) -> usize {
        self.min_siblings * Self::HASH_BYTES
    }

    /// The length in bytes of the most siblings of the multiproof.
    pub fn max_bytes(&self) -> usize {
        self.max_siblings * Self::HASH_BYTES
    }
}

struct Security {
    positions: usize,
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
    /// The number of words of padding that a commitment adds to its data.
    pub(in crate::plonk::hinoki) const PAD_WORDS: usize = compact_mask::PAD_WORDS;

    /// Build the compact masking policy and check that its mask
    /// budget covers the number of disclosed linear functions.
    pub(in crate::plonk::hinoki) fn new(
        packed_log: usize,
        inverse_rate_logs: [usize; 2],
        query_work: usize,
        second_fold_log: usize,
        data_words: usize,
        slack_logs: Option<[u8; 2]>,
    ) -> Option<Self> {
        let packed_log =
            packed_log.max(ceil_log2(data_words.checked_add(compact_mask::PAD_WORDS)?));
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
        let policy = Self {
            packed_log,
            levels: [
                Level {
                    lanes_log: FIRST_FOLD_LOG,
                    inverse_rate_log: first,
                },
                Level {
                    lanes_log: second_fold_log,
                    inverse_rate_log: second,
                },
            ],
            query_work,
            slack_logs,
            data_words,
        };
        let initial = policy.security(&policy.initial_params(), 0);
        let next = policy.security(&policy.params(1, packed_log - FIRST_FOLD_LOG), 1);
        if initial.binding_samples(packed_log) > BINDING_SAMPLES
            || initial.queries > initial.positions
            || next.queries > next.positions
        {
            return None;
        }
        let layout = policy.mask_layout();
        let hidden_pads_per_lane =
            compact_mask::PAD_WORDS - compact_mask::PAD_WORDS.div_ceil(layout.final_lanes);
        if data_words.div_ceil(layout.final_lanes) > hidden_pads_per_lane
            || policy.view_count() > compact_mask::PAD_WORDS
        {
            return None;
        }
        Some(policy)
    }

    pub(in crate::plonk::hinoki) fn packed_words(&self) -> usize {
        1 << self.packed_log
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

    /// The length in bytes of what every opening proof sends, and the rows
    /// that each level queries.
    pub(in crate::plonk::hinoki) fn proof_len(&self) -> (usize, [QueriedRows; 2]) {
        // The binding samples are in the proof header. Each fold sends a
        // fold and a batch nonce, each level a batch and a query nonce.
        // Each transition to a new level sends its root.
        let fields = self.view_count() - BINDING_SAMPLES;
        let levels = self.levels.len();
        let folds = self.packed_log - self.final_log();
        let fixed = fields * size_of::<F>()
            + 2 * (folds + levels) * size_of::<u64>()
            + (levels - 1) * size_of::<Hash>();

        // Each queried row carries a salt. Only the multiproof sibling
        // count depends on the transcript and is checked exactly in verify.
        let mut log = self.packed_log;
        let mut level = 0;
        let rows = self.levels.map(|geometry| {
            let security = self.security(&self.params(level, log), level);
            let (min_siblings, max_siblings) =
                commitment::sibling_bounds(security.queries, security.positions);
            log -= geometry.lanes_log;
            level += 1;
            QueriedRows {
                rows: security.positions,
                queries: security.queries,
                min_siblings,
                max_siblings,
            }
        });
        (fixed, rows)
    }

    pub(in crate::plonk::hinoki) fn accepts_proof_len(&self, len: usize) -> bool {
        let (fixed, rows) = self.proof_len();
        let Some(hashes) = len.checked_sub(fixed) else {
            return false;
        };
        if !hashes.is_multiple_of(size_of::<Hash>()) {
            return false;
        }
        let min: usize = rows.iter().map(QueriedRows::min_hashes).sum();
        let max: usize = rows.iter().map(QueriedRows::max_hashes).sum();
        (min..=max).contains(&(hashes / size_of::<Hash>()))
    }

    /// The number of words that the commitment holds before its padding.
    pub(in crate::plonk::hinoki) fn data_words(&self) -> usize {
        self.data_words
    }

    fn mask_layout(&self) -> compact_mask::Layout {
        compact_mask::Layout {
            words: 1 << self.packed_log,
            active: self.data_words,
            final_lanes: 1 << (self.packed_log - self.final_log()),
        }
    }

    pub(super) fn initial_params(&self) -> Code {
        self.params(0, self.packed_log)
    }

    pub(in crate::plonk::hinoki) fn final_log(&self) -> usize {
        self.packed_log
            - self
                .levels
                .iter()
                .map(|level| level.lanes_log)
                .sum::<usize>()
    }

    pub(super) fn prepare_message(&self, words: &[F]) -> Option<(Vec<F>, Hash)> {
        let seed = random_seed()?;
        Some((self.mask_layout().mask(words, &seed)?, seed))
    }

    pub(in crate::plonk::hinoki) fn frame(&self) -> [u8; 6] {
        let mut rates = self.levels.map(|level| level.inverse_rate_log as u8);
        if let Some(logs) = self.slack_logs {
            for (rate, log) in rates.iter_mut().zip(logs) {
                // Rate logs fit in the low nibble. The high nibble binds
                // the explicit Johnson slack and selects the finite bound.
                *rate |= (1 + log - MIN_SLACK_LOG) << 4;
            }
        }
        [
            self.packed_log as u8 | COMPACT_MASK_FLAGS,
            self.query_work as u8,
            self.levels[0].lanes_log as u8,
            rates[0],
            self.levels[1].lanes_log as u8,
            rates[1],
        ]
    }

    fn bind_policy(&self, challenger: &mut Blake3Transcript, root: Hash, seed: &Hash) {
        challenger.absorb_slice(&root);
        challenger.absorb_slice(&self.frame());
        challenger.absorb_slice(&(self.data_words as u64).to_le_bytes());
        challenger.absorb_slice(seed);
    }

    fn binding_points(&self, root: Hash, seed: &Hash) -> Vec<F> {
        let mut challenger = Blake3Transcript::with_domain("Halo2 BEEP witness binding v1");
        self.bind_policy(&mut challenger, root, seed);
        challenger.fields(BINDING_SAMPLES)
    }

    /// Openings must authenticate these samples. Absorb them before the
    /// first circuit challenge so that the circuit uses one list candidate.
    pub(super) fn bind(&self, root: Hash, message: &[F], mixer_seed: Hash) -> Binding {
        let basis = NovelBasis::new(self.packed_log);
        let points = self.binding_points(root, &mixer_seed);
        let mut values = [0; BINDING_BYTES];
        for (dst, point) in values.chunks_exact_mut(16).zip(points) {
            let row = interleaved_evaluation_weights(
                &basis,
                self.packed_log,
                self.levels[0].lanes_log,
                point,
            );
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
        let (default_bad_positions, default_list) = default_johnson(positions, params.log_inv_rate);
        let (bad_positions, list) = self
            .slack_logs
            .map_or((default_bad_positions, default_list), |logs| {
                johnson(params, logs[level])
            });
        // Retain the conservative DEEP schedule when it covers the new
        // list. Each sample contributes at least FIELD_BITS - half_log bits.
        let default_sample_bits = TARGET
            + 3 * (FIELD_BITS + ceil_log2(default_list))
            + 2 * ceil_log2(default_bad_positions + 1);
        let fold_sample_bits = if self.slack_logs.is_some() {
            default_sample_bits.max(Security::minimum_fold_sample_bits(bad_positions, list))
        } else {
            default_sample_bits
        };
        let work = self.query_work;
        let queries = if self.slack_logs.is_some() {
            // Give each of the two query stages half of the target error
            // budget, using the bound for sampling without replacement.
            distinct_queries(positions, positions - bad_positions, TARGET + 1 - work)
        } else {
            independent_queries(positions, positions - bad_positions, TARGET - work) + 1
        };
        Security {
            positions,
            list,
            queries,
            fold_work: ceil_log2(bad_positions + 1 + 2 * list),
            batch_work: ceil_log2(list),
            fold_sample_bits,
        }
    }
}

/// The default threshold for rate r = 2^-l and slack s = 2^-8, in exact
/// integer arithmetic so that every platform derives the same parameters.
/// The agreement fraction is sqrt(r) + s. Returns the number of positions
/// outside it, floor((1 - sqrt(r) - s) n), and the list bound
/// ceil(1 / ((sqrt(r) + s)^2 - r)).
fn default_johnson(positions: usize, log_inv_rate: usize) -> (usize, usize) {
    let ceil_sqrt = |x: u128| {
        let root = x.isqrt();
        root + u128::from(root * root != x)
    };
    let slack = JOHNSON_SLACK_LOG;
    let rate = log_inv_rate as u32;
    let n = positions as u128;
    // Scale by 2^8, so that the irrational part is one square root.
    let root = ceil_sqrt((n * n) << (2 * slack - rate));
    let bad_positions = ((((1 << slack) - 1) * n) - root) >> slack;
    // With x = 2^9 sqrt(r), the bound is 2^16 / (x + 1), which equals
    // (2^16 x - 2^16) / (x^2 - 1) and has an integer denominator.
    let list = (ceil_sqrt(1 << (6 * slack + 2 - rate)) - (1 << (2 * slack)))
        .div_ceil((1 << (2 * slack + 2 - rate)) - 1);
    (bad_positions as usize, list as usize)
}

/// The least q for which q independent queries all land in an agreement
/// set with probability at most 2^-bits, so (agreement / positions)^q is
/// at most 2^-bits. The power is kept exactly.
fn independent_queries(positions: usize, agreement: usize, bits: usize) -> usize {
    debug_assert!(positions.is_power_of_two() && (1..positions).contains(&agreement));
    let log = positions.ilog2() as usize;
    let mut power = vec![1u64];
    let mut queries = 0;
    loop {
        queries += 1;
        let mut carry = 0;
        for limb in &mut power {
            let product = u128::from(*limb) * agreement as u128 + carry;
            *limb = product as u64;
            carry = product >> u64::BITS;
        }
        if carry != 0 {
            power.push(carry as u64);
        }
        // Compare agreement^q with positions^q / 2^bits = 2^exponent.
        let Some(exponent) = (queries * log).checked_sub(bits) else {
            continue;
        };
        let top = power.len() - 1;
        let length = u64::BITS as usize * (top + 1) - power[top].leading_zeros() as usize;
        if length <= exponent || (length == exponent + 1 && agreement.is_power_of_two()) {
            return queries;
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

pub(super) fn commit(params: Code, message: &[F]) -> Option<Oracle> {
    Some(params.commit_salted(message, random_seed()?))
}

fn random_seed() -> Option<Hash> {
    let mut seed = [0; 32];
    SysRng.try_fill_bytes(&mut seed).ok()?;
    Some(seed)
}

fn random_stream() -> Option<blake3::OutputReader> {
    Some(blake3::Hasher::new_keyed(&random_seed()?).finalize_xof())
}

fn random_field(stream: &mut blake3::OutputReader) -> F {
    let mut bytes = [0; size_of::<F>()];
    stream.fill(&mut bytes);
    F::from_bytes(bytes)
}

pub(super) fn random_fields(count: usize) -> Option<Vec<F>> {
    let mut stream = random_stream()?;
    Some((0..count).map(|_| random_field(&mut stream)).collect())
}

/// Evaluate sum_l z^l P_l(z^lanes), where P_l is the code's lane polynomial.
/// The terms from distinct lanes have distinct degrees modulo the lane count,
/// so a nonzero message gives a nonzero polynomial of degree below 2^log.
/// Each evaluation reads one point per lane polynomial.
fn interleaved_evaluation_weights(
    basis: &NovelBasis,
    log: usize,
    lanes_log: usize,
    z: F,
) -> Vec<F> {
    let lanes = 1 << lanes_log;
    let lane_point = (0..lanes_log).fold(z, |value, _| value * value);
    let mut powers = Vec::with_capacity(lanes);
    let mut power = F::ONE;
    for _ in 0..lanes {
        powers.push(power);
        power *= z;
    }
    basis
        .at(log - lanes_log, lane_point)
        .into_iter()
        .flat_map(|weight| powers.iter().map(move |&power| weight * power))
        .collect()
}

impl Security {
    fn minimum_fold_sample_bits(bad_positions: usize, list: usize) -> usize {
        // BEEP Theorem 4.6 bounds the DEEP error by
        // (|F| L)^3 * epsilon / (b+1)^2. Round the numerator's
        // logarithms up and the denominator's logarithm down.
        TARGET + 3 * (FIELD_BITS + ceil_log2(list)) - 2 * (bad_positions + 1).ilog2() as usize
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

/// One structured row that the verifier has batched into its weights but
/// not expanded: `coefficient` times the evaluation row at `point`.
///
/// The row has `1 << log` entries when it is batched. Entry i is the
/// product of the row's tensor factors at the set bits of i. The factors
/// are z, z^2, ..., z^(2^(lanes_log - 1)) for the lanes of an interleaved
/// row, followed by the novel basis factors S_0, S_1, ... at
/// z^(2^lanes_log). An ordinary novel basis row has `lanes_log` zero.
struct DeferredRow {
    point: F,
    coefficient: F,
    /// The number of folds made before the row was batched. The row takes
    /// part in the later folds only.
    depth: usize,
    log: usize,
    lanes_log: usize,
}

/// The verifier's weights, with the rows it batches kept as tensor factors.
///
/// The verifier reads its weights once, in the terminal check. Batching
/// and folding are both linear, and folding the low bit of a row of tensor
/// factors takes one factor r out of it as the scalar (1 - x) + x r. So
/// only the statement's weights have to be folded as a vector.
///
/// Let w be the weights that batching every row densely would give after
/// the folds x_0, ..., x_(d-1), and write F_x for the fold at x. Then
///
///   w = scale * base + sum_i coefficient_i * F_(x_(d-1)) ... F_(x_(a_i)) B_i
///
/// where `base` is the statement's weights after the same d folds, B_i is
/// row i as it was batched and a_i is its depth. A batch multiplies
/// `scale` and every coefficient by its first coefficient and appends its
/// rows with their own coefficients. A fold binds `base` and records x.
/// Neither step divides, so zero coefficients, points and factors need no
/// special case.
///
/// The policy fixes how many rows are batched, so a proof cannot grow
/// this state.
struct DeferredWeights {
    base: Vec<F>,
    scale: F,
    folds: Vec<F>,
    rows: Vec<DeferredRow>,
}

impl DeferredWeights {
    fn new(base: Vec<F>) -> Self {
        Self {
            base,
            scale: F::ONE,
            folds: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Replace the weights w with gamma[0] * w + sum_i gamma[i + 1] * B_i,
    /// where B_i is the row with `1 << log` entries at `points[i]`.
    fn batch(&mut self, gamma: &[F], points: &[F], log: usize, lanes_log: usize) {
        assert_eq!(self.base.len(), 1 << log);
        assert!(lanes_log <= log);
        let (&scale, coefficients) = gamma.split_first().unwrap();
        assert_eq!(coefficients.len(), points.len());
        self.scale *= scale;
        for row in &mut self.rows {
            row.coefficient *= scale;
        }
        let depth = self.folds.len();
        self.rows.extend(
            points
                .iter()
                .zip(coefficients)
                .map(|(&point, &coefficient)| DeferredRow {
                    point,
                    coefficient,
                    depth,
                    log,
                    lanes_log,
                }),
        );
    }

    fn fold(&mut self, x: F) {
        bind_low(&mut self.base, x);
        self.folds.push(x);
    }

    /// The weights that dense batching would hold at this point.
    fn weights(&self, basis: &NovelBasis) -> Vec<F> {
        let mut weights = vec![F::ZERO; self.base.len()];
        for (weight, &base) in weights.iter_mut().zip(&self.base) {
            *weight = base * self.scale;
        }
        let mut row_weights = vec![F::ZERO; weights.len()];
        for row in &self.rows {
            let folds = &self.folds[row.depth..];
            assert_eq!(weights.len(), 1 << (row.log - folds.len()));
            let lane_point = (0..row.lanes_log).fold(row.point, |z, _| z.square());
            let mut factors = core::iter::successors(Some(row.point), |z| Some(z.square()))
                .take(row.lanes_log)
                .chain(basis.factors(row.log - row.lanes_log, lane_point));
            // Each fold after the row was batched took its lowest factor.
            let mut coefficient = row.coefficient;
            for (&x, factor) in folds.iter().zip(&mut factors) {
                coefficient *= interpolate(F::ONE, factor, x);
            }
            row_weights[0] = coefficient;
            for (i, factor) in factors.enumerate() {
                let (lo, hi) = row_weights[..2 << i].split_at_mut(1 << i);
                for (&low, high) in lo.iter().zip(hi) {
                    *high = low * factor;
                }
            }
            for (weight, &value) in weights.iter_mut().zip(&row_weights) {
                *weight += value;
            }
        }
        weights
    }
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
        weights,
        target,
    } = statement;
    let weights = policy
        .mask_layout()
        .extend_weights(&weights, &binding.mixer_seed)?;
    if weights.len() != 1 << policy.packed_log {
        return None;
    }
    let basis = NovelBasis::new(policy.packed_log);
    let mut log = policy.packed_log;
    let mut params = policy.params(0, log);
    let initial = policy.security(&params, 0);
    policy.bind_policy(&mut transcript.challenger, root, &binding.mixer_seed);
    transcript.challenger.absorb_slice(&binding.values);
    transcript.challenger.absorb_slice(&context);
    for &weight in &weights {
        transcript.challenger.absorb_slice(&weight.to_bytes());
    }
    transcript.challenger.absorb_slice(&target.to_bytes());
    // The prover reads its weights during every round. The verifier only
    // needs the final folded weights, so it can keep the rows factored.
    let (mut dense, mut deferred) = if witness.is_some() {
        (Some(weights), None)
    } else {
        (None, Some(DeferredWeights::new(weights)))
    };
    let pins = policy.binding_points(root, &binding.mixer_seed);
    let pin_claims: Vec<_> = binding
        .values
        .chunks_exact(16)
        .map(|chunk| F::from_bytes(chunk.try_into().unwrap()))
        .collect();
    transcript.work(initial.batch_work, Work::Batch)?;
    let gamma = transcript.points(pins.len() + 1);
    let mut claim = gamma[0] * target + dot(&gamma[1..], &pin_claims);
    let lanes_log = policy.levels[0].lanes_log;
    if let Some(weights) = &mut dense {
        let rows: Vec<_> = pins
            .iter()
            .map(|&z| interleaved_evaluation_weights(&basis, log, lanes_log, z))
            .collect();
        batch_weights(weights, &gamma, &rows);
    }
    if let Some(weights) = &mut deferred {
        weights.batch(&gamma, &pins, log, lanes_log);
    }

    for (level, geometry) in policy.levels.iter().enumerate() {
        let security = policy.security(&params, level);
        let mut fold_point = Vec::with_capacity(geometry.lanes_log);
        for fold in 0..geometry.lanes_log {
            log -= 1;
            let initial_fold = level == 0 && fold == 0;
            let deep_lanes_log = if initial_fold {
                geometry.lanes_log - 1
            } else {
                0
            };
            let points = transcript.points(security.fold_samples(log));
            let deep_weights: Vec<_> = if dense.is_some() {
                points
                    .iter()
                    .map(|&z| {
                        if initial_fold {
                            interleaved_evaluation_weights(&basis, log, deep_lanes_log, z)
                        } else {
                            basis.at(log, z)
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let deep_evaluations = transcript.fields(2 * points.len(), || {
                let message = &witness.as_ref().unwrap().message;
                deep_weights
                    .iter()
                    .flat_map(|weights_at_point| {
                        let mut sums: [ProductSum; 2] = Default::default();
                        for (pair, &b) in message.chunks_exact(2).zip(weights_at_point) {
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
                let weights = dense.as_ref().unwrap();
                for (f, w) in message.chunks_exact(2).zip(weights.chunks_exact(2)) {
                    coefficients[0].add(f[0], w[0]);
                    coefficients[1].add(f[1] + f[0], w[1] + w[0]);
                }
                coefficients.map(ProductSum::sum).to_vec()
            })?;
            transcript.work(security.fold_work, Work::Fold)?;
            let x = transcript.challenger.field();
            if initial_fold && x == F::ZERO {
                return None;
            }
            fold_point.push(x);
            // The constant term and quadratic coefficient determine the
            // linear term through h(0) + h(1) = claim.
            claim = polynomial[0] + x * (claim + (x + F::ONE) * polynomial[1]);
            if let Some(weights) = &mut dense {
                bind_low(weights, x);
            }
            if let Some(weights) = &mut deferred {
                weights.fold(x);
            }
            if let Some(state) = &mut witness {
                bind_low(&mut state.message, x);
            }

            transcript.work(security.batch_work, Work::Batch)?;
            let gamma = transcript.points(points.len() + 1);
            claim *= gamma[0];
            for (pair, &coeff) in deep_evaluations.chunks_exact(2).zip(&gamma[1..]) {
                claim += coeff * interpolate(pair[0], pair[1], x);
            }
            if let Some(weights) = &mut dense {
                batch_weights(weights, &gamma, &deep_weights);
            }
            if let Some(weights) = &mut deferred {
                weights.batch(&gamma, &points, log, deep_lanes_log);
            }
        }

        let (next, final_message) = if level + 1 == policy.levels.len() {
            let message =
                transcript.fields(1 << log, || witness.as_ref().unwrap().message.clone())?;
            let weights = match &deferred {
                Some(weights) => weights.weights(&basis),
                None => dense.take()?,
            };
            if dot(&weights, &message) != claim {
                return None;
            }
            (None, Some(message))
        } else {
            let new_params = policy.params(level + 1, log);
            let new_security = policy.security(&new_params, level + 1);
            let new_oracle = match &witness {
                Some(state) => Some(commit(new_params, &state.message)?),
                None => None,
            };
            let new_root = transcript.hashes(1, || vec![new_oracle.as_ref().unwrap().root()])?[0];
            let pin_points = transcript.points(new_security.binding_samples(log));
            let pins: Vec<_> = if dense.is_some() {
                pin_points.iter().map(|&z| basis.at(log, z)).collect()
            } else {
                Vec::new()
            };
            let pin_claims = transcript.fields(pin_points.len(), || {
                let message = &witness.as_ref().unwrap().message;
                pins.iter().map(|row| dot(message, row)).collect()
            })?;
            (
                Some((
                    new_params,
                    new_security,
                    new_root,
                    new_oracle,
                    pin_points,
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
        let salts = transcript.hashes(indices.len(), || {
            witness.as_ref().unwrap().oracle().salts(&indices)
        })?;
        let leaf_hashes: Vec<_> = opened
            .chunks_exact(width)
            .zip(&salts)
            .map(|(row, salt)| commitment::hash_salted_leaf(row, salt))
            .collect();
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
        let (new_params, new_security, new_root, new_oracle, mut pin_points, pins, pin_claims) =
            next?;
        transcript.work(new_security.batch_work, Work::Batch)?;
        let gamma = transcript.points(1 + pin_claims.len() + indices.len());
        let (pin_coefficients, query_coefficients) = gamma[1..].split_at(pin_claims.len());
        claim = gamma[0] * claim
            + dot(pin_coefficients, &pin_claims)
            + dot(query_coefficients, &folded_queries);
        if let Some(weights) = &mut deferred {
            pin_points.extend(indices.iter().map(|&i| F::from_bits(i as u128)));
            weights.batch(&gamma, &pin_points, log, 0);
        }
        if let Some(weights) = &mut dense {
            batch_weights(weights, &gamma[..1 + pins.len()], &pins);
            for (&coeff, i) in query_coefficients.iter().zip(indices) {
                for (weight, value) in
                    weights
                        .iter_mut()
                        .zip(basis.scaled_at(log, F::from_bits(i as u128), coeff))
                {
                    *weight += value;
                }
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
        let policy = Policy::new(16, [6, 7], 18, 4, 33_427, None).unwrap();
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
        let default = Policy::new(15, [6, 8], 18, 3, 30_000, None).unwrap();
        let smaller = Policy::new(15, [6, 8], 18, 3, 30_100, Some([14, 10])).unwrap();
        assert_eq!(default.frame(), [0xcf, 18, 4, 6, 3, 8]);
        assert_eq!(smaller.frame(), [0xcf, 18, 4, 0x76, 3, 0x38]);
        assert_eq!(smaller.packed_words(), default.packed_words());
        assert_eq!(smaller.final_log(), default.final_log());
        assert_eq!(default.view_count(), 1182);
        assert_eq!(smaller.view_count(), 1136);

        let first = smaller.security(&smaller.initial_params(), 0);
        let second = smaller.security(&smaller.params(1, 11), 1);
        assert_eq!((first.queries, second.queries), (37, 28));
        // The opening carries 1,134 fields, 18 nonces, one new root and
        // 65 salts. The two trees need 15..=434 and 12..=312 siblings.
        let fixed = 1_134 * 16 + 18 * 8 + (1 + 65) * 32;
        let min = fixed + (15 + 12) * 32;
        let max = fixed + (434 + 312) * 32;
        assert!(smaller.accepts_proof_len(min));
        assert!(smaller.accepts_proof_len(max));
        for bad_len in [min - 32, min + 1, max - 1, max + 32] {
            assert!(!smaller.accepts_proof_len(bad_len));
        }
        assert_eq!((first.list, second.list), (4780, 430));
        assert_eq!((first.fold_work, second.fold_work), (17, 16));
        assert_eq!((first.batch_work, second.batch_work), (13, 9));
        assert_eq!(
            [14, 13, 12, 11].map(|log| first.fold_samples(log)),
            [6, 6, 5, 5]
        );
        assert_eq!([10, 9, 8].map(|log| second.fold_samples(log)), [5, 5, 5]);
        assert!(Policy::new(15, [6, 8], 18, 3, 30_000, Some([15, 10])).is_none());
    }

    #[test]
    fn default_threshold_and_query_count_are_exact() {
        // sqrt(1/64) + 1/256 is 33/256 of the positions.
        assert_eq!(default_johnson(1 << 17, 6), ((1 << 17) - (33 << 9), 1009));
        // An irrational square root rounds the agreement count up.
        assert_eq!(default_johnson(1 << 12, 5), (3355, 717));
        // A power-of-two fraction meets the target with equality.
        assert_eq!(independent_queries(16, 8, 5), 5);
        assert_eq!(independent_queries(16, 4, 5), 3);
        // 111 bits divided by the bits per query is 44.99993.
        assert_eq!(independent_queries(1 << 12, (1 << 12) - 3355, 111), 45);
    }

    #[test]
    fn distinct_query_bound_handles_exact_thresholds_and_exhaustion() {
        assert_eq!(distinct_queries(16, 8, 1), 1);
        assert_eq!(distinct_queries(16, 8, 2), 2);
        assert_eq!(distinct_queries(16, 1, 10), 2);
    }

    struct Stream(u64);

    impl Stream {
        fn word(&mut self) -> u64 {
            // SplitMix64.
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn random(&mut self) -> F {
            F::from_bits(u128::from(self.word()) << 64 | u128::from(self.word()))
        }

        fn field(&mut self) -> F {
            match self.word() % 8 {
                0 => F::ZERO,
                1 => F::ONE,
                _ => self.random(),
            }
        }
    }

    /// Batch `count` rows with dense rows and with deferred rows and
    /// compare every entry of the two weight vectors.
    fn batch_both(
        (dense, deferred): (&mut Vec<F>, &mut DeferredWeights),
        basis: &NovelBasis,
        stream: &mut Stream,
        count: usize,
        lanes_log: usize,
    ) {
        let log = dense.len().ilog2() as usize;
        let gamma: Vec<_> = (0..=count).map(|_| stream.field()).collect();
        let mut points: Vec<_> = (0..count).map(|_| stream.field()).collect();
        if count > 1 && stream.word().is_multiple_of(4) {
            points[0] = points[1];
        }
        let rows: Vec<_> = points
            .iter()
            .map(|&z| interleaved_evaluation_weights(basis, log, lanes_log, z))
            .collect();
        batch_weights(dense, &gamma, &rows);
        deferred.batch(&gamma, &points, log, lanes_log);
        assert_eq!(&deferred.weights(basis), dense);
    }

    fn fold_both((dense, deferred): (&mut Vec<F>, &mut DeferredWeights), basis: &NovelBasis, x: F) {
        bind_low(dense, x);
        deferred.fold(x);
        assert_eq!(&deferred.weights(basis), dense);
    }

    #[test]
    fn deferred_rows_match_dense_batching_after_every_step() {
        // Each schedule batches interleaved rows, folds twice as many times
        // as the rows have lane factors, batches ordinary rows several times
        // at one depth, and folds down to a single weight. So rows are
        // folded fewer times than they have lanes, more times, as many
        // times as they have factors, and not at all.
        let mut stream = Stream(1);
        for log in [1, 2, 5, 8, 11] {
            let basis = NovelBasis::new(log);
            for lanes_log in 0..=log.min(4) {
                for trial in 0..4 {
                    let mut dense: Vec<_> = (0..1 << log).map(|_| stream.field()).collect();
                    let mut deferred = DeferredWeights::new(dense.clone());
                    assert_eq!(deferred.weights(&basis), dense);
                    let (dense, deferred) = (&mut dense, &mut deferred);
                    batch_both((dense, deferred), &basis, &mut stream, 2, lanes_log);
                    for fold in 0..log {
                        // Zero and one are the two ends of every fold.
                        let x = match (trial, fold % 3) {
                            (1, 0) => F::ZERO,
                            (2, 1) => F::ONE,
                            _ => stream.field(),
                        };
                        fold_both((dense, deferred), &basis, x);
                        let remaining = log - fold - 1;
                        let lanes = lanes_log.saturating_sub(fold + 1).min(remaining);
                        let count = 1 + stream.word() as usize % 3;
                        batch_both((dense, deferred), &basis, &mut stream, count, lanes);
                        if fold % 2 == 1 {
                            batch_both((dense, deferred), &basis, &mut stream, 3, 0);
                            batch_both((dense, deferred), &basis, &mut stream, 1, 0);
                        }
                    }
                    assert_eq!(dense.len(), 1);
                }
            }
        }
    }

    #[test]
    fn deferred_rows_keep_zero_and_one_coefficients_points_and_folds() {
        let log = 6;
        let basis = NovelBasis::new(log);
        let values = [
            F::ZERO,
            F::ONE,
            F::from_bits(0xbeef),
            F::from_bits(u128::MAX),
        ];
        let base: Vec<_> = (1..=1 << log).map(F::from_bits).collect();
        for lanes_log in [0, 2, 3] {
            for scale in values {
                for coefficient in values {
                    for point in values {
                        for x in values {
                            let mut dense = base.clone();
                            let mut deferred = DeferredWeights::new(base.clone());
                            let gamma = [scale, coefficient, F::from_bits(5)];
                            // The same point twice in one batch.
                            let points = [point, point];
                            let rows: Vec<_> = points
                                .iter()
                                .map(|&z| interleaved_evaluation_weights(&basis, log, lanes_log, z))
                                .collect();
                            batch_weights(&mut dense, &gamma, &rows);
                            deferred.batch(&gamma, &points, log, lanes_log);
                            for x in [x, F::from_bits(9), x, x] {
                                fold_both((&mut dense, &mut deferred), &basis, x);
                            }
                            // A second batch scales the first one's rows.
                            let rows = vec![basis.at(log - 4, point)];
                            batch_weights(&mut dense, &[scale, coefficient], &rows);
                            deferred.batch(&[scale, coefficient], &[point], log - 4, 0);
                            assert_eq!(deferred.weights(&basis), dense);
                            fold_both((&mut dense, &mut deferred), &basis, x);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn basis_factors_are_the_subspace_polynomials() {
        let log = 9;
        let basis = NovelBasis::new(log);
        for point in [
            F::ZERO,
            F::ONE,
            F::from_bits(0xbeef),
            F::from_bits(u128::MAX),
        ] {
            let factors: Vec<_> = basis.factors(log, point).collect();
            let row = basis.at(log, point);
            for (i, &entry) in row.iter().enumerate() {
                let product = (0..log)
                    .filter(|bit| i >> bit & 1 == 1)
                    .fold(F::ONE, |product, bit| product * factors[bit]);
                assert_eq!(entry, product);
            }
        }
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
