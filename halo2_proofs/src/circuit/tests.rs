use std::marker::PhantomData;

use ff::Field;
use pasta_curves::Fp;

use super::{
    floor_planner, Cell, CellAnnotation, Layouter, NamespaceAnnotation, RegionAnnotation,
    SelectorAnnotation, SimpleFloorPlanner, Value,
};
use crate::{
    dev::TracingFloorPlanner,
    plonk::{
        Advice, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error, Fixed,
        FloorPlanner, Instance, Selector,
    },
};

#[derive(Default)]
struct Recorder {
    writes: Vec<(Column<Advice>, usize, Cell, Option<Cell>)>,
    copies: Vec<(Column<Any>, usize, Column<Any>, usize)>,
    /// Names entered as namespaces, in order.
    namespaces: Vec<String>,
}

impl Assignment<Fp> for Recorder {
    fn enter_region<NR: RegionAnnotation, N: FnOnce() -> NR>(&mut self, _: N) {}
    fn exit_region(&mut self) {}
    fn enable_selector<A: FnOnce() -> AR, AR: SelectorAnnotation>(
        &mut self,
        _: A,
        _: &Selector,
        _: usize,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn query_instance(&self, _: Column<Instance>, _: usize) -> Result<Value<Fp>, Error> {
        Ok(Value::known(Fp::ONE))
    }
    fn assign_advice<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Advice>,
        row: usize,
        to: V,
        cell: Cell,
        copied_from: Option<Cell>,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<Fp>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        to().assign()?;
        self.writes.push((column, row, cell, copied_from));
        Ok(())
    }
    fn assign_fixed<V, VR, A, AR>(
        &mut self,
        _: A,
        _: Column<Fixed>,
        _: usize,
        _: V,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<Fp>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        Ok(())
    }
    fn copy(
        &mut self,
        left: Column<Any>,
        left_row: usize,
        right: Column<Any>,
        right_row: usize,
    ) -> Result<(), Error> {
        self.copies.push((left, left_row, right, right_row));
        Ok(())
    }
    fn fill_from_row(
        &mut self,
        _: Column<Fixed>,
        _: usize,
        _: Value<Assigned<Fp>>,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn push_namespace<NR: NamespaceAnnotation, N: FnOnce() -> NR>(&mut self, name_fn: N) {
        self.namespaces.push(name_fn().as_str().to_owned());
    }
    fn pop_namespace(&mut self, _: Option<String>) {}
}

struct MetadataCircuit<P>(PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for MetadataCircuit<P> {
    type Config = (Column<Advice>, Column<Instance>, Column<Fixed>);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }
    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        let constant = meta.fixed_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        meta.enable_constant(constant);
        (advice, instance, constant)
    }
    fn synthesize(
        &self,
        (advice, instance, _): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let source = layouter.assign_region(
            || "source",
            |mut region| region.assign_advice(|| "ordinary", advice, 2, || Value::known(Fp::ONE)),
        )?;
        layouter.assign_region(
            || "copies and non-copies",
            |mut region| {
                let copied = source.copy_advice(|| "cross-region", &mut region, advice, 0)?;
                copied.copy_advice(|| "self-copy", &mut region, advice, 0)?;
                region.assign_advice_from_constant(|| "constant", advice, 1, Fp::ONE)?;
                region.assign_advice_from_instance(|| "instance", instance, 0, advice, 2)?;
                Ok(())
            },
        )
    }
}

fn coordinates(cell: Cell) -> (usize, usize, Column<Any>) {
    (*cell.region_index, cell.row_offset, cell.column)
}

fn check_metadata<P: FloorPlanner>() {
    let mut meta = ConstraintSystem::default();
    let config = MetadataCircuit::<P>::configure(&mut meta);
    let mut recorder = Recorder::default();
    P::synthesize(
        &mut recorder,
        &MetadataCircuit::<P>(PhantomData),
        config,
        vec![config.2],
    )
    .unwrap();
    let writes = &recorder.writes;
    assert_eq!(writes.len(), 5);
    assert_eq!(coordinates(writes[0].2), (0, 2, config.0.into()));
    assert!(writes[0].3.is_none());
    assert_eq!(coordinates(writes[1].2), (1, 0, config.0.into()));
    assert_eq!(coordinates(writes[1].3.unwrap()), coordinates(writes[0].2));
    assert_eq!(coordinates(writes[2].2), coordinates(writes[1].2));
    assert_eq!(coordinates(writes[2].3.unwrap()), coordinates(writes[1].2));
    assert!(writes[3].3.is_none());
    assert!(writes[4].3.is_none());
    // Region placement can differ between planners; at least one logical offset differs
    // from its physical row, and copy constraints must use the physical coordinates.
    assert!(writes.iter().any(|write| write.1 != write.2.row_offset));
    assert!(writes.iter().all(|write| write.0 == config.0));
    assert!(recorder.copies.contains(&(
        config.0.into(),
        writes[1].1,
        config.0.into(),
        writes[0].1,
    )));
    assert!(recorder.copies.contains(&(
        config.0.into(),
        writes[1].1,
        config.0.into(),
        writes[1].1,
    )));
}

#[test]
fn advice_copy_metadata_reaches_assignment() {
    check_metadata::<SimpleFloorPlanner>();
    check_metadata::<floor_planner::V1>();
    check_metadata::<TracingFloorPlanner<SimpleFloorPlanner>>();
    check_metadata::<TracingFloorPlanner<floor_planner::V1>>();
}
