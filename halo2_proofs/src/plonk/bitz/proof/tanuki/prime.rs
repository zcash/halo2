//! Arithmetic for one sampled 64-bit prime, with Montgomery residues.

use crate::plonk::bitz::transcript::Blake3Transcript;

pub(super) type Element = u64;

#[derive(Clone, Copy)]
pub(super) struct Prime {
    pub(super) modulus: u64,
    inverse: u64,
    pub(super) one: Element,
    r_squared: u64,
}

impl Prime {
    fn new(modulus: u64) -> Self {
        assert!(modulus >= 1 << 63 && modulus & 1 == 1);
        // Six Newton steps invert an odd word modulo 2^64.
        let mut inverse = 1u64;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(modulus.wrapping_mul(inverse)));
        }
        let one = modulus.wrapping_neg();
        let r_squared = (u128::from(one) * u128::from(one) % u128::from(modulus)) as u64;
        Self {
            modulus,
            inverse: inverse.wrapping_neg(),
            one,
            r_squared,
        }
    }

    pub(super) fn sample(transcript: &mut Blake3Transcript, excluded: &[Self]) -> Self {
        loop {
            let mut bytes = [0; 8];
            transcript.fill_sampling_bytes(&mut bytes);
            let n = (u64::from_le_bytes(bytes) & !7) | (1 << 63) | 5;
            if !excluded.iter().any(|q| q.modulus == n) && Self::is_prime(n) {
                transcript.absorb_slice(&n.to_le_bytes());
                return Self::new(n);
            }
        }
    }

    pub(super) fn challenge(self, transcript: &mut Blake3Transcript) -> Element {
        loop {
            let mut bytes = [0; 8];
            transcript.fill_sampling_bytes(&mut bytes);
            let value = u64::from_le_bytes(bytes);
            if value < self.modulus {
                return self.from_canonical(value);
            }
        }
    }

    fn is_prime(n: u64) -> bool {
        for p in [3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
            if n % p == 0 {
                return false;
            }
        }
        let field = Self::new(n);
        let twos = (n - 1).trailing_zeros();
        let odd = (n - 1) >> twos;
        let minus_one = field.sub(0, field.one);
        // Deterministic Miller–Rabin for unsigned 64-bit integers.
        'base: for a in [2, 325, 9_375, 28_178, 450_775, 9_780_504, 1_795_265_022] {
            let mut x = field.pow(field.from_canonical(a), odd);
            if x == field.one || x == minus_one {
                continue;
            }
            for _ in 1..twos {
                x = field.mul(x, x);
                if x == minus_one {
                    continue 'base;
                }
            }
            return false;
        }
        true
    }

    fn pow(self, mut x: Element, mut exponent: u64) -> Element {
        let mut result = self.one;
        while exponent != 0 {
            if exponent & 1 != 0 {
                result = self.mul(result, x);
            }
            exponent >>= 1;
            x = self.mul(x, x);
        }
        result
    }

    #[inline]
    pub(super) fn add(self, a: Element, b: Element) -> Element {
        let (sum, carry) = a.overflowing_add(b);
        if carry || sum >= self.modulus {
            sum.wrapping_sub(self.modulus)
        } else {
            sum
        }
    }

    #[inline]
    pub(super) fn sub(self, a: Element, b: Element) -> Element {
        let (difference, borrow) = a.overflowing_sub(b);
        if borrow {
            difference.wrapping_add(self.modulus)
        } else {
            difference
        }
    }

    #[inline]
    pub(super) fn mul(self, a: Element, b: Element) -> Element {
        let t = u128::from(a) * u128::from(b);
        let factor = (t as u64).wrapping_mul(self.inverse);
        let reduction = u128::from(factor) * u128::from(self.modulus);
        let (sum, carry) = t.overflowing_add(reduction);
        let high = (sum >> 64) as u64;
        if carry || high >= self.modulus {
            high.wrapping_sub(self.modulus)
        } else {
            high
        }
    }

    #[inline]
    pub(super) fn from_canonical(self, residue: u64) -> Element {
        debug_assert!(residue < self.modulus);
        self.mul(residue, self.r_squared)
    }

    #[inline]
    pub(super) fn canonical(self, value: Element) -> u64 {
        self.mul(value, 1)
    }

    // Montgomery encoding of the integer radix 2^64.
    pub(super) fn radix(self) -> Element {
        self.r_squared
    }

    pub(super) fn word(self, value: u64) -> Element {
        self.from_canonical(value.min(value.wrapping_sub(self.modulus)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn montgomery_matches_widening_arithmetic() {
        for p in [(1u64 << 63) + 29, u64::MAX - 58] {
            let q = Prime::new(p);
            let w = u128::from(p);
            for a in [0, 1, 2, p / 2, p - 2, p - 1] {
                for b in [0, 1, 2, p / 2, p - 2, p - 1] {
                    let x = q.from_canonical(a);
                    let y = q.from_canonical(b);
                    assert_eq!(
                        q.canonical(q.add(x, y)),
                        ((a as u128 + b as u128) % w) as u64
                    );
                    assert_eq!(
                        q.canonical(q.sub(x, y)),
                        ((a as u128 + w - b as u128) % w) as u64
                    );
                    assert_eq!(
                        q.canonical(q.mul(x, y)),
                        ((a as u128 * b as u128) % w) as u64
                    );
                }
            }
        }
    }
}
