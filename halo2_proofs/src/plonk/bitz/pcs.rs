//! The BitZ reduction authenticates the integer folds with GKR. The
//! arithmetic and binary circuit claims share one BEEP opening.

mod beep;
mod commitment;
pub(super) mod deferred;
pub(super) mod fp64_opening;
mod gkr;
pub(super) mod integer_folds;
pub(super) mod masked_pallas_folds;
mod prime_fingerprints;
pub(super) mod recursion_api;
mod ring_switch;
mod sparse_lift;
mod trace_packing;

use pasta_curves::pallas::Base as Fp;

#[cfg(test)]
pub(in crate::plonk::bitz) use self::beep::FIXED_SEED;
pub(super) use self::beep::{Binding, Policy};
pub(super) use self::gkr::transcript_masks::{
    Affine as MaskedValue, Layout as CircuitMasks, State as MaskState,
};
#[cfg(test)]
pub(in crate::plonk::bitz) use self::ring_switch::LAZY_CLAIMS;
#[cfg(test)]
pub(super) use self::ring_switch::UNCHECKED_PROVER as UNCHECKED_BIT_CLAIM;
pub(super) use self::sparse_lift::SparseLift;
use self::{
    beep::PackedClaim,
    commitment::{Hash, Oracle},
    integer_folds::{integer_reduction, recompose},
};

use super::{
    binary_field::{dot, equality_table, interpolate, ProductSum, F128 as F},
    circuit::relation::Packed,
    transcript::Blake3Transcript,
};

pub(super) const ARITHMETIC_FOLDS: usize = 3;
pub(super) const OPENING_RADIX: u128 = 1 << 86;
const FOLD_LOG: usize = 2;
const FOLD_LANES: usize = 1 << FOLD_LOG;
const PACKING_LOG: usize = 7;
// This domain string is part of the transcript of existing fp64 proofs.
const FP64_REDUCTION_DOMAIN: &str = "Halo2 BitZ Akita reduction v1";

#[derive(Clone, Copy)]
pub(super) struct Shape {
    rows_log: usize,
    columns_log: usize,
}

impl Shape {
    pub(super) fn new(rows_log: usize, columns_log: usize) -> Option<Self> {
        // The integer lifts must fit strictly inside the group order.
        let rows = 1usize.checked_shl(rows_log.try_into().ok()?)?;
        // EXPERIMENT (verifier prep, A6): the old limit was 25. The lift
        // needs only the bound on the rows below. BEEP has its own limit.
        (rows_log >= PACKING_LOG
            && rows_log.checked_add(columns_log)? <= 27
            && (rows as u128).checked_mul(OPENING_RADIX - 1)? < u128::MAX)
            .then_some(Self {
                rows_log,
                columns_log,
            })
    }

    pub(super) fn log_rows(self) -> usize {
        self.rows_log
    }

    pub(super) fn log_bits(self) -> usize {
        self.rows_log + self.columns_log
    }

    pub(super) fn log_packed_len(self) -> usize {
        self.log_bits() - PACKING_LOG
    }

    pub(super) fn rows(self) -> usize {
        1 << self.rows_log
    }

    pub(super) fn columns(self) -> usize {
        1 << self.columns_log
    }

    fn frame(self) -> [u8; 2] {
        [self.rows_log as u8, self.columns_log as u8]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Root(pub(super) Hash);

type Weights = (Vec<F>, Vec<F>);
pub(super) type RowExponents = [Vec<u128>; ARITHMETIC_FOLDS];

pub(super) struct ArithmeticClaim<'a> {
    pub(super) rows: &'a RowExponents,
    pub(super) columns: &'a [Fp],
    pub(super) value: Fp,
    pub(super) pallas_masks: &'a [Fp],
}

pub(super) struct SumClaimGf {
    terms: Vec<Weights>,
    target: F,
    pub(super) mask_weights: Vec<F>,
    /// EXPERIMENT (prover memory): the row weights of the terms that have
    /// no rows yet. Only a claim of the prover has this part.
    lazy: Option<LazyRows>,
}

/// EXPERIMENT (prover memory): the number of rounds of the ring switch that
/// the prover runs on sums, with no table of the row weights.
pub(super) const LAZY_ROUNDS: usize = 3;
pub(super) const LAZY_SIZE: usize = 1 << LAZY_ROUNDS;
/// The bits of a word of the product rows.
const WORD_BITS: usize = 128;

/// EXPERIMENT (prover memory): a second run of one projection, into the
/// folded rows. It receives the binary circuit and the place of its first
/// bit on the grid.
pub(super) type Replay = Box<dyn Fn(&super::BinaryCircuit, usize, &mut LowRows) -> Option<()>>;

/// EXPERIMENT (prover memory): the row weights of a claim, with no table
/// of 16 bytes for each witness bit.
///
/// The sumcheck of the ring switch is on `sum_b weight(b) * witness(b)`.
/// Its first rounds bind the low coordinates of the row index. A round
/// message is a sum that is linear in the weights. So a projection adds
/// each weight at once to a sum: `sums[a][v]` holds the weights of the
/// bits whose row index has the low part `a`, and whose group of
/// `LAZY_SIZE` witness bits has the value `v`. These sums give the
/// messages of the first `LAZY_ROUNDS` rounds. Then the prover runs each
/// projection one more time (`replays`), into rows that are bound at the
/// challenges of these rounds. These rows are `LAZY_SIZE` times shorter.
pub(super) struct LazyRows {
    /// A copy of the witness words of the grid.
    witness: Vec<u64>,
    /// `sums[(a << LAZY_SIZE) | v]`, see above.
    sums: Vec<F>,
    /// The column weight of each term of these rows.
    scale: F,
    replays: Vec<Replay>,
}

impl LazyRows {
    fn new(witness: &Packed) -> Self {
        Self {
            witness: witness.words.clone(),
            sums: vec![F::ZERO; LAZY_SIZE << LAZY_SIZE],
            scale: F::ONE,
            replays: Vec::new(),
        }
    }

    /// Add `weight` to the weight of one bit of the grid.
    #[inline]
    pub(super) fn add(&mut self, bit: usize, weight: F) -> Option<()> {
        let index = self.index(bit)?;
        self.sums[index] += weight;
        Some(())
    }

    /// The place of the sum of one bit of the grid, in a table of the
    /// size of the sums (`table`).
    #[inline]
    pub(super) fn index(&self, bit: usize) -> Option<usize> {
        // A row count is a multiple of 64, so the low bits of the row
        // index are the low bits of the bit index.
        let group = (bit % 64) & !(LAZY_SIZE - 1);
        let value = (*self.witness.get(bit / 64)? >> group) as usize & ((1 << LAZY_SIZE) - 1);
        Some(((bit & (LAZY_SIZE - 1)) << LAZY_SIZE) | value)
    }

    /// A zero table of the size of the sums. A projection can sum the
    /// weights that share a factor here, and add them with `add_table`.
    pub(super) fn table(&self) -> Vec<F> {
        vec![F::ZERO; self.sums.len()]
    }

    /// Add `factor * table[i]` to each sum.
    pub(super) fn add_table(&mut self, table: &[F], factor: F) {
        for (sum, &value) in self.sums.iter_mut().zip(table) {
            *sum += factor * value;
        }
    }

    /// Keep the second run of a projection.
    pub(super) fn record(&mut self, replay: Replay) {
        self.replays.push(replay);
    }

