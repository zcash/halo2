use std::marker::PhantomData;

use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{metadata, MockProver, VerifyFailure},
    plonk::{Advice, Any, Circuit, Column, ConstraintSystem, Error, Fixed, FloorPlanner, Selector},
    poly::Rotation,
};

#[derive(Clone)]
struct ShapeConfig {
    advice: Column<Advice>,
    other_advice: Column<Advice>,
    fixed: Column<Fixed>,
    selectors: [Selector; 2],
    must_be_zero: Selector,
}

#[derive(Clone, Copy)]
enum ShapeCase {
    InteriorCells,
    InteriorSelectors,
    InteriorCellsAndSelectors,
    StableValues,
    StableOrder,
    Renamed,
    MissingRegion,
    AdditionalRegion,
    MissingEmptyRegion,
    AdditionalEmptyRegion,
    EmptyBecameNonempty,
    NonemptyBecameEmpty,
}

struct ShapeCircuit<P> {
    case: ShapeCase,
    without_witnesses: bool,
    planner: PhantomData<P>,
}

impl<P> ShapeCircuit<P> {
    fn new(case: ShapeCase) -> Self {
        Self {
            case,
            without_witnesses: false,
            planner: PhantomData,
        }
    }
}

impl<P: FloorPlanner> Circuit<Fp> for ShapeCircuit<P> {
    type Config = ShapeConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            case: self.case,
            without_witnesses: true,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let other_advice = meta.advice_column();
        let fixed = meta.fixed_column();
        let selectors = [meta.complex_selector(), meta.complex_selector()];
        let must_be_zero = meta.selector();
        meta.create_gate("independent zero constraint", |cells| {
            let q = cells.query_selector(must_be_zero);
            let value = cells.query_advice(advice, Rotation::cur());
            vec![q * value]
        });
        ShapeConfig {
            advice,
            other_advice,
            fixed,
            selectors,
            must_be_zero,
        }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let without = self.without_witnesses;
        let name = if matches!(self.case, ShapeCase::Renamed) {
            if without {
                "without-witness name"
            } else {
                "with-witness name"
            }
        } else {
            "shape"
        };
        layouter.assign_region(
            || name,
            |mut region| {
                match self.case {
                    ShapeCase::InteriorCells
                    | ShapeCase::InteriorSelectors
                    | ShapeCase::InteriorCellsAndSelectors => {
                        // Keep every column and both row extrema unchanged. A
                        // bounding-box comparison cannot detect these changes.
                        for row in [0, 6] {
                            for column in [config.advice, config.other_advice] {
                                region.assign_advice(
                                    || "boundary advice",
                                    column,
                                    row,
                                    || Value::known(Fp::from(0)),
                                )?;
                            }
                            region.assign_fixed(
                                || "boundary fixed",
                                config.fixed,
                                row,
                                || Value::known(Fp::from(0)),
                            )?;
                        }
                        if matches!(
                            self.case,
                            ShapeCase::InteriorCells | ShapeCase::InteriorCellsAndSelectors
                        ) {
                            let row = if without { 2 } else { 3 };
                            // Deliberately assign in reverse column order: the
                            // diagnostic differences must still be sorted.
                            region.assign_fixed(
                                || "interior fixed",
                                config.fixed,
                                row,
                                || Value::known(Fp::from(0)),
                            )?;
                            for column in [config.other_advice, config.advice] {
                                region.assign_advice(
                                    || "interior advice",
                                    column,
                                    row,
                                    || Value::known(Fp::from(0)),
                                )?;
                            }
                        }
                        if matches!(
                            self.case,
                            ShapeCase::InteriorSelectors | ShapeCase::InteriorCellsAndSelectors
                        ) {
                            let row = if without { 1 } else { 4 };
                            for selector in config.selectors.iter().rev() {
                                selector.enable(&mut region, row)?;
                            }
                        }
                    }
                    ShapeCase::StableValues | ShapeCase::StableOrder | ShapeCase::Renamed => {
                        let mut rows = [0, 2, 6];
                        if matches!(self.case, ShapeCase::StableOrder) && without {
                            rows.reverse();
                        }
                        let value = if without { 0 } else { 9 };
                        for row in rows {
                            region.assign_advice(
                                || "same coordinate, different value",
                                config.advice,
                                row,
                                || Value::known(Fp::from(value)),
                            )?;
                            region.assign_fixed(
                                || "fixed value is not shape",
                                config.fixed,
                                row,
                                || Value::known(Fp::from(value)),
                            )?;
                            if without {
                                config.selectors[1].enable(&mut region, row)?;
                                config.selectors[0].enable(&mut region, row)?;
                            } else {
                                config.selectors[0].enable(&mut region, row)?;
                                config.selectors[1].enable(&mut region, row)?;
                            }
                        }
                    }
                    ShapeCase::EmptyBecameNonempty | ShapeCase::NonemptyBecameEmpty => {
                        let assign = if matches!(self.case, ShapeCase::EmptyBecameNonempty) {
                            !without
                        } else {
                            without
                        };
                        if assign {
                            region.assign_advice(
                                || "optional assignment",
                                config.advice,
                                3,
                                || Value::known(Fp::from(0)),
                            )?;
                        }
                    }
                    _ => {
                        region.assign_advice(
                            || "common region",
                            config.advice,
                            0,
                            || Value::known(Fp::from(0)),
                        )?;
                    }
                }
                Ok(())
            },
        )?;

