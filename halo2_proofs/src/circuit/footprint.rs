//! Records logical region footprints without placing regions in the circuit.
//!
//! Advice and fixed assignments add local cells; enabling a selector records its
//! local offset. Copies also require their source when it belongs to the current
//! region, as do local endpoints of equality and constant constraints. References
//! to other regions never allocate or claim local cells. Instance queries, global
//! instance constraints, constant placement, and table assignments do not add
//! local cells. Assignment and table closures still run, preserving their values
//! and errors.
//!
//! After synthesis, the extent for evaluating gates starts at every row from zero
//! through the region's largest assignment or selector offset. Surviving local gate
//! reads in terms that require an enabled selector extend this extent forward. All
//! gates are then evaluated over that fixed extent, including unconditional terms
//! and terms active with selectors disabled. These subsequent reads and local
//! references do not extend it recursively. Unconditional reads cannot extend the
//! extent merely because a selector happens to be enabled on their row.

use std::{collections::BTreeSet, fmt};

use ff::Field;

use super::{
    layouter::RegionLayouter, Cell, Layouter, Region, RegionIndex, Table, TableLayouter, Value,
};
use crate::plonk::{
    Advice, Any, Assigned, Circuit, Column, ConstraintSystem, Error, Fixed, Instance, Selector,
    TableColumn,
};

mod gates;

/// A region's assignments, selectors, and required reads, at relative offsets.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RegionFootprint {
    pub(crate) name: String,
    /// Cells assigned in this region, excluding references to existing cells.
    pub(crate) cells: BTreeSet<(Column<Any>, usize)>,
    pub(crate) selectors: BTreeSet<(usize, usize)>,
    /// Gate reads and local reference endpoints; negative rotations are retained.
    pub(crate) required: BTreeSet<(Column<Any>, i64)>,
}

/// Synthesizes directly, preserving region order and known or unknown witnesses.
///
/// `instance_value` supplies instance witnesses and validates their bounds. This
/// pass records logical requests, not physical placement or constraint validity,
/// and never invokes the circuit's floor planner. `cs` is the constraint system
/// for `config`, before selector compression.
pub(crate) fn collect<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    cs: &ConstraintSystem<F>,
    mut instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<Vec<RegionFootprint>, Error> {
    let mut regions = vec![];
    let layouter = FootprintLayouter {
        regions: &mut regions,
        instance_value: &mut instance_value,
    };
    circuit.synthesize(config, layouter)?;
    for region in &mut regions {
        // Include leading and interior gaps in the initial extent. Gate analysis
        // extends it once from selector-dependent reads, never from local references.
        let height = region
            .cells
            .iter()
            .map(|&(_, offset)| offset)
            .chain(region.selectors.iter().map(|&(_, offset)| offset))
            .max()
            .map(|offset| offset.checked_add(1).ok_or(Error::BoundsFailure))
            .transpose()?
            .unwrap_or(0);
        region
            .required
            .extend(gates::required_cells(cs, &region.selectors, height));
    }
    Ok(regions)
}

struct FootprintLayouter<'a, F: Field> {
    regions: &'a mut Vec<RegionFootprint>,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
}

impl<F: Field> Layouter<F> for FootprintLayouter<'_, F> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: Into<String>,
    {
        let mut footprint = RegionFootprint {
            name: name().into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        let mut region = FootprintRegion {
            index: self.regions.len().into(),
            footprint: &mut footprint,
            instance_value: &mut *self.instance_value,
        };
        let result = assignment((&mut region as &mut dyn RegionLayouter<F>).into())?;
        self.regions.push(footprint);
        Ok(result)
    }

    fn assign_table<A, N, NR>(&mut self, _name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: Into<String>,
    {
        // Tables are external to region footprints, but their closures still run
        // once so that synthesis observes their effects and errors.
        let mut table = FootprintTable;
        assignment((&mut table as &mut dyn TableLayouter<F>).into())
    }

    fn constrain_instance(
        &mut self,
        _cell: Cell,
        _column: Column<Instance>,
        _row: usize,
    ) -> Result<(), Error> {
        // This global constraint does not assign or read within a current region.
        Ok(())
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, _name_fn: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {}
}

struct FootprintRegion<'a, F: Field> {
    index: RegionIndex,
    footprint: &'a mut RegionFootprint,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
}

impl<F: Field> fmt::Debug for FootprintRegion<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FootprintRegion")
            .field("index", &self.index)
            .field("footprint", &self.footprint)
            .finish_non_exhaustive()
    }
}

