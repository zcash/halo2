//! A twisted Edwards curve `-u^2 + v^2 = 1 + d u^2 v^2` whose base field is not the Pallas
//! base field, such as Jubjub.
//!
//! The curve has to have a complete addition law, which it has when `-1` is a square in
//! its field and `d` is not. Then [`Edwards::add`] and [`Edwards::double`] have no
//! exceptional cases. Every [`EdwardsPoint`] is on the curve: one comes from
//! [`Edwards::point`], which checks that, or from an operation on points.
//!
//! A coordinate is a [`ForeignValue`]. It is congruent to the coordinate of the point, and
//! need not be below the modulus. The field has to encode its elements least significant
//! byte first, as that of Jubjub does.
//!
//! A scalar is a list of digits, each a cell. A digit selects a point of a table through
//! one cell for each point, of which exactly one holds 1, and a running sum over the rows
//! of the table adds up the selected point. The digits are only as good as what binds
//! them to the scalar, which is the caller's to constrain.

use std::array;

use ff::PrimeField;
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, Region, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed, Selector},
    poly::Rotation,
};
use num_bigint::BigUint;
use pasta_curves::pallas;

use super::{
    foreign_field::{limb_elements, ForeignFieldConfig, ForeignValue, LIMBS},
    rigidity::Witness,
    Gadget,
};

type Cell = AssignedCell<pallas::Base, pallas::Base>;

/// The bits of a digit of the scalar of [`Edwards::mul`]. For the 251 bits of a Sapling
/// incoming viewing key, four take fewer congruences than three or five.
pub const VARIABLE_WINDOW: usize = 4;
/// The bits of a digit of [`Edwards::fixed_sum`]. Six are two chunks of a Pedersen hash,
/// and divide the 252 bits of a Jubjub scalar.
pub const FIXED_WINDOW: usize = 6;
const VARIABLE_POINTS: usize = 1 << VARIABLE_WINDOW;
const FIXED_POINTS: usize = 1 << FIXED_WINDOW;
/// The values of an [`EdwardsOperand`].
const COORDINATES: usize = 3;
/// The limbs of an [`EdwardsOperand`], each of which a selection adds up in a column.
const OPERAND_LIMBS: usize = COORDINATES * LIMBS;

/// The integer of a field element.
fn integer<F: PrimeField>(value: &F) -> BigUint {
    BigUint::from_bytes_le(value.to_repr().as_ref())
}

/// A point of the curve.
#[derive(Clone, Debug)]
pub struct EdwardsPoint {
    u: ForeignValue,
    v: ForeignValue,
}

impl EdwardsPoint {
    /// The coordinate `u`.
    pub fn u(&self) -> &ForeignValue {
        &self.u
    }

    /// The coordinate `v`.
    pub fn v(&self) -> &ForeignValue {
        &self.v
    }
}

/// A point `(u, v)` with `d u`, as [`Edwards::add`] takes its second operand.
#[derive(Clone, Debug)]
pub struct EdwardsOperand([ForeignValue; COORDINATES]);

impl EdwardsOperand {
    /// The point.
    fn point(&self) -> EdwardsPoint {
        let [u, v, _] = self.0.clone();
        EdwardsPoint { u, v }
    }

    /// The limbs of each coordinate in turn.
    fn limbs(&self) -> impl Iterator<Item = &Cell> {
        self.0.iter().flat_map(ForeignValue::limbs)
    }
}

/// The points that one digit of [`Edwards::fixed_sum`] selects between: for each, the
/// limbs of its `u`, `v` and `d u`.
#[derive(Clone, Debug)]
pub struct FixedWindow(Box<[[pallas::Base; OPERAND_LIMBS]; FIXED_POINTS]>);

impl FixedWindow {
    /// The window whose digit `i` selects `points[i]`, a point `(u, v)` of the curve with
    /// the constant `d`, which has to be that of the chip that takes the window. A digit
    /// past the end selects the identity.
    ///
    /// # Panics
    ///
    /// Panics if a point is not on the curve, or if a digit cannot count the points.
    pub fn new<F: PrimeField>(d: F, points: &[(F, F)]) -> Self {
        assert!(points.len() <= FIXED_POINTS);
        let mut rows = Box::new([[pallas::Base::zero(); OPERAND_LIMBS]; FIXED_POINTS]);
        for (index, row) in rows.iter_mut().enumerate() {
            let (u, v) = points.get(index).copied().unwrap_or((F::ZERO, F::ONE));
            let (uu, vv) = (u.square(), v.square());
            assert!(vv - uu == F::ONE + d * uu * vv, "a point of the curve");
            for (coordinate, value) in [u, v, d * u].iter().enumerate() {
                let limbs = limb_elements(&integer(value));
                row[coordinate * LIMBS..(coordinate + 1) * LIMBS].copy_from_slice(&limbs);
            }
        }
        Self(rows)
    }
}

/// What lays out the points of a table on a row of a selection.
type PlaceRow<'a> = &'a dyn Fn(&mut Region<'_, pallas::Base>, usize) -> Result<(), Error>;

/// The selectors of a selection from a table, in fixed or in advice columns.
#[derive(Clone, Copy, Debug)]
struct Selection {
    /// On the first row of the table.
    first: Selector,
    /// On each later row of the table.
    next: Selector,
}

/// The table that a digit selects from.
#[derive(Clone, Copy)]
struct Table<'a> {
    selection: Selection,
    /// The number of points.
    points: usize,
    /// The value of a limb of a point, by the index of each.
    limb: &'a dyn Fn(usize, usize) -> Value<pallas::Base>,
    place: PlaceRow<'a>,
}

