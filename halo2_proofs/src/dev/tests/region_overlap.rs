use std::marker::PhantomData;

use ff::Field;
use pasta_curves::Fp;

use crate::{
    circuit::{
        floor_planner::V1,
        layouter::{RegionColumn, RegionLayouter},
        Cell, CellAnnotation, Layouter, NamespaceAnnotation, Region, RegionAnnotation,
        SelectorAnnotation, SimpleFloorPlanner, Table, Value,
    },
    dev::{metadata, MockProver, VerifyFailure},
    plonk::{
        Advice, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error, Fixed,
        FloorPlanner, Instance, Selector, TableColumn,
    },
    poly::Rotation,
};

/// A lookup with the inputs `q1 * a` and `q2 * b`.
const LOOKUP_WITH_TWO_SELECTORS: u8 = 0;
/// A gate with the polynomial `q1 * a - q2 * b`.
const GATE_WITH_TWO_SELECTORS: u8 = 1;
/// A lookup with the inputs `q1 * a` and `f * b`.
const LOOKUP_WITH_A_FIXED_GUARD: u8 = 2;
/// A lookup with the input `q1 * (a + f)`.
const LOOKUP_WITH_A_FIXED_TERM: u8 = 3;

#[derive(Clone)]
struct OverlapConfig {
    a: Column<Advice>,
    b: Column<Advice>,
    shared: Column<Advice>,
    f: Column<Fixed>,
    q1: Selector,
    q2: Selector,
    table: [TableColumn; 2],
}

/// Two regions. The first enables `q1` and assigns `a`. The second assigns what the
/// constraint reads beside those. With `SHARED` they also assign a column in
/// common, and a floor planner places one after the other. Without it they use no
/// column and no selector in common, and a floor planner places both at one row.
struct OverlapCircuit<P, const CONSTRAINT: u8, const SHARED: bool>(PhantomData<P>);

impl<P: FloorPlanner, const CONSTRAINT: u8, const SHARED: bool> Circuit<Fp>
    for OverlapCircuit<P, CONSTRAINT, SHARED>
{
    type Config = OverlapConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let config = OverlapConfig {
            a: meta.advice_column(),
            b: meta.advice_column(),
            shared: meta.advice_column(),
            f: meta.fixed_column(),
            q1: meta.complex_selector(),
            q2: meta.complex_selector(),
            table: [(); 2].map(|()| meta.lookup_table_column()),
        };
        let OverlapConfig {
            a,
            b,
            f,
            q1,
            q2,
            table,
            ..
        } = config.clone();
        match CONSTRAINT {
            LOOKUP_WITH_TWO_SELECTORS => {
                meta.lookup(|meta| {
                    let a = meta.query_selector(q1) * meta.query_advice(a, Rotation::cur());
                    let b = meta.query_selector(q2) * meta.query_advice(b, Rotation::cur());
                    vec![(a, table[0]), (b, table[1])]
                });
            }
            GATE_WITH_TWO_SELECTORS => meta.create_gate("q1 * a - q2 * b", |meta| {
                let a = meta.query_selector(q1) * meta.query_advice(a, Rotation::cur());
                let b = meta.query_selector(q2) * meta.query_advice(b, Rotation::cur());
                vec![a - b]
            }),
            LOOKUP_WITH_A_FIXED_GUARD => {
                meta.lookup(|meta| {
                    let a = meta.query_selector(q1) * meta.query_advice(a, Rotation::cur());
                    let b = meta.query_fixed(f) * meta.query_advice(b, Rotation::cur());
                    vec![(a, table[0]), (b, table[1])]
                });
            }
            LOOKUP_WITH_A_FIXED_TERM => {
                meta.lookup(|meta| {
                    let a = meta.query_advice(a, Rotation::cur());
                    let f = meta.query_fixed(f);
                    vec![(meta.query_selector(q1) * (a + f), table[0])]
                });
            }
            _ => unreachable!(),
        }
        config
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let known = |value: u64| Value::known(Fp::from(value));
        // The rows of each table, which every constraint holds on a row that no
        // region uses, and on a row that both regions use.
        let rows: &[[u64; 2]] = match CONSTRAINT {
            LOOKUP_WITH_A_FIXED_TERM => &[[0, 0], [6, 0]],
            _ => &[[0, 0], [5, 7]],
        };
        layouter.assign_table(
            || "table",
            |mut table| {
                for (offset, row) in rows.iter().enumerate() {
                    for (column, value) in config.table.iter().zip(row) {
                        table.assign_cell(|| "cell", *column, offset, || known(*value))?;
                    }
                }
                Ok(())
            },
        )?;
        layouter.assign_region(
            || "enables q1",
            |mut region| {
                config.q1.enable(&mut region, 0)?;
                region.assign_advice(|| "a", config.a, 0, || known(5))?;
                if SHARED {
                    region.assign_advice(|| "shared", config.shared, 0, || known(0))?;
                }
                Ok(())
            },
        )?;
        layouter.assign_region(
            || "beside it",
            |mut region| {
                match CONSTRAINT {
                    LOOKUP_WITH_TWO_SELECTORS => {
                        config.q2.enable(&mut region, 0)?;
                        region.assign_advice(|| "b", config.b, 0, || known(7))?;
                    }
                    GATE_WITH_TWO_SELECTORS => {
                        config.q2.enable(&mut region, 0)?;
                        region.assign_advice(|| "b", config.b, 0, || known(5))?;
                    }
                    LOOKUP_WITH_A_FIXED_GUARD => {
                        region.assign_fixed(|| "f", config.f, 0, || known(1))?;
                        region.assign_advice(|| "b", config.b, 0, || known(7))?;
                    }
                    LOOKUP_WITH_A_FIXED_TERM => {
                        region.assign_fixed(|| "f", config.f, 0, || known(1))?;
                    }
                    _ => unreachable!(),
                }
                if SHARED {
                    region.assign_advice(|| "shared", config.shared, 0, || known(0))?;
                }
                Ok(())
            },
        )
    }
}