impl<F: Field> FootprintRegion<'_, F> {
    fn record_assignment(&mut self, column: Column<Any>, offset: usize) -> Cell {
        self.footprint.cells.insert((column, offset));
        Cell {
            region_index: self.index,
            row_offset: offset,
            column,
        }
    }

    fn require_local(&mut self, cell: Cell) -> Result<(), Error> {
        if *cell.region_index == *self.index {
            let offset = i64::try_from(cell.row_offset).map_err(|_| Error::BoundsFailure)?;
            self.footprint.required.insert((cell.column, offset));
        }
        Ok(())
    }
}

impl<F: Field> RegionLayouter<F> for FootprintRegion<'_, F> {
    fn enable_selector<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        self.footprint.selectors.insert((selector.0, offset));
        Ok(())
    }

    fn assign_advice<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        // Region retains the original value when this closure is evaluated.
        let _ = to();
        if let Some(source) = copied_from {
            self.require_local(source)?;
        }
        Ok(self.record_assignment(column.into(), offset))
    }

    fn assign_advice_from_constant<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Advice>,
        offset: usize,
        _constant: Assigned<F>,
    ) -> Result<Cell, Error> {
        // Constant placement is a floor-planner detail, not a local assignment.
        Ok(self.record_assignment(column.into(), offset))
    }

    fn assign_advice_from_instance<'v>(
        &mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.instance_value(instance, row)?;
        Ok((self.record_assignment(advice.into(), offset), value))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        (self.instance_value)(instance, row)
    }

    fn assign_fixed<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        let _ = to();
        Ok(self.record_assignment(column.into(), offset))
    }

    fn constrain_constant(&mut self, cell: Cell, _constant: Assigned<F>) -> Result<(), Error> {
        self.require_local(cell)
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.require_local(left)?;
        self.require_local(right)
    }
}

#[derive(Debug)]
struct FootprintTable;

impl<F: Field> TableLayouter<F> for FootprintTable {
    fn assign_cell<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        _column: TableColumn,
        _offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<(), Error> {
        let _ = to();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell as Counter;

    use pasta_curves::Fp;

    use crate::{
        circuit::SimpleFloorPlanner,
        plonk::{Assignment, FloorPlanner},
        poly::Rotation,
    };

    use super::*;

    fn assert_value_eq(actual: Value<Fp>, expected: Value<Fp>) {
        match (actual.assign(), expected.assign()) {
            (Ok(actual), Ok(expected)) => assert_eq!(actual, expected),
            (Err(Error::Synthesis), Err(Error::Synthesis)) => (),
            (actual, expected) => panic!("different witness values: {actual:?} != {expected:?}"),
        }
    }

    /// Any use of the circuit's physical floor planner would fail these tests.
    struct UnusedFloorPlanner;

    impl FloorPlanner for UnusedFloorPlanner {
        fn synthesize<F: Field, CS: Assignment<F>, C: Circuit<F>>(
            _cs: &mut CS,
            _circuit: &C,
            _config: C::Config,
            _constants: Vec<Column<Fixed>>,
        ) -> Result<(), Error> {
            panic!("footprint collection must not invoke a floor planner")
        }
    }

    #[derive(Clone)]
    struct Config {
        advice: Column<Advice>,
        fixed: Column<Fixed>,
        instance: Column<Instance>,
        selector: Selector,
        table: TableColumn,
    }

    struct TestCircuit {
        value: Value<Fp>,
        region_calls: Counter<usize>,
        advice_calls: Counter<usize>,
        fixed_calls: Counter<usize>,
        table_calls: Counter<usize>,
    }

    impl TestCircuit {
        fn new(value: Value<Fp>) -> Self {
            Self {
                value,
                region_calls: Counter::new(0),
                advice_calls: Counter::new(0),
                fixed_calls: Counter::new(0),
                table_calls: Counter::new(0),
            }
        }
    }

    impl Circuit<Fp> for TestCircuit {
        type Config = Config;
        type FloorPlanner = UnusedFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::new(Value::unknown())
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            Config {
                advice: meta.advice_column(),
                fixed: meta.fixed_column(),
                instance: meta.instance_column(),
                selector: meta.selector(),
                table: meta.lookup_table_column(),
            }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let first = layouter.namespace(|| "namespace").assign_region(
                || "first",
                |mut region| {
                    self.region_calls.set(self.region_calls.get() + 1);
                    let advice = region.assign_advice(
                        || "advice",
                        config.advice,
                        3,
                        || {
                            self.advice_calls.set(self.advice_calls.get() + 1);
                            self.value
                        },
                    )?;
                    let fixed = region.assign_fixed(
                        || "fixed",
                        config.fixed,
                        2,
                        || {
                            self.fixed_calls.set(self.fixed_calls.get() + 1);
                            self.value
                        },
                    )?;
                    assert_value_eq(advice.value().copied(), self.value);
                    assert_value_eq(fixed.value().copied(), self.value);
                    let constant = region.assign_advice_from_constant(
                        || "constant",
                        config.advice,
                        4,
                        Fp::from(7),
                    )?;
                    assert_value_eq(constant.value().copied(), Value::known(Fp::from(7)));
                    region.constrain_constant(advice.cell(), Fp::from(7))?;
                    region.constrain_equal(advice.cell(), constant.cell())?;
                    config.selector.enable(&mut region, 5)?;
                    config.selector.enable(&mut region, 5)?;
                    // Duplicate logical writes are sets, not physical assignments.
                    advice.copy_advice(|| "copy", &mut region, config.advice, 3)?;
                    Ok(advice)
                },
            )?;

            layouter.assign_table(
                || "table",
                |mut table| {
                    table.assign_cell(
                        || "table value",
                        config.table,
                        0,
                        || {
                            self.table_calls.set(self.table_calls.get() + 1);
                            self.value
                        },
                    )
                },
            )?;

            layouter.assign_region(
                || "instances",
                |mut region| {
                    assert_value_eq(
                        region.instance_value(config.instance, 0)?,
                        Value::known(Fp::from(11)),
                    );
                    assert_value_eq(
                        region.instance_value(config.instance, 1)?,
                        Value::known(Fp::ZERO),
                    );
                    let assigned = region.assign_advice_from_instance(
                        || "instance",
                        config.instance,
                        0,
                        config.advice,
                        8,
                    )?;
                    assert_value_eq(assigned.value().copied(), Value::known(Fp::from(11)));
                    let padding = region.assign_advice_from_instance(
                        || "padding",
                        config.instance,
                        1,
                        config.advice,
                        9,
                    )?;
                    assert_value_eq(padding.value().copied(), Value::known(Fp::ZERO));
                    first.copy_advice(|| "cross-region copy", &mut region, config.advice, 0)?;
                    Ok(())
                },
            )?;
            layouter.constrain_instance(first.cell(), config.instance, 0)?;
            layouter.assign_region(|| "empty", |_region| Ok(()))
        }
    }

