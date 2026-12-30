//! Sinsemilla and scalar multiplication without a discrete-log hardness assumption.

use super::{
    add_incomplete, mul, witness_point, CircuitVersion, CompleteAddChip, CompleteAddConfig,
    EccPoint, NonIdentityEccPoint,
};
use crate::utilities::{
    lookup_range_check::{LookupRangeCheck, PallasLookupRangeCheckConfig},
    reduction::CheckedBit,
    rigidity::{self, Witness},
    Gadget,
};
use ff::{Field, PrimeField};
use group::{Curve, CurveAffine as _, Group};
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, Region, Value},
    plonk::{
        Advice, Assigned, Column, ConstraintSystem, Error, Expression, Fixed, Selector,
        TableColumn, VirtualCells,
    },
    poly::Rotation,
};
use pasta_curves::{arithmetic::CurveAffine as _, pallas};
use sinsemilla::{C, K, SINSEMILLA_S};

// Complete addition reads the coordinates of two points and three identity indicators.
const COORDINATES: usize = 4;
const IDENTITY_INDICATORS: usize = 3;
/// The number of scalar bits selecting each fixed-base multiple.
const FIXED_WINDOW_BITS: usize = 4;
const FIXED_WINDOW_VALUES: usize = 1 << FIXED_WINDOW_BITS;
const FULL_WIDTH_WINDOWS: usize = (pallas::Scalar::NUM_BITS as usize).div_ceil(FIXED_WINDOW_BITS);

/// Configuration for Sinsemilla, scalar multiplication and complete point addition.
#[derive(Clone, Debug)]
pub struct CompleteCurveConfig {
    add: CompleteAddConfig,
    add_incomplete: add_incomplete::Config,
    nonidentity_point: witness_point::Config,
    mul: mul::Config,
    generator_table: [TableColumn; 4],
    pack_columns: [Column<Advice>; K],
    pack: Selector,
    lookup: Selector,
    sinsemilla_step: Selector,
    sinsemilla_end: Selector,
    difference_product: Column<Advice>,
    difference_product_inverse: Column<Advice>,
    select_variable: Selector,
    bit: Column<Advice>,
    point: [Column<Advice>; 2],
    window_bits: [Column<Advice>; FIXED_WINDOW_BITS],
    fixed_window: [[Column<Fixed>; 2]; FIXED_WINDOW_VALUES],
    select_fixed_window: Selector,
}