fn verify<P: FloorPlanner, const CONSTRAINT: u8, const SHARED: bool>() -> Vec<VerifyFailure> {
    let circuit = OverlapCircuit::<P, CONSTRAINT, SHARED>(PhantomData);
    MockProver::run(4, &circuit, vec![])
        .unwrap()
        .verify()
        .err()
        .unwrap_or_default()
}

/// The regions as a floor planner places them, after the region of the table.
fn first() -> metadata::Region {
    (1, "enables q1").into()
}

fn second() -> metadata::Region {
    (2, "beside it").into()
}

fn overlap(
    first_region: impl Into<metadata::CellOwner>,
    other_region: metadata::Region,
    column: impl Into<RegionColumn>,
) -> VerifyFailure {
    VerifyFailure::RegionFootprintsOverlap {
        first_region: first_region.into(),
        other_region,
        column: column.into(),
        row: 0,
    }
}

fn overlap_failures<P: FloorPlanner>() {
    let OverlapConfig { f, q1, q2, .. } =
        OverlapCircuit::<P, LOOKUP_WITH_TWO_SELECTORS, false>::configure(
            &mut ConstraintSystem::default(),
        );
    let f = Column::<Any>::from(f);
    // Each region enables one selector of the constraint, and has the other.
    assert_eq!(
        verify::<P, LOOKUP_WITH_TWO_SELECTORS, false>(),
        vec![
            overlap(first(), second(), q1),
            overlap(first(), second(), q2)
        ]
    );
    assert_eq!(
        verify::<P, GATE_WITH_TWO_SELECTORS, false>(),
        vec![
            overlap(first(), second(), q1),
            overlap(first(), second(), q2)
        ]
    );
    // The second region assigns the guard that the first reads as zero, and has
    // the selector that the first enables.
    assert_eq!(
        verify::<P, LOOKUP_WITH_A_FIXED_GUARD, false>(),
        vec![
            overlap(first(), second(), f),
            overlap(first(), second(), q1)
        ]
    );
    // The second region uses no constraint, and assigns a cell of the first.
    assert_eq!(
        verify::<P, LOOKUP_WITH_A_FIXED_TERM, false>(),
        vec![overlap(first(), second(), f)]
    );
}

/// Placed at different rows, no region is laid over another, and each constraint
/// fails on the values of its own region.
fn no_overlap_failures<P: FloorPlanner>() {
    let is_overlap =
        |failure: &VerifyFailure| matches!(failure, VerifyFailure::RegionFootprintsOverlap { .. });
    for failures in [
        verify::<P, LOOKUP_WITH_TWO_SELECTORS, true>(),
        verify::<P, GATE_WITH_TWO_SELECTORS, true>(),
        verify::<P, LOOKUP_WITH_A_FIXED_GUARD, true>(),
        verify::<P, LOOKUP_WITH_A_FIXED_TERM, true>(),
    ] {
        assert!(!failures.is_empty());
        assert!(!failures.iter().any(is_overlap), "{failures:?}");
    }
}

