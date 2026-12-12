//! Mask the exact integer sums used by the BitZ bridge.
//!
//! The prover commits to bit pads with the witness. For a public masked
//! sum m and a committed pad bit b, the corresponding bit of the sum is
//! m_i XOR b = m_i + (1 - 2 m_i) b over the integers. Product trees check
//! the masked sums and their recomposition in Pallas.

use std::num::NonZeroU32;

use ff::{Field, FromUniformBytes, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::super::proof::masked_pallas;

use super::{
    beep, dot, equality_table, gkr,
    integer_folds::{digits, integer_folds, row_claim, row_images, Powers},
    ArithmeticClaim, Exchange, Packed, Shape, SparseLift, SumClaimGf, Weights, ARITHMETIC_FOLDS, F,
    FOLD_LANES, FOLD_LOG, OPENING_RADIX, PACKING_LOG,
};

const WORD_BITS: usize = 1 << PACKING_LOG;
const LIMB_BITS: usize = OPENING_RADIX.trailing_zeros() as usize;

#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Layout {
    opening_shape: Shape,
    first_word: usize,
    folds: usize,
    fold_bits: usize,
    quotient_bits: usize,
    carry_bits: usize,
    pallas_rounds: usize,
    pallas_arithmetic: Option<masked_pallas::Layout>,
    /// EXPERIMENT (published proof size): the masked GKR of the product
    /// trees checks the products of its pads in one batch.
    batched_pads: bool,
    /// EXPERIMENT (published proof size, `livesums`): the number of
    /// columns of the lift that hold a live block. The sums of the other
    /// columns are zero for each witness. The proof does not hold them,
    /// and their pad words are zero.
    live_columns: Option<usize>,
}

impl Layout {
    /// `shape` is the witness grid. `lift` is the grid of the product
    /// trees, and `bit_rounds` is the number of rounds of the Pallas bit
    /// sumcheck. Without the sparse lift, `lift` is `shape` and
    /// `bit_rounds` is `shape.log_bits()`.
    pub(in crate::plonk::bitz) fn new(
        shape: Shape,
        lift: Shape,
        bit_rounds: usize,
        witness_bits: usize,
        mask_pallas_bits: bool,
        pallas_arithmetic: Option<masked_pallas::Layout>,
    ) -> Option<Self> {
        let first_word = witness_bits.div_ceil(WORD_BITS);
        // Each column of the lift has one pad word for each digit.
        let folds = lift.columns() * ARITHMETIC_FOLDS;
        let fold_bits = LIMB_BITS + lift.log_rows();
        let pallas_rounds = if mask_pallas_bits { bit_rounds } else { 0 };
        let pallas_words =
            pallas_rounds * 2 + pallas_arithmetic.map_or(0, masked_pallas::Layout::words);
        let terms = folds * fold_bits + pallas_words * 256;
        let quotient_bits = terms.next_power_of_two().ilog2() as usize;
        let carry_bits = (4 * terms + 1).next_power_of_two().ilog2() as usize;
        let mut layout = Self {
            opening_shape: shape,
            first_word,
            folds,
            fold_bits,
            quotient_bits,
            carry_bits,
            pallas_rounds,
            pallas_arithmetic,
            batched_pads: false,
            live_columns: None,
        };
        // The Pallas sumchecks and witness product trees use the original
        // witness grid. Only the binary opening needs room for the extra pads.
        let word_log = layout.end_word().next_power_of_two().ilog2() as usize;
        let opening_log = shape.log_bits().max(word_log + PACKING_LOG);
        layout.opening_shape = Shape::new(shape.log_rows(), opening_log - shape.log_rows())?;
        (layout.aux_bits() <= WORD_BITS).then_some(layout)
    }

    /// EXPERIMENT (published proof size): the same layout with the batched
    /// form of the masked GKR.
    pub(in crate::plonk::bitz) fn with_batched_pads(self) -> Self {
        Self {
            batched_pads: true,
            ..self
        }
    }

    /// EXPERIMENT (published proof size): the same layout for a lift whose
    /// first `live` columns hold the live blocks.
    pub(in crate::plonk::bitz) fn with_live_columns(self, live: usize) -> Self {
        Self {
            live_columns: Some(live),
            ..self
        }
    }

    /// Tell if the proof holds the masked sum `index`. Sum `index` is the
    /// sum of digit `index / columns` of column `index % columns`.
    fn sends(self, index: usize) -> bool {
        let columns = self.folds / ARITHMETIC_FOLDS;
        self.live_columns.is_none_or(|live| index % columns < live)
    }

    pub(in crate::plonk::bitz) fn opening_shape(self) -> Shape {
        self.opening_shape
    }

