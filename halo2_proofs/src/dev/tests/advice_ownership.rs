use std::marker::PhantomData;

use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, Region, SimpleFloorPlanner, Value},
    dev::{metadata, MockProver, VerifyFailure},
    plonk::{
        Advice, Any, Circuit, Column, ConstraintSystem, Error, Expression, Fixed, FloorPlanner,
        Selector, TableColumn,
    },
    poly::Rotation,
};

#[derive(Clone)]
struct OwnershipConfig {
    rotated: Column<Advice>,
    expected: Column<Advice>,
    selector: Selector,
}

#[derive(Clone, Copy)]
enum OwnershipCase {
    ExplicitZero,
    Missing,
    ForeignNeighbor,
}

struct OwnershipCircuit<P> {
    case: OwnershipCase,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner> Circuit<Fp> for OwnershipCircuit<P> {
    type Config = OwnershipConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            case: self.case,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let rotated = meta.advice_column();
        let expected = meta.advice_column();
        let selector = meta.selector();
        meta.create_gate("owned rotated value", |meta| {
            let q = meta.query_selector(selector);
            let rotated = meta.query_advice(rotated, Rotation(2));
            let expected = meta.query_advice(expected, Rotation::cur());
            vec![q * (rotated - expected)]
        });
        OwnershipConfig {
            rotated,
            expected,
            selector,
        }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        // This region is larger than the consumer under both planners. Moving
        // the consumer away from absolute row zero exercises relative offsets.
        layouter.assign_region(
            || "preceding rows",
            |mut region| {
                for column in [config.rotated, config.expected] {
                    for offset in [0, 4] {
                        region.assign_advice(
                            || "padding",
                            column,
                            offset,
                            || Value::known(Fp::from(0)),
                        )?;
                    }
                }
                Ok(())
            },
        )?;

        layouter.assign_region(
            || "owning region",
            |mut region| {
                config.selector.enable(&mut region, 1)?;
                for offset in [0, 2] {
                    region.assign_advice(
                        || "region boundary",
                        config.rotated,
                        offset,
                        || Value::known(Fp::from(0)),
                    )?;
                }
                let expected = if matches!(self.case, OwnershipCase::ForeignNeighbor) {
                    7
                } else {
                    0
                };
                region.assign_advice(
                    || "expected value",
                    config.expected,
                    1,
                    || Value::known(Fp::from(expected)),
                )?;
                if matches!(self.case, OwnershipCase::ExplicitZero) {
                    region.assign_advice(
                        || "explicit zero",
                        config.rotated,
                        3,
                        || Value::known(Fp::from(0)),
                    )?;
                }
                Ok(())
            },
        )?;

        if matches!(self.case, OwnershipCase::ForeignNeighbor) {
            layouter.assign_region(
                || "foreign neighbor",
                |mut region| {
                    region.assign_advice(
                        || "matching value in another region",
                        config.rotated,
                        0,
                        || Value::known(Fp::from(7)),
                    )?;
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

// A sibling without its own selector still belongs to the same polynomial.
// A separate polynomial in the gate does not inherit this ownership.
#[test]
fn active_polynomial_requires_its_unguarded_sibling() {
    struct Mixed<P>(PhantomData<P>);
    impl<P: FloorPlanner> Circuit<Fp> for Mixed<P> {
        type Config = (Column<Advice>, Selector);
        type FloorPlanner = P;
        fn without_witnesses(&self) -> Self {
            Self(PhantomData)
        }
        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let b = meta.advice_column();
            let independent = meta.advice_column();
            let q = meta.complex_selector();
            meta.create_gate("mixed polynomial", |meta| {
                let q = meta.query_selector(q);
                let a = meta.query_advice(a, Rotation::cur());
                let b = meta.query_advice(b, Rotation::next());
                let c = meta.query_advice(independent, Rotation::cur());
                let masked = (Expression::Constant(Fp::from(1)) - q.clone())
                    * meta.query_advice(independent, Rotation(2));
                vec![q * a + b + masked, c]
            });
            (a, q)
        }
        fn synthesize(
            &self,
            (a, q): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "consumer",
                |mut region| {
                    q.enable(&mut region, 0)?;
                    region.assign_advice(|| "a", a, 0, || Value::known(Fp::from(0)))?;
                    Ok(())
                },
            )
        }
    }
    fn check<P: FloorPlanner>() {
        let failures = MockProver::run(4, &Mixed::<P>(PhantomData), vec![])
            .unwrap()
            .verify()
            .unwrap_err();
        // The ungated terms also touch blinding rows. Isolate the ownership check.
        let missing: Vec<_> = failures
            .into_iter()
            .filter(|e| matches!(e, VerifyFailure::CellNotAssigned { .. }))
            .collect();
        assert_eq!(
            missing,
            [VerifyFailure::CellNotAssigned {
                user: (0, "mixed polynomial").into(),
                region: (0, "consumer".to_owned()).into(),
                user_offset: 0,
                column: Column::new(1, Any::Advice),
                offset: 1,
            }]
        );
    }
    check::<SimpleFloorPlanner>();
    check::<V1>();
}

fn missing_rotated_value() -> VerifyFailure {
    VerifyFailure::CellNotAssigned {
        user: (0, "owned rotated value").into(),
        region: (1, "owning region".to_owned()).into(),
        user_offset: 1,
        column: Column::new(0, Any::Advice),
        offset: 3,
    }
}

fn check_ownership<P: FloorPlanner>(case: OwnershipCase) {
    let prover = MockProver::run(
        5,
        &OwnershipCircuit::<P> {
            case,
            planner: PhantomData,
        },
        vec![],
    )
    .unwrap();

    if matches!(case, OwnershipCase::ForeignNeighbor) {
        // Cell does not expose absolute rows. Inspect placement only to prove
        // that each planner actually put the foreign write at the queried row;
        // a test with a gap would merely repeat the unassigned-cell case.
        let owner = &prover.regions[1];
        let neighbor = &prover.regions[2];
        let (owner_start, owner_end) = owner.rows.unwrap();
        let (neighbor_start, neighbor_end) = neighbor.rows.unwrap();
        assert!(owner_start > 0, "the owner must not start at row zero");
        assert_eq!(owner_end, owner_start + 2);
        assert_eq!(neighbor_start, owner_end + 1);
        assert_eq!(neighbor_end, neighbor_start);
        let queried_row = owner_start + 3;
        let column = Column::new(0, Any::Advice);
        assert_eq!(queried_row, neighbor_start);
        assert!(!owner.cells.contains(&(column, queried_row)));
        assert!(neighbor.cells.contains(&(column, queried_row)));
        assert_eq!(
            prover.advice[0][queried_row],
            super::super::CellValue::Assigned(Fp::from(7)),
        );
    }

    match case {
        OwnershipCase::ExplicitZero => assert_eq!(prover.verify(), Ok(())),
        // The full diagnostic identifies the consumer, not the writer, and uses
        // region-relative gate and cell offsets despite the spacer.
        OwnershipCase::Missing => {
            assert_eq!(prover.verify(), Err(vec![missing_rotated_value()]));
        }
        // The cell is in the footprint of each region.
        OwnershipCase::ForeignNeighbor => assert_eq!(
            prover.verify(),
            Err(vec![
                VerifyFailure::RegionFootprintsOverlap {
                    first_region: metadata::Region::from((1, "owning region")).into(),
                    other_region: (2, "foreign neighbor").into(),
                    column: Column::new(0, Any::Advice).into(),
                    row: prover.regions[2].rows.unwrap().0,
                },
                missing_rotated_value(),
            ])
        ),
    }
}

#[test]
fn explicit_zero_in_the_owning_region_is_assigned() {
    check_ownership::<SimpleFloorPlanner>(OwnershipCase::ExplicitZero);
    check_ownership::<V1>(OwnershipCase::ExplicitZero);
}

#[test]
fn unassigned_zero_is_not_an_assignment() {
    check_ownership::<SimpleFloorPlanner>(OwnershipCase::Missing);
    check_ownership::<V1>(OwnershipCase::Missing);
}

#[test]
fn matching_value_in_an_adjacent_region_does_not_belong_to_the_consumer() {
    check_ownership::<SimpleFloorPlanner>(OwnershipCase::ForeignNeighbor);
    check_ownership::<V1>(OwnershipCase::ForeignNeighbor);
}

#[derive(Clone)]
struct DisabledConfig {
    sibling: Column<Advice>,
    fixed: Column<Fixed>,
    enabled: Selector,
    disabled: Selector,
}

struct DisabledCircuit<P, const FIXED: bool> {
    missing_sibling: bool,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner, const FIXED: bool> Circuit<Fp> for DisabledCircuit<P, FIXED> {
    type Config = DisabledConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            missing_sibling: self.missing_sibling,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let rotated = meta.advice_column();
        let sibling = meta.advice_column();
        let fixed = meta.fixed_column();
        let enabled = meta.complex_selector();
        let disabled = meta.complex_selector();
        meta.create_gate("disabled rotation and active sibling", |meta| {
            let q = meta.query_selector(enabled);
            let coefficient = if FIXED {
                meta.query_fixed(fixed)
            } else {
                Expression::Constant(Fp::from(1)) - meta.query_selector(disabled)
            };
            let rotated = meta.query_advice(rotated, Rotation(2));
            let sibling = meta.query_advice(sibling, Rotation::cur());
            vec![q.clone() * coefficient * rotated, q * sibling]
        });
        DisabledConfig {
            sibling,
            fixed,
            enabled,
            disabled,
        }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "partly disabled gate",
            |mut region| {
                config.enabled.enable(&mut region, 1)?;
                if FIXED {
                    region.assign_fixed(
                        || "zero coefficient",
                        config.fixed,
                        1,
                        || Value::known(Fp::from(0)),
                    )?;
                } else {
                    // q_enabled * (1 - q_disabled) is zero even though both
                    // selectors are enabled and the sibling remains active.
                    config.disabled.enable(&mut region, 1)?;
                }
                region.assign_advice(
                    || "region start",
                    config.sibling,
                    0,
                    || Value::known(Fp::from(0)),
                )?;
                if !self.missing_sibling {
                    region.assign_advice(
                        || "active sibling",
                        config.sibling,
                        1,
                        || Value::known(Fp::from(0)),
                    )?;
                }
                // Deliberately leave the rotated advice at offset 3 unassigned.
                Ok(())
            },
        )
    }
}

fn check_disabled_rotation<P: FloorPlanner, const FIXED: bool>(missing_sibling: bool) {
    let prover = MockProver::run(
        5,
        &DisabledCircuit::<P, FIXED> {
            missing_sibling,
            planner: PhantomData,
        },
        vec![],
    )
    .unwrap();
    if missing_sibling {
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::CellNotAssigned {
                user: (0, "disabled rotation and active sibling").into(),
                region: (0, "partly disabled gate".to_owned()).into(),
                user_offset: 1,
                column: Column::new(1, Any::Advice),
                offset: 1,
            }]),
        );
    } else {
        assert_eq!(prover.verify(), Ok(()));
    }
}

