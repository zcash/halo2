//! The layouter that `MockProver` checks a circuit with when the circuit has
//! segments of a binary circuit.
//!
//! A backend that supports binary circuits uses no floor planner: a region has
//! offsets, and no rows. So this layouter does not consult the floor planner of
//! the circuit. It gives each region rows of its own, far enough from the rows
//! of every other region that no gate of one region reads a cell of another,
//! and so states nothing about a region but what the region states itself.
//!
//! It does not run the body of a segment, as a prover does not: the pass as
//! proving that collected the segments of the circuit (see
//! [`SegmentRequests`]) has the slots of each output, and the value of each
//! cell that is assigned from bits.

use std::{any, fmt, marker::PhantomData};

use ff::Field;

use super::{
    binary::{Segment, SegmentBits, SegmentInputs, SegmentOutputs, WordAdditions},
    footprint::SegmentRequests,
    layouter::RegionLayouter,
    table_layouter::{compute_table_lengths, SimpleTableLayouter},
    Cell, CellAnnotation, CompositeAnnotation, Layouter, NamespaceAnnotation, Region,
    RegionAnnotation, RegionIndex, SelectorAnnotation, Table, TableLayouter, Value, ValueType,
};
use crate::plonk::{
    Advice, Assigned, Assignment, Column, ConstraintSystem, Error, Fixed, Instance, Selector,
    TableColumn,
};

/// The number of rows to leave between two regions so that no gate, read at a
/// row of one, reads a row of the other.
pub(crate) fn region_gap<F: Field>(cs: &ConstraintSystem<F>) -> usize {
    let rotations = || {
        cs.advice_queries
            .iter()
            .map(|(_, rotation)| rotation.0)
            .chain(cs.fixed_queries.iter().map(|(_, rotation)| rotation.0))
            .chain(cs.instance_queries.iter().map(|(_, rotation)| rotation.0))
    };
    let forward = rotations().max().map_or(0, |rotation| rotation.max(0));
    let backward = rotations().min().map_or(0, |rotation| rotation.min(0));
    forward.abs_diff(backward) as usize
}

pub(crate) struct SegmentLayouter<'a, F: Field, CS: Assignment<F> + 'a> {
    cs: &'a mut CS,
    constants: Vec<Column<Fixed>>,
    /// The first row of each region.
    regions: &'a mut Vec<usize>,
    /// The first row that nothing has been placed on or near.
    next_row: usize,
    gap: usize,
    table_columns: Vec<TableColumn>,
    /// The segments that the pass as proving collected.
    segments: &'a SegmentRequests,
    /// The number of segments that the circuit has opened.
    opened: usize,
    _marker: PhantomData<F>,
}

impl<'a, F: Field, CS: Assignment<F> + 'a> SegmentLayouter<'a, F, CS> {
    /// A layouter that leaves `gap` rows between regions (see [`region_gap`]),
    /// and pushes the first row of each region to `regions`. `segments` is what
    /// a pass as proving collected of the same circuit.
    pub(crate) fn new(
        cs: &'a mut CS,
        constants: Vec<Column<Fixed>>,
        gap: usize,
        segments: &'a SegmentRequests,
        regions: &'a mut Vec<usize>,
    ) -> Self {
        Self {
            cs,
            constants,
            regions,
            next_row: 0,
            gap,
            table_columns: vec![],
            segments,
            opened: 0,
            _marker: PhantomData,
        }
    }

    fn row(&self, cell: Cell) -> usize {
        self.regions[*cell.region_index] + cell.row_offset
    }
}

