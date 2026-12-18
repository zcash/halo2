//! Batch binary gates and project their terminal claims onto the shared witness.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;
use crate::plonk::hinoki::{
    binary_field::{equality_table as eq_table, interpolate, ProductSum, F128 as Gf},
    circuit::{
        binary_circuit::{Affine, Wire},
        relation::{BoundBits, SeparatedBinary},
    },
    pcs::{CircuitMasks, Exchange, MaskState, MaskedCircuit, Shape, SumClaimGf},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::sumcheck::{arity, dot_round, fold_dot_round};

#[cfg(test)]
fn product_sum(left: &[Gf], right: &[Gf]) -> Gf {
    left.into_par_iter()
        .zip(right)
        .filter_map(|(&a, &b)| (a == Gf::ONE).then_some(b))
        .the_best_reduce(|| Gf::ZERO, |a, b| a + b)
        .unwrap_or(Gf::ZERO)
}

pub(in crate::plonk::hinoki) fn masked_circuit<'a>(
    exchange: &mut Exchange<'_>,
    circuit: &MaskedCircuit<'a>,
    shape: &Shape,
    layout: CircuitMasks,
    prover: Option<(&[[bool; 2]], &[Gf])>,
) -> Option<SumClaimGf<'a>> {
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
    let mut masks = MaskState::new(layout, prover.map(|(_, masks)| masks));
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
        prover.is_none(),
        circuit
            .separated
            .map(|placement| (placement, &mut exchange.transcript)),
    )?;
    claim.mask_weights = mask_weights;
    Some(claim)
}

/// Split an equality table into its low and high address coordinates.
#[derive(Clone)]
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

/// The verifier can evaluate these coefficients in slot order at the terminal
/// point, after all opening sumcheck challenges are known.
pub(in crate::plonk::hinoki) struct BinaryWeights<'a> {
    slots: Vec<Gf>,
    evaluation: Option<BinaryEvaluation<'a>>,
    start: usize,
    bindings: Option<BindingWeights<'a>>,
    scale: Gf,
}

impl BinaryWeights<'_> {
    fn for_each_address(&self, len: usize, mut visit: impl FnMut(usize, usize)) {
        if let Some(bindings) = &self.bindings {
            for (bit, len) in bindings.placement.address_runs() {
                visit(bit, len);
            }
        } else {
            visit(self.start, len);
        }
    }

    fn for_each_run(&self, mut visit: impl FnMut(usize, &[Gf])) {
        let mut weights = self.slots.as_slice();
        self.for_each_address(weights.len(), |bit, len| {
            let (run, rest) = weights.split_at(len);
            visit(bit, run);
            weights = rest;
        });
        debug_assert!(weights.is_empty());
    }

    pub(in crate::plonk::hinoki) fn scale(&mut self, scalar: Gf) {
        self.scale *= scalar;
    }

    pub(in crate::plonk::hinoki) fn evaluate(&self, rows: &[Gf], columns: &[Gf]) -> Gf {
        let row_mask = rows.len() - 1;
        let row_log = rows.len().ilog2();
        let mut sums = Vec::with_capacity(columns.len());
        sums.resize_with(columns.len(), ProductSum::default);
        let evaluation = if let Some(evaluation) = &self.evaluation {
            let mut slots = Vec::with_capacity(evaluation.relation.bits);
            self.for_each_address(evaluation.relation.bits, |mut bit, mut len| {
                while len != 0 {
                    let row = bit & row_mask;
                    let count = len.min(rows.len() - row);
                    let column = columns[bit >> row_log];
                    slots.extend(rows[row..row + count].iter().map(|&r| column * r));
                    bit += count;
                    len -= count;
                }
            });
            evaluation.evaluate(&slots)
        } else {
            self.for_each_run(|mut bit, mut coefficients| {
                while !coefficients.is_empty() {
                    let row = bit & row_mask;
                    let len = coefficients.len().min(rows.len() - row);
                    let sum = &mut sums[bit >> row_log];
                    for (&coefficient, &weight) in
                        coefficients[..len].iter().zip(&rows[row..row + len])
                    {
                        sum.add(coefficient, weight);
                    }
                    coefficients = &coefficients[len..];
                    bit += len;
                }
            });
            Gf::ZERO
        };
        if let Some(bindings) = &self.bindings {
            bindings.apply(|bit, coefficient| {
                sums[bit >> row_log].add(coefficient, rows[bit & row_mask]);
            });
        }
        let mut total = ProductSum::default();
        for (sum, &column) in sums.into_iter().zip(columns) {
            total.add(sum.sum(), column);
        }
        (total.sum() + evaluation) * self.scale
    }
}