        if matches!(self.case, ShapeCase::InteriorCellsAndSelectors) {
            layouter.assign_region(
                || "independent invalid gate",
                |mut region| {
                    config.must_be_zero.enable(&mut region, 0)?;
                    region.assign_advice(
                        || "nonzero value",
                        config.advice,
                        0,
                        || Value::known(Fp::from(1)),
                    )?;
                    Ok(())
                },
            )?;
        }

        let extra_region = match self.case {
            ShapeCase::MissingRegion | ShapeCase::MissingEmptyRegion => without,
            ShapeCase::AdditionalRegion | ShapeCase::AdditionalEmptyRegion => !without,
            _ => false,
        };
        if extra_region {
            layouter.assign_region(
                || "extra region",
                |mut region| {
                    if matches!(
                        self.case,
                        ShapeCase::MissingRegion | ShapeCase::AdditionalRegion
                    ) {
                        region.assign_advice(
                            || "extra cell",
                            config.advice,
                            2,
                            || Value::known(Fp::from(0)),
                        )?;
                        config.selectors[0].enable(&mut region, 2)?;
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

#[test]
fn previous_row_read_before_region_is_a_verification_failure() {
    struct PreviousRow(bool);
    impl Circuit<Fp> for PreviousRow {
        type Config = Selector;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(self.0)
        }
        fn configure(meta: &mut ConstraintSystem<Fp>) -> Selector {
            let selector = meta.selector();
            let advice = meta.advice_column();
            meta.create_gate("previous row", |meta| {
                vec![meta.query_selector(selector) * meta.query_advice(advice, Rotation::prev())]
            });
            selector
        }
        fn synthesize(
            &self,
            selector: Selector,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "boundary",
                |mut region| {
                    if self.0 {
                        selector.enable(&mut region, 0)?;
                    }
                    Ok(())
                },
            )
        }
    }
    let failures = MockProver::run(4, &PreviousRow(true), vec![])
        .unwrap()
        .verify()
        .unwrap_err();
    assert!(failures.contains(&VerifyFailure::CellBeforeRegion {
        region: (0, "boundary".to_owned()).into(),
        column: (Any::Advice, 0).into(),
        offset: -1,
    }));
    MockProver::run(4, &PreviousRow(false), vec![])
        .unwrap()
        .assert_satisfied();
}

#[test]
fn before_region_uses_the_coefficient_that_its_region_assigns() {
    /// The coefficient of the gate, and whether the consumer assigns it itself.
    struct Guard(Option<Fp>, bool);

    impl Circuit<Fp> for Guard {
        type Config = (Column<Fixed>, Column<Advice>);
        type FloorPlanner = SimpleFloorPlanner;

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let guard = meta.fixed_column();
            let data = meta.advice_column();
            meta.create_gate("guarded previous row", |meta| {
                vec![meta.query_fixed(guard) * meta.query_advice(data, Rotation::prev())]
            });
            (guard, data)
        }

        fn without_witnesses(&self) -> Self {
            Self(self.0, self.1)
        }

        fn synthesize(
            &self,
            (guard, data): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            // Place the consumer at absolute row one, not row zero.
            for name in ["preceding row", "consumer"] {
                layouter.assign_region(
                    || name,
                    |mut region| {
                        region.assign_advice(|| "value", data, 0, || Value::known(Fp::from(0)))?;
                        if let Some(value) = self.0.filter(|_| self.1 && name == "consumer") {
                            region.assign_fixed(|| "guard", guard, 0, || Value::known(value))?;
                        }
                        Ok(())
                    },
                )?;
            }
            // A writer that uses a disjoint column is laid out over the consumer's
            // rows, which is not a valid layout: a nonzero coefficient there uses
            // the gate in a region that does not assign the advice cell it reads.
            if let Some(value) = self.0.filter(|_| !self.1) {
                layouter.assign_region(
                    || "fixed coefficients",
                    |mut region| {
                        region.assign_fixed(|| "guard", guard, 1, || Value::known(value))?;
                        Ok(())
                    },
                )?;
            }
            Ok(())
        }
    }

    for local in [false, true] {
        for guard in [None, Some(Fp::from(0))] {
            MockProver::run(4, &Guard(guard, local), vec![])
                .unwrap()
                .assert_satisfied();
        }
    }
    let failures = |local| {
        MockProver::run(4, &Guard(Some(Fp::from(3)), local), vec![])
            .unwrap()
            .verify()
            .unwrap_err()
    };
    // The consumer's own coefficient makes its gate read before its origin.
    assert_eq!(
        failures(true),
        vec![VerifyFailure::CellBeforeRegion {
            region: (1, "consumer".to_owned()).into(),
            column: (Any::Advice, 0).into(),
            offset: -1,
        }]
    );
    // Another region's coefficient is not the consumer's, and that region does
    // not assign the cell that its gate reads, which is a cell of the region
    // before it.
    assert_eq!(
        failures(false),
        vec![
            VerifyFailure::RegionFootprintsOverlap {
                first_region: metadata::Region::from((0, "preceding row")).into(),
                other_region: (2, "fixed coefficients").into(),
                column: Column::new(0, Any::Advice).into(),
                row: 0,
            },
            VerifyFailure::CellNotAssigned {
                user: (0, "guarded previous row").into(),
                region: (2, "fixed coefficients".to_owned()).into(),
                user_offset: 1,
                column: Column::new(0, Any::Advice),
                offset: 0,
            }
        ]
    );
}

fn changed_cells(row: usize) -> Vec<(metadata::Column, usize)> {
    vec![
        ((Any::Advice, 0).into(), row),
        ((Any::Advice, 1).into(), row),
        ((Any::Fixed, 0).into(), row),
    ]
}

fn assert_interior_mismatch<P: FloorPlanner>(case: ShapeCase, cells: bool, selectors: bool) {
    // Shape diagnostics are verification failures, not synthesis errors.
    let prover = MockProver::run(5, &ShapeCircuit::<P>::new(case), vec![])
        .expect("both circuit shapes must synthesize successfully");
    let failures = prover.verify().expect_err("shape changes must be reported");
    let expected = VerifyFailure::RegionShapeMismatch {
        region_index: 0,
        without_witnesses: Some("shape".to_owned()),
        with_witnesses: Some("shape".to_owned()),
        only_without_cells: if cells { changed_cells(2) } else { vec![] },
        only_with_cells: if cells { changed_cells(3) } else { vec![] },
        only_without_reads: vec![],
        only_with_reads: vec![],
        only_without_selectors: if selectors {
            vec![(0, 1), (1, 1)]
        } else {
            vec![]
        },
        only_with_selectors: if selectors {
            vec![(0, 4), (1, 4)]
        } else {
            vec![]
        },
    };
    assert!(failures.contains(&expected), "{failures:#?}");
    if matches!(case, ShapeCase::InteriorCellsAndSelectors) {
        assert_eq!(failures.len(), 2, "{failures:#?}");
        assert!(failures
            .iter()
            .any(|failure| matches!(failure, VerifyFailure::ConstraintNotSatisfied { .. })));
    } else {
        assert_eq!(failures, vec![expected]);
    }
}

#[test]
fn same_bounding_box_does_not_hide_interior_cell_changes() {
    assert_interior_mismatch::<SimpleFloorPlanner>(ShapeCase::InteriorCells, true, false);
    assert_interior_mismatch::<V1>(ShapeCase::InteriorCells, true, false);
}

#[test]
fn same_bounding_box_does_not_hide_interior_selector_changes() {
    assert_interior_mismatch::<SimpleFloorPlanner>(ShapeCase::InteriorSelectors, false, true);
    assert_interior_mismatch::<V1>(ShapeCase::InteriorSelectors, false, true);
}

#[test]
fn shape_mismatch_and_unsatisfied_constraint_are_reported_together() {
    assert_interior_mismatch::<SimpleFloorPlanner>(
        ShapeCase::InteriorCellsAndSelectors,
        true,
        true,
    );
    assert_interior_mismatch::<V1>(ShapeCase::InteriorCellsAndSelectors, true, true);
}

struct RowCountCircuit<P, const PRESERVE_ROWS: bool> {
    rows: usize,
    witness: Value<Fp>,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner, const PRESERVE_ROWS: bool> Circuit<Fp> for RowCountCircuit<P, PRESERVE_ROWS> {
    type Config = Column<Advice>;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            rows: if PRESERVE_ROWS {
                self.rows
            } else {
                Default::default()
            },
            witness: Value::unknown(),
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        meta.advice_column()
    }

    fn synthesize(
        &self,
        column: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "shape",
            |mut region| {
                for row in 0..self.rows {
                    region.assign_advice(|| "witness", column, row, || self.witness)?;
                }
                Ok(())
            },
        )
    }
}

fn assert_structural_row_count<P: FloorPlanner>() {
    let rows = 4;
    let witness = Value::known(Fp::from(7));
    let correct = RowCountCircuit::<P, true> {
        rows,
        witness,
        planner: PhantomData,
    };
    let wrong = RowCountCircuit::<P, false> {
        rows,
        witness,
        planner: PhantomData,
    };
    MockProver::run(5, &correct, vec![])
        .unwrap()
        .assert_satisfied();
    let prover = MockProver::run(5, &wrong, vec![])
        .expect("discarding a structural row count still permits synthesis");
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionShapeMismatch {
            region_index: 0,
            without_witnesses: Some("shape".to_owned()),
            with_witnesses: Some("shape".to_owned()),
            only_without_cells: vec![],
            only_with_cells: (0..rows)
                .map(|row| ((Any::Advice, 0).into(), row))
                .collect(),
            only_without_reads: vec![],
            only_with_reads: vec![],
            only_without_selectors: vec![],
            only_with_selectors: vec![],
        }])
    );
}

