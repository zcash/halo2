use std::{cell::Cell as MutableCell, marker::PhantomData, rc::Rc};

use pasta_curves::Fp;

use super::{MockProver, VerifyFailure};
use crate::{
    circuit::{
        floor_planner::V1, layouter::RegionLayouter, layouter::RegionShape, Cell, CellAnnotation,
        Layouter, SimpleFloorPlanner, Value,
    },
    dev::TracingFloorPlanner,
    plonk::{
        Advice, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error, Fixed,
        FloorPlanner, Selector, TableColumn,
    },
    poly::Rotation,
};

#[derive(Clone)]
struct DuplicateAssignmentsConfig {
    advice: Column<Advice>,
    fixed: Column<Fixed>,
    table: TableColumn,
}

struct DuplicateAssignments;

impl Circuit<Fp> for DuplicateAssignments {
    type Config = DuplicateAssignmentsConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        DuplicateAssignmentsConfig {
            advice: meta.advice_column(),
            fixed: meta.fixed_column(),
            table: meta.lookup_table_column(),
        }
    }

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "advice duplicates",
            |mut region| {
                // Interleave same-value and changed-value writes: duplicates need not
                // be consecutive in synthesis order.
                for (row, value) in [(2, 7), (5, 1), (2, 7), (5, 2), (5, 3)] {
                    region.assign_advice(
                        || "advice",
                        config.advice,
                        row,
                        || Value::known(Fp::from(value)),
                    )?;
                }
                Ok(())
            },
        )?;

        layouter.assign_region(
            || "fixed duplicates",
            |mut region| {
                for _ in 0..3 {
                    region.assign_fixed(
                        || "three fixed writes",
                        config.fixed,
                        3,
                        || Value::known(Fp::from(9)),
                    )?;
                }
                Ok(())
            },
        )?;

        layouter.assign_table(
            || "table duplicates",
            |mut table| {
                table.assign_cell(|| "default", config.table, 0, || Value::known(Fp::from(11)))?;
                // Table row zero is reserved for the default value; duplicate a nonzero row.
                for row in 1..4 {
                    table.assign_cell(
                        || "intermediate row",
                        config.table,
                        row,
                        || Value::known(Fp::from(row as u64)),
                    )?;
                }
                for _ in 0..2 {
                    table.assign_cell(
                        || "repeated nonzero row",
                        config.table,
                        4,
                        || Value::known(Fp::from(13)),
                    )?;
                }
                Ok(())
            },
        )
    }
}

#[test]
fn reports_one_failure_per_repeated_coordinate() {
    let prover = MockProver::run(4, &DuplicateAssignments, vec![]).unwrap();
    let failures = prover.verify().unwrap_err();

    let expected = [
        VerifyFailure::CellAssignedMultipleTimes {
            region: (0, "advice duplicates".to_owned()).into(),
            column: Column::new(0, Any::Advice),
            row: 2,
        },
        VerifyFailure::CellAssignedMultipleTimes {
            region: (0, "advice duplicates".to_owned()).into(),
            column: Column::new(0, Any::Advice),
            row: 5,
        },
        VerifyFailure::CellAssignedMultipleTimes {
            region: (1, "fixed duplicates".to_owned()).into(),
            column: Column::new(0, Any::Fixed),
            row: 3,
        },
        VerifyFailure::CellAssignedMultipleTimes {
            region: (2, "table duplicates".to_owned()).into(),
            column: Column::new(1, Any::Fixed),
            row: 4,
        },
        VerifyFailure::TableCellAssignedMultipleTimes {
            table: (0, "table duplicates").into(),
            column: (Any::Fixed, 1).into(),
            offset: 4,
        },
    ];

    assert_eq!(failures.len(), expected.len(), "{failures:#?}");
    for expected in expected {
        assert!(
            failures.contains(&expected),
            "missing {expected:?} in {failures:#?}"
        );
    }
}

#[derive(Clone)]
struct ValidCircuitConfig {
    a: Column<Advice>,
    b: Column<Advice>,
    q: Selector,
}

struct ValidCircuit;