    /// Run each projection one more time, into the folded rows.
    fn replay(
        &self,
        relation: &super::BinaryCircuit,
        start: usize,
        rows: &mut LowRows,
    ) -> Option<()> {
        let trace = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
        for (index, replay) in self.replays.iter().enumerate() {
            let begin = std::time::Instant::now();
            replay(relation, start, rows)?;
            if trace {
                eprintln!(
                    "    lazy_rows replay={index} ms={:.3}",
                    begin.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        Some(())
    }

    /// `m[a][b]`: the sum of `weight(a, h) * witness(b, h)` over the high
    /// parts `h` of the bit index, as a square of `LAZY_SIZE` entries.
    fn products(&self) -> Vec<F> {
        let mut products = vec![F::ZERO; LAZY_SIZE * LAZY_SIZE];
        for (a, sums) in self.sums.chunks_exact(1 << LAZY_SIZE).enumerate() {
            for (value, &sum) in sums.iter().enumerate() {
                for b in (0..LAZY_SIZE).filter(|b| value >> b & 1 != 0) {
                    products[a * LAZY_SIZE + b] += sum;
                }
            }
        }
        products
    }
}

/// EXPERIMENT (prover memory): the messages of the first rounds from the
/// sums of `LazyRows`.
struct LazyRounds {
    /// `m[a * size + b]` for the coordinates that are not bound.
    products: Vec<F>,
    size: usize,
    scale: F,
}

impl LazyRounds {
    fn new(rows: &LazyRows) -> Self {
        Self {
            products: rows.products(),
            size: LAZY_SIZE,
            scale: rows.scale,
        }
    }

    /// The message of a round: the sum at zero, and the coefficient of
    /// the square. The table form computes the same two sums.
    fn round(&self) -> [F; 2] {
        let at = |a: usize, b: usize| self.products[a * self.size + b];
        let mut endpoint = F::ZERO;
        let mut quadratic = F::ZERO;
        for rest in (0..self.size).step_by(2) {
            endpoint += at(rest, rest);
            quadratic +=
                at(rest, rest) + at(rest, rest | 1) + at(rest | 1, rest) + at(rest | 1, rest | 1);
        }
        [endpoint * self.scale, quadratic * self.scale]
    }

    /// Bind the lowest coordinate of the weights and of the witness.
    fn bind(&mut self, x: F) {
        let half = self.size / 2;
        let at = |a: usize, b: usize| self.products[a * self.size + b];
        let mut next = vec![F::ZERO; half * half];
        for c in 0..half {
            for d in 0..half {
                let low = interpolate(at(2 * c, 2 * d), at(2 * c, 2 * d + 1), x);
                let high = interpolate(at(2 * c + 1, 2 * d), at(2 * c + 1, 2 * d + 1), x);
                next[c * half + d] = interpolate(low, high, x);
            }
        }
        self.products = next;
        self.size = half;
    }
}

/// EXPERIMENT (prover memory): the rows of the lazy terms after the first
/// `LAZY_ROUNDS` rounds. A second run of a projection writes here.
///
/// An entry of the rows holds the weights of one group of `LAZY_SIZE` bits:
/// the bits `LAZY_SIZE * g + a` for the low parts `a`. The weight of a bit
/// goes to its entry times `low[a]`. A row count is a multiple of
/// `LAZY_SIZE`, so a group is in one column.
pub(super) struct LowRows {
    /// The rows of each column of the grid. A column with no lazy term
    /// has no rows.
    rows: Vec<Vec<F>>,
    row_log: usize,
    /// The weight of each low part of a row index at the challenges.
    low: [F; LAZY_SIZE],
    /// For a word (`add_word`) whose first bit has the low part `o`:
    /// `head[o]` is the sum of `X^(a - o) * low[a]` for `a >= o`, the
    /// factor of the first group of the word.
    head: [F; LAZY_SIZE],
    /// `whole[o]` is `X^(LAZY_SIZE - o)` times the sum of `X^a * low[a]`
    /// for each `a`: the factor of the second group of the word.
    whole: [F; LAZY_SIZE],
    /// `tail[o]` is `X^(WORD_BITS - o)` times the sum of `X^a * low[a]`
    /// for `a < o`: the factor of the last group, which exists for `o > 0`.
    tail: [F; LAZY_SIZE],
}

/// Multiply by `X^LAZY_SIZE` (one byte) in the field of `binary_field.rs`.
#[inline(always)]
fn times_x_byte(value: F) -> F {
    let bits = value.bits();
    // `X^128 = X^7 + X^2 + X + 1`: the top byte comes back four times.
    let top = bits >> (WORD_BITS - LAZY_SIZE);
    F::from_bits((bits << LAZY_SIZE) ^ top ^ (top << 1) ^ (top << 2) ^ (top << 7))
}

impl LowRows {
    /// Zero rows for the given columns, to bind at `point`.
    fn new(
        shape: Shape,
        columns: impl Iterator<Item = Option<usize>>,
        point: &[F],
    ) -> Option<Self> {
        if point.len() != LAZY_ROUNDS {
            return None;
        }
        let mut rows = vec![Vec::new(); shape.columns()];
        for column in columns {
            *rows.get_mut(column?)? = vec![F::ZERO; shape.rows() >> LAZY_ROUNDS];
        }
        // `interpolate(low, high, x)` is `(1 + x) * low + x * high`.
        let low: [F; LAZY_SIZE] = std::array::from_fn(|a| {
            point.iter().enumerate().fold(F::ONE, |weight, (i, &x)| {
                weight * if a >> i & 1 != 0 { x } else { x + F::ONE }
            })
        });
        // The sum of `X^(a - from) * low[a]` for `a` in `from..to`.
        let span = |from: usize, to: usize| {
            (from..to).fold(F::ZERO, |sum, a| {
                sum + F::from_bits(1 << (a - from)) * low[a]
            })
        };
        let head = std::array::from_fn(|o| span(o, LAZY_SIZE));
        let whole = std::array::from_fn(|o| F::from_bits(1 << (LAZY_SIZE - o)) * head[0]);
        // For `o = 0` the word has no last group.
        let tail = std::array::from_fn(|o| match o {
            0 => F::ZERO,
            _ => F::from_bits(1 << (WORD_BITS - o)) * span(0, o),
        });
        Some(Self {
            rows,
            row_log: shape.log_rows(),
            low,
            head,
            whole,
            tail,
        })
    }

    /// The weight of each low part of a row index.
    pub(super) fn low(&self) -> &[F; LAZY_SIZE] {
        &self.low
    }

    /// Add `value` to the entry of the group `group` of the grid: the
    /// bits `LAZY_SIZE * group + a`. The value holds the factor `low[a]`
    /// of each of its bits already.
    #[inline]
    pub(super) fn add_group(&mut self, group: usize, value: F) -> Option<()> {
        let group_log = self.row_log - LAZY_ROUNDS;
        *self
            .rows
            .get_mut(group >> group_log)?
            .get_mut(group & ((1 << group_log) - 1))? += value;
        Some(())
    }

    /// Add `weight * X^i` to the weight of the bit `first + i`, for the
    /// bits of one word. This is `add` for each bit, with three products
    /// in place of `WORD_BITS` products: the bits of one group share the
    /// factor `weight * X^(8 j - o)`.
    pub(super) fn add_word(&mut self, first: usize, weight: F) -> Option<()> {
        let o = first & (LAZY_SIZE - 1);
        let group = first >> LAZY_ROUNDS;
        // The bits `i < LAZY_SIZE - o`.
        self.add_group(group, weight * self.head[o])?;
        // The groups that the word covers whole: bit `i = 8 j - o + a`.
        let mut value = weight * self.whole[o];
        for j in 1..WORD_BITS / LAZY_SIZE {
            self.add_group(group + j, value)?;
            value = times_x_byte(value);
        }
        // The bits `i >= WORD_BITS - o`.
        if o != 0 {
            self.add_group(group + WORD_BITS / LAZY_SIZE, weight * self.tail[o])?;
        }
        Some(())
    }

    /// Add `scale * weights[i]` to the weight of the bit `first + i`, for
    /// each run `(first, scale)`. This is `add` for each bit of each run.
    /// The runs share the weights, so the sum of `weights[i] * low[a]`
    /// over the bits of a group is made one time for each low part of a
    /// first bit. A run then costs one product for each group.
    pub(super) fn add_runs(
        &mut self,
        runs: impl Iterator<Item = (usize, F)>,
        weights: &[F],
    ) -> Option<()> {
        let mut folded: [Option<Vec<F>>; LAZY_SIZE] = Default::default();
        for (first, scale) in runs {
            let o = first & (LAZY_SIZE - 1);
            let groups = folded[o].get_or_insert_with(|| self.fold_run(o, weights));
            let group = first >> LAZY_ROUNDS;
            let group_log = self.row_log - LAZY_ROUNDS;
            for (j, &value) in groups.iter().enumerate() {
                let at = group + j;
                *self
                    .rows
                    .get_mut(at >> group_log)?
                    .get_mut(at & ((1 << group_log) - 1))? += scale * value;
            }
        }
        Some(())
    }

    /// For a run whose first bit has the low part `o`: the sum of
    /// `weights[i] * low[a]` over the bits of each group of the run.
    fn fold_run(&self, o: usize, weights: &[F]) -> Vec<F> {
        let (first, rest) = weights.split_at((LAZY_SIZE - o).min(weights.len()));
        let dot = |weights: &[F], low: &[F]| {
            let mut sum = ProductSum::default();
            for (&weight, &low) in weights.iter().zip(low) {
                sum.add(weight, low);
            }
            sum.sum()
        };
        std::iter::once(dot(first, &self.low[o..]))
            .chain(rest.chunks(LAZY_SIZE).map(|group| dot(group, &self.low)))
            .collect()
    }

    /// Take the rows of one column.
    fn take(&mut self, column: usize) -> Option<Vec<F>> {
        let rows = std::mem::take(self.rows.get_mut(column)?);
        (!rows.is_empty()).then_some(rows)
    }

    /// Add `weight` to the weight of one bit of the grid.
    #[inline]
    pub(super) fn add(&mut self, bit: usize, weight: F) -> Option<()> {
        let row = bit & ((1 << self.row_log) - 1);
        *self
            .rows
            .get_mut(bit >> self.row_log)?
            .get_mut(row >> LAZY_ROUNDS)? += weight * self.low[row & (LAZY_SIZE - 1)];
        Some(())
    }
}

impl SumClaimGf {
    pub(super) fn new(shape: Shape, terms: Vec<Weights>, target: F) -> Option<Self> {
        (!terms.is_empty()
            && terms
                .iter()
                .all(|(rows, cols)| rows.len() == shape.rows() && cols.len() == shape.columns()))
        .then_some(Self {
            terms,
            target,
            mask_weights: Vec::new(),
            lazy: None,
        })
    }

    /// EXPERIMENT (prover memory): a claim of the prover with one term for
    /// each column of `columns`, and no rows. See `LazyRows`.
    pub(super) fn lazy(
        shape: Shape,
        columns: std::ops::Range<usize>,
        target: F,
        witness: &Packed,
    ) -> Option<Self> {
        if !Self::lazy_fits(shape, &columns, witness) {
            return None;
        }
        let terms = columns
            .map(|column| {
                let mut unit = vec![F::ZERO; shape.columns()];
                unit[column] = F::ONE;
                (Vec::new(), unit)
            })
            .collect();
        Some(Self {
            terms,
            target,
            mask_weights: Vec::new(),
            lazy: Some(LazyRows::new(witness)),
        })
    }

    /// EXPERIMENT (prover memory): whether `lazy` gives a claim for these
    /// columns and this witness. A prover keeps the rows when it does not.
    pub(super) fn lazy_fits(
        shape: Shape,
        columns: &std::ops::Range<usize>,
        witness: &Packed,
    ) -> bool {
        !columns.is_empty()
            && columns.end <= shape.columns()
            && shape.log_rows() >= 6
            && witness.words.len() >= (1usize << shape.log_bits()) / 64
    }

    /// EXPERIMENT (prover memory): the target, and the place of the row
    /// weights: the lazy rows, or the rows of the unit columns.
    #[allow(clippy::type_complexity)]
    pub(super) fn places(&mut self) -> (Result<&mut LazyRows, Vec<Option<&mut [F]>>>, &mut F) {
        if self.lazy.is_some() {
            let Self { lazy, target, .. } = self;
            match lazy {
                Some(lazy) => (Ok(lazy), target),
                None => unreachable!("the claim has lazy rows"),
            }
        } else {
            let (columns, target) = self.unit_columns();
            (Err(columns), target)
        }
    }

    /// EXPERIMENT (prover memory): the lazy rows of a claim of the prover.
    pub(super) fn lazy_rows(&mut self) -> Option<&mut LazyRows> {
        self.lazy.as_mut()
    }

    /// Whether these witness bits satisfy the claim. Mask terms are not included.
    #[cfg(test)]
    pub(super) fn holds(&self, witness: &Packed) -> bool {
        let mut sum = F::ZERO;
        for (rows, columns) in &self.terms {
            for (column, &weight) in columns.iter().enumerate() {
                for (row, &coefficient) in rows.iter().enumerate() {
                    if witness.bit(column * rows.len() + row) {
                        sum += weight * coefficient;
                    }
                }
            }
        }
        sum == self.target
    }

    /// EXPERIMENT (GF rows): give the target and, for each column, the row
    /// weights of the first term that covers only this column with the
    /// column weight one. Another stage can add a claim on these bits.
    pub(super) fn unit_columns(&mut self) -> (Vec<Option<&mut [F]>>, &mut F) {
        let width = self.terms.first().map_or(0, |(_, columns)| columns.len());
        let mut rows: Vec<Option<&mut [F]>> = (0..width).map(|_| None).collect();
        for (weights, columns) in &mut self.terms {
            let mut nonzero = columns.iter().enumerate().filter(|(_, w)| **w != F::ZERO);
            if let (Some((column, weight)), None) = (nonzero.next(), nonzero.next()) {
                if *weight == F::ONE && rows[column].is_none() {
                    rows[column] = Some(weights);
                }
            }
        }
        (rows, &mut self.target)
    }
}

pub(super) struct PairedProof {
    pub(super) reduction: Vec<u8>,
    pub(super) opening: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) struct BinaryMasks {
    witness_words: usize,
    rounds: usize,
    gkr: Option<gkr::MaskLayout>,
    circuit: Option<CircuitMasks>,
    /// EXPERIMENT (masked last proof): the masks of the product rows.
    rows: Option<CircuitMasks>,
    /// EXPERIMENT (masked last proof): the masks of the exponent rows.
    exps: Option<CircuitMasks>,
    /// EXPERIMENT (masked last proof): the masks of the Keccak GKR.
    keccak: Option<super::proof::keccak::masked::Layout>,
    private_folds: Option<masked_pallas_folds::Layout>,
}

impl BinaryMasks {
    pub(super) fn new(
        witness_bits: usize,
        shape: Shape,
        mask_gkr: bool,
        binary_arity: Option<usize>,
    ) -> Self {
        Self {
            witness_words: witness_bits.div_ceil(1 << PACKING_LOG),
            rounds: shape.log_bits(),
            gkr: mask_gkr.then(|| gkr::MaskLayout::new(shape)),
            circuit: binary_arity.map(CircuitMasks::for_circuit),
            rows: None,
            exps: None,
            keccak: None,
            private_folds: None,
        }
    }

    /// EXPERIMENT (masked last proof): add the masks of the blocks that
    /// follow the bit gates. Only a layout that masks the gates takes them.
    pub(super) fn with_blocks(mut self, relation: &super::BinaryCircuit) -> Self {
        if self.circuit.is_some() && !relation.gf_rows.is_empty() {
            self.rows = Some(super::proof::gf_rows::masked::layout(relation));
        }
        if self.circuit.is_some() && !relation.gf_exps.is_empty() {
            self.exps = Some(super::proof::gf_exp::masked::layout(relation));
        }
        if self.circuit.is_some() && !relation.keccak.is_empty() {
            self.keccak = Some(super::proof::keccak::masked::Layout::new(relation));
        }
        self
    }

    /// EXPERIMENT (published proof size, `padbatch`): each block checks the
    /// products of its pads in one batch. Call this after `with_blocks`.
    pub(super) fn with_batched_pads(mut self) -> Self {
        self.private_folds = self
            .private_folds
            .map(masked_pallas_folds::Layout::with_batched_pads);
        self.gkr = self.gkr.map(gkr::MaskLayout::batched);
        self.circuit = self.circuit.map(CircuitMasks::batched);
        self.rows = self.rows.map(CircuitMasks::batched);
        self.exps = self.exps.map(CircuitMasks::batched);
        self.keccak = self.keccak.map(|layout| layout.batched());
        self
    }

    /// EXPERIMENT (sparse lift): the masked GKR runs on the grid of the lift.
    pub(super) fn with_lift_shape(mut self, lift: Shape) -> Self {
        self.gkr = self.gkr.map(|_| gkr::MaskLayout::new(lift));
        self
    }

    pub(super) fn with_private_folds(
        mut self,
        layout: masked_pallas_folds::Layout,
        shape: Shape,
    ) -> Self {
        self.witness_words = layout.end_word();
        self.rounds = layout.opening_shape().log_bits();
        self.gkr = Some(layout.gkr_layout(shape));
        self.private_folds = Some(layout);
        self
    }

    pub(super) fn with_fp64(mut self, layout: fp64_opening::Layout) -> Self {
        self.witness_words = layout.end_word();
        self.gkr = Some(layout.gkr_layout());
        self
    }

    pub(super) fn private_folds(self) -> Option<masked_pallas_folds::Layout> {
        self.private_folds
    }

    pub(super) fn committed_words(self) -> usize {
        self.witness_words + self.affine_words() + 2 * self.rounds + trace_packing::MASK_WORDS
    }

    fn gkr_words(self) -> usize {
        self.gkr.map_or(0, gkr::MaskLayout::words)
    }

    fn affine_words(self) -> usize {
        self.gkr_words() + self.circuit.map_or(0, CircuitMasks::words) + self.block_words()
    }

    /// EXPERIMENT (masked last proof): the mask words of the blocks that
    /// follow the bit gates.
    fn block_words(self) -> usize {
        self.rows.map_or(0, CircuitMasks::words)
            + self.exps.map_or(0, CircuitMasks::words)
            + self.keccak.map_or(0, |layout| layout.words())
    }

    pub(super) fn masks_circuit(self) -> bool {
        self.circuit.is_some()
    }

    fn sample(self) -> Option<Vec<F>> {
        let mut masks = beep::random_fields(self.committed_words() - self.witness_words - 1)?;
        if let Some(layout) = self.gkr {
            layout.prepare(&mut masks);
        }
        let mut start = self.gkr_words();
        if let Some(layout) = self.circuit {
            layout.prepare(&mut masks[start..]);
            start += layout.words();
        }
        // EXPERIMENT (masked last proof): the triples of the product rows
        // and of the exponent rows.
        for layout in [self.rows, self.exps].into_iter().flatten() {
            layout.prepare(&mut masks[start..]);
            start += layout.words();
        }
        if let Some(layout) = self.keccak {
            layout.prepare(&mut masks[start..]);
        }
        let &blind = masks.last()?;
        masks.push(blind * blind);
        Some(masks)
    }
}

pub(super) struct CommittedWitness {
    message: Vec<F>,
    oracle: Oracle,
    mixer_seed: Option<Hash>,
    binary_masks: Option<Vec<F>>,
}

impl CommittedWitness {
    pub(super) fn new(
        policy: &Policy,
        witness: &Packed,
        mask_layout: Option<BinaryMasks>,
    ) -> Option<Self> {
        let mut message: Vec<_> = witness
            .words
            .chunks_exact(2)
            .map(|w| F::from_bits(u128::from(w[0]) | (u128::from(w[1]) << 64)))
            .collect();
        let binary_masks = if let Some(layout) = mask_layout {
            if message
                .get(layout.witness_words..)?
                .iter()
                .any(|&w| w != F::ZERO)
            {
                return None;
            }
            let masks = layout.sample()?;
            message.truncate(layout.witness_words);
            message.extend_from_slice(&masks);
            Some(masks)
        } else {
            None
        };
        let (message, mixer_seed) = policy.prepare_message(message)?;
        let oracle = policy.commit(policy.initial_params(), &message)?;
        Some(Self {
            message,
            oracle,
            mixer_seed,
            binary_masks,
        })
    }

    pub(super) fn root(&self) -> Root {
        Root(self.oracle.root())
    }

    pub(super) fn binding(&self, policy: &Policy) -> Binding {
        policy.bind(self.root().0, &self.message, self.mixer_seed)
    }
}

pub(super) struct Opening<'a> {
    pub(super) shape: Shape,
    pub(super) policy: &'a Policy,
    pub(super) root: Root,
    pub(super) binding: &'a Binding,
    pub(super) context: [u8; 32],
    pub(super) compact_work: bool,
    pub(super) binary_masks: Option<BinaryMasks>,
    pub(super) binary_circuit: Option<MaskedCircuit<'a>>,
    /// EXPERIMENT (sparse lift): the lift uses the compact vector when set.
    pub(super) sparse: Option<&'a SparseLift>,
    /// EXPERIMENT (prover memory): the binary circuit and the place of
    /// its first bit, for the second run of the projections of a claim
    /// with lazy rows. Only the prover of a clear proof sets it.
    pub(super) lazy_circuit: Option<(&'a super::BinaryCircuit, usize)>,
    /// EXPERIMENT (prover memory): the witness of the opening grid, when
    /// the claim of the masked bit gates takes lazy rows. Only a prover
    /// sets it.
    pub(super) lazy_witness: Option<&'a Packed>,
}

pub(super) struct MaskedCircuit<'a> {
    pub(super) relation: &'a super::BinaryCircuit,
    pub(super) start: usize,
    pub(super) separated: Option<&'a super::circuit::relation::SeparatedBinary>,
    pub(super) operands: Option<&'a [[bool; 2]]>,
    /// EXPERIMENT (masked last proof): the witness, for the blocks that
    /// follow the bit gates. Only the prover has it.
    pub(super) witness: Option<&'a Packed>,
}

impl Opening<'_> {
    fn opening_shape(&self) -> Shape {
        self.binary_masks
            .and_then(BinaryMasks::private_folds)
            .map_or(self.shape, masked_pallas_folds::Layout::opening_shape)
    }

    /// The grid of the integer folds and the product trees.
    fn lift_shape(&self) -> Shape {
        self.sparse.map_or(self.shape, |lift| lift.shape)
    }

    fn masked_binary_claim(
        &self,
        exchange: &mut Exchange<'_>,
        masks: Option<&[F]>,
    ) -> Option<Option<SumClaimGf>> {
        let Some(circuit) = &self.binary_circuit else {
            return Some(None);
        };
        let layout = self.binary_masks?;
        let gates = layout.circuit?;
        let pads = masks.map(|masks| &masks[layout.gkr_words()..layout.affine_words()]);
        let prover = circuit
            .operands
            .zip(pads.map(|pads| &pads[..gates.words()]));
        let shape = self.opening_shape();
        // EXPERIMENT (prover memory): only the prover takes lazy rows.
        let lazy = self.lazy_witness.filter(|_| prover.is_some());
        let mut claim = super::proof::binary_sumcheck::masked_circuit(
            exchange, circuit, &shape, gates, prover, lazy,
        )?;
        let mut marked = 0;
        size_mark(exchange, &mut marked, "masked_gates");
        let mut coefficients = vec![F::ZERO; layout.gkr_words()];
        coefficients.append(&mut claim.mask_weights);
        // EXPERIMENT (masked last proof): each block that follows the bit
        // gates adds its claim on the bits and the weights of its masks.
        // A circuit with a block and a layout without its masks fails here.
        let relation = circuit.relation;
        let mut start = gates.words();
        if relation.gf_rows.is_empty() == layout.rows.is_some()
            || relation.gf_exps.is_empty() == layout.exps.is_some()
            || relation.keccak.is_empty() == layout.keccak.is_some()
        {
            return None;
        }
        if let Some(rows) = layout.rows {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + rows.words()]));
            coefficients.extend(super::proof::gf_rows::masked::reduce(
                exchange, circuit, &shape, rows, prover, &mut claim,
            )?);
            start += rows.words();
            size_mark(exchange, &mut marked, "masked_product_rows");
        }
        if let Some(exps) = layout.exps {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + exps.words()]));
            coefficients.extend(super::proof::gf_exp::masked::reduce(
                exchange, circuit, &shape, exps, prover, &mut claim,
            )?);
            start += exps.words();
            size_mark(exchange, &mut marked, "masked_exponent_rows");
        }
        if let Some(keccak) = layout.keccak {
            let prover = circuit
                .witness
                .zip(pads.map(|pads| &pads[start..start + keccak.words()]));
            coefficients.extend(super::proof::keccak::masked::reduce(
                exchange, circuit, &shape, keccak, prover, &mut claim,
            )?);
            size_mark(exchange, &mut marked, "masked_keccak");
        }
        claim.mask_weights = coefficients;
        Some(Some(claim))
    }

    fn exchange<'a>(&self, domain: &str, wire: Wire<'a>) -> Exchange<'a> {
        let mut transcript = self.policy.transcript(domain);
        transcript.absorb_slice(&self.context);
        transcript.absorb_slice(&self.root.0);
        self.binding.absorb(&mut transcript);
        transcript.absorb_slice(&self.shape.frame());
        transcript.absorb_slice(&self.policy.frame());
        if self.compact_work {
            transcript.absorb_slice(b"compact opening work v1");
        }
        if let Some(lift) = self.sparse {
            transcript.absorb_slice(b"sparse lift v1");
            transcript.absorb_slice(lift.frame());
        }
        if self.binary_masks.is_some() {
            transcript.absorb_slice(b"masked binary reduction v1");
        }
        if self.binary_masks.and_then(|masks| masks.gkr).is_some() {
            transcript.absorb_slice(b"masked GKR products v1");
        }
        if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
            transcript.absorb_slice(b"private integer folds v2");
            transcript.absorb_slice(&layout.opening_shape().frame());
            if layout.joins_trees(self.lift_shape()) {
                transcript.absorb_slice(b"joint private fold products v1");
            }
        }
        Exchange {
            transcript,
            wire,
            compact_work: self.compact_work,
            gkr_coefficients: self.policy.gkr_coefficients(),
            silent_work: self.policy.short_work(),
        }
    }

    pub(super) fn prove(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        compact: Option<&Packed>,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        let mut exp_mark = stage_marker();
        let mut reduction = self.exchange("Halo2 BitZ product reduction v2", Wire::new());
        let gkr = self
            .binary_masks
            .and_then(|masks| masks.gkr)
            .map(|layout| (layout, committed.binary_masks.as_deref()));
        // The sparse lift runs on the compact vector and its own grid.
        let (shape, bits) = match (self.sparse, compact) {
            (Some(lift), Some(compact)) => (lift.shape, compact),
            (None, None) => (self.shape, witness),
            _ => return None,
        };
        let arithmetic =
            if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
                masked_pallas_folds::reduce(
                    &mut reduction,
                    layout,
                    shape,
                    arithmetic,
                    Some(masked_pallas_folds::Prover {
                        data: bits,
                        padded: padded?,
                        masks: committed.binary_masks.as_deref()?,
                    }),
                    self.sparse,
                )?
            } else {
                integer_reduction(&mut reduction, shape, arithmetic.rows, Some(bits), gkr)?.0
            };
        let link = reduction.link();
        let reduction = reduction.into_bytes();
        exp_mark("lift (integer folds + product trees)");
        self.prove_opening(
            arithmetic, binary, witness, padded, committed, reduction, link,
        )
    }

    /// The fp64 reduction has its own grid rule (a prefix of the columns).
    /// An opening with a sparse lift does not use it.
    pub(super) fn prove_fp64(
        &self,
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        witness: &Packed,
        padded: &Packed,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        if self.sparse.is_some() {
            return None;
        }
        let mut exp_mark = stage_marker();
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::new());
        let arithmetic = fp64_opening::reduce(
            &mut reduction,
            layout,
            claim,
            Some(fp64_opening::Prover {
                data: witness,
                padded,
                masks: committed.binary_masks.as_deref()?,
            }),
        )?;
        let link = reduction.link();
        let reduction = reduction.into_bytes();
        exp_mark("lift (fp64 folds + fingerprints + product trees)");
        self.prove_opening(
            arithmetic,
            None,
            witness,
            Some(padded),
            committed,
            reduction,
            link,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn prove_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        padded: Option<&Packed>,
        committed: &CommittedWitness,
        reduction: Vec<u8>,
        link: Option<[u8; 32]>,
    ) -> Option<PairedProof> {
        let mut exp_mark = stage_marker();
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::new());
        opening.absorb_reduction(&reduction, link);
        // EXPERIMENT (query bounds): the bytes of each part, for a measurement.
        let mut marked = 0;
        if size_census() {
            eprintln!(
                "opening_census part=lift_reduction bytes={}",
                reduction.len()
            );
        }
        let binary = self
            .masked_binary_claim(&mut opening, committed.binary_masks.as_deref())?
            .or(binary);
        exp_mark("binary gates (masked)");
        size_mark(&opening, &mut marked, "masked_gates_and_blocks_total");
        let claim = match self.sparse {
            Some(lift) => lift.batch(&mut opening, self.opening_shape(), arithmetic, binary)?,
            None => batch(&mut opening, arithmetic, binary),
        };
        let (weights, target) = match self.binary_masks {
            Some(layout) => ring_switch::reduce_masked(
                &mut opening,
                self.opening_shape(),
                claim,
                layout,
                Some((
                    padded.unwrap_or(witness),
                    committed.binary_masks.as_deref()?,
                )),
                self.lazy_circuit,
            )?,
            // EXPERIMENT (deferred claims): the prover also sends the weight.
            None => ring_switch::reduce_with(
                &mut opening,
                self.shape,
                claim,
                Some(witness),
                self.defers(),
                self.lazy_circuit,
            )?,
        };
        exp_mark("ring switch");
        size_mark(&opening, &mut marked, "batch_and_ring_switch");
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        let proof = beep::prove(self.policy, claim, &committed.message, &committed.oracle)?;
        exp_mark("beep opening");
        let mut opening = opening.into_bytes();
        opening.extend_from_slice(&proof);
        Some(PairedProof { reduction, opening })
    }

    pub(super) fn verify(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
    ) -> Option<()> {
        // EXPERIMENT (deferred claims): run the core, then settle its claim.
        if self.defers() {
            return self.verify_split(arithmetic, binary, proof);
        }
        let mut reduction = self.exchange(
            "Halo2 BitZ product reduction v2",
            Wire::Verify(&proof.reduction),
        );
        let gkr = self
            .binary_masks
            .and_then(|masks| masks.gkr)
            .map(|layout| (layout, None));
        let arithmetic =
            if let Some(layout) = self.binary_masks.and_then(BinaryMasks::private_folds) {
                masked_pallas_folds::reduce(
                    &mut reduction,
                    layout,
                    self.lift_shape(),
                    arithmetic,
                    None,
                    self.sparse,
                )?
            } else {
                let shape = self.lift_shape();
                let (claim, folds) =
                    integer_reduction(&mut reduction, shape, arithmetic.rows, None, gkr)?;
                if recompose(&folds, arithmetic.columns) != arithmetic.value {
                    return None;
                }
                claim
            };
        if !reduction.remaining().is_empty() {
            return None;
        }
        let link = reduction.link();
        self.verify_opening(arithmetic, binary, proof, link)
    }

    pub(super) fn verify_fp64(
        &self,
        layout: fp64_opening::Layout,
        claim: &fp64_opening::Claim<'_>,
        proof: &PairedProof,
    ) -> Option<()> {
        if self.sparse.is_some() {
            return None;
        }
        let mut reduction = self.exchange(FP64_REDUCTION_DOMAIN, Wire::Verify(&proof.reduction));
        let arithmetic = fp64_opening::reduce(&mut reduction, layout, claim, None)?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        let link = reduction.link();
        self.verify_opening(arithmetic, None, proof, link)
    }

    fn verify_opening(
        &self,
        arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
        link: Option<[u8; 32]>,
    ) -> Option<()> {
        super::counters::phase(super::counters::Phase::RingSwitch);
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.absorb_reduction(&proof.reduction, link);
        let binary = super::counters::scope(super::counters::Phase::BinaryGates, || {
            self.masked_binary_claim(&mut opening, None)
        })?
        .or(binary);
        let claim = match self.sparse {
            Some(lift) => lift.batch(&mut opening, self.opening_shape(), arithmetic, binary)?,
            None => batch(&mut opening, arithmetic, binary),
        };
        let (weights, target) = match self.binary_masks {
            Some(layout) => ring_switch::reduce_masked(
                &mut opening,
                self.opening_shape(),
                claim,
                layout,
                None,
                None,
            )?,
            None => ring_switch::reduce(&mut opening, self.shape, claim, None)?,
        };
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        beep::verify(self.policy, claim, opening.remaining()).then_some(())
    }
}