    pub(super) fn end_word(self) -> usize {
        self.first_word + self.folds + 1 + self.pallas_words() * 2
    }

    pub(in crate::plonk::bitz) fn masks_pallas_bits(self) -> bool {
        self.pallas_rounds != 0
    }

    pub(in crate::plonk::bitz) fn pallas_arithmetic(self) -> Option<masked_pallas::Layout> {
        self.pallas_arithmetic
    }

    fn pallas_words(self) -> usize {
        self.pallas_rounds * 2
            + self
                .pallas_arithmetic
                .map_or(0, masked_pallas::Layout::words)
    }

    fn pallas_start(self) -> usize {
        self.aux_start() + WORD_BITS
    }

    fn term_count(self) -> usize {
        self.folds * self.fold_bits + self.pallas_words() * 256
    }

    fn start(self) -> usize {
        self.first_word * WORD_BITS
    }

    fn aux_start(self) -> usize {
        (self.first_word + self.folds) * WORD_BITS
    }

    fn aux_bits(self) -> usize {
        self.quotient_bits + 2 * self.carry_bits
    }

    fn aux_tree_log(self) -> usize {
        (self.term_count() + self.aux_bits() + 1)
            .next_power_of_two()
            .ilog2() as usize
    }

    pub(super) fn gkr_layout(self, shape: Shape) -> gkr::MaskLayout {
        let layout = self.plain_gkr_layout(shape);
        if self.batched_pads {
            layout.batched()
        } else {
            layout
        }
    }

    fn plain_gkr_layout(self, shape: Shape) -> gkr::MaskLayout {
        if self.joins_trees(shape) {
            // One new top layer over the column and limb coordinates, plus
            // one branch coordinate in each of the original witness layers.
            return gkr::MaskLayout::new(shape)
                .with_tree(shape.columns_log + FOLD_LOG + shape.log_rows(), 1);
        }
        gkr::MaskLayout::new(shape)
            .with_root_mask()
            .with_tree(shape.columns_log + FOLD_LOG, PACKING_LOG)
            .with_tree(FOLD_LOG, self.aux_tree_log())
    }

    pub(in crate::plonk::bitz) fn joins_trees(self, shape: Shape) -> bool {
        // The unused fourth limb has room for all three carry-check lanes.
        // Each lane has the witness row count in each of two branches.
        shape.columns() >= ARITHMETIC_FOLDS && self.aux_tree_log() <= shape.log_rows() + 1
    }

    pub(in crate::plonk::bitz) fn pad(self, witness: &Packed) -> Option<Padding> {
        let mut words = witness.words.clone();
        words.resize(2 << self.opening_shape.log_packed_len(), 0);
        let output = words.get_mut(2 * self.first_word..2 * self.end_word())?;
        if output.iter().any(|&w| w != 0) {
            return None;
        }
        let field_count = self.folds + 1;
        let pads = beep::random_fields(field_count + self.pallas_words() * 4)?;
        let (folds, pallas) = pads.split_at(field_count);
        let (fold_output, pallas_output) = output.split_at_mut(2 * field_count);
        for (index, (&pad, word)) in folds
            .iter()
            .zip(fold_output.chunks_exact_mut(2))
            .enumerate()
        {
            // A sum that the proof does not hold has the pad zero. The
            // last word is the pad of the carries.
            let bits = if index < self.folds && !self.sends(index) {
                0
            } else {
                pad.bits()
            };
            word.copy_from_slice(&[bits as u64, (bits >> 64) as u64]);
        }
        let mut fields: Vec<_> = pallas
            .chunks_exact(4)
            .map(|blocks| {
                let mut entropy = [0; 64];
                for (&block, bytes) in blocks.iter().zip(entropy.chunks_exact_mut(16)) {
                    bytes.copy_from_slice(&block.to_bytes());
                }
                Fp::from_uniform_bytes(&entropy)
            })
            .collect();
        let arithmetic = &mut fields[self.pallas_rounds * 2..];
        if let Some(layout) = self.pallas_arithmetic {
            layout.prepare(arithmetic);
        }
        for (pad, output) in fields.iter().zip(pallas_output.chunks_exact_mut(4)) {
            for (word, bytes) in output.iter_mut().zip(pad.to_repr().chunks_exact(8)) {
                *word = u64::from_le_bytes(bytes.try_into().unwrap());
            }
        }
        Some(Padding {
            witness: Packed { words },
            pallas: fields,
            rounds: self.pallas_rounds,
        })
    }