/// Evaluate the linear projection by feeding it evaluation-point weights in
/// slot order. This is the transpose identity <A^T w, x> = <w, A x>.
struct BinaryEvaluation<'a> {
    relation: &'a BinaryCircuit,
    gate_weights: GateWeights,
    product_weights: GateWeights,
    eta: Gf,
}

impl BinaryEvaluation<'_> {
    fn constant(&self) -> Gf {
        let [gates, left, right] = self.relation.projection_constant_indices();
        let sum = gates.fold(Gf::ZERO, |sum, i| sum + self.gate_weights.at(i));
        let sum = left.fold(sum, |sum, i| sum + self.product_weights.at(i));
        right.fold(sum, |sum, i| {
            let gate = self.relation.products[i] as usize;
            sum + self.product_weights.at(i) * (self.eta * self.gate_weights.at(gate))
        })
    }

    #[inline]
    fn evaluate_affine(&self, affine: &Affine, slots: &[Gf], derived: &[Gf]) -> Gf {
        self.relation.fold_wires(affine, Gf::ZERO, |sum, wire| {
            sum + match wire {
                Wire::Witness(i) => slots[i as usize],
                Wire::Derived(i) => derived[i as usize],
            }
        })
    }

    fn evaluate(&self, slots: &[Gf]) -> Gf {
        let mut derived = Vec::with_capacity(self.relation.derived.len());
        for affine in &self.relation.derived {
            derived.push(self.evaluate_affine(affine, slots, &derived));
        }

        // Divide the gate traversal into contiguous ranges. Each worker
        // reads the same slot and derivation tables.
        let blocks = self
            .relation
            .gates
            .len()
            .div_ceil(self.gate_weights.lo.len());
        let workers = crate::multicore::current_num_threads();
        if workers == 1 || blocks == 0 {
            return self.evaluate_blocks(0..blocks, slots, &derived);
        }
        let batch_size = blocks.div_ceil(4 * workers);
        (0..blocks.div_ceil(batch_size))
            .into_par_iter()
            .map(|i| {
                let start = i * batch_size;
                self.evaluate_blocks(start..(start + batch_size).min(blocks), slots, &derived)
            })
            .the_best_reduce(|| Gf::ZERO, |a, b| a + b)
            .unwrap_or(Gf::ZERO)
    }

    fn evaluate_blocks(&self, blocks: std::ops::Range<usize>, slots: &[Gf], derived: &[Gf]) -> Gf {
        let lo = &self.gate_weights.lo;
        let start = blocks.start * lo.len();
        let end = (blocks.end * lo.len()).min(self.relation.gates.len());
        let (mut product, mut gates) = self.relation.gates_in(start..end);

        let mut all = ProductSum::default();
        let mut left_sum = ProductSum::default();
        let product_lo = &self.product_weights.lo;
        let product_hi = &self.product_weights.hi;
        for &hi in &self.gate_weights.hi[blocks] {
            let mut gate_sum = ProductSum::default();
            let mut right_sum = ProductSum::default();
            let right_high = self.eta * hi;
            for (&gate_lo, (gate, factors)) in lo.iter().zip(gates.by_ref()) {
                gate_sum.add(
                    gate_lo,
                    slots[gate.output as usize]
                        + self.evaluate_affine(&gate.linear, slots, derived),
                );
                if let Some([left, right]) = factors {
                    let index = product & (product_lo.len() - 1);
                    let weight = product_lo[index];
                    left_sum.add(weight, self.evaluate_affine(left, slots, derived));
                    right_sum.add(
                        weight * gate_lo,
                        self.evaluate_affine(right, slots, derived),
                    );
                    if index + 1 == product_lo.len() {
                        let high = product_hi[product >> self.product_weights.split];
                        all.add(std::mem::take(&mut left_sum).sum(), high);
                        all.add(std::mem::take(&mut right_sum).sum(), high * right_high);
                    }
                    product += 1;
                }
            }
            all.add(gate_sum.sum(), hi);
            // A partial product block may straddle two gate blocks. Its
            // right factors use this gate block's high weight.
            if product & (product_lo.len() - 1) != 0 {
                all.add(
                    right_sum.sum(),
                    product_hi[product >> self.product_weights.split] * right_high,
                );
            }
        }
        if product & (product_lo.len() - 1) != 0 {
            all.add(
                left_sum.sum(),
                product_hi[product >> self.product_weights.split],
            );
        }
        all.sum()
    }
}

