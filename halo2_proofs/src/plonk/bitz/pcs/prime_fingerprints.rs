//! Fingerprint a bounded integer equality after committing its quotient.
//! Reduction to three distinct, freshly sampled 64-bit primes makes a
//! false equality depend on all three primes dividing the same residual.

use std::cmp::Ordering;

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::super::{counters, transcript::Blake3Transcript};

pub(in crate::plonk::bitz) const COUNT: usize = 3;

pub(in crate::plonk::bitz) fn sample(transcript: &mut Blake3Transcript) -> [Prime; COUNT] {
    let mut primes = [0; COUNT];
    for i in 0..COUNT {
        loop {
            let mut bytes = [0; 8];
            transcript.fill_sampling_bytes(&mut bytes);
            let candidate = u64::from_le_bytes(bytes) | (1u64 << 63) | 1;
            if !primes[..i].contains(&candidate) && is_prime(candidate) {
                transcript.absorb_slice(&candidate.to_le_bytes());
                primes[i] = candidate;
                break;
            }
        }
    }
    primes.map(Prime::new)
}

fn is_prime(n: u64) -> bool {
    counters::prime_test();
    if n < 2 {
        return false;
    }
    for small in [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
        if n % small == 0 {
            return n == small;
        }
    }
    let twos = (n - 1).trailing_zeros();
    let odd = (n - 1) >> twos;
    // Deterministic Miller–Rabin bases for unsigned 64-bit integers.
    'base: for a in [2, 325, 9_375, 28_178, 450_775, 9_780_504, 1_795_265_022] {
        let mut a = a % n;
        if a == 0 {
            continue;
        }
        let mut x = 1;
        let mut exponent = odd;
        while exponent != 0 {
            if exponent & 1 != 0 {
                x = mul_mod(x, a, n);
            }
            a = mul_mod(a, a, n);
            exponent >>= 1;
        }
        if x == 1 || x == n - 1 {
            continue;
        }
        for _ in 1..twos {
            x = mul_mod(x, x, n);
            if x == n - 1 {
                continue 'base;
            }
        }
        return false;
    }
    true
}

fn mul_mod(a: u64, b: u64, modulus: u64) -> u64 {
    counters::prime_mul();
    ((a as u128 * b as u128) % modulus as u128) as u64
}

/// Canonical nonnegative Pallas integer in little-endian machine words.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Canonical([u64; 4]);

impl Canonical {
    pub(in crate::plonk::bitz) fn new(value: Fp) -> Self {
        let bytes = value.to_repr();
        let words = bytes.as_chunks::<8>().0;
        Self(std::array::from_fn(|i| u64::from_le_bytes(words[i])))
    }

    pub(in crate::plonk::bitz) fn modulus() -> Self {
        let mut prime = Self::new(-Fp::ONE);
        // Pallas has an odd modulus, so this increment cannot carry.
        prime.0[0] += 1;
        prime
    }

    pub(in crate::plonk::bitz) fn double(self, modulus: Self) -> Self {
        // These canonical Pallas integers are below 2^255, so doubling
        // fits in four words and needs at most one modulus subtraction.
        let mut carry = 0;
        let doubled: [u64; 4] = self.0.map(|word| {
            let next = word << 1 | carry;
            carry = word >> 63;
            next
        });
        debug_assert_eq!(carry, 0);
        let mut borrow = false;
        let reduced = std::array::from_fn(|i| {
            let (difference, first) = doubled[i].overflowing_sub(modulus.0[i]);
            let (difference, second) = difference.overflowing_sub(u64::from(borrow));
            borrow = first || second;
            difference
        });
        Self(if borrow { doubled } else { reduced })
    }
}

/// Precompute the Montgomery weights for the upper three Pallas words.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Prime {
    pub(in crate::plonk::bitz) modulus: u64,
    inverse: u64,
    powers: [u64; 3],
}

