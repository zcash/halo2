//! Batch binary gates and project their terminal claims onto the shared witness.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;
use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, interpolate, ProductSum, F128 as Gf},
    circuit::{
        binary_circuit::{Affine, Wire},
        relation::{BoundBits, SeparatedBinary},
    },
    pcs::{CircuitMasks, Exchange, MaskState, MaskedCircuit, Shape, SumClaimGf},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    proof_encoding::{read_rounds, take, write_rounds},
    sumcheck::{
        absorb, arity, check_work, combine, dot_round, fold_dot_round, grind, prove_dot, replay,
        Round, SumcheckField,
    },
};

pub(super) struct BinaryProof {
    batch_nonce: u64,
    linear: Gf,
    products: Vec<Round<Gf>>,
    product_values: [Gf; 2],
    combine_nonce: u64,
}

impl BinaryProof {
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        operands: Vec<[bool; 2]>,
        shape: &Shape,
        transcript: &mut Blake3Transcript,
    ) -> Result<(Self, SumClaimGf), &'static str> {
        let batch_nonce = grind(transcript);
        let weights = GateWeights::factored(&batch_point(relation, transcript));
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
        let claim = project(relation, start, shape, &weights, &point, eta, target, None)
            .ok_or("binary opening shape mismatch")?;

        Ok((
            Self {
                batch_nonce,
                linear,
                products,
                product_values,
                combine_nonce,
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
        let weights = GateWeights::factored(&batch_point(relation, transcript));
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
    let mut claim = project(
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
    )?;
    claim.mask_weights = mask_weights;
    Some(claim)
}

/// An equality table split into its low and high address coordinates. Each
/// weight is the product of one entry of each half, so the tables hold about
/// twice the square root of the number of gates.
struct GateWeights {
    lo: Vec<Gf>,
    hi: Vec<Gf>,
    split: usize,
}

impl GateWeights {
    fn factored(point: &[Gf]) -> Self {
        let split = point.len().div_ceil(2);
        let (lo, hi) = point.split_at(split);
        Self {
            lo: eq_table(lo),
            hi: eq_table(hi),
            split,
        }
    }

    #[inline]
    fn at(&self, i: usize) -> Gf {
        self.lo[i & (self.lo.len() - 1)] * self.hi[i >> self.split]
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

/// The row weights of the claim, for a circuit without a placement. Slot `s`
/// is the bit `offset + s` of the rows.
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
/// forms to the coefficients of the slots, then substitute the derived
/// definitions. Return the sum of the constant terms.
fn gate_sums<S: SlotSums + ?Sized>(
    relation: &BinaryCircuit,
    weights: &GateWeights,
    product_weights: &GateWeights,
    eta: Gf,
    coefficients: &mut S,
) -> Gf {
    let mut derived = vec![Gf::ZERO; relation.derived.len()];
    let mut constant = Gf::ZERO;
    let mut product = 0;
    for (i, gate) in relation.gates.iter().enumerate() {
        let weight = weights.at(i);
        coefficients.add_slot(gate.output, weight);
        constant += accumulate(relation, coefficients, &mut derived, &gate.linear, weight);
        if let Some([left, right]) = &gate.product {
            debug_assert_eq!(relation.products[product] as usize, i);
            let product_weight = product_weights.at(product);
            constant += accumulate(relation, coefficients, &mut derived, left, product_weight);
            constant += accumulate(
                relation,
                coefficients,
                &mut derived,
                right,
                product_weight * (eta * weight),
            );
            product += 1;
        }
    }
    // Substitute each derived definition once in reverse construction order.
    for (i, affine) in relation.derived.iter().enumerate().rev() {
        let weight = derived[i];
        constant += accumulate(relation, coefficients, &mut derived, affine, weight);
    }
    constant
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
    let mut product_weights = GateWeights::factored(point);
    // Both product projections use eta times the product equality weight.
    // Apply eta once to one factor of the short table.
    product_weights
        .hi
        .iter_mut()
        .for_each(|value| *value *= eta);
    // Sum contributions to each circuit slot before projecting the slots
    // to packed addresses. Multiple forms often reference the same slot.
    // `gate_sums` frees its table of derived weights before the rows exist.
    let slot_coefficients = placement.map(|_| {
        let mut binary_coefficients = vec![Gf::ZERO; relation.bits];
        target += gate_sums(
            relation,
            weights,
            &product_weights,
            eta,
            &mut binary_coefficients[..],
        );
        binary_coefficients
    });
    let mut coefficients = Projection {
        rows: columns.clone().map(|_| vec![Gf::ZERO; rows]).collect(),
        row_log: shape.log_rows(),
        first_bit: columns.start * rows,
        binary_start: start,
        placement,
    };
    match slot_coefficients {
        Some(binary_coefficients) => {
            for (slot, weight) in binary_coefficients.into_iter().enumerate() {
                coefficients.add(slot as u32, weight);
            }
        }
        None => {
            // Slot `s` is the bit `start + s` of the grid, so each term goes
            // to its row at once. An addition in GF(2^128) is an XOR, so the
            // sums do not depend on the order of the terms, and the claim
            // needs no buffer with one coefficient for each slot.
            target += gate_sums(
                relation,
                weights,
                &product_weights,
                eta,
                &mut GridSums {
                    rows: &mut coefficients.rows,
                    row_log: shape.log_rows(),
                    offset: start - columns.start * rows,
                },
            );
        }
    }
    drop(product_weights);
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
        let coordinates = [Gf::from_bits(3), Gf::from_bits(4), Gf::from_bits(7)];
        let dense = eq_table(&coordinates);
        let factored = GateWeights::factored(&coordinates);
        assert!(dense
            .into_iter()
            .enumerate()
            .all(|(i, value)| factored.at(i) == value));
        let weights = GateWeights::factored(&(1..=7).map(Gf::from_bits).collect::<Vec<_>>());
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
                BinaryProof::prove(&circuit, start, Vec::new(), &shape, &mut prover).unwrap();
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
                &GateWeights::factored(&[]),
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
