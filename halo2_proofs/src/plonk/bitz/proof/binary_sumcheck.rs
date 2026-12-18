//! Batch binary gates and project their terminal claims onto the shared witness.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;
use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, interpolate, ProductSum, F128 as Gf},
    circuit::relation::Packed,
    circuit::{
        binary_circuit::{gf::WORD_BITS, Affine, Wire},
        relation::{BoundBits, SeparatedBinary},
    },
    pcs::{
        CircuitMasks, Exchange, LazyRows, LowRows, MaskState, MaskedCircuit, Shape, SumClaimGf,
        LAZY_SIZE,
    },
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    gf_rows::times_x,
    proof_encoding::{read_rounds, take, write_rounds},
    sumcheck::{
        absorb, arity, check_work, combine, dot_round, fold_dot_round, grind, prove_dot, replay,
        Round, SumcheckField,
    },
};

/// EXPERIMENT (deferred claims): the verifier core and the claim fold.
pub(super) mod deferred;

pub(super) struct BinaryProof {
    batch_nonce: u64,
    linear: Gf,
    products: Vec<Round<Gf>>,
    product_values: [Gf; 2],
    combine_nonce: u64,
    /// EXPERIMENT (deferred claims): the public constant of the projection.
    /// The proof holds it only when the profile has the switch `defer`.
    constant: Gf,
}

impl BinaryProof {
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        operands: Vec<[bool; 2]>,
        shape: &Shape,
        lazy: Option<&Packed>,
        transcript: &mut Blake3Transcript,
    ) -> Result<(Self, SumClaimGf), &'static str> {
        let batch_nonce = grind(transcript);
        // EXPERIMENT (prover memory): the prover has no table of the gate
        // weights (16 bytes for each gate) and no table of the product
        // weights. A weight is the product of two entries of short tables.
        // `HALO2_BITZ_GATE_TABLES=1` selects the tables.
        let point = batch_point(relation, transcript);
        let weights = if std::env::var_os("HALO2_BITZ_GATE_TABLES").is_some_and(|v| v == "1") {
            GateWeights::Short(deferred::eq_prefix(&point, relation.gates.len(), Gf::ONE))
        } else {
            GateWeights::factored(&point)
        };
        drop(point);
        let end = start
            .checked_add(relation.bits)
            .ok_or("binary witness overflow")?;
        if end > (1usize << shape.log_bits()) {
            return Err("binary opening shape mismatch");
        }
        if operands.len() != relation.products.len() {
            return Err("binary product operand count mismatch");
        }
        let (mut left, mut right) = product_tables(relation, &operands, &weights);

        // Witness generation sets each output to its linear form plus the
        // product of the recorded operands. The weighted linear residual
        // therefore equals the weighted product sum, with affine gates
        // contributing zero. Verification still binds both to the witness.
        let linear = product_sum(&left, &right);
        absorb(transcript, linear);

        if left.is_empty() {
            left.push(Gf::ZERO);
            right.push(Gf::ZERO);
        }
        let (products, point, product_values) = prove_dot(left, right, linear, transcript)?;
        product_values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        let combine_nonce = grind(transcript);
        let eta = Gf::challenge(transcript);
        let target = combine(linear, product_values, eta);
        // EXPERIMENT (prover memory): with `lazy` (the witness of the
        // opening), the claim has no rows of 16 bytes for each witness bit.
        let claim = match lazy.filter(|witness| lazy_fits(relation, start, shape, witness)) {
            Some(witness) => {
                project_lazy(relation, start, shape, weights, point, eta, target, witness)
            }
            None => project(relation, start, shape, &weights, &point, eta, target, None),
        }
        .ok_or("binary opening shape mismatch")?;

        Ok((
            Self {
                batch_nonce,
                linear,
                products,
                product_values,
                combine_nonce,
                constant: claim.target() + target,
            },
            claim,
        ))
    }

    pub(super) fn verify(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        transcript: &mut Blake3Transcript,
    ) -> Option<SumClaimGf> {
        check_work(transcript, self.batch_nonce)?;
        let weights = batch_weights(relation, transcript);
        absorb(transcript, self.linear);
        let (claim, point) = replay(
            &self.products,
            arity(relation.products.len()),
            self.linear,
            transcript,
        )?;
        let [left, right] = self.product_values;
        if left * right != claim
            || (relation.products.is_empty() && self.product_values != [Gf::ZERO; 2])
        {
            return None;
        }
        self.product_values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        let target = combine(self.linear, self.product_values, eta);
        let weights = GateWeights::Short(weights);
        project(relation, start, shape, &weights, &point, eta, target, None)
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        bytes.extend_from_slice(&self.linear.to_bytes());
        write_rounds(bytes, &self.products);
        for value in self.product_values {
            bytes.extend_from_slice(&value.to_bytes());
        }
        bytes.extend_from_slice(&self.combine_nonce.to_le_bytes());
    }

    pub(super) fn read(bytes: &mut &[u8], relation: &BinaryCircuit) -> Option<Self> {
        let batch_nonce = u64::from_le_bytes(take(bytes)?);
        let linear = Gf::from_bytes(take(bytes)?);
        let products = read_rounds(bytes, arity(relation.products.len()))?;
        let product_values = [Gf::from_bytes(take(bytes)?), Gf::from_bytes(take(bytes)?)];
        let combine_nonce = u64::from_le_bytes(take(bytes)?);
        Some(Self {
            batch_nonce,
            linear,
            products,
            product_values,
            combine_nonce,
            constant: Gf::ZERO,
        })
    }
}

fn product_tables(
    relation: &BinaryCircuit,
    operands: &[[bool; 2]],
    weights: &GateWeights,
) -> (Vec<Gf>, Vec<Gf>) {
    operands
        .into_par_iter()
        .zip(&relation.products)
        .map(|(&[a, b], &i)| {
            (
                if a { Gf::ONE } else { Gf::ZERO },
                if b { weights.at(i as usize) } else { Gf::ZERO },
            )
        })
        .unzip()
}