/// EXPERIMENT (query bounds): the prover prints the bytes of each part of
/// a proof when the variable `HALO2_BITZ_SIZE_CENSUS` is set.
fn size_census() -> bool {
    std::env::var_os("HALO2_BITZ_SIZE_CENSUS").is_some()
}

/// EXPERIMENT (query bounds): print the bytes that the prover wrote since
/// the last mark, as the size of the part `name`.
fn size_mark(exchange: &Exchange<'_>, marked: &mut usize, name: &str) {
    if let (true, Wire::Prove(bytes)) = (size_census(), &exchange.wire) {
        eprintln!("opening_census part={name} bytes={}", bytes.len() - *marked);
        *marked = bytes.len();
    }
}

/// EXPERIMENT: print the time of each part of the opening when
/// `HALO2_FULL_BITZ_TRACE` is set. Each call starts the next part.
fn stage_marker() -> impl FnMut(&str) {
    let on = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
    let mut start = std::time::Instant::now();
    move |name: &str| {
        // EXPERIMENT (prover memory): the memory of the part that ends here.
        super::memprobe::mark(name);
        if on {
            eprintln!(
                "  opening_part {name} ms={:.3}",
                start.elapsed().as_secs_f64() * 1e3
            );
        }
        start = std::time::Instant::now();
    }
}