    fn pad_word(self, witness: &Packed, index: usize) -> u128 {
        let index = 2 * (self.first_word + index);
        u128::from(witness.words[index]) | (u128::from(witness.words[index + 1]) << 64)
    }

    fn carry_bias(self) -> i128 {
        2 * self.term_count() as i128
    }
}

pub(in crate::plonk::bitz) struct Padding {
    pub(in crate::plonk::bitz) witness: Packed,
    pallas: Vec<Fp>,
    rounds: usize,
}

impl Padding {
    pub(in crate::plonk::bitz) fn bit_masks(&self) -> &[[Fp; 2]] {
        self.pallas[..2 * self.rounds].as_chunks::<2>().0
    }

    pub(in crate::plonk::bitz) fn arithmetic_masks(&self) -> &[Fp] {
        &self.pallas[2 * self.rounds..]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Factor {
    // Constants have no address. A bit factor is one plus its coefficient
    // times the bit at this nonzero, one-based address.
    address: Option<NonZeroU32>,
    coefficient: [u8; 16],
}

impl Factor {
    const ONE: Self = Self::constant(F::ONE);

    pub(super) const fn constant(value: F) -> Self {
        Self {
            address: None,
            coefficient: value.bits().to_le_bytes(),
        }
    }

    pub(super) fn power(bit: usize, selected: F) -> Self {
        let address = u32::try_from(bit + 1).expect("BitZ witness addresses fit u32");
        Self {
            address: NonZeroU32::new(address),
            coefficient: (selected + F::ONE).to_bytes(),
        }
    }

    pub(super) fn value(self, witness: &Packed) -> F {
        let coefficient = F::from_bytes(self.coefficient);
        match self.address {
            Some(bit) if witness.bit((bit.get() - 1) as usize) => F::ONE + coefficient,
            Some(_) => F::ONE,
            None => coefficient,
        }
    }
}

pub(super) struct Prover<'a> {
    pub(super) data: &'a Packed,
    pub(super) padded: &'a Packed,
    pub(super) masks: &'a [F],
}

struct ProductClaim {
    data_point: Vec<F>,
    data_scale: F,
    target: F,
    mask_weights: Vec<F>,
}

struct ProductTrees<'a> {
    layout: Layout,
    shape: Shape,
    images: &'a [Vec<F>; ARITHMETIC_FOLDS],
    powers: &'a Powers,
    selectors: &'a [Factor],
    carries: &'a [Factor],
}