impl CompleteCurveConfig {
    /// Configures the chip over one advice column per bit of a Sinsemilla symbol, which
    /// the caller equality-enables. Complete addition uses the first seven.
    pub fn configure(
        meta: &mut ConstraintSystem<pallas::Base>,
        advices: [Column<Advice>; K],
    ) -> Self {
        let add = CompleteAddChip::configure(meta, std::array::from_fn(|i| advices[i]));
        let add_incomplete =
            add_incomplete::Config::configure(meta, advices[0], advices[1], advices[2], advices[3]);
        let nonidentity_point = witness_point::Config::configure(meta, advices[0], advices[1]);
        let generator_table = std::array::from_fn(|_| meta.lookup_table_column());
        let range_check =
            PallasLookupRangeCheckConfig::configure(meta, advices[6], generator_table[1]);
        let mul = mul::Config::configure(meta, add.add, range_check, advices);
        let bit = advices[0];
        let point = [advices[1], advices[2]];
        let window_bits = std::array::from_fn(|i| advices[5 + i]);
        let fixed_window = std::array::from_fn(|_| std::array::from_fn(|_| meta.fixed_column()));
        let select_fixed_window = meta.selector();
        meta.create_gate("select a fixed-base window", |meta| {
            let q = meta.query_selector(select_fixed_window);
            let mut monomials = Vec::with_capacity(FIXED_WINDOW_VALUES);
            monomials.push(Expression::Constant(pallas::Base::ONE));
            for (i, column) in window_bits.into_iter().enumerate() {
                let bit = meta.query_advice(column, Rotation::cur());
                for mask in 0..1 << i {
                    monomials.push(monomials[mask].clone() * bit.clone());
                }
            }
            point
                .into_iter()
                .enumerate()
                .map(|(coordinate, column)| {
                    let selected = meta.query_advice(column, Rotation::cur());
                    let difference = fixed_window.iter().zip(&monomials).fold(
                        selected,
                        |difference, (columns, monomial)| {
                            difference - meta.query_fixed(columns[coordinate]) * monomial.clone()
                        },
                    );
                    q.clone() * difference
                })
                .collect::<Vec<_>>()
        });
        let pack = meta.selector();
        let lookup = meta.complex_selector();
        meta.create_gate("pack Sinsemilla symbol", |meta| {
            let q = meta.query_selector(pack);
            let word = meta.query_advice(advices[0], Rotation::next());
            let sum = advices
                .into_iter()
                .enumerate()
                .fold(word, |acc, (bit, col)| {
                    acc - meta.query_advice(col, Rotation::cur()) * pallas::Base::from(1 << bit)
                });
            [q * sum]
        });
        meta.lookup_with_key(|meta| {
            let q = meta.query_selector(lookup);
            let [tag, index, x, y] = generator_table;
            let [word, x_p, y_p] = [bit, point[0], point[1]]
                .map(|c| q.clone() * meta.query_advice(c, Rotation::cur()));
            vec![
                (q, tag, true),
                (word, index, true),
                (x_p, x, false),
                (y_p, y, false),
            ]
        });
        let sinsemilla_step = meta.selector();
        let sinsemilla_end = meta.selector();
        let difference_product = advices[5];
        let difference_product_inverse = advices[6];
        meta.create_gate("Sinsemilla addend differences", |meta| {
            let q = meta.query_selector(sinsemilla_step);
            let difference = |meta: &mut VirtualCells<'_, pallas::Base>, rotation| {
                meta.query_advice(add_incomplete.x_p, rotation)
                    - meta.query_advice(add_incomplete.x_qr, rotation)
            };
            let product = meta.query_advice(difference_product, Rotation::cur());
            let next_product = meta.query_advice(difference_product, Rotation(2));
            [q * (next_product
                - product * difference(meta, Rotation::cur()) * difference(meta, Rotation::next()))]
        });
        meta.create_gate("Sinsemilla differences are nonzero", |meta| {
            let q = meta.query_selector(sinsemilla_end);
            let product = meta.query_advice(difference_product, Rotation::cur());
            let inverse = meta.query_advice(difference_product_inverse, Rotation::cur());
            [q * (product * inverse - Expression::Constant(pallas::Base::ONE))]
        });
        let select_variable = meta.selector();
        meta.create_gate("select variable point or identity", |meta| {
            let q = meta.query_selector(select_variable);
            let bit = meta.query_advice(bit, Rotation::cur());
            point
                .into_iter()
                .zip([advices[3], advices[4]])
                .map(|(result, base)| {
                    q.clone()
                        * (meta.query_advice(result, Rotation::cur())
                            - bit.clone() * meta.query_advice(base, Rotation::cur()))
                })
                .collect::<Vec<_>>()
        });
        Self {
            add,
            add_incomplete,
            nonidentity_point,
            mul,
            generator_table,
            pack_columns: advices,
            pack,
            lookup,
            sinsemilla_step,
            sinsemilla_end,
            difference_product,
            difference_product_inverse,
            select_variable,
            bit,
            point,
            window_bits,
            fixed_window,
            select_fixed_window,
        }
    }

    /// The coordinate and identity-indicator columns of complete addition.
    pub fn addition_columns(
        &self,
    ) -> (
        [Column<Advice>; COORDINATES],
        [Column<Advice>; IDENTITY_INDICATORS],
    ) {
        (
            std::array::from_fn(|coordinate| self.pack_columns[coordinate]),
            std::array::from_fn(|indicator| self.pack_columns[COORDINATES + indicator]),
        )
    }

    /// Load the table of Sinsemilla generators.
    pub fn load(&self, layouter: &mut impl Layouter<pallas::Base>) -> Result<(), Error> {
        layouter.assign_table(
            || "Sinsemilla generators",
            |mut table| {
                let mut assign = |row, values: [pallas::Base; 4]| -> Result<(), Error> {
                    for (column, value) in self.generator_table.into_iter().zip(values) {
                        table.assign_cell(
                            || "generator table entry",
                            column,
                            row,
                            || Value::known(value),
                        )?;
                    }
                    Ok(())
                };
                assign(0, [pallas::Base::zero(); 4])?;
                for (index, (x, y)) in SINSEMILLA_S.iter().enumerate() {
                    assign(
                        index + 1,
                        [
                            pallas::Base::one(),
                            pallas::Base::from(index as u64),
                            *x,
                            *y,
                        ],
                    )?;
                }
                Ok(())
            },
        )
    }

    /// Hash checked message bits from the initial point `q` of a Sinsemilla domain.
    ///
    /// Returns [`Error::Synthesis`] for messages longer than `K * C` bits.
    ///
    /// Both additions in each step require distinct x-coordinates. The chip
    /// proves this by checking that their differences have a nonzero product.
    /// The domain point and looked-up generators are nonidentity. Adding two
    /// such points with distinct x-coordinates also produces a nonidentity point.
    ///
    /// An exceptional input has no satisfying witness. A caller constructing
    /// several outputs can precompute each commitment to detect exceptional
    /// outputs before attempting a proof.
    pub fn sinsemilla_hash(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        q: pallas::Affine,
        message: &[CheckedBit],
    ) -> Result<EccPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("ecc.complete_curve.sinsemilla_hash"));
        if message.len() > K * C {
            return Err(Error::Synthesis);
        }
        if message.is_empty() {
            return self
                .chip()
                .witness_point_from_constant(layouter.namespace(|| "Sinsemilla Q"), q);
        }
        let initial = layouter.assign_region(
            || "Sinsemilla Q",
            |mut region| {
                self.nonidentity_point
                    .constant_point_non_id(q, 0, &mut region)
            },
        )?;
        let mut generators = Vec::with_capacity(message.len().div_ceil(K));
        for bits in message.chunks(K) {
            generators.push(layouter.assign_region(
                || "Sinsemilla symbol",
                |mut region| {
                    self.pack.enable(&mut region, 0)?;
                    let mut value = Value::known(pallas::Base::zero());
                    for (i, column) in self.pack_columns.iter().copied().enumerate() {
                        if let Some(bit) = bits.get(i) {
                            bit.copy_advice(|| "message bit", &mut region, column, 0)?;
                            value =
                                value + bit.value().map(|bit| *bit * pallas::Base::from(1 << i));
                        } else {
                            region.assign_advice_from_constant(
                                || "padding bit",
                                column,
                                0,
                                pallas::Base::zero(),
                            )?;
                        }
                    }
                    let index = region.witness(|| "symbol", self.bit, 1, || value)?;
                    let generator = rigidity::point(
                        "Sinsemilla generator",
                        index.value().map(|value| {
                            let repr = value.to_repr();
                            let index =
                                usize::from(u16::from_le_bytes(repr[..2].try_into().unwrap()));
                            let (x, y) =
                                SINSEMILLA_S.get(index).copied().unwrap_or(SINSEMILLA_S[0]);
                            pallas::Affine::from_xy(x, y).unwrap()
                        }),
                    );
                    let coordinates = generator.map(|point| {
                        let xy = point.coordinates().unwrap();
                        (Assigned::from(*xy.x()), Assigned::from(*xy.y()))
                    });
                    // The lookup binds both coordinates to the symbol, so the
                    // generator needs no separate on-curve witness row.
                    self.lookup.enable(&mut region, 1)?;
                    let x = region.assign_advice(
                        || "generator x",
                        self.point[0],
                        1,
                        || coordinates.as_ref().map(|(x, _)| *x),
                    )?;
                    let y = region.assign_advice(
                        || "generator y",
                        self.point[1],
                        1,
                        || coordinates.as_ref().map(|(_, y)| *y),
                    )?;
                    Ok(NonIdentityEccPoint::from_coordinates_unchecked(x, y))
                },
            )?);
        }
        layouter.assign_region(
            || "Sinsemilla additions",
            |mut region| {
                let mut acc = initial.clone();
                let mut product = Value::known(Assigned::from(pallas::Base::ONE));
                region.assign_advice_from_constant(
                    || "initial product",
                    self.difference_product,
                    0,
                    pallas::Base::ONE,
                )?;
                for (index, generator) in generators.iter().enumerate() {
                    let row = 2 * index;
                    self.sinsemilla_step.enable(&mut region, row)?;
                    let sum =
                        self.add_incomplete
                            .assign_region(generator, &acc, row, &mut region)?;
                    let next =
                        self.add_incomplete
                            .assign_region(&acc, &sum, row + 1, &mut region)?;
                    product = product
                        * (generator.x.value_field() - acc.x.value_field())
                        * (acc.x.value_field() - sum.x.value_field());
                    region.assign_advice(
                        || "product of x-coordinate differences",
                        self.difference_product,
                        row + 2,
                        || product,
                    )?;
                    acc = next;
                }
                let end = 2 * generators.len();
                self.sinsemilla_end.enable(&mut region, end)?;
                region.assign_advice(
                    || "inverse of the product",
                    self.difference_product_inverse,
                    end,
                    || product.map(|product| product.invert()),
                )?;
                Ok(acc.into())
            },
        )
    }

    /// Blind a Sinsemilla hash with `[randomness] r`, by an incomplete addition
    /// of two nonidentity points with distinct x-coordinates.
    ///
    /// This is narrower than [SinsemillaCommit], which adds by the group law.
    /// A commitment has no satisfying witness when the hash equals
    /// `[randomness] r` or its negative, or when `[randomness] r` is the
    /// identity. The [IronwoodJoinSplit statement] excludes the first two, by
    /// requiring distinct x-coordinates. The incomplete addition cannot take the
    /// identity, so the chip excludes the third as well. The commitment is never
    /// the identity.
    ///
    /// The checks reuse the gates of [`Self::sinsemilla_hash`], so they add no
    /// gate to the constraint system. The identity is the only point whose
    /// x-coordinate is zero, so a nonzero x-coordinate shows that a point is not
    /// the identity. The product of four differences is nonzero:
    ///
    /// | Row | `x_p`     | `x_qr`    | Shows                         |
    /// |-----|-----------|-----------|-------------------------------|
    /// | 0   | `hash.x`  | `blind.x` | the operands differ in x      |
    /// | 1   | 0         | `sum.x`   | the sum is not the identity   |
    /// | 2   | `hash.x`  | 0         | the hash is not the identity  |
    /// | 3   | `blind.x` | 0         | the blind is not the identity |
    ///
    /// [SinsemillaCommit]: https://zips.z.cash/protocol/protocol.pdf#concretesinsemillacommit
    /// [IronwoodJoinSplit statement]: https://zcash.github.io/pqzcash/interim-pq-protocol/shielded/ironwood-joinsplit.html#elliptic-curve-operations
    pub fn blind(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        hash: &EccPoint,
        r: pallas::Affine,
        randomness: &[CheckedBit],
    ) -> Result<EccPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("ecc.complete_curve.blind"));
        let blind = self.multiply(layouter.namespace(|| "Sinsemilla blinding"), r, randomness)?;
        layouter.assign_region(
            || "blind Sinsemilla commitment",
            |mut region| {
                // Both points are on the curve or the identity, as `sinsemilla_hash`
                // and `multiply` made them. The rows below show that neither is
                // the identity.
                let hash =
                    NonIdentityEccPoint::from_coordinates_unchecked(hash.x.clone(), hash.y.clone());
                let blind = NonIdentityEccPoint::from_coordinates_unchecked(
                    blind.x.clone(),
                    blind.y.clone(),
                );
                let zero = Value::known(Assigned::from(pallas::Base::ZERO));
                self.blinding_checks(&mut region)?;

                let sum = self
                    .add_incomplete
                    .assign_region(&hash, &blind, 0, &mut region)?;
                let mut product =
                    (hash.x.value_field() - blind.x.value_field()) * (zero - sum.x.value_field());
                region.assign_advice(
                    || "product of x-coordinate differences",
                    self.difference_product,
                    2,
                    || product,
                )?;

                for (row, operand) in [(2, &hash), (3, &blind)] {
                    operand.x.copy_advice(
                        || "operand x",
                        &mut region,
                        self.add_incomplete.x_p,
                        row,
                    )?;
                    product = product * operand.x.value_field();
                }
                region.assign_advice(
                    || "product of x-coordinate differences",
                    self.difference_product,
                    4,
                    || product,
                )?;
                region.assign_advice(
                    || "inverse of the product",
                    self.difference_product_inverse,
                    4,
                    || product.map(|product| product.invert()),
                )?;
                Ok(sum.into())
            },
        )
    }

    /// Assign the constants that the checks of [`Self::blind`] read, and enable
    /// those checks, in the region of the blinding addition.
    ///
    /// The initial product is one. The identity's x-coordinate of zero stands
    /// opposite the sum in row 1 and opposite each operand in rows 2 and 3.
    fn blinding_checks(&self, region: &mut Region<'_, pallas::Base>) -> Result<(), Error> {
        region.assign_advice_from_constant(
            || "initial product",
            self.difference_product,
            0,
            pallas::Base::ONE,
        )?;
        for (column, row) in [
            (self.add_incomplete.x_p, 1),
            (self.add_incomplete.x_qr, 2),
            (self.add_incomplete.x_qr, 3),
        ] {
            region.assign_advice_from_constant(|| "identity x", column, row, pallas::Base::ZERO)?;
        }
        self.sinsemilla_step.enable(region, 0)?;
        self.sinsemilla_step.enable(region, 2)?;
        self.sinsemilla_end.enable(region, 4)
    }

    /// Commit to the message bits in the Sinsemilla domain with initial point `q` and
    /// blinding base `r`.
    pub fn sinsemilla_commit(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        q: pallas::Affine,
        r: pallas::Affine,
        message: &[CheckedBit],
        randomness: &[CheckedBit],
    ) -> Result<EccPoint, Error> {
        let mut layouter =
            layouter.namespace(|| Gadget::new("ecc.complete_curve.sinsemilla_commit"));
        let hash = self.sinsemilla_hash(layouter.namespace(|| "Sinsemilla hash"), q, message)?;
        self.blind(layouter, &hash, r, randomness)
    }

    fn chip(&self) -> CompleteAddChip {
        CompleteAddChip::construct(self.add.clone())
    }

    /// Witness a point, which may be the identity.
    pub fn point(
        &self,
        layouter: impl Layouter<pallas::Base>,
        value: Value<pallas::Affine>,
    ) -> Result<EccPoint, Error> {
        self.chip().witness_point(layouter, value)
    }

    /// Witness a nonidentity Pallas point.
    pub fn nonidentity_point(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: Value<pallas::Affine>,
    ) -> Result<NonIdentityEccPoint, Error> {
        layouter.assign_region(
            || "witness nonidentity point",
            |mut region| self.nonidentity_point.point_non_id(value, 0, &mut region),
        )
    }

    /// Multiply a nonidentity base by the canonical integer represented by
    /// a Pallas base-field cell, using the anchored Orchard scalar-mul gadget.
    pub fn multiply_variable_base_field(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        base: &NonIdentityEccPoint,
        scalar: &AssignedCell<pallas::Base, pallas::Base>,
    ) -> Result<EccPoint, Error> {
        self.mul
            .assign(
                layouter.namespace(|| Gadget::named("ecc.mul", "variable-base scalar mul")),
                scalar.clone(),
                base,
                CircuitVersion::AnchoredBase,
            )
            .map(|(point, _)| point)
    }

    /// Add two points with complete addition.
    pub fn add(
        &self,
        layouter: impl Layouter<pallas::Base>,
        a: &EccPoint,
        b: &EccPoint,
    ) -> Result<EccPoint, Error> {
        self.chip().add(layouter, a, b)
    }

    fn identity(&self, layouter: impl Layouter<pallas::Base>) -> Result<EccPoint, Error> {
        self.chip()
            .witness_point_from_constant(layouter, pallas::Affine::identity())
    }

    /// Complete double-and-add using a checked little-endian binary scalar.
    pub fn multiply_variable(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        base: &EccPoint,
        bits: &[CheckedBit],
    ) -> Result<EccPoint, Error> {
        let mut layouter =
            layouter.namespace(|| Gadget::new("ecc.complete_curve.multiply_variable"));
        let mut acc = None;
        for bit in bits.iter().rev() {
            let selected = self.point(
                layouter.namespace(|| "select variable base"),
                rigidity::point(
                    "selected variable base",
                    bit.value().zip(base.point()).map(|(bit, base)| {
                        if *bit == pallas::Base::one() {
                            base
                        } else {
                            pallas::Affine::identity()
                        }
                    }),
                ),
            )?;
            layouter.assign_region(
                || "bind selected point",
                |mut region| {
                    self.select_variable.enable(&mut region, 0)?;
                    bit.copy_advice(|| "bit", &mut region, self.bit, 0)?;
                    for ((selected, out_col), (base, base_col)) in
                        [selected.x(), selected.y()].iter().zip(self.point).zip(
                            [base.x(), base.y()]
                                .iter()
                                .zip([self.pack_columns[3], self.pack_columns[4]]),
                        )
                    {
                        selected.copy_advice(|| "selected coordinate", &mut region, out_col, 0)?;
                        base.copy_advice(|| "base coordinate", &mut region, base_col, 0)?;
                    }
                    Ok(())
                },
            )?;
            acc = Some(match acc {
                Some(acc) => {
                    let doubled = self.add(layouter.namespace(|| "double"), &acc, &acc)?;
                    self.add(layouter.namespace(|| "add"), &doubled, &selected)?
                }
                None => selected,
            });
        }
        match acc {
            Some(acc) => Ok(acc),
            None => self.identity(layouter.namespace(|| "identity")),
        }
    }

    /// Multiply a fixed generator by checked little-endian scalar bits.
    ///
    /// With at most a full-width scalar's worth of windows, the lower windows
    /// add nonexceptional offset multiples. Complete addition in the last window
    /// accounts for the offset and allows an identity result.
    pub fn multiply(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        generator: pallas::Affine,
        bits: &[CheckedBit],
    ) -> Result<EccPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("ecc.complete_curve.multiply"));
        if generator == pallas::Affine::identity() {
            return self.identity(layouter);
        }
        let windows = bits.chunks(FIXED_WINDOW_BITS);
        let num_windows = windows.len();
        let use_offsets = num_windows <= FULL_WIDTH_WINDOWS;
        let mut acc: Option<EccPoint> = None;
        let mut power = pallas::Point::from(generator);
        let mut correction = pallas::Point::identity();
        for (index, window) in windows.enumerate() {
            let incomplete = use_offsets && index + 1 < num_windows;
            let mut multiples = [pallas::Point::identity(); FIXED_WINDOW_VALUES];
            if incomplete {
                multiples[0] = power.double();
                correction += multiples[0];
            } else {
                multiples[0] = -correction;
            }
            for digit in 1..FIXED_WINDOW_VALUES {
                multiples[digit] = multiples[digit - 1] + power;
            }
            let mut table = [pallas::Affine::identity(); FIXED_WINDOW_VALUES];
            pallas::Point::batch_normalize(&multiples, &mut table);
            // Interpolate each coordinate as a multilinear polynomial in the
            // checked window bits.
            let mut coefficients = table.map(|point| {
                let xy: Option<pasta_curves::arithmetic::Coordinates<pallas::Affine>> =
                    point.coordinates().into();
                xy.map_or([pallas::Base::ZERO; 2], |xy| [*xy.x(), *xy.y()])
            });
            for bit in 0..FIXED_WINDOW_BITS {
                for mask in 0..FIXED_WINDOW_VALUES {
                    if mask & (1 << bit) != 0 {
                        let lower = coefficients[mask ^ (1 << bit)];
                        for (coefficient, lower) in coefficients[mask].iter_mut().zip(lower) {
                            *coefficient -= lower;
                        }
                    }
                }
            }
            let digit =
                window
                    .iter()
                    .enumerate()
                    .fold(Value::known(0usize), |digit, (position, bit)| {
                        digit.zip(bit.value()).map(|(digit, bit)| {
                            digit + (usize::from(*bit == pallas::Base::ONE) << position)
                        })
                    });
            let selected = rigidity::point("selected fixed point", digit.map(|digit| table[digit]));
            let point = layouter.assign_region(
                || "select fixed-base window",
                |mut region| {
                    self.select_fixed_window.enable(&mut region, 0)?;
                    for (index, column) in self.window_bits.into_iter().enumerate() {
                        if let Some(bit) = window.get(index) {
                            bit.copy_advice(|| "scalar bit", &mut region, column, 0)?;
                        } else {
                            region.assign_advice_from_constant(
                                || "padding scalar bit",
                                column,
                                0,
                                pallas::Base::ZERO,
                            )?;
                        }
                    }
                    for (coordinates, columns) in coefficients.iter().zip(self.fixed_window) {
                        for (&coordinate, column) in coordinates.iter().zip(columns) {
                            region.assign_fixed(
                                || "fixed-base window coefficient",
                                column,
                                0,
                                || Value::known(coordinate),
                            )?;
                        }
                    }
                    let coordinates = selected.map(|point| {
                        Option::from(point.coordinates()).map_or(
                            (Assigned::Zero, Assigned::Zero),
                            |xy: pasta_curves::arithmetic::Coordinates<pallas::Affine>| {
                                ((*xy.x()).into(), (*xy.y()).into())
                            },
                        )
                    });
                    let x = region.assign_advice(
                        || "selected x",
                        self.point[0],
                        0,
                        || coordinates.as_ref().map(|(x, _)| *x),
                    )?;
                    let y = region.assign_advice(
                        || "selected y",
                        self.point[1],
                        0,
                        || coordinates.as_ref().map(|(_, y)| *y),
                    )?;
                    // The checked bits and fixed coordinates make this a valid
                    // point (or the identity) without an extra curve-check row.
                    Ok(EccPoint::from_coordinates_unchecked(x, y))
                },
            )?;
            acc = Some(match acc {
                Some(acc) if incomplete => {
                    // At lower window i, the accumulator's integer multiplier
                    // is at most 17 * (16^i - 1) / 15 < 2 * 16^i. The next
                    // multiplier is at least 2 * 16^i. Both are positive and
                    // their sum is less than 2^253 < the Pallas group order,
                    // since i <= 62. The operands are neither equal nor opposite.
                    let acc = NonIdentityEccPoint::from_coordinates_unchecked(acc.x, acc.y);
                    let point = NonIdentityEccPoint::from_coordinates_unchecked(point.x, point.y);
                    layouter
                        .assign_region(
                            || "incomplete fixed-base addition",
                            |mut region| {
                                self.add_incomplete
                                    .assign_region(&point, &acc, 0, &mut region)
                            },
                        )?
                        .into()
                }
                Some(acc) => self.add(
                    layouter.namespace(|| "complete scalar addition"),
                    &acc,
                    &point,
                )?,
                None => point,
            });
            for _ in 0..FIXED_WINDOW_BITS {
                power = power.double();
            }
        }
        match acc {
            Some(acc) => Ok(acc),
            None => self.identity(layouter.namespace(|| "identity")),
        }
    }
}