/// Configuration of the chip.
#[derive(Clone, Debug)]
pub struct EdwardsConfig<F> {
    field: ForeignFieldConfig,
    d: F,
    /// On each row of a selection, the cell of a point, which is 1 for the selected one.
    one_hot: Column<Advice>,
    /// The index of the point of each row.
    index: Column<Fixed>,
    /// Running sums over the rows: of the one-hot cells, of the indices that they select,
    /// and of the limbs of the points that they select. The last row has the totals.
    count: Column<Advice>,
    digit: Column<Advice>,
    sums: [Column<Advice>; OPERAND_LIMBS],
    /// The limbs of the points of a table, in cells or fixed.
    table: [Column<Advice>; OPERAND_LIMBS],
    points: [Column<Fixed>; OPERAND_LIMBS],
    variable: Selection,
    fixed: Selection,
    /// On the last row of a selection.
    end: Selector,
}

impl<F: PrimeField> EdwardsConfig<F> {
    /// Configures the chip for the curve with the constant `d` over the field `F`, with
    /// its own columns.
    ///
    /// # Panics
    ///
    /// Panics if the addition law of the curve is not complete, or if `F` does not encode
    /// its elements least significant byte first.
    pub fn configure(meta: &mut ConstraintSystem<pallas::Base>, d: F) -> Self {
        let complete = (-F::ONE).sqrt().is_some() & d.sqrt().is_none();
        assert!(bool::from(complete), "a complete addition law");
        assert_eq!(integer(&F::ONE), BigUint::from(1u8));
        let field = ForeignFieldConfig::configure(meta, &(integer(&-F::ONE) + 1u8));
        let mut advice = || {
            let column = meta.advice_column();
            meta.enable_equality(column);
            column
        };
        let [one_hot, count, digit] = array::from_fn(|_| advice());
        let sums = array::from_fn(|_| advice());
        let table = array::from_fn(|_| advice());
        let index = meta.fixed_column();
        let points = array::from_fn(|_| meta.fixed_column());
        let mut selection = || Selection {
            first: meta.selector(),
            next: meta.selector(),
        };
        let (variable, fixed) = (selection(), selection());
        let end = meta.selector();

        // Each row adds its one-hot cell, times the index and the limbs of its point, to
        // the running sums on the next row. The first row starts them from zero.
        let gate = |meta: &mut ConstraintSystem<pallas::Base>,
                    name: &'static str,
                    selection: Selection,
                    point: &dyn Fn(
            &mut halo2_proofs::plonk::VirtualCells<'_, pallas::Base>,
            usize,
        ) -> Expression<pallas::Base>| {
            meta.create_gate(name, |meta| {
                let first = meta.query_selector(selection.first);
                let next = meta.query_selector(selection.next);
                let cell = meta.query_advice(one_hot, Rotation::cur());
                let index = meta.query_fixed(index);
                let one = Expression::Constant(pallas::Base::one());
                let mut terms = vec![(count, cell.clone()), (digit, cell.clone() * index)];
                for (limb, &column) in sums.iter().enumerate() {
                    terms.push((column, cell.clone() * point(meta, limb)));
                }
                let bit = cell.clone() * (one - cell);
                let mut constraints = vec![first.clone() * bit.clone(), next.clone() * bit];
                for (column, term) in terms {
                    let cur = meta.query_advice(column, Rotation::cur());
                    let after = meta.query_advice(column, Rotation::next());
                    constraints.push(first.clone() * (after.clone() - term.clone()));
                    constraints.push(next.clone() * (after - cur - term));
                }
                constraints
            });
        };
        gate(
            meta,
            "select a point of a table",
            variable,
            &|meta, limb| meta.query_advice(table[limb], Rotation::cur()),
        );
        gate(meta, "select a fixed point", fixed, &|meta, limb| {
            meta.query_fixed(points[limb])
        });
        meta.create_gate("one point is selected", |meta| {
            let end = meta.query_selector(end);
            let count = meta.query_advice(count, Rotation::cur());
            [end * (count - Expression::Constant(pallas::Base::one()))]
        });

        Self {
            field,
            d,
            one_hot,
            index,
            count,
            digit,
            sums,
            table,
            points,
            variable,
            fixed,
            end,
        }
    }

    /// Assign the constants of the chip.
    pub fn load(&self, mut layouter: impl Layouter<pallas::Base>) -> Result<Edwards<F>, Error> {
        let mut constant = |value: F| {
            self.field
                .constant(layouter.namespace(|| "curve constant"), &integer(&value))
        };
        let zero = constant(F::ZERO)?;
        Ok(Edwards {
            d: constant(self.d)?,
            identity: EdwardsOperand([zero.clone(), constant(F::ONE)?, zero]),
            config: self.clone(),
        })
    }
}

/// The chip, with its constants.
#[derive(Clone, Debug)]
pub struct Edwards<F> {
    config: EdwardsConfig<F>,
    d: ForeignValue,
    identity: EdwardsOperand,
}