    #[test]
    fn collects_logical_requests_and_preserves_values() {
        for value in [Value::known(Fp::from(7)), Value::unknown()] {
            let mut meta = ConstraintSystem::default();
            let config = TestCircuit::configure(&mut meta);
            let circuit = TestCircuit::new(value);
            let instance = [vec![Fp::from(11), Fp::ZERO]];
            let footprints = collect(&circuit, config.clone(), &meta, |column, row| {
                instance
                    .get(column.index())
                    .and_then(|column| column.get(row))
                    .copied()
                    .map(Value::known)
                    .ok_or(Error::BoundsFailure)
            })
            .unwrap();

            assert_eq!(circuit.region_calls.get(), 1);
            assert_eq!(circuit.advice_calls.get(), 1);
            assert_eq!(circuit.fixed_calls.get(), 1);
            assert_eq!(circuit.table_calls.get(), 1);
            assert_eq!(
                footprints,
                vec![
                    RegionFootprint {
                        name: "first".into(),
                        cells: [
                            (config.advice.into(), 3),
                            (config.advice.into(), 4),
                            (config.fixed.into(), 2),
                        ]
                        .into_iter()
                        .collect(),
                        selectors: [(config.selector.0, 5)].into_iter().collect(),
                        required: [(config.advice.into(), 3), (config.advice.into(), 4)]
                            .into_iter()
                            .collect(),
                    },
                    RegionFootprint {
                        name: "instances".into(),
                        cells: [
                            (config.advice.into(), 0),
                            (config.advice.into(), 8),
                            (config.advice.into(), 9),
                        ]
                        .into_iter()
                        .collect(),
                        selectors: BTreeSet::new(),
                        required: [(config.advice.into(), 0)].into_iter().collect(),
                    },
                    RegionFootprint {
                        name: "empty".into(),
                        cells: BTreeSet::new(),
                        selectors: BTreeSet::new(),
                        required: BTreeSet::new(),
                    },
                ],
            );
        }
    }