impl Circuit<Fp> for ValidCircuit {
    type Config = ValidCircuitConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let a = meta.advice_column();
        let b = meta.advice_column();
        let q = meta.selector();
        meta.enable_equality(a);
        meta.enable_equality(b);
        meta.create_gate("equal values", |cells| {
            let q = cells.query_selector(q);
            let a = cells.query_advice(a, Rotation::cur());
            let b = cells.query_advice(b, Rotation::cur());
            vec![q * (a - b)]
        });
        ValidCircuitConfig { a, b, q }
    }

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "valid cell use",
            |mut region| {
                config.q.enable(&mut region, 0)?;
                let a = region.assign_advice(|| "a", config.a, 0, || Value::known(Fp::from(5)))?;
                let b = region.assign_advice(|| "b", config.b, 0, || Value::known(Fp::from(5)))?;
                region.constrain_equal(a.cell(), b.cell())
            },
        )
    }
}

#[test]
fn equal_writes_in_different_regions_are_an_error() {
    use crate::plonk::Assignment;

    let mut prover = MockProver::run(4, &ValidCircuit, vec![]).unwrap();
    let column = Column::new(0, Advice);
    // Replay the backend events of a planner that misplaced a second region. Even
    // identical region names, identical values, and an existing equality constraint
    // do not permit two regions to write the same physical cell.
    let cell = crate::circuit::layouter::RegionLayouter::<Fp>::assign_advice(
        &mut crate::circuit::layouter::RegionShape::new(1.into()),
        &|| Box::new("second writer") as Box<dyn CellAnnotation>,
        column,
        0,
        &mut Value::unknown,
        None,
    )
    .unwrap();
    prover.enter_region(|| "valid cell use");
    prover
        .assign_advice(
            || "second writer",
            column,
            0,
            || Value::known(Fp::from(5)),
            cell,
            None,
        )
        .unwrap();
    prover.exit_region();
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionFootprintsOverlap {
            first_region: (0, "valid cell use".to_owned()).into(),
            other_region: (1, "valid cell use".to_owned()).into(),
            column: Column::<Any>::from(column).into(),
            row: 0,
        }])
    );
}

#[test]
fn ordinary_gate_and_equality_cell_use_succeeds() {
    MockProver::run(4, &ValidCircuit, vec![])
        .unwrap()
        .assert_satisfied();
}

#[derive(Clone, Copy, Debug)]
enum CopyCase {
    Unchanged,
    AfterTable,
    OrdinaryLowering,
    Stale,
    Changing,
    PlainSelfEquality,
    DuplicateBefore,
    DuplicateAfter,
    MultipleSources,
    DifferentColumn,
    CrossRegion,
    EqualityDisabled,
    OutOfBounds,
}

struct CopyCircuit<P> {
    case: CopyCase,
    _planner: PhantomData<P>,
}

impl<P> CopyCircuit<P> {
    fn new(case: CopyCase) -> Self {
        Self {
            case,
            _planner: PhantomData,
        }
    }
}

// A cloned assigned value may no longer convert to the value that was written originally.
// This exercises the value check without adding an intervening duplicate assignment.
#[derive(Clone)]
struct ChangingValue(Rc<MutableCell<u64>>);

impl From<&ChangingValue> for Assigned<Fp> {
    fn from(value: &ChangingValue) -> Self {
        Fp::from(value.0.get()).into()
    }
}