fn product_sum(left: &[Gf], right: &[Gf]) -> Gf {
    left.into_par_iter()
        .zip(right)
        .filter_map(|(&a, &b)| (a == Gf::ONE).then_some(b))
        .the_best_reduce(|| Gf::ZERO, |a, b| a + b)
        .unwrap_or(Gf::ZERO)
}

pub(in crate::plonk::bitz) fn masked_circuit(
    exchange: &mut Exchange<'_>,
    circuit: &MaskedCircuit<'_>,
    shape: &Shape,
    layout: CircuitMasks,
    prover: Option<(&[[bool; 2]], &[Gf])>,
    lazy: Option<&Packed>,
) -> Option<SumClaimGf> {
    let relation = circuit.relation;
    exchange
        .transcript
        .absorb_slice(b"masked binary gate sumcheck v1");
    let dimension = arity(relation.gates.len());
    let point = if dimension == 0 {
        Vec::new()
    } else {
        exchange.challenge(dimension)?
    };
    let weights = GateWeights::factored(&point);
    let mut masks = MaskState::new(Some((layout, prover.map(|(_, masks)| masks))));
    if prover.is_some_and(|(operands, _)| operands.len() != relation.products.len()) {
        return None;
    }
    let source = prover.map(|(operands, _)| ProductSource {
        operands,
        gates: &relation.products,
        weights: &weights,
    });
    let initial = source.as_ref().map(ProductSource::first_round);
    let mut linear = masks.round_field(exchange, || initial.unwrap()[0])?;
    let mut claim = linear.clone();
    let mut coefficients = initial.map(|[_, c0, c2]| [c0, c2]);
    let mut tables = None;
    let rounds = arity(relation.products.len());
    let mut point = Vec::with_capacity(rounds);
    for round in 0..rounds {
        let constant = masks.round_field(exchange, || coefficients.unwrap()[0])?;
        let quadratic = masks.round_field(exchange, || coefficients.unwrap()[1])?;
        let x = exchange.scalar()?;
        claim.scale(x);
        claim.add_scaled(&constant, Gf::ONE);
        claim.add_scaled(&quadratic, x * (Gf::ONE + x));
        point.push(x);
        coefficients = if round == 0 {
            tables = source.as_ref().map(|source| ProductTables::new(source, x));
            tables.as_ref().map(|tables| tables.packed_round(&point))
        } else {
            tables.as_mut().map(|tables| tables.fold(&point))
        };
    }
    let clear = source.as_ref().map(|source| {
        tables.as_ref().map_or_else(
            || {
                let ([left, _], [right, _]) = source.pair(0);
                [if left { Gf::ONE } else { Gf::ZERO }, right]
            },
            |tables| tables.terminal(&point),
        )
    });
    drop(tables);
    let [left, right] = masks.children(exchange, 0, clear)?;
    masks.product(exchange, 0, &left, &right, &claim)?;
    let eta = exchange.scalar()?;
    linear.add_scaled(&left, eta);
    linear.add_scaled(&right, eta * eta);
    let (target, mask_weights) = masks.finish(exchange, linear)?;
    // EXPERIMENT (prover memory): with `lazy` (the witness of the opening
    // grid), the claim of the prover has no rows of 16 bytes for each
    // witness bit. The projection reads no mask, and the masks are in
    // `target` and in `mask_weights` already.
    let lazy = lazy.filter(|witness| {
        circuit.separated.is_none() && lazy_fits(relation, circuit.start, shape, witness)
    });
    let mut claim = match lazy {
        Some(witness) => project_lazy(
            relation,
            circuit.start,
            shape,
            weights,
            point,
            eta,
            target,
            witness,
        )?,
        None => project(
            relation,
            circuit.start,
            shape,
            &weights,
            &point,
            eta,
            target,
            circuit
                .separated
                .map(|placement| (placement, &mut exchange.transcript)),
        )?,
    };
    claim.mask_weights = mask_weights;
    Some(claim)
}

/// Split an equality table into its low and high address coordinates.
enum GateWeights {
    // EXPERIMENT (prover memory): the prover and the verifier now use
    // `Short`. The tests still build the whole table.
    #[cfg_attr(not(test), allow(dead_code))]
    Dense(Vec<Gf>),
    /// EXPERIMENT (deferred claims): the table of a list that is shorter
    /// than the cube. The settle step and the fold use it.
    Short(Vec<Gf>),
    Factored {
        lo: Vec<Gf>,
        hi: Vec<Gf>,
        split: usize,
    },
}

impl GateWeights {
    fn factored(point: &[Gf]) -> Self {
        let split = point.len().div_ceil(2);
        let (lo, hi) = point.split_at(split);
        Self::Factored {
            lo: eq_table(lo),
            hi: eq_table(hi),
            split,
        }
    }

    #[inline]
    fn at(&self, i: usize) -> Gf {
        match self {
            Self::Dense(table) | Self::Short(table) => table[i],
            Self::Factored { lo, hi, split } => lo[i & (lo.len() - 1)] * hi[i >> split],
        }
    }

    /// Multiply each weight by `by`. A factored table takes the factor in
    /// one of its two short tables.
    fn scale(&mut self, by: Gf) {
        let scaled = match self {
            Self::Dense(table) | Self::Short(table) => table,
            Self::Factored { hi, .. } => hi,
        };
        scaled.iter_mut().for_each(|value| *value *= by);
    }
}

/// The first sumcheck round can read Boolean operands directly. Allocate the
/// field tables only once those Boolean pairs have been bound.
struct ProductSource<'a> {
    operands: &'a [[bool; 2]],
    gates: &'a [u32],
    weights: &'a GateWeights,
}