struct BindingWeights<'a> {
    placement: &'a SeparatedBinary,
    seed: [u8; 32],
}

impl<'a> BindingWeights<'a> {
    fn new(placement: &'a SeparatedBinary, transcript: &mut Blake3Transcript) -> Self {
        // Draw independent coefficients after the witness commitment.
        transcript.absorb_slice(b"Halo2 BitZ binary cell bindings v1");
        let mut seed = [0; 32];
        transcript.fill_sampling_bytes(&mut seed);
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        crate::plonk::hinoki::fingerprint::capture::binding_seed(&seed);
        Self { placement, seed }
    }

    /// Add the witness terms of the bitwise equalities and return their public
    /// constant contribution to the target.
    fn apply(&self, mut add_bit: impl FnMut(usize, Gf)) -> Gf {
        let mut constant = Gf::ZERO;
        let mut weights = blake3::Hasher::new_keyed(&self.seed).finalize_xof();
        for binding in &self.placement.bindings {
            for i in 0..binding.width {
                let mut weight = [0; 16];
                weights.fill(&mut weight);
                #[cfg(feature = "unstable-hinoki-fingerprint")]
                crate::plonk::hinoki::fingerprint::capture::binding_weight(&weight);
                let weight = Gf::from_bytes(weight);
                add_bit(self.placement.address(binding.start + i), weight);
                match &binding.bits {
                    BoundBits::Cell(slot) if i < slot.width => add_bit(slot.bit + i, weight),
                    BoundBits::Constant(value) if value[i / 8] >> (i % 8) & 1 != 0 => {
                        constant += weight;
                    }
                    _ => {}
                }
            }
        }
        // The verifier expands the stream again when it evaluates the weights. A capture
        // records the first expansion only.
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        crate::plonk::hinoki::fingerprint::capture::binding_weights_end();
        constant
    }
}

struct Projection {
    rows: Vec<Vec<Gf>>,
    row_log: usize,
    first_bit: usize,
}

impl Projection {
    fn copy_run(&mut self, bit: usize, mut coefficients: &[Gf]) {
        let mut i = bit - self.first_bit;
        let rows = 1 << self.row_log;
        while !coefficients.is_empty() {
            let row = i & (rows - 1);
            let len = coefficients.len().min(rows - row);
            self.rows[i >> self.row_log][row..row + len].copy_from_slice(&coefficients[..len]);
            i += len;
            coefficients = &coefficients[len..];
        }
    }

    fn add_bit(&mut self, bit: usize, coefficient: Gf) {
        let i = bit - self.first_bit;
        let column = i >> self.row_log;
        let row = i & ((1 << self.row_log) - 1);
        self.rows[column][row] += coefficient;
    }
}