impl<P: FloorPlanner> Circuit<Fp> for CopyCircuit<P> {
    type Config = (Column<Advice>, Column<Advice>, Column<Advice>, TableColumn);
    type FloorPlanner = P;

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        meta.enable_equality(advice);
        let other = meta.advice_column();
        meta.enable_equality(other);
        let disabled = meta.advice_column();
        let table = meta.lookup_table_column();
        (advice, other, disabled, table)
    }

    fn without_witnesses(&self) -> Self {
        Self::new(self.case)
    }

    fn synthesize(
        &self,
        (advice, other, disabled, table): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        if matches!(self.case, CopyCase::AfterTable) {
            layouter.assign_table(
                || "table before advice",
                |mut region| {
                    region.assign_cell(|| "table value", table, 0, || Value::known(Fp::from(7)))
                },
            )?;
        }
        let mut previous = None;
        if matches!(self.case, CopyCase::CrossRegion) {
            previous = Some(layouter.assign_region(
                || "source region",
                |mut region| {
                    region.assign_advice(|| "source", advice, 0, || Value::known(Fp::from(7)))
                },
            )?);
        }
        layouter.assign_region(
            || "copy writes",
            |mut region| {
                if matches!(self.case, CopyCase::EqualityDisabled) {
                    let cell = region.assign_advice(
                        || "disabled",
                        disabled,
                        0,
                        || Value::known(Fp::from(7)),
                    )?;
                    cell.copy_advice(|| "self copy", &mut region, disabled, 0)?;
                    return Ok(());
                }
                if matches!(self.case, CopyCase::Changing) {
                    let value = Rc::new(MutableCell::new(7));
                    let cell = region.assign_advice(
                        || "changing value",
                        advice,
                        0,
                        || Value::known(ChangingValue(value.clone())),
                    )?;
                    value.set(8);
                    cell.copy_advice(|| "changed self copy", &mut region, advice, 0)?;
                    return Ok(());
                }
                let row = if matches!(self.case, CopyCase::OutOfBounds) {
                    32
                } else {
                    0
                };
                let cell = region.assign_advice(
                    || "original",
                    advice,
                    row,
                    || Value::known(Fp::from(7)),
                )?;
                match self.case {
                    CopyCase::Unchanged | CopyCase::AfterTable => {
                        // Check multiple self-copies, including one after an unrelated write.
                        let copy = cell.copy_advice(|| "first", &mut region, advice, row)?;
                        region.assign_advice(
                            || "unrelated",
                            advice,
                            1,
                            || Value::known(Fp::from(9)),
                        )?;
                        copy.copy_advice(|| "second", &mut region, advice, row)?;
                        cell.copy_advice(|| "third", &mut region, advice, row)?;
                    }
                    CopyCase::OrdinaryLowering => {
                        for i in 0..3 {
                            let copy = region.assign_advice(
                                || "copy write",
                                advice,
                                row,
                                || cell.value().copied(),
                            )?;
                            region.constrain_equal(copy.cell(), cell.cell())?;
                            if i == 0 {
                                region.assign_advice(
                                    || "unrelated",
                                    advice,
                                    1,
                                    || Value::known(Fp::from(9)),
                                )?;
                            }
                        }
                    }
                    CopyCase::Stale => {
                        region.assign_advice(
                            || "overwrite",
                            advice,
                            row,
                            || Value::known(Fp::from(8)),
                        )?;
                        cell.copy_advice(|| "stale self copy", &mut region, advice, row)?;
                    }
                    CopyCase::PlainSelfEquality => {
                        region.assign_advice(
                            || "plain overwrite",
                            advice,
                            row,
                            || Value::known(Fp::from(7)),
                        )?;
                        region.constrain_equal(cell.cell(), cell.cell())?;
                        region.constrain_equal(cell.cell(), cell.cell())?;
                    }
                    CopyCase::DuplicateBefore => {
                        region.assign_advice(
                            || "plain overwrite",
                            advice,
                            row,
                            || Value::known(Fp::from(7)),
                        )?;
                        for _ in 0..3 {
                            cell.copy_advice(|| "self copy", &mut region, advice, row)?;
                        }
                    }
                    CopyCase::DuplicateAfter => {
                        for _ in 0..3 {
                            cell.copy_advice(|| "self copy", &mut region, advice, row)?;
                        }
                        region.assign_advice(
                            || "plain overwrite",
                            advice,
                            row,
                            || Value::known(Fp::from(7)),
                        )?;
                    }
                    CopyCase::MultipleSources | CopyCase::DifferentColumn => {
                        let source_column = if matches!(self.case, CopyCase::DifferentColumn) {
                            other
                        } else {
                            advice
                        };
                        let source_row = if matches!(self.case, CopyCase::DifferentColumn) {
                            row
                        } else {
                            1
                        };
                        let source = region.assign_advice(
                            || "other source",
                            source_column,
                            source_row,
                            || Value::known(Fp::from(7)),
                        )?;
                        for _ in 0..2 {
                            cell.copy_advice(|| "self copy", &mut region, advice, row)?;
                            source.copy_advice(|| "not self copy", &mut region, advice, row)?;
                        }
                    }
                    CopyCase::CrossRegion => {
                        previous.as_ref().unwrap().copy_advice(
                            || "different region",
                            &mut region,
                            advice,
                            row,
                        )?;
                    }
                    CopyCase::OutOfBounds => {
                        cell.copy_advice(|| "out of bounds", &mut region, advice, row)?;
                    }
                    CopyCase::Changing | CopyCase::EqualityDisabled => unreachable!(),
                }
                Ok(())
            },
        )
    }
}