/// Each term is a factored row-by-column coefficient table. All weights are
/// derived from earlier challenges, public inputs and already bound messages.
fn batch(
    exchange: &mut Exchange<'_>,
    mut arithmetic: SumClaimGf,
    binary: Option<SumClaimGf>,
) -> SumClaimGf {
    if let Some(mut binary) = binary {
        exchange
            .transcript
            .absorb_slice(&arithmetic.target.to_bytes());
        exchange.transcript.absorb_slice(&binary.target.to_bytes());
        let beta = exchange.transcript.field();
        arithmetic.target += beta * binary.target;
        arithmetic.mask_weights.resize(
            arithmetic.mask_weights.len().max(binary.mask_weights.len()),
            F::ZERO,
        );
        for (weight, coefficient) in arithmetic.mask_weights.iter_mut().zip(binary.mask_weights) {
            *weight += beta * coefficient;
        }
        for (_, columns) in &mut binary.terms {
            columns.iter_mut().for_each(|col| *col *= beta);
        }
        if let Some(lazy) = &mut binary.lazy {
            lazy.scale *= beta;
        }
        arithmetic.lazy = binary.lazy.take();
        arithmetic.terms.extend(binary.terms);
    }
    arithmetic
}

enum Wire<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

impl Wire<'_> {
    fn new() -> Self {
        Self::Prove(Vec::new())
    }
}

