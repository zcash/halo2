//! EXPERIMENT (review of the trimmed step checks): attack attempts on the
//! two short forms of the lift checks of the step circuit.
//!
//! `V::product_bits` computes the bits of a row weight itself. A prover
//! that cheats chooses them. `accepts` builds the row of `product_bits`
//! for bits that the test chooses: input wires, one cell for each digit,
//! and the row `left * right = digits with their radix`. It has no
//! comparison with the modulus.
//!
//! Run: `cargo +1.97.1 test --release --test review` (a few seconds).

use ff::{Field, PrimeField};
use halo2_proofs::plonk::bitz::gf128_mul;
use pasta_curves::pallas::{Base as Fp, Scalar as Fq};
use verifier::{
    dual::V,
    outer::{Product, Witness},
};

/// The bits of a digit of a row weight.
const DIGIT_BITS: usize = 86;

/// An integer of 256 bits, the lowest limb first.
type U256 = [u64; 4];

fn limbs(repr: [u8; 32]) -> U256 {
    std::array::from_fn(|i| u64::from_le_bytes(repr[8 * i..8 * i + 8].try_into().unwrap()))
}

/// `a + b` and the carry out of 256 bits.
fn add(a: U256, b: U256) -> (U256, bool) {
    let mut sum = [0u64; 4];
    let mut carry = false;
    for i in 0..4 {
        let (low, first) = a[i].overflowing_add(b[i]);
        let (low, second) = low.overflowing_add(u64::from(carry));
        sum[i] = low;
        carry = first || second;
    }
    (sum, carry)
}

fn bit(x: &U256, i: usize) -> bool {
    x[i / 64] >> (i % 64) & 1 == 1
}

fn less(a: &U256, b: &U256) -> bool {
    (0..4)
        .rev()
        .map(|i| (a[i], b[i]))
        .find(|(x, y)| x != y)
        .is_some_and(|(x, y)| x < y)
}

/// The integer of the bits `range` of `x`, as a field element.
fn digit(x: &U256, range: std::ops::Range<usize>) -> Fp {
    range.rev().fold(Fp::ZERO, |value, i| {
        value.double() + Fp::from(u64::from(bit(x, i)))
    })
}

/// The modulus of a field: the canonical form of `-1`, plus one.
fn modulus<F: PrimeField<Repr = [u8; 32]>>() -> U256 {
    add(limbs((-F::ONE).to_repr()), [1, 0, 0, 0]).0
}

fn power_of_two(i: usize) -> U256 {
    let mut x = [0u64; 4];
    x[i / 64] = 1 << (i % 64);
    x
}

/// The low `width` bits of `x`.
fn low_bits(x: &U256, width: usize) -> U256 {
    let mut low = *x;
    for i in width..256 {
        low[i / 64] &= !(1 << (i % 64));
    }
    low
}

/// The row of `V::product_bits` for the weight `weight` and bits that the
/// caller chooses: `width` wires with the bits of `integer`, three digit
/// cells, one row. Tell if the witness satisfies the circuit.
fn accepts(weight: Fp, integer: &U256, width: usize) -> bool {
    assert!((width..256).all(|i| !bit(integer, i)), "the integer fits");
    let mut v = V::new();
    let left = v.pallas.constant(weight);
    let right = v.pallas.constant(Fp::ONE);
    let mut wires = Vec::with_capacity(width);
    for i in 0..width {
        wires.push(v.circuit.input_bit(bit(integer, i)).expect("input"));
    }
    let mut digits = Vec::with_capacity(3);
    for fold in 0..3 {
        let start = fold * DIGIT_BITS;
        let end = (start + DIGIT_BITS).min(width);
        let cell = v
            .bound(&wires[start..end], digit(integer, start..end))
            .expect("cell");
        digits.push((-Fp::from(2).pow([start as u64]), cell));
    }
    v.pallas
        .constrain(&[Product::of(left, right)], &digits, Fp::ZERO);
    assert!(v.failures.is_empty());
    Witness::new(v).expect("finish").satisfied()
}

/// Some weights below `2^254`: small ones, powers, and the largest.
fn low_weights() -> Vec<Fp> {
    let limit = Fp::from(2).pow([254]);
    let mut weights = vec![
        Fp::ZERO,
        Fp::ONE,
        Fp::from(0x1234_5678),
        Fp::from(2).pow([200]) + Fp::from(77),
        limit - Fp::ONE,
    ];
    // Products of factors `x` and `1 - x`, as a row weight is.
    let mut x = Fp::from(0x9e37_79b9_7f4a_7c15);
    for _ in 0..8 {
        x = x.square() + Fp::from(3);
        let weight = x * (Fp::ONE - x.square());
        if !bit(&limbs(weight.to_repr()), 254) {
            weights.push(weight);
        }
    }
    weights
}

/// Both Pasta moduli are above `2^254` and below `2^255`. So an integer
/// of 254 bits is below the modulus of the base field (the field of a
/// row weight) and of the scalar field.
#[test]
fn an_integer_of_254_bits_is_below_each_pasta_modulus() {
    for modulus in [modulus::<Fp>(), modulus::<Fq>()] {
        assert!(bit(&modulus, 254) && !bit(&modulus, 255));
        assert!(less(&power_of_two(254), &modulus));
        // The largest integer of digits of 86, 86 and 82 bits is 2^254 - 1.
        let mut largest = [u64::MAX; 4];
        largest[3] = u64::MAX >> 2;
        assert!(less(&largest, &modulus));
        // Two times the modulus does not fit in 255 bits: `c + p` is the
        // only other integer of 255 bits with the residue of `c`.
        let (double, carry) = add(modulus, modulus);
        assert!(carry || bit(&double, 255));
    }
}