impl<'a, F: Field, CS: Assignment<F> + 'a> Layouter<F> for SegmentLayouter<'a, F, CS> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let region_index: RegionIndex = self.regions.len().into();
        self.regions.push(self.next_row);

        self.cs.enter_region(name);
        let mut region = SegmentLayouterRegion {
            layouter: self,
            region_index,
            constants: vec![],
            height: 0,
        };
        let result = assignment((&mut region as &mut dyn RegionLayouter<F>).into())?;
        let (constants, height) = (region.constants, region.height);
        self.cs.exit_region();
        self.next_row += height + self.gap;

        // A constant is a fixed cell that no region owns, on a row of its own.
        if !constants.is_empty() {
            let column = *self
                .constants
                .first()
                .ok_or(Error::NotEnoughColumnsForConstants)?;
            for (constant, advice) in constants {
                self.cs.assign_fixed(
                    || format!("Constant({:?})", constant.evaluate()),
                    column,
                    self.next_row,
                    || Value::known(constant),
                )?;
                self.cs.copy(
                    column.into(),
                    self.next_row,
                    advice.column,
                    self.row(advice),
                )?;
                self.next_row += 1;
            }
            self.next_row += self.gap;
        }

        Ok(result)
    }

    fn assign_table<A, N, NR>(&mut self, name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.cs.enter_region(name);
        let mut table = SimpleTableLayouter::new(self.cs, &self.table_columns);
        assignment((&mut table as &mut dyn TableLayouter<F>).into())?;
        let default_and_assigned = table.default_and_assigned;
        self.cs.exit_region();

        let first_unused = compute_table_lengths(&default_and_assigned)?;
        self.table_columns
            .extend(default_and_assigned.keys().copied());
        for (column, (default, _)) in default_and_assigned {
            // Every column of the table has an assigned cell, and so a default.
            let default = default.ok_or(Error::Synthesis)?;
            self.cs
                .fill_from_row(column.inner(), first_unused, default)?;
        }
        Ok(())
    }

    fn assign_segment<I, O, A, N, NR>(
        &mut self,
        _name: N,
        _word_additions: WordAdditions,
        _inputs: I,
        _assignment: A,
    ) -> Result<O::Handles, Error>
    where
        I: SegmentInputs<F>,
        O: SegmentOutputs,
        A: FnMut(Segment<'_>, I::Bits) -> Result<O, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        // This pass is one as proving, so it opens the segments that the
        // collecting pass as proving did.
        let index = self.opened;
        let segment = self
            .segments
            .footprints()
            .get(index)
            .ok_or(Error::Synthesis)?;
        self.opened += 1;
        let mut slots = segment.outputs.iter();
        let mut kept = segment.returned.iter().map(|&(width, placed)| {
            if placed {
                let slots = slots.next().expect("each placed output has its slots");
                SegmentBits::kept(index, slots.clone())
            } else {
                SegmentBits::kept_passed(index, width)
            }
        });
        O::handles(&mut kept)
    }

    fn constrain_instance(
        &mut self,
        cell: Cell,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<(), Error> {
        self.cs
            .copy(cell.column, self.row(cell), instance.into(), row)
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        self.cs.push_namespace(name_fn)
    }

    fn pop_namespace(&mut self, gadget_name: Option<String>) {
        self.cs.pop_namespace(gadget_name)
    }
}

struct SegmentLayouterRegion<'r, 'a, F: Field, CS: Assignment<F> + 'a> {
    layouter: &'r mut SegmentLayouter<'a, F, CS>,
    region_index: RegionIndex,
    constants: Vec<(Assigned<F>, Cell)>,
    /// One more than the largest offset that the region has assigned or enabled
    /// a selector at.
    height: usize,
}

impl<'r, 'a, F: Field, CS: Assignment<F> + 'a> fmt::Debug for SegmentLayouterRegion<'r, 'a, F, CS> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegmentLayouterRegion")
            .field("region_index", &self.region_index)
            .finish_non_exhaustive()
    }
}

impl<'r, 'a, F: Field, CS: Assignment<F> + 'a> SegmentLayouterRegion<'r, 'a, F, CS> {
    /// The row of an offset of this region, which the region now extends to.
    fn row(&mut self, offset: usize) -> Result<usize, Error> {
        self.height = self
            .height
            .max(offset.checked_add(1).ok_or(Error::BoundsFailure)?);
        self.layouter.regions[*self.region_index]
            .checked_add(offset)
            .ok_or(Error::BoundsFailure)
    }
}

