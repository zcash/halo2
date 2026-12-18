//! Private BitZ opening for the bit sumcheck over the fp64 extension.
//!
//! The data lanes check two integer row folds. Spare lanes check the
//! Pallas bridge under three fresh prime projections and the recomposition
//! of the two extension coordinates. All auxiliary leaves are affine in bits of
//! pads committed alongside the witness.

mod integer_folds;
mod prime_fingerprints;

use std::{num::NonZeroU32, time::Instant};

use ff::{Field, FromUniformBytes, PrimeField};
use pasta_curves::pallas::Base as Fp;

use self::{
    integer_folds::{integer_folds_prefix, row_claim, row_images, Powers, POWERS},
    prime_fingerprints::Canonical,
};
use super::{
    beep, equality_table, gkr, Exchange, Packed, Shape, SumClaimGf, Weights, ARITHMETIC_FOLDS, F,
    FOLD_LANES, FOLD_LOG,
};
use crate::plonk::hinoki::{
    fp64_field::{Fq2, MODULUS},
    proof::reductions::masked_pallas,
};

pub(in crate::plonk::hinoki) const LIMB_BITS: usize = 20;
pub(in crate::plonk::hinoki) const LIMBS: usize = 255_usize.div_ceil(LIMB_BITS);
pub(in crate::plonk::hinoki) const COLUMNS: usize = 2 * LIMBS - 1;

const WORD_BITS: usize = 128;
const COORDINATES: usize = ARITHMETIC_FOLDS;
const CONGRUENCES: usize = prime_fingerprints::COUNT + COORDINATES;
/// Bounds the quotient and the number of summands in each congruence.
/// Every exact integer check then has absolute residual below 2^90.
const QUOTIENT_BITS: usize = 24;
const QUOTIENT_LIMIT: u64 = 1 << QUOTIENT_BITS;
const QUOTIENT_BYTES: usize = QUOTIENT_BITS.div_ceil(8);

#[derive(Clone, Copy)]
pub(in crate::plonk::hinoki) struct Layout {
    pub(in crate::plonk::hinoki) shape: Shape,
    first_bit: usize,
    pallas: masked_pallas::Layout,
    active_columns: usize,
    pub(in crate::plonk::hinoki) column_bits: usize,
}

impl Layout {
    pub(in crate::plonk::hinoki) fn new(
        mut shape: Shape,
        witness_bits: usize,
        pallas: masked_pallas::Layout,
        column_bits: usize,
        arithmetic_bits: Option<usize>,
    ) -> Option<Self> {
        // Keep the row count used for binary placement. A full witness grid
        // can leave too little space for the bridge pads. Widen it until the
        // pads and auxiliary lanes fit, recomputing the fold and round counts.
        let layout = loop {
            let active_columns =
                arithmetic_bits.map_or(shape.columns(), |bits| bits.div_ceil(shape.rows()).max(1));
            let layout = Self {
                shape,
                first_bit: witness_bits.next_multiple_of(WORD_BITS),
                pallas,
                active_columns,
                column_bits,
            };
            if shape.columns() >= CONGRUENCES && layout.end_word() <= 1 << shape.log_packed_len() {
                break layout;
            }
            shape = Shape::new(shape.log_rows(), shape.columns_log + 1)?;
        };
        let pallas_terms = COLUMNS * column_bits + pallas.words() * 256 + QUOTIENT_BITS;
        let fp64_terms = layout.folds() * layout.fold_bits()
            + layout.shape.log_bits() * 2 * WORD_BITS
            + COLUMNS * column_bits;
        let max_leaves = pallas_terms.max(fp64_terms) + QUOTIENT_BITS + 1;
        (layout.active_columns <= shape.columns()
            && column_bits > 0
            && column_bits <= 63
            && max_leaves <= 2 * shape.rows()
            && max_leaves < QUOTIENT_LIMIT as usize)
            .then_some(layout)
    }

    fn folds(self) -> usize {
        self.active_columns * COORDINATES
    }

    fn lane(self, index: usize) -> usize {
        let fold = index / self.active_columns;
        let column = index % self.active_columns;
        fold * self.shape.columns() + column
    }

