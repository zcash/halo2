//! Field operations for the native relation and sampled-prime projections.

use crate::plonk::bitz::{akita::field::Fq2, transcript::Blake3Transcript};

use super::prime::Prime;

pub(super) trait Arithmetic: Copy {
    type Elem: Copy + Eq;
    const ZERO: Self::Elem;
    fn one(self) -> Self::Elem;
    fn add(self, a: Self::Elem, b: Self::Elem) -> Self::Elem;
    fn sub(self, a: Self::Elem, b: Self::Elem) -> Self::Elem;
    fn mul(self, a: Self::Elem, b: Self::Elem) -> Self::Elem;
    fn integer(self, value: u64) -> Self::Elem;
    fn sample(self, transcript: &mut Blake3Transcript) -> Self::Elem;
    fn encode(self, value: Self::Elem, out: &mut Vec<u8>);
    fn decode(self, input: &mut &[u8]) -> Option<Self::Elem>;

    fn neg(self, a: Self::Elem) -> Self::Elem {
        self.sub(Self::ZERO, a)
    }

    fn eq_table(self, point: &[Self::Elem]) -> Vec<Self::Elem> {
        let mut weights = vec![Self::ZERO; 1 << point.len()];
        weights[0] = self.one();
        for (i, &challenge) in point.iter().enumerate() {
            let half = 1 << i;
            let (lo, hi) = weights[..2 * half].split_at_mut(half);
            for (left, right) in lo.iter_mut().zip(hi) {
                *right = self.mul(*left, challenge);
                *left = self.sub(*left, *right);
            }
        }
        weights
    }

    fn dot(self, left: &[Self::Elem], right: &[Self::Elem]) -> Self::Elem {
        left.iter()
            .zip(right)
            .fold(Self::ZERO, |sum, (&a, &b)| self.add(sum, self.mul(a, b)))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Akita;

impl Arithmetic for Akita {
    type Elem = Fq2;
    const ZERO: Fq2 = Fq2::ZERO;
    fn one(self) -> Fq2 {
        Fq2::ONE
    }
    fn add(self, a: Fq2, b: Fq2) -> Fq2 {
        a + b
    }
    fn sub(self, a: Fq2, b: Fq2) -> Fq2 {
        a - b
    }
    fn mul(self, a: Fq2, b: Fq2) -> Fq2 {
        a * b
    }
    fn integer(self, value: u64) -> Fq2 {
        Fq2::from_coordinates([value.into(), 0])
    }
    fn sample(self, transcript: &mut Blake3Transcript) -> Fq2 {
        Fq2::sample(transcript)
    }
    fn encode(self, value: Fq2, out: &mut Vec<u8>) {
        out.extend_from_slice(&value.to_bytes());
    }
    fn decode(self, input: &mut &[u8]) -> Option<Fq2> {
        let (word, rest) = input.split_first_chunk()?;
        *input = rest;
        Fq2::from_bytes(word)
    }
}

impl Arithmetic for Prime {
    type Elem = u64;
    const ZERO: u64 = 0;
    fn one(self) -> u64 {
        self.one
    }
    fn add(self, a: u64, b: u64) -> u64 {
        self.add(a, b)
    }
    fn sub(self, a: u64, b: u64) -> u64 {
        self.sub(a, b)
    }
    fn mul(self, a: u64, b: u64) -> u64 {
        self.mul(a, b)
    }
    fn integer(self, value: u64) -> u64 {
        self.word(value)
    }
    fn sample(self, transcript: &mut Blake3Transcript) -> u64 {
        self.challenge(transcript)
    }
    fn encode(self, value: u64, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.canonical(value).to_le_bytes());
    }
    fn decode(self, input: &mut &[u8]) -> Option<u64> {
        let (word, rest) = input.split_first_chunk()?;
        let value = u64::from_le_bytes(*word);
        *input = rest;
        (value < self.modulus).then(|| self.from_canonical(value))
    }
}

/// A quadratic challenge field over a sampled prime q = 5 mod 8.
#[derive(Clone, Copy)]
pub(super) struct Projected(pub(super) Prime);

impl Arithmetic for Projected {
    type Elem = [u64; 2];
    const ZERO: Self::Elem = [0; 2];
    fn one(self) -> Self::Elem {
        [self.0.one, 0]
    }
    fn add(self, a: Self::Elem, b: Self::Elem) -> Self::Elem {
        std::array::from_fn(|i| self.0.add(a[i], b[i]))
    }
    fn sub(self, a: Self::Elem, b: Self::Elem) -> Self::Elem {
        std::array::from_fn(|i| self.0.sub(a[i], b[i]))
    }
    fn mul(self, [a, b]: Self::Elem, [c, d]: Self::Elem) -> Self::Elem {
        let q = self.0;
        let ac = q.mul(a, c);
        let bd = q.mul(b, d);
        [
            q.add(ac, q.add(bd, bd)),
            q.sub(q.sub(q.mul(q.add(a, b), q.add(c, d)), ac), bd),
        ]
    }
    fn integer(self, value: u64) -> Self::Elem {
        [self.0.word(value), 0]
    }
    fn sample(self, transcript: &mut Blake3Transcript) -> Self::Elem {
        std::array::from_fn(|_| self.0.challenge(transcript))
    }
    fn encode(self, value: Self::Elem, out: &mut Vec<u8>) {
        for coordinate in value {
            self.0.encode(coordinate, out);
        }
    }
    fn decode(self, input: &mut &[u8]) -> Option<Self::Elem> {
        Some([self.0.decode(input)?, self.0.decode(input)?])
    }
}
