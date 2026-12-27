//! The binary commitment field, in the polynomial basis modulo
//! X^128 + X^7 + X^2 + X + 1. Bit i is the coefficient of X^i.

use std::ops::{Add, AddAssign, Mul, MulAssign, Sub};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct F128(u128);

impl F128 {
    pub(super) const ZERO: Self = Self(0);
    pub(super) const ONE: Self = Self(1);

    pub(super) const fn from_bits(value: u128) -> Self {
        Self(value)
    }

    pub(super) const fn bits(self) -> u128 {
        self.0
    }

    pub(super) fn to_bytes(self) -> [u8; 16] {
        self.0.to_le_bytes()
    }

    pub(super) fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(u128::from_le_bytes(bytes))
    }

    pub(super) fn pow(self, mut exponent: u128) -> Self {
        let mut base = self;
        let mut product = Self::ONE;
        while exponent != 0 {
            if exponent & 1 != 0 {
                product *= base;
            }
            base = base.square();
            exponent >>= 1;
        }
        product
    }

    #[inline(always)]
    pub(super) fn square(self) -> Self {
        // Squaring a binary polynomial has no cross term.
        let low = self.0 as u64;
        let high = (self.0 >> 64) as u64;
        let low = carryless(low, low);
        let high = carryless(high, high);
        Self(reduce_product([low, low ^ high, high]))
    }

    pub(super) fn inverse(self) -> Self {
        assert_ne!(self, Self::ZERO);
        self.pow(u128::MAX - 1)
    }

    #[inline(always)]
    pub(super) fn xor(self, rhs: Self) -> Self {
        Self(self.0 ^ rhs.0)
    }
}

impl Add for F128 {
    type Output = Self;
    #[inline(always)]
    fn add(self, rhs: Self) -> Self {
        self.xor(rhs)
    }
}

impl AddAssign for F128 {
    #[inline(always)]
    fn add_assign(&mut self, rhs: Self) {
        *self = self.xor(rhs);
    }
}

impl Sub for F128 {
    type Output = Self;
    #[inline(always)]
    fn sub(self, rhs: Self) -> Self {
        self.xor(rhs)
    }
}

impl Mul for F128 {
    type Output = Self;
    #[inline(always)]
    fn mul(self, rhs: Self) -> Self {
        Self(reduce_product(product_parts(self, rhs)))
    }
}

impl MulAssign for F128 {
    #[inline(always)]
    fn mul_assign(&mut self, rhs: Self) {
        *self = *self * rhs;
    }
}

#[cfg(not(all(
    target_arch = "aarch64",
    target_feature = "aes",
    target_endian = "little"
)))]
#[inline(always)]
fn product_parts(left: F128, right: F128) -> [u128; 3] {
    let a = left.0 as u64;
    let b = (left.0 >> 64) as u64;
    let c = right.0 as u64;
    let d = (right.0 >> 64) as u64;
    [carryless(a, c), carryless(a ^ b, c ^ d), carryless(b, d)]
}

#[cfg(not(all(
    target_arch = "aarch64",
    target_feature = "aes",
    target_endian = "little"
)))]
#[inline(always)]
fn reduce_product([low, middle, high]: [u128; 3]) -> u128 {
    let cross = middle ^ low ^ high;
    reduce(low ^ (cross << 64), high ^ (cross >> 64))
}

// Use both NEON limbs directly for carryless multiplication. In particular,
// PMULL2 reads the upper limbs without moving them through scalar registers.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "aes",
    target_endian = "little"
))]
#[inline(always)]
#[allow(unsafe_code)]
fn product_parts(left: F128, right: F128) -> [u128; 3] {
    use core::arch::aarch64::*;
    use std::mem::transmute;

    // SAFETY: The configured target has NEON and AES/PMULL. These vector
    // types and u128 have the same size and permit every bit pattern.
    unsafe {
        let a: uint64x2_t = transmute(left.0);
        let b: uint64x2_t = transmute(right.0);
        let ax = veorq_u64(a, vextq_u64::<1>(a, a));
        let bx = veorq_u64(b, vextq_u64::<1>(b, b));
        [
            vmull_p64(vgetq_lane_u64::<0>(a), vgetq_lane_u64::<0>(b)),
            vmull_p64(vgetq_lane_u64::<0>(ax), vgetq_lane_u64::<0>(bx)),
            vmull_high_p64(transmute(a), transmute(b)),
        ]
    }
}

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "aes",
    target_endian = "little"
))]
#[inline(always)]
#[allow(unsafe_code)]
fn reduce_product([low, middle, high]: [u128; 3]) -> u128 {
    use core::arch::aarch64::*;
    use std::mem::transmute;

    // SAFETY: The little-endian target guarantees NEON and PMULL.
    // All transmuted bits are valid.
    unsafe {
        let low: uint64x2_t = transmute(low);
        let middle: uint64x2_t = transmute(middle);
        let high: uint64x2_t = transmute(high);
        let zero = vdupq_n_u64(0);
        #[cfg(target_feature = "sha3")]
        let cross = veor3q_u64(low, middle, high);
        #[cfg(not(target_feature = "sha3"))]
        let cross = veorq_u64(low, veorq_u64(middle, high));
        let low = veorq_u64(low, vextq_u64::<1>(zero, cross));
        let high = veorq_u64(high, vextq_u64::<1>(cross, zero));
        let polynomial = vdupq_n_u64(0x87);
        let upper: uint64x2_t = transmute(vmull_high_p64(transmute(high), transmute(polynomial)));
        let low_limb = veorq_u64(high, vextq_u64::<1>(upper, zero));
        let lower: uint64x2_t = transmute(vmull_p64(vgetq_lane_u64::<0>(low_limb), 0x87));
        let shifted = vextq_u64::<1>(zero, upper);
        #[cfg(target_feature = "sha3")]
        let reduced = veor3q_u64(low, lower, shifted);
        #[cfg(not(target_feature = "sha3"))]
        let reduced = veorq_u64(low, veorq_u64(lower, shifted));
        transmute(reduced)
    }
}