fn check_copy_cases<P: FloorPlanner>() {
    for (case, writes) in [
        (CopyCase::Unchanged, 1),
        (CopyCase::AfterTable, 1),
        (CopyCase::OrdinaryLowering, 4),
        (CopyCase::Stale, 3),
        (CopyCase::Changing, 2),
        (CopyCase::PlainSelfEquality, 2),
        (CopyCase::DuplicateBefore, 2),
        (CopyCase::DuplicateAfter, 2),
        (CopyCase::MultipleSources, 3),
        (CopyCase::DifferentColumn, 3),
        (CopyCase::CrossRegion, 2),
    ] {
        let prover = MockProver::run(5, &CopyCircuit::<P>::new(case), vec![]).unwrap();
        let region = prover.regions.last().unwrap();
        let coordinate = (Column::new(0, Any::Advice), region.rows.unwrap().0);
        assert_eq!(
            region
                .cells
                .iter()
                .filter(|&&cell| cell == coordinate)
                .count(),
            writes,
            "{case:?} must retain the original coordinate and all non-exempt writes"
        );
        let expected_value = if matches!(case, CopyCase::Changing) {
            8
        } else {
            7
        };
        assert_eq!(
            prover.advice[0][coordinate.1],
            super::super::CellValue::Assigned(Fp::from(expected_value)),
            "{case:?} must preserve the write's value"
        );
        if writes == 1 {
            prover.assert_satisfied();
        } else {
            assert_eq!(
                prover.verify(),
                Err(vec![VerifyFailure::CellAssignedMultipleTimes {
                    region: (prover.regions.len() - 1, "copy writes".to_owned()).into(),
                    column: coordinate.0,
                    row: coordinate.1,
                }]),
                "{case:?}"
            );
        }
    }
}

#[test]
fn explicit_self_copy_requires_unchanged_value_and_same_region() {
    check_copy_cases::<SimpleFloorPlanner>();
    check_copy_cases::<V1>();
    check_copy_cases::<TracingFloorPlanner<SimpleFloorPlanner>>();
    check_copy_cases::<TracingFloorPlanner<V1>>();
}

fn check_copy_errors<P: FloorPlanner>() {
    assert!(matches!(
        MockProver::run(5, &CopyCircuit::<P>::new(CopyCase::EqualityDisabled), vec![]),
        Err(Error::ColumnNotInPermutation(column)) if column == Column::new(2, Any::Advice)
    ));
    assert!(matches!(
        MockProver::run(5, &CopyCircuit::<P>::new(CopyCase::OutOfBounds), vec![]),
        Err(Error::NotEnoughRowsAvailable { current_k: 5 })
    ));
}

#[test]
fn self_copy_preserves_equality_permissions_and_row_bounds() {
    check_copy_errors::<SimpleFloorPlanner>();
    check_copy_errors::<V1>();
    check_copy_errors::<TracingFloorPlanner<SimpleFloorPlanner>>();
    check_copy_errors::<TracingFloorPlanner<V1>>();
}

fn check_self_copy_vk<P: FloorPlanner>() {
    let params = crate::poly::commitment::Params::<pasta_curves::EqAffine>::new(5);
    let explicit =
        crate::plonk::keygen_vk(&params, &CopyCircuit::<P>::new(CopyCase::Unchanged)).unwrap();
    let ordinary =
        crate::plonk::keygen_vk(&params, &CopyCircuit::<P>::new(CopyCase::OrdinaryLowering))
            .unwrap();
    assert_eq!(
        format!("{:#?}", explicit.pinned()),
        format!("{:#?}", ordinary.pinned()),
        "explicit self-copy must retain the ordinary write-and-equality circuit shape"
    );
}

#[test]
fn self_copy_preserves_verifying_key_and_shape() {
    check_self_copy_vk::<SimpleFloorPlanner>();
    check_self_copy_vk::<V1>();
    check_self_copy_vk::<TracingFloorPlanner<SimpleFloorPlanner>>();
    check_self_copy_vk::<TracingFloorPlanner<V1>>();
}

fn logical_cell(region: usize, column: Column<Advice>, offset: usize) -> Cell {
    RegionLayouter::<Fp>::assign_advice(
        &mut RegionShape::new(region.into()),
        &|| Box::new("logical cell") as Box<dyn CellAnnotation>,
        column,
        offset,
        &mut Value::unknown,
        None,
    )
    .unwrap()
}

#[test]
fn self_copy_preserves_bounds_and_missing_value_errors() {
    let mut prover = MockProver::run(
        5,
        &CopyCircuit::<SimpleFloorPlanner>::new(CopyCase::Unchanged),
        vec![],
    )
    .unwrap();
    let advice = Column::new(0, Advice);
    let cell = logical_cell(0, advice, 0);
    assert!(matches!(
        prover.assign_advice(
            || "out of bounds",
            advice,
            32,
            || -> Value<Fp> { panic!("out-of-bounds value must not be evaluated") },
            cell,
            Some(cell),
        ),
        Err(Error::NotEnoughRowsAvailable { current_k: 5 })
    ));
    assert!(matches!(
        prover.assign_advice(
            || "unknown",
            advice,
            0,
            Value::<Fp>::unknown,
            cell,
            Some(cell),
        ),
        Err(Error::Synthesis)
    ));
    let missing = Column::new(9, Advice);
    assert!(matches!(
        prover.assign_advice(
            || "missing column",
            missing,
            0,
            || -> Value<Fp> { panic!("invalid-column value must not be evaluated") },
            logical_cell(0, missing, 0),
            None,
        ),
        Err(Error::BoundsFailure)
    ));
}