#[test]
fn composite_selector_disables_only_its_rotated_term() {
    check_disabled_rotation::<SimpleFloorPlanner, false>(false);
    check_disabled_rotation::<V1, false>(false);
}

#[test]
fn fixed_zero_disables_only_its_rotated_term() {
    check_disabled_rotation::<SimpleFloorPlanner, true>(false);
    check_disabled_rotation::<V1, true>(false);
}

#[test]
fn active_sibling_is_checked_beside_a_disabled_composite_selector_term() {
    check_disabled_rotation::<SimpleFloorPlanner, false>(true);
    check_disabled_rotation::<V1, false>(true);
}

#[test]
fn active_sibling_is_checked_beside_a_fixed_zero_term() {
    check_disabled_rotation::<SimpleFloorPlanner, true>(true);
    check_disabled_rotation::<V1, true>(true);
}

struct FixedOnlyCircuit<P> {
    active: bool,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner> Circuit<Fp> for FixedOnlyCircuit<P> {
    type Config = (Column<Fixed>, Column<Advice>);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            active: self.active,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let fixed = meta.fixed_column();
        let advice = meta.advice_column();
        meta.create_gate("fixed-only rotated value", |meta| {
            vec![meta.query_fixed(fixed) * meta.query_advice(advice, Rotation(2))]
        });
        (fixed, advice)
    }

