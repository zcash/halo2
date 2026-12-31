//! Arithmetic modulo a prime of 255 bits other than the order of the Pallas base field.
//! Only [`edwards`](super::edwards) uses the chip. Other crates see the values.
//!
//! A [`ForeignValue`] is an integer below 2^255, as four limbs in radix 2^68, least
//! significant first. It need not be below the modulus. A segment of the binary circuit
//! takes each witnessed limb as an input of its width, which bounds it.
//!
//! `ForeignFieldConfig::constrain` enforces one congruence of degree two,
//!
//! ```text
//! s_1 a_1 b_1 + s_2 a_2 b_2 + s_3 a_3 b_3 + l_1 t_1 + l_2 t_2 + c = 0  (mod m).
//! ```
//!
//! It witnesses the quotient `k` for which the left side is `(k - 2^258) m` over the
//! integers. That equality is checked modulo the order `p` of the Pallas base field, and
//! modulo 2^272 by the limbs, with two carries. See `ForeignFieldConfig::constrain` for
//! why that makes the two sides equal.

use std::{
    array,
    ops::{Add, Mul, Sub},
};

use ff::{Field, PrimeField};
use halo2_proofs::{
    circuit::{
        binary::{
            cell, placed, BinaryWire, BitOrder, CellInput, Segment, SegmentInputs, Word,
            WordAdditions,
        },
        AssignedCell, Layouter, Value,
    },
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed, Selector},
    poly::Rotation,
};
use num_bigint::{BigInt, BigUint, Sign};
use pasta_curves::pallas;

use super::rigidity::Witness;

type Cell = AssignedCell<pallas::Base, pallas::Base>;

/// The name of an input of a segment. The limbs of a value share one.
type InputName = fn() -> String;
const LIMB_NAME: InputName = || "foreign limb".into();
const QUOTIENT_NAME: InputName = || "quotient".into();
const CARRY_NAME: InputName = || "carry".into();

/// The number of limbs of a value.
pub const LIMBS: usize = 4;
/// The bits of each limb but the last. With limbs of `w` bits, a congruence holds modulo
/// `p 2^(4 w)`, which has to exceed the 2^516 that one can reach, and its halves reach
/// about `2^(3 w + 3)`, which has to stay below `p`. That leaves 66 to 83 bits, so a
/// value takes four limbs, and 68 bits leave ten bits of room.
const LIMB_BITS: usize = 68;
/// The bits of a value.
pub const VALUE_BITS: usize = 255;
/// The bits of the last limb of a value.
const TOP_BITS: usize = VALUE_BITS - (LIMBS - 1) * LIMB_BITS;
/// The bits of each limb of a value, in order.
pub const LIMB_WIDTHS: [usize; LIMBS] = [LIMB_BITS, LIMB_BITS, LIMB_BITS, TOP_BITS];
/// The bits of the last limb of a quotient, which is below 2^259.
const QUOTIENT_TOP_BITS: usize = TOP_BITS + 4;
/// The quotient is witnessed with 2^258 added, which keeps it positive.
const QUOTIENT_OFFSET_BITS: usize = 258;
/// A carry is witnessed with 2^72 added, in 73 bits.
const CARRY_BITS: usize = 73;
// A carry counts 2^136 in its half of a congruence, and the two have to stay below `p`. A
// carry of 119 bits lets a half wrap around `p`, and a false congruence then holds.
const _: () = assert!(CARRY_BITS + 2 * LIMB_BITS < pallas::Base::NUM_BITS as usize);
/// The carries of a congruence.
const CARRIES: usize = 2;
/// The most products and other terms of a congruence.
const PRODUCTS: usize = 3;
const TERMS: usize = 2;
/// The bounds on the coefficients of a congruence: the sums of the absolute values of
/// those of its products and of its other terms, and the absolute value of its constant.
const PRODUCT_WEIGHT: u64 = 6;
const TERM_WEIGHT: u64 = 4;
const CONSTANT_BOUND: u64 = 1 << 16;

/// Limbs as inputs of a segment, least significant first. The last is a word of `TOP`
/// bits, and each before it of 68 bits.
pub type LimbInputs<'a, const TOP: usize> = (
    [CellInput<'a, pallas::Base, LIMB_BITS>; LIMBS - 1],
    CellInput<'a, pallas::Base, TOP>,
);

/// Each of `limbs` as an input of a segment, which bounds it to its width.
fn limb_inputs<'a, const TOP: usize>(
    name: &'a dyn Fn() -> String,
    [first, second, third, top]: &'a [Cell; LIMBS],
) -> LimbInputs<'a, TOP> {
    let low = [first, second, third].map(|limb| cell(name, limb));
    (low, cell(name, top))
}

/// An integer below 2^255, as limbs that a range check bounds or that are fixed.
#[derive(Clone, Debug)]
pub struct ForeignValue([Cell; LIMBS]);

impl ForeignValue {
    /// The value of `limbs`, which the caller has to bound to the widths of
    /// [`LIMB_WIDTHS`].
    pub(crate) fn from_limbs(limbs: [Cell; LIMBS]) -> Self {
        Self(limbs)
    }

    /// The limbs, least significant first, of the widths that [`LIMB_WIDTHS`] gives.
    pub fn limbs(&self) -> &[Cell; LIMBS] {
        &self.0
    }