impl<F: PrimeField> Edwards<F> {
    /// The field element that a value is congruent to.
    fn read(&self, value: &ForeignValue) -> Value<F> {
        value.integer().map(|integer| {
            let mut repr = F::Repr::default();
            let bytes = (integer % self.config.field.modulus()).to_bytes_le();
            repr.as_mut()[..bytes.len()].copy_from_slice(&bytes);
            F::from_repr(repr).expect("reduced")
        })
    }

    /// Witness values that congruences go on to define.
    fn witness<const N: usize>(
        &self,
        layouter: impl Layouter<pallas::Base>,
        values: Value<[F; N]>,
    ) -> Result<[ForeignValue; N], Error> {
        let values = values
            .transpose_array()
            .map(|value| value.map(|value| integer(&value)));
        self.config.field.witness(layouter, values)
    }

    /// Witness a coordinate that nothing else constrains.
    pub fn coordinate(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: Value<F>,
    ) -> Result<ForeignValue, Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.coordinate"));
        let [coordinate] = self.witness(layouter, value.map(|value| [value]))?;
        Ok(coordinate)
    }

    /// Witness a coordinate as the field element itself, below the modulus. Its limbs can
    /// give their bits, the encoding of the element, to a segment as inputs of the widths
    /// that [`LIMB_WIDTHS`] gives.
    ///
    /// [`LIMB_WIDTHS`]: super::foreign_field::LIMB_WIDTHS
    pub fn canonical_coordinate(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: Value<F>,
    ) -> Result<ForeignValue, Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.canonical_coordinate"));
        let value = value.map(|value| integer(&value));
        self.config.field.witness_canonical(layouter, value)
    }

    /// The field element of a coordinate, as [`Self::canonical_coordinate`] gives one.
    pub fn canonical(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &ForeignValue,
    ) -> Result<ForeignValue, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.edwards.canonical"));
        let canonical =
            self.canonical_coordinate(layouter.namespace(|| "canonical"), self.read(value))?;
        self.config
            .field
            .congruent(layouter.namespace(|| "congruent"), value, &canonical)?;
        Ok(canonical)
    }

    /// Constrain a coordinate to be nonzero.
    pub fn nonzero(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: &ForeignValue,
    ) -> Result<(), Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.nonzero"));
        self.config.field.nonzero(layouter, value)
    }

    /// Constrain two coordinates to be congruent.
    pub fn congruent(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        a: &ForeignValue,
        b: &ForeignValue,
    ) -> Result<(), Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.congruent"));
        self.config.field.congruent(layouter, a, b)
    }

    /// The point `(u, v)`, which is checked to be on the curve.
    pub fn point(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        u: ForeignValue,
        v: ForeignValue,
    ) -> Result<EdwardsPoint, Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.point"));
        let d = self.config.d;
        let products = self
            .read(&u)
            .zip(self.read(&v))
            .map(|(u, v)| [u * v, d * u * v]);
        self.point_with(layouter, u, v, products)
    }

    /// Lay out [`Self::point`] with the products that the prover gives.
    fn point_with(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        u: ForeignValue,
        v: ForeignValue,
        products: Value<[F; 2]>,
    ) -> Result<EdwardsPoint, Error> {
        let field = &self.config.field;
        let [uv, duv] = self.witness(layouter.namespace(|| "products"), products)?;
        field.constrain(
            layouter.namespace(|| "u v"),
            &[(1, &u, &v)],
            &[(-1, &uv)],
            0,
        )?;
        field.constrain(
            layouter.namespace(|| "d u v"),
            &[(1, &self.d, &uv)],
            &[(-1, &duv)],
            0,
        )?;
        field.constrain(
            layouter.namespace(|| "curve equation"),
            &[(1, &v, &v), (-1, &u, &u), (-1, &duv, &uv)],
            &[],
            -1,
        )?;
        Ok(EdwardsPoint { u, v })
    }

    /// The double of a point.
    pub fn double(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        point: &EdwardsPoint,
    ) -> Result<EdwardsPoint, Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.double"));
        let EdwardsPoint { u, v } = point;
        // On the curve, `w = v^2 - u^2` is `1 + d u^2 v^2`, one denominator of the
        // doubling, and the other is `2 - w`. Neither is zero.
        let values = self.read(u).zip(self.read(v)).map(|(u, v)| {
            let w = v.square() - u.square();
            let invert = |value: F| value.invert().unwrap_or(F::ZERO);
            let sum = v.square() + u.square();
            [
                w,
                u.double() * v * invert(w),
                sum * invert(F::ONE.double() - w),
            ]
        });
        self.double_with(layouter, point, values)
    }

    /// Lay out [`Self::double`] with the `w` and the coordinates that the prover gives.
    fn double_with(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        point: &EdwardsPoint,
        values: Value<[F; 3]>,
    ) -> Result<EdwardsPoint, Error> {
        let EdwardsPoint { u, v } = point;
        let field = &self.config.field;
        let [w, u3, v3] = self.witness(layouter.namespace(|| "double"), values)?;
        field.constrain(
            layouter.namespace(|| "w"),
            &[(-1, v, v), (1, u, u)],
            &[(1, &w)],
            0,
        )?;
        field.constrain(
            layouter.namespace(|| "u"),
            &[(1, &u3, &w), (-2, u, v)],
            &[],
            0,
        )?;
        field.constrain(
            layouter.namespace(|| "v"),
            &[(-1, &v3, &w), (-1, v, v), (-1, u, u)],
            &[(2, &v3)],
            0,
        )?;
        Ok(EdwardsPoint { u: u3, v: v3 })
    }

    /// A point as the second operand of an addition.
    pub fn operand(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        point: &EdwardsPoint,
    ) -> Result<EdwardsOperand, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.edwards.operand"));
        let d = self.config.d;
        let du = self.read(&point.u).map(|u| [d * u]);
        let [du] = self.witness(layouter.namespace(|| "d u"), du)?;
        self.config.field.constrain(
            layouter.namespace(|| "d u"),
            &[(1, &self.d, &point.u)],
            &[(-1, &du)],
            0,
        )?;
        Ok(EdwardsOperand([point.u.clone(), point.v.clone(), du]))
    }

    /// The sum of two points.
    pub fn add(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        left: &EdwardsPoint,
        right: &EdwardsOperand,
    ) -> Result<EdwardsPoint, Error> {
        let layouter = layouter.namespace(|| Gadget::new("utilities.edwards.add"));
        let EdwardsPoint { u: u1, v: v1 } = left;
        let [u2, v2, du2] = &right.0;
        let operands = [u1, v1, u2, v2, du2].map(|value| self.read(value));
        let values = Value::<Vec<F>>::from_iter(operands).map(|operands| {
            let [u1, v1, u2, v2, du2] = operands[..] else {
                unreachable!("five operands");
            };
            // The law is complete, so neither denominator is zero.
            let invert = |value: F| value.invert().unwrap_or(F::ZERO);
            let (x, y) = (u1 * du2, v1 * v2);
            let c = x * y;
            let u3 = (u1 * v2 + v1 * u2) * invert(F::ONE + c);
            let v3 = (y + u1 * u2) * invert(F::ONE - c);
            [x, y, c, u3, v3]
        });
        self.add_with(layouter, left, right, values)
    }

    /// Lay out [`Self::add`] with the products and the coordinates that the prover gives.
    fn add_with(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        left: &EdwardsPoint,
        right: &EdwardsOperand,
        values: Value<[F; 5]>,
    ) -> Result<EdwardsPoint, Error> {
        let EdwardsPoint { u: u1, v: v1 } = left;
        let [u2, v2, du2] = &right.0;
        let field = &self.config.field;
        let [x, y, c, u3, v3] = self.witness(layouter.namespace(|| "add"), values)?;
        field.constrain(layouter.namespace(|| "x"), &[(1, u1, du2)], &[(-1, &x)], 0)?;
        field.constrain(layouter.namespace(|| "y"), &[(1, v1, v2)], &[(-1, &y)], 0)?;
        field.constrain(layouter.namespace(|| "c"), &[(1, &x, &y)], &[(-1, &c)], 0)?;
        field.constrain(
            layouter.namespace(|| "u"),
            &[(1, &u3, &c), (-1, u1, v2), (-1, v1, u2)],
            &[(1, &u3)],
            0,
        )?;
        field.constrain(
            layouter.namespace(|| "v"),
            &[(-1, &v3, &c), (-1, u1, u2)],
            &[(1, &v3), (-1, &y)],
            0,
        )?;
        Ok(EdwardsPoint { u: u3, v: v3 })
    }

    /// Select the point of `digit` in a table.
    fn select(
        &self,
        layouter: impl Layouter<pallas::Base>,
        digit: &Cell,
        table: Table<'_>,
    ) -> Result<EdwardsOperand, Error> {
        // A digit is below 2^6.
        let selected = digit.value().map(|digit| usize::from(digit.to_repr()[0]));
        let one_hot = |row| selected.map(|selected| pallas::Base::from(selected == row));
        self.select_with(layouter, digit, table, &one_hot)
    }

    /// Lay out [`Self::select`] with the one-hot cells that the prover gives.
    fn select_with(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        digit: &Cell,
        table: Table<'_>,
        one_hot: &dyn Fn(usize) -> Value<pallas::Base>,
    ) -> Result<EdwardsOperand, Error> {
        let config = &self.config;
        let limbs = layouter.assign_region(
            || "select a point",
            |mut region| {
                // The first row starts the sums, and reads none of them.
                let zero = Value::known(pallas::Base::zero());
                for &column in [config.count, config.digit].iter().chain(&config.sums) {
                    region.witness(|| "start", column, 0, || zero)?;
                }
                let (mut count, mut index_sum) = (zero, zero);
                let mut sums = [zero; OPERAND_LIMBS];
                let mut last = None;
                for row in 0..table.points {
                    let enabled = if row == 0 {
                        table.selection.first
                    } else {
                        table.selection.next
                    };
                    enabled.enable(&mut region, row)?;
                    let index = Value::known(pallas::Base::from(row as u64));
                    region.assign_fixed(|| "index", config.index, row, || index)?;
                    (table.place)(&mut region, row)?;
                    let cell =
                        region.witness(|| "one-hot", config.one_hot, row, || one_hot(row))?;
                    let cell = cell.value().copied();

                    // The next row holds the sums with this one.
                    let after = row + 1;
                    count = count + cell;
                    region.witness(|| "count", config.count, after, || count)?;
                    index_sum = index_sum + cell * index;
                    let index_sum =
                        region.witness(|| "index sum", config.digit, after, || index_sum)?;
                    let mut limbs = Vec::with_capacity(OPERAND_LIMBS);
                    for (limb, (sum, &column)) in sums.iter_mut().zip(&config.sums).enumerate() {
                        *sum = *sum + cell * (table.limb)(row, limb);
                        limbs.push(region.witness(|| "limb sum", column, after, || *sum)?);
                    }
                    last = Some((index_sum, limbs));
                }
                let (index_sum, limbs) = last.ok_or(Error::Synthesis)?;
                // The index of the selected point is the digit.
                region.constrain_equal(index_sum.cell(), digit.cell())?;
                config.end.enable(&mut region, table.points)?;
                Ok(limbs)
            },
        )?;
        let mut limbs = limbs.into_iter();
        let coordinates = array::from_fn(|_| {
            ForeignValue::from_limbs(array::from_fn(|_| limbs.next().expect("every limb")))
        });
        Ok(EdwardsOperand(coordinates))
    }

    /// The product of a point by the scalar with the given digits of [`VARIABLE_WINDOW`]
    /// bits, least significant first.
    pub fn mul(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        base: &EdwardsPoint,
        digits: &[Cell],
    ) -> Result<EdwardsPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.edwards.mul"));
        // The multiples of the base by each digit, from doubles where there is one.
        let operand = self.operand(layouter.namespace(|| "base"), base)?;
        let mut table = vec![self.identity.clone(), operand.clone()];
        let mut multiples = vec![base.clone()];
        for multiple in 2..VARIABLE_POINTS {
            let mut layouter = layouter.namespace(|| format!("multiple {multiple}"));
            let point = if multiple % 2 == 0 {
                self.double(
                    layouter.namespace(|| "double"),
                    &multiples[multiple / 2 - 1],
                )?
            } else {
                self.add(
                    layouter.namespace(|| "add"),
                    &multiples[multiple - 2],
                    &operand,
                )?
            };
            table.push(self.operand(layouter.namespace(|| "operand"), &point)?);
            multiples.push(point);
        }
        let limbs: Vec<Vec<&Cell>> = table.iter().map(|point| point.limbs().collect()).collect();

        let mut digits = digits.iter().rev();
        let first = digits.next().ok_or(Error::Synthesis)?;
        let first = self.select_multiple(layouter.namespace(|| "first digit"), &limbs, first)?;
        let mut sum = first.point();
        for digit in digits {
            for _ in 0..VARIABLE_WINDOW {
                sum = self.double(layouter.namespace(|| "double"), &sum)?;
            }
            let term = self.select_multiple(layouter.namespace(|| "digit"), &limbs, digit)?;
            sum = self.add(layouter.namespace(|| "add"), &sum, &term)?;
        }
        Ok(sum)
    }

    /// Select the point of `digit` in a table of witnessed points, given by their limbs.
    fn select_multiple(
        &self,
        layouter: impl Layouter<pallas::Base>,
        limbs: &[Vec<&Cell>],
        digit: &Cell,
    ) -> Result<EdwardsOperand, Error> {
        let table = Table {
            selection: self.config.variable,
            points: VARIABLE_POINTS,
            limb: &|point, limb| limbs[point][limb].value().copied(),
            place: &|region, row| {
                for (limb, &column) in limbs[row].iter().zip(&self.config.table) {
                    limb.copy_advice(|| "table", region, column, row)?;
                }
                Ok(())
            },
        };
        self.select(layouter, digit, table)
    }

    /// The sum of the points that each digit, of [`FIXED_WINDOW`] bits, selects from its
    /// window.
    pub fn fixed_sum(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        windows: &[FixedWindow],
        digits: &[Cell],
    ) -> Result<EdwardsPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("utilities.edwards.fixed_sum"));
        if windows.len() != digits.len() {
            return Err(Error::Synthesis);
        }
        let mut sum: Option<EdwardsPoint> = None;
        for (window, digit) in windows.iter().zip(digits) {
            let table = Table {
                selection: self.config.fixed,
                points: FIXED_POINTS,
                limb: &|point, limb| Value::known(window.0[point][limb]),
                place: &|region, row| {
                    for (&column, &point) in self.config.points.iter().zip(&window.0[row]) {
                        region.assign_fixed(|| "point", column, row, || Value::known(point))?;
                    }
                    Ok(())
                },
            };
            let term = self.select(layouter.namespace(|| "window"), digit, table)?;
            sum = Some(match sum {
                Some(sum) => self.add(layouter.namespace(|| "add"), &sum, &term)?,
                None => term.point(),
            });
        }
        sum.ok_or(Error::Synthesis)
    }
}