#[test]
fn self_copy_does_not_hide_overlapping_region_ownership() {
    let mut prover = MockProver::run(
        5,
        &CopyCircuit::<SimpleFloorPlanner>::new(CopyCase::Unchanged),
        vec![],
    )
    .unwrap();
    let advice = Column::new(0, Advice);
    let cell = logical_cell(1, advice, 0);
    prover.enter_region(|| "overlapping region");
    // Even an explicit self-copy with an unchanged value is this region's first write.
    for _ in 0..2 {
        prover
            .assign_advice(
                || "overlapping self-copy",
                advice,
                0,
                || Value::known(Fp::from(7)),
                cell,
                Some(cell),
            )
            .unwrap();
    }
    prover.exit_region();
    assert_eq!(
        prover.regions[0]
            .cells
            .iter()
            .filter(|&&(column, row)| column == advice.into() && row == 0)
            .count(),
        1
    );
    assert_eq!(prover.regions[1].cells, vec![(advice.into(), 0)]);
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionFootprintsOverlap {
            first_region: (0, "copy writes".to_owned()).into(),
            other_region: (1, "overlapping region".to_owned()).into(),
            column: Column::<Any>::from(advice).into(),
            row: 0,
        }])
    );
}

#[test]
fn copy_from_another_region_at_same_physical_coordinate_is_not_a_self_copy() {
    let mut prover = MockProver::run(
        5,
        &CopyCircuit::<SimpleFloorPlanner>::new(CopyCase::Unchanged),
        vec![],
    )
    .unwrap();
    let advice = Column::new(0, Advice);
    let source = logical_cell(0, advice, 0);
    let destination = logical_cell(1, advice, 0);
    prover.enter_region(|| "overlapping region");
    for _ in 0..2 {
        prover
            .assign_advice(
                || "cross-region copy",
                advice,
                0,
                || Value::known(Fp::from(7)),
                destination,
                Some(source),
            )
            .unwrap();
    }
    prover.exit_region();
    assert_eq!(prover.regions[1].cells, vec![(advice.into(), 0); 2]);
    let failures = prover.verify().unwrap_err();
    assert!(
        failures.contains(&VerifyFailure::CellAssignedMultipleTimes {
            region: (1, "overlapping region".to_owned()).into(),
            column: advice.into(),
            row: 0,
        })
    );
    assert!(failures.contains(&VerifyFailure::RegionFootprintsOverlap {
        first_region: (0, "copy writes".to_owned()).into(),
        other_region: (1, "overlapping region".to_owned()).into(),
        column: Column::<Any>::from(advice).into(),
        row: 0,
    }));
}

struct FixedWrite;

impl Circuit<Fp> for FixedWrite {
    type Config = Column<Fixed>;
    type FloorPlanner = SimpleFloorPlanner;

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        meta.fixed_column()
    }

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn synthesize(
        &self,
        fixed: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "fixed write",
            |mut region| {
                region.assign_fixed(|| "fixed", fixed, 0, || Value::known(Fp::from(5)))?;
                Ok(())
            },
        )
    }
}

#[test]
fn equal_fixed_writes_in_different_regions_are_an_error() {
    let mut prover = MockProver::run(4, &FixedWrite, vec![]).unwrap();
    assert_eq!(prover.verify(), Ok(()));
    let column = Column::new(0, Fixed);
    // Replay the backend events of a planner that misplaced a second region. A fixed
    // cell has one owner as an advice cell does, even when both regions write the
    // same value to it.
    prover.enter_region(|| "second writer");
    prover
        .assign_fixed(|| "second writer", column, 0, || Value::known(Fp::from(5)))
        .unwrap();
    prover.exit_region();
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionFootprintsOverlap {
            first_region: (0, "fixed write".to_owned()).into(),
            other_region: (1, "second writer".to_owned()).into(),
            column: Column::<Any>::from(column).into(),
            row: 0,
        }])
    );
}