    fn synthesize(
        &self,
        (fixed, advice): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "fixed-only gate",
            |mut region| {
                region.assign_advice(|| "region start", advice, 0, || Value::known(Fp::from(0)))?;
                region.assign_fixed(
                    || "coefficient",
                    fixed,
                    1,
                    || Value::known(Fp::from(u64::from(self.active))),
                )?;
                Ok(())
            },
        )
    }
}

fn check_fixed_only<P: FloorPlanner>(active: bool) {
    let prover = MockProver::run(
        5,
        &FixedOnlyCircuit::<P> {
            active,
            planner: PhantomData,
        },
        vec![],
    )
    .unwrap();
    if active {
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::CellNotAssigned {
                user: (0, "fixed-only rotated value").into(),
                region: (0, "fixed-only gate".to_owned()).into(),
                user_offset: 1,
                column: Column::new(0, Any::Advice),
                offset: 3,
            }]),
        );
    } else {
        assert_eq!(prover.verify(), Ok(()));
    }
}

#[test]
fn fixed_only_gate_checks_advice_only_when_its_coefficient_is_nonzero() {
    for active in [false, true] {
        check_fixed_only::<SimpleFloorPlanner>(active);
        check_fixed_only::<V1>(active);
    }
}

/// A region that assigns only the coefficient of a gate.
struct CoefficientOnlyCircuit<P> {
    coefficient: u64,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner> Circuit<Fp> for CoefficientOnlyCircuit<P> {
    type Config = (Column<Fixed>, Column<Advice>);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            coefficient: self.coefficient,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let fixed = meta.fixed_column();
        let advice = meta.advice_column();
        meta.create_gate("fixed-only value", |meta| {
            vec![meta.query_fixed(fixed) * meta.query_advice(advice, Rotation::cur())]
        });
        (fixed, advice)
    }