impl<'r, 'a, F: Field, CS: Assignment<F> + 'a> RegionLayouter<F>
    for SegmentLayouterRegion<'r, 'a, F, CS>
{
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        let row = self.row(offset)?;
        self.layouter.cs.enable_selector(annotation, selector, row)
    }

    fn composite_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CompositeAnnotation + 'ann> + 'v),
        value_type: ValueType,
        cells: &[(Column<Advice>, usize)],
        replace: &mut dyn FnMut(&dyn any::Any) -> bool,
    ) {
        let cells: Vec<_> = cells
            .iter()
            .map(|&(column, offset)| Cell {
                region_index: self.region_index,
                row_offset: offset,
                column: column.into(),
            })
            .collect();
        self.layouter
            .cs
            .composite_advice(annotation, value_type, &cells, replace)
    }

    fn replaces_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        value_type: ValueType,
    ) -> Option<&'v dyn any::Any> {
        let cell = Cell {
            region_index: self.region_index,
            row_offset: offset,
            column: column.into(),
        };
        self.layouter
            .cs
            .replaces_advice(annotation, cell, value_type)
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        let cell = Cell {
            region_index: self.region_index,
            row_offset: offset,
            column: column.into(),
        };
        let row = self.row(offset)?;
        self.layouter
            .cs
            .assign_advice(annotation, column, row, to, cell, copied_from)?;
        Ok(cell)
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        constant: Assigned<F>,
    ) -> Result<Cell, Error> {
        let advice = self.assign_advice(
            annotation,
            column,
            offset,
            &mut || Value::known(constant),
            None,
        )?;
        self.constrain_constant(advice, constant)?;
        Ok(advice)
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.layouter.cs.query_instance(instance, row)?;
        let cell =
            self.assign_advice(annotation, advice, offset, &mut || value.to_field(), None)?;
        let advice_row = self.layouter.row(cell);
        self.layouter
            .cs
            .copy(cell.column, advice_row, instance.into(), row)?;
        Ok((cell, value))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        self.layouter.cs.query_instance(instance, row)
    }

    fn assign_advice_from_word<'v, 'ann>(
        &mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        advice: Column<Advice>,
        offset: usize,
        bits: &SegmentBits,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.layouter.segments.value(bits)?;
        // A segment that is not the segment that the key has in its place has
        // no bits, and is reported as that. Its cells are assigned zero, so
        // that each region is placed as the circuit requested it.
        let held = if self.layouter.segments.is_not_of_key(bits.segment()) {
            Value::known(F::ZERO)
        } else {
            value
        };
        let cell = self.assign_advice(annotation, advice, offset, &mut || held.to_field(), None)?;
        Ok((cell, value))
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        let row = self.row(offset)?;
        self.layouter.cs.assign_fixed(annotation, column, row, to)?;
        Ok(Cell {
            region_index: self.region_index,
            row_offset: offset,
            column: column.into(),
        })
    }

    fn constrain_constant(&mut self, cell: Cell, constant: Assigned<F>) -> Result<(), Error> {
        self.constants.push((constant, cell));
        Ok(())
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        let (left_row, right_row) = (self.layouter.row(left), self.layouter.row(right));
        self.layouter
            .cs
            .copy(left.column, left_row, right.column, right_row)
    }
}

#[cfg(test)]
mod tests {
    use pasta_curves::Fp;