#[cfg(test)]
mod tests {
    use ff::{Field, FromUniformBytes, PrimeFieldBits};
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::MockProver,
        plonk::{Circuit, Instance},
    };
    use sinsemilla::{CommitDomain, HashDomain};

    use super::*;
    use crate::utilities::reduction::ReductionConfig;

    const ROW_LOG: u32 = 12;
    /// A message that ends in a partial Sinsemilla symbol.
    const MESSAGE_BITS: usize = 2 * K + K / 2;
    const SCALAR_BITS: usize = 255;
    const WORD_BITS: usize = u64::BITS as usize;
    /// Four 64-bit words hold a full-width Pallas scalar.
    const SCALAR_WORDS: usize = SCALAR_BITS.div_ceil(WORD_BITS);
    const DOMAIN: &str = "halo2:test-CompleteCurve";

    fn bits<F: PrimeFieldBits>(value: F, len: usize) -> Vec<bool> {
        value.to_le_bits().into_iter().take(len).collect()
    }

    /// A full-width scalar that the seed determines.
    fn scalar(seed: u8) -> pallas::Scalar {
        pallas::Scalar::from_uniform_bytes(&[seed; 64])
    }

    fn words(bits: &[bool]) -> [u64; SCALAR_WORDS] {
        assert!(bits.len() <= SCALAR_WORDS * WORD_BITS);
        let mut words = [0; SCALAR_WORDS];
        for (index, bit) in bits.iter().enumerate() {
            if *bit {
                words[index / WORD_BITS] |= 1 << (index % WORD_BITS);
            }
        }
        words
    }

    fn coordinates(point: pallas::Affine) -> [pallas::Base; 2] {
        Option::from(point.coordinates()).map_or(
            [pallas::Base::ZERO; 2],
            |xy: pasta_curves::arithmetic::Coordinates<pallas::Affine>| [*xy.x(), *xy.y()],
        )
    }

    /// Commits to a message, and multiplies a variable base by a scalar.
    struct CurveCircuit {
        message: Vec<bool>,
        randomness: Vec<bool>,
        base: pallas::Affine,
        scalar: Vec<bool>,
        expose_outputs: bool,
    }

    impl Circuit<pallas::Base> for CurveCircuit {
        type Config = (CompleteCurveConfig, ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                message: vec![false; self.message.len()],
                randomness: vec![false; self.randomness.len()],
                base: self.base,
                scalar: vec![false; self.scalar.len()],
                expose_outputs: self.expose_outputs,
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let outputs = meta.instance_column();
            meta.enable_equality(outputs);
            let advices = std::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            (
                CompleteCurveConfig::configure(meta, advices),
                ReductionConfig::configure(meta),
                outputs,
            )
        }

        fn synthesize(
            &self,
            (config, reduction, outputs): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            config.load(&mut layouter)?;
            let mut assign = |name: &'static str, bits: &[bool]| {
                let limbs =
                    reduction.witness_words(&mut layouter, name, Value::known(words(bits)))?;
                let mut checked = reduction.limb_bits(layouter.namespace(|| name), &limbs)?;
                checked.truncate(bits.len());
                Ok::<_, Error>(checked)
            };
            let message = assign("message", &self.message)?;
            let randomness = assign("randomness", &self.randomness)?;
            let scalar = assign("scalar", &self.scalar)?;

            let domain = CommitDomain::new(DOMAIN);
            let commitment = config.sinsemilla_commit(
                layouter.namespace(|| "commit"),
                domain.Q().to_affine(),
                domain.R().to_affine(),
                &message,
                &randomness,
            )?;
            let base = config.point(layouter.namespace(|| "base"), Value::known(self.base))?;
            let product =
                config.multiply_variable(layouter.namespace(|| "multiply"), &base, &scalar)?;
            if self.expose_outputs {
                for (row, cell) in [commitment.x(), commitment.y(), product.x(), product.y()]
                    .iter()
                    .enumerate()
                {
                    layouter.constrain_instance(cell.cell(), outputs, row)?;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn commits_and_multiplies_like_the_primitives() {
        let message: Vec<bool> = (0..MESSAGE_BITS).map(|i| (i * 7 + 3) % 5 < 2).collect();
        let rcm = scalar(1);
        let multiplier = scalar(2);
        let base = (pallas::Point::generator() * scalar(3)).to_affine();

        let domain = CommitDomain::new(DOMAIN);
        let commitment = domain
            .commit(message.iter().copied(), &rcm)
            .unwrap()
            .to_affine();
        let product = (base * multiplier).to_affine();
        let mut expected: Vec<pallas::Base> = coordinates(commitment)
            .into_iter()
            .chain(coordinates(product))
            .collect();

        let circuit = CurveCircuit {
            message,
            randomness: bits(rcm, SCALAR_BITS),
            base,
            scalar: bits(multiplier, SCALAR_BITS),
            expose_outputs: true,
        };
        MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
            .unwrap()
            .assert_satisfied();

        expected[2] += pallas::Base::ONE;
        assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
            .unwrap()
            .verify()
            .is_err());
    }

    #[test]
    fn accepts_a_zero_multiplier_and_an_identity_base() {
        let message = vec![false; MESSAGE_BITS];
        let domain = CommitDomain::new(DOMAIN);
        for (rcm, base, multiplier) in [
            (scalar(1), pallas::Point::generator(), pallas::Scalar::ZERO),
            (scalar(1), pallas::Point::identity(), scalar(2)),
        ] {
            let commitment = domain
                .commit(message.iter().copied(), &rcm)
                .unwrap()
                .to_affine();
            let product = (base * multiplier).to_affine();
            let expected = coordinates(commitment)
                .into_iter()
                .chain(coordinates(product))
                .collect();
            let circuit = CurveCircuit {
                message: message.clone(),
                randomness: bits(rcm, SCALAR_BITS),
                base: base.to_affine(),
                scalar: bits(multiplier, SCALAR_BITS),
                expose_outputs: true,
            };
            MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .assert_satisfied();
        }
    }

    /// Isolate fixed-base multiplication, including a final partial window.
    struct FixedMulCircuit {
        generator: pallas::Affine,
        scalar_bits: Vec<bool>,
    }

    impl Circuit<pallas::Base> for FixedMulCircuit {
        type Config = (CompleteCurveConfig, ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                generator: self.generator,
                scalar_bits: vec![false; self.scalar_bits.len()],
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let result = meta.instance_column();
            meta.enable_equality(result);
            let advices = std::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            (
                CompleteCurveConfig::configure(meta, advices),
                ReductionConfig::configure(meta),
                result,
            )
        }

        fn synthesize(
            &self,
            (curve, reduction, result): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            curve.load(&mut layouter)?;
            let words = reduction.witness_words(
                &mut layouter,
                "fixed scalar",
                Value::known(words(&self.scalar_bits)),
            )?;
            let mut bits =
                reduction.limb_bits(layouter.namespace(|| "fixed scalar bits"), &words)?;
            bits.truncate(self.scalar_bits.len());
            let product = curve.multiply(
                layouter.namespace(|| "fixed multiplication"),
                self.generator,
                &bits,
            )?;
            layouter.constrain_instance(product.x().cell(), result, 0)?;
            layouter.constrain_instance(product.y().cell(), result, 1)
        }
    }

    #[test]
    fn windowed_fixed_multiplication_matches_group() {
        let generator = pallas::Point::generator();
        let full = scalar(2);
        for (base, bits) in [
            (generator, vec![]),
            (generator, vec![false]),
            (generator, vec![true]),
            (generator, vec![false, true]),
            (generator, vec![true, true]),
            (generator, vec![false; SCALAR_BITS]),
            (generator, vec![true; SCALAR_WORDS * WORD_BITS]),
            (generator, bits(full, SCALAR_BITS)),
            (pallas::Point::identity(), bits(full, SCALAR_BITS)),
        ] {
            let multiplier = bits.iter().rev().fold(pallas::Scalar::ZERO, |acc, bit| {
                acc.double() + pallas::Scalar::from(u64::from(*bit))
            });
            let expected = coordinates((base * multiplier).to_affine()).to_vec();
            let circuit = FixedMulCircuit {
                generator: base.to_affine(),
                scalar_bits: bits,
            };
            MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .assert_satisfied();
        }
    }

    /// Multiplies a nonidentity variable base by the integer in a base-field cell, with
    /// the Orchard multiplication running over the compact addition gate.
    #[derive(Default)]
    struct BaseFieldMulCircuit {
        base: pallas::Affine,
        scalar: pallas::Base,
        overflow_word: Option<pallas::Base>,
        inverse: Option<pallas::Base>,
    }

    impl Circuit<pallas::Base> for BaseFieldMulCircuit {
        type Config = (CompleteCurveConfig, Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                base: self.base,
                ..Self::default()
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let result = meta.instance_column();
            meta.enable_equality(result);
            let advices = std::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            let scalar = meta.advice_column();
            meta.enable_equality(scalar);
            (
                CompleteCurveConfig::configure(meta, advices),
                scalar,
                result,
            )
        }

        fn synthesize(
            &self,
            (mut curve, scalar, result): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            curve
                .mul
                .override_overflow_witnesses(self.overflow_word, self.inverse);
            curve.load(&mut layouter)?;
            let base =
                curve.nonidentity_point(layouter.namespace(|| "base"), Value::known(self.base))?;
            let scalar = layouter.assign_region(
                || "scalar",
                |mut region| {
                    region.assign_advice(|| "scalar", scalar, 0, || Value::known(self.scalar))
                },
            )?;
            let product = curve.multiply_variable_base_field(
                layouter.namespace(|| "base-field multiplication"),
                &base,
                &scalar,
            )?;
            layouter.constrain_instance(product.x().cell(), result, 0)?;
            layouter.constrain_instance(product.y().cell(), result, 1)
        }
    }

    #[test]
    fn base_field_multiplication_matches_group() {
        let base = (pallas::Point::generator() * scalar(3)).to_affine();
        let two_254 = pallas::Base::from(2).pow_vartime([254]);
        // The scalar modulus is 2^254 + t_q. The anchored multiplication adds t_q
        // and checks the sum for overflow, so test scalars on either side of that.
        let t_q = pallas::Base::from_u128(0x224698fc0994a8dd8c46eb2100000001);
        for multiplier in [
            pallas::Base::ZERO,
            pallas::Base::ONE,
            pallas::Base::from(2),
            pallas::Base::from(3),
            two_254 - pallas::Base::ONE,
            two_254,
            t_q,
            -t_q,
            -t_q - pallas::Base::ONE,
            -pallas::Base::ONE,
            pallas::Base::from_uniform_bytes(&[5; 64]),
        ] {
            let integer = pallas::Scalar::from_repr(multiplier.to_repr()).unwrap();
            let mut expected = coordinates((base * integer).to_affine()).to_vec();
            let circuit = BaseFieldMulCircuit {
                base,
                scalar: multiplier,
                ..Default::default()
            };
            MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
                .unwrap()
                .assert_satisfied();

            expected[1] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .verify()
                .is_err());
        }

        let circuit = BaseFieldMulCircuit {
            base: pallas::Affine::identity(),
            scalar: pallas::Base::ONE,
            ..Default::default()
        };
        assert!(matches!(
            MockProver::run(ROW_LOG, &circuit, vec![vec![]]),
            Err(Error::Synthesis)
        ));
    }

    #[test]
    fn overflow_witnesses_do_not_choose_the_product() {
        let base = pallas::Point::generator().to_affine();
        let accepts = |alpha: pallas::Base, word, inverse, claimed: pallas::Base| {
            let circuit = BaseFieldMulCircuit {
                base,
                scalar: alpha,
                overflow_word: word,
                inverse,
            };
            let scalar = pallas::Scalar::from_repr(claimed.to_repr()).unwrap();
            let public = coordinates((base * scalar).to_affine()).to_vec();
            MockProver::run(ROW_LOG, &circuit, vec![public])
                .unwrap()
                .verify()
                .is_ok()
        };
        let zero = pallas::Base::ZERO;
        let one = pallas::Base::ONE;
        // k_254 = 0 and z_130 = 1. A correct inverse disables the final-sum
        // check, even when all thirteen words differ from the honest decomposition.
        let alpha = pallas::Base::from(2).pow_vartime([130]) + one;
        let other_word = Some(pallas::Base::from(2));
        assert!(accepts(alpha, Some(zero), None, alpha));
        assert!(accepts(alpha, other_word, None, alpha));
        assert!(!accepts(
            alpha,
            Some(pallas::Base::from(1 << K)),
            None,
            alpha
        ));
        assert!(!accepts(alpha, other_word, Some(zero), alpha));
        assert!(!accepts(alpha, other_word, None, alpha + one));
        assert!(!accepts(alpha + one, other_word, None, alpha));

        // With z_130 = 0 or k_254 = 1, the final sum must vanish regardless
        // of the inverse. Changing the words now violates the overflow gate.
        for alpha in [one, -one] {
            assert!(accepts(alpha, None, Some(one), alpha));
            assert!(!accepts(alpha, other_word, Some(one), alpha));
        }
    }

    /// An all-zero Sinsemilla message with an arbitrary initial point.
    #[derive(Clone, Copy)]
    struct ZeroMessageCircuit {
        q: pallas::Affine,
        message_bits: usize,
        /// If present, commit with this base and a blinding scalar of one.
        blinding_base: Option<pallas::Affine>,
    }

    impl Circuit<pallas::Base> for ZeroMessageCircuit {
        type Config = (CompleteCurveConfig, ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            *self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let result = meta.instance_column();
            meta.enable_equality(result);
            let advices = std::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            (
                CompleteCurveConfig::configure(meta, advices),
                ReductionConfig::configure(meta),
                result,
            )
        }

        fn synthesize(
            &self,
            (curve, reduction, result): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            curve.load(&mut layouter)?;
            let words =
                reduction.witness_words(&mut layouter, "zero symbol", Value::known([0u64]))?;
            let bits = reduction.limb_bits(layouter.namespace(|| "symbol bits"), &words)?;
            let message = vec![bits[0].clone(); self.message_bits];
            let point = if let Some(r) = self.blinding_base {
                let one = reduction.witness_words(&mut layouter, "blinding", Value::known([1]))?;
                let scalar = reduction.limb_bits(layouter.namespace(|| "blinding bits"), &one)?;
                layouter.constrain_instance(words[0].cell(), result, 2)?;
                layouter.constrain_instance(one[0].cell(), result, 3)?;
                curve.sinsemilla_commit(
                    layouter.namespace(|| "commit"),
                    self.q,
                    r,
                    &message,
                    &scalar,
                )?
            } else {
                curve.sinsemilla_hash(layouter.namespace(|| "Sinsemilla"), self.q, &message)?
            };
            layouter.constrain_instance(point.x().cell(), result, 0)?;
            layouter.constrain_instance(point.y().cell(), result, 1)
        }
    }

    #[test]
    fn sinsemilla_enforces_the_message_limit() {
        let domain = HashDomain::new(DOMAIN);
        let mut circuit = ZeroMessageCircuit {
            q: domain.Q().to_affine(),
            message_bits: K * C,
            blinding_base: None,
        };
        let expected = domain
            .hash_to_point(std::iter::repeat_n(false, circuit.message_bits))
            .unwrap();
        let public = vec![coordinates(expected.to_affine()).to_vec()];
        MockProver::run(ROW_LOG, &circuit, public.clone())
            .unwrap()
            .assert_satisfied();

        circuit.message_bits += 1;
        assert!(matches!(
            MockProver::run(ROW_LOG, &circuit, public),
            Err(Error::Synthesis)
        ));
    }

    #[test]
    fn sinsemilla_hash_rejects_exceptional_cases() {
        let (x, y) = SINSEMILLA_S[0];
        let generator = pallas::Affine::from_xy(x, y).unwrap();
        let generator = pallas::Point::from(generator);
        let half = pallas::Scalar::from(2).invert().unwrap();
        // Identity Q, doubling or cancellation in the first addition, and
        // cancellation in the second. Each makes the native hash undefined.
        for q in [
            pallas::Point::identity(),
            generator,
            -generator,
            -(generator * half),
        ] {
            assert!(bool::from(
                HashDomain::from_Q(q)
                    .hash_to_point([false; K].into_iter())
                    .is_none()
            ));
            let circuit = ZeroMessageCircuit {
                q: q.to_affine(),
                message_bits: K,
                blinding_base: None,
            };
            assert!(matches!(
                MockProver::run(ROW_LOG, &circuit, vec![vec![pallas::Base::ZERO; 2]]),
                Err(Error::Synthesis)
            ));
        }
    }

    #[test]
    fn sinsemilla_blinding_rejects_doubling_and_cancellation() {
        let domain = HashDomain::new(DOMAIN);
        let hash = domain.hash_to_point([false; K].into_iter()).unwrap();
        // Choose a synthetic blinding base to force equal x-coordinates in
        // the final addition. The hash itself uses the usual domain. The
        // specification defines both commitments, as the double of the hash
        // and as the identity.
        for r in [hash, -hash] {
            let circuit = ZeroMessageCircuit {
                q: domain.Q().to_affine(),
                message_bits: K,
                blinding_base: Some(r.to_affine()),
            };
            let [x, y] = coordinates((hash + r).to_affine());
            let public = [x, y, pallas::Base::ZERO, pallas::Base::ONE];
            assert!(matches!(
                MockProver::run(ROW_LOG, &circuit, vec![public.to_vec()]),
                Err(Error::Synthesis)
            ));
        }

        // Any other blinding base gives the specification's commitment.
        let r = hash + hash;
        let circuit = ZeroMessageCircuit {
            q: domain.Q().to_affine(),
            message_bits: K,
            blinding_base: Some(r.to_affine()),
        };
        let [x, y] = coordinates((hash + r).to_affine());
        let public = [x, y, pallas::Base::ZERO, pallas::Base::ONE];
        MockProver::run(ROW_LOG, &circuit, vec![public.to_vec()])
            .unwrap()
            .assert_satisfied();
        for coordinate in 0..2 {
            let mut wrong = public;
            wrong[coordinate] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![wrong.to_vec()])
                .unwrap()
                .verify()
                .is_err());
        }
    }

    #[test]
    fn sinsemilla_blinding_rejects_zero_randomness() {
        // The blinding point is then the identity, which the incomplete
        // addition cannot take. The specification's commitment is the hash.
        let circuit = CurveCircuit {
            message: vec![false; MESSAGE_BITS],
            randomness: bits(pallas::Scalar::ZERO, SCALAR_BITS),
            base: pallas::Point::generator().to_affine(),
            scalar: bits(scalar(2), SCALAR_BITS),
            expose_outputs: false,
        };
        assert!(matches!(
            MockProver::run(ROW_LOG, &circuit, vec![vec![]]),
            Err(Error::Synthesis)
        ));
    }

    /// Lay out the rows of the blinding addition with operands that the
    /// native addition helper refuses, and the sum that the group law gives.
    ///
    /// A product in `forged` replaces the one that the rows before it give, as
    /// a prover would who hopes that one of the checks is missing.
    #[derive(Clone, Copy)]
    struct BlindingRowsCircuit {
        hash: [pallas::Base; 2],
        blind: [pallas::Base; 2],
        sum: [pallas::Base; 2],
        forged: [Option<pallas::Base>; 2],
    }

    impl Circuit<pallas::Base> for BlindingRowsCircuit {
        type Config = <ZeroMessageCircuit as Circuit<pallas::Base>>::Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            *self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            ZeroMessageCircuit::configure(meta)
        }

        fn synthesize(
            &self,
            (curve, _, _): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            curve.load(&mut layouter)?;
            layouter.assign_region(
                || "blinding rows",
                |mut region| {
                    let add = &curve.add_incomplete;
                    let mut assign = |column, row, value: pallas::Base| {
                        region
                            .assign_advice(|| "cell", column, row, || Value::known(value))
                            .map(|_| ())
                    };
                    // The cells that `blind` copies or computes. Its constants
                    // and selectors come from the function it calls for them.
                    for (column, row, value) in [
                        (add.x_p, 0, self.hash[0]),
                        (add.y_p, 0, self.hash[1]),
                        (add.x_qr, 0, self.blind[0]),
                        (add.y_qr, 0, self.blind[1]),
                        (add.x_qr, 1, self.sum[0]),
                        (add.y_qr, 1, self.sum[1]),
                        (add.x_p, 2, self.hash[0]),
                        (add.x_p, 3, self.blind[0]),
                    ] {
                        assign(column, row, value)?;
                    }
                    let first =
                        self.forged[0].unwrap_or((self.hash[0] - self.blind[0]) * -self.sum[0]);
                    let last = self.forged[1].unwrap_or(first * self.hash[0] * self.blind[0]);
                    assign(curve.difference_product, 2, first)?;
                    assign(curve.difference_product, 4, last)?;
                    let inverse = last.invert().unwrap_or(pallas::Base::ZERO);
                    assign(curve.difference_product_inverse, 4, inverse)?;
                    // The addition's own gate is off, so only the difference
                    // checks can reject.
                    curve.blinding_checks(&mut region)
                },
            )
        }
    }

    #[test]
    fn sinsemilla_blinding_constraints_reject_exceptional_operands() {
        let point = |seed| (pallas::Point::generator() * scalar(seed)).to_affine();
        let (hash, blind) = (point(1), point(2));
        let sum = |a: pallas::Affine, b: pallas::Affine| (a + b).to_affine();
        let identity = pallas::Affine::identity();
        for (hash, blind, sum, accepted) in [
            (hash, blind, sum(hash, blind), true),
            // Doubling and cancellation.
            (hash, hash, sum(hash, hash), false),
            (hash, -hash, identity, false),
            // An identity operand.
            (hash, identity, hash, false),
            (identity, blind, blind, false),
            // A sum claimed to be the identity.
            (hash, blind, identity, false),
        ] {
            // The honest products, then a first and a last product of one. Each
            // forgery passes every check but the one that reads the rows it skips,
            // so each check has a case that only it rejects.
            let one = Some(pallas::Base::ONE);
            for forged in [[None, None], [one, None], [None, one]] {
                let circuit = BlindingRowsCircuit {
                    hash: coordinates(hash),
                    blind: coordinates(blind),
                    sum: coordinates(sum),
                    forged,
                };
                let prover = MockProver::run(ROW_LOG, &circuit, vec![vec![]]).unwrap();
                let honest = forged == [None, None];
                assert_eq!(prover.verify().is_ok(), accepted && honest);
            }
        }
    }

    /// Exercise the constraints directly, bypassing the native addition
    /// helper's early error on an exceptional point.
    #[derive(Clone, Copy)]
    struct SinsemillaDifferencesCircuit {
        differences: [pallas::Base; 2],
        claimed_product: pallas::Base,
    }

    impl Circuit<pallas::Base> for SinsemillaDifferencesCircuit {
        type Config = <ZeroMessageCircuit as Circuit<pallas::Base>>::Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            *self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            ZeroMessageCircuit::configure(meta)
        }

        fn synthesize(
            &self,
            (curve, _, _): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            curve.load(&mut layouter)?;
            layouter.assign_region(
                || "Sinsemilla difference product",
                |mut region| {
                    curve.sinsemilla_step.enable(&mut region, 0)?;
                    curve.sinsemilla_end.enable(&mut region, 2)?;
                    for (row, difference) in self.differences.into_iter().enumerate() {
                        region.assign_advice(
                            || "x_p",
                            curve.add_incomplete.x_p,
                            row,
                            || Value::known(difference),
                        )?;
                        region.assign_advice(
                            || "x_q",
                            curve.add_incomplete.x_qr,
                            row,
                            || Value::known(pallas::Base::ZERO),
                        )?;
                    }
                    region.assign_advice_from_constant(
                        || "initial product",
                        curve.difference_product,
                        0,
                        pallas::Base::ONE,
                    )?;
                    let product = self.claimed_product;
                    region.assign_advice(
                        || "final product",
                        curve.difference_product,
                        2,
                        || Value::known(product),
                    )?;
                    region.assign_advice(
                        || "claimed inverse",
                        curve.difference_product_inverse,
                        2,
                        || Value::known(product.invert().unwrap_or(pallas::Base::ZERO)),
                    )?;
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn sinsemilla_cannot_prove_a_zero_difference() {
        use pallas::Base;
        for (differences, claimed_product, accepted) in [
            ([Base::from(2), Base::from(3)], Base::from(6), true),
            ([Base::ZERO, Base::from(3)], Base::ZERO, false),
            ([Base::from(2), Base::ZERO], Base::ZERO, false),
            ([Base::ZERO, Base::from(3)], Base::ONE, false),
            ([Base::from(2), Base::ZERO], Base::ONE, false),
        ] {
            let circuit = SinsemillaDifferencesCircuit {
                differences,
                claimed_product,
            };
            let prover = MockProver::run(ROW_LOG, &circuit, vec![vec![]]).unwrap();
            assert_eq!(prover.verify().is_ok(), accepted);
        }
    }

    #[cfg(feature = "test-dependencies")]
    #[test]
    fn rejects_lies_about_curve_intermediates() {
        use crate::utilities::rigidity;

        let circuit = CurveCircuit {
            message: (0..MESSAGE_BITS).map(|i| i % 2 == 0).collect(),
            randomness: bits(scalar(1), SCALAR_BITS),
            base: pallas::Point::generator().to_affine(),
            scalar: bits(scalar(2), SCALAR_BITS),
            expose_outputs: false,
        };
        // Only the private message, randomness and scalar may change; every computed value is pinned.
        assert_eq!(
            rigidity::sweep(ROW_LOG, &circuit, &[vec![]], rigidity::LIES_PER_SITE),
            rigidity::expected(&[
                ("Sinsemilla generator", false),
                ("decomposition bit", false),
                ("message", true),
                ("randomness", true),
                ("scalar", true),
                ("selected fixed point", false),
                ("selected variable base", false),
                ("symbol", false),
            ]),
        );
    }
}