    fn announcement_index(self, lane: usize) -> Option<usize> {
        let fold = lane / self.shape.columns();
        let column = lane % self.shape.columns();
        (fold < COORDINATES && column < self.active_columns)
            .then_some(fold * self.active_columns + column)
    }

    pub(in crate::plonk::hinoki) fn active_columns(self) -> usize {
        self.active_columns
    }

    fn fold_bits(self) -> usize {
        u64::BITS as usize + self.shape.log_rows()
    }

    pub(super) fn integer_bytes(self) -> usize {
        // One masked fold per active column and coordinate, a Pallas
        // quotient, and one quotient per congruence.
        self.folds() * self.fold_bits().div_ceil(8) + (1 + CONGRUENCES) * QUOTIENT_BYTES
    }

    pub(in crate::plonk::hinoki) fn column_start(self) -> usize {
        self.first_bit + self.folds() * WORD_BITS
    }

    fn round_start(self) -> usize {
        (self.column_start() + COLUMNS * 64).next_multiple_of(WORD_BITS)
    }

    fn pallas_start(self) -> usize {
        self.round_start() + self.shape.log_bits() * 2 * WORD_BITS
    }

    fn quotient_start(self) -> usize {
        self.pallas_start() + self.pallas.words() * 256
    }

    pub(super) fn end_word(self) -> usize {
        (self.quotient_start() + (CONGRUENCES + 1) * 64).div_ceil(WORD_BITS)
    }

    pub(super) fn gkr_layout(self) -> gkr::MaskLayout {
        let arity = self.shape.columns_log + FOLD_LOG + self.shape.log_rows();
        gkr::MaskLayout::new(self.shape).with_tree(arity, 1)
    }

    pub(in crate::plonk::hinoki) fn pad(self, data: &Packed) -> Option<Padding> {
        let mut witness = Packed {
            words: data.words.clone(),
        };
        let start = self.first_bit / 64;
        let end = 2 * self.end_word();
        let tail = witness.words.get_mut(start..end)?;
        if tail.iter().any(|&word| word != 0) {
            return None;
        }
        let randomness = beep::random_fields(tail.len() / 2)?;
        for (slot, pad) in tail.chunks_exact_mut(2).zip(randomness) {
            let bytes = pad.to_bytes();
            slot[0] = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            slot[1] = u64::from_le_bytes(bytes[8..].try_into().unwrap());
        }
        let mut rounds = vec![[Fq2::ZERO; 2]; self.shape.log_bits()];
        let start = self.round_start() / 64;
        for (i, pad) in rounds.as_flattened_mut().iter_mut().enumerate() {
            let slot = &mut witness.words[start + 2 * i..][..2];
            loop {
                let bytes = std::array::from_fn(|j| slot[j / 8].to_le_bytes()[j % 8]);
                if let Some(value) = Fq2::from_bytes(&bytes) {
                    *pad = value;
                    break;
                }
                let bytes = beep::random_fields(1)?[0].to_bytes();
                for (word, bytes) in slot.iter_mut().zip(bytes.as_chunks::<8>().0) {
                    *word = u64::from_le_bytes(*bytes);
                }
            }
        }
        let random = beep::random_fields(self.pallas.words() * 4)?;
        let mut arithmetic: Vec<_> = random
            .chunks_exact(4)
            .map(|chunk| {
                let mut entropy = [0; 64];
                for (block, field) in entropy.chunks_exact_mut(16).zip(chunk) {
                    block.copy_from_slice(&field.to_bytes());
                }
                Fp::from_uniform_bytes(&entropy)
            })
            .collect();
        self.pallas.prepare(&mut arithmetic);
        let start = self.pallas_start() / 64;
        for (slot, pad) in witness.words[start..].chunks_exact_mut(4).zip(&arithmetic) {
            for (word, bytes) in slot.iter_mut().zip(pad.to_repr().as_chunks::<8>().0) {
                *word = u64::from_le_bytes(*bytes);
            }
        }
        Some(Padding {
            witness,
            rounds,
            arithmetic,
        })
    }
}

pub(in crate::plonk::hinoki) struct Padding {
    pub(in crate::plonk::hinoki) witness: Packed,
    pub(in crate::plonk::hinoki) rounds: Vec<[Fq2; 2]>,
    pub(in crate::plonk::hinoki) arithmetic: Vec<Fp>,
}