pub(super) fn reduce(
    exchange: &mut Exchange<'_>,
    layout: Layout,
    shape: Shape,
    arithmetic: &ArithmeticClaim<'_>,
    prover: Option<Prover<'_>>,
    sparse: Option<&SparseLift>,
) -> Option<SumClaimGf> {
    let powers = Powers::new();
    let clear = prover
        .as_ref()
        .map(|p| integer_folds(p.data, shape, arithmetic.rows));
    let join = layout.joins_trees(shape);
    let wire_bytes = |bits: usize| {
        if join {
            bits.div_ceil(8)
        } else {
            size_of::<u128>()
        }
    };
    let sum_mask = (1u128 << layout.fold_bits) - 1;
    let mut announced = Vec::with_capacity(layout.folds);
    for i in 0..layout.folds {
        // EXPERIMENT (published proof size): a column without a live block
        // has no bit, so its sums are zero. The verifier takes the masked
        // sum zero. The product tree of this lane then has the root one
        // only if each pad bit of the lane is zero.
        if !layout.sends(i) {
            announced.push(0);
            continue;
        }
        let encoded = exchange.integer(wire_bytes(layout.fold_bits), || {
            let column = i % shape.columns();
            let fold = i / shape.columns();
            let pad = layout.pad_word(prover.as_ref().unwrap().padded, i) & sum_mask;
            clear.as_ref().unwrap()[column][fold] ^ pad
        })?;
        if encoded > sum_mask {
            return None;
        }
        announced.push(encoded);
    }
    // EXPERIMENT (published proof size): the bytes of each part.
    let mut marked = 0;
    super::size_mark(exchange, &mut marked, "lift_masked_folds");
    if super::size_census() && prover.is_some() {
        eprintln!(
            "lift_census columns={} rows_log={} folds={} fold_bits={} joined={join}",
            shape.columns(),
            shape.log_rows(),
            layout.folds,
            layout.fold_bits
        );
    }
    let coefficients = recomposition_coefficients(
        layout,
        arithmetic,
        &announced,
        &powers,
        join,
        prover.as_ref().map(|p| p.padded),
    )?;
    let aux_mask = low_bits(layout.aux_bits());
    let carries = if let Some(p) = &prover {
        let aux = honest_carries(layout, coefficients.sums, coefficients.target)?;
        Some(aux ^ (layout.pad_word(p.padded, layout.folds) & aux_mask))
    } else {
        None
    };
    let carries = exchange.integer(wire_bytes(layout.aux_bits()), || carries.unwrap())?;
    if carries > aux_mask {
        return None;
    }

    let masks = gkr::transcript_masks::State::new(Some((
        layout.gkr_layout(shape),
        prover.as_ref().map(|p| p.masks),
    )));
    let images = row_images(&powers, arithmetic.rows);
    let carry_factors = recomposition(layout, coefficients, carries, &powers)?;
    let selector_factors = selectors(layout, shape, &announced, &powers, join);
    let products = ProductTrees {
        layout,
        shape,
        images: &images,
        powers: &powers,
        selectors: &selector_factors,
        carries: &carry_factors,
    };
    let mut padding_weights = vec![F::ZERO; layout.end_word() * WORD_BITS - layout.start()];
    let product = if join {
        reduce_joined(
            exchange,
            products,
            &announced,
            prover.as_ref(),
            masks,
            &mut padding_weights,
        )?
    } else {
        reduce_separate(
            exchange,
            products,
            clear.as_deref(),
            prover.as_ref(),
            masks,
            &mut padding_weights,
        )?
    };
    super::size_mark(exchange, &mut marked, "lift_carries_and_product_trees");
    let mut claim = row_claim(shape, &images, &product.data_point, product.target)?;
    // The data tree sees zeros at the mask addresses. Cancel the data
    // weights there before opening against the version that holds the pads.
    let [(rows, columns)] = claim.terms.as_mut_slice() else {
        unreachable!("the witness product forest projects one factored term");
    };
    if product.data_scale != F::ONE {
        for row in rows.iter_mut() {
            *row *= product.data_scale;
        }
    }
    let opening_shape = layout.opening_shape();
    if let Some(lift) = sparse {
        // EXPERIMENT (sparse lift): the first term stays on the lift grid.
        // `SparseLift::batch` moves it to the opening grid. A pad bit has a
        // data weight only when it is in a live block.
        for (offset, weight) in padding_weights.iter_mut().enumerate() {
            if let Some(bit) = lift.compact_bit(layout.start() + offset) {
                *weight += rows[bit % shape.rows()] * columns[bit / shape.rows()];
            }
        }
    } else {
        columns.resize(opening_shape.columns(), F::ZERO);
        for (offset, weight) in padding_weights.iter_mut().enumerate() {
            let bit = layout.start() + offset;
            *weight += rows[bit % shape.rows()] * columns[bit / shape.rows()];
        }
    }
    claim.terms.extend(padding_terms(
        opening_shape,
        layout.start(),
        &padding_weights,
    ));
    claim.mask_weights = product.mask_weights;
    Some(claim)
}