impl ProductSource<'_> {
    fn pair(&self, pair: usize) -> ([bool; 2], [Gf; 2]) {
        let mut left = [false; 2];
        let mut right = [Gf::ZERO; 2];
        for (lane, operand) in self.operands[2 * pair..].iter().take(2).enumerate() {
            left[lane] = operand[0];
            if operand[1] {
                right[lane] = self.weights.at(self.gates[2 * pair + lane] as usize);
            }
        }
        (left, right)
    }

    fn first_round(&self) -> [Gf; 3] {
        (0..self.operands.len().div_ceil(2))
            .into_par_iter()
            .map(|pair| {
                let ([a0, a1], [b0, b1]) = self.pair(pair);
                let c0 = if a0 { b0 } else { Gf::ZERO };
                let at_one = if a1 { b1 } else { Gf::ZERO };
                let c2 = if a0 ^ a1 { b0 + b1 } else { Gf::ZERO };
                [c0 + at_one, c0, c2]
            })
            .the_best_reduce(
                || [Gf::ZERO; 3],
                |a, b| std::array::from_fn(|i| a[i] + b[i]),
            )
            .unwrap_or([Gf::ZERO; 3])
    }
}

/// Keep the original left bits packed through three challenges. The folded
/// values then depend on at most eight bits and share one lookup table.
struct ProductTables {
    left_bits: Vec<u8>,
    left: Vec<Gf>,
    right: Vec<Gf>,
}

impl ProductTables {
    const PACKED_ROUNDS: usize = 3;

    fn new(source: &ProductSource<'_>, at: Gf) -> Self {
        let left_bits = source
            .operands
            .chunks(8)
            .map(|operands| {
                operands
                    .iter()
                    .enumerate()
                    .fold(0, |byte, (i, operand)| byte | (u8::from(operand[0]) << i))
            })
            .collect();
        let right = (0..source.operands.len().div_ceil(2))
            .into_par_iter()
            .map(|pair| {
                let (_, [lo, hi]) = source.pair(pair);
                interpolate(lo, hi, at)
            })
            .collect();
        Self {
            left_bits,
            left: Vec::new(),
            right,
        }
    }

    fn lookup(point: &[Gf]) -> [Gf; 256] {
        let mut table = [Gf::ZERO; 256];
        for (i, weight) in eq_table(point).into_iter().enumerate() {
            let width = 1 << i;
            for mask in 0..width {
                table[width + mask] = table[mask] + weight;
            }
        }
        table
    }

    fn packed_left(&self, index: usize, rounds: usize, lookup: &[Gf; 256]) -> Gf {
        let offset = index << rounds;
        let mask = (1 << (1 << rounds)) - 1;
        let byte = usize::from(self.left_bits[offset / 8]);
        lookup[(byte >> (offset % 8)) & mask]
    }

    fn packed_round(&self, point: &[Gf]) -> [Gf; 2] {
        let lookup = Self::lookup(point);
        let mut constant = ProductSum::default();
        let mut quadratic = ProductSum::default();
        for (pair, right) in self.right.chunks(2).enumerate() {
            let a0 = self.packed_left(2 * pair, point.len(), &lookup);
            let (a1, b1) = if let Some(&b1) = right.get(1) {
                (self.packed_left(2 * pair + 1, point.len(), &lookup), b1)
            } else {
                (Gf::ZERO, Gf::ZERO)
            };
            constant.add(a0, right[0]);
            quadratic.add(a0 + a1, right[0] + b1);
        }
        [constant.sum(), quadratic.sum()]
    }

    fn fold(&mut self, point: &[Gf]) -> [Gf; 2] {
        let at = *point.last().expect("a folding challenge");
        if point.len() > Self::PACKED_ROUNDS {
            return fold_dot_round(&mut self.left, &mut self.right, at);
        }
        let len = self.right.len();
        for i in 0..len.div_ceil(2) {
            let lo = self.right[2 * i];
            let hi = self.right.get(2 * i + 1).copied().unwrap_or(Gf::ZERO);
            self.right[i] = interpolate(lo, hi, at);
        }
        self.right.truncate(len.div_ceil(2));
        if point.len() == Self::PACKED_ROUNDS {
            let lookup = Self::lookup(point);
            self.left = (0..self.right.len())
                .map(|i| self.packed_left(i, point.len(), &lookup))
                .collect();
            self.left_bits = Vec::new();
            dot_round(&self.left, &self.right)
        } else {
            self.packed_round(point)
        }
    }

    fn terminal(&self, point: &[Gf]) -> [Gf; 2] {
        let left = if point.len() < Self::PACKED_ROUNDS {
            self.packed_left(0, point.len(), &Self::lookup(point))
        } else {
            self.left[0]
        };
        [left, self.right[0]]
    }
}

/// The equality weight of each gate at a point from the transcript.
///
/// EXPERIMENT (prover memory): the table stops at the last gate. No caller
/// reads an entry after it, and the entries before it do not change.
fn batch_weights(relation: &BinaryCircuit, transcript: &mut Blake3Transcript) -> Vec<Gf> {
    let point = batch_point(relation, transcript);
    deferred::eq_prefix(&point, relation.gates.len(), Gf::ONE)
}

/// The batch point of the gates from the transcript.
fn batch_point(relation: &BinaryCircuit, transcript: &mut Blake3Transcript) -> Vec<Gf> {
    (0..arity(relation.gates.len()))
        .map(|_| Gf::challenge(transcript))
        .collect()
}

struct Projection<'a> {
    rows: Vec<Vec<Gf>>,
    row_log: usize,
    first_bit: usize,
    binary_start: usize,
    placement: Option<&'a SeparatedBinary>,
}