pub(super) struct Exchange<'a> {
    pub(super) transcript: Blake3Transcript,
    wire: Wire<'a>,
    compact_work: bool,
    /// EXPERIMENT (verifier prep, A2): a GKR round sends two coefficients.
    gkr_coefficients: bool,
    /// EXPERIMENT (published proof size, `shortwork`): a challenge with
    /// work of `SILENT_WORK_BITS` or less sends no nonce. Each side takes
    /// the least valid nonce. Each other challenge sends two bytes.
    silent_work: bool,
}

/// EXPERIMENT (published proof size): the largest work, in bits, whose
/// nonce the verifier searches itself. The search takes `2^bits` hashes on
/// average. At this size each transcript kind searches the nonces in
/// rising order, so the first hit is the least nonce.
const SILENT_WORK_BITS: u32 = 3;

impl Exchange<'_> {
    fn message<const LEN: usize>(
        &mut self,
        produce: impl FnOnce() -> [u8; LEN],
    ) -> Option<[u8; LEN]> {
        let message = match &mut self.wire {
            Wire::Prove(bytes) => {
                let message = produce();
                bytes.extend_from_slice(&message);
                message
            }
            Wire::Verify(bytes) => {
                let (message, rest) = bytes.split_at_checked(LEN)?;
                *bytes = rest;
                message.try_into().ok()?
            }
        };
        self.transcript.absorb_slice(&message);
        Some(message)
    }

    fn field(&mut self, produce: impl FnOnce() -> F) -> Option<F> {
        self.message(|| produce().to_bytes()).map(F::from_bytes)
    }

    fn integer(&mut self, width: usize, produce: impl FnOnce() -> u128) -> Option<u128> {
        let mut bytes = [0; size_of::<u128>()];
        match &mut self.wire {
            Wire::Prove(proof) => {
                bytes = produce().to_le_bytes();
                if bytes[width..].iter().any(|&byte| byte != 0) {
                    return None;
                }
                proof.extend_from_slice(&bytes[..width]);
            }
            Wire::Verify(proof) => {
                let (message, rest) = proof.split_at_checked(width)?;
                bytes[..width].copy_from_slice(message);
                *proof = rest;
            }
        }
        self.transcript.absorb_slice(&bytes[..width]);
        Some(u128::from_le_bytes(bytes))
    }

    pub(super) fn challenge(&mut self, coordinates: usize) -> Option<Vec<F>> {
        // An empty block samples nothing and needs no work.
        if coordinates == 0 {
            return Some(Vec::new());
        }
        // Match the previous opening's local work for a challenge block.
        // The optimistic algebraic term is bounded by 3k / 2^128.
        let bits = (3 * coordinates - 1).ilog2() + 1;
        self.work(bits)?;
        Some(self.transcript.fields(coordinates))
    }

    /// Do (prover) or check (verifier) the work of `bits` bits before a
    /// challenge.
    fn work(&mut self, bits: u32) -> Option<()> {
        // EXPERIMENT (published proof size): no nonce on the wire. The
        // search absorbs the least valid nonce on each side. The verifier
        // accepts one nonce where it accepted each valid nonce before, and
        // a prover still pays the search before it sees the challenge.
        if self.silent_work && bits <= SILENT_WORK_BITS {
            self.transcript.grind(bits);
            return Some(());
        }
        let compact = self.compact_work || self.silent_work;
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let nonce = self.transcript.grind(bits);
                if compact {
                    // The local challenge work is small enough for a u16 nonce.
                    // The transcript still absorbs the nonce as a u64.
                    bytes.extend_from_slice(&u16::try_from(nonce).ok()?.to_le_bytes());
                } else {
                    bytes.extend_from_slice(&nonce.to_le_bytes());
                }
            }
            Wire::Verify(bytes) => {
                let nonce = if compact {
                    let (nonce, rest) = bytes.split_at_checked(2)?;
                    *bytes = rest;
                    u64::from(u16::from_le_bytes(nonce.try_into().ok()?))
                } else {
                    let (nonce, rest) = bytes.split_at_checked(8)?;
                    *bytes = rest;
                    u64::from_le_bytes(nonce.try_into().ok()?)
                };
                self.transcript.check_work(nonce, bits)?;
            }
        };
        Some(())
    }

    pub(super) fn scalar(&mut self) -> Option<F> {
        Some(self.challenge(1)?[0])
    }

    /// EXPERIMENT (published proof size): a challenge for an identity of
    /// two polynomials of degree `degree` or less. The algebraic term is
    /// `degree / 2^128`, and the work before the challenge has the bits of
    /// `degree`.
    pub(super) fn point_for_degree(&mut self, degree: usize) -> Option<F> {
        self.work(degree.max(2).next_power_of_two().ilog2())?;
        Some(self.transcript.fields(1)[0])
    }

    fn into_bytes(self) -> Vec<u8> {
        match self.wire {
            Wire::Prove(bytes) => bytes,
            Wire::Verify(_) => unreachable!(),
        }
    }

    fn remaining(&self) -> &[u8] {
        match self.wire {
            Wire::Prove(_) => unreachable!(),
            Wire::Verify(bytes) => bytes,
        }
    }

    fn context(&mut self) -> [u8; 32] {
        let mut context = [0; 32];
        self.transcript.fill_sampling_bytes(&mut context);
        context
    }

    /// EXPERIMENT (recursion transcript): a digest of this exchange, for
    /// the next exchange. The chained transcript gives it with one output.
    /// The running transcript gives `None`.
    fn link(&mut self) -> Option<[u8; 32]> {
        self.transcript.is_chained().then(|| self.context())
    }

    /// Bind the product reduction into this exchange: its digest, or all
    /// its bytes when there is no digest.
    fn absorb_reduction(&mut self, reduction: &[u8], link: Option<[u8; 32]>) {
        match &link {
            Some(digest) => self.transcript.absorb_slice(digest),
            None => self.transcript.absorb_slice(reduction),
        }
    }
}

/// EXPERIMENT (masked last proof): an exchange for the test of one block.
#[cfg(test)]
impl<'a> Exchange<'a> {
    /// The side of the prover, or the side of the verifier with the bytes.
    pub(super) fn for_test(domain: &str, proof: Option<&'a [u8]>) -> Self {
        Self {
            transcript: Blake3Transcript::with_domain(domain),
            wire: proof.map_or_else(Wire::new, Wire::Verify),
            compact_work: false,
            gkr_coefficients: false,
            silent_work: false,
        }
    }

    /// The bytes that the prover sent.
    pub(super) fn sent(self) -> Vec<u8> {
        self.into_bytes()
    }

    /// The verifier read all bytes.
    pub(super) fn is_at_end(&self) -> bool {
        self.remaining().is_empty()
    }
}

/// Lookup tables for a binary linear form in groups of eight coefficients.
#[cfg(test)]
mod low_rows_tests {
    use super::*;

    fn sample(index: u128) -> F {
        F::from_bits((index + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835))
    }

    fn rows(shape: Shape) -> LowRows {
        let point = [sample(1), sample(2), sample(3)];
        LowRows::new(shape, (0..shape.columns()).map(Some), &point).unwrap()
    }

    /// Multiply by X in the field.
    fn times_x(value: F) -> F {
        value * F::from_bits(2)
    }

    /// `add_word` gives the rows of `add` for each bit of the word, for
    /// each low part of the first bit, and for a word that crosses the end
    /// of a column. A word outside of the grid is refused.
    #[test]
    fn a_word_adds_the_weights_of_its_bits() {
        let shape = Shape::new(7, 2).unwrap();
        assert_eq!(times_x_byte(sample(9)), sample(9) * F::from_bits(1 << 8));
        for first in (0..17).chain([120, 121, 127, 128, 255, 300, 383]) {
            let weight = sample(100 + first as u128);
            let mut by_bit = rows(shape);
            let mut bit_weight = weight;
            for bit in first..first + WORD_BITS {
                by_bit.add(bit, bit_weight).unwrap();
                bit_weight = times_x(bit_weight);
            }
            let mut by_word = rows(shape);
            by_word.add_word(first, weight).unwrap();
            assert_eq!(by_word.rows, by_bit.rows, "first bit {first}");
        }
        let mut outside = rows(shape);
        assert!(outside.add_word(4 * 128 - 127, sample(5)).is_none());
        assert!(outside.add_word(4 * 128 - 128, sample(5)).is_some());
    }

    /// `add_runs` gives the rows of `add` for each bit of each run.
    #[test]
    fn runs_add_the_weights_of_their_bits() {
        let shape = Shape::new(7, 2).unwrap();
        for length in [1, 7, 8, 9, 50, 64] {
            let weights: Vec<_> = (0..length).map(|i| sample(1000 + i)).collect();
            let runs: Vec<_> = (0..20usize)
                .map(|i| (i * 23 % (4 * 128 - 64), sample(2000 + i as u128)))
                .collect();
            let mut by_bit = rows(shape);
            for &(first, scale) in &runs {
                for (i, &weight) in weights.iter().enumerate() {
                    by_bit.add(first + i, scale * weight).unwrap();
                }
            }
            let mut by_run = rows(shape);
            by_run.add_runs(runs.iter().copied(), &weights).unwrap();
            assert_eq!(by_run.rows, by_bit.rows, "length {length}");
        }
        let weights = [sample(1); 16];
        assert!(rows(shape)
            .add_runs(std::iter::once((4 * 128 - 8, sample(2))), &weights)
            .is_none());
    }