#[cfg(test)]
mod tests {
    use ff::Field;
    use group::{Curve, Group};
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::{FailureLocation, MockProver, VerifyFailure},
        plonk::Circuit,
    };
    use jubjub::{AffinePoint, ExtendedPoint, Fq, Fr};

    use super::*;
    use crate::utilities::foreign_field::tests::{only_copies_refuse, stale};

    const ROW_LOG: u32 = 13;

    fn d() -> Fq {
        -(Fq::from(10240) * Fq::from(10241).invert().unwrap())
    }

    /// A point of the curve that is not in its subgroup of prime order, and whose order
    /// is above the cofactor, so that every digit of a scalar counts.
    fn base() -> AffinePoint {
        (0u8..)
            .find_map(|byte| {
                let point = AffinePoint::from_bytes([byte; 32]).into_option()?;
                (!bool::from(point.is_torsion_free() | point.is_small_order())).then_some(point)
            })
            .unwrap()
    }

    /// The scalar with the given digits, least significant first.
    fn scalar(digits: &[u8], window: usize) -> Fr {
        let radix = Fr::from(1 << window);
        digits.iter().rev().fold(Fr::ZERO, |sum, &digit| {
            sum * radix + Fr::from(u64::from(digit))
        })
    }

    /// The windows of a multiplication of the generator by a scalar of `count` digits.
    fn windows(count: usize) -> Vec<FixedWindow> {
        let mut base = ExtendedPoint::generator();
        (0..count)
            .map(|_| {
                let mut points = Vec::with_capacity(FIXED_POINTS);
                let mut point = ExtendedPoint::identity();
                for _ in 0..FIXED_POINTS {
                    let affine = point.to_affine();
                    points.push((affine.get_u(), affine.get_v()));
                    point += base;
                }
                base = point;
                FixedWindow::new(d(), &points)
            })
            .collect()
    }

    /// Witness `digits` in a column with equality.
    fn digits(
        config: &EdwardsConfig<Fq>,
        layouter: &mut impl Layouter<pallas::Base>,
        digits: &[u8],
    ) -> Result<Vec<Cell>, Error> {
        layouter.assign_region(
            || "digits",
            |mut region| {
                (0..digits.len())
                    .map(|row| {
                        let digit = || Value::known(pallas::Base::from(u64::from(digits[row])));
                        region.witness(|| "digit", config.one_hot, row, digit)
                    })
                    .collect()
            },
        )
    }

    /// Computes `[variable] base() + [fixed] generator`, and checks that its coordinates
    /// are those field elements of `expected`, if there is one.
    #[derive(Clone)]
    struct Multiply {
        variable: Vec<u8>,
        fixed: Vec<u8>,
        expected: Option<AffinePoint>,
    }

    impl Multiply {
        fn new(variable: &[u8], fixed: &[u8]) -> Self {
            let expected = ExtendedPoint::from(base()) * scalar(variable, VARIABLE_WINDOW)
                + ExtendedPoint::generator() * scalar(fixed, FIXED_WINDOW);
            Self {
                variable: variable.to_vec(),
                fixed: fixed.to_vec(),
                expected: Some(expected.to_affine()),
            }
        }
    }

    impl Circuit<pallas::Base> for Multiply {
        type Config = EdwardsConfig<Fq>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            EdwardsConfig::configure(meta, d())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let edwards = config.load(layouter.namespace(|| "constants"))?;
            let mut coordinate = |value: Fq| {
                edwards.coordinate(layouter.namespace(|| "coordinate"), Value::known(value))
            };
            let (u, v) = (coordinate(base().get_u())?, coordinate(base().get_v())?);
            let base = edwards.point(layouter.namespace(|| "base"), u, v)?;
            let variable = digits(&config, &mut layouter, &self.variable)?;
            let product = edwards.mul(layouter.namespace(|| "product"), &base, &variable)?;
            let fixed = digits(&config, &mut layouter, &self.fixed)?;
            let fixed = edwards.fixed_sum(
                layouter.namespace(|| "fixed sum"),
                &windows(self.fixed.len()),
                &fixed,
            )?;
            let fixed = edwards.operand(layouter.namespace(|| "operand"), &fixed)?;
            let sum = edwards.add(layouter.namespace(|| "sum"), &product, &fixed)?;
            let expected = self.expected.map(|point| [point.get_u(), point.get_v()]);
            for (index, value) in [sum.u(), sum.v()].into_iter().enumerate() {
                let canonical = edwards.canonical(layouter.namespace(|| "canonical"), value)?;
                let Some(expected) = expected.map(|expected| expected[index]) else {
                    continue;
                };
                let expected = config
                    .field
                    .constant(layouter.namespace(|| "expected"), &integer(&expected))?;
                layouter.assign_region(
                    || "as expected",
                    |mut region| {
                        for (limb, expected) in canonical.limbs().iter().zip(expected.limbs()) {
                            region.constrain_equal(limb.cell(), expected.cell())?;
                        }
                        Ok(())
                    },
                )?;
            }
            Ok(())
        }
    }

    #[test]
    fn products_agree_with_jubjub() {
        for (variable, fixed) in [(&[3, 15, 0, 9][..], &[63, 5][..]), (&[0, 0], &[0])] {
            let circuit = Multiply::new(variable, fixed);
            MockProver::run(ROW_LOG, &circuit, vec![])
                .unwrap()
                .assert_satisfied();
            let mut wrong = circuit.clone();
            wrong.expected = wrong
                .expected
                .map(|point| (ExtendedPoint::from(point) + base()).to_affine());
            assert!(MockProver::run(ROW_LOG, &wrong, vec![])
                .unwrap()
                .verify()
                .is_err());
        }
    }

    #[cfg(feature = "test-dependencies")]
    #[test]
    fn rejects_lies_about_product_intermediates() {
        use crate::utilities::rigidity;

        let circuit = Multiply {
            expected: None,
            ..Multiply::new(&[9, 6], &[5, 44])
        };
        // Only the digits, the circuit's private input, may change, and the cells before
        // the first sums, which no constraint reads. Every computed value is pinned.
        assert_eq!(
            rigidity::sweep(ROW_LOG, &circuit, &[], rigidity::LIES_PER_SITE),
            rigidity::expected(&[
                ("carry", false),
                ("count", false),
                ("digit", true),
                ("foreign limb", false),
                ("index sum", false),
                ("limb sum", false),
                ("one-hot", false),
                ("quotient", false),
                ("start", true),
            ]),
        );
    }

    #[test]
    #[should_panic(expected = "a point of the curve")]
    fn a_window_takes_points_of_the_curve() {
        FixedWindow::new(d(), &[(Fq::ONE, Fq::ONE)]);
    }

    #[test]
    #[should_panic(expected = "a complete addition law")]
    fn a_curve_without_a_complete_addition_law_is_refused() {
        EdwardsConfig::configure(&mut ConstraintSystem::default(), Fq::from(4));
    }

    /// A selection in the first window of the generator, with the cells of the points in
    /// `added` holding 1 and that of `taken` holding -1.
    #[derive(Clone)]
    struct ForgedSelection {
        added: Vec<usize>,
        taken: Option<usize>,
    }

    impl ForgedSelection {
        const DIGIT: u8 = 9;
    }

    impl Circuit<pallas::Base> for ForgedSelection {
        type Config = EdwardsConfig<Fq>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            EdwardsConfig::configure(meta, d())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let edwards = config.load(layouter.namespace(|| "constants"))?;
            let digit = digits(&config, &mut layouter, &[Self::DIGIT])?;
            let window = &windows(1)[0];
            let table = Table {
                selection: config.fixed,
                points: FIXED_POINTS,
                limb: &|point, limb| Value::known(window.0[point][limb]),
                place: &|region, row| {
                    for (&column, &point) in config.points.iter().zip(&window.0[row]) {
                        region.assign_fixed(|| "point", column, row, || Value::known(point))?;
                    }
                    Ok(())
                },
            };
            let one_hot = |point: usize| {
                Value::known(if self.added.contains(&point) {
                    pallas::Base::ONE
                } else if self.taken == Some(point) {
                    -pallas::Base::ONE
                } else {
                    pallas::Base::ZERO
                })
            };
            edwards.select_with(layouter, &digit[0], table, &one_hot)?;
            Ok(())
        }
    }

    /// Each check of a selection refuses cells that the others accept:
    ///
    /// - Two cells hold 1 and a third holds -1. Their indices add up to the digit and their
    ///   count is one, and only the check that each cell is a bit is off.
    /// - The cells of the digit and of the identity, whose index is zero, both hold 1. Only
    ///   the count is off.
    /// - Only the cell of another digit holds 1, and only the copy of the digit is off.
    #[test]
    fn each_check_of_a_selection_is_needed() {
        let digit = usize::from(ForgedSelection::DIGIT);
        let run = |added: &[usize], taken| {
            let added = added.to_vec();
            MockProver::run(ROW_LOG, &ForgedSelection { added, taken }, vec![])
                .unwrap()
                .verify()
        };
        assert_eq!(run(&[digit], None), Ok(()));
        for (added, taken, gate) in [
            (&[2, 11][..], Some(4), "select a fixed point"),
            (&[0, digit], None, "one point is selected"),
        ] {
            let failures = run(added, taken).unwrap_err();
            let [VerifyFailure::ConstraintNotSatisfied { constraint, .. }] = &failures[..] else {
                panic!("one check refuses: {failures:?}");
            };
            assert!(constraint.to_string().contains(gate), "{constraint}");
        }
        assert!(only_copies_refuse(run(&[6], None)));
    }

    /// A selection from a table of cells, where a [`stale`] cell stands for the given limb
    /// of the selected point.
    #[derive(Clone)]
    struct SelectedCells {
        stale: Option<usize>,
    }

    impl Circuit<pallas::Base> for SelectedCells {
        type Config = EdwardsConfig<Fq>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            EdwardsConfig::configure(meta, d())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let edwards = config.load(layouter.namespace(|| "constants"))?;
            let digit = digits(&config, &mut layouter, &[ForgedSelection::DIGIT])?;
            let mut cells = layouter.assign_region(
                || "table",
                |mut region| {
                    let mut value = pallas::Base::ZERO;
                    let mut limb = |point, column| {
                        value += pallas::Base::ONE;
                        region.assign_advice(|| "limb", column, point, || Value::known(value))
                    };
                    (0..VARIABLE_POINTS)
                        .map(|point| config.table.iter().map(|&c| limb(point, c)).collect())
                        .collect::<Result<Vec<Vec<Cell>>, Error>>()
                },
            )?;
            if let Some(limb) = self.stale {
                let cell = &mut cells[usize::from(ForgedSelection::DIGIT)][limb];
                *cell = stale(&mut layouter, config.count, cell.value().copied())?;
            }
            let limbs: Vec<Vec<&Cell>> = cells.iter().map(|point| point.iter().collect()).collect();
            edwards.select_multiple(layouter, &limbs, &digit[0])?;
            Ok(())
        }
    }

    #[test]
    fn a_selection_is_bound_to_the_cells_of_its_table() {
        let run = |stale| {
            MockProver::run(ROW_LOG, &SelectedCells { stale }, vec![])
                .unwrap()
                .verify()
        };
        assert_eq!(run(None), Ok(()));
        for limb in 0..OPERAND_LIMBS {
            assert!(only_copies_refuse(run(Some(limb))), "{limb}");
        }
    }

    /// A step of the chip, with the values that a prover gives it in place of its own.
    #[derive(Clone, Copy, Debug)]
    enum Step {
        /// [`Edwards::point`] of a pair, with values for `u v` and `d u v`.
        Point((Fq, Fq), [Fq; 2]),
        /// [`Edwards::double`] of [`base`], with values for `w` and the coordinates.
        Double([Fq; 3]),
        /// [`Edwards::add`] of [`base`] and the generator, with values for `x`, `y`, `c`
        /// and the coordinates.
        Sum([Fq; 5]),
    }

    impl Circuit<pallas::Base> for Step {
        type Config = EdwardsConfig<Fq>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            *self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            EdwardsConfig::configure(meta, d())
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let edwards = config.load(layouter.namespace(|| "constants"))?;
            let mut coordinates = |(u, v): (Fq, Fq)| -> Result<_, Error> {
                let mut coordinate = |value| {
                    edwards.coordinate(layouter.namespace(|| "coordinate"), Value::known(value))
                };
                Ok((coordinate(u)?, coordinate(v)?))
            };
            match *self {
                Self::Point(pair, products) => {
                    let (u, v) = coordinates(pair)?;
                    edwards.point_with(layouter, u, v, Value::known(products))?;
                }
                Self::Double(values) => {
                    let (u, v) = coordinates(pair(base()))?;
                    let point = edwards.point(layouter.namespace(|| "point"), u, v)?;
                    edwards.double_with(layouter, &point, Value::known(values))?;
                }
                Self::Sum(values) => {
                    let (u1, v1) = coordinates(pair(base()))?;
                    let (u2, v2) = coordinates(pair(ExtendedPoint::generator().to_affine()))?;
                    let point = edwards.point(layouter.namespace(|| "point"), u1, v1)?;
                    let other = edwards.point(layouter.namespace(|| "other"), u2, v2)?;
                    let other = edwards.operand(layouter.namespace(|| "operand"), &other)?;
                    edwards.add_with(layouter, &point, &other, Value::known(values))?;
                }
            }
            Ok(())
        }
    }

    /// The coordinates of a point.
    fn pair(point: AffinePoint) -> (Fq, Fq) {
        (point.get_u(), point.get_v())
    }

    /// Checks that the constraints accept `honest`, and that one congruence refuses
    /// `forged`.
    fn only_a_congruence_refuses(honest: Step, forged: Step) {
        let run = |step: &Step| MockProver::run(ROW_LOG, step, vec![]).unwrap().verify();
        assert_eq!(run(&honest), Ok(()));
        let mut congruences = Vec::new();
        for failure in run(&forged).unwrap_err() {
            let VerifyFailure::ConstraintNotSatisfied {
                location: FailureLocation::InRegion { region, .. },
                ..
            } = failure
            else {
                panic!("a congruence refuses: {failure:?}");
            };
            if !congruences.contains(&region) {
                congruences.push(region);
            }
        }
        assert_eq!(congruences.len(), 1, "{forged:?}");
    }

    /// Each congruence of a point refuses values that the others accept:
    ///
    /// - a pair off the curve, with its own products: the curve equation refuses it;
    /// - a pair off the curve, with a `d u v` for which the curve equation holds: the
    ///   congruence of `d u v` refuses it;
    /// - a pair off the curve, with a `t` for `u v` such that `d t^2 = v^2 - u^2 - 1`, so
    ///   that the other two hold: the congruence of `u v` refuses it.
    #[test]
    fn each_congruence_of_a_point_is_needed() {
        let (u, v) = pair(base());
        // `d u^2 v^2` on the curve.
        let rest = |v: Fq| v.square() - u.square() - Fq::ONE;
        let honest = Step::Point((u, v), [u * v, d() * u * v]);

        let (off, t) = (1..)
            .find_map(|step: u64| {
                let off = v + Fq::from(step);
                let t = Option::<Fq>::from((rest(off) * d().invert().unwrap()).sqrt())?;
                (t.square() != (u * off).square()).then_some((off, t))
            })
            .unwrap();
        let uv = u * off;
        for products in [
            [uv, d() * uv],
            [uv, rest(off) * uv.invert().unwrap()],
            [t, d() * t],
        ] {
            only_a_congruence_refuses(honest, Step::Point((u, off), products));
        }
    }

    /// Each congruence of a double and of a sum refuses the value that it defines if that
    /// is one more, with the later values that follow from it.
    #[test]
    fn each_congruence_of_a_step_is_needed() {
        let more = |forged: bool| Fq::from(u64::from(forged));
        let (u1, v1) = pair(base());
        let double = |forged: Option<usize>| {
            let more = |index| more(forged == Some(index));
            let w = v1.square() - u1.square() + more(0);
            let u = u1.double() * v1 * w.invert().unwrap() + more(1);
            let v = (v1.square() + u1.square()) * (Fq::from(2) - w).invert().unwrap() + more(2);
            Step::Double([w, u, v])
        };
        for index in 0..3 {
            only_a_congruence_refuses(double(None), double(Some(index)));
        }

        let (u2, v2) = pair(ExtendedPoint::generator().to_affine());
        let sum = |forged: Option<usize>| {
            let more = |index| more(forged == Some(index));
            let (x, y) = (d() * u1 * u2 + more(0), v1 * v2 + more(1));
            let c = x * y + more(2);
            let u = (u1 * v2 + v1 * u2) * (Fq::ONE + c).invert().unwrap() + more(3);
            let v = (y + u1 * u2) * (Fq::ONE - c).invert().unwrap() + more(4);
            Step::Sum([x, y, c, u, v])
        };
        for index in 0..5 {
            only_a_congruence_refuses(sum(None), sum(Some(index)));
        }
    }
}