    #[test]
    fn instance_queries_check_matrix_bounds() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let other_instance = meta.instance_column();
        let mut footprint = RegionFootprint {
            name: "bounds".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        for values in [vec![], vec![vec![Value::known(Fp::ZERO)]]] {
            let mut query = |column: Column<Instance>, row| {
                values
                    .get(column.index())
                    .and_then(|column| column.get(row))
                    .copied()
                    .ok_or(Error::BoundsFailure)
            };
            let mut region = FootprintRegion {
                index: 0.into(),
                footprint: &mut footprint,
                instance_value: &mut query,
            };
            if values.is_empty() {
                assert!(matches!(
                    region.instance_value(instance, 0),
                    Err(Error::BoundsFailure)
                ));
            } else {
                assert_value_eq(
                    region.instance_value(instance, 0).unwrap(),
                    Value::known(Fp::ZERO),
                );
            }
            for (column, row) in [(instance, 1), (other_instance, 0)] {
                assert!(matches!(
                    region.instance_value(column, row),
                    Err(Error::BoundsFailure)
                ));
            }
        }
        assert!(footprint.cells.is_empty());
        assert!(footprint.required.is_empty());
    }

    #[test]
    fn instance_callback_preserves_unknown_values_and_errors() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let advice = meta.advice_column();
        let mut footprint = RegionFootprint {
            name: "unknown instance".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        let mut calls = 0;
        let mut query = |column, row| {
            calls += 1;
            assert_eq!(column, instance);
            match row {
                0 => Ok(Value::unknown()),
                _ => Err(Error::Synthesis),
            }
        };
        let mut region = FootprintRegion {
            index: 0.into(),
            footprint: &mut footprint,
            instance_value: &mut query,
        };
        assert_value_eq(
            region.instance_value(instance, 0).unwrap(),
            Value::unknown(),
        );
        let (_, value) = region
            .assign_advice_from_instance(&|| "unknown".into(), instance, 0, advice, 2)
            .unwrap();
        assert_value_eq(value, Value::unknown());
        assert!(matches!(
            region.assign_advice_from_instance(&|| "error".into(), instance, 1, advice, 3),
            Err(Error::Synthesis)
        ));
        assert_eq!(calls, 3);
        assert_eq!(footprint.cells, [(advice.into(), 2)].into_iter().collect());
    }