    /// `add_group` takes a weight that holds the factor of its bit.
    #[test]
    fn a_weight_with_its_low_factor_goes_to_the_group_of_its_bit() {
        let shape = Shape::new(7, 2).unwrap();
        let mut by_bit = rows(shape);
        let mut by_group = rows(shape);
        let low = *by_group.low();
        for bit in [0, 5, 127, 128, 131, 511] {
            let weight = sample(bit as u128);
            by_bit.add(bit, weight).unwrap();
            by_group
                .add_group(bit / LAZY_SIZE, weight * low[bit % LAZY_SIZE])
                .unwrap();
        }
        assert_eq!(by_group.rows, by_bit.rows);
    }
}

struct BitLinearMap(Vec<[F; 256]>);

impl BitLinearMap {
    fn new(coefficients: &[F]) -> Self {
        Self(
            coefficients
                .chunks(8)
                .map(|bits| {
                    let mut table = [F::ZERO; 256];
                    for (i, &bit) in bits.iter().enumerate() {
                        let n = 1 << i;
                        for j in 0..n {
                            table[j + n] = table[j] + bit;
                        }
                    }
                    // The short final group has no coefficients for higher bits.
                    for i in (1 << bits.len())..table.len() {
                        table[i] = table[i % (1 << bits.len())];
                    }
                    table
                })
                .collect(),
        )
    }

    fn at(&self, offset: usize, mask: &[u8]) -> F {
        mask.iter()
            .zip(&self.0[offset..])
            .fold(F::ZERO, |sum, (&byte, table)| sum + table[byte as usize])
    }
}

#[cfg(test)]
mod opening_tests {
    use ff::Field;

    use super::*;

    #[test]
    fn an_empty_challenge_block_needs_no_work() {
        let mut exchange = Exchange {
            transcript: Blake3Transcript::with_domain("empty challenge test"),
            wire: Wire::new(),
            compact_work: false,
            gkr_coefficients: false,
            silent_work: false,
        };
        assert_eq!(exchange.challenge(0), Some(Vec::new()));
        assert!(exchange.into_bytes().is_empty());
    }

    #[test]
    fn opens_integer_and_binary_claims_against_one_commitment() {
        check_paired_opening(None, false, false, false);
    }

    #[test]
    fn opens_integer_and_binary_claims_with_opening_masks() {
        check_paired_opening(Some(256), false, false, false);
        check_paired_opening(Some(1024), false, false, false);
    }

    #[test]
    fn opens_with_a_masked_sumcheck_and_trace_packing() {
        check_paired_opening(Some(256), true, false, false);
    }

    #[test]
    fn opens_with_masked_gkr_products() {
        check_paired_opening(Some(256), true, true, false);
    }

    #[test]
    fn opens_with_private_integer_folds_and_recomposition() {
        check_paired_opening(Some(256), true, true, true);
        // The mask words spill into an extra opening column here.
        check_paired_opening(Some(1000), true, true, true);
    }

