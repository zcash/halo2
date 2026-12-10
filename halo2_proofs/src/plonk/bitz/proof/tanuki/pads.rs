//! Precommit transcript pads before the checking primes are known.

use std::ops::Range;

use num_bigint::{BigInt, BigUint, Sign};

use crate::plonk::bitz::{
    akita::field::Fq2,
    circuit::relation::{Packed, WordShape},
    pcs::random_mask_fields,
};

use super::{
    masked::{Affine, Layout},
    prime::Prime,
};

const WORD_BITS: usize = u64::BITS as usize;
// Modulo three 64-bit primes, the statistical distance for each 336-bit
// integer pad is bounded by 2^-146. The two coordinates are independent.
const FIELD_MASK_BITS: usize = 336;
const PRODUCT_MASK_BITS: usize = 2 * FIELD_MASK_BITS + 2;
const QUOTIENT_HIDING_BITS: usize = 160;

#[derive(Clone, Copy)]
struct Span {
    range_start: usize,
    bit: usize,
    width: usize,
}

impl Span {
    fn views(self) -> impl Iterator<Item = WordShape> {
        (0..self.width)
            .step_by(WORD_BITS)
            .map(move |offset| WordShape {
                bit: self.bit + offset,
                width: (self.width - offset).min(WORD_BITS) as u8,
            })
    }

    fn range(self) -> Range<usize> {
        self.range_start..self.range_start + self.width.div_ceil(WORD_BITS)
    }

    fn write_big(self, witness: &mut Packed, value: &BigUint) -> Option<()> {
        (value.bits() <= self.width as u64).then_some(())?;
        let digits = value.to_u64_digits();
        for (i, word) in self.views().enumerate() {
            witness
                .write(word, digits.get(i).copied().unwrap_or(0))
                .ok()?;
        }
        Some(())
    }

    fn read(self, witness: &Packed) -> BigUint {
        BigUint::from_slice(
            &self
                .views()
                .flat_map(|word| {
                    let word = witness.read(word);
                    [word as u32, (word >> 32) as u32]
                })
                .collect::<Vec<_>>(),
        )
    }

    fn residue(self, witness: &Packed, prime: Prime) -> u64 {
        let values: Vec<_> = self.views().map(|word| witness.read(word)).collect();
        values.into_iter().rev().fold(0, |sum, word| {
            prime.add(prime.mul(sum, prime.radix()), prime.word(word))
        })
    }
}

pub(super) struct Pads {
    start: usize,
    end: usize,
    quotient: Span,
    pub(super) quotient_bits: usize,
    projected: Vec<[Span; 2]>,
    native: Span,
    views: Vec<WordShape>,
}

impl Pads {
    pub(super) fn new(
        start: usize,
        quotient_bits: usize,
        projections: Layout,
        native: Layout,
    ) -> Self {
        let start = start.next_multiple_of(WORD_BITS);
        let mut end = start;
        let mut views = Vec::new();
        let mut allocate = |width| {
            let span = Span {
                range_start: views.len(),
                bit: end,
                width,
            };
            views.extend(span.views());
            end += width;
            span
        };
        let quotient = allocate(quotient_bits + QUOTIENT_HIDING_BITS);
        let mut product_widths = vec![FIELD_MASK_BITS; projections.words()];
        for [_, _, c] in projections.triples() {
            product_widths[c] = PRODUCT_MASK_BITS;
        }
        let projected = product_widths
            .iter()
            .map(|&width| [allocate(width), allocate(width)])
            .collect();
        let native = allocate(native.words() * 2 * WORD_BITS);
        Self {
            start,
            end: end.next_multiple_of(WORD_BITS),
            quotient,
            quotient_bits,
            projected,
            native,
            views,
        }
    }

    pub(super) fn data_bits(&self) -> usize {
        self.end
    }

    pub(super) fn word_count(&self) -> usize {
        self.views.len()
    }

    pub(super) fn bind_layout(&self) -> &[WordShape] {
        &self.views
    }