impl Projection<'_> {
    fn add(&mut self, slot: u32, coefficient: Gf) {
        let slot = slot as usize;
        let bit = self
            .placement
            .map_or(self.binary_start + slot, |placement| {
                placement.address(slot)
            });
        self.add_bit(bit, coefficient);
    }

    fn add_bit(&mut self, bit: usize, coefficient: Gf) {
        let i = bit - self.first_bit;
        let column = i >> self.row_log;
        let row = i & ((1 << self.row_log) - 1);
        self.rows[column][row] += coefficient;
    }
}

/// A place for the coefficient of each circuit slot.
trait SlotSums {
    fn add_slot(&mut self, slot: u32, coefficient: Gf);
}

/// One coefficient for each slot, in slot order.
impl SlotSums for [Gf] {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        self[slot as usize] += coefficient;
    }
}

/// EXPERIMENT (prover memory): the rows of the claim themselves, for a
/// circuit whose slots are consecutive bits of the grid. Slot `s` is the
/// bit `offset + s` of the rows.
struct GridSums<'a> {
    rows: &'a mut [Vec<Gf>],
    row_log: usize,
    offset: usize,
}

impl SlotSums for GridSums<'_> {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        let i = self.offset + slot as usize;
        self.rows[i >> self.row_log][i & ((1 << self.row_log) - 1)] += coefficient;
    }
}

/// EXPERIMENT (prover memory): a place for the weight of each bit of the
/// opening grid. The projections of the product rows, of the Keccak
/// permutations and of the exponent rows write to it. A place can be the
/// rows of a claim, or a sum that needs no table of the weights.
///
/// Each function returns `None` when the place does not hold the bit.
pub(in crate::plonk::bitz::proof) trait BitSums {
    /// Add `weight` to the weight of one bit.
    fn add_bit(&mut self, bit: usize, weight: Gf) -> Option<()>;

    /// Add `scale * weights[i]` to the weight of the bit `first + i`.
    fn add_scaled(&mut self, first: usize, scale: Gf, weights: &[Gf]) -> Option<()> {
        for (i, &weight) in weights.iter().enumerate() {
            self.add_bit(first + i, scale * weight)?;
        }
        Some(())
    }

    /// Add `weight * X^i` to the weight of the bit `first + i`, for the
    /// bits of one word.
    fn add_word(&mut self, first: usize, mut weight: Gf) -> Option<()> {
        for bit in first..first + WORD_BITS {
            self.add_bit(bit, weight)?;
            weight = times_x(weight);
        }
        Some(())
    }

    /// Add `scale * weights[i]` to the weight of the bit `first + i`, for
    /// each run `(first, scale)`. The runs share the weights.
    fn add_runs(
        &mut self,
        runs: &mut dyn Iterator<Item = (usize, Gf)>,
        weights: &[Gf],
    ) -> Option<()> {
        for (first, scale) in runs {
            self.add_scaled(first, scale, weights)?;
        }
        Some(())
    }

    /// EXPERIMENT (prover memory): a place that keeps folded rows
    /// multiplies the weight of the bit `b` by the entry `b % LAZY_SIZE`
    /// of this table. A projection whose weights share a factor can
    /// multiply the factor by the table one time, and then give each
    /// weight with `add_low`. `None`: the place has no such table.
    fn low(&self) -> Option<[Gf; LAZY_SIZE]> {
        None
    }

    /// Add a weight that holds the factor of `low` for its bit already.
    /// A place without that table takes the weight as it is.
    fn add_low(&mut self, bit: usize, weight: Gf) -> Option<()> {
        self.add_bit(bit, weight)
    }
}

/// EXPERIMENT (prover memory): the rows of a claim as a place for the
/// weights. Each column of the grid has the rows of one term. A claim of
/// the prover can have lazy rows in place of the rows (`LazyRows`).
pub(in crate::plonk::bitz::proof) struct ColumnSums<'a> {
    place: Place<'a>,
    row_log: usize,
}

enum Place<'a> {
    Columns(Vec<Option<&'a mut [Gf]>>),
    Lazy(&'a mut LazyRows),
}

impl<'a> ColumnSums<'a> {
    /// The place and the target of the claim.
    pub(in crate::plonk::bitz::proof) fn new(
        claim: &'a mut SumClaimGf,
        shape: &Shape,
    ) -> (Self, &'a mut Gf) {
        let (place, target) = claim.places();
        let place = match place {
            Ok(lazy) => Place::Lazy(lazy),
            Err(columns) => Place::Columns(columns),
        };
        (
            Self {
                place,
                row_log: shape.log_rows(),
            },
            target,
        )
    }
}

impl BitSums for ColumnSums<'_> {
    #[inline]
    fn add_bit(&mut self, bit: usize, weight: Gf) -> Option<()> {
        match &mut self.place {
            Place::Lazy(lazy) => lazy.add(bit, weight),
            Place::Columns(columns) => {
                let row = bit & ((1 << self.row_log) - 1);
                *columns
                    .get_mut(bit >> self.row_log)?
                    .as_mut()?
                    .get_mut(row)? += weight;
                Some(())
            }
        }
    }

    fn add_scaled(&mut self, first: usize, scale: Gf, weights: &[Gf]) -> Option<()> {
        let columns = match &mut self.place {
            Place::Lazy(lazy) => {
                for (i, &weight) in weights.iter().enumerate() {
                    lazy.add(first + i, scale * weight)?;
                }
                return Some(());
            }
            Place::Columns(columns) => columns,
        };
        let rows = 1usize << self.row_log;
        let mut bit = first;
        let mut rest = weights;
        // The run can cross the end of a column.
        while !rest.is_empty() {
            let offset = bit & (rows - 1);
            let run = rest.len().min(rows - offset);
            let column = columns.get_mut(bit >> self.row_log)?.as_mut()?;
            for (target, &weight) in column[offset..offset + run].iter_mut().zip(rest) {
                *target += scale * weight;
            }
            bit += run;
            rest = &rest[run..];
        }
        Some(())
    }

    fn add_word(&mut self, first: usize, mut weight: Gf) -> Option<()> {
        let rows = 1usize << self.row_log;
        let offset = first & (rows - 1);
        match &mut self.place {
            Place::Columns(columns) if offset + WORD_BITS <= rows => {
                let column = columns.get_mut(first >> self.row_log)?.as_mut()?;
                for target in &mut column[offset..offset + WORD_BITS] {
                    *target += weight;
                    weight = times_x(weight);
                }
            }
            _ => {
                // A lazy place, or a word that crosses the end of a column.
                for bit in first..first + WORD_BITS {
                    self.add_bit(bit, weight)?;
                    weight = times_x(weight);
                }
            }
        }
        Some(())
    }
}