fn reduce_joined(
    exchange: &mut Exchange<'_>,
    products: ProductTrees<'_>,
    announced: &[u128],
    prover: Option<&Prover<'_>>,
    mut masks: gkr::transcript_masks::State<'_>,
    padding_weights: &mut [F],
) -> Option<ProductClaim> {
    let ProductTrees {
        layout,
        shape,
        images,
        powers,
        selectors,
        carries,
    } = products;
    let columns = shape.columns();
    let width = columns * FOLD_LANES;
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    // In each used limb lane, multiply the data tree by the inverse of the
    // mask-bit product. Its public root is g^masked_sum. In the unused
    // fourth limb insert the three bounded integer checks with root one.
    let root = equality_table(&point)
        .into_iter()
        .enumerate()
        .fold(F::ZERO, |root, (i, weight)| {
            root + weight * announced.get(i).map_or(F::ONE, |&m| powers.at(m))
        });
    let trees = prover.map(|p| {
        let mut trees = Vec::with_capacity(announced.len() + 2 * ARITHMETIC_FOLDS);
        for lane in 0..announced.len() {
            let leaves = selectors
                .iter()
                .skip(lane)
                .step_by(width)
                .take(layout.fold_bits)
                .map(|&factor| factor.value(p.padded))
                .collect();
            trees.push(gkr::AuxiliaryTree::new(width + lane, leaves));
        }
        for (branch, factors) in carries.chunks(FOLD_LANES * shape.rows()).enumerate() {
            for limb in 0..ARITHMETIC_FOLDS {
                let leaves = factors
                    .iter()
                    .skip(limb)
                    .step_by(FOLD_LANES)
                    .map(|&factor| factor.value(p.padded))
                    .collect();
                let lane = branch * width + ARITHMETIC_FOLDS * columns + limb;
                trees.push(gkr::AuxiliaryTree::new(lane, leaves));
            }
        }
        trees
    });
    let (data_point, branch, claim) = gkr::reduce_witness_with_auxiliary(
        exchange,
        shape,
        shape.columns(),
        images,
        prover.zip(trees).map(|(p, trees)| (p.data, trees)),
        point,
        gkr::transcript_masks::Affine::public(root),
        &mut masks,
        gkr::WitnessProducts::Stream,
    )?;
    let (mut target, mask_weights) = masks.finish(exchange, claim)?;
    let (lane_point, row_point) = data_point.split_at(shape.columns_log + FOLD_LOG);
    let lanes = equality_table(lane_point);
    let rows = equality_table(row_point);
    let branch_weights = [F::ONE + branch, branch];
    // Project only the deviations from one in the extra lanes. The
    // ordinary row claim already accounts for the unit term.
    let selector_weights: Vec<_> = lanes[..announced.len()]
        .iter()
        .map(|&w| w * branch)
        .collect();
    for (factors, &row) in selectors
        .chunks_exact(width)
        .take(layout.fold_bits)
        .zip(&rows)
    {
        for (&factor, &weight) in factors.iter().zip(&selector_weights) {
            target += project_factor(factor, row * weight, layout.start(), padding_weights);
        }
    }
    for (branch, factors) in carries.chunks(FOLD_LANES * shape.rows()).enumerate() {
        let carry_weights: [_; ARITHMETIC_FOLDS] =
            std::array::from_fn(|i| branch_weights[branch] * lanes[ARITHMETIC_FOLDS * columns + i]);
        for (factors, &row) in factors.chunks_exact(FOLD_LANES).zip(&rows) {
            for (&factor, &weight) in factors.iter().zip(&carry_weights) {
                target += project_factor(factor, row * weight, layout.start(), padding_weights);
            }
        }
    }
    Some(ProductClaim {
        data_point,
        data_scale: branch_weights[0],
        target,
        mask_weights,
    })
}

fn reduce_separate(
    exchange: &mut Exchange<'_>,
    products: ProductTrees<'_>,
    clear: Option<&[[u128; ARITHMETIC_FOLDS]]>,
    prover: Option<&Prover<'_>>,
    mut masks: gkr::transcript_masks::State<'_>,
    padding_weights: &mut [F],
) -> Option<ProductClaim> {
    let ProductTrees {
        layout,
        shape,
        images,
        powers,
        selectors,
        carries,
    } = products;
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    let root = masks.round_field(exchange, || {
        let clear = clear.unwrap();
        let mut roots = Vec::with_capacity(shape.columns() * FOLD_LANES);
        for fold in 0..ARITHMETIC_FOLDS {
            roots.extend(clear.iter().map(|sums| powers.at(sums[fold])));
        }
        roots.resize(shape.columns() * FOLD_LANES, F::ONE);
        dot(&roots, &equality_table(&point))
    })?;
    let (data_point, mut data_claim) = gkr::reduce_witness(
        exchange,
        shape,
        images,
        prover.map(|p| p.data),
        point.clone(),
        root.clone(),
        &mut masks,
    )?;

    // For each lane, the original root equals g^m times the product of
    // the powers selected by its pad bits. Compare the same random
    // evaluation of both root tables without disclosing either.
    let (selector_point, selector_claim) = gkr::reduce_dense(
        exchange,
        &mut masks,
        leaves(selectors, prover),
        point,
        root,
        shape.log_rows(),
        PACKING_LOG,
    )?;

    // Each limb has a signed, bounded integer equation. Exponentiating
    // it gives a product equal to one. The fourth root is padding.
    let point = exchange.challenge(FOLD_LOG)?;
    let (carry_point, carry_claim) = gkr::reduce_dense(
        exchange,
        &mut masks,
        leaves(carries, prover),
        point,
        gkr::transcript_masks::Affine::public(F::ONE),
        shape.log_rows() + PACKING_LOG,
        layout.aux_tree_log(),
    )?;

    let selector_batch = exchange.scalar()?;
    let carry_batch = exchange.scalar()?;
    data_claim.add_scaled(&selector_claim, selector_batch);
    data_claim.add_scaled(&carry_claim, carry_batch);
    let (mut target, mask_weights) = masks.finish(exchange, data_claim)?;
    target += project(
        selectors,
        &selector_point,
        selector_batch,
        layout.start(),
        padding_weights,
    );
    target += project(
        carries,
        &carry_point,
        carry_batch,
        layout.start(),
        padding_weights,
    );
    Some(ProductClaim {
        data_point,
        data_scale: F::ONE,
        target,
        mask_weights,
    })
}