impl Prime {
    fn new(modulus: u64) -> Self {
        let mut inverse = 1u64;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(modulus.wrapping_mul(inverse)));
        }
        let r = modulus.wrapping_neg();
        let r_squared = mul_mod(r, r, modulus);
        let mut prime = Self {
            modulus,
            inverse: inverse.wrapping_neg(),
            powers: [0; 3],
        };
        let r_cubed = prime.multiply(r_squared, r_squared);
        prime.powers = [r_squared, r_cubed, prime.multiply(r_cubed, r_squared)];
        prime
    }

    #[inline]
    fn multiply(self, a: u64, b: u64) -> u64 {
        counters::prime_mul();
        let value = u128::from(a) * u128::from(b);
        let correction =
            u128::from((value as u64).wrapping_mul(self.inverse)) * u128::from(self.modulus);
        let (sum, carry) = value.overflowing_add(correction);
        let high = (sum >> 64) as u64;
        if carry || high >= self.modulus {
            high.wrapping_sub(self.modulus)
        } else {
            high
        }
    }

    #[inline]
    fn word(self, value: u64) -> u64 {
        if value >= self.modulus {
            value - self.modulus
        } else {
            value
        }
    }

    pub(in crate::plonk::bitz) fn residue(self, value: Canonical) -> u64 {
        let mut remainder = self.word(value.0[0]);
        for (word, power) in value.0.into_iter().skip(1).zip(self.powers) {
            let term = self.multiply(self.word(word), power);
            let (sum, carry) = remainder.overflowing_add(term);
            remainder = if carry || sum >= self.modulus {
                sum.wrapping_sub(self.modulus)
            } else {
                sum
            };
        }
        remainder
    }
}

/// A sum of boundedly many 255-bit coefficients fits in five words.
#[derive(Default, Eq, PartialEq)]
pub(in crate::plonk::bitz) struct Sum([u64; 5]);

impl Sum {
    pub(in crate::plonk::bitz) fn add(&mut self, value: Canonical) {
        let mut carry = 0u128;
        for (total, word) in self.0.iter_mut().zip(value.0) {
            let sum = u128::from(*total) + u128::from(word) + carry;
            *total = sum as u64;
            carry = sum >> 64;
        }
        self.0[4] += carry as u64;
    }

    fn times(value: Canonical, multiple: u64) -> Self {
        let mut sum = Self::default();
        let mut carry = 0u128;
        for (word, value) in sum.0.iter_mut().zip(value.0) {
            let product = u128::from(value) * u128::from(multiple) + carry;
            *word = product as u64;
            carry = product >> 64;
        }
        sum.0[4] = carry as u64;
        sum
    }

    /// Find the bounded quotient of the canonical integer equation.
    pub(in crate::plonk::bitz) fn quotient(&self, target: Canonical, bound: u64) -> Option<u64> {
        let modulus = Canonical::modulus();
        let at = |q| {
            let mut candidate = Self::times(modulus, q);
            candidate.add(target);
            candidate
        };
        let mut lo = 0;
        let mut hi = bound + 1;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            match at(mid).0.iter().rev().cmp(self.0.iter().rev()) {
                Ordering::Greater => hi = mid,
                _ => lo = mid,
            }
        }
        (at(lo) == *self).then_some(lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_distinct_primes_from_the_transcript() {
        assert!(!is_prime(341_550_071_728_321));
        assert!(is_prime(u64::MAX - 58));
        let mut a = Blake3Transcript::with_domain("test prime sampling");
        let mut b = Blake3Transcript::with_domain("test prime sampling");
        let primes = sample(&mut a).map(|prime| prime.modulus);
        assert_eq!(primes, sample(&mut b).map(|prime| prime.modulus));
        for (i, &prime) in primes.iter().enumerate() {
            assert!(is_prime(prime) && prime >= 1 << 63 && !primes[..i].contains(&prime));
        }
    }

    #[test]
    fn montgomery_projection_matches_division() {
        let mut transcript = Blake3Transcript::with_domain("Montgomery projection test");
        for prime in sample(&mut transcript) {
            for value in [
                Canonical::new(Fp::ZERO),
                Canonical::new(-Fp::ONE),
                Canonical::modulus(),
                Canonical([u64::MAX; 4]),
            ] {
                let expected = value.0.into_iter().rev().fold(0u128, |r, word| {
                    ((r << 64) | u128::from(word)) % u128::from(prime.modulus)
                });
                assert_eq!(u128::from(prime.residue(value)), expected);
            }
        }
    }

    #[test]
    fn finds_the_exact_pallas_quotient() {
        let mut sum = Sum::default();
        sum.add(Canonical::new(-Fp::ONE));
        sum.add(Canonical::new(-Fp::ONE));
        sum.add(Canonical::new(Fp::from(3)));
        assert_eq!(sum.quotient(Canonical::new(Fp::ONE), 3), Some(2));
        assert_eq!(sum.quotient(Canonical::new(Fp::from(2)), 3), None);
    }

    #[test]
    fn canonical_doubling_matches_pallas() {
        let modulus = Canonical::modulus();
        for mut field in [Fp::ZERO, Fp::ONE, -Fp::ONE, Fp::from(u64::MAX)] {
            let mut canonical = Canonical::new(field);
            for _ in 0..256 {
                field = field.double();
                canonical = canonical.double(modulus);
                assert_eq!(canonical.0, Canonical::new(field).0);
            }
        }
    }
}