    /// The limbs as inputs of a segment that share the name `name`, of the widths that
    /// [`LIMB_WIDTHS`] gives.
    pub fn inputs<'a>(&'a self, name: &'a dyn Fn() -> String) -> LimbInputs<'a, TOP_BITS> {
        limb_inputs(name, &self.0)
    }

    /// The integer that the limbs hold.
    pub(crate) fn integer(&self) -> Value<BigUint> {
        let limbs: Value<Vec<_>> = self
            .0
            .iter()
            .map(|limb| limb.value().map(natural))
            .collect();
        limbs.map(|limbs| unsigned(&limbs))
    }
}

/// The integer that a field element holds.
pub(crate) fn natural(value: &pallas::Base) -> BigUint {
    BigUint::from_bytes_le(value.to_repr().as_ref())
}

/// The integer that limbs hold.
pub(crate) fn unsigned(limbs: &[BigUint]) -> BigUint {
    let zero = BigUint::default();
    limbs
        .iter()
        .rev()
        .fold(zero, |sum, limb| (sum << LIMB_BITS) + limb)
}

/// The field element of an integer.
fn field(value: &BigInt) -> pallas::Base {
    let order = natural(&-pallas::Base::ONE) + 1u8;
    let mut repr = [0; 32];
    let bytes = (value.magnitude() % order).to_bytes_le();
    repr[..bytes.len()].copy_from_slice(&bytes);
    let element = pallas::Base::from_repr(repr).expect("reduced");
    match value.sign() {
        Sign::Minus => -element,
        _ => element,
    }
}

/// The limbs of an integer. The last holds whatever is left.
fn split(value: &BigUint) -> [BigInt; LIMBS] {
    let mask = (BigUint::from(1u8) << LIMB_BITS) - 1u8;
    array::from_fn(|index| {
        let rest = value >> (index * LIMB_BITS);
        BigInt::from(if index + 1 < LIMBS {
            rest & &mask
        } else {
            rest
        })
    })
}

/// The limbs of an integer, as field elements.
pub(crate) fn limb_elements(value: &BigUint) -> [pallas::Base; LIMBS] {
    split(value).map(|limb| field(&limb))
}

/// The integer that limbs hold, by Horner's rule.
fn compose<T: Clone + Add<Output = T> + Mul<Output = T>>(limbs: &[T; LIMBS], radix: &T) -> T {
    let mut limbs = limbs.iter().rev().cloned();
    let top = limbs.next().expect("a limb");
    limbs.fold(top, |sum, limb| sum * radix.clone() + limb)
}

/// The two halves of `a b` modulo 2^272: what counts 1, and what counts 2^136.
fn low_halves<T: Clone + Add<Output = T> + Mul<Output = T>>(
    a: &[T; LIMBS],
    b: &[T; LIMBS],
    radix: &T,
) -> [T; 2] {
    let pair = |low: usize| b[low].clone() + radix.clone() * b[low + 1].clone();
    let last = |limb: &T| (radix.clone() * limb.clone()) * b[0].clone();
    [
        a[0].clone() * pair(0) + last(&a[1]),
        a[0].clone() * pair(2) + a[1].clone() * pair(1) + a[2].clone() * pair(0) + last(&a[3]),
    ]
}

/// The limbs of the quotient of a congruence, and its carries.
type CongruenceWitness = ([pallas::Base; LIMBS], [pallas::Base; CARRIES]);

/// One congruence, over the integers or over the expressions of its gate.
struct Congruence<T> {
    /// Each product, with its coefficient.
    products: Vec<(T, [[T; LIMBS]; 2])>,
    /// Each other term, with its coefficient.
    terms: Vec<(T, [T; LIMBS])>,
    constant: T,
    quotient: [T; LIMBS],
}

/// What a congruence is checked against, over the same ring.
#[derive(Clone, Debug)]
struct Modulus<T> {
    radix: T,
    modulus: T,
    limbs: [T; LIMBS],
    /// `2^258 m`, and its two halves modulo 2^272.
    offset: T,
    offset_halves: [T; 2],
}

impl<T: Clone + Add<Output = T> + Sub<Output = T> + Mul<Output = T>> Congruence<T> {
    /// The left side less `(k - 2^258) m`: the whole, and its two halves modulo 2^272.
    fn differences(&self, modulus: &Modulus<T>) -> [T; 3] {
        let radix = &modulus.radix;
        let [low, high] = low_halves(&self.quotient, &modulus.limbs, radix);
        let [offset_low, offset_high] = modulus.offset_halves.clone();
        let mut whole = self.constant.clone() + modulus.offset.clone()
            - compose(&self.quotient, radix) * modulus.modulus.clone();
        let mut low = self.constant.clone() + offset_low - low;
        let mut high = offset_high - high;
        for (coefficient, [a, b]) in &self.products {
            let [product_low, product_high] = low_halves(a, b, radix);
            whole = whole + coefficient.clone() * (compose(a, radix) * compose(b, radix));
            low = low + coefficient.clone() * product_low;
            high = high + coefficient.clone() * product_high;
        }
        for (coefficient, term) in &self.terms {
            let half = |low: usize| term[low].clone() + radix.clone() * term[low + 1].clone();
            whole = whole + coefficient.clone() * compose(term, radix);
            low = low + coefficient.clone() * half(0);
            high = high + coefficient.clone() * half(2);
        }
        [whole, low, high]
    }
}