/// The hole that the canonical check closes, as the authors describe it:
/// with 255 wires and no comparison, the row accepts the canonical integer
/// and the canonical integer plus the modulus. The two have other digits.
#[test]
fn the_row_alone_accepts_two_integers_of_255_bits() {
    let p = modulus::<Fp>();
    for weight in low_weights() {
        let canonical = limbs(weight.to_repr());
        assert!(accepts(weight, &canonical, 255));
        let (second, carry) = add(canonical, p);
        assert!(!carry);
        if bit(&second, 255) {
            // Only the weights of the top 2^125 values below 2^254.
            continue;
        }
        assert!(
            accepts(weight, &second, 255),
            "the second form has a witness"
        );
        let differs = (0..3).any(|fold| {
            let range = fold * DIGIT_BITS..((fold + 1) * DIGIT_BITS).min(255);
            digit(&canonical, range.clone()) != digit(&second, range)
        });
        assert!(differs, "the second form has other digits");
    }
}

/// The short form: 254 wires. The row accepts the canonical integer and
/// no other integer of 254 bits that the test tries.
#[test]
fn the_row_of_254_wires_accepts_one_integer() {
    let p = modulus::<Fp>();
    for weight in low_weights() {
        let canonical = limbs(weight.to_repr());
        assert!(accepts(weight, &canonical, 254));
        let mut attempts = vec![
            // The second form of 255 bits, cut to 254 bits.
            low_bits(&add(canonical, p).0, 254),
            // The integer plus the low part of the modulus.
            low_bits(&add(canonical, low_bits(&p, 254)).0, 254),
            low_bits(&add(canonical, [1, 0, 0, 0]).0, 254),
            // A carry moved between two digits.
            low_bits(&add(canonical, power_of_two(DIGIT_BITS)).0, 254),
            low_bits(&add(canonical, power_of_two(2 * DIGIT_BITS)).0, 254),
        ];
        for flipped in [0, 1, 85, 86, 171, 172, 253] {
            let mut other = canonical;
            other[flipped / 64] ^= 1 << (flipped % 64);
            attempts.push(other);
        }
        for (index, attempt) in attempts.iter().enumerate() {
            if *attempt != canonical {
                assert!(!accepts(weight, attempt, 254), "attempt {index}");
            }
        }
    }
    // A weight of 2^254 or more has no integer of 254 bits.
    let limit = Fp::from(2).pow([254]);
    for weight in [limit, limit + Fp::ONE, limit + Fp::from(0xffff), -Fp::ONE] {
        let canonical = limbs(weight.to_repr());
        assert!(bit(&canonical, 254));
        assert!(accepts(weight, &canonical, 255));
        let low = low_bits(&canonical, 254);
        let mut attempts = vec![low, [0; 4], low_bits(&[u64::MAX; 4], 254)];
        // `c - p` as an integer of 256 bits, cut to 254 bits.
        let minus_p = {
            let not_p: U256 = std::array::from_fn(|i| !p[i]);
            add(not_p, [1, 0, 0, 0]).0
        };
        attempts.push(low_bits(&add(canonical, minus_p).0, 254));
        for attempt in &attempts {
            assert!(!accepts(weight, attempt, 254));
        }
    }
}

fn gf_power(base: u128, exponent: u128) -> u128 {
    let mut power = base;
    let mut value = 1;
    for i in 0..128 {
        if exponent >> i & 1 == 1 {
            value = gf128_mul(value, power);
        }
        power = gf128_mul(power, power);
    }
    value
}

/// The generator of the lift is `X`. Its order is `2^128 - 1`: the powers
/// `g^a` and `g^b` are equal only if `a = b` modulo `2^128 - 1`.
#[test]
fn the_generator_of_the_lift_has_the_order_of_the_group() {
    const G: u128 = 2;
    let primes: [u128; 9] = [3, 5, 17, 257, 641, 65537, 274177, 6700417, 67280421310721];
    // The primes are the factors of the order.
    assert_eq!(
        primes.iter().try_fold(1u128, |all, &q| all.checked_mul(q)),
        Some(u128::MAX)
    );
    assert_eq!(gf_power(G, u128::MAX), 1);
    for prime in primes {
        assert_ne!(gf_power(G, u128::MAX / prime), 1, "{prime}");
    }
}

/// The range check that replaces the comparison of a fold sum: a sent sum
/// below `2^(86 + R)`. For each `R` up to 41 the true sum and the sent sum
/// are below the order of the generator, so no sent sum differs from the
/// true sum by a multiple of the order. At `R = 42` the range holds the
/// order itself: the sum `2^128 - 1` has the root of the sum 0. The circuit
/// returns `GadgetError::LiftRows` there (`pallas.rs`, `sum_bits > 127`).
#[test]
fn a_fold_sum_in_its_range_is_below_the_order() {
    const ORDER: u128 = u128::MAX;
    for rows_log in 0..=41u32 {
        let sum_bits = 86 + rows_log;
        assert!(sum_bits <= 127);
        let range = 1u128 << sum_bits;
        // The largest true sum: each row has a digit of 86 ones.
        let largest = (1u128 << rows_log) * ((1 << DIGIT_BITS) - 1);
        assert!(largest < range && range <= ORDER);
        // So `sent = true + m * ORDER` leaves the range for `m >= 1`, and
        // it is negative for `m <= -1`.
    }
    // `R = 42`: 128 bits. The sum 2^128 - 1 passes a range check of 128
    // bits and has the root of the sum 0.
    assert_eq!((86 + 42u32).min(128), 128);
    assert_eq!(gf_power(2, ORDER), gf_power(2, 0));
}