    use crate::{
        circuit::{
            binary::{
                self, input, output, placed, AssignedBits, BinaryWire, BitOrder, Segment, Word,
                WordAdditions,
            },
            floor_planner, AssignedCell, Layouter, Value,
        },
        dev::{AdviceSite, FailureLocation, Lie, MockProver, VerifyFailure},
        plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Selector},
        poly::Rotation,
    };

    #[derive(Clone)]
    struct Config {
        operands: Column<Advice>,
        sum: Column<Advice>,
        expected: Column<Advice>,
        check: Selector,
    }

    /// Checks `a + 7 + w` modulo `2^32` against `expected`, with the sum computed
    /// by a segment from a witness cell, a constant cell, and witness bits.
    #[derive(Clone, Default)]
    struct Sum {
        a: Value<u64>,
        w: Value<u32>,
        expected: Value<u64>,
        defect: Option<Defect>,
        /// Whether `a` is assigned as a value that a test can have differ.
        composite: bool,
    }

    /// A way in which the circuit is not sound to use.
    #[derive(Clone, Copy, PartialEq)]
    enum Defect {
        /// Builds a gate more when the value of `a` is known.
        MoreGates,
        /// Builds another gate when the value of `a` is known.
        OtherGate,
        /// Takes fewer bits of `a` when the value of `a` is known.
        NarrowerInput,
        /// Assigns the cell of the sum from another output when the value of
        /// `a` is known.
        OtherOutput,
        /// Assigns a cell from a word of more bits than the field holds.
        WideCell,
        /// Takes a cell as a word of more bits than the capacity of the field.
        WideInput,
    }

    impl Sum {
        fn of(a: u64, w: u32) -> Self {
            Self {
                a: Value::known(a),
                w: Value::known(w),
                expected: Value::known(u64::from((a as u32).wrapping_add(7).wrapping_add(w))),
                defect: None,
                composite: false,
            }
        }
    }

    /// Builds the segment of [`Sum`], which takes `a` as a word of `A` bits, and
    /// returns the sum and its high half.
    fn sum_segment<const A: usize>(
        layouter: &mut impl Layouter<Fp>,
        [a, b]: [&AssignedCell<Fp, Fp>; 2],
        w: Value<u32>,
        defect: Option<Defect>,
    ) -> Result<(AssignedBits<Word<32>>, AssignedBits<Word<16>>), Error> {
        layouter.assign_segment(
            || "sum",
            WordAdditions::default(),
            (
                binary::cell::<A, _>(&|| "a".into(), a),
                binary::cell::<32, _>(&|| "b".into(), b),
                binary::witness::<32>(&|| "w".into(), &|bit| w.map(|w| w >> bit & 1 == 1)),
            ),
            |mut segment, (a, b, w)| {
                let mut a = a.to_bits(BitOrder::LeastSignificantFirst).to_vec();
                a.resize(32, BinaryWire::constant(false));
                let w_bits = w.to_bits(BitOrder::LeastSignificantFirst);
                if defect == Some(Defect::MoreGates) {
                    segment.and(&a[0], &w_bits[0])?;
                }
                // A gate that no output reads, which is a gate of the circuit
                // all the same.
                segment.and(
                    &a[usize::from(defect == Some(Defect::OtherGate))],
                    &w_bits[1],
                )?;
                let a = Word::<32>::from_bits(&a, BitOrder::LeastSignificantFirst)?;
                let sum = segment.add_words(&[&a, &b, &w])?;
                let high = Word::<16>::from_bits(
                    &sum.to_bits(BitOrder::LeastSignificantFirst)[16..],
                    BitOrder::LeastSignificantFirst,
                )?;
                Ok((placed(|| "sum", sum), placed(|| "high", high)))
            },
        )
    }

    impl Circuit<Fp> for Sum {
        type Config = Config;
        // The floor planner of a circuit with segments is not consulted.
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self {
                defect: self.defect,
                ..Self::default()
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            let config = Config {
                operands: meta.advice_column(),
                sum: meta.advice_column(),
                expected: meta.advice_column(),
                check: meta.selector(),
            };
            meta.enable_equality(config.operands);
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            meta.create_gate("the sum is as expected", |meta| {
                let check = meta.query_selector(config.check);
                let sum = meta.query_advice(config.sum, Rotation::cur());
                let expected = meta.query_advice(config.expected, Rotation::cur());
                vec![check * (sum - expected)]
            });
            config
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            let (a, b) = layouter.assign_region(
                || "operands",
                |mut region| {
                    let a = if self.composite {
                        let [a] = region.assign_composite_advice(
                            || "operand",
                            || self.a,
                            [(&|_| "a", config.operands, 0, &|a: &u64, _| Fp::from(*a))],
                        )?;
                        a
                    } else {
                        region.assign_advice(|| "a", config.operands, 0, || self.a.map(Fp::from))?
                    };
                    let b = region.assign_advice_from_constant(
                        || "b",
                        config.operands,
                        1,
                        Fp::from(7),
                    )?;
                    Ok((a, b))
                },
            )?;
            let w = self.w;
            let known = self.a.into_option().is_some();
            let defect = self
                .defect
                .filter(|&defect| known || matches!(defect, Defect::WideCell | Defect::WideInput));
            let (sum, high) = if defect == Some(Defect::NarrowerInput) {
                sum_segment::<16>(&mut layouter, [&a, &b], w, defect)
            } else {
                sum_segment::<32>(&mut layouter, [&a, &b], w, defect)
            }?;
            if defect == Some(Defect::WideInput) {
                layouter.assign_segment(
                    || "wide",
                    WordAdditions::default(),
                    binary::cell::<255, _>(&|| "a".into(), &a),
                    |_, a| Ok(placed(|| "a", a)),
                )?;
            }
            if defect == Some(Defect::WideCell) {
                let wide = layouter.assign_segment(
                    || "wide",
                    WordAdditions::default(),
                    (),
                    |_, ()| Ok(placed(|| "wide", Word::<256>::constant(0)?)),
                )?;
                layouter.assign_region(
                    || "wide",
                    |mut region| region.assign_advice_from_words(|| "wide", config.sum, 0, &wide),
                )?;
            }
            layouter.assign_region(
                || "check",
                |mut region| {
                    config.check.enable(&mut region, 0)?;
                    let sum = if defect == Some(Defect::OtherOutput) {
                        region.assign_advice_from_words(|| "sum", config.sum, 0, &high)
                    } else {
                        region.assign_advice_from_words(|| "sum", config.sum, 0, &sum)
                    }?;
                    debug_assert_eq!(sum.len(), 1);
                    region.assign_advice(
                        || "expected",
                        config.expected,
                        0,
                        || self.expected.map(Fp::from),
                    )?;
                    Ok(())
                },
            )
        }
    }

    /// Checks `4 * a` modulo `2^32` against `expected`: one segment doubles a
    /// witness cell, and another doubles what the first computed, which it is
    /// given as the cell that is assigned from the bits of the first or, if
    /// `passed` is set, as those bits. The segments compute with words.
    #[derive(Clone, Default)]
    struct Quadruple {
        a: Value<u64>,
        expected: Value<u64>,
        passed: bool,
    }

    impl Circuit<Fp> for Quadruple {
        type Config = Config;
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self {
                passed: self.passed,
                ..Self::default()
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            Sum::configure(meta)
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            /// The double of the XOR of `operands`, and that XOR.
            fn double(
                segment: &mut Segment<'_>,
                operands: &[&Word<32>],
            ) -> Result<[Word<32>; 2], Error> {
                let mut operand = operands[0].clone();
                for input in &operands[1..] {
                    operand = operand.xor(input)?;
                }
                Ok([segment.add_words(&[&operand, &operand])?, operand])
            }
            let a = layouter.assign_region(
                || "operand",
                |mut region| {
                    region.assign_advice(|| "a", config.operands, 0, || self.a.map(Fp::from))
                },
            )?;
            let operand = || "operand".into();
            let from_cell = binary::cell::<32, _>(&operand, &a);
            let quadrupled = if self.passed {
                // The first segment returns the double as two outputs without
                // slots whose XOR it is.
                let (masked, mask) = layouter.assign_segment(
                    || "double",
                    WordAdditions::default(),
                    &from_cell,
                    |mut segment, operand| {
                        let [sum, operand] = double(&mut segment, &[&operand])?;
                        let masked = sum.xor(&operand)?;
                        Ok((output(|| "masked", masked), output(|| "mask", operand)))
                    },
                )?;
                layouter.assign_segment(
                    || "double again",
                    WordAdditions::default(),
                    (input(|| "masked", &masked), input(|| "mask", &mask)),
                    |mut segment, (masked, mask)| {
                        let [sum, _] = double(&mut segment, &[&masked, &mask])?;
                        Ok(placed(|| "double", sum))
                    },
                )?
            } else {
                let doubled = |layouter: &mut _, name: &'static str, from_cell| {
                    Layouter::assign_segment(
                        layouter,
                        || name,
                        WordAdditions::default(),
                        from_cell,
                        |mut segment, operand: Word<32>| {
                            let [sum, _] = double(&mut segment, &[&operand])?;
                            Ok(placed(|| "double", sum))
                        },
                    )
                };
                let once = doubled(&mut layouter, "double", &from_cell)?;
                let middle = layouter.assign_region(
                    || "middle",
                    |mut region| {
                        region.assign_advice_from_words(|| "2a", config.operands, 0, &once)
                    },
                )?;
                let from_cell = binary::cell::<32, _>(&operand, &middle[0]);
                doubled(&mut layouter, "double again", &from_cell)?
            };
            layouter.assign_region(
                || "check",
                |mut region| {
                    config.check.enable(&mut region, 0)?;
                    region.assign_advice_from_words(|| "4a", config.sum, 0, &quadrupled)?;
                    region.assign_advice(
                        || "expected",
                        config.expected,
                        0,
                        || self.expected.map(Fp::from),
                    )?;
                    Ok(())
                },
            )
        }
    }

    fn failures<C: Circuit<Fp>>(circuit: &C) -> Vec<VerifyFailure> {
        MockProver::run(5, circuit, vec![])
            .unwrap()
            .verify()
            .err()
            .unwrap_or_default()
    }

    /// A lie about a cell that a segment takes reaches the segment: the binary
    /// circuit computes from the lie, and the cell holds the bits that it was
    /// given.
    #[test]
    fn a_segment_follows_a_lie_about_its_input() {
        let predecessor = |value: &Fp| *value - Fp::from(1);
        let followed = |site: &AdviceSite| Lie::followed(site, predecessor);
        let overridden = |site: &AdviceSite| Lie::overridden(site, predecessor);
        let run = |circuit: &Sum, lie: Option<(&str, &dyn Fn(&AdviceSite) -> Lie)>| {
            let sites = MockProver::advice_sites(8, circuit, vec![]).unwrap();
            // The cell that is assigned from bits and the cell that is bound to a
            // constant are not among them.
            let names: Vec<_> = sites.iter().map(|site| site.annotation()).collect();
            assert_eq!(names, ["a", "expected"]);
            match lie {
                None => MockProver::run(8, circuit, vec![]),
                Some((name, lie)) => {
                    let site = sites.iter().find(|site| site.annotation() == name).unwrap();
                    MockProver::run_with_lies(8, circuit, vec![], &[lie(site)])
                }
            }
            .unwrap()
            .verify()
        };

        // The sum of the replacement of `a`, which no honest witness reaches.
        let lied = Sum {
            expected: Sum::of(4, 9).expected,
            ..Sum::of(5, 9)
        };
        assert!(run(&lied, None).is_err());
        assert_eq!(run(&lied, Some(("a", &followed))), Ok(()));

        // The honest sum, which the lie leaves only the gate to reject.
        let honest = Sum::of(5, 9);
        assert_eq!(run(&honest, None), Ok(()));
        for name in ["a", "expected"] {
            let failures = run(&honest, Some((name, &followed))).unwrap_err();
            assert!(
                matches!(failures[..], [VerifyFailure::ConstraintNotSatisfied { .. }]),
                "{failures:?}",
            );
        }

        // A lie that only the cell holds leaves the segment the bits of the value
        // that the circuit computed, which the cell no longer holds.
        let failures = run(&honest, Some(("a", &overridden))).unwrap_err();
        assert!(
            matches!(failures[..], [VerifyFailure::SegmentInputOutOfRange { .. }]),
            "{failures:?}",
        );
    }

    #[test]
    fn a_segment_follows_a_lie_about_a_value_that_holds_its_input() {
        // The sum of the operand before `a`, which no honest witness reaches.
        let circuit = Sum {
            expected: Sum::of(4, 9).expected,
            composite: true,
            ..Sum::of(5, 9)
        };
        assert!(MockProver::run(8, &circuit, vec![])
            .unwrap()
            .verify()
            .is_err());

        let sites = MockProver::advice_sites(8, &circuit, vec![]).unwrap();
        let names: Vec<_> = sites.iter().map(|site| site.annotation()).collect();
        assert_eq!(names, ["operand", "a", "expected"]);
        let before = Lie::followed(&sites[0], |a: &u64| a - 1);
        let prover = MockProver::run_with_lies(8, &circuit, vec![], &[before]).unwrap();
        assert!(prover.lied());
        assert_eq!(prover.verify(), Ok(()));
    }

    #[test]
    fn a_cell_assigned_from_bits_holds_what_the_segment_computes() {
        assert_eq!(failures(&Sum::of(5, 9)), vec![]);
        assert_eq!(failures(&Sum::of(u64::from(u32::MAX), 9)), vec![]);

        let wrong = Sum {
            expected: Value::known(22),
            ..Sum::of(5, 9)
        };
        assert!(matches!(
            &failures(&wrong)[..],
            [VerifyFailure::ConstraintNotSatisfied { .. }]
        ));
    }

    #[test]
    fn a_segment_reads_a_cell_that_is_assigned_from_the_bits_of_another() {
        for (a, expected) in [(5, 20), (0xc000_0001, 4)] {
            let circuit = Quadruple {
                a: Value::known(a),
                expected: Value::known(expected),
                passed: false,
            };
            assert_eq!(failures(&circuit), vec![]);

            let wrong = Quadruple {
                expected: Value::known(expected + 1),
                ..circuit
            };
            assert!(matches!(
                &failures(&wrong)[..],
                [VerifyFailure::ConstraintNotSatisfied { .. }]
            ));
        }
    }

    #[test]
    fn a_segment_reads_the_bits_of_another_that_it_is_given() {
        for (a, expected) in [(5, 20), (0xc000_0001, 4)] {
            let circuit = Quadruple {
                a: Value::known(a),
                expected: Value::known(expected),
                passed: true,
            };
            assert_eq!(failures(&circuit), vec![]);

            let wrong = Quadruple {
                expected: Value::known(expected + 1),
                ..circuit
            };
            assert!(matches!(
                &failures(&wrong)[..],
                [VerifyFailure::ConstraintNotSatisfied { .. }]
            ));
        }
    }

    /// A circuit whose second segment is given a cell as key generation
    /// synthesizes it, and bits of the first as proving does.
    #[derive(Clone)]
    struct PassedOnlyAsProving(Quadruple);

    impl Circuit<Fp> for PassedOnlyAsProving {
        type Config = Config;
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self(Quadruple::default())
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            Sum::configure(meta)
        }

        fn synthesize(&self, config: Config, layouter: impl Layouter<Fp>) -> Result<(), Error> {
            self.0.synthesize(config, layouter)
        }
    }

    #[test]
    fn a_segment_that_is_given_other_bits_than_the_key_fixes_is_reported() {
        let circuit = PassedOnlyAsProving(Quadruple {
            a: Value::known(5),
            expected: Value::known(20),
            passed: true,
        });
        let failures = failures(&circuit);
        assert!(
            failures.iter().any(|failure| matches!(
                failure,
                VerifyFailure::SegmentShapeMismatch {
                    segment_index: 1,
                    without_witnesses: Some(_),
                    with_witnesses: Some(_),
                }
            )),
            "{failures:?}"
        );
    }

    #[test]
    fn an_input_cell_wider_than_its_input_is_reported() {
        // The segment is given the low 32 bits, so the sum is as expected.
        let failures = failures(&Sum::of((1 << 32) + 5, 9));
        assert!(
            matches!(
                &failures[..],
                [VerifyFailure::SegmentInputOutOfRange {
                    segment_index: 0,
                    segment_name,
                    input,
                    width: 32,
                    location: FailureLocation::InRegion { region, offset: 0 },
                    ..
                }] if segment_name == "sum" && input == "a" && region.to_string().contains("operands")
            ),
            "{failures:?}"
        );
    }

    #[test]
    fn a_segment_that_depends_on_known_values_is_reported() {
        for defect in [
            Defect::MoreGates,
            Defect::OtherGate,
            Defect::NarrowerInput,
            Defect::OtherOutput,
        ] {
            let circuit = Sum {
                defect: Some(defect),
                // What the cell of the sum is assigned as proving.
                expected: Value::known(if defect == Defect::OtherOutput { 0 } else { 21 }),
                ..Sum::of(5, 9)
            };
            let failures = failures(&circuit);
            assert!(
                matches!(
                    failures.first(),
                    Some(VerifyFailure::SegmentShapeMismatch {
                        segment_index: 0,
                        without_witnesses: Some(_),
                        with_witnesses: Some(_),
                    })
                ),
                "{failures:?}"
            );
            // A segment that has other inputs than the key has no bits, so the
            // cell that is assigned from them does not hold the sum.
            let unsatisfied = usize::from(defect == Defect::NarrowerInput);
            assert_eq!(failures.len(), 1 + unsatisfied, "{failures:?}");
            assert!(
                failures[1..]
                    .iter()
                    .all(|failure| matches!(failure, VerifyFailure::ConstraintNotSatisfied { .. })),
                "{failures:?}"
            );
        }
    }

    #[test]
    fn a_cell_takes_no_more_bits_than_the_field_holds() {
        for defect in [Defect::WideCell, Defect::WideInput] {
            let circuit = Sum {
                defect: Some(defect),
                ..Sum::of(5, 9)
            };
            assert!(matches!(
                MockProver::run(5, &circuit, vec![]),
                Err(Error::BinaryCircuit(_))
            ));
        }
    }
}