/// Whether the integer of `bits`, least significant first, is at most that of the
/// little-endian bytes `max`. A bit past the end of `max` counts as zero there.
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn at_most(
    segment: &mut Segment<'_>,
    bits: &[BinaryWire],
    max: &[u8],
) -> Result<BinaryWire, Error> {
    let not = |wire: &BinaryWire| wire.clone().xor(&BinaryWire::constant(true));
    let mut at_most = BinaryWire::constant(true);
    for (index, bit) in bits.iter().enumerate() {
        let max = max
            .get(index / 8)
            .is_some_and(|byte| byte >> (index % 8) & 1 != 0);
        at_most = if max {
            // Smaller here, or as before.
            not(&segment.and(bit, &not(&at_most)?)?)?
        } else {
            segment.and(&not(bit)?, &at_most)?
        };
    }
    Ok(at_most)
}

/// Configuration of the chip.
#[derive(Clone, Debug)]
pub(crate) struct ForeignFieldConfig {
    integers: Modulus<BigInt>,
    /// The limbs of a witnessed value, on one row.
    values: [Column<Advice>; LIMBS],
    /// The operands of a congruence, a limb to a row.
    factors: [[Column<Advice>; 2]; PRODUCTS],
    terms: [Column<Advice>; TERMS],
    quotient: Column<Advice>,
    carry: Column<Advice>,
    product_coefficients: [Column<Fixed>; PRODUCTS],
    term_coefficients: [Column<Fixed>; TERMS],
    constant: Column<Fixed>,
    congruence: Selector,
}

impl ForeignFieldConfig {
    /// Configures the chip for a prime `modulus` of 255 bits above `3 2^253`, with its
    /// own columns. Below that, the quotient of a congruence can be out of its range.
    ///
    /// # Panics
    ///
    /// Panics for a modulus of another size.
    pub(crate) fn configure(meta: &mut ConstraintSystem<pallas::Base>, modulus: &BigUint) -> Self {
        assert_eq!(modulus.bits(), VALUE_BITS as u64);
        let offset = modulus << QUOTIENT_OFFSET_BITS;
        // What the left side of a congruence stays below, in absolute value.
        let reach = (BigUint::from(PRODUCT_WEIGHT) << (2 * VALUE_BITS))
            + (BigUint::from(TERM_WEIGHT) << VALUE_BITS)
            + CONSTANT_BOUND;
        assert!(reach < offset, "a modulus above 3 2^253");
        let mut operand = || {
            let column = meta.advice_column();
            meta.enable_equality(column);
            column
        };
        let factors: [[Column<Advice>; 2]; PRODUCTS] =
            array::from_fn(|_| array::from_fn(|_| operand()));
        let terms = array::from_fn(|_| operand());
        let [quotient, carry] = array::from_fn(|_| operand());
        let values = [factors[0][0], factors[0][1], factors[1][0], factors[1][1]];
        let product_coefficients = array::from_fn(|_| meta.fixed_column());
        let term_coefficients = array::from_fn(|_| meta.fixed_column());
        let constant = meta.fixed_column();
        let constants = meta.fixed_column();
        meta.enable_constant(constants);
        let congruence = meta.selector();

        let [o0, o1, o2, o3] = split(&(&offset % (BigUint::from(1u8) << (LIMBS * LIMB_BITS))));
        let radix = BigInt::from(1) << LIMB_BITS;
        let integers = Modulus {
            modulus: modulus.clone().into(),
            limbs: split(modulus),
            offset: offset.into(),
            offset_halves: [o0 + &radix * o1, o2 + &radix * o3],
            radix,
        };

        meta.create_gate("foreign field congruence", |meta| {
            let q = meta.query_selector(congruence);
            let mut operand = |column| -> [Expression<pallas::Base>; LIMBS] {
                array::from_fn(|limb| meta.query_advice(column, Rotation(limb as i32)))
            };
            let products = factors.map(|pair| pair.map(&mut operand));
            let terms = terms.map(&mut operand);
            let quotient = operand(quotient);
            let [first, second] = [0, 1].map(|row| {
                meta.query_advice(carry, Rotation(row))
                    - Expression::Constant(pallas::Base::from_u128(1 << (CARRY_BITS - 1)))
            });
            let congruence = Congruence {
                products: products
                    .into_iter()
                    .zip(product_coefficients)
                    .map(|(factors, coefficient)| (meta.query_fixed(coefficient), factors))
                    .collect(),
                terms: terms
                    .into_iter()
                    .zip(term_coefficients)
                    .map(|(term, coefficient)| (meta.query_fixed(coefficient), term))
                    .collect(),
                constant: meta.query_fixed(constant),
                quotient,
            };
            let constant = |value: &BigInt| Expression::Constant(field(value));
            let [whole, low, high] = congruence.differences(&Modulus {
                radix: constant(&integers.radix),
                modulus: constant(&integers.modulus),
                limbs: integers.limbs.each_ref().map(constant),
                offset: constant(&integers.offset),
                offset_halves: integers.offset_halves.each_ref().map(constant),
            });
            let half = Expression::Constant(field(&(BigInt::from(1) << (2 * LIMB_BITS))));
            [
                q.clone() * whole,
                q.clone() * (low - first.clone() * half.clone()),
                q * (high + first - second * half),
            ]
        });
        Self {
            integers,
            values,
            factors,
            terms,
            quotient,
            carry,
            product_coefficients,
            term_coefficients,
            constant,
            congruence,
        }
    }

