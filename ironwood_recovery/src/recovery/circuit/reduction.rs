//! Modular reduction and limb encoding for recovery field elements.

use alloc::vec::Vec;
use num_bigint::BigUint;

use ff::{Field, PrimeField};
use halo2_gadgets::utilities::decompose_running_sum::RunningSumConfig;
use halo2_proofs::{
    circuit::{Layouter, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed, Selector},
    poly::Rotation,
};

use super::{
    hash::DIGEST_WORDS,
    witness::{self, Witness},
    Cell, Fp, FIELD_BYTES, WORD_BYTES,
};

const SCALAR_WORDS: usize = FIELD_BYTES / WORD_BYTES;
const QUOTIENT_WORDS: usize = DIGEST_WORDS - SCALAR_WORDS + 1;
const WORD_BITS: usize = u64::BITS as usize;
// At most four products of u64 values feed each row of the multiplication.
const CARRY_BITS: usize = WORD_BITS + 3;

fn radix() -> Fp {
    Fp::from_u128(1 << WORD_BITS)
}

#[derive(Clone)]
pub(super) struct ReductionConfig {
    terms: [Column<Advice>; SCALAR_WORDS],
    coefficients: [Column<Fixed>; SCALAR_WORDS],
    addend: Column<Advice>,
    target: Column<Advice>,
    carry: Column<Advice>,
    range: RunningSumConfig<Fp, 1>,
    carry_range: RunningSumConfig<Fp, 1>,
    step: Selector,
    bit: Selector,
    pack: Selector,
    sum: Selector,
    nonzero: Selector,
    choose: Selector,
}

type LinearTerm<'a> = (u64, &'a Cell);

struct Row<'a> {
    terms: [Option<LinearTerm<'a>>; SCALAR_WORDS],
    addend: Option<&'a Cell>,
    target: &'a Cell,
}

impl ReductionConfig {
    pub(super) fn configure(meta: &mut ConstraintSystem<Fp>) -> Self {
        let terms = core::array::from_fn(|_| meta.advice_column());
        let coefficients = core::array::from_fn(|_| meta.fixed_column());
        let [addend, target, carry] = core::array::from_fn(|_| meta.advice_column());
        for column in terms.into_iter().chain([addend, target, carry]) {
            meta.enable_equality(column);
        }
        let range_step = meta.selector();
        let range_column = meta.advice_column();
        let range = RunningSumConfig::configure(meta, range_step, range_column);
        // Use the existing carry column so limb and carry checks can overlap.
        let carry_range_step = meta.selector();
        let carry_range = RunningSumConfig::configure(meta, carry_range_step, carry);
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
        meta.create_gate("bind decomposition bit", |meta| {
            let q = meta.query_selector(bit);
            let before = meta.query_advice(terms[0], Rotation::cur());
            let after = meta.query_advice(terms[1], Rotation::cur());
            let value = meta.query_advice(target, Rotation::cur());
            [q * (before - after * Fp::from(2) - value)]
        });
        let pack = meta.selector();
        meta.create_gate("bind base field encoding", |meta| {
            let q = meta.query_selector(pack);
            let mut value = meta.query_advice(target, Rotation::cur());
            let mut weight = Fp::ONE;
            for col in terms {
                value = value - meta.query_advice(col, Rotation::cur()) * weight;
                weight *= radix();
            }
            [q * value]
        });
        let sum = meta.selector();
        meta.create_gate("add two base field values", |meta| {
            let q = meta.query_selector(sum);
            let a = meta.query_advice(terms[0], Rotation::cur());
            let b = meta.query_advice(terms[1], Rotation::cur());
            let result = meta.query_advice(target, Rotation::cur());
            [q * (a + b - result)]
        });
        let nonzero = meta.selector();
        meta.create_gate("nonzero recovery field value", |meta| {
            let q = meta.query_selector(nonzero);
            let a = meta.query_advice(terms[0], Rotation::cur());
            let inv = meta.query_advice(terms[1], Rotation::cur());
            [q * (a * inv - Expression::Constant(Fp::ONE))]
        });
        let choose = meta.selector();
        meta.create_gate("choose between two values with a private bit", |meta| {
            let q = meta.query_selector(choose);
            let bit = meta.query_advice(addend, Rotation::cur());
            let clear = meta.query_advice(terms[0], Rotation::cur());
            let set = meta.query_advice(terms[1], Rotation::cur());
            let chosen = meta.query_advice(target, Rotation::cur());
            [
                q.clone() * bit.clone() * (bit.clone() - Expression::Constant(Fp::ONE)),
                q * (clear.clone() + bit * (set - clear) - chosen),
            ]
        });
        Self {
            terms,
            coefficients,
            addend,
            target,
            carry,
            range,
            carry_range,
            step,
            bit,
            pack,
            sum,
            nonzero,
            choose,
        }
    }