pub(in crate::plonk::hinoki) struct Claim<'a> {
    pub(in crate::plonk::hinoki) rows: &'a [Vec<u128>; COORDINATES],
    pub(in crate::plonk::hinoki) columns: &'a [Fq2],
    pub(in crate::plonk::hinoki) terminal: Fq2,
    pub(in crate::plonk::hinoki) round_weights: &'a [Fq2],
    pub(in crate::plonk::hinoki) bridge_weights: &'a [Fq2; COLUMNS],
    pub(in crate::plonk::hinoki) announced_columns: &'a [u64; COLUMNS],
    pub(in crate::plonk::hinoki) pallas_target: Fp,
    pub(in crate::plonk::hinoki) pallas_weights: &'a [Fp],
}

pub(super) struct Prover<'a> {
    pub(super) data: &'a Packed,
    pub(super) padded: &'a Packed,
    pub(super) masks: &'a [F],
}

struct Tree {
    lane: usize,
    factors: Vec<Factor>,
}

fn low_bits(bits: usize) -> u128 {
    (1u128 << bits) - 1
}

fn word(witness: &Packed, start: usize, bits: usize) -> u128 {
    let lo = u128::from(witness.words[start / 64]);
    let hi = if bits > 64 {
        u128::from(witness.words[start / 64 + 1])
    } else {
        0
    };
    (lo | (hi << 64)) & low_bits(bits)
}

fn negative_image(powers: &Powers, exponent: u128) -> F {
    powers.at(u128::MAX - exponent)
}

fn masked_quotient(
    exchange: &mut Exchange<'_>,
    start: usize,
    value: Option<(&Packed, u64)>,
) -> Option<u64> {
    let masked = exchange.integer(QUOTIENT_BYTES, || {
        let (witness, clear) = value.expect("prover quotient");
        u128::from(clear) ^ word(witness, start, QUOTIENT_BITS)
    })?;
    (masked < u128::from(QUOTIENT_LIMIT)).then_some(masked as u64)
}

/// Encode a small-field congruence as one bounded integer product check.
/// The prover fixes the quotient with a precommitted XOR pad. The signed
/// integer check has magnitude far below the binary group's order.
fn congruence(
    exchange: &mut Exchange<'_>,
    powers: &Powers,
    terms: &[(usize, u64)],
    target: u64,
    modulus: u64,
    pad: usize,
    witness: Option<&Packed>,
) -> Option<Vec<Factor>> {
    let clear = if let Some(w) = witness {
        let sum: u128 = terms
            .iter()
            .filter(|&&(bit, _)| w.bit(bit))
            .map(|&(_, coefficient)| u128::from(coefficient))
            .sum();
        if sum % u128::from(modulus) != u128::from(target) {
            return None;
        }
        Some((w, u64::try_from(sum / u128::from(modulus)).ok()?))
    } else {
        None
    };
    let masked = masked_quotient(exchange, pad, clear)?;
    let mut factors = Vec::with_capacity(terms.len() + QUOTIENT_BITS + 1);
    factors.push(Factor::constant(negative_image(
        powers,
        u128::from(target) + u128::from(modulus) * u128::from(masked),
    )));
    factors.extend(
        terms
            .iter()
            .map(|&(bit, coefficient)| Factor::power(bit, powers.word_image(coefficient))),
    );
    for i in 0..QUOTIENT_BITS {
        let exponent = u128::from(modulus) << i;
        let image = if (masked >> i) & 1 == 0 {
            negative_image(powers, exponent)
        } else {
            powers.at(exponent)
        };
        factors.push(Factor::power(pad + i, image));
    }
    Some(factors)
}