    /// The modulus.
    pub(crate) fn modulus(&self) -> &BigUint {
        self.integers.modulus.magnitude()
    }

    /// Require each cell of `inputs` to hold an integer of the width that it is given as,
    /// as an input of a segment of the binary circuit.
    fn range_check(
        &self,
        layouter: &mut impl Layouter<pallas::Base>,
        inputs: impl SegmentInputs<pallas::Base>,
    ) -> Result<(), Error> {
        layouter.assign_segment(
            || "foreign limbs",
            WordAdditions::default(),
            inputs,
            |_, _| Ok(()),
        )
    }

    /// Assign the limbs of each value, one value to a row, with nothing to bound them.
    fn assign<const N: usize>(
        &self,
        layouter: &mut impl Layouter<pallas::Base>,
        values: [Value<BigUint>; N],
    ) -> Result<[ForeignValue; N], Error> {
        layouter.assign_region(
            || "foreign values",
            |mut region| {
                let mut assigned = Vec::with_capacity(N);
                for (row, value) in values.iter().enumerate() {
                    let limbs = value.as_ref().map(limb_elements);
                    let mut cells = Vec::with_capacity(LIMBS);
                    for (limb, column) in self.values.into_iter().enumerate() {
                        let value = || limbs.map(|limbs| limbs[limb]);
                        cells.push(region.witness(|| "foreign limb", column, row, value)?);
                    }
                    assigned.push(ForeignValue(cells.try_into().expect("four limbs")));
                }
                Ok(assigned.try_into().expect("as many values"))
            },
        )
    }

    /// Witness values below 2^255 that nothing else constrains.
    pub(crate) fn witness<const N: usize>(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        values: [Value<BigUint>; N],
    ) -> Result<[ForeignValue; N], Error> {
        let values = self.assign(&mut layouter, values)?;
        let inputs = values.each_ref().map(|value| value.inputs(&LIMB_NAME));
        self.range_check(&mut layouter, inputs)?;
        Ok(values)
    }

    /// Witness a value below the modulus, which a segment checks, and which nothing else
    /// constrains. Its limbs give their bits to a segment as inputs of the widths that
    /// [`LIMB_WIDTHS`] gives.
    pub(crate) fn witness_canonical(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: Value<BigUint>,
    ) -> Result<ForeignValue, Error> {
        let [value] = self.assign(&mut layouter, [value])?;
        let max = (self.modulus() - 1u8).to_bytes_le();
        let below = layouter.assign_segment(
            || "canonical foreign value",
            WordAdditions::default(),
            value.inputs(&LIMB_NAME),
            |mut segment, (low, top)| {
                let order = BitOrder::LeastSignificantFirst;
                let mut bits = low.map(|limb| limb.to_bits(order).to_vec()).concat();
                bits.extend_from_slice(&top.to_bits(order));
                let below = at_most(&mut segment, &bits, &max)?;
                let below = Word::<1>::from_bits(&[below], order)?;
                Ok(placed(|| "below the modulus", below))
            },
        )?;
        layouter.assign_region(
            || "below the modulus",
            |mut region| {
                let below = region.assign_advice_from_words(
                    || "below the modulus",
                    self.values[0],
                    0,
                    &below,
                )?;
                region.constrain_constant(below[0].cell(), pallas::Base::ONE)
            },
        )?;
        Ok(value)
    }

