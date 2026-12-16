//! Reduction of 512-bit integers to canonical field elements, and limb encodings.
//!
//! A value is held as radix-2^64 limbs, least significant first. Each limb is a
//! [`CheckedWord`], and limbs that encode a canonical field element are
//! [`CanonicalWords`]. The chip reduces a 512-bit integer, such as a BLAKE2b-512
//! digest, modulo the Pallas base or scalar field by long multiplication with carries,
//! checks that limbs encode a canonical field element, and decomposes limbs into bits.

use std::{array, borrow::Borrow, marker::PhantomData};

use super::Gadget;
use bitvec::view::BitViewSized;
use ff::{Field, FieldBits, PrimeField, PrimeFieldBits};
use halo2_proofs::{
    circuit::{AssignedCell, CompositeAnnotation, CompositeCell, Layouter, Region, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed, Selector},
    poly::Rotation,
};
use num_bigint::BigUint;
use pasta_curves::pallas;

type Cell = AssignedCell<pallas::Base, pallas::Base>;

/// What [`Limbs`] names the type of its value, which is an array of limbs of any
/// length.
const LIMBS: &str = "halo2_gadgets::utilities::reduction::Limbs";

/// The limbs of an integer that a region assigns, least significant first.
struct Limbs(&'static str);

impl CompositeAnnotation for Limbs {
    fn as_str(&self) -> &str {
        self.0
    }

    fn value_type(&self) -> Option<&str> {
        Some(LIMBS)
    }
}

/// A cell constrained to hold a bit by [`ReductionConfig::limb_bits`].
///
/// Only the reduction chip constructs this type. Curve gadgets take it instead
/// of an arbitrary assigned cell, so their binary-input assumption is explicit.
#[derive(Clone, Debug)]
pub struct CheckedBit(Cell);

impl std::ops::Deref for CheckedBit {
    type Target = Cell;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A cell constrained to hold an integer below 2^64.
///
/// Only this crate constructs this type: the reduction chip from range-checked limbs,
/// and the BLAKE2b chip from sixteen checked nibbles. A BLAKE2b lane in capture mode
/// (the `unstable-binary-circuits` feature) returns digest words whose range only the bound
/// binary circuit enforces. The reduction takes this type instead of an arbitrary
/// assigned cell, because its integer equalities hold only for limbs below 2^64.
#[derive(Clone, Debug)]
pub struct CheckedWord(pub(crate) Cell);

impl std::ops::Deref for CheckedWord {
    type Target = Cell;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Borrow<Cell> for CheckedWord {
    fn borrow(&self) -> &Cell {
        &self.0
    }
}

/// The four [`CheckedWord`] limbs, least significant first, of an integer below the
/// modulus of `F`.
///
/// [`ReductionConfig::reduce`] and the canonicity checks construct this type, and
/// [`ReductionConfig::base_from_words`] takes it. A scalar-field value at or above the
/// base modulus therefore cannot wrap when it is read as a base-field element.
#[derive(Clone, Debug)]
pub struct CanonicalWords<F> {
    words: [CheckedWord; FIELD_WORDS],
    field: PhantomData<F>,
}

impl<F> CanonicalWords<F> {
    fn new(words: [CheckedWord; FIELD_WORDS]) -> Self {
        Self {
            words,
            field: PhantomData,
        }
    }
}

impl<F> std::ops::Deref for CanonicalWords<F> {
    type Target = [CheckedWord];

    fn deref(&self) -> &Self::Target {
        &self.words
    }
}

const WORD_BYTES: usize = std::mem::size_of::<u64>();
const WORD_BITS: usize = u64::BITS as usize;
/// Number of checked bits assigned on each packing row.
const BITS_PER_ROW: usize = 8;
/// The byte length of the canonical encoding of a Pallas field element.
const FIELD_BYTES: usize = 32;
/// The number of radix-2^64 limbs of a field element.
const FIELD_WORDS: usize = FIELD_BYTES / WORD_BYTES;
/// The number of radix-2^64 limbs of the 512-bit integers that the chip reduces.
const WIDE_WORDS: usize = 2 * FIELD_WORDS;

/// The radix-2^64 limbs of the canonical encoding of a field element, least significant
/// first.
pub fn le_words(repr: [u8; FIELD_BYTES]) -> [u64; FIELD_WORDS] {
    let words = repr.as_chunks::<WORD_BYTES>().0;
    std::array::from_fn(|index| u64::from_le_bytes(words[index]))
}

const QUOTIENT_WORDS: usize = WIDE_WORDS - FIELD_WORDS + 1;
// At most four products of u64 values feed each row of the multiplication.
const CARRY_BITS: usize = WORD_BITS + 3;

fn radix() -> pallas::Base {
    pallas::Base::from_u128(1 << WORD_BITS)
}

/// Read the characteristic in little-endian bit order. The format of
/// `PrimeField::MODULUS` is implementation-specific.
fn modulus(bits: FieldBits<impl BitViewSized>) -> Result<BigUint, Error> {
    // Four words hold the modulus. Its highest word must be nonzero
    // so that every 512-bit input gives a quotient below 2^320.
    let highest_bit = bits.last_one().ok_or(Error::Synthesis)?;
    if highest_bit / WORD_BITS != FIELD_WORDS - 1 {
        return Err(Error::Synthesis);
    }
    let mut modulus = BigUint::default();
    for bit in bits.iter_ones() {
        modulus.set_bit(bit as u64, true);
    }
    Ok(modulus)
}

/// Configuration of the reduction chip.
#[derive(Clone, Debug)]
pub struct ReductionConfig {
    terms: [Column<Advice>; FIELD_WORDS],
    coefficients: [Column<Fixed>; FIELD_WORDS],
    addend: Column<Advice>,
    target: Column<Advice>,
    carry: Column<Advice>,
    bits: [Column<Advice>; BITS_PER_ROW],
    range: Selector,
    carry_range: Selector,
    step: Selector,
    bit: Selector,
    pack: Selector,
    nonzero: Selector,
}

type LinearTerm<'a> = (u64, &'a Cell);

struct Row<'a> {
    terms: [Option<LinearTerm<'a>>; FIELD_WORDS],
    addend: Option<&'a Cell>,
    target: &'a Cell,
}

impl ReductionConfig {
    /// Configures the chip, with its own advice and fixed columns. It assigns its zeros
    /// through the constant column that the caller enables.
    pub fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self {
        let terms = std::array::from_fn(|_| meta.advice_column());
        let coefficients = std::array::from_fn(|_| meta.fixed_column());
        let [addend, target, carry] = std::array::from_fn(|_| meta.advice_column());
        for column in terms.into_iter().chain([addend, target, carry]) {
            meta.enable_equality(column);
        }
        let bits: [Column<Advice>; BITS_PER_ROW] = std::array::from_fn(|_| meta.advice_column());
        for column in bits {
            meta.enable_equality(column);
        }
        let range = meta.selector();
        let carry_range = meta.selector();
        for (selector, width) in [(range, WORD_BITS), (carry_range, CARRY_BITS)] {
            meta.create_gate("pack bounded integer", |meta| {
                let q = meta.query_selector(selector);
                let mut difference = meta.query_advice(target, Rotation::cur());
                for i in 0..width {
                    let bit = meta
                        .query_advice(bits[i % BITS_PER_ROW], Rotation((i / BITS_PER_ROW) as i32));
                    difference = difference - bit * pallas::Base::from_u128(1 << i);
                }
                [q * difference]
            });
        }
        let step = meta.selector();
        meta.create_gate("integer equality with carries", |meta| {
            let q = meta.query_selector(step);
            let before = meta.query_advice(carry, Rotation::cur());
            let after = meta.query_advice(carry, Rotation::next());
            let addend = meta.query_advice(addend, Rotation::cur());
            let target = meta.query_advice(target, Rotation::cur());
            let mut difference = before + addend - target - after * radix();
            for (term, coefficient) in terms.into_iter().zip(coefficients) {
                difference = difference
                    + meta.query_advice(term, Rotation::cur()) * meta.query_fixed(coefficient);
            }
            [q * difference]
        });
        let bit = meta.selector();
        meta.create_gate("bounded integer bit", |meta| {
            let q = meta.query_selector(bit);
            bits.into_iter()
                .map(|column| {
                    let value = meta.query_advice(column, Rotation::cur());
                    q.clone() * value.clone() * (value - Expression::Constant(pallas::Base::ONE))
                })
                .collect::<Vec<_>>()
        });
        let pack = meta.selector();
        meta.create_gate("bind base field encoding", |meta| {
            let q = meta.query_selector(pack);
            let mut value = meta.query_advice(target, Rotation::cur());
            let mut weight = pallas::Base::ONE;
            for col in terms {
                value = value - meta.query_advice(col, Rotation::cur()) * weight;
                weight *= radix();
            }
            [q * value]
        });
        let nonzero = meta.selector();
        meta.create_gate("nonzero recovery field value", |meta| {
            let q = meta.query_selector(nonzero);
            let a = meta.query_advice(terms[0], Rotation::cur());
            let inv = meta.query_advice(terms[1], Rotation::cur());
            [q * (a * inv - Expression::Constant(pallas::Base::ONE))]
        });
        Self {
            terms,
            coefficients,
            addend,
            target,
            carry,
            bits,
            range,
            carry_range,
            step,
            bit,
            pack,
            nonzero,
        }
    }

    /// Reduce a 512-bit integer, given as limbs, modulo the modulus of `P`, and return
    /// the canonical limbs of the result.
    ///
    /// Returns [`Error::Synthesis`] unless the modulus has 193 to 256 bits.
    pub fn reduce<P: PrimeFieldBits>(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        digest: &[CheckedWord; WIDE_WORDS],
    ) -> Result<CanonicalWords<P>, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.reduction.reduce"));
        let modulus = modulus(P::char_le_bits())?;
        let max = &modulus - 1u8;
        let number = digest
            .iter()
            .rev()
            .fold(Value::known(BigUint::default()), |acc, word| {
                acc.zip(word.value()).map(|(acc, word)| {
                    let bytes = word.to_repr();
                    (acc << WORD_BITS) + u64::from_le_bytes(bytes[..WORD_BYTES].try_into().unwrap())
                })
            });
        let quotient = number
            .as_ref()
            .map(|number| words::<QUOTIENT_WORDS>(&(number / &modulus)));
        let remainder = number.as_ref().map(|number| number % &modulus);
        let complement = remainder
            .as_ref()
            .map(|remainder| words::<FIELD_WORDS>(&(&max - remainder)));
        let remainder = remainder.as_ref().map(words::<FIELD_WORDS>);
        let q = self.witness_words(&mut layouter, "quotient limb", quotient)?;
        let r = self.witness_words(&mut layouter, "remainder limb", remainder)?;
        let c = self.witness_words(&mut layouter, "complement limb", complement)?;

        // digest = q * modulus + r, by radix-2^64 long multiplication.
        let modulus_words = words::<FIELD_WORDS>(&modulus);
        let rows = digest
            .iter()
            .enumerate()
            .map(|(i, target)| Row {
                terms: std::array::from_fn(|j| {
                    i.checked_sub(j)
                        .and_then(|k| q.get(k))
                        .map(|word| (modulus_words[j], &word.0))
                }),
                addend: r.get(i).map(|word| &word.0),
                target: &target.0,
            })
            .collect::<Vec<_>>();
        self.enforce_rows(layouter.namespace(|| "quotient and remainder"), &rows)?;

        // The nonnegative complement witnesses r <= modulus - 1.
        let max_words = layouter.assign_region(
            || "modulus minus one limbs",
            |mut region| {
                words::<FIELD_WORDS>(&max)
                    .into_iter()
                    .enumerate()
                    .map(|(i, word)| {
                        region.assign_advice_from_constant(
                            || "modulus minus one limb",
                            self.target,
                            i,
                            pallas::Base::from(word),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let rows = max_words
            .iter()
            .enumerate()
            .map(|(i, target)| {
                let mut terms = [None; FIELD_WORDS];
                terms[0] = Some((1, &r[i].0));
                Row {
                    terms,
                    addend: Some(&c[i].0),
                    target,
                }
            })
            .collect::<Vec<_>>();
        self.enforce_rows(layouter.namespace(|| "canonical remainder"), &rows)?;
        Ok(CanonicalWords::new(r))
    }

    /// The base field element that canonical limbs encode.
    pub fn base_from_words(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        limbs: &CanonicalWords<pallas::Base>,
    ) -> Result<Cell, Error> {
        let mut layouter =
            layouter.namespace(|| Gadget::new("utilities.reduction.base_from_words"));
        layouter.assign_region(
            || "pack canonical limbs into pallas::Base",
            |mut region| {
                self.pack.enable(&mut region, 0)?;
                let mut weight = pallas::Base::ONE;
                let mut value = Value::known(pallas::Base::ZERO);
                for (limb, column) in limbs.iter().zip(self.terms) {
                    limb.copy_advice(|| "limb", &mut region, column, 0)?;
                    value = value + limb.value().map(|limb| *limb * weight);
                    weight *= radix();
                }
                region.assign_advice(|| "field element", self.target, 0, || value)
            },
        )
    }

    /// Constrain a value to be nonzero.
    pub fn require_nonzero(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &Cell,
    ) -> Result<(), Error> {
        let mut layouter =
            layouter.namespace(|| Gadget::new("utilities.reduction.require_nonzero"));
        layouter.assign_region(
            || "nonzero value",
            |mut region| {
                self.nonzero.enable(&mut region, 0)?;
                value.copy_advice(|| "original", &mut region, self.terms[0], 0)?;
                region.assign_advice(
                    || "inverse",
                    self.terms[1],
                    0,
                    || {
                        value
                            .value()
                            .map(|v| v.invert().unwrap_or(pallas::Base::ZERO))
                    },
                )?;
                Ok(())
            },
        )
    }

    /// Constrain the four 64-bit words of a base-field cell's canonical encoding.
    pub fn base_words(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &Cell,
    ) -> Result<CanonicalWords<pallas::Base>, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.reduction.base_words"));
        let limbs = self.witness_words(
            &mut layouter,
            "canonical limb",
            value.value().map(|value| le_words(value.to_repr())),
        )?;
        layouter.assign_region(
            || "bind canonical base field limbs",
            |mut region| {
                self.pack.enable(&mut region, 0)?;
                for (limb, column) in limbs.iter().zip(self.terms) {
                    limb.copy_advice(|| "limb", &mut region, column, 0)?;
                }
                value.copy_advice(|| "base field value", &mut region, self.target, 0)?;
                Ok(())
            },
        )?;
        self.require_base_words(layouter, &limbs)
    }

    /// Check that four words encode a 256-bit integer below the base modulus, and
    /// return them as canonical limbs. This checks the input word ranges, then proves
    /// `r + c = p - 1` for a nonnegative, range-checked complement `c`.
    ///
    /// Returns [`Error::Synthesis`] if the slice does not contain exactly four limbs.
    pub fn require_base_words<L: Borrow<Cell>>(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        limbs: &[L],
    ) -> Result<CanonicalWords<pallas::Base>, Error> {
        let mut layouter =
            layouter.namespace(|| Gadget::new("utilities.reduction.require_base_words"));
        let limbs: &[L; FIELD_WORDS] = limbs.try_into().map_err(|_| Error::Synthesis)?;
        let limbs = limbs.each_ref().map(|limb| limb.borrow().clone());
        layouter.assign_region(
            || "range-check base words",
            |mut region| {
                for (i, limb) in limbs.iter().enumerate() {
                    let offset = i * WORD_BITS.div_ceil(BITS_PER_ROW);
                    let limb = limb.copy_advice(|| "limb", &mut region, self.target, offset)?;
                    self.assign_bits(&mut region, offset, &limb, WORD_BITS)?;
                }
                Ok(())
            },
        )?;
        let max = modulus(pallas::Base::char_le_bits())? - 1u8;
        let number = limbs
            .iter()
            .rev()
            .fold(Value::known(BigUint::default()), |acc, limb| {
                acc.zip(limb.value()).map(|(acc, limb)| {
                    let bytes = limb.to_repr();
                    (acc << WORD_BITS) + u64::from_le_bytes(bytes[..WORD_BYTES].try_into().unwrap())
                })
            });
        let complement = number.as_ref().map(|number| {
            if number <= &max {
                words::<FIELD_WORDS>(&(&max - number))
            } else {
                // An out-of-range candidate has no valid complement. Supply a
                // witness so that the constraints, rather than synthesis, reject it.
                [0; FIELD_WORDS]
            }
        });
        let complement = self.witness_words(&mut layouter, "complement limb", complement)?;
        let max_words = layouter.assign_region(
            || "maximum base limbs",
            |mut region| {
                words::<FIELD_WORDS>(&max)
                    .into_iter()
                    .enumerate()
                    .map(|(i, word)| {
                        region.assign_advice_from_constant(
                            || "modulus minus one limb",
                            self.target,
                            i,
                            pallas::Base::from(word),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let rows = max_words
            .iter()
            .enumerate()
            .map(|(i, target)| {
                let mut terms = [None; FIELD_WORDS];
                terms[0] = Some((1, &limbs[i]));
                Row {
                    terms,
                    addend: Some(&complement[i].0),
                    target,
                }
            })
            .collect::<Vec<_>>();
        self.enforce_rows(layouter.namespace(|| "canonical base words"), &rows)?;
        Ok(CanonicalWords::new(limbs.map(CheckedWord)))
    }

    /// Expose a little-endian, binary decomposition of the supplied limbs.
    /// Each returned bit is constrained both to its limb and to the set {0, 1}.
    pub fn limb_bits(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        limbs: &[CheckedWord],
    ) -> Result<Vec<CheckedBit>, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.reduction.limb_bits"));
        layouter.assign_region(
            || "bits of canonical limbs",
            |mut region| {
                let mut bits = Vec::with_capacity(limbs.len() * WORD_BITS);
                for (i, limb) in limbs.iter().enumerate() {
                    let offset = i * WORD_BITS.div_ceil(BITS_PER_ROW);
                    let limb = limb.copy_advice(|| "limb", &mut region, self.target, offset)?;
                    bits.extend(
                        self.assign_bits(&mut region, offset, &limb, WORD_BITS)?
                            .into_iter()
                            .map(CheckedBit),
                    );
                }
                Ok(bits)
            },
        )
    }

    /// Witness 64-bit limbs with their range checks, as one value that `name`
    /// names.
    pub fn witness_words<const N: usize>(
        &self,
        layouter: &mut impl Layouter<pallas::Base>,
        name: &'static str,
        words: Value<[u64; N]>,
    ) -> Result<[CheckedWord; N], Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.reduction.witness_words"));
        let offset = |index| index * WORD_BITS.div_ceil(BITS_PER_ROW);
        let annotation = |_| "limb";
        let limb = |words: &[u64; N], index: usize| pallas::Base::from(words[index]);
        layouter.assign_region(
            || "range-checked limbs",
            |mut region| {
                let limbs: [Cell; N] = region.assign_composite_advice(
                    || Limbs(name),
                    || words,
                    array::from_fn(|index| -> CompositeCell<'_, _, _, _> {
                        (&annotation, self.target, offset(index), &limb)
                    }),
                )?;
                for (index, limb) in limbs.iter().enumerate() {
                    self.assign_bits(&mut region, offset(index), limb, WORD_BITS)?;
                }
                Ok(limbs.map(CheckedWord))
            },
        )
    }

    fn assign_bits(
        &self,
        region: &mut Region<'_, pallas::Base>,
        offset: usize,
        word: &Cell,
        width: usize,
    ) -> Result<Vec<Cell>, Error> {
        let selector = if width == WORD_BITS {
            self.range
        } else {
            self.carry_range
        };
        selector.enable(region, offset)?;
        let encoding = word.value().map(|value| value.to_repr());
        let mut bits = Vec::with_capacity(width);
        for row in 0..width.div_ceil(BITS_PER_ROW) {
            self.bit.enable(region, offset + row)?;
            for (column, advice) in self.bits.into_iter().enumerate() {
                let i = row * BITS_PER_ROW + column;
                if i < width {
                    bits.push(region.assign_advice(
                        || "decomposition bit",
                        advice,
                        offset + row,
                        || {
                            encoding.map(|bytes| {
                                pallas::Base::from(u64::from((bytes[i / 8] >> (i % 8)) & 1))
                            })
                        },
                    )?);
                } else {
                    region.assign_advice_from_constant(
                        || "padding bit",
                        advice,
                        offset + row,
                        pallas::Base::ZERO,
                    )?;
                }
            }
        }
        Ok(bits)
    }

    fn enforce_rows(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        rows: &[Row<'_>],
    ) -> Result<(), Error> {
        let inverse = radix().invert().unwrap();
        let carries = layouter.assign_region(
            || "integer equality",
            |mut region| {
                let mut carry = region.assign_advice_from_constant(
                    || "initial carry",
                    self.carry,
                    0,
                    pallas::Base::ZERO,
                )?;
                let mut carries = Vec::with_capacity(rows.len());
                for (i, row) in rows.iter().enumerate() {
                    self.step.enable(&mut region, i)?;
                    let mut total = carry.value().copied() - row.target.value().copied();
                    row.target
                        .copy_advice(|| "target limb", &mut region, self.target, i)?;
                    for (j, term) in row.terms.iter().enumerate() {
                        let coefficient = match term {
                            Some((coefficient, word)) => {
                                let coefficient = pallas::Base::from(*coefficient);
                                word.copy_advice(|| "multiplicand", &mut region, self.terms[j], i)?;
                                total = total + word.value().copied() * Value::known(coefficient);
                                coefficient
                            }
                            None => pallas::Base::ZERO,
                        };
                        region.assign_fixed(
                            || "fixed multiplier",
                            self.coefficients[j],
                            i,
                            || Value::known(coefficient),
                        )?;
                        if term.is_none() {
                            region.assign_advice_from_constant(
                                || "absent product",
                                self.terms[j],
                                i,
                                pallas::Base::ZERO,
                            )?;
                        }
                    }
                    if let Some(addend) = row.addend {
                        addend.copy_advice(|| "addend", &mut region, self.addend, i)?;
                        total = total + addend.value().copied();
                    } else {
                        region.assign_advice_from_constant(
                            || "absent addend",
                            self.addend,
                            i,
                            pallas::Base::ZERO,
                        )?;
                    }
                    let next = total.map(|total| total * inverse);
                    carry = region.assign_advice(|| "limb carry", self.carry, i + 1, || next)?;
                    carries.push(carry.clone());
                }
                region.constrain_constant(carry.cell(), pallas::Base::ZERO)?;
                Ok(carries)
            },
        )?;

        // Each equation has magnitude below 2^(64+67), so equality in pallas::Base
        // implies integer equality. This check includes the multiplication carry.
        layouter.assign_region(
            || "range-checked carries",
            |mut region| {
                for (i, cell) in carries.iter().enumerate() {
                    let offset = i * CARRY_BITS.div_ceil(BITS_PER_ROW);
                    let cell = cell.copy_advice(|| "carry", &mut region, self.target, offset)?;
                    self.assign_bits(&mut region, offset, &cell, CARRY_BITS)?;
                }
                Ok(())
            },
        )
    }
}

fn words<const N: usize>(integer: &BigUint) -> [u64; N] {
    let digits = integer.to_u64_digits();
    assert!(digits.len() <= N);
    std::array::from_fn(|index| digits.get(index).copied().unwrap_or(0))
}

#[cfg(test)]
pub(crate) mod tests {
    use ff::FromUniformBytes;
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::{
            LieOutcome::{Accepted, Rejected},
            MockProver, Replacements,
        },
        plonk::{Circuit, Instance},
    };

    use super::*;
    use crate::utilities::lies;

    const ROW_LOG: u32 = 12;

    /// Returns `replacements` with what replaces the `N` limbs that a region
    /// assigns as one value: the limbs of another integer.
    pub(crate) fn replacing_limbs<const N: usize>(replacements: Replacements) -> Replacements {
        replacements.for_value(LIMBS, |limbs: &[u64; N]| {
            let mut another = *limbs;
            another[0] ^= 1;
            another
        })
    }

    /// Returns what a sweep of a reduction replaces: a field element, and the limbs
    /// of each length that a reduction assigns.
    fn replacements() -> Replacements {
        let replacements = Replacements::for_field::<pallas::Base>();
        let replacements = replacing_limbs::<FIELD_WORDS>(replacements);
        let replacements = replacing_limbs::<QUOTIENT_WORDS>(replacements);
        replacing_limbs::<WIDE_WORDS>(replacements)
    }

    /// Reduces a 512-bit integer modulo both Pallas moduli.
    struct WideCircuit {
        words: Value<[u64; WIDE_WORDS]>,
        expose_result: bool,
    }

    impl Circuit<pallas::Base> for WideCircuit {
        type Config = (ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                words: Value::unknown(),
                expose_result: self.expose_result,
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let reduced = meta.instance_column();
            meta.enable_equality(reduced);
            (ReductionConfig::configure(meta), reduced)
        }

        fn synthesize(
            &self,
            (config, reduced): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let words = config.witness_words(&mut layouter, "wide limb", self.words)?;
            let base = config.reduce::<pallas::Base>(layouter.namespace(|| "mod p"), &words)?;
            let scalar = config.reduce::<pallas::Scalar>(layouter.namespace(|| "mod q"), &words)?;
            config.limb_bits(layouter.namespace(|| "reduced base bits"), &base)?;
            if self.expose_result {
                for (row, limb) in base.iter().chain(scalar.iter()).enumerate() {
                    layouter.constrain_instance(limb.cell(), reduced, row)?;
                }
            }
            Ok(())
        }
    }

    fn limbs<F: PrimeField<Repr = [u8; FIELD_BYTES]>>(value: F) -> [pallas::Base; FIELD_WORDS] {
        le_words(value.to_repr()).map(pallas::Base::from)
    }

    #[test]
    fn modulus_must_span_exactly_four_words() {
        // Use a padded representation so that only the significant bits count.
        let with_high_bit = |index| {
            let mut bits = FieldBits::new([0u8; FIELD_BYTES + 1]);
            bits.set(0, true);
            bits.set(index, true);
            modulus(bits)
        };
        let min = (WIDE_WORDS - QUOTIENT_WORDS) * WORD_BITS;
        let end = FIELD_WORDS * WORD_BITS;
        for index in [min, end - 1] {
            assert_eq!(
                with_high_bit(index).unwrap(),
                (BigUint::from(1u8) << index) + 1u8
            );
        }
        for index in [min - 1, end] {
            assert!(matches!(with_high_bit(index), Err(Error::Synthesis)));
        }
    }

    #[test]
    fn reduces_like_to_base_and_to_scalar() {
        let patterned: [u8; 2 * FIELD_BYTES] = std::array::from_fn(|i| (i * 73 + 5) as u8);
        let wide_bytes = |number: &BigUint| {
            let encoding = number.to_bytes_le();
            let mut bytes = [0; 2 * FIELD_BYTES];
            bytes[..encoding.len()].copy_from_slice(&encoding);
            bytes
        };
        let base_modulus = BigUint::from_bytes_le(&(-pallas::Base::ONE).to_repr()) + 1u8;
        let scalar_modulus = BigUint::from_bytes_le(&(-pallas::Scalar::ONE).to_repr()) + 1u8;
        for bytes in [
            [0; 2 * FIELD_BYTES],
            wide_bytes(&(&base_modulus - 1u8)),
            wide_bytes(&base_modulus),
            wide_bytes(&scalar_modulus),
            [u8::MAX; 2 * FIELD_BYTES],
            patterned,
        ] {
            let words: [u64; WIDE_WORDS] = std::array::from_fn(|i| {
                u64::from_le_bytes(bytes[i * WORD_BYTES..][..WORD_BYTES].try_into().unwrap())
            });
            let mut expected = limbs(pallas::Base::from_uniform_bytes(&bytes)).to_vec();
            expected.extend(limbs(pallas::Scalar::from_uniform_bytes(&bytes)));
            let circuit = WideCircuit {
                words: Value::known(words),
                expose_result: true,
            };
            MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
                .unwrap()
                .assert_satisfied();

            expected[FIELD_WORDS] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .verify()
                .is_err());
        }
    }

    #[test]
    fn rejects_lies_about_reduction_intermediates() {
        let circuit = WideCircuit {
            words: Value::known([u64::MAX; WIDE_WORDS]),
            expose_result: false,
        };
        let swept = MockProver::sweep_lies(
            ROW_LOG,
            &circuit,
            vec![vec![]],
            &replacements(),
            lies::LIES_PER_SITE,
        )
        .unwrap();
        // Only the private wide limbs may change, one at a time or as one value; every
        // computed value is pinned.
        assert_eq!(
            swept,
            lies::expected(
                &[
                    (
                        &["mod p", "utilities.reduction.reduce", "canonical remainder"],
                        &[
                            ("integer equality", "limb carry", Rejected),
                            ("range-checked carries", "decomposition bit", Rejected),
                        ]
                    ),
                    (
                        &[
                            "mod p",
                            "utilities.reduction.reduce",
                            "quotient and remainder"
                        ],
                        &[
                            ("integer equality", "limb carry", Rejected),
                            ("range-checked carries", "decomposition bit", Rejected),
                        ]
                    ),
                    (
                        &[
                            "mod p",
                            "utilities.reduction.reduce",
                            "utilities.reduction.witness_words"
                        ],
                        &[
                            ("range-checked limbs", "decomposition bit", Rejected),
                            ("range-checked limbs", "limb", Rejected),
                        ]
                    ),
                    (
                        &["mod q", "utilities.reduction.reduce", "canonical remainder"],
                        &[
                            ("integer equality", "limb carry", Rejected),
                            ("range-checked carries", "decomposition bit", Rejected),
                        ]
                    ),
                    (
                        &[
                            "mod q",
                            "utilities.reduction.reduce",
                            "quotient and remainder"
                        ],
                        &[
                            ("integer equality", "limb carry", Rejected),
                            ("range-checked carries", "decomposition bit", Rejected),
                        ]
                    ),
                    (
                        &[
                            "mod q",
                            "utilities.reduction.reduce",
                            "utilities.reduction.witness_words"
                        ],
                        &[
                            ("range-checked limbs", "decomposition bit", Rejected),
                            ("range-checked limbs", "limb", Rejected),
                        ]
                    ),
                    (
                        &["reduced base bits", "utilities.reduction.limb_bits"],
                        &[("bits of canonical limbs", "decomposition bit", Rejected),]
                    ),
                    (
                        &["utilities.reduction.witness_words"],
                        &[
                            ("range-checked limbs", "decomposition bit", Rejected),
                            ("range-checked limbs", "limb", Accepted),
                        ]
                    ),
                ],
                &[
                    (
                        &[
                            "mod p",
                            "utilities.reduction.reduce",
                            "utilities.reduction.witness_words"
                        ],
                        &[
                            ("range-checked limbs", "complement limb", Rejected),
                            ("range-checked limbs", "quotient limb", Rejected),
                            ("range-checked limbs", "remainder limb", Rejected),
                        ]
                    ),
                    (
                        &[
                            "mod q",
                            "utilities.reduction.reduce",
                            "utilities.reduction.witness_words"
                        ],
                        &[
                            ("range-checked limbs", "complement limb", Rejected),
                            ("range-checked limbs", "quotient limb", Rejected),
                            ("range-checked limbs", "remainder limb", Rejected),
                        ]
                    ),
                    (
                        &["utilities.reduction.witness_words"],
                        &[("range-checked limbs", "wide limb", Accepted),]
                    ),
                ]
            )
        );
    }

    /// A direct test of the base-field canonicity check, with no public output.
    struct CanonicalCircuit<const N: usize> {
        limbs: [pallas::Base; N],
    }

    impl<const N: usize> Circuit<pallas::Base> for CanonicalCircuit<N> {
        type Config = (ReductionConfig, Column<Advice>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                limbs: [pallas::Base::ZERO; N],
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let input = meta.advice_column();
            meta.enable_equality(input);
            (ReductionConfig::configure(meta), input)
        }

        fn synthesize(
            &self,
            (config, input): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let limbs = layouter.assign_region(
                || "candidate base words",
                |mut region| {
                    self.limbs
                        .into_iter()
                        .enumerate()
                        .map(|(i, limb)| {
                            region.assign_advice(|| "candidate", input, i, || Value::known(limb))
                        })
                        .collect::<Result<Vec<_>, _>>()
                },
            )?;
            config.require_base_words(layouter.namespace(|| "canonical"), &limbs)?;
            Ok(())
        }
    }

    #[test]
    fn rejects_wrong_base_word_counts_during_synthesis() {
        fn check<const N: usize>() {
            let circuit = CanonicalCircuit {
                limbs: [pallas::Base::ZERO; N],
            };
            assert!(matches!(
                MockProver::run(ROW_LOG, &circuit, vec![]),
                Err(Error::Synthesis)
            ));
        }
        check::<0>();
        check::<{ FIELD_WORDS - 1 }>();
        check::<{ FIELD_WORDS + 1 }>();
    }

    #[test]
    fn requires_canonical_base_words() {
        let modulus = BigUint::from_bytes_le(&(-pallas::Base::ONE).to_repr()) + 1u8;
        let encoded = |number: &BigUint| words::<FIELD_WORDS>(number).map(pallas::Base::from);
        for (limbs, valid) in [
            (encoded(&BigUint::default()), true),
            (encoded(&(&modulus - 1u8)), true),
            (encoded(&modulus), false),
            (
                encoded(&((BigUint::from(1u8) << (FIELD_WORDS * WORD_BITS)) - 1u8)),
                false,
            ),
            (
                [
                    pallas::Base::from_u128(1u128 << WORD_BITS),
                    pallas::Base::ZERO,
                    pallas::Base::ZERO,
                    pallas::Base::ZERO,
                ],
                false,
            ),
        ] {
            let circuit = CanonicalCircuit { limbs };
            let prover = MockProver::run(ROW_LOG, &circuit, vec![]).unwrap();
            assert_eq!(prover.verify().is_ok(), valid, "candidate {limbs:?}");
        }
    }

    #[test]
    fn rejects_lie_about_canonical_complement() {
        let circuit = CanonicalCircuit {
            limbs: [pallas::Base::ZERO; FIELD_WORDS],
        };
        let swept = MockProver::sweep_lies(
            ROW_LOG,
            &circuit,
            vec![],
            &replacements(),
            lies::LIES_PER_SITE,
        )
        .unwrap();
        // Only the candidate, the circuit's private input, may change; every computed
        // value is pinned.
        assert_eq!(
            swept,
            lies::expected(
                &[
                    (&[], &[("candidate base words", "candidate", Accepted),]),
                    (
                        &["canonical", "utilities.reduction.require_base_words"],
                        &[("range-check base words", "decomposition bit", Rejected),]
                    ),
                    (
                        &[
                            "canonical",
                            "utilities.reduction.require_base_words",
                            "canonical base words"
                        ],
                        &[
                            ("integer equality", "limb carry", Rejected),
                            ("range-checked carries", "decomposition bit", Rejected),
                        ]
                    ),
                    (
                        &[
                            "canonical",
                            "utilities.reduction.require_base_words",
                            "utilities.reduction.witness_words"
                        ],
                        &[
                            ("range-checked limbs", "decomposition bit", Rejected),
                            ("range-checked limbs", "limb", Rejected),
                        ]
                    ),
                ],
                &[(
                    &[
                        "canonical",
                        "utilities.reduction.require_base_words",
                        "utilities.reduction.witness_words"
                    ],
                    &[("range-checked limbs", "complement limb", Rejected),]
                ),]
            )
        );
    }

    /// Decomposes a base field element into canonical words, reads the words back as
    /// a base field element, and requires the element to be nonzero.
    struct BaseWordsCircuit {
        value: Value<pallas::Base>,
    }

    impl Circuit<pallas::Base> for BaseWordsCircuit {
        type Config = (ReductionConfig, Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                value: Value::unknown(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let input = meta.advice_column();
            meta.enable_equality(input);
            let words = meta.instance_column();
            meta.enable_equality(words);
            (ReductionConfig::configure(meta), input, words)
        }

        fn synthesize(
            &self,
            (config, input, words): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let value = layouter.assign_region(
                || "value",
                |mut region| region.assign_advice(|| "value", input, 0, || self.value),
            )?;
            let limbs = config.base_words(layouter.namespace(|| "words"), &value)?;
            let packed = config.base_from_words(layouter.namespace(|| "packed"), &limbs)?;
            layouter.assign_region(
                || "round trip",
                |mut region| region.constrain_equal(value.cell(), packed.cell()),
            )?;
            config.require_nonzero(layouter.namespace(|| "nonzero"), &value)?;
            for (row, limb) in limbs.iter().enumerate() {
                layouter.constrain_instance(limb.cell(), words, row)?;
            }
            Ok(())
        }
    }

    #[test]
    fn decomposes_base_values_into_canonical_words() {
        for value in [
            pallas::Base::ONE,
            pallas::Base::from_u128(1 << WORD_BITS),
            -pallas::Base::ONE,
            pallas::Base::from_uniform_bytes(&[7; 2 * FIELD_BYTES]),
        ] {
            let circuit = BaseWordsCircuit {
                value: Value::known(value),
            };
            let mut expected = limbs(value).to_vec();
            MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
                .unwrap()
                .assert_satisfied();

            expected[0] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .verify()
                .is_err());
        }

        // Zero has canonical words, and only the nonzero gate rejects it.
        let circuit = BaseWordsCircuit {
            value: Value::known(pallas::Base::ZERO),
        };
        let failures = MockProver::run(ROW_LOG, &circuit, vec![vec![pallas::Base::ZERO; 4]])
            .unwrap()
            .verify()
            .unwrap_err();
        assert!(failures
            .iter()
            .all(|failure| failure.to_string().contains("nonzero recovery field value")));
    }
}