    pub(super) fn native_layout(&self) -> impl Iterator<Item = WordShape> {
        self.native.views()
    }

    pub(super) fn quotient_bytes(&self) -> usize {
        (self.quotient.width + 1).div_ceil(u8::BITS as usize)
    }

    pub(super) fn fill(
        &self,
        witness: &mut Packed,
        projections: Layout,
        native: Layout,
    ) -> Option<Vec<Fq2>> {
        let count = (self.end - self.start) / WORD_BITS;
        for (pair, bytes) in witness.words[self.start / WORD_BITS..self.end / WORD_BITS]
            .chunks_mut(2)
            .zip(random_mask_fields(count.div_ceil(2))?)
        {
            for (word, bytes) in pair.iter_mut().zip(bytes.to_bytes().as_chunks::<8>().0) {
                *word = u64::from_le_bytes(*bytes);
            }
        }
        for [a, b, c] in projections.triples() {
            let [a0, a1] = self.projected[a].map(|span| span.read(witness));
            let [b0, b1] = self.projected[b].map(|span| span.read(witness));
            self.projected[c][0].write_big(witness, &(&a0 * &b0 + (&a1 * &b1 << 1)))?;
            self.projected[c][1].write_big(witness, &(a0 * b1 + a1 * b0))?;
        }
        let mut native_pads: Vec<_> = self
            .native
            .views()
            .collect::<Vec<_>>()
            .chunks_exact(2)
            .map(|pair| {
                let mut raw = [0; 16];
                for (bytes, &word) in raw.chunks_exact_mut(8).zip(pair) {
                    bytes.copy_from_slice(&witness.read(word).to_le_bytes());
                }
                loop {
                    if let Some(value) = Fq2::from_bytes(&raw) {
                        return Some(value);
                    }
                    raw = random_mask_fields(1)?[0].to_bytes();
                }
            })
            .collect::<Option<_>>()?;
        native.prepare(super::field::Akita, &mut native_pads);
        for (word, bytes) in self.native.views().zip(native_pads.iter().flat_map(|pad| {
            let bytes = pad.to_bytes();
            let (chunks, []) = bytes.as_chunks::<8>() else {
                unreachable!()
            };
            [u64::from_le_bytes(chunks[0]), u64::from_le_bytes(chunks[1])]
        })) {
            witness.write(word, bytes).ok()?;
        }
        Some(native_pads)
    }

    pub(super) fn mask_quotient(&self, witness: &Packed, quotient: BigInt) -> BigInt {
        quotient
            + BigInt::from_biguint(Sign::Plus, self.quotient.read(witness))
            + (BigInt::from(1u8) << self.quotient_bits)
    }

    pub(super) fn unbias(&self, masked: BigInt) -> BigInt {
        masked - (BigInt::from(1u8) << self.quotient_bits)
    }

    pub(super) fn projection_pads(&self, witness: &Packed, q: Prime) -> Vec<[u64; 2]> {
        self.projected
            .iter()
            .map(|spans| spans.map(|span| span.residue(witness, q)))
            .collect()
    }

    pub(super) fn quotient_residue(&self, witness: &Packed, q: Prime) -> u64 {
        self.quotient.residue(witness, q)
    }

    pub(super) fn quotient_words(&self) -> Range<usize> {
        self.quotient.range()
    }

    pub(super) fn add_projected(
        &self,
        q: Prime,
        claims: &mut [Vec<u64>; 2],
        target: &Affine<[u64; 2]>,
        at: usize,
    ) {
        for &(index, [a, b]) in &target.terms {
            let [left, right] = self.projected[index];
            for (weights, span, coeff) in [
                (0, left, a),
                (0, right, q.add(b, b)),
                (1, left, b),
                (1, right, a),
            ] {
                let mut weight = q.sub(0, coeff);
                for index in span.range() {
                    let slot = &mut claims[weights][at + index];
                    *slot = q.add(*slot, weight);
                    weight = q.mul(weight, q.radix());
                }
            }
        }
    }
}