#[test]
fn a_region_laid_over_another_is_reported() {
    overlap_failures::<SimpleFloorPlanner>();
    overlap_failures::<V1>();
}

#[test]
fn regions_at_different_rows_are_not_laid_over_each_other() {
    no_overlap_failures::<SimpleFloorPlanner>();
    no_overlap_failures::<V1>();
}

/// A region uses a gate that reads the column in which the floor planner places
/// constants, at a row where the region leaves that column unassigned.
struct ConstantCircuit;

impl Circuit<Fp> for ConstantCircuit {
    type Config = (Column<Advice>, Column<Fixed>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let a = meta.advice_column();
        let constants = meta.fixed_column();
        let q = meta.selector();
        meta.enable_equality(a);
        meta.enable_constant(constants);
        meta.create_gate("a = constants", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::cur());
            let constants = meta.query_fixed(constants);
            vec![q * (a - constants)]
        });
        (a, constants, q)
    }

    fn synthesize(
        &self,
        (a, _, q): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "reads the constants column",
            |mut region| {
                q.enable(&mut region, 0)?;
                region.assign_advice_from_constant(|| "seven", a, 0, Fp::from(7))?;
                Ok(())
            },
        )
    }
}

#[test]
fn a_constant_laid_over_a_region_is_reported() {
    // The region reads the constants column as zero, and the gate holds only
    // because the floor planner puts the constant seven in the cell that it reads.
    assert_eq!(
        MockProver::run(4, &ConstantCircuit, vec![])
            .unwrap()
            .verify(),
        Err(vec![overlap(
            metadata::CellOwner::OutsideRegion,
            (0, "reads the constants column").into(),
            Column::new(0, Any::Fixed),
        )])
    );
}

/// Two regions that each use a gate that reads the fixed column `f`, which neither
/// assigns. With `SAME_ROWS` the regions have no column in common, so a floor
/// planner may place both at one row.
struct SharedZeroCircuit<P, const SAME_ROWS: bool>(PhantomData<P>);