fn accumulate(
    relation: &BinaryCircuit,
    coefficients: &mut [Gf],
    derived: &mut [Gf],
    affine: &Affine,
    weight: Gf,
) -> Gf {
    relation.fold_wires(affine, (), |(), wire| match wire {
        Wire::Witness(slot) => coefficients[slot as usize] += weight,
        Wire::Derived(index) => derived[index as usize] += weight,
    });
    if affine.constant() {
        weight
    } else {
        Gf::ZERO
    }
}

fn project<'a>(
    relation: &'a BinaryCircuit,
    start: usize,
    shape: &Shape,
    weights: &GateWeights,
    point: &[Gf],
    eta: Gf,
    mut target: Gf,
    verifier: bool,
    separated: Option<(&'a SeparatedBinary, &mut Blake3Transcript)>,
) -> Option<SumClaimGf<'a>> {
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
    for weight in &mut product_weights.hi {
        *weight *= eta;
    }
    let bindings =
        separated.map(|(placement, transcript)| BindingWeights::new(placement, transcript));
    if verifier {
        let evaluation = BinaryEvaluation {
            relation,
            gate_weights: weights.clone(),
            product_weights,
            eta,
        };
        target += evaluation.constant();
        if let Some(bindings) = &bindings {
            target += bindings.apply(|_, _| {});
        }
        return Some(SumClaimGf::deferred(
            BinaryWeights {
                slots: Vec::new(),
                evaluation: Some(evaluation),
                start,
                bindings,
                scale: Gf::ONE,
            },
            target,
        ));
    }

    // Sum contributions to each circuit slot before projecting the slots
    // to packed addresses. Multiple forms often reference the same slot.
    let mut binary_coefficients = vec![Gf::ZERO; relation.bits];
    let mut derived = vec![Gf::ZERO; relation.derived.len()];
    let mut product = 0;
    for (i, (gate, factors)) in relation.gates_with_products().enumerate() {
        let weight = weights.at(i);
        binary_coefficients[gate.output as usize] += weight;
        target += accumulate(
            relation,
            &mut binary_coefficients,
            &mut derived,
            &gate.linear,
            weight,
        );
        if let Some([left, right]) = factors {
            debug_assert_eq!(relation.products[product] as usize, i);
            let product_weight = product_weights.at(product);
            target += accumulate(
                relation,
                &mut binary_coefficients,
                &mut derived,
                left,
                product_weight,
            );
            target += accumulate(
                relation,
                &mut binary_coefficients,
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
        target += accumulate(
            relation,
            &mut binary_coefficients,
            &mut derived,
            affine,
            weight,
        );
    }
    drop(derived);

    let binary = BinaryWeights {
        slots: binary_coefficients,
        evaluation: None,
        start,
        bindings,
        scale: Gf::ONE,
    };

    let mut coefficients = Projection {
        rows: columns.clone().map(|_| vec![Gf::ZERO; rows]).collect(),
        row_log: shape.log_rows(),
        first_bit: columns.start * rows,
    };
    binary.for_each_run(|bit, run| coefficients.copy_run(bit, run));
    drop(binary.slots);
    if let Some(bindings) = binary.bindings {
        target += bindings.apply(|bit, weight| coefficients.add_bit(bit, weight));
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
    use crate::plonk::hinoki::BinaryCircuitBuilder;

    #[test]
    fn forward_evaluation_matches_transposed_projection() {
        use crate::plonk::hinoki::{binary_field::dot, BinaryWire};

        let mut builder = BinaryCircuitBuilder::new();
        let seed = builder.input().unwrap();
        let mut tail = builder.input().unwrap();
        let mut previous = seed.clone();
        for i in 0..71 {
            let mixed = builder.xor(&tail, &previous).unwrap();
            let mixed = builder
                .xor(&mixed, &BinaryWire::constant(i % 3 == 0))
                .unwrap();
            let derived = builder.derive(mixed).unwrap();
            let linear = builder.xor(&derived, &seed).unwrap();
            let factors = (i % 5 != 0).then(|| [derived.clone(), tail.clone()]);
            tail = builder.assign(linear, factors).unwrap();
            previous = derived;
        }
        let relation = builder.build();
        let gate_weights = GateWeights::factored(
            &(0..arity(relation.gates.len()))
                .map(|i| Gf::from_bits(7 + 19 * i as u128))
                .collect::<Vec<_>>(),
        );
        let mut product_weights = GateWeights::factored(
            &(0..arity(relation.products.len()))
                .map(|i| Gf::from_bits(3 + 31 * i as u128))
                .collect::<Vec<_>>(),
        );
        let eta = Gf::from_bits(13);
        for high in &mut product_weights.hi {
            *high *= eta;
        }
        let mut slots = vec![Gf::ZERO; relation.bits];
        let mut derived = vec![Gf::ZERO; relation.derived.len()];
        let mut constant = Gf::ZERO;
        let mut product = 0;
        for (i, (gate, factors)) in relation.gates_with_products().enumerate() {
            let weight = gate_weights.at(i);
            slots[gate.output as usize] += weight;
            constant += accumulate(&relation, &mut slots, &mut derived, &gate.linear, weight);
            if let Some([left, right]) = factors {
                let product_weight = product_weights.at(product);
                constant += accumulate(&relation, &mut slots, &mut derived, left, product_weight);
                constant += accumulate(
                    &relation,
                    &mut slots,
                    &mut derived,
                    right,
                    product_weight * (eta * weight),
                );
                product += 1;
            }
        }
        for (i, affine) in relation.derived.iter().enumerate().rev() {
            let weight = derived[i];
            constant += accumulate(&relation, &mut slots, &mut derived, affine, weight);
        }

        let evaluation = BinaryEvaluation {
            relation: &relation,
            gate_weights,
            product_weights,
            eta,
        };
        assert_eq!(evaluation.constant(), constant);
        let point: Vec<_> = (0..relation.bits)
            .map(|i| Gf::from_bits((77 * i as u128 + 2) ^ (1 << (i % 128))))
            .collect();
        assert_eq!(evaluation.evaluate(&point), dot(&slots, &point));
    }

    #[test]
    fn deferred_weights_match_dense_evaluation_across_column_boundaries() {
        let rows = eq_table(&[Gf::from_bits(7); 7]);
        let columns = eq_table(&[Gf::from_bits(11), Gf::from_bits(19)]);
        let start = rows.len() - 3;
        let slots: Vec<_> = (0..260).map(|i| Gf::from_bits(2 * i + 1)).collect();
        let mut expected = Gf::ZERO;
        for (i, &coefficient) in slots.iter().enumerate() {
            let bit = start + i;
            expected += coefficient * rows[bit % rows.len()] * columns[bit / rows.len()];
        }
        let mut weights = BinaryWeights {
            slots,
            evaluation: None,
            start,
            bindings: None,
            scale: Gf::ONE,
        };
        let beta = Gf::from_bits(31);
        weights.scale(beta);
        assert_eq!(weights.evaluate(&rows, &columns), expected * beta);
    }

    #[test]
    fn streamed_binary_products_match_dense_rounds() {
        let operands: [[bool; 2]; 33] =
            std::array::from_fn(|i| [i.wrapping_mul(17) % 7 < 3, i.wrapping_mul(31) % 11 < 5]);
        let gates: [u32; 33] = std::array::from_fn(|i| (2 * i + (i % 2)) as u32);
        let weights = GateWeights::factored(&[Gf::from_bits(17); 7]);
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
    fn separated_bindings_reject_mismatched_bits() {
        use crate::plonk::{
            hinoki::circuit::relation::{Packed, Relation},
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
                false,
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