    /// A fixed value below 2^255.
    pub(crate) fn constant(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &BigUint,
    ) -> Result<ForeignValue, Error> {
        if value.bits() > VALUE_BITS as u64 {
            return Err(Error::Synthesis);
        }
        layouter.assign_region(
            || "foreign constant",
            |mut region| {
                let limbs = limb_elements(value)
                    .into_iter()
                    .zip(self.values)
                    .map(|(limb, column)| {
                        region.assign_advice_from_constant(|| "limb", column, 0, limb)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(ForeignValue(limbs.try_into().expect("four limbs")))
            },
        )
    }

    /// Enforce that `sum of s a b + sum of l t + constant` is a multiple of the modulus,
    /// for up to three `products` `(s, a, b)` and two `terms` `(l, t)`.
    ///
    /// Returns [`Error::Synthesis`] if there are more, or if the absolute values of the
    /// `s` sum to more than 6, those of the `l` to more than 4, or the constant is above
    /// 2^16 in absolute value.
    ///
    /// # Soundness
    ///
    /// Write `E` for the left side less `(k - 2^258) m`, where the range checks bound the
    /// witnessed `k` below 2^259. Every value is below 2^255 and `m` is too, so
    /// `|E| < (6 + 1) 2^510 + 2^514 < 2^516`.
    ///
    /// The gate checks `E = 0` modulo `p`, and that the two halves of `E` modulo 2^272
    /// are the carries that it witnesses: `E_low = c_1 2^136` and
    /// `E_high + c_1 = c_2 2^136`. Each half is below 2^210 in absolute value and each
    /// carry at most 2^72, so neither equation wraps around `p`, and both hold over the
    /// integers. Then 2^272 divides `E`, as `p` does, and `|E| < p 2^272` leaves
    /// `E = 0`.
    ///
    /// # Completeness
    ///
    /// The left side is above `-2^258 m` and below `2^258 m`, since
    /// `6 2^510 + 4 2^255 + 2^16 < 2^258 m`, which [`Self::configure`] checks. So `k` is
    /// positive and below 2^259. Each half, the second with the first carry, is at most
    /// `7 2^205 + 2^193` in absolute value, which bounds the carries by `2^72`.
    pub(crate) fn constrain(
        &self,
        layouter: impl Layouter<pallas::Base>,
        products: &[(i64, &ForeignValue, &ForeignValue)],
        terms: &[(i64, &ForeignValue)],
        constant: i64,
    ) -> Result<(), Error> {
        let weight = |coefficients: &mut dyn Iterator<Item = i64>| -> u128 {
            coefficients.map(|c| u128::from(c.unsigned_abs())).sum()
        };
        if products.len() > PRODUCTS
            || terms.len() > TERMS
            || weight(&mut products.iter().map(|product| product.0)) > PRODUCT_WEIGHT.into()
            || weight(&mut terms.iter().map(|term| term.0)) > TERM_WEIGHT.into()
            || constant.unsigned_abs() > CONSTANT_BOUND
        {
            return Err(Error::Synthesis);
        }

        // The quotient and the carries that an honest prover computes. With values that
        // satisfy no congruence, they are rounded down.
        let read = |value: &ForeignValue| -> Value<[BigInt; LIMBS]> {
            let limbs: Value<Vec<_>> = value
                .0
                .iter()
                .map(|limb| limb.value().map(natural).map(BigInt::from))
                .collect();
            limbs.map(|limbs| limbs.try_into().expect("four limbs"))
        };
        let operands = products
            .iter()
            .map(|(coefficient, a, b)| {
                read(a)
                    .zip(read(b))
                    .map(|(a, b)| (BigInt::from(*coefficient), [a, b]))
            })
            .collect::<Value<Vec<_>>>()
            .zip(
                terms
                    .iter()
                    .map(|(coefficient, term)| {
                        read(term).map(|term| (BigInt::from(*coefficient), term))
                    })
                    .collect::<Value<Vec<_>>>(),
            );
        let witness = operands.map(|(products, terms)| {
            let mut congruence = Congruence {
                products,
                terms,
                constant: BigInt::from(constant),
                quotient: array::from_fn(|_| BigInt::default()),
            };
            let [whole, ..] = congruence.differences(&self.integers);
            let quotient = floor_div(&whole, &self.integers.modulus);
            congruence.quotient = split(&quotient.to_biguint().unwrap_or_default());
            let [_, low, high] = congruence.differences(&self.integers);
            let offset = BigInt::from(1) << (CARRY_BITS - 1);
            let first: BigInt = low >> (2 * LIMB_BITS);
            let second: BigInt = (high + &first) >> (2 * LIMB_BITS);
            (
                congruence.quotient.map(|limb| field(&limb)),
                [first, second].map(|carry| field(&(carry + &offset))),
            )
        });
        self.constrain_with(layouter, products, terms, constant, witness)
    }

    /// Lay out [`Self::constrain`] with the quotient and the carries that the prover gives.
    fn constrain_with(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        products: &[(i64, &ForeignValue, &ForeignValue)],
        terms: &[(i64, &ForeignValue)],
        constant: i64,
        witness: Value<CongruenceWitness>,
    ) -> Result<(), Error> {
        let (quotient, carries) = layouter.assign_region(
            || "foreign congruence",
            |mut region| {
                self.congruence.enable(&mut region, 0)?;
                let mut fix = |column, value: i64| {
                    let value = field(&BigInt::from(value));
                    region.assign_fixed(|| "coefficient", column, 0, || Value::known(value))
                };
                for (index, &column) in self.product_coefficients.iter().enumerate() {
                    fix(column, products.get(index).map_or(0, |product| product.0))?;
                }
                for (index, &column) in self.term_coefficients.iter().enumerate() {
                    fix(column, terms.get(index).map_or(0, |term| term.0))?;
                }
                fix(self.constant, constant)?;

                // The cells of an absent operand hold zero. Its coefficient is zero too,
                // so no check reads them.
                let mut place = |column, cells: Option<&[Cell]>| {
                    for row in 0..LIMBS {
                        match cells {
                            Some(cells) => {
                                cells[row].copy_advice(|| "operand", &mut region, column, row)?;
                            }
                            None => {
                                let zero = || Value::known(pallas::Base::ZERO);
                                region.assign_advice(|| "absent", column, row, zero)?;
                            }
                        }
                    }
                    Ok::<_, Error>(())
                };
                for (index, [a, b]) in self.factors.into_iter().enumerate() {
                    let product = products.get(index);
                    place(a, product.map(|product| &product.1 .0[..]))?;
                    place(b, product.map(|product| &product.2 .0[..]))?;
                }
                for (index, column) in self.terms.into_iter().enumerate() {
                    place(column, terms.get(index).map(|term| &term.1 .0[..]))?;
                }
                let mut quotient = Vec::with_capacity(LIMBS);
                for row in 0..LIMBS {
                    let limb = || witness.as_ref().map(|(quotient, _)| quotient[row]);
                    quotient.push(region.witness(|| "quotient", self.quotient, row, limb)?);
                }
                let mut carries = Vec::with_capacity(CARRIES);
                for row in 0..CARRIES {
                    let carry = || witness.as_ref().map(|(_, carries)| carries[row]);
                    carries.push(region.witness(|| "carry", self.carry, row, carry)?);
                }
                let quotient: [Cell; LIMBS] = quotient.try_into().expect("four limbs");
                Ok((quotient, carries))
            },
        )?;
        let quotient = limb_inputs::<QUOTIENT_TOP_BITS>(&QUOTIENT_NAME, &quotient);
        let carries: Vec<_> = carries
            .iter()
            .map(|carry| cell::<CARRY_BITS, _>(&CARRY_NAME, carry))
            .collect();
        self.range_check(&mut layouter, (quotient, carries))
    }

    /// Enforce that two values are congruent.
    pub(crate) fn congruent(
        &self,
        layouter: impl Layouter<pallas::Base>,
        a: &ForeignValue,
        b: &ForeignValue,
    ) -> Result<(), Error> {
        self.constrain(layouter, &[], &[(1, a), (-1, b)], 0)
    }

    /// Enforce that a value is not a multiple of the modulus, which has to be prime.
    pub(crate) fn nonzero(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &ForeignValue,
    ) -> Result<(), Error> {
        // A multiple has no inverse, and the congruence fails for whatever is witnessed.
        let inverse = value
            .integer()
            .map(|value| value.modinv(self.modulus()).unwrap_or_default());
        let [inverse] = self.witness(layouter.namespace(|| "inverse"), [inverse])?;
        self.constrain(layouter, &[(1, value, &inverse)], &[], -1)
    }
}

/// `a / b` rounded down, for a positive `b`.
fn floor_div(a: &BigInt, b: &BigInt) -> BigInt {
    let quotient = a / b;
    if (a % b).sign() == Sign::Minus {
        quotient - 1
    } else {
        quotient
    }
}

#[cfg(test)]
pub(super) mod tests {
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::{MockProver, VerifyFailure},
        plonk::Circuit,
    };

    use super::*;

    const ROW_LOG: u32 = 10;

    /// The order of the base field of Jubjub.
    fn modulus() -> BigUint {
        BigUint::parse_bytes(
            b"73eda753299d7d483339d80809a1d80553bda402fffe5bfeffffffff00000001",
            16,
        )
        .unwrap()
    }

    /// Checks `a b = c` modulo the modulus and that `b` is not zero, with `a` witnessed
    /// as it is given, so that a test can give limbs out of their range.
    #[derive(Clone)]
    struct Product {
        a: [pallas::Base; LIMBS],
        b: BigUint,
        c: BigUint,
    }

    impl Product {
        fn new(a: &BigUint, b: &BigUint) -> Self {
            Self {
                a: limb_elements(a),
                b: b.clone(),
                c: a * b % modulus(),
            }
        }
    }

    impl Circuit<pallas::Base> for Product {
        type Config = ForeignFieldConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            ForeignFieldConfig::configure(meta, &modulus())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let a = layouter.assign_region(
                || "a",
                |mut region| {
                    let mut cells = Vec::with_capacity(LIMBS);
                    for (limb, column) in self.a.iter().zip(config.values) {
                        cells.push(region.witness(|| "a", column, 0, || Value::known(*limb))?);
                    }
                    Ok(ForeignValue(cells.try_into().expect("four limbs")))
                },
            )?;
            config.range_check(&mut layouter, a.inputs(&LIMB_NAME))?;
            let [b, c] = config.witness(
                layouter.namespace(|| "b and c"),
                [Value::known(self.b.clone()), Value::known(self.c.clone())],
            )?;
            config.constrain(
                layouter.namespace(|| "a b = c"),
                &[(1, &a, &b)],
                &[(-1, &c)],
                0,
            )?;
            config.nonzero(layouter.namespace(|| "b is not zero"), &b)
        }
    }

