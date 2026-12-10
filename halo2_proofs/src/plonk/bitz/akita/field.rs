//! Tanuki's prime field and quadratic challenge field.

use std::ops::{Add, Mul, Sub};

use super::super::transcript::Blake3Transcript;

pub(in crate::plonk::bitz) const MODULUS: u64 = u64::MAX - 58;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::plonk::bitz) struct Fq(u64);

impl Fq {
    pub(in crate::plonk::bitz) const ZERO: Self = Self(0);
    pub(in crate::plonk::bitz) const ONE: Self = Self(1);

    pub(in crate::plonk::bitz) fn from_integer(value: u128) -> Self {
        // 2^64 is 59 modulo q. After two folds the value is below 2q.
        const RESIDUE: u128 = 59;
        let folded = |value: u128| u128::from(value as u64) + RESIDUE * (value >> 64);
        let value = folded(folded(value));
        let modulus = u128::from(MODULUS);
        Self(
            (if value >= modulus {
                value - modulus
            } else {
                value
            }) as u64,
        )
    }

    pub(in crate::plonk::bitz) fn from_signed(value: i128) -> Self {
        let magnitude = Self::from_integer(value.unsigned_abs());
        if value.is_negative() {
            Self::ZERO - magnitude
        } else {
            magnitude
        }
    }

    pub(in crate::plonk::bitz) fn to_bytes(self) -> [u8; 8] {
        self.0.to_le_bytes()
    }

    fn from_canonical(value: u64) -> Option<Self> {
        (value < MODULUS).then_some(Self(value))
    }

    #[inline]
    fn times_two(self) -> Self {
        self + self
    }
}

impl Add for Fq {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        let (sum, carry) = self.0.overflowing_add(rhs.0);
        Self(if carry || sum >= MODULUS {
            sum.wrapping_sub(MODULUS)
        } else {
            sum
        })
    }
}

impl Sub for Fq {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        let (difference, borrow) = self.0.overflowing_sub(rhs.0);
        Self(if borrow {
            difference.wrapping_add(MODULUS)
        } else {
            difference
        })
    }
}

impl Mul for Fq {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self {
        Self::from_integer(u128::from(self.0) * u128::from(rhs.0))
    }
}

/// Coordinates in the basis \(1,u\), where \(u^2=2\).
///
/// The prime is 5 modulo 8, so 2 is a quadratic nonresidue.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::plonk::bitz) struct Fq2([Fq; 2]);

impl Fq2 {
    pub(in crate::plonk::bitz) const ZERO: Self = Self([Fq::ZERO; 2]);
    pub(in crate::plonk::bitz) const ONE: Self = Self([Fq::ONE, Fq::ZERO]);

    pub(in crate::plonk::bitz) fn from_coordinates(coordinates: [u128; 2]) -> Self {
        Self(coordinates.map(Fq::from_integer))
    }

    pub(in crate::plonk::bitz) fn coordinates(self) -> [u128; 2] {
        self.0.map(|value| u128::from(value.0))
    }

    pub(in crate::plonk::bitz) fn invert(self) -> Option<Self> {
        let [a, b] = self.0;
        let norm = a * a - (b * b).times_two();
        if norm == Fq::ZERO {
            return None;
        }
        let mut x = norm;
        let mut result = Fq::ONE;
        let mut exponent = MODULUS - 2;
        while exponent != 0 {
            if exponent & 1 == 1 {
                result = result * x;
            }
            x = x * x;
            exponent >>= 1;
        }
        Some(Self([a * result, Fq::ZERO - b * result]))
    }

    pub(in crate::plonk::bitz) fn scale(self, by: u128) -> Self {
        let by = Fq::from_integer(by);
        Self(self.0.map(|coordinate| coordinate * by))
    }

    pub(in crate::plonk::bitz) fn double(self) -> Self {
        self + self
    }