/// EXPERIMENT (prover memory): the second run of a projection writes the
/// weight of a bit to the folded rows.
impl BitSums for LowRows {
    #[inline]
    fn add_bit(&mut self, bit: usize, weight: Gf) -> Option<()> {
        self.add(bit, weight)
    }

    fn add_scaled(&mut self, first: usize, scale: Gf, weights: &[Gf]) -> Option<()> {
        LowRows::add_runs(self, std::iter::once((first, scale)), weights)
    }

    fn add_word(&mut self, first: usize, weight: Gf) -> Option<()> {
        LowRows::add_word(self, first, weight)
    }

    fn add_runs(
        &mut self,
        runs: &mut dyn Iterator<Item = (usize, Gf)>,
        weights: &[Gf],
    ) -> Option<()> {
        LowRows::add_runs(self, runs, weights)
    }

    fn low(&self) -> Option<[Gf; LAZY_SIZE]> {
        Some(*LowRows::low(self))
    }

    #[inline]
    fn add_low(&mut self, bit: usize, weight: Gf) -> Option<()> {
        self.add_group(bit / LAZY_SIZE, weight)
    }
}

/// EXPERIMENT (prover memory): the gate projection into a place for the
/// weights of the bits. Slot `s` is the bit `start + s` of the grid. `ok`
/// is false after a slot outside of the place.
struct BitSlots<'a, S: ?Sized> {
    sums: &'a mut S,
    start: usize,
    ok: bool,
}

impl SlotSums for BitSlots<'_, LazyRows> {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        self.ok &= self
            .sums
            .add(self.start + slot as usize, coefficient)
            .is_some();
    }
}

impl SlotSums for BitSlots<'_, LowRows> {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        self.ok &= self
            .sums
            .add(self.start + slot as usize, coefficient)
            .is_some();
    }
}

/// EXPERIMENT (prover memory): whether the claim of a circuit without a
/// placement can take lazy rows on this grid (`project_lazy`). When it can
/// not, the prover keeps the rows.
fn lazy_fits(relation: &BinaryCircuit, start: usize, shape: &Shape, witness: &Packed) -> bool {
    let rows = shape.rows();
    start.checked_add(relation.bits).is_some_and(|end| {
        SumClaimGf::lazy_fits(*shape, &(start / rows..end.div_ceil(rows)), witness)
    })
}

/// EXPERIMENT (prover memory): `project` of the prover for a circuit
/// without a placement, with lazy rows. The first run of the gate
/// projection adds each weight to the sums of the first rounds of the ring
/// switch. The claim keeps the second run.
fn project_lazy(
    relation: &BinaryCircuit,
    start: usize,
    shape: &Shape,
    weights: GateWeights,
    point: Vec<Gf>,
    eta: Gf,
    target: Gf,
    witness: &Packed,
) -> Option<SumClaimGf> {
    let rows = shape.rows();
    let end = start.checked_add(relation.bits)?;
    if end > (1usize << shape.log_bits()) {
        return None;
    }
    let mut claim = SumClaimGf::lazy(*shape, start / rows..end.div_ceil(rows), target, witness)?;
    let (place, target) = claim.places();
    let lazy = place.ok()?;
    // A circuit with no derived form takes the projection that saves one
    // product for each product gate (`gate_sums_shared`).
    if relation.derived.is_empty() && eta != Gf::ZERO {
        let inverse = eta.inverse();
        let product_weights = scaled_product_weights(relation, &weights, &point, eta);
        let mut weights = weights;
        weights.scale(eta);
        let mut sums = SharedLazy {
            table: lazy.table(),
            sums: &mut *lazy,
            start,
            ok: true,
        };
        let (constant, shared) = gate_sums_shared(relation, &weights, &product_weights, &mut sums);
        let SharedLazy { table, ok, .. } = sums;
        if !ok {
            return None;
        }
        lazy.add_table(&table, inverse);
        *target += constant + shared * inverse;
        lazy.record(Box::new(move |relation, start, low| {
            let low_weights = *low.low();
            let mut sums = SharedLow {
                shared: low_weights.map(|low| low * inverse),
                low,
                start,
                ok: true,
            };
            gate_sums_shared(relation, &weights, &product_weights, &mut sums);
            sums.ok.then_some(())
        }));
        return Some(claim);
    }
    let mut sums = BitSlots {
        sums: &mut *lazy,
        start,
        ok: true,
    };
    *target += project_slots(relation, &weights, &point, eta, &mut sums);
    if !sums.ok {
        return None;
    }
    lazy.record(Box::new(move |relation, start, low| {
        let mut sums = BitSlots {
            sums: low,
            start,
            ok: true,
        };
        project_slots(relation, &weights, &point, eta, &mut sums);
        sums.ok.then_some(())
    }));
    Some(claim)
}