    fn check_paired_opening(
        active_words: Option<usize>,
        mask_binary: bool,
        mask_gkr: bool,
        private: bool,
    ) {
        let shape = if private {
            Shape::new(13, 4).unwrap()
        } else {
            Shape::new(7, 10).unwrap()
        };
        let binary_masks = mask_binary.then(|| {
            let bits = active_words.unwrap() << PACKING_LOG;
            let layout = BinaryMasks::new(bits, shape, mask_gkr, None);
            if private {
                layout.with_private_folds(
                    masked_pallas_folds::Layout::new(
                        shape,
                        shape,
                        shape.log_bits(),
                        bits,
                        false,
                        None,
                    )
                    .unwrap(),
                    shape,
                )
            } else {
                layout
            }
        });
        let committed_words = binary_masks
            .map(BinaryMasks::committed_words)
            .or(active_words);
        let opening_shape = binary_masks
            .and_then(BinaryMasks::private_folds)
            .map_or(shape, masked_pallas_folds::Layout::opening_shape);
        let policy = Policy::new(
            opening_shape.log_packed_len(),
            [4, 5],
            0,
            4,
            committed_words,
        )
        .unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        let words = active_words.map_or(witness.words.len(), |n| 2 * n);
        for (i, word) in witness.words[..words].iter_mut().enumerate() {
            *word = (i as u64).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let padded = binary_masks
            .and_then(BinaryMasks::private_folds)
            .map(|layout| layout.pad(&witness).unwrap().witness);
        let active_witness = padded.as_ref().unwrap_or(&witness);
        let committed = CommittedWitness::new(&policy, active_witness, binary_masks).unwrap();
        if active_words.is_some() {
            let rerandomized =
                CommittedWitness::new(&policy, active_witness, binary_masks).unwrap();
            assert_ne!(committed.root().0, rerandomized.root().0);
        }
        let binding = committed.binding(&policy);
        let statement = Opening {
            shape,
            policy: &policy,
            root: committed.root(),
            binding: &binding,
            context: [37; 32],
            compact_work: false,
            binary_masks,
            binary_circuit: None,
            sparse: None,
            lazy_circuit: None,
            lazy_witness: None,
        };
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..shape.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let binary = || {
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; opening_shape.columns()];
            columns[9] = F::from_bits(57);
            columns[11] = F::from_bits(17);
            let expected = columns.iter().take(shape.columns()).enumerate().fold(
                F::ZERO,
                |sum, (col, &value)| {
                    sum + rows
                        .iter()
                        .enumerate()
                        .fold(F::ZERO, |acc, (row, &weight)| {
                            if witness.bit(col * shape.rows() + row) {
                                acc + value * weight
                            } else {
                                acc
                            }
                        })
                },
            );
            SumClaimGf::new(opening_shape, vec![(rows, columns)], expected).unwrap()
        };
        let expected = weights.each_ref().map(|rows| {
            (0..shape.columns())
                .map(|col| {
                    rows.iter()
                        .enumerate()
                        .filter(|(row, _)| witness.bit(col * shape.rows() + row))
                        .map(|(_, &weight)| weight)
                        .sum()
                })
                .collect::<Vec<_>>()
        });
        let columns: Vec<_> = (0..shape.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        let arithmetic = ArithmeticClaim {
            rows: &weights,
            columns: &columns,
            value: recompose(&expected, &columns),
            pallas_masks: &[],
        };
        let mut proof = statement
            .prove(
                &arithmetic,
                Some(binary()),
                &witness,
                padded.as_ref(),
                None,
                &committed,
            )
            .unwrap();
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_some());
        assert!(statement.verify(&arithmetic, None, &proof).is_none());
        let wrong = ArithmeticClaim {
            value: arithmetic.value + Fp::ONE,
            ..arithmetic
        };
        assert!(statement.verify(&wrong, Some(binary()), &proof).is_none());
        let other = active_words
            .is_none()
            .then_some(1 << shape.log_packed_len());
        let other_policy =
            Policy::new(opening_shape.log_packed_len(), [4, 5], 0, 4, other).unwrap();
        let other = Opening {
            policy: &other_policy,
            binary_circuit: None,
            ..statement
        };
        assert!(other.verify(&arithmetic, Some(binary()), &proof).is_none());

        proof.reduction[0] ^= 1;
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_none());
        proof.reduction[0] ^= 1;
        if private {
            let carries = ARITHMETIC_FOLDS * shape.columns() * size_of::<u128>();
            proof.reduction[carries] ^= 1;
            assert!(statement
                .verify(&arithmetic, Some(binary()), &proof)
                .is_none());
            proof.reduction[carries] ^= 1;
        }
        *proof.opening.last_mut().unwrap() ^= 1;
        assert!(statement
            .verify(&arithmetic, Some(binary()), &proof)
            .is_none());
    }

    /// EXPERIMENT (sparse lift): the lift opens the read blocks. A changed
    /// bit in a read block must fail. A changed bit in an unread block has
    /// no effect on the Pallas claim.
    #[test]
    fn sparse_lift_opens_the_read_blocks_only() {
        for binary_columns in [&[(9, 57), (11, 17)][..], &[(0, 57)][..], &[][..]] {
            check_sparse_opening(binary_columns);
        }
    }

    fn check_sparse_opening(binary_columns: &[(usize, u128)]) {
        let shape = Shape::new(9, 8).unwrap();
        let slots = [(100, 300), (5000, 64), (70000, 255), (70255, 3)];
        let lift = SparseLift::new(shape, slots.into_iter(), |_| true).unwrap();
        let grid = lift.shape();
        assert_eq!((grid.log_rows(), lift.blocks()), (7, 8));
        assert_eq!(lift.compact_bit(70255), Some(7 * 128 + 70255 % 128));
        assert_eq!(lift.compact_bit(30000), None);
        let policy = Policy::new(shape.log_packed_len(), [4, 5], 0, 4, None).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words.iter_mut().enumerate() {
            *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..grid.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let columns: Vec<_> = (0..grid.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        // The Pallas value of the compact vector of a witness.
        let value = |witness: &Packed| {
            let compact = lift.compact(witness, grid.log_bits());
            let folds = weights.each_ref().map(|rows| {
                (0..grid.columns())
                    .map(|col| {
                        rows.iter()
                            .enumerate()
                            .filter(|(row, _)| compact.bit(col * grid.rows() + row))
                            .map(|(_, &weight)| weight)
                            .sum()
                    })
                    .collect::<Vec<_>>()
            });
            recompose(&folds, &columns)
        };
        let binary = |witness: &Packed| {
            if binary_columns.is_empty() {
                return None;
            }
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; shape.columns()];
            let mut expected = F::ZERO;
            for &(col, weight) in binary_columns {
                columns[col] = F::from_bits(weight);
                for (row, &row_weight) in rows.iter().enumerate() {
                    if witness.bit(col * shape.rows() + row) {
                        expected += F::from_bits(weight) * row_weight;
                    }
                }
            }
            SumClaimGf::new(shape, vec![(rows, columns)], expected)
        };
        // Commit to `opened` and prove that its Pallas value is `claimed`.
        let run = |opened: &Packed, claimed: Fp, sparse: bool| {
            let committed = CommittedWitness::new(&policy, opened, None).unwrap();
            let binding = committed.binding(&policy);
            let statement = Opening {
                shape,
                policy: &policy,
                root: committed.root(),
                binding: &binding,
                context: [37; 32],
                compact_work: false,
                binary_masks: None,
                binary_circuit: None,
                sparse: Some(&lift),
                lazy_circuit: None,
                lazy_witness: None,
            };
            let arithmetic = ArithmeticClaim {
                rows: &weights,
                columns: &columns,
                value: claimed,
                pallas_masks: &[],
            };
            let compact = lift.compact(opened, grid.log_bits());
            let proof = statement
                .prove(
                    &arithmetic,
                    binary(opened),
                    opened,
                    None,
                    Some(&compact),
                    &committed,
                )
                .unwrap();
            let verifier = Opening {
                sparse: sparse.then_some(&lift),
                lazy_circuit: None,
                lazy_witness: None,
                ..statement
            };
            verifier
                .verify(&arithmetic, binary(opened), &proof)
                .is_some()
        };
        let honest = value(&witness);
        assert!(run(&witness, honest, true));
        assert!(!run(&witness, honest + Fp::ONE, true));
        // The verifier must use the same block list.
        assert!(!run(&witness, honest, false));

        // Bit 120 is in the first slot. The old value must fail.
        let mut changed = Packed {
            words: witness.words.clone(),
        };
        changed.words[1] ^= 1 << 56;
        assert_ne!(value(&changed), honest);
        assert!(!run(&changed, honest, true));
        assert!(run(&changed, value(&changed), true));

        // Bit 30000 is in an unread block. The Pallas value does not change.
        let mut unread = Packed {
            words: witness.words.clone(),
        };
        unread.words[30000 / 64] ^= 1 << (30000 % 64);
        assert_eq!(value(&unread), honest);
        assert!(run(&unread, honest, true));
    }

    /// EXPERIMENT (sparse lift): the same checks with private integer
    /// folds, for joined product trees and for separate product trees.
    #[test]
    fn sparse_lift_opens_the_read_blocks_with_private_folds() {
        check_sparse_private_opening(11, true, false);
        check_sparse_private_opening(7, false, false);
        // EXPERIMENT (published proof size): the proof holds the sums of
        // the live columns only. The grids have 5 live blocks in 8 columns
        // and 10 live blocks in 16 columns.
        check_sparse_private_opening(11, true, true);
        check_sparse_private_opening(7, false, true);
    }

    fn check_sparse_private_opening(block_log: usize, joined: bool, live_sums: bool) {
        const WORDS: usize = 600;
        let shape = Shape::new(13, 5).unwrap();
        let bits = WORDS << PACKING_LOG;
        // The last slot is in the block where the pads start. The slot at
        // 20000 gives a grid with columns that hold no block.
        let mut slots = vec![
            (100, 300),
            (5000, 64),
            (70000, 255),
            (70255, 3),
            (76700, 64),
        ];
        if live_sums {
            slots.insert(2, (20000, 10));
        }
        let lift = SparseLift::new(shape, slots.into_iter(), |grid| {
            grid.log_rows() == block_log
        })
        .unwrap();
        let grid = lift.shape();
        let private =
            masked_pallas_folds::Layout::new(shape, grid, grid.log_bits(), bits, false, None)
                .unwrap();
        assert_eq!(private.joins_trees(grid), joined);
        assert_eq!(lift.compact_bit(bits).is_some(), block_log == 11);
        let private = if live_sums {
            assert!(lift.blocks() < grid.columns());
            private.with_live_columns(lift.blocks())
        } else {
            private
        };
        let binary_masks =
            BinaryMasks::new(bits, shape, true, None).with_private_folds(private, grid);
        let opening_shape = private.opening_shape();
        let policy = Policy::new(
            opening_shape.log_packed_len(),
            [4, 5],
            0,
            4,
            Some(binary_masks.committed_words()),
        )
        .unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words[..2 * WORDS].iter_mut().enumerate() {
            *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..grid.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let columns: Vec<_> = (0..grid.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        let value = |witness: &Packed| {
            let compact = lift.compact(witness, grid.log_bits());
            let folds = weights.each_ref().map(|rows| {
                (0..grid.columns())
                    .map(|col| {
                        rows.iter()
                            .enumerate()
                            .filter(|(row, _)| compact.bit(col * grid.rows() + row))
                            .map(|(_, &weight)| weight)
                            .sum()
                    })
                    .collect::<Vec<_>>()
            });
            recompose(&folds, &columns)
        };
        let binary = |witness: &Packed| {
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; opening_shape.columns()];
            let mut expected = F::ZERO;
            // These columns hold no pad bits.
            for (col, weight) in [(0, 57), (3, 17)] {
                columns[col] = F::from_bits(weight);
                for (row, &row_weight) in rows.iter().enumerate() {
                    if witness.bit(col * shape.rows() + row) {
                        expected += F::from_bits(weight) * row_weight;
                    }
                }
            }
            SumClaimGf::new(opening_shape, vec![(rows, columns)], expected)
        };
        // Commit to `opened`. The prover claims the Pallas value `proved`.
        // The verifier checks the value `checked`. Return `None` when the
        // prover cannot make a proof.
        let run = |opened: &Packed, proved: Fp, checked: Fp| {
            let padded = private.pad(opened).unwrap().witness;
            let committed = CommittedWitness::new(&policy, &padded, Some(binary_masks)).unwrap();
            let binding = committed.binding(&policy);
            let statement = Opening {
                shape,
                policy: &policy,
                root: committed.root(),
                binding: &binding,
                context: [37; 32],
                compact_work: false,
                binary_masks: Some(binary_masks),
                binary_circuit: None,
                sparse: Some(&lift),
                lazy_circuit: None,
                lazy_witness: None,
            };
            let claim = |value| ArithmeticClaim {
                rows: &weights,
                columns: &columns,
                value,
                pallas_masks: &[],
            };
            let compact = lift.compact(opened, grid.log_bits());
            let proof = statement.prove(
                &claim(proved),
                binary(opened),
                opened,
                Some(&padded),
                Some(&compact),
                &committed,
            )?;
            Some(
                statement
                    .verify(&claim(checked), binary(opened), &proof)
                    .is_some(),
            )
        };
        let honest = value(&witness);
        assert_eq!(run(&witness, honest, honest), Some(true));
        assert_eq!(run(&witness, honest, honest + Fp::ONE), Some(false));

        // Bit 120 is in the first slot. A proof for the changed witness
        // fails against the old value. The prover cannot make the carries
        // for the old value.
        let mut changed = Packed {
            words: witness.words.clone(),
        };
        changed.words[1] ^= 1 << 56;
        let other = value(&changed);
        assert_ne!(other, honest);
        assert_eq!(run(&changed, other, honest), Some(false));
        assert_eq!(run(&changed, other, other), Some(true));
        assert_eq!(run(&changed, honest, honest), None);

        // Bit 30000 is in an unread block. The Pallas value does not change.
        let mut unread = Packed {
            words: witness.words.clone(),
        };
        unread.words[30000 / 64] ^= 1 << (30000 % 64);
        assert_eq!(value(&unread), honest);
        assert_eq!(run(&unread, honest, honest), Some(true));
    }

    // EXPERIMENT (review of the published proof size): the tests below
    // are the tests of the review of `shortwork` and `livesums`.

    use ff::PrimeField as _;

    use crate::plonk::bitz::transcript::Kind;

    const REVIEW_KINDS: [Kind; 3] = [Kind::Running, Kind::Chained, Kind::Sponge];

    /// A transcript of `kind` that absorbed `seed`. Two calls give the
    /// same state.
    fn review_transcript(kind: Kind, seed: u64) -> Blake3Transcript {
        let mut transcript = Blake3Transcript::with_kind("review of shortwork", kind);
        transcript.absorb_slice(&seed.to_le_bytes());
        transcript
    }

    /// The nonce of a search is the least valid nonce, for each transcript
    /// kind and for each number of threads. The work of 3 bits or less is
    /// the work without a nonce on the wire. The larger work is the work
    /// whose nonce the prover sends. In a test build each search with more
    /// than one thread takes the parallel path of `parallel::first_hit`.
    #[test]
    fn review_a_search_gives_the_least_nonce_for_each_thread_count() {
        let pools: Vec<_> = [1, 2, 3, 8]
            .into_iter()
            .map(|threads| {
                maybe_rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap()
            })
            .collect();
        for kind in REVIEW_KINDS {
            for bits in [1, 2, 3, 4, 5, 8, 11, 12, 13] {
                let seeds = if bits <= SILENT_WORK_BITS { 300 } else { 5 };
                for seed in 0..seeds {
                    let least = pools[0].install(|| review_transcript(kind, seed).grind(bits));
                    for nonce in 0..least {
                        assert!(
                            review_transcript(kind, seed)
                                .check_work(nonce, bits)
                                .is_none(),
                            "{kind:?}, {bits} bits, seed {seed}: nonce {nonce} is below {least}"
                        );
                    }
                    assert!(review_transcript(kind, seed)
                        .check_work(least, bits)
                        .is_some());
                    for pool in &pools[1..] {
                        let nonce = pool.install(|| review_transcript(kind, seed).grind(bits));
                        assert_eq!(nonce, least, "{kind:?}, {bits} bits, seed {seed}");
                    }
                }
            }
        }
    }

    /// The exchange with `shortwork` draws the challenges of the old
    /// exchange. Its bytes are the old bytes without the nonces of the
    /// small work and with two bytes of each other nonce. So the nonce is
    /// in the transcript as before, and the new view is a function of the
    /// old view. The old verifier accepts a second nonce for the same
    /// messages and gives another challenge for it. The new verifier reads
    /// no nonce for a small work.
    #[test]
    fn review_silent_work_is_the_old_exchange_without_its_nonce_bytes() {
        for kind in REVIEW_KINDS {
            let exchange = |silent_work, wire| Exchange {
                transcript: review_transcript(kind, 7),
                wire,
                compact_work: false,
                gkr_coefficients: false,
                silent_work,
            };
            // Work of 2, 3, 1, 3, 4 and 8 bits, with one message.
            let script = |exchange: &mut Exchange<'_>| -> Option<Vec<F>> {
                let mut drawn = exchange.challenge(1)?;
                drawn.push(exchange.field(|| F::from_bits(99))?);
                drawn.extend(exchange.challenge(2)?);
                drawn.push(exchange.point_for_degree(2)?);
                drawn.push(exchange.point_for_degree(8)?);
                drawn.extend(exchange.challenge(3)?);
                drawn.push(exchange.point_for_degree(240)?);
                Some(drawn)
            };
            let mut old = exchange(false, Wire::new());
            let old_drawn = script(&mut old).unwrap();
            let old_bytes = old.into_bytes();
            let mut new = exchange(true, Wire::new());
            let new_drawn = script(&mut new).unwrap();
            let new_bytes = new.into_bytes();
            assert!(old_drawn == new_drawn, "{kind:?}");
            // Old: six nonces of 8 bytes and the message. The message is
            // after the first nonce. The nonces of 4 and 8 bits are last.
            assert_eq!(old_bytes.len(), 6 * 8 + 16);
            let expected = [&old_bytes[8..24], &old_bytes[48..50], &old_bytes[56..58]].concat();
            assert!(new_bytes == expected, "{kind:?}");
            assert!(old_bytes[50..56].iter().all(|&byte| byte == 0));
            assert!(old_bytes[58..64].iter().all(|&byte| byte == 0));
            // Each verifier draws the same values and reads each byte.
            for (silent_work, bytes) in [(false, &old_bytes), (true, &new_bytes)] {
                let mut verifier = exchange(silent_work, Wire::Verify(bytes));
                assert!(script(&mut verifier).unwrap() == old_drawn, "{kind:?}");
                assert!(verifier.remaining().is_empty());
            }
            // A verifier of the other form refuses the bytes.
            assert!(script(&mut exchange(true, Wire::Verify(&old_bytes)))
                .is_none_or(|drawn| drawn != old_drawn));
            assert!(script(&mut exchange(false, Wire::Verify(&new_bytes))).is_none());
            // The old verifier accepts the next valid nonce of the first
            // challenge too, with another challenge.
            let first = u64::from_le_bytes(old_bytes[..8].try_into().unwrap());
            let second = (first + 1..)
                .find(|&nonce| review_transcript(kind, 7).check_work(nonce, 2).is_some())
                .unwrap();
            let bytes = second.to_le_bytes();
            let other = exchange(false, Wire::Verify(&bytes)).challenge(1).unwrap();
            assert!(other[0] != old_drawn[0], "{kind:?}");
        }
    }

    /// The verifier searches the nonce of a small work itself. Count the
    /// tries of 20,000 transcripts for work of 3 bits: the mean is near 8,
    /// and no search is long. A try fails with the chance 7/8, so a prover
    /// that tries `2^w` transcripts finds one with about `5.2 w` tries.
    #[test]
    fn review_the_search_of_the_verifier_for_small_work_is_short() {
        const TRANSCRIPTS: u64 = 20_000;
        for kind in REVIEW_KINDS {
            let mut most = 0;
            let mut total = 0;
            for seed in 0..TRANSCRIPTS {
                let nonce = review_transcript(kind, seed).grind(SILENT_WORK_BITS);
                most = most.max(nonce + 1);
                total += nonce + 1;
            }
            eprintln!(
                "REVIEW small work, {kind:?}: {TRANSCRIPTS} transcripts, {total} tries, most {most}"
            );
            assert!((7 * TRANSCRIPTS..9 * TRANSCRIPTS).contains(&total));
            assert!(most < 200);
        }
    }

    /// `livesums`, for joined product trees and for separate ones.
    #[test]
    fn review_live_sums_bind_the_pads_of_the_columns_without_a_sum() {
        review_live_sums(11, true);
        review_live_sums(7, false);
    }

    /// The statement of `check_sparse_private_opening` with `livesums`.
    ///
    /// First part: the key is honest. A prover writes an integer in the
    /// pad word of a column without a block, and claims the Pallas value
    /// that this integer gives. The verifier must refuse.
    ///
    /// Second part: a wrong key gives one column with data no sum. The
    /// honest prover (pad zero) can not prove. A prover that writes the
    /// true sums of this column in its pad words proves the true value and
    /// no other value. So the Pallas value does not depend on the columns
    /// that the key gives a sum: the verifier binds each sum to the bits.
    fn review_live_sums(block_log: usize, joined: bool) {
        const WORDS: usize = 600;
        let shape = Shape::new(13, 5).unwrap();
        let bits = WORDS << PACKING_LOG;
        let slots = [
            (100, 300),
            (5000, 64),
            (20000, 10),
            (70000, 255),
            (70255, 3),
            (76700, 64),
        ];
        let lift = SparseLift::new(shape, slots.into_iter(), |grid| {
            grid.log_rows() == block_log
        })
        .unwrap();
        let grid = lift.shape();
        let plain =
            masked_pallas_folds::Layout::new(shape, grid, grid.log_bits(), bits, false, None)
                .unwrap();
        assert_eq!(plain.joins_trees(grid), joined);
        let live = lift.blocks();
        assert!(live < grid.columns());
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words[..2 * WORDS].iter_mut().enumerate() {
            *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..grid.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let columns: Vec<_> = (0..grid.columns())
            .map(|i| Fp::from(i as u64 + 1))
            .collect();
        // The three sums of each column of the lift.
        let sums = |witness: &Packed| {
            let compact = lift.compact(witness, grid.log_bits());
            integer_folds::integer_folds(&compact, grid, &weights)
        };
        let value = |witness: &Packed| {
            let sums = sums(witness);
            let folds: [Vec<u128>; ARITHMETIC_FOLDS] =
                std::array::from_fn(|fold| sums.iter().map(|column| column[fold]).collect());
            recompose(&folds, &columns)
        };
        // Write `pad` in the pad word of the sum `fold` of `column`. The
        // pad words follow the witness words. The casts keep the low and
        // the high half of the word.
        let set_pad = |padded: &mut Packed, column: usize, fold: usize, pad: u128| {
            let word = 2 * (WORDS + fold * grid.columns() + column);
            padded.words[word] = pad as u64;
            padded.words[word + 1] = (pad >> 64) as u64;
        };
        // Commit to `opened` with the pads that `tamper` changes. The
        // prover claims the Pallas value `proved`. The verifier checks the
        // value `checked`. `None`: the prover can not make a proof. The
        // prover does not stop at a false claim on the bits
        // (`UNCHECKED_BIT_CLAIM`), so the verifier must refuse the proof.
        let run = |private: masked_pallas_folds::Layout,
                   opened: &Packed,
                   tamper: &dyn Fn(&mut Packed),
                   proved: Fp,
                   checked: Fp| {
            let binary_masks =
                BinaryMasks::new(bits, shape, true, None).with_private_folds(private, grid);
            let policy = Policy::new(
                private.opening_shape().log_packed_len(),
                [4, 5],
                0,
                4,
                Some(binary_masks.committed_words()),
            )
            .unwrap();
            let mut padded = private.pad(opened).unwrap().witness;
            tamper(&mut padded);
            let committed = CommittedWitness::new(&policy, &padded, Some(binary_masks)).unwrap();
            let binding = committed.binding(&policy);
            let statement = Opening {
                shape,
                policy: &policy,
                root: committed.root(),
                binding: &binding,
                context: [37; 32],
                compact_work: false,
                binary_masks: Some(binary_masks),
                binary_circuit: None,
                sparse: Some(&lift),
                lazy_circuit: None,
                lazy_witness: None,
            };
            let claim = |value| ArithmeticClaim {
                rows: &weights,
                columns: &columns,
                value,
                pallas_masks: &[],
            };
            let compact = lift.compact(opened, grid.log_bits());
            UNCHECKED_BIT_CLAIM.set(true);
            let proof = statement.prove(
                &claim(proved),
                None,
                opened,
                Some(&padded),
                Some(&compact),
                &committed,
            );
            UNCHECKED_BIT_CLAIM.set(false);
            Some(statement.verify(&claim(checked), None, &proof?).is_some())
        };
        let untouched = |_: &mut Packed| {};
        let honest = value(&witness);
        let radix = Fp::from_u128(OPENING_RADIX);

        // First part: the honest key.
        let private = plain.with_live_columns(live);
        assert_eq!(
            run(private, &witness, &untouched, honest, honest),
            Some(true)
        );
        for (column, fold, bit) in [(live, 0, 0), (grid.columns() - 1, 2, 5), (live, 1, 40)] {
            assert!(sums(&witness)[column] == [0; ARITHMETIC_FOLDS]);
            let tamper = |padded: &mut Packed| set_pad(padded, column, fold, 1 << bit);
            // The value that the recomposition gives with this pad bit.
            let shift = columns[column] * radix.pow([fold as u64]) * Fp::from_u128(1 << bit);
            for claimed in [honest + shift, honest] {
                let outcome = run(private, &witness, &tamper, claimed, claimed);
                eprintln!(
                    "REVIEW livesums, block_log {block_log}: pad bit {bit} of sum {fold} of \
                     column {column}, shifted claim {}: {outcome:?}",
                    claimed != honest
                );
                // With the shifted claim the prover has its carries and
                // makes a proof. The verifier refuses it. With the true
                // claim the honest code finds no carries.
                let expected = (claimed != honest).then_some(false);
                assert_eq!(outcome, expected, "column {column}");
            }
        }

        // Second part: a key that gives the last column with data no sum.
        let column = live - 1;
        let wrong = plain.with_live_columns(column);
        let data = sums(&witness)[column];
        assert!(data.iter().all(|&sum| sum != 0));
        let outcome = run(wrong, &witness, &untouched, honest, honest);
        eprintln!("REVIEW livesums, block_log {block_log}: wrong key, pad zero: {outcome:?}");
        assert_eq!(outcome, None);
        let with_sums = |data: [u128; ARITHMETIC_FOLDS]| {
            move |padded: &mut Packed| {
                for (fold, &sum) in data.iter().enumerate() {
                    set_pad(padded, column, fold, sum);
                }
            }
        };
        let tamper = with_sums(data);
        assert_eq!(run(wrong, &witness, &tamper, honest, honest), Some(true));
        assert_eq!(
            run(wrong, &witness, &tamper, honest, honest + Fp::ONE),
            Some(false)
        );
        assert_ne!(
            run(wrong, &witness, &tamper, honest + Fp::ONE, honest + Fp::ONE),
            Some(true)
        );
        // A changed bit of this column. Bit 76700 is in its block for
        // each of the two block sizes.
        let mut changed = Packed {
            words: witness.words.clone(),
        };
        changed.words[76700 / 64] ^= 1 << (76700 % 64);
        let other = value(&changed);
        let other_data = sums(&changed)[column];
        assert!(other != honest && other_data != data);
        let other_tamper = with_sums(other_data);
        assert_eq!(
            run(wrong, &changed, &other_tamper, other, other),
            Some(true)
        );
        assert_eq!(
            run(wrong, &changed, &other_tamper, other, honest),
            Some(false)
        );
        // The prover commits to the changed bit and keeps the old sums in
        // the pad words: the old value does not pass.
        let outcome = run(wrong, &changed, &tamper, honest, honest);
        eprintln!("REVIEW livesums, block_log {block_log}: wrong key, old sums: {outcome:?}");
        assert_eq!(outcome, Some(false));
    }
}