#[test]
fn without_witnesses_must_preserve_structural_row_count() {
    assert_structural_row_count::<SimpleFloorPlanner>();
    assert_structural_row_count::<V1>();
}

fn assert_stable_shapes<P: FloorPlanner>() {
    for case in [
        ShapeCase::StableValues,
        ShapeCase::StableOrder,
        ShapeCase::Renamed,
    ] {
        MockProver::run(5, &ShapeCircuit::<P>::new(case), vec![])
            .expect("stable shape must synthesize")
            .assert_satisfied();
    }
}

#[test]
fn values_assignment_order_and_region_names_do_not_change_shape() {
    assert_stable_shapes::<SimpleFloorPlanner>();
    assert_stable_shapes::<V1>();
}

fn assert_region_count_mismatch<P: FloorPlanner>(case: ShapeCase, without: bool, empty: bool) {
    let prover = MockProver::run(5, &ShapeCircuit::<P>::new(case), vec![])
        .expect("the differing region counts must still synthesize");
    let cells = if empty {
        vec![]
    } else {
        vec![((Any::Advice, 0).into(), 2)]
    };
    let selectors = if empty { vec![] } else { vec![(0, 2)] };
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionShapeMismatch {
            region_index: 1,
            without_witnesses: without.then(|| "extra region".to_owned()),
            with_witnesses: (!without).then(|| "extra region".to_owned()),
            only_without_cells: if without { cells.clone() } else { vec![] },
            only_with_cells: if without { vec![] } else { cells },
            only_without_reads: vec![],
            only_with_reads: vec![],
            only_without_selectors: if without { selectors.clone() } else { vec![] },
            only_with_selectors: if without { vec![] } else { selectors },
        }])
    );
}