/// Expose independent carryless products before the dependent reductions.
#[inline(always)]
pub(super) fn independent_products<const N: usize>(a: [F128; N], b: [F128; N]) -> [F128; N] {
    let parts: [[u128; 3]; N] = core::array::from_fn(|i| product_parts(a[i], b[i]));
    parts.map(|p| F128(reduce_product(p)))
}

/// Accumulate the three Karatsuba products before combining and reducing them.
#[derive(Default)]
pub(super) struct ProductSum([u128; 3]);

impl ProductSum {
    #[inline(always)]
    pub(super) fn add(&mut self, left: F128, right: F128) {
        for (sum, product) in self.0.iter_mut().zip(product_parts(left, right)) {
            *sum ^= product;
        }
    }

    #[inline]
    pub(super) fn sum(self) -> F128 {
        F128(reduce_product(self.0))
    }
}

/// Multiply the upper half by X^7 + X^2 + X + 1. Fold the spill
/// into the lower limb before its carryless multiply.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "aes",
    any(test, not(all(target_feature = "sha3", target_endian = "little")))
))]
#[inline(always)]
fn reduce(low: u128, high: u128) -> u128 {
    let upper = carryless((high >> 64) as u64, 0x87);
    let lower = carryless(high as u64 ^ (upper >> 64) as u64, 0x87);
    low ^ lower ^ (upper << 64)
}

#[cfg(not(all(target_arch = "aarch64", target_feature = "aes")))]
/// Reduce the upper half by substituting X^128 = X^7 + X^2 + X + 1
/// twice. The first substitution leaves at most seven high bits.
#[inline(always)]
fn reduce(low: u128, high: u128) -> u128 {
    let spill = (high >> 127) ^ (high >> 126) ^ (high >> 121);
    low ^ high
        ^ (high << 1)
        ^ (high << 2)
        ^ (high << 7)
        ^ spill
        ^ (spill << 1)
        ^ (spill << 2)
        ^ (spill << 7)
}

#[cfg(all(target_arch = "aarch64", target_feature = "aes"))]
#[allow(unsafe_code)]
#[inline(always)]
fn carryless(a: u64, b: u64) -> u128 {
    // SAFETY: the aes target feature includes the AArch64 PMULL instruction.
    unsafe { core::arch::aarch64::vmull_p64(a, b) }
}

#[cfg(all(target_arch = "x86_64", target_feature = "pclmulqdq"))]
#[allow(unsafe_code)]
#[inline(always)]
fn carryless(a: u64, b: u64) -> u128 {
    use core::arch::x86_64::{_mm_clmulepi64_si128, _mm_cvtsi64_si128};
    // SAFETY: x86_64 provides SSE2 and pclmulqdq is enabled above.
    unsafe {
        let product =
            _mm_clmulepi64_si128::<0>(_mm_cvtsi64_si128(a as i64), _mm_cvtsi64_si128(b as i64));
        std::mem::transmute::<_, u128>(product)
    }
}