/// EXPERIMENT (prover memory): a place for the gate projection that takes
/// two kinds of coefficients. A shared coefficient holds one more factor
/// (the challenge `eta` of the projection), and the place removes it:
/// a table of sums does this one time at the end, and folded rows do it
/// in the factor that they have for each bit.
trait SharedSlotSums: SlotSums {
    /// Add `coefficient / eta` to the coefficient of a slot.
    fn add_shared(&mut self, slot: u32, coefficient: Gf);
}

/// The first run of the gate projection of a claim with lazy rows. The
/// shared coefficients go to `table`, which has the places of the sums.
struct SharedLazy<'a> {
    sums: &'a mut LazyRows,
    table: Vec<Gf>,
    start: usize,
    ok: bool,
}

impl SlotSums for SharedLazy<'_> {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        self.ok &= self
            .sums
            .add(self.start + slot as usize, coefficient)
            .is_some();
    }
}

impl SharedSlotSums for SharedLazy<'_> {
    #[inline]
    fn add_shared(&mut self, slot: u32, coefficient: Gf) {
        match self.sums.index(self.start + slot as usize) {
            Some(index) => self.table[index] += coefficient,
            None => self.ok = false,
        }
    }
}

/// The second run of the gate projection, into the folded rows. `shared`
/// is the factor of each low part of a bit, divided by `eta`.
struct SharedLow<'a> {
    low: &'a mut LowRows,
    shared: [Gf; LAZY_SIZE],
    start: usize,
    ok: bool,
}

impl SlotSums for SharedLow<'_> {
    #[inline]
    fn add_slot(&mut self, slot: u32, coefficient: Gf) {
        self.ok &= self
            .low
            .add(self.start + slot as usize, coefficient)
            .is_some();
    }
}

impl SharedSlotSums for SharedLow<'_> {
    #[inline]
    fn add_shared(&mut self, slot: u32, coefficient: Gf) {
        let bit = self.start + slot as usize;
        self.ok &= self
            .low
            .add_group(bit / LAZY_SIZE, coefficient * self.shared[bit % LAZY_SIZE])
            .is_some();
    }
}

/// EXPERIMENT (prover memory): the gate projection of `gate_sums` for a
/// circuit with no derived form, with one product less for each product
/// gate.
///
/// `gate_sums` makes four products for a product gate: the weight `w` of
/// the gate, the weight `p` of the product (it holds `eta`), `eta * w`,
/// and `p * (eta * w)` for the right form. Here `weights` holds `eta`
/// already, so `weights.at(i)` is `u = eta * w`, and the right form takes
/// `p * u`. The output and the linear form need `w = u / eta`: they are
/// shared coefficients, and the place removes `eta`.
///
/// Return the sum of the constant terms, and the sum of the shared
/// constant terms (the caller divides it by `eta`).
fn gate_sums_shared<S: SharedSlotSums>(
    relation: &BinaryCircuit,
    weights: &GateWeights,
    product_weights: &GateWeights,
    sums: &mut S,
) -> (Gf, Gf) {
    let mut constant = Gf::ZERO;
    let mut shared = Gf::ZERO;
    let mut product = 0;
    for (i, gate) in relation.gates.iter().enumerate() {
        let weight = weights.at(i);
        sums.add_shared(gate.output, weight);
        for wire in relation.wires(&gate.linear) {
            // The circuit has no derived form, so each wire is a slot.
            if let Wire::Witness(slot) = wire {
                sums.add_shared(slot, weight);
            }
        }
        if gate.linear.constant() {
            shared += weight;
        }
        if let Some([left, right]) = &gate.product {
            debug_assert_eq!(relation.products[product] as usize, i);
            let product_weight = product_weights.at(product);
            constant += accumulate(relation, sums, &mut [], left, product_weight);
            constant += accumulate(relation, sums, &mut [], right, product_weight * weight);
            product += 1;
        }
    }
    (constant, shared)
}

fn accumulate<S: SlotSums + ?Sized>(
    relation: &BinaryCircuit,
    coefficients: &mut S,
    derived: &mut [Gf],
    affine: &Affine,
    weight: Gf,
) -> Gf {
    for wire in relation.wires(affine) {
        match wire {
            Wire::Witness(slot) => coefficients.add_slot(slot, weight),
            Wire::Derived(index) => derived[index as usize] += weight,
        }
    }
    if affine.constant() {
        weight
    } else {
        Gf::ZERO
    }
}

/// Add the weight of each gate, of its linear form and of its two product
/// forms to the coefficients of the slots. Return the sum of the constant
/// terms.
fn gate_sums<S: SlotSums + ?Sized>(
    relation: &BinaryCircuit,
    weights: &GateWeights,
    product_weights: &GateWeights,
    eta: Gf,
    coefficients: &mut S,
    derived: &mut [Gf],
) -> Gf {
    let mut constant = Gf::ZERO;
    let mut product = 0;
    for (i, gate) in relation.gates.iter().enumerate() {
        let weight = weights.at(i);
        coefficients.add_slot(gate.output, weight);
        constant += accumulate(relation, coefficients, derived, &gate.linear, weight);
        if let Some([left, right]) = &gate.product {
            debug_assert_eq!(relation.products[product] as usize, i);
            let product_weight = product_weights.at(product);
            constant += accumulate(relation, coefficients, derived, left, product_weight);
            constant += accumulate(
                relation,
                coefficients,
                derived,
                right,
                product_weight * (eta * weight),
            );
            product += 1;
        }
    }
    // Substitute each derived definition once in reverse construction order.
    for (i, affine) in relation.derived.iter().enumerate().rev() {
        let weight = derived[i];
        constant += accumulate(relation, coefficients, derived, affine, weight);
    }
    constant
}