fn pallas_bridge(layout: Layout, claim: &Claim<'_>) -> (Vec<(usize, Canonical)>, Canonical) {
    let mut terms = Vec::with_capacity(COLUMNS * layout.column_bits + 256 * layout.pallas.words());
    let mut target = claim.pallas_target;
    let mut weight = Fp::ONE;
    let radix = Fp::from(1u64 << LIMB_BITS);
    for (i, &masked) in claim.announced_columns.iter().enumerate() {
        target -= weight * Fp::from(masked);
        let start = layout.column_start() + 64 * i;
        let mut coefficient = weight;
        for j in 0..layout.column_bits {
            let signed = if (masked >> j) & 1 == 0 {
                coefficient
            } else {
                -coefficient
            };
            terms.push((start + j, Canonical::new(signed)));
            coefficient = coefficient.double();
        }
        weight *= radix;
    }
    let modulus = Canonical::modulus();
    for (i, &pad_weight) in claim.pallas_weights.iter().enumerate() {
        if pad_weight == Fp::ZERO {
            continue;
        }
        let start = layout.pallas_start() + 256 * i;
        let mut coefficient = Canonical::new(-pad_weight);
        for j in 0..256 {
            terms.push((start + j, coefficient));
            coefficient = coefficient.double(modulus);
        }
    }
    (terms, Canonical::new(target))
}

fn fingerprint_bridge(
    exchange: &mut Exchange<'_>,
    layout: Layout,
    powers: &Powers,
    claim: &Claim<'_>,
    witness: Option<&Packed>,
) -> Option<Vec<Vec<Factor>>> {
    let (terms, target) = pallas_bridge(layout, claim);
    let quotient = if let Some(w) = witness {
        let mut sum = prime_fingerprints::Sum::default();
        for &(bit, coefficient) in &terms {
            if w.bit(bit) {
                sum.add(coefficient);
            }
        }
        Some((w, sum.quotient(target, terms.len() as u64)?))
    } else {
        None
    };
    let pad = layout.quotient_start();
    // Both the columns and this masked quotient are bound before sampling
    // the primes. A false equality has a single fixed integer residual.
    let announced = masked_quotient(exchange, pad, quotient)?;
    let modulus = Canonical::modulus();
    prime_fingerprints::sample(&mut exchange.transcript)
        .into_iter()
        .enumerate()
        .map(|(i, prime)| {
            let q = u128::from(prime.modulus);
            let p = u128::from(prime.residue(modulus));
            let rhs = ((u128::from(prime.residue(target)) + p * u128::from(announced)) % q) as u64;
            let mut residues: Vec<_> = terms
                .iter()
                .map(|&(bit, value)| (bit, prime.residue(value)))
                .collect();
            for j in 0..QUOTIENT_BITS {
                let residue = (p << j) % q;
                let coefficient = if (announced >> j) & 1 == 0 {
                    (q - residue) % q
                } else {
                    residue
                };
                residues.push((pad + j, coefficient as u64));
            }
            congruence(
                exchange,
                powers,
                &residues,
                rhs,
                prime.modulus,
                pad + 64 * (1 + i),
                witness,
            )
        })
        .collect()
}

struct Fp64Equation {
    target: Fq2,
    terms: [Vec<(usize, u64)>; COORDINATES],
}

impl Fp64Equation {
    fn append(&mut self, bit: usize, width: usize, mut weight: Fq2, complemented: u128) {
        for offset in 0..width {
            let signed = if (complemented >> offset) & 1 == 0 {
                weight
            } else {
                Fq2::ZERO - weight
            };
            for (terms, coefficient) in self.terms.iter_mut().zip(signed.coordinates()) {
                if coefficient != 0 {
                    terms.push((bit + offset, coefficient as u64));
                }
            }
            weight = weight.double();
        }
    }
}

fn fp64_equation(layout: Layout, claim: &Claim<'_>, announced: &[u128]) -> Fp64Equation {
    let u = Fq2::from_coordinates([0, 1]);
    let columns = layout.active_columns;
    let mut equation = Fp64Equation {
        target: claim.terminal,
        terms: Default::default(),
    };
    for (i, &masked) in announced.iter().enumerate() {
        let col = claim.columns[i % columns];
        let weight = if i < columns { col } else { col * u };
        equation.target = equation.target - weight.scale(masked);
        equation.append(
            layout.first_bit + WORD_BITS * i,
            layout.fold_bits(),
            weight,
            masked,
        );
    }
    for (i, &weight) in claim.round_weights.iter().enumerate() {
        let start = layout.round_start() + WORD_BITS * i;
        equation.append(start, 64, weight, 0);
        equation.append(start + 64, 64, weight * u, 0);
    }
    for (i, (&weight, &masked)) in claim
        .bridge_weights
        .iter()
        .zip(claim.announced_columns)
        .enumerate()
    {
        equation.append(
            layout.column_start() + 64 * i,
            layout.column_bits,
            weight,
            masked.into(),
        );
    }
    equation
}