    fn verify(circuit: &Product) -> Result<(), Vec<VerifyFailure>> {
        MockProver::run(ROW_LOG, circuit, vec![]).unwrap().verify()
    }

    #[test]
    #[should_panic(expected = "a modulus above 3 2^253")]
    fn a_modulus_whose_quotients_do_not_fit_is_refused() {
        let mut meta = ConstraintSystem::default();
        ForeignFieldConfig::configure(&mut meta, &(BigUint::from(1u8) << (VALUE_BITS - 1)));
    }

    #[test]
    fn congruences_hold_for_the_values_of_the_field() {
        let m = modulus();
        let largest = (BigUint::from(1u8) << VALUE_BITS) - 1u8;
        for (a, b) in [
            (BigUint::from(0u8), BigUint::from(5u8)),
            (&m - 1u8, &m - 1u8),
            (m.clone(), BigUint::from(3u8)),
            (largest.clone(), largest),
        ] {
            assert_eq!(verify(&Product::new(&a, &b)), Ok(()));
        }
    }

    #[test]
    fn a_false_congruence_fails() {
        let mut circuit = Product::new(&BigUint::from(7u8), &BigUint::from(9u8));
        circuit.c += 1u8;
        assert!(verify(&circuit).is_err());
    }

    #[test]
    fn a_multiple_of_the_modulus_is_zero() {
        assert!(verify(&Product::new(&BigUint::from(7u8), &modulus())).is_err());
    }