    fn synthesize(
        &self,
        (fixed, _): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "coefficient only",
            |mut region| {
                region.assign_fixed(
                    || "coefficient",
                    fixed,
                    0,
                    || Value::known(Fp::from(self.coefficient)),
                )?;
                Ok(())
            },
        )
    }
}

fn check_coefficient_only<P: FloorPlanner>(coefficient: u64) {
    let prover = MockProver::run(
        5,
        &CoefficientOnlyCircuit::<P> {
            coefficient,
            planner: PhantomData,
        },
        vec![],
    )
    .unwrap();
    if coefficient == 0 {
        assert_eq!(prover.verify(), Ok(()));
    } else {
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::CellNotAssigned {
                user: (0, "fixed-only value").into(),
                region: (0, "coefficient only".to_owned()).into(),
                user_offset: 0,
                column: Column::new(0, Any::Advice),
                offset: 0,
            }]),
        );
    }
}

#[test]
fn a_region_that_assigns_only_a_nonzero_coefficient_uses_the_gate() {
    for coefficient in [0, 1] {
        check_coefficient_only::<SimpleFloorPlanner>(coefficient);
        check_coefficient_only::<V1>(coefficient);
    }
}

#[derive(Clone)]
struct LookupConfig {
    a: Column<Advice>,
    b: Column<Advice>,
    q: Selector,
    table: [TableColumn; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LookupCase {
    /// The enabling region assigns both inputs.
    Owned,
    /// The enabling region assigns the guarded input but not the unguarded one.
    MissingUnguarded,
    /// Another region, on the same rows, assigns both inputs.
    Foreign,
}

struct LookupCircuit<P> {
    case: LookupCase,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner> Circuit<Fp> for LookupCircuit<P> {
    type Config = LookupConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            case: self.case,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let a = meta.advice_column();
        let b = meta.advice_column();
        let q = meta.complex_selector();
        let table = [meta.lookup_table_column(), meta.lookup_table_column()];
        // The selector guards only `a`, but it enables the tuple, so `b` is
        // read by the region that enables it as well.
        meta.lookup(|meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            vec![(q * a, table[0]), (b, table[1])]
        });
        LookupConfig { a, b, q, table }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_table(
            || "pairs",
            |mut table| {
                for (offset, pair) in [[0, 0], [5, 7]].into_iter().enumerate() {
                    for (column, value) in config.table.into_iter().zip(pair) {
                        table.assign_cell(
                            || "entry",
                            column,
                            offset,
                            || Value::known(Fp::from(value)),
                        )?;
                    }
                }
                Ok(())
            },
        )?;
        let assign = |region: &mut Region<'_, Fp>, b: bool| {
            region.assign_advice(|| "a", config.a, 0, || Value::known(Fp::from(5)))?;
            if b {
                region.assign_advice(|| "b", config.b, 0, || Value::known(Fp::from(7)))?;
            }
            Ok(())
        };
        layouter.assign_region(
            || "consumer",
            |mut region| {
                config.q.enable(&mut region, 0)?;
                match self.case {
                    LookupCase::Owned => assign(&mut region, true),
                    LookupCase::MissingUnguarded => assign(&mut region, false),
                    LookupCase::Foreign => Ok(()),
                }
            },
        )?;
        if self.case == LookupCase::Foreign {
            layouter.assign_region(|| "producer", |mut region| assign(&mut region, true))?;
        }
        Ok(())
    }
}