pub(super) fn reduce(
    exchange: &mut Exchange<'_>,
    layout: Layout,
    claim: &Claim<'_>,
    prover: Option<Prover<'_>>,
) -> Option<SumClaimGf<'static>> {
    let timing = prover.is_some() && std::env::var_os("HALO2_BITZ_OPENING_TIMINGS").is_some();
    let start = Instant::now();
    let powers = &*POWERS;
    let shape = layout.shape;
    let columns = shape.columns();
    let active_columns = layout.active_columns;
    let width = columns * FOLD_LANES;
    let folds = prover
        .as_ref()
        .map(|p| integer_folds_prefix(p.data, shape, claim.rows, active_columns));
    let padded = prover.as_ref().map(|p| p.padded);
    let mut announced = Vec::with_capacity(layout.folds());
    let mut trees = Vec::with_capacity(layout.folds() + 2 * CONGRUENCES);
    for i in 0..layout.folds() {
        let start = layout.first_bit + WORD_BITS * i;
        let bits = layout.fold_bits();
        let masked = exchange.integer(bits.div_ceil(8), || {
            folds.as_ref().unwrap()[i % active_columns][i / active_columns]
                ^ word(padded.unwrap(), start, bits)
        })?;
        if masked > low_bits(bits) {
            return None;
        }
        announced.push(masked);
        let factors = (0..bits)
            .map(|j| {
                let exponent = 1u128 << j;
                let image = if (masked >> j) & 1 == 0 {
                    negative_image(powers, exponent)
                } else {
                    powers.at(exponent)
                };
                Factor::power(start + j, image)
            })
            .collect();
        trees.push(Tree {
            lane: width + layout.lane(i),
            factors,
        });
    }
    let folded = Instant::now();
    let mut checks = fingerprint_bridge(exchange, layout, powers, claim, padded)?;
    let equation = fp64_equation(layout, claim, &announced);
    for (i, (terms, target)) in equation
        .terms
        .iter()
        .zip(equation.target.coordinates())
        .enumerate()
    {
        let start = layout.quotient_start() + 64 * (1 + prime_fingerprints::COUNT + i);
        checks.push(congruence(
            exchange,
            powers,
            terms,
            target as u64,
            MODULUS,
            start,
            padded,
        )?);
    }
    // The third data lane has unit images. Use five of its columns for
    // the congruences, with both branches available for long checks.
    for (i, mut factors) in checks.into_iter().enumerate() {
        if factors.len() > 2 * shape.rows() {
            return None;
        }
        let lane = COORDINATES * columns + i;
        if factors.len() > shape.rows() {
            let tail = factors.split_off(shape.rows());
            trees.push(Tree {
                lane: width + lane,
                factors: tail,
            });
        }
        trees.push(Tree { lane, factors });
    }
    let prepared = Instant::now();
    let images = row_images(powers, claim.rows);
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    let root = equality_table(&point)
        .into_iter()
        .enumerate()
        .fold(F::ZERO, |sum, (i, weight)| {
            let value = layout
                .announcement_index(i)
                .map_or(F::ONE, |index| powers.at(announced[index]));
            sum + weight * value
        });
    let aux = prover.as_ref().map(|p| {
        let trees = trees
            .iter()
            .map(|tree| {
                let leaves = tree
                    .factors
                    .iter()
                    .map(|&factor| factor.value(p.padded))
                    .collect();
                gkr::AuxiliaryTree::new(tree.lane, leaves)
            })
            .collect();
        (p.data, trees)
    });
    let mut masks =
        gkr::transcript_masks::State::new(layout.gkr_layout(), prover.as_ref().map(|p| p.masks));
    let (data_point, branch, terminal) = gkr::reduce_witness_with_auxiliary(
        exchange,
        shape,
        active_columns,
        &images,
        aux,
        point,
        gkr::transcript_masks::Affine::public(root),
        &mut masks,
        gkr::WitnessProducts::Reuse,
    )?;
    let (mut target, mask_weights) = masks.finish(exchange, terminal)?;
    let (lane_point, row_point) = data_point.split_at(shape.columns_log + FOLD_LOG);
    let lanes = equality_table(lane_point);
    let rows = equality_table(row_point);
    let branches = [F::ONE + branch, branch];
    let mut padding = vec![F::ZERO; layout.end_word() * WORD_BITS - layout.first_bit];
    for tree in trees {
        let scale = branches[tree.lane / width] * lanes[tree.lane % width];
        for (factor, &weight) in tree.factors.into_iter().zip(&rows) {
            target += project_factor(factor, scale * weight, layout.first_bit, &mut padding);
        }
    }
    let mut result = row_claim(shape, &images, &data_point, target)?;
    let [(rows, columns)] = result.terms.as_mut_slice() else {
        unreachable!()
    };
    columns[active_columns..].fill(F::ZERO);
    rows.iter_mut().for_each(|row| *row *= branches[0]);
    // The data forest sees zeroes at pad addresses. Remove its weights
    // there before opening the actual padded witness.
    for (offset, weight) in padding.iter_mut().enumerate() {
        let bit = layout.first_bit + offset;
        *weight += rows[bit % shape.rows()] * columns[bit / shape.rows()];
    }
    result
        .terms
        .extend(padding_terms(shape, layout.first_bit, &padding));
    result.mask_weights = mask_weights;
    if timing {
        eprintln!(
            "fp64_opening folds_ms={:.3} fingerprints_ms={:.3} gkr_ms={:.3}",
            (folded - start).as_secs_f64() * 1e3,
            (prepared - folded).as_secs_f64() * 1e3,
            prepared.elapsed().as_secs_f64() * 1e3,
        );
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::hinoki::{pcs::Wire, transcript::Blake3Transcript};

    #[test]
    fn integer_product_binds_the_masked_quotient() {
        let mut witness = Packed::new(128);
        witness.words[0] = 3;
        let pad_address = 64;
        witness.words[1] = 0x55;
        let terms = [(0, MODULUS - 9), (1, 12)];
        let mut exchange = Exchange {
            transcript: Blake3Transcript::with_domain("test private congruence"),
            wire: Wire::new(),
            compact_work: false,
        };
        let factors = congruence(
            &mut exchange,
            &POWERS,
            &terms,
            3,
            MODULUS,
            pad_address,
            Some(&witness),
        )
        .unwrap();
        let product = |witness: &Packed| {
            factors
                .iter()
                .fold(F::ONE, |value, factor| value * factor.value(witness))
        };
        assert_eq!(product(&witness), F::ONE);
        witness.words[1] ^= 1;
        assert_ne!(product(&witness), F::ONE);
        witness.words[1] ^= 1;
        witness.words[0] ^= 1;
        assert_ne!(product(&witness), F::ONE);
    }
}

#[derive(Clone, Copy)]
struct Factor {
    // Constants have no address. A bit factor is one plus its coefficient
    // times the bit at this nonzero, one-based address.
    address: Option<NonZeroU32>,
    coefficient: [u8; 16],
}

impl Factor {
    const fn constant(value: F) -> Self {
        Self {
            address: None,
            coefficient: value.bits().to_le_bytes(),
        }
    }

    fn power(bit: usize, selected: F) -> Self {
        let address = u32::try_from(bit + 1).expect("BitZ witness addresses fit u32");
        Self {
            address: NonZeroU32::new(address),
            coefficient: (selected + F::ONE).to_bytes(),
        }
    }

    fn value(self, witness: &Packed) -> F {
        let coefficient = F::from_bytes(self.coefficient);
        match self.address {
            Some(bit) if witness.bit((bit.get() - 1) as usize) => F::ONE + coefficient,
            Some(_) => F::ONE,
            None => coefficient,
        }
    }
}

fn project_factor(factor: Factor, weight: F, start: usize, weights: &mut [F]) -> F {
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

fn padding_terms(shape: Shape, start: usize, weights: &[F]) -> Vec<Weights> {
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