    #[cfg(feature = "test-dependencies")]
    #[test]
    fn rejects_lies_about_congruence_intermediates() {
        use crate::utilities::rigidity;

        // The congruence ties its three operands together, so none of them may change alone.
        let circuit = Product::new(&(modulus() - 5u8), &(modulus() / 3u8));
        assert_eq!(
            rigidity::sweep(ROW_LOG, &circuit, &[], rigidity::LIES_PER_SITE),
            rigidity::expected(&[
                ("a", false),
                ("carry", false),
                ("foreign limb", false),
                ("quotient", false),
            ]),
        );
    }

    /// The order of the Pallas base field.
    fn order() -> BigUint {
        natural(&-pallas::Base::ONE) + 1u8
    }

    /// Checks `a b - t + constant = 0` modulo the modulus, with the quotient and the
    /// carries that a prover forged.
    #[derive(Clone)]
    struct Forged {
        a: BigUint,
        b: BigUint,
        t: BigUint,
        constant: i64,
        witness: CongruenceWitness,
        /// The operand and the limb that a [`stale`] cell stands for.
        stale: Option<(usize, usize)>,
    }

    /// A cell that gives `value` to whoever reads it, while the proof has another value in
    /// it. Only the constraint of a copy tells the two apart.
    pub(in crate::utilities) fn stale(
        layouter: &mut impl Layouter<pallas::Base>,
        column: Column<Advice>,
        value: Value<pallas::Base>,
    ) -> Result<Cell, Error> {
        layouter.assign_region(
            || "stale cell",
            |mut region| {
                let read = region.assign_advice(|| "read", column, 0, || value)?;
                let held = || value.map(|value| value + pallas::Base::ONE);
                region.assign_advice(|| "held", column, 0, held)?;
                Ok(read)
            },
        )
    }

    /// Whether a copy refuses `result`, and nothing else does. The prover also reports that
    /// a [`stale`] cell is assigned twice, which is no constraint.
    pub(in crate::utilities) fn only_copies_refuse(result: Result<(), Vec<VerifyFailure>>) -> bool {
        let mut failures = result.err().unwrap_or_default();
        failures
            .retain(|failure| !matches!(failure, VerifyFailure::CellAssignedMultipleTimes { .. }));
        !failures.is_empty()
            && failures
                .iter()
                .all(|failure| matches!(failure, VerifyFailure::Permutation { .. }))
    }

    impl Forged {
        /// The congruence with `quotient`, and the carries that satisfy the gate for it
        /// modulo `p`.
        fn new(a: &BigUint, b: &BigUint, t: &BigUint, constant: i64, quotient: BigUint) -> Self {
            let mut meta = ConstraintSystem::default();
            let config = ForeignFieldConfig::configure(&mut meta, &modulus());
            let offset = BigUint::from(1u8) << QUOTIENT_OFFSET_BITS;
            let congruence = Congruence {
                products: vec![(1.into(), [split(a), split(b)])],
                terms: vec![((-1).into(), split(t))],
                constant: constant.into(),
                quotient: split(&(offset + quotient)),
            };
            let [_, low, high] = congruence.differences(&config.integers);
            let half = field(&(BigInt::from(1) << (2 * LIMB_BITS)))
                .invert()
                .unwrap();
            let offset = pallas::Base::from_u128(1 << (CARRY_BITS - 1));
            let first = field(&low) * half;
            let second = (field(&high) + first) * half;
            Self {
                a: a.clone(),
                b: b.clone(),
                t: t.clone(),
                constant,
                witness: (
                    congruence.quotient.each_ref().map(field),
                    [first + offset, second + offset],
                ),
                stale: None,
            }
        }
    }