#[cfg(any(
    test,
    not(any(
        all(target_arch = "aarch64", target_feature = "aes"),
        all(target_arch = "x86_64", target_feature = "pclmulqdq")
    ))
))]
#[inline]
fn carryless_portable(a: u64, b: u64) -> u128 {
    // Separate multiplication terms by four bits so the carry bits do
    // not affect the parity of a coefficient. Removing the first nibble
    // leaves at most 15 summands in any occupied position.
    let [a0, a1, a2, a3] = std::array::from_fn(|i| u128::from(a & (0x1111_1111_1111_1110 << i)));
    let [b0, b1, b2, b3] = std::array::from_fn(|i| u128::from(b & (0x1111_1111_1111_1111 << i)));
    const LANE: u128 = 0x1111_1111_1111_1111_1111_1111_1111_1111;
    let low = (0..4).fold(0, |product, i| {
        product ^ ((u128::from(b) << i) & 0u128.wrapping_sub(u128::from((a >> i) & 1)))
    });
    low ^ ((a0 * b0 ^ a1 * b3 ^ a2 * b2 ^ a3 * b1) & LANE)
        ^ ((a0 * b1 ^ a1 * b0 ^ a2 * b3 ^ a3 * b2) & (LANE << 1))
        ^ ((a0 * b2 ^ a1 * b1 ^ a2 * b0 ^ a3 * b3) & (LANE << 2))
        ^ ((a0 * b3 ^ a1 * b2 ^ a2 * b1 ^ a3 * b0) & (LANE << 3))
}

#[cfg(not(any(
    all(target_arch = "aarch64", target_feature = "aes"),
    all(target_arch = "x86_64", target_feature = "pclmulqdq")
)))]
use carryless_portable as carryless;

pub(super) fn dot(left: &[F128], right: &[F128]) -> F128 {
    debug_assert_eq!(left.len(), right.len());
    let mut sum = ProductSum::default();
    for (&a, &b) in left.iter().zip(right) {
        sum.add(a, b);
    }
    sum.sum()
}

pub(super) fn interpolate(lo: F128, hi: F128, x: F128) -> F128 {
    lo + x * (hi + lo)
}

pub(super) fn equality_table(point: &[F128]) -> Vec<F128> {
    let mut weights = Vec::with_capacity(1 << point.len());
    weights.push(F128::ONE);
    for &x in point {
        for i in 0..weights.len() {
            let hi = weights[i] * x;
            weights[i] += hi;
            weights.push(hi);
        }
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduction_matches_each_high_monomial() {
        let mut expected = 0x87u128;
        for i in 0..128 {
            assert_eq!(reduce(0, 1u128 << i), expected);
            let spill = expected >> 127;
            expected = (expected << 1) ^ (spill * 0x87);
        }
    }

    #[test]
    fn binary_multiply_matches_polynomial_arithmetic() {
        fn reference(a: u64, b: u64) -> u128 {
            (0..64)
                .filter(|i| (a >> i) & 1 == 1)
                .fold(0, |product, i| product ^ (u128::from(b) << i))
        }
        for i in 0u64..128 {
            let a = i.wrapping_mul(0xcba8_439d_6212_04db);
            let b = !a.rotate_left(i as u32);
            assert_eq!(carryless(a, b), reference(a, b));
            assert_eq!(carryless_portable(a, b), reference(a, b));
            let x = F128::from_bits(u128::from(a) << 64 | u128::from(b));
            assert_eq!(x * x.inverse(), F128::ONE);
        }
        assert_eq!(
            carryless_portable(u64::MAX, u64::MAX),
            reference(u64::MAX, u64::MAX)
        );
        assert_eq!(
            F128::from_bits(1 << 127) * F128::from_bits(2),
            F128::from_bits(0x87)
        );
    }

    /// Shift-and-add multiplication with one conditional reduction per bit.
    fn reference_product(a: u128, b: u128) -> u128 {
        let mut product = 0;
        let mut shifted = a;
        for i in 0..128 {
            if (b >> i) & 1 != 0 {
                product ^= shifted;
            }
            let spill = shifted >> 127;
            shifted = (shifted << 1) ^ (spill * 0x87);
        }
        product
    }

    #[test]
    fn field_products_match_a_bitwise_reference() {
        // On some targets `reduce` is not the reduction behind `Mul`, `square`
        // and `ProductSum`. Check those directly, including both folding steps.
        for i in 0..128 {
            let a = 1u128 << i;
            assert_eq!(F128(a).square().0, reference_product(a, a));
            for j in 0..128 {
                let b = 1u128 << j;
                assert_eq!((F128(a) * F128(b)).0, reference_product(a, b));
            }
        }
        // A 128-bit linear congruential sequence spreads the remaining inputs.
        let mut state = 0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c834u128;
        let mut next = || {
            state = state
                .wrapping_mul(0x2360_ed05_1fc6_5da4_4385_df64_9fcc_f645)
                .wrapping_add(0x5851_f42d_4c95_7f2d_1405_7b7e_f767_814f);
            state ^ (state >> 67)
        };
        let mut sum = ProductSum::default();
        let mut expected = 0;
        for i in 0..512 {
            let (a, b) = match i {
                0 => (u128::MAX, u128::MAX),
                1 => (u128::MAX, 1 << 127),
                _ => (next(), next()),
            };
            let product = reference_product(a, b);
            assert_eq!((F128(a) * F128(b)).0, product);
            assert_eq!(F128(a).square().0, reference_product(a, a));
            sum.add(F128(a), F128(b));
            expected ^= product;
        }
        assert_eq!(sum.sum().0, expected);
    }
}