#[test]
fn regions_present_in_only_one_synthesis_are_reported() {
    assert_region_count_mismatch::<SimpleFloorPlanner>(ShapeCase::MissingRegion, true, false);
    assert_region_count_mismatch::<SimpleFloorPlanner>(ShapeCase::AdditionalRegion, false, false);
    // V1 can omit a planned region, but assigning into a region absent from its
    // witness-free plan would fail before MockProver can report a diagnostic.
    assert_region_count_mismatch::<V1>(ShapeCase::MissingRegion, true, false);
}

#[test]
fn missing_or_additional_empty_regions_are_not_ignored() {
    assert_region_count_mismatch::<SimpleFloorPlanner>(ShapeCase::MissingEmptyRegion, true, true);
    assert_region_count_mismatch::<SimpleFloorPlanner>(
        ShapeCase::AdditionalEmptyRegion,
        false,
        true,
    );
    assert_region_count_mismatch::<V1>(ShapeCase::MissingEmptyRegion, true, true);
    // An empty additional region does not access V1's region-placement vector.
    assert_region_count_mismatch::<V1>(ShapeCase::AdditionalEmptyRegion, false, true);
}

fn assert_empty_region_change<P: FloorPlanner>(case: ShapeCase, without: bool) {
    let prover = MockProver::run(5, &ShapeCircuit::<P>::new(case), vec![])
        .expect("an empty region still has a valid region index");
    let cell = ((Any::Advice, 0).into(), 3);
    assert_eq!(
        prover.verify(),
        Err(vec![VerifyFailure::RegionShapeMismatch {
            region_index: 0,
            without_witnesses: Some("shape".to_owned()),
            with_witnesses: Some("shape".to_owned()),
            only_without_cells: if without { vec![cell] } else { vec![] },
            only_with_cells: if without { vec![] } else { vec![cell] },
            only_without_reads: vec![],
            only_with_reads: vec![],
            only_without_selectors: vec![],
            only_with_selectors: vec![],
        }])
    );
}

#[test]
fn empty_and_nonempty_regions_have_different_shapes() {
    assert_empty_region_change::<SimpleFloorPlanner>(ShapeCase::EmptyBecameNonempty, false);
    assert_empty_region_change::<SimpleFloorPlanner>(ShapeCase::NonemptyBecameEmpty, true);
    assert_empty_region_change::<V1>(ShapeCase::EmptyBecameNonempty, false);
    assert_empty_region_change::<V1>(ShapeCase::NonemptyBecameEmpty, true);
}
