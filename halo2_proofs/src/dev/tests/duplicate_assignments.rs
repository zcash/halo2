use pasta_curves::Fp;

use super::{MockProver, VerifyFailure};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{Advice, Any, Circuit, Column, ConstraintSystem, Error, Fixed, Selector, TableColumn},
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
    ];

    assert_eq!(failures.len(), expected.len(), "{failures:#?}");
    assert!(failures
        .iter()
        .all(|failure| matches!(failure, VerifyFailure::CellAssignedMultipleTimes { .. })));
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
        &|| "second writer".to_owned(),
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
        Err(vec![VerifyFailure::CellAssignedInMultipleRegions {
            first_region: (0, "valid cell use".to_owned()).into(),
            other_region: (1, "valid cell use".to_owned()).into(),
            column: column.into(),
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