    impl Circuit<pallas::Base> for Forged {
        type Config = ForeignFieldConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            ForeignFieldConfig::configure(meta, &modulus())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let operands = [&self.a, &self.b, &self.t].map(|value| Value::known(value.clone()));
            let mut operands = config.witness(layouter.namespace(|| "operands"), operands)?;
            if let Some((operand, limb)) = self.stale {
                let cell = &mut operands[operand].0[limb];
                *cell = stale(&mut layouter, config.quotient, cell.value().copied())?;
            }
            let [a, b, t] = &operands;
            config.constrain_with(
                layouter,
                &[(1, a, b)],
                &[(-1, t)],
                self.constant,
                Value::known(self.witness),
            )
        }
    }

    /// The gate accepts each of these false congruences, and only a range check of the
    /// quotient or of a carry refuses it:
    ///
    /// - A congruence holds modulo `p 2^272`, which a quotient of 272 bits makes up for a
    ///   value that is no multiple of the modulus.
    /// - With carries of any size, a congruence holds modulo `p` alone, as `m / m = 1` does.
    /// - With a first carry of 119 bits, the first half of a congruence wraps around `p`
    ///   once, and a product that is false by `p` holds.
    #[test]
    fn a_quotient_or_carry_out_of_its_range_fails() {
        let [zero, one] = [0u8, 1].map(BigUint::from);
        let lift = order() << (LIMBS * LIMB_BITS);
        let a = modulus() - &lift % modulus();
        let quotient = Forged::new(&a, &one, &zero, 0, (&a + lift) / modulus());

        let inverse = modulus().modinv(&order()).unwrap();
        let carries = Forged::new(&modulus(), &inverse, &zero, -1, zero.clone());

        let (a, b) = (modulus() - 5u8, modulus() / 3u8);
        let total = &a * &b + order();
        let t = &total % modulus();
        let wrap = Forged::new(&a, &b, &t, 0, (&total - &t) / modulus());
        assert_eq!(natural(&wrap.witness.1[0]).bits(), 119);

        for forged in [quotient, carries, wrap] {
            let prover = MockProver::run(ROW_LOG, &forged, vec![]).unwrap();
            let failures = prover.verify().unwrap_err();
            assert!(failures
                .iter()
                .all(|failure| matches!(failure, VerifyFailure::SegmentInputOutOfRange { .. })));
        }
    }

    #[test]
    fn a_congruence_is_bound_to_the_cells_of_its_operands() {
        let (a, b) = (modulus() - 5u8, modulus() / 3u8);
        let product = &a * &b;
        let t = &product % modulus();
        let mut circuit = Forged::new(&a, &b, &t, 0, (&product - &t) / modulus());
        let run = |circuit: &Forged| MockProver::run(ROW_LOG, circuit, vec![]).unwrap().verify();
        assert_eq!(run(&circuit), Ok(()));
        for operand in 0..3 {
            for limb in 0..LIMBS {
                circuit.stale = Some((operand, limb));
                assert!(only_copies_refuse(run(&circuit)), "{operand} {limb}");
            }
        }
    }

    /// The gate checks a congruence modulo `p`, and its two halves modulo 2^272. Each of the
    /// three refuses a change to `a` that the other two accept:
    ///
    /// - With `b = 2^68`, one more in the last limb of `a` adds 2^272 to the product. The
    ///   halves and the carries are the same, and only the congruence modulo `p` is off.
    /// - A multiple of `p` is nothing modulo `p`. With `b = p`, 2^18 more in the first limb
    ///   of `a` adds 2^136 to the second half, which one more in its carry takes up, and
    ///   only the first half is off.
    /// - With `b = p`, one more in the third limb of `a` changes the second half alone.
    #[test]
    fn each_equation_of_the_gate_is_needed() {
        let power = |bits: usize| BigUint::from(1u8) << bits;
        // The limbs of `a` have room for what is added to them.
        let a = ((modulus() / 3u8) >> LIMB_BITS << LIMB_BITS) + 12345u32;
        for (equation, (b, added, carry)) in [
            (power(LIMB_BITS), power(3 * LIMB_BITS), 0),
            (order(), power(18), 1),
            (order(), power(2 * LIMB_BITS), 0),
        ]
        .into_iter()
        .enumerate()
        {
            let product = &a * &b;
            let t = &product % modulus();
            let mut circuit = Forged::new(&a, &b, &t, 0, (&product - &t) / modulus());
            let run =
                |circuit: &Forged| MockProver::run(ROW_LOG, circuit, vec![]).unwrap().verify();
            assert_eq!(run(&circuit), Ok(()));

            circuit.a += added;
            circuit.witness.1[1] += pallas::Base::from(carry);
            let failures = run(&circuit).unwrap_err();
            let [VerifyFailure::ConstraintNotSatisfied { constraint, .. }] = &failures[..] else {
                panic!("one equation refuses: {failures:?}");
            };
            let gate = (0, "foreign field congruence").into();
            assert_eq!(*constraint, (gate, equation, "").into());
        }
    }

    /// Witnesses `value` as a canonical value.
    #[derive(Clone)]
    struct Canonical(BigUint);

    impl Circuit<pallas::Base> for Canonical {
        type Config = ForeignFieldConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            ForeignFieldConfig::configure(meta, &modulus())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            config.witness_canonical(layouter, Value::known(self.0.clone()))?;
            Ok(())
        }
    }

    #[test]
    fn a_canonical_value_is_below_the_modulus() {
        let verify = |value| {
            MockProver::run(ROW_LOG, &Canonical(value), vec![])
                .unwrap()
                .verify()
        };
        assert_eq!(verify(modulus() - 1u8), Ok(()));
        // The modulus encodes zero a second time.
        assert!(verify(modulus()).is_err());
    }

    #[test]
    fn a_limb_out_of_its_range_fails() {
        // The same integer with 2^68 moved from the second limb into the first.
        let a = BigUint::from(1u8) << LIMB_BITS;
        let mut circuit = Product::new(&a, &BigUint::from(3u8));
        circuit.a = [
            pallas::Base::from_u128(1 << LIMB_BITS),
            pallas::Base::ZERO,
            pallas::Base::ZERO,
            pallas::Base::ZERO,
        ];
        // A product above 2^255, which is congruent to the canonical one, as the chip
        // witnesses it.
        let mut wide = Product::new(&a, &BigUint::from(3u8));
        wide.c += modulus() * 2u8;
        assert!(wide.c.bits() > VALUE_BITS as u64);
        for circuit in [circuit, wide] {
            let failures = verify(&circuit).unwrap_err();
            assert!(failures
                .iter()
                .all(|failure| matches!(failure, VerifyFailure::SegmentInputOutOfRange { .. })));
        }
    }
}
