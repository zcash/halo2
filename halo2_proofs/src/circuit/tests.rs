use std::marker::PhantomData;

use ff::Field;
use pasta_curves::Fp;

use super::{
    floor_planner, Cell, CellAnnotation, ComponentId, Layouter, NamespaceAnnotation,
    RegionAnnotation, SelectorAnnotation, SimpleFloorPlanner, Value,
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
    /// Namespaces entered, as `(name, component)` pairs. The component is cloned out
    /// because the annotation itself only lives for the duration of the call.
    namespaces: Vec<(String, Option<ComponentId>)>,
    /// The name and the type of each advice cell written, in order.
    cell_types: Vec<(String, Option<String>)>,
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
        annotation: A,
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
        let annotation = annotation();
        self.cell_types.push((
            annotation.as_str().to_owned(),
            annotation.cell_type().map(str::to_owned),
        ));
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
        let annotation = name_fn();
        self.namespaces.push((
            annotation.as_str().to_owned(),
            annotation.component().cloned(),
        ));
    }
    fn pop_namespace(&mut self, _: Option<String>) {}
}

struct MetadataCircuit<P>(PhantomData<P>);

/// A namespace annotation that carries a component.
struct SinsemillaNamespace(ComponentId);

impl NamespaceAnnotation for SinsemillaNamespace {
    fn as_str(&self) -> &str {
        "sinsemilla"
    }

    fn component(&self) -> Option<&ComponentId> {
        Some(&self.0)
    }
}

/// A cell annotation that borrows its name and carries the type of the cell's value.
struct TypedCell<'a>(&'a str);

impl CellAnnotation for TypedCell<'_> {
    fn as_str(&self) -> &str {
        self.0
    }

    fn cell_type(&self) -> Option<&str> {
        Some("pallas::Base")
    }
}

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
        // The name is borrowed from a local, so the annotation is not `'static`.
        let name = String::from("ordinary");
        let name = name.as_str();
        let source = layouter.assign_region(
            || "source",
            |mut region| {
                region.assign_advice(|| TypedCell(name), advice, 2, || Value::known(Fp::ONE))
            },
        )?;
        let mut layouter =
            layouter.namespace(|| SinsemillaNamespace(ComponentId::new("sinsemilla")));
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
    // A cell annotation's type must reach the backend with its name.
    assert_eq!(
        recorder.cell_types[0],
        ("ordinary".to_owned(), Some("pallas::Base".to_owned()))
    );
    assert_eq!(recorder.cell_types[1], ("cross-region".to_owned(), None));
    // A namespace annotation's component must reach the backend, so a transcription
    // can group the regions beneath it under one component.
    assert_eq!(
        recorder.namespaces,
        [(
            "sinsemilla".to_owned(),
            Some(ComponentId::new("sinsemilla"))
        )]
        .into_iter()
        .collect::<Vec<_>>()
    );
}

#[test]
fn advice_copy_metadata_reaches_assignment() {
    check_metadata::<SimpleFloorPlanner>();
    check_metadata::<floor_planner::V1>();
    check_metadata::<TracingFloorPlanner<SimpleFloorPlanner>>();
    check_metadata::<TracingFloorPlanner<floor_planner::V1>>();
}