/// The equality weights of the products at `point`, times `eta`. The
/// table has the kind of the table of the gates.
fn scaled_product_weights(
    relation: &BinaryCircuit,
    weights: &GateWeights,
    point: &[Gf],
    eta: Gf,
) -> GateWeights {
    let mut product_weights = match weights {
        // EXPERIMENT (deferred claims): only the entries of the products.
        GateWeights::Dense(_) => GateWeights::Dense(eq_table(point)),
        GateWeights::Short(_) => {
            GateWeights::Short(deferred::eq_prefix(point, relation.products.len(), Gf::ONE))
        }
        GateWeights::Factored { .. } => GateWeights::factored(point),
    };
    // Both product projections use eta times the product equality weight.
    // Apply eta once to one factor of the short table when it is factored.
    product_weights.scale(eta);
    product_weights
}

/// EXPERIMENT (prover memory): the gate projection of `project` into any
/// place for the sums of the slots. Return the sum of the constant terms.
/// The terms are the terms of `project` for a circuit without a placement.
fn project_slots<S: SlotSums + ?Sized>(
    relation: &BinaryCircuit,
    weights: &GateWeights,
    point: &[Gf],
    eta: Gf,
    sums: &mut S,
) -> Gf {
    let mut derived = vec![Gf::ZERO; relation.derived.len()];
    let product_weights = scaled_product_weights(relation, weights, point, eta);
    gate_sums(relation, weights, &product_weights, eta, sums, &mut derived)
}