impl<P: FloorPlanner, const SAME_ROWS: bool> Circuit<Fp> for SharedZeroCircuit<P, SAME_ROWS> {
    type Config = ([Column<Advice>; 2], Column<Advice>, [Selector; 2]);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = [meta.advice_column(), meta.advice_column()];
        let common = meta.advice_column();
        let f = meta.fixed_column();
        let selectors = [meta.selector(), meta.selector()];
        for (name, advice, selector) in [
            ("a = f", advice[0], selectors[0]),
            ("b = f", advice[1], selectors[1]),
        ] {
            meta.create_gate(name, |meta| {
                let q = meta.query_selector(selector);
                let advice = meta.query_advice(advice, Rotation::cur());
                let f = meta.query_fixed(f);
                vec![q * (advice - f)]
            });
        }
        (advice, common, selectors)
    }

    fn synthesize(
        &self,
        (advice, common, selectors): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        for (index, name) in ["first", "second"].into_iter().enumerate() {
            layouter.assign_region(
                || name,
                |mut region| {
                    selectors[index].enable(&mut region, 0)?;
                    let zero = || Value::known(Fp::zero());
                    region.assign_advice(|| "zero", advice[index], 0, zero)?;
                    if !SAME_ROWS {
                        region.assign_advice(|| "common", common, 0, zero)?;
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

#[test]
fn a_fixed_cell_that_two_regions_read_and_neither_assigns_is_reported() {
    // The cell is zero for both regions, so each gate holds, and the cell is in
    // the footprint of each.
    assert_eq!(
        MockProver::run(
            4,
            &SharedZeroCircuit::<SimpleFloorPlanner, true>(PhantomData),
            vec![]
        )
        .unwrap()
        .verify(),
        Err(vec![overlap(
            metadata::Region::from((0, "first")),
            (1, "second").into(),
            Column::new(0, Any::Fixed),
        )])
    );
}

#[test]
fn regions_at_different_rows_do_not_read_the_fixed_cells_of_each_other() {
    assert_eq!(
        MockProver::run(
            4,
            &SharedZeroCircuit::<SimpleFloorPlanner, false>(PhantomData),
            vec![]
        )
        .unwrap()
        .verify(),
        Ok(())
    );
    assert_eq!(
        MockProver::run(4, &SharedZeroCircuit::<V1, false>(PhantomData), vec![])
            .unwrap()
            .verify(),
        Ok(())
    );
}

/// Two regions that each use a gate with the selector `shared`, which neither
/// enables. With `SAME_ROWS` the regions have no column in common, so a floor
/// planner may place both at one row.
struct SharedSelectorCircuit<P, const SAME_ROWS: bool>(PhantomData<P>);

impl<P: FloorPlanner, const SAME_ROWS: bool> Circuit<Fp> for SharedSelectorCircuit<P, SAME_ROWS> {
    type Config = ([Column<Advice>; 2], Column<Advice>, [Selector; 2], Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = [meta.advice_column(), meta.advice_column()];
        let common = meta.advice_column();
        let selectors = [meta.complex_selector(), meta.complex_selector()];
        let shared = meta.complex_selector();
        for (name, advice, selector) in [
            ("(q1 + shared) * a", advice[0], selectors[0]),
            ("(q2 + shared) * b", advice[1], selectors[1]),
        ] {
            meta.create_gate(name, |meta| {
                let q = meta.query_selector(selector);
                let shared = meta.query_selector(shared);
                let advice = meta.query_advice(advice, Rotation::cur());
                vec![(q + shared) * advice]
            });
        }
        (advice, common, selectors, shared)
    }

    fn synthesize(
        &self,
        (advice, common, selectors, _): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        for (index, name) in ["first", "second"].into_iter().enumerate() {
            layouter.assign_region(
                || name,
                |mut region| {
                    selectors[index].enable(&mut region, 0)?;
                    let zero = || Value::known(Fp::zero());
                    region.assign_advice(|| "zero", advice[index], 0, zero)?;
                    if !SAME_ROWS {
                        region.assign_advice(|| "common", common, 0, zero)?;
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

#[test]
fn a_selector_that_two_regions_have_and_neither_enables_is_reported() {
    let (.., shared) = SharedSelectorCircuit::<SimpleFloorPlanner, true>::configure(
        &mut ConstraintSystem::default(),
    );
    // The selector is disabled for both regions, so each gate holds, and the
    // selector is in the footprint of each.
    assert_eq!(
        MockProver::run(
            4,
            &SharedSelectorCircuit::<SimpleFloorPlanner, true>(PhantomData),
            vec![]
        )
        .unwrap()
        .verify(),
        Err(vec![overlap(
            metadata::Region::from((0, "first")),
            (1, "second").into(),
            shared,
        )])
    );
}

#[test]
fn regions_at_different_rows_do_not_have_the_selectors_of_each_other() {
    assert_eq!(
        MockProver::run(
            4,
            &SharedSelectorCircuit::<SimpleFloorPlanner, false>(PhantomData),
            vec![]
        )
        .unwrap()
        .verify(),
        Ok(())
    );
    assert_eq!(
        MockProver::run(4, &SharedSelectorCircuit::<V1, false>(PhantomData), vec![])
            .unwrap()
            .verify(),
        Ok(())
    );
}

/// A gate with the polynomials `q1 * a` and `q2 * b`, and two regions that a floor
/// planner places at one row: the first enables `q1` and assigns `a`, and the second
/// enables `q2` and assigns `b`.
struct TwoPolynomialsCircuit<P>(PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for TwoPolynomialsCircuit<P> {
    type Config = (Column<Advice>, Column<Advice>, Selector, Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let config = (
            meta.advice_column(),
            meta.advice_column(),
            meta.selector(),
            meta.selector(),
        );
        meta.create_gate("two polynomials", |meta| {
            let a = meta.query_advice(config.0, Rotation::cur());
            let b = meta.query_advice(config.1, Rotation::cur());
            let q1 = meta.query_selector(config.2);
            let q2 = meta.query_selector(config.3);
            vec![q1 * a, q2 * b]
        });
        config
    }

    fn synthesize(
        &self,
        (a, b, q1, q2): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        for (name, column, selector) in [("first", a, q1), ("second", b, q2)] {
            layouter.assign_region(
                || name,
                |mut region| {
                    selector.enable(&mut region, 0)?;
                    region
                        .assign_advice(|| name, column, 0, || Value::known(Fp::ZERO))
                        .map(|_| ())
                },
            )?;
        }
        Ok(())
    }
}

#[test]
fn regions_at_one_row_do_not_have_the_selectors_of_the_other_polynomials_of_a_gate() {
    assert_eq!(
        MockProver::run(
            4,
            &TwoPolynomialsCircuit::<SimpleFloorPlanner>(PhantomData),
            vec![]
        )
        .unwrap()
        .verify(),
        Ok(())
    );
    assert_eq!(
        MockProver::run(4, &TwoPolynomialsCircuit::<V1>(PhantomData), vec![])
            .unwrap()
            .verify(),
        Ok(())
    );
}

/// A floor planner that places every region at the first row. It places only
/// selectors.
struct EveryRegionAtTheFirstRow;

impl FloorPlanner for EveryRegionAtTheFirstRow {
    fn synthesize<F: Field, CS: Assignment<F>, C: Circuit<F>>(
        cs: &mut CS,
        circuit: &C,
        config: C::Config,
        _: Vec<Column<Fixed>>,
    ) -> Result<(), Error> {
        circuit.synthesize(config, AtTheFirstRow { cs })
    }
}

struct AtTheFirstRow<'a, CS> {
    cs: &'a mut CS,
}

impl<F: Field, CS: Assignment<F>> Layouter<F> for AtTheFirstRow<'_, CS> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.cs.enter_region(name);
        let mut region = RegionAtTheFirstRow { cs: &mut *self.cs };
        let result = assignment((&mut region as &mut dyn RegionLayouter<F>).into());
        self.cs.exit_region();
        result
    }

    fn assign_table<A, N, NR>(&mut self, _: N, _: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        Err(Error::Synthesis)
    }

    fn constrain_instance(&mut self, _: Cell, _: Column<Instance>, _: usize) -> Result<(), Error> {
        Err(Error::Synthesis)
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

struct RegionAtTheFirstRow<'a, CS> {
    cs: &'a mut CS,
}

impl<CS> std::fmt::Debug for RegionAtTheFirstRow<'_, CS> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegionAtTheFirstRow").finish()
    }
}

impl<F: Field, CS: Assignment<F>> RegionLayouter<F> for RegionAtTheFirstRow<'_, CS> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        self.cs.enable_selector(annotation, selector, offset)
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        _: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        _: Column<Advice>,
        _: usize,
        _: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        _: Option<Cell>,
    ) -> Result<Cell, Error> {
        Err(Error::Synthesis)
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        _: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        _: Column<Advice>,
        _: usize,
        _: Assigned<F>,
    ) -> Result<Cell, Error> {
        Err(Error::Synthesis)
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        _: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        _: Column<Instance>,
        _: usize,
        _: Column<Advice>,
        _: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        Err(Error::Synthesis)
    }

    fn instance_value(&mut self, _: Column<Instance>, _: usize) -> Result<Value<F>, Error> {
        Err(Error::Synthesis)
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        _: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        _: Column<Fixed>,
        _: usize,
        _: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        Err(Error::Synthesis)
    }

    fn constrain_constant(&mut self, _: Cell, _: Assigned<F>) -> Result<(), Error> {
        Err(Error::Synthesis)
    }

    fn constrain_equal(&mut self, _: Cell, _: Cell) -> Result<(), Error> {
        Err(Error::Synthesis)
    }
}

/// Two regions that each enable the selector `q` of one gate. The built-in floor
/// planners place regions that enable one selector at different rows.
struct SameSelectorCircuit;

impl Circuit<Fp> for SameSelectorCircuit {
    type Config = Selector;
    type FloorPlanner = EveryRegionAtTheFirstRow;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let f = meta.fixed_column();
        let q = meta.complex_selector();
        meta.create_gate("q * f", |meta| {
            vec![meta.query_selector(q) * meta.query_fixed(f)]
        });
        q
    }

    fn synthesize(&self, q: Self::Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        for name in ["first", "second"] {
            layouter.assign_region(|| name, |mut region| q.enable(&mut region, 0))?;
        }
        Ok(())
    }
}

#[test]
fn a_selector_that_two_regions_enable_at_one_row_is_reported() {
    let q = SameSelectorCircuit::configure(&mut ConstraintSystem::default());
    let failures = MockProver::run(4, &SameSelectorCircuit, vec![])
        .unwrap()
        .verify()
        .unwrap_err();
    let first = || metadata::Region::from((0, "first"));
    assert_eq!(
        failures
            .into_iter()
            .filter(|failure| matches!(failure, VerifyFailure::RegionFootprintsOverlap { .. }))
            .collect::<Vec<_>>(),
        vec![
            overlap(first(), (1, "second").into(), Column::new(0, Any::Fixed)),
            overlap(first(), (1, "second").into(), q),
        ]
    );
}