    #[test]
    fn local_references_are_required_but_not_assigned() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let advice = meta.advice_column();
        let external = meta.advice_column();
        let mut footprint = RegionFootprint {
            name: "references".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        let mut region = FootprintRegion {
            index: 1.into(),
            footprint: &mut footprint,
            instance_value: &mut |_, _| Err(Error::BoundsFailure),
        };
        let assigned = region.record_assignment(advice.into(), 0);
        // A cell handle can refer to a local endpoint without assigning it here.
        // Change copies of an existing handle, keeping construction in the recorder.
        let mut local = assigned;
        local.row_offset = 7;
        let mut foreign = assigned;
        foreign.region_index = 0.into();
        foreign.row_offset = 20;
        foreign.column = external.into();
        region.constrain_equal(local, foreign).unwrap();
        let mut constant = local;
        constant.row_offset = 8;
        region.constrain_constant(constant, Fp::ONE.into()).unwrap();
        region.constrain_constant(foreign, Fp::ONE.into()).unwrap();
        let mut source = local;
        source.row_offset = 9;
        region
            .assign_advice(
                &|| "local copy".into(),
                advice,
                1,
                &mut || Value::unknown(),
                Some(source),
            )
            .unwrap();
        region
            .assign_advice(
                &|| "foreign copy".into(),
                advice,
                2,
                &mut || Value::unknown(),
                Some(foreign),
            )
            .unwrap();
        assert_eq!(
            footprint.cells,
            [(advice.into(), 0), (advice.into(), 1), (advice.into(), 2)]
                .into_iter()
                .collect()
        );
        assert_eq!(
            footprint.required,
            [(advice.into(), 7), (advice.into(), 8), (advice.into(), 9)]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn unconditional_gate_reads_and_local_references_do_not_extend_extent() {
        struct HeightCircuit;

        impl Circuit<Fp> for HeightCircuit {
            type Config = (Column<Advice>, Column<Advice>, Selector);
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let written = meta.advice_column();
                let queried = meta.advice_column();
                let selector = meta.selector();
                meta.create_gate("unconditional rotated read", |meta| {
                    vec![meta.query_advice(queried, Rotation(2))]
                });
                (written, queried, selector)
            }

            fn synthesize(
                &self,
                (written, _, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(|| "empty", |_| Ok(()))?;
                layouter.assign_region(
                    || "write with leading and interior gaps",
                    |mut region| {
                        let cell = region.assign_advice(
                            || "last write",
                            written,
                            3,
                            || Value::known(Fp::ZERO),
                        )?;
                        let mut reference = cell.cell();
                        reference.row_offset = 20;
                        region.constrain_constant(reference, Fp::ZERO)
                    },
                )?;
                layouter.assign_region(
                    || "selector only",
                    |mut region| selector.enable(&mut region, 5),
                )
            }
        }

        let mut meta = ConstraintSystem::default();
        let config = HeightCircuit::configure(&mut meta);
        let footprints = collect(&HeightCircuit, config, &meta, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let (written, queried, selector) = config;
        assert!(footprints[0].required.is_empty());
        assert_eq!(
            footprints[1].cells,
            [(written.into(), 3)].into_iter().collect()
        );
        assert_eq!(
            footprints[1].required,
            (2..6)
                .map(|offset| (queried.into(), offset))
                .chain([(written.into(), 20)])
                .collect()
        );
        assert!(footprints[2].cells.is_empty());
        assert_eq!(
            footprints[2].selectors,
            [(selector.0, 5)].into_iter().collect()
        );
        assert_eq!(
            footprints[2].required,
            (2..8).map(|offset| (queried.into(), offset)).collect()
        );
    }

    #[test]
    fn selector_reads_extend_gate_evaluation_beyond_the_last_event() {
        struct ForwardCircuit;

        impl Circuit<Fp> for ForwardCircuit {
            type Config = (Column<Advice>, Column<Advice>, Column<Advice>, Selector);
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let anchored = meta.advice_column();
                let off_pattern = meta.advice_column();
                let ungated = meta.advice_column();
                let selector = meta.complex_selector();
                meta.create_gate("selector-anchored forward read", |meta| {
                    vec![meta.query_selector(selector) * meta.query_advice(anchored, Rotation(3))]
                });
                meta.create_gate("reads throughout the forward extent", |meta| {
                    vec![
                        (crate::plonk::Expression::Constant(Fp::ONE)
                            - meta.query_selector(selector))
                            * meta.query_advice(off_pattern, Rotation::cur()),
                        meta.query_advice(ungated, Rotation(2)),
                    ]
                });
                (anchored, off_pattern, ungated, selector)
            }

            fn synthesize(
                &self,
                (anchored, _, _, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "forward read after final event",
                    |mut region| {
                        region.assign_advice(
                            || "anchor",
                            anchored,
                            2,
                            || Value::known(Fp::ZERO),
                        )?;
                        selector.enable(&mut region, 2)
                    },
                )
            }
        }

        let mut meta = ConstraintSystem::default();
        let config = ForwardCircuit::configure(&mut meta);
        let (anchored, off_pattern, ungated, selector) = config;
        let footprints = collect(&ForwardCircuit, config, &meta, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let footprint = &footprints[0];
        assert_eq!(footprint.cells, BTreeSet::from([(anchored.into(), 2)]));
        assert_eq!(footprint.selectors, BTreeSet::from([(selector.0, 2)]));
        assert_eq!(
            footprint.required,
            [(anchored.into(), 5)]
                .into_iter()
                .chain([0, 1, 3, 4, 5].map(|row| (off_pattern.into(), row)))
                .chain((2..=7).map(|row| (ungated.into(), row)))
                .collect()
        );
    }

    #[test]
    fn propagates_synthesis_and_table_errors() {
        struct FailingCircuit(bool);

        impl Circuit<Fp> for FailingCircuit {
            type Config = ();
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self(self.0)
            }

            fn configure(_meta: &mut ConstraintSystem<Fp>) -> Self::Config {}

            fn synthesize(
                &self,
                _config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                if self.0 {
                    layouter.assign_table(|| "failure", |_table| Err(Error::Synthesis))
                } else {
                    layouter.assign_region(|| "failure", |_region| Err(Error::Synthesis))
                }
            }
        }

        for table in [false, true] {
            assert!(matches!(
                collect(
                    &FailingCircuit(table),
                    (),
                    &ConstraintSystem::default(),
                    |_, _| Err(Error::BoundsFailure)
                ),
                Err(Error::Synthesis)
            ));
        }
    }
}