fn leaves(factors: &[Factor], prover: Option<&Prover<'_>>) -> Option<Vec<F>> {
    prover.map(|p| {
        factors
            .iter()
            .map(|&factor| factor.value(p.padded))
            .collect()
    })
}

fn project(factors: &[Factor], point: &[F], batch: F, start: usize, weights: &mut [F]) -> F {
    let mut constant = batch;
    for (factor, mut weight) in factors.iter().zip(equality_table(point)) {
        weight *= batch;
        constant += project_factor(*factor, weight, start, weights);
    }
    constant
}

pub(super) fn project_factor(factor: Factor, weight: F, start: usize, weights: &mut [F]) -> F {
    let coefficient = F::from_bytes(factor.coefficient);
    match factor.address {
        Some(bit) => {
            if coefficient != F::ZERO {
                weights[(bit.get() - 1) as usize - start] += weight * coefficient;
            }
            F::ZERO
        }
        None if coefficient == F::ONE => F::ZERO,
        None => weight * (coefficient + F::ONE),
    }
}

pub(super) fn padding_terms(shape: Shape, start: usize, weights: &[F]) -> Vec<Weights> {
    let mut terms = Vec::new();
    let mut column = start / shape.rows();
    let mut row = start % shape.rows();
    let mut remaining = weights;
    while !remaining.is_empty() {
        let len = (shape.rows() - row).min(remaining.len());
        let (part, rest) = remaining.split_at(len);
        let mut rows = vec![F::ZERO; shape.rows()];
        rows[row..row + len].copy_from_slice(part);
        let mut columns = vec![F::ZERO; shape.columns()];
        columns[column] = F::ONE;
        terms.push((rows, columns));
        remaining = rest;
        column += 1;
        row = 0;
    }
    terms
}

fn selectors(
    layout: Layout,
    shape: Shape,
    announced: &[u128],
    powers: &Powers,
    inverse: bool,
) -> Vec<Factor> {
    let lanes = shape.columns() * FOLD_LANES;
    let mut factors = vec![Factor::ONE; lanes * WORD_BITS];
    for bit in 0..layout.fold_bits {
        let exponent = 1u128 << bit;
        let positive = powers.at(exponent);
        let negative = powers.at(u128::MAX - exponent);
        for (i, &masked) in announced.iter().enumerate() {
            let at = layout.start() + i * WORD_BITS + bit;
            let selected = if (masked & exponent == 0) ^ inverse {
                positive
            } else {
                negative
            };
            factors[bit * lanes + i] = Factor::power(at, selected);
        }
    }
    if !inverse {
        for (i, &masked) in announced.iter().enumerate() {
            factors[layout.fold_bits * lanes + i] = Factor::constant(powers.at(masked));
        }
    }
    factors
}

type LimbDigits = [u128; ARITHMETIC_FOLDS];

// Doubling and subtracting the Pallas modulus each propagate one bit.
// The combined incoming and outgoing corrections are -1, 0, or 1.
const CARRY_STATES: usize = 3;
const CARRY_PAIRS: usize = CARRY_STATES * CARRY_STATES;

struct DoublingPowers {
    modulus: LimbDigits,
    adjustments: [[F; 2 * CARRY_PAIRS]; ARITHMETIC_FOLDS],
}

impl DoublingPowers {
    fn new(powers: &Powers) -> Self {
        let modulus = modulus();
        let adjustments = std::array::from_fn(|limb| {
            std::array::from_fn(|index| {
                let reduced = index / CARRY_PAIRS;
                let incoming = (index / CARRY_STATES % CARRY_STATES) as i128 - 1;
                let outgoing = (index % CARRY_STATES) as i128 - 1;
                exponent(
                    powers,
                    incoming
                        - OPENING_RADIX as i128 * outgoing
                        - reduced as i128 * modulus[limb] as i128,
                )
            })
        });
        Self {
            modulus,
            adjustments,
        }
    }
}

/// Maintain a canonical Pallas coefficient and the three binary-field images
/// of its digits as the coefficient is doubled. If a digit changes from d to
/// 2d + k, its image changes by squaring and multiplying by the fixed image of k.
struct CoefficientPowers {
    digits: LimbDigits,
    images: [F; ARITHMETIC_FOLDS],
}

impl CoefficientPowers {
    fn new(weight: Fp, powers: &Powers) -> Self {
        let digits = digits(weight);
        Self {
            digits,
            images: digits.map(|digit| powers.row_image(digit)),
        }
    }