    pub(in crate::plonk::bitz) fn to_bytes(self) -> [u8; 16] {
        let mut bytes = [0; 16];
        let (a, b) = bytes.split_at_mut(8);
        a.copy_from_slice(&self.0[0].0.to_le_bytes());
        b.copy_from_slice(&self.0[1].0.to_le_bytes());
        bytes
    }

    pub(in crate::plonk::bitz) fn from_bytes(bytes: &[u8; 16]) -> Option<Self> {
        let coordinates = bytes.as_chunks::<8>().0;
        Some(Self([
            Fq::from_canonical(u64::from_le_bytes(coordinates[0]))?,
            Fq::from_canonical(u64::from_le_bytes(coordinates[1]))?,
        ]))
    }

    pub(in crate::plonk::bitz) fn sample(transcript: &mut Blake3Transcript) -> Self {
        loop {
            let mut candidate = [0; 16];
            transcript.fill_sampling_bytes(&mut candidate);
            if let Some(value) = Self::from_bytes(&candidate) {
                return value;
            }
        }
    }
}

impl From<Fq> for Fq2 {
    fn from(value: Fq) -> Self {
        Self([value, Fq::ZERO])
    }
}

impl Add for Fq2 {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        let [a, b] = self.0;
        let [c, d] = rhs.0;
        Self([a + c, b + d])
    }
}

impl Sub for Fq2 {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        let [a, b] = self.0;
        let [c, d] = rhs.0;
        Self([a - c, b - d])
    }
}

impl Mul for Fq2 {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self {
        let [a, b] = self.0;
        let [c, d] = rhs.0;
        let ac = a * c;
        let bd = b * d;
        Self([ac + bd.times_two(), (a + b) * (c + d) - ac - bd])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_field_matches_integer_modular_arithmetic() {
        let q = u128::from(MODULUS);
        let values = [0, 1, 2, q / 2, q - 2, q - 1];
        for a in values {
            for b in values {
                let lhs = Fq::from_integer(a);
                let rhs = Fq::from_integer(b);
                assert_eq!(u128::from((lhs + rhs).0), (a + b) % q);
                assert_eq!(u128::from((lhs - rhs).0), (a + q - b) % q);
                assert_eq!(u128::from((lhs * rhs).0), a * b % q);
            }
        }
        assert_eq!(u128::from(Fq::from_integer(u128::MAX).0), u128::MAX % q);
    }

    #[test]
    fn extension_uses_the_quadratic_basis_and_canonical_encoding() {
        let u = Fq2::from_coordinates([0, 1]);
        assert_eq!(u * u, Fq2::from_coordinates([2, 0]));
        // Euler's criterion certifies irreducibility of X^2 - 2.
        let mut base = Fq(2);
        let mut power = Fq::ONE;
        let mut exponent = (MODULUS - 1) / 2;
        while exponent != 0 {
            if exponent & 1 != 0 {
                power = power * base;
            }
            base = base * base;
            exponent >>= 1;
        }
        assert_eq!(power, Fq(MODULUS - 1));

        let value = Fq2::from_coordinates([3, 5]);
        assert_eq!(
            (value * Fq2::from_coordinates([7, 11])).coordinates(),
            [131, 68],
        );
        assert_eq!(Fq2::from_bytes(&value.to_bytes()), Some(value));
        for coordinate in [0, 8] {
            let mut invalid = value.to_bytes();
            invalid[coordinate..coordinate + 8].copy_from_slice(&MODULUS.to_le_bytes());
            assert_eq!(Fq2::from_bytes(&invalid), None);
        }
        let mut prover = Blake3Transcript::with_domain("Halo2 Tanuki field test");
        let mut verifier = Blake3Transcript::with_domain("Halo2 Tanuki field test");
        for _ in 0..32 {
            let sampled = Fq2::sample(&mut prover);
            assert_eq!(Fq2::sample(&mut verifier), sampled);
            assert_eq!(Fq2::from_bytes(&sampled.to_bytes()), Some(sampled));
        }
    }
}