    pub(super) fn reduce<P: PrimeField>(
        &self,
        mut layouter: impl Layouter<Fp>,
        digest: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        assert_eq!(digest.len(), DIGEST_WORDS);
        let modulus =
            BigUint::parse_bytes(P::MODULUS.trim_start_matches("0x").as_bytes(), 16).unwrap();
        let max = &modulus - 1u8;
        let number = digest
            .iter()
            .rev()
            .fold(Value::known(BigUint::ZERO), |acc, word| {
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
            .map(|remainder| words::<SCALAR_WORDS>(&(&max - remainder)));
        let remainder = remainder.as_ref().map(words::<SCALAR_WORDS>);
        let q = self.witness_words(&mut layouter, "quotient limb", quotient)?;
        let r = self.witness_words(&mut layouter, "remainder limb", remainder)?;
        let c = self.witness_words(&mut layouter, "complement limb", complement)?;

        // Digest = q * pallas_scalar_modulus + r, by radix-2^64 long multiplication.
        let modulus_words = words::<SCALAR_WORDS>(&modulus);
        let rows = digest
            .iter()
            .enumerate()
            .map(|(i, target)| Row {
                terms: core::array::from_fn(|j| {
                    i.checked_sub(j)
                        .and_then(|k| q.get(k))
                        .map(|word| (modulus_words[j], word))
                }),
                addend: r.get(i),
                target,
            })
            .collect::<Vec<_>>();
        self.enforce_rows(layouter.namespace(|| "quotient and remainder"), &rows)?;

        // The nonnegative complement witnesses r <= pallas_scalar_modulus - 1.
        let max_words = layouter.assign_region(
            || "maximum scalar limbs",
            |mut region| {
                words::<SCALAR_WORDS>(&max)
                    .into_iter()
                    .enumerate()
                    .map(|(i, word)| {
                        region.assign_advice_from_constant(
                            || "modulus minus one limb",
                            self.target,
                            i,
                            Fp::from(word),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let rows = max_words
            .iter()
            .enumerate()
            .map(|(i, target)| {
                let mut terms = [None; SCALAR_WORDS];
                terms[0] = Some((1, &r[i]));
                Row {
                    terms,
                    addend: Some(&c[i]),
                    target,
                }
            })
            .collect::<Vec<_>>();
        self.enforce_rows(layouter.namespace(|| "canonical scalar"), &rows)?;
        Ok(r)
    }

    /// Interpret canonical limbs as their base field value.
    pub(super) fn base_from_words(
        &self,
        mut layouter: impl Layouter<Fp>,
        limbs: &[Cell],
    ) -> Result<Cell, Error> {
        assert_eq!(limbs.len(), SCALAR_WORDS);
        layouter.assign_region(
            || "pack canonical limbs into Fp",
            |mut region| {
                self.pack.enable(&mut region, 0)?;
                let mut weight = Fp::ONE;
                let mut value = Value::known(Fp::ZERO);
                for (limb, column) in limbs.iter().zip(self.terms) {
                    limb.copy_advice(|| "limb", &mut region, column, 0)?;
                    value = value + limb.value().map(|limb| *limb * weight);
                    weight *= radix();
                }
                region.witness(|| "field element", self.target, 0, || value)
            },
        )
    }

    pub(super) fn add_base(
        &self,
        mut layouter: impl Layouter<Fp>,
        a: &Cell,
        b: &Cell,
    ) -> Result<Cell, Error> {
        layouter.assign_region(
            || "field addition",
            |mut region| {
                self.sum.enable(&mut region, 0)?;
                a.copy_advice(|| "left", &mut region, self.terms[0], 0)?;
                b.copy_advice(|| "right", &mut region, self.terms[1], 0)?;
                region.witness(
                    || "sum",
                    self.target,
                    0,
                    || a.value().copied() + b.value().copied(),
                )
            },
        )
    }

    pub(super) fn require_nonzero(
        &self,
        mut layouter: impl Layouter<Fp>,
        value: &Cell,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "nonzero value",
            |mut region| {
                self.nonzero.enable(&mut region, 0)?;
                value.copy_advice(|| "original", &mut region, self.terms[0], 0)?;
                region.witness(
                    || "inverse",
                    self.terms[1],
                    0,
                    || value.value().map(|v| v.invert().unwrap_or(Fp::ZERO)),
                )?;
                Ok(())
            },
        )
    }

    /// For each pair, select `set` when the private bit is set and `clear`
    /// otherwise. Every row constrains the bit to be boolean, and selections
    /// that share the bit make the same choice.
    pub(super) fn choose_words(
        &self,
        mut layouter: impl Layouter<Fp>,
        bit: &Cell,
        clear: &[Cell],
        set: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        assert_eq!(clear.len(), set.len());
        layouter.assign_region(
            || "choice by a private bit",
            |mut region| {
                clear
                    .iter()
                    .zip(set)
                    .enumerate()
                    .map(|(row, (clear, set))| {
                        self.choose.enable(&mut region, row)?;
                        bit.copy_advice(|| "bit", &mut region, self.addend, row)?;
                        clear.copy_advice(|| "clear", &mut region, self.terms[0], row)?;
                        set.copy_advice(|| "set", &mut region, self.terms[1], row)?;
                        let value = clear
                            .value()
                            .copied()
                            .zip(set.value().copied())
                            .zip(bit.value().copied())
                            .map(|((clear, set), bit)| clear + bit * (set - clear));
                        region.witness(|| "chosen", self.target, row, || value)
                    })
                    .collect()
            },
        )
    }

    /// Constrain the four 64-bit words of a base-field cell's canonical encoding.
    pub(super) fn base_words(
        &self,
        mut layouter: impl Layouter<Fp>,
        value: &Cell,
    ) -> Result<Vec<Cell>, Error> {
        let limbs = self.witness_words(
            &mut layouter,
            "canonical limb",
            value.value().map(|value| {
                let bytes = value.to_repr();
                core::array::from_fn::<_, SCALAR_WORDS, _>(|i| {
                    u64::from_le_bytes(
                        bytes[i * WORD_BYTES..(i + 1) * WORD_BYTES]
                            .try_into()
                            .unwrap(),
                    )
                })
            }),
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
        self.require_base_words(layouter, &limbs)?;
        Ok(limbs)
    }

    /// Check that the assigned 256-bit integer is below the base modulus.
    pub(super) fn require_base_words(
        &self,
        mut layouter: impl Layouter<Fp>,
        limbs: &[Cell],
    ) -> Result<(), Error> {
        assert_eq!(limbs.len(), SCALAR_WORDS);
        let zero = layouter.assign_region(
            || "zero high limbs",
            |mut region| region.assign_advice_from_constant(|| "zero", self.target, 0, Fp::ZERO),
        )?;
        let mut digest = limbs.to_vec();
        digest.resize(DIGEST_WORDS, zero);
        let canonical =
            self.reduce::<Fp>(layouter.namespace(|| "canonical base words"), &digest)?;
        layouter.assign_region(
            || "require reduced encoding",
            |mut region| {
                for (original, reduced) in limbs.iter().zip(&canonical) {
                    region.constrain_equal(original.cell(), reduced.cell())?;
                }
                Ok(())
            },
        )
    }

    /// Expose a little-endian, binary decomposition of the canonical limbs.
    pub(super) fn limb_bits(
        &self,
        mut layouter: impl Layouter<Fp>,
        limbs: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        layouter.assign_region(
            || "bits of canonical limbs",
            |mut region| {
                let mut bits = Vec::with_capacity(limbs.len() * WORD_BITS);
                for (limb_index, limb) in limbs.iter().enumerate() {
                    let offset = limb_index * (WORD_BITS + 1);
                    let sums = self.range.copy_decompose(
                        &mut region,
                        offset,
                        limb.clone(),
                        true,
                        WORD_BITS,
                        WORD_BITS,
                    )?;
                    for (bit_index, pair) in sums.windows(2).enumerate() {
                        let row = offset + bit_index;
                        self.bit.enable(&mut region, row)?;
                        pair[0].copy_advice(|| "sum", &mut region, self.terms[0], row)?;
                        pair[1].copy_advice(|| "next sum", &mut region, self.terms[1], row)?;
                        bits.push(region.witness(
                            || "decomposition bit",
                            self.target,
                            row,
                            || pair[0].value().copied() - pair[1].value().map(|v| v.double()),
                        )?);
                    }
                }
                Ok(bits)
            },
        )
    }

    /// Witness 64-bit limbs with their range checks. `site` names them for a
    /// test that replaces one.
    pub(super) fn witness_words<const N: usize>(
        &self,
        layouter: &mut impl Layouter<Fp>,
        site: &'static str,
        words: Value<[u64; N]>,
    ) -> Result<Vec<Cell>, Error> {
        let words = witness::limbs(site, words);
        layouter.assign_region(
            || "range-checked scalar reduction limbs",
            |mut region| {
                (0..N)
                    .map(|index| {
                        let sum = self.range.witness_decompose(
                            &mut region,
                            index * (WORD_BITS + 1),
                            words.map(|words| Fp::from(words[index])),
                            true,
                            WORD_BITS,
                            WORD_BITS,
                        )?;
                        Ok(sum[0].clone())
                    })
                    .collect()
            },
        )
    }

    fn enforce_rows(&self, mut layouter: impl Layouter<Fp>, rows: &[Row<'_>]) -> Result<(), Error> {
        let inverse = radix().invert().unwrap();
        let carries = layouter.assign_region(
            || "integer equality",
            |mut region| {
                let mut carry = region.assign_advice_from_constant(
                    || "initial carry",
                    self.carry,
                    0,
                    Fp::ZERO,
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
                                let coefficient = Fp::from(*coefficient);
                                word.copy_advice(|| "multiplicand", &mut region, self.terms[j], i)?;
                                total = total + word.value().copied() * Value::known(coefficient);
                                coefficient
                            }
                            None => Fp::ZERO,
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
                                Fp::ZERO,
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
                            Fp::ZERO,
                        )?;
                    }
                    let next = total.map(|total| total * inverse);
                    carry = region.witness(|| "limb carry", self.carry, i + 1, || next)?;
                    carries.push(carry.clone());
                }
                region.constrain_constant(carry.cell(), Fp::ZERO)?;
                Ok(carries)
            },
        )?;

        // Each equation has magnitude below 2^(64+67), so equality in Fp
        // implies integer equality. This check includes the multiplication carry.
        layouter.assign_region(
            || "range-checked carries",
            |mut region| {
                for (i, cell) in carries.iter().enumerate() {
                    self.carry_range.copy_decompose(
                        &mut region,
                        i * (CARRY_BITS + 1),
                        cell.clone(),
                        true,
                        CARRY_BITS,
                        CARRY_BITS,
                    )?;
                }
                Ok(())
            },
        )
    }
}

fn words<const N: usize>(integer: &BigUint) -> [u64; N] {
    let digits = integer.to_u64_digits();
    assert!(digits.len() <= N);
    core::array::from_fn(|index| digits.get(index).copied().unwrap_or(0))
}