    fn double(&mut self, powers: &DoublingPowers) {
        let mut carry = [0; ARITHMETIC_FOLDS + 1];
        let mut borrow = [0; ARITHMETIC_FOLDS + 1];
        for i in 0..ARITHMETIC_FOLDS {
            let doubled = 2 * self.digits[i] + carry[i];
            carry[i + 1] = doubled >> LIMB_BITS;
            self.digits[i] = doubled & (OPENING_RADIX - 1);
        }
        debug_assert_eq!(carry[ARITHMETIC_FOLDS], 0);
        let reduce = self
            .digits
            .iter()
            .rev()
            .cmp(powers.modulus.iter().rev())
            .is_ge();
        if reduce {
            for i in 0..ARITHMETIC_FOLDS {
                let difference = OPENING_RADIX + self.digits[i] - powers.modulus[i] - borrow[i];
                borrow[i + 1] = 1 - (difference >> LIMB_BITS);
                self.digits[i] = difference & (OPENING_RADIX - 1);
            }
            debug_assert_eq!(borrow[ARITHMETIC_FOLDS], 0);
        }
        for (i, image) in self.images.iter_mut().enumerate() {
            let incoming = (1 + carry[i] - borrow[i]) as usize;
            let outgoing = (1 + carry[i + 1] - borrow[i + 1]) as usize;
            let index = usize::from(reduce) * CARRY_PAIRS + incoming * CARRY_STATES + outgoing;
            *image = image.square() * powers.adjustments[i][index];
        }
    }
}

struct RecompositionCoefficients {
    factors: Vec<Factor>,
    target: LimbDigits,
    bounds: LimbDigits,
    sums: LimbDigits,
}

fn recomposition_coefficients(
    layout: Layout,
    arithmetic: &ArithmeticClaim<'_>,
    announced: &[u128],
    powers: &Powers,
    join: bool,
    witness: Option<&Packed>,
) -> Option<RecompositionCoefficients> {
    if arithmetic.pallas_masks.len() != layout.pallas_words() {
        return None;
    }
    let rows = if join {
        layout.term_count() + layout.aux_bits() + 1
    } else {
        1 << layout.aux_tree_log()
    };
    let mut factors = vec![Factor::ONE; FOLD_LANES * rows];
    let mut bounds = [0; ARITHMETIC_FOLDS];
    let mut sums = [0; ARITHMETIC_FOLDS];
    let mut factor_rows = factors.chunks_exact_mut(FOLD_LANES);
    let mut append = |bit, powers: &CoefficientPowers| {
        let row = factor_rows.next().expect("one factor row per coefficient");
        for i in 0..ARITHMETIC_FOLDS {
            row[i] = Factor::power(bit, powers.images[i]);
            bounds[i] += powers.digits[i];
        }
        if witness.is_some_and(|w| w.bit(bit)) {
            for (sum, digit) in sums.iter_mut().zip(powers.digits) {
                *sum += digit;
            }
        }
    };

    let doubling = DoublingPowers::new(powers);
    let mut target = arithmetic.value;
    let radix = Fp::from_u128(OPENING_RADIX);
    let mut power = Fp::ONE;
    for (digit, fold) in announced.chunks_exact(arithmetic.columns.len()).enumerate() {
        for (column, (&masked, &column_weight)) in fold.iter().zip(arithmetic.columns).enumerate() {
            let start = layout.start() + (digit * arithmetic.columns.len() + column) * WORD_BITS;
            let weight = power * column_weight;
            target -= weight * Fp::from_u128(masked);
            let mut positive = CoefficientPowers::new(weight, powers);
            let mut negative = CoefficientPowers::new(-weight, powers);
            for bit in 0..layout.fold_bits {
                let selected = if masked >> bit & 1 == 0 {
                    &positive
                } else {
                    &negative
                };
                append(start + bit, selected);
                positive.double(&doubling);
                negative.double(&doubling);
            }
        }
        power *= radix;
    }
    for (i, &weight) in arithmetic.pallas_masks.iter().enumerate() {
        let mut coefficient = CoefficientPowers::new(weight, powers);
        for j in 0..256 {
            append(layout.pallas_start() + 256 * i + j, &coefficient);
            coefficient.double(&doubling);
        }
    }
    Some(RecompositionCoefficients {
        factors,
        target: digits(target),
        bounds,
        sums,
    })
}

fn modulus() -> [u128; ARITHMETIC_FOLDS] {
    let mut limbs = digits(-Fp::ONE);
    // The modulus is odd, so adding one to the low limb cannot carry.
    limbs[0] += 1;
    limbs
}