fn lookup_input_not_assigned(column: usize) -> VerifyFailure {
    VerifyFailure::CellNotAssigned {
        user: metadata::Lookup::from(0).into(),
        region: (0, "consumer".to_owned()).into(),
        user_offset: 0,
        column: Column::new(column, Any::Advice),
        offset: 0,
    }
}

fn check_lookup<P: FloorPlanner>(case: LookupCase) -> MockProver<Fp> {
    MockProver::run(
        4,
        &LookupCircuit::<P> {
            case,
            planner: PhantomData,
        },
        vec![],
    )
    .unwrap()
}

#[test]
fn lookup_inputs_assigned_by_the_enabling_region_are_owned() {
    assert_eq!(
        check_lookup::<SimpleFloorPlanner>(LookupCase::Owned).verify(),
        Ok(())
    );
    assert_eq!(check_lookup::<V1>(LookupCase::Owned).verify(), Ok(()));
}

#[test]
fn an_enabled_lookup_requires_its_unguarded_input() {
    for prover in [
        check_lookup::<SimpleFloorPlanner>(LookupCase::MissingUnguarded),
        check_lookup::<V1>(LookupCase::MissingUnguarded),
    ] {
        let failures = prover.verify().unwrap_err();
        let missing: Vec<_> = failures
            .into_iter()
            .filter(|e| matches!(e, VerifyFailure::CellNotAssigned { .. }))
            .collect();
        assert_eq!(missing, [lookup_input_not_assigned(1)]);
    }
}

// The lookup is satisfied: the producer's cells are on the consumer's row and
// hold a pair in the table. They are still not the consumer's.
#[test]
fn lookup_inputs_in_another_region_do_not_belong_to_the_enabling_region() {
    let prover = check_lookup::<SimpleFloorPlanner>(LookupCase::Foreign);
    // The table is the first physical region.
    let (consumer, producer) = (&prover.regions[1], &prover.regions[2]);
    assert_eq!(consumer.rows, producer.rows);
    let failures = prover.verify().unwrap_err();
    // The cells are in the footprint of each region.
    let overlap = |column| VerifyFailure::RegionFootprintsOverlap {
        first_region: metadata::Region::from((1, "consumer")).into(),
        other_region: (2, "producer").into(),
        column: Column::new(column, Any::Advice).into(),
        row: 0,
    };
    assert_eq!(
        failures,
        [
            overlap(0),
            overlap(1),
            lookup_input_not_assigned(0),
            lookup_input_not_assigned(1)
        ]
    );
    // The rendering lays out the cells that the lookup's inputs query.
    for failure in &failures {
        failure.emit(&prover);
    }
}