fn project(
    relation: &BinaryCircuit,
    start: usize,
    shape: &Shape,
    weights: &GateWeights,
    point: &[Gf],
    eta: Gf,
    mut target: Gf,
    separated: Option<(&SeparatedBinary, &mut Blake3Transcript)>,
) -> Option<SumClaimGf> {
    let rows = shape.rows();
    let placement = separated.as_ref().map(|&(placement, _)| placement);
    let (first, end) = placement.map_or((start, start.checked_add(relation.bits)?), |placement| {
        (placement.projection_start, placement.end)
    });
    if end > (1usize << shape.log_bits()) {
        return None;
    }
    let columns = first / rows..end.div_ceil(rows);
    let mut derived = vec![Gf::ZERO; relation.derived.len()];
    let product_weights = scaled_product_weights(relation, weights, point, eta);
    let mut coefficients = Projection {
        rows: columns.clone().map(|_| vec![Gf::ZERO; rows]).collect(),
        row_log: shape.log_rows(),
        first_bit: columns.start * rows,
        binary_start: start,
        placement,
    };
    if placement.is_some() {
        // Sum contributions to each circuit slot before projecting the slots
        // to packed addresses. Multiple forms often reference the same slot.
        let mut binary_coefficients = vec![Gf::ZERO; relation.bits];
        target += gate_sums(
            relation,
            weights,
            &product_weights,
            eta,
            &mut binary_coefficients[..],
            &mut derived,
        );
        for (slot, weight) in binary_coefficients.into_iter().enumerate() {
            coefficients.add(slot as u32, weight);
        }
    } else {
        // EXPERIMENT (prover memory): without a placement, slot `s` is the
        // bit `start + s` of the grid. Sum each contribution in its row
        // at once. The sums are the sums of the path above: an addition
        // in GF(2^128) is an XOR, so the order of the terms does not
        // change a sum. This path has no buffer of one element for each
        // slot (16 bytes for each witness bit).
        let mut sums = GridSums {
            rows: &mut coefficients.rows,
            row_log: shape.log_rows(),
            offset: start - columns.start * rows,
        };
        target += gate_sums(
            relation,
            weights,
            &product_weights,
            eta,
            &mut sums,
            &mut derived,
        );
    }
    drop(product_weights);
    drop(derived);
    if let Some((placement, transcript)) = separated {
        // Draw independent coefficients after the witness commitment. The
        // bitwise equalities have a public zero target, so no additional
        // witness values are disclosed by this batch.
        transcript.absorb_slice(b"Halo2 BitZ binary cell bindings v1");
        let mut seed = [0; 32];
        transcript.fill_sampling_bytes(&mut seed);
        let mut weights = blake3::Hasher::new_keyed(&seed).finalize_xof();
        for binding in &placement.bindings {
            for i in 0..binding.width {
                let mut weight = [0; 16];
                weights.fill(&mut weight);
                let weight = Gf::from_bytes(weight);
                coefficients.add_bit(placement.address(binding.start + i), weight);
                match &binding.bits {
                    BoundBits::Cell(slot) if i < slot.width => {
                        coefficients.add_bit(slot.bit + i, weight);
                    }
                    BoundBits::Constant(value) if value[i / 8] >> (i % 8) & 1 != 0 => {
                        target += weight;
                    }
                    _ => {}
                }
            }
        }
    }

    // Move the row buffers into the factored opening without copying them.
    let mut terms = Vec::with_capacity(coefficients.rows.len());
    for (column, row_weights) in columns.zip(coefficients.rows) {
        let mut column_weights = vec![Gf::ZERO; shape.columns()];
        *column_weights.get_mut(column)? = Gf::ONE;
        terms.push((row_weights, column_weights));
    }
    SumClaimGf::new(*shape, terms, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::BinaryCircuitBuilder;

    #[test]
    fn streamed_binary_products_match_dense_rounds() {
        let operands: [[bool; 2]; 33] =
            std::array::from_fn(|i| [i.wrapping_mul(17) % 7 < 3, i.wrapping_mul(31) % 11 < 5]);
        let gates: [u32; 33] = std::array::from_fn(|i| (2 * i + (i % 2)) as u32);
        let weights = GateWeights::Dense((1..=128).map(Gf::from_bits).collect());
        let coordinates = [Gf::from_bits(3), Gf::from_bits(4), Gf::from_bits(7)];
        let dense = eq_table(&coordinates);
        let factored = GateWeights::factored(&coordinates);
        assert!(dense
            .into_iter()
            .enumerate()
            .all(|(i, value)| factored.at(i) == value));
        for len in 0..=operands.len() {
            let source = ProductSource {
                operands: &operands[..len],
                gates: &gates[..len],
                weights: &weights,
            };
            let left: Vec<_> = source
                .operands
                .iter()
                .map(|value| if value[0] { Gf::ONE } else { Gf::ZERO })
                .collect();
            let right: Vec<_> = source
                .operands
                .iter()
                .zip(source.gates)
                .map(|(value, &gate)| {
                    if value[1] {
                        weights.at(gate as usize)
                    } else {
                        Gf::ZERO
                    }
                })
                .collect();
            let [c0, c2] = dot_round(&left, &right);
            assert_eq!(source.first_round(), [product_sum(&left, &right), c0, c2]);
            if len >= 2 {
                let mut left = left;
                let mut right = right;
                let mut point = vec![Gf::from_bits(0x9c3)];
                let mut tables = ProductTables::new(&source, point[0]);
                fold_dot_round(&mut left, &mut right, point[0]);
                assert_eq!(tables.packed_round(&point), dot_round(&left, &right));
                while left.len() > 1 {
                    let at = [Gf::ZERO, Gf::ONE, Gf::from_bits(0x913a)][point.len() % 3];
                    point.push(at);
                    assert_eq!(
                        tables.fold(&point),
                        fold_dot_round(&mut left, &mut right, at)
                    );
                }
                assert_eq!(tables.terminal(&point), [left[0], right[0]]);
            }
        }
    }

    #[test]
    fn input_only_and_affine_gates_have_checked_zero_products() {
        for affine in [false, true] {
            let mut builder = BinaryCircuitBuilder::new();
            let input = builder.input().unwrap();
            if affine {
                builder.assign(input, None).unwrap();
            }
            let circuit = builder.build();
            let start = 3;
            let shape = Shape::new(7, 0).unwrap();
            let mut prover = Blake3Transcript::new();
            let (mut proof, _) =
                BinaryProof::prove(&circuit, start, Vec::new(), &shape, None, &mut prover).unwrap();
            assert!(proof.products.is_empty());
            assert_eq!(proof.product_values, [Gf::ZERO; 2]);
            assert!(proof
                .verify(&circuit, start, &shape, &mut Blake3Transcript::new(),)
                .is_some());
            proof.product_values[0] = Gf::ONE;
            assert!(proof
                .verify(&circuit, start, &shape, &mut Blake3Transcript::new(),)
                .is_none());
            assert!(BinaryProof::prove(
                &circuit,
                128,
                Vec::new(),
                &shape,
                None,
                &mut Blake3Transcript::new(),
            )
            .is_err());
        }
    }

    #[test]
    fn separated_bindings_reject_mismatched_bits() {
        use crate::plonk::{
            bitz::circuit::relation::{Packed, Relation},
            keygen::assembly::Assembly,
            Assignment, ConstraintSystem,
        };
        use pasta_curves::pallas::Base as Fp;

        // Advice row 0 is free and row 1 is copied from the fixed value 5.
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let fixed = cs.fixed_column();
        cs.enable_equality(advice);
        cs.enable_equality(fixed);
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .assign_fixed(
                || "fixed binding",
                fixed,
                1,
                || crate::circuit::Value::known(Fp::from(5)),
            )
            .unwrap();
        assembly.copy(advice.into(), 1, fixed.into(), 1).unwrap();
        let data = assembly.finish(cs);

        // No gates, so the projected claim holds only the bit equalities. The
        // narrower second binding gives the cell a four-bit slot, and the
        // first binding zero-extends it to a byte.
        let mut builder = BinaryCircuitBuilder::new();
        let bits: Vec<_> = (0..16).map(|_| builder.input().unwrap()).collect();
        builder.bind((0, 0), &bits[..8]).unwrap();
        builder.bind((0, 0), &bits[8..12]).unwrap();
        builder.bind((0, 1), &bits[12..]).unwrap();
        let relation = Relation::compile_binary(&data, None, builder.build(), false, Some(128))
            .expect("separated relation");
        let placement = relation.separated_binary.as_ref().unwrap();
        let BoundBits::Cell(cell) = &placement.bindings[0].bits else {
            panic!("the first binding refers to a committed cell");
        };
        assert_eq!(cell.width, 4);
        assert!(matches!(placement.bindings[2].bits, BoundBits::Constant(_)));

        let inputs: Vec<_> = [0b0000_1011u16, 0b1011, 0b0101]
            .into_iter()
            .zip([8, 4, 4])
            .flat_map(|(value, width)| (0..width).map(move |i| (value >> i) & 1 != 0))
            .collect();
        let (mut packed, _, _) = relation
            .witness_from_advice(&[], &inputs, |_| Fp::from(0b1011))
            .unwrap();
        let shape = Shape::new(7, 3).unwrap();
        packed.words.resize((1 << shape.log_bits()) / 64, 0);
        let holds = |packed: &Packed| {
            let mut transcript = Blake3Transcript::with_domain("separated binding test");
            project(
                &relation.binary,
                relation.binary_start,
                &shape,
                &GateWeights::Dense(Vec::new()),
                &[],
                Gf::from_bits(7),
                Gf::ZERO,
                Some((placement, &mut transcript)),
            )
            .unwrap()
            .holds(packed)
        };
        assert!(holds(&packed));

        let binary = |slot: usize| placement.address(slot);
        for bit in [
            // A bound bit, a zero-extended bit, and a bit bound to the constant.
            binary(1),
            binary(6),
            binary(9),
            binary(13),
            // The cell's own slot, which two bindings read.
            cell.bit,
            cell.bit + 3,
        ] {
            packed.words[bit / 64] ^= 1 << (bit % 64);
            assert!(!holds(&packed), "bit {bit}");
            packed.words[bit / 64] ^= 1 << (bit % 64);
        }
        assert!(holds(&packed));
    }
}