fn normalize(mut limbs: [u128; ARITHMETIC_FOLDS]) -> [u128; ARITHMETIC_FOLDS] {
    for i in 0..ARITHMETIC_FOLDS - 1 {
        limbs[i + 1] += limbs[i] >> LIMB_BITS;
        limbs[i] &= OPENING_RADIX - 1;
    }
    limbs
}

fn honest_carries(layout: Layout, sums: LimbDigits, target: LimbDigits) -> Option<u128> {
    // Compare radix-B integers by their most significant limbs first.
    let normalized = normalize(sums);
    let prime = modulus();
    let scaled_target = |q| normalize(std::array::from_fn(|i| q * prime[i] + target[i]));
    let mut lo = 0;
    let mut hi = 1u128 << layout.quotient_bits;
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if scaled_target(mid)
            .iter()
            .rev()
            .cmp(normalized.iter().rev())
            .is_le()
        {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if scaled_target(lo) != normalized {
        return None;
    }
    let mut encoded = lo;
    let mut carry = 0i128;
    for i in 0..ARITHMETIC_FOLDS {
        let numerator = sums[i] as i128 - (lo * prime[i] + target[i]) as i128 + carry;
        if numerator % OPENING_RADIX as i128 != 0 {
            return None;
        }
        carry = numerator / OPENING_RADIX as i128;
        if i + 1 < ARITHMETIC_FOLDS {
            let value = u128::try_from(carry + layout.carry_bias()).ok()?;
            if value > low_bits(layout.carry_bits) {
                return None;
            }
            encoded |= value << (layout.quotient_bits + i * layout.carry_bits);
        }
    }
    (carry == 0).then_some(encoded)
}

fn recomposition(
    layout: Layout,
    coefficients: RecompositionCoefficients,
    carries: u128,
    powers: &Powers,
) -> Option<Vec<Factor>> {
    let RecompositionCoefficients {
        mut factors,
        target,
        mut bounds,
        ..
    } = coefficients;
    let prime = modulus();
    let terms = layout.term_count();
    // sum_i digit_i * b_i - p_l * q - target_l + carry_in
    //     - B * carry_out = 0. Signed carries are encoded with a bias.
    for limb in 0..ARITHMETIC_FOLDS {
        let mut constant = -(target[limb] as i128);
        if limb > 0 {
            constant -= layout.carry_bias();
        }
        if limb + 1 < ARITHMETIC_FOLDS {
            constant += OPENING_RADIX as i128 * layout.carry_bias();
        }
        for i in 0..layout.aux_bits() {
            let coefficient = if i < layout.quotient_bits {
                -((prime[limb] as i128) << i)
            } else {
                let i = i - layout.quotient_bits;
                let carry = i / layout.carry_bits + 1;
                let weight = 1i128 << (i % layout.carry_bits);
                if carry == limb {
                    weight
                } else if carry == limb + 1 {
                    -(OPENING_RADIX as i128) * weight
                } else {
                    0
                }
            };
            let signed = if carries >> i & 1 == 0 {
                coefficient
            } else {
                constant += coefficient;
                -coefficient
            };
            bounds[limb] = bounds[limb].checked_add(coefficient.unsigned_abs())?;
            let bit = layout.aux_start() + i;
            factors[FOLD_LANES * (terms + i) + limb] = Factor::power(bit, exponent(powers, signed));
        }
        if bounds[limb].checked_add(constant.unsigned_abs())? == u128::MAX {
            return None;
        }
        factors[FOLD_LANES * (terms + layout.aux_bits()) + limb] =
            Factor::constant(exponent(powers, constant));
    }
    Some(factors)
}

fn exponent(powers: &Powers, signed: i128) -> F {
    if signed < 0 {
        powers.at(u128::MAX - signed.unsigned_abs())
    } else {
        powers.at(signed as u128)
    }
}

fn low_bits(bits: usize) -> u128 {
    u128::MAX >> (u128::BITS as usize - bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubled_images_match_canonical_pallas_digits() {
        let powers = Powers::new();
        let doubling = DoublingPowers::new(&powers);
        for mut weight in [
            Fp::ZERO,
            Fp::ONE,
            -Fp::ONE,
            Fp::from_u128((1 << 86) - 1),
            Fp::from_u128(u128::MAX),
            -Fp::from_u128(0xaf7a_fab7_13a5_41be),
        ] {
            let mut coefficient = CoefficientPowers::new(weight, &powers);
            for _ in 0..256 {
                let expected = digits(weight);
                assert_eq!(coefficient.digits, expected);
                assert_eq!(
                    coefficient.images,
                    expected.map(|digit| powers.row_image(digit))
                );
                weight = weight.double();
                coefficient.double(&doubling);
            }
        }
    }
}
