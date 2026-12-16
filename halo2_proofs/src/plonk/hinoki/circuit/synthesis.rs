//! Locate the circuit cells used by delegated hashes during key generation.

use std::fmt;

use pasta_curves::pallas::Base as Fp;

use super::layout::CellAddress;
use crate::{
    circuit::{
        Cell, CellAnnotation, NamespaceAnnotation, RegionAnnotation, SelectorAnnotation, Value,
    },
    plonk::{
        keygen::assembly::{Assembled, Assembly},
        Advice, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error, Fixed,
        FloorPlanner, Instance, Selector, TableCell,
    },
};

/// Return the column part of a [`CellAddress`] for a configured advice column.
pub fn advice_column_index(column: Column<Advice>) -> usize {
    column.index()
}

/// Static circuit data retained after visiting advice cell addresses.
pub struct CircuitLayout(Assembled<Fp>);

impl CircuitLayout {
    /// The binary binding context that the circuit configured for this column, if any.
    pub fn binary_binding_context(&self, column: Column<Advice>) -> Option<&[u8]> {
        self.0
            .cs
            .binary_bound_advice
            .get(&column.index())
            .map(|requirement| requirement.context.as_ref())
    }

    /// Run static synthesis, visiting advice assignments with their region index,
    /// region name, advice column, and absolute row. Advice values are not evaluated.
    /// Use this when the delegated hash boundaries depend on floor planning.
    pub fn from_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        visit: impl FnMut(usize, &str, CellAddress),
    ) -> Result<Self, Error> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let mut assignment = CircuitAssignment {
            assembly: Assembly::new(k, &cs)?,
            visit,
            next: 0,
            current: None,
        };
        C::FloorPlanner::synthesize(&mut assignment, circuit, config, cs.constants.clone())?;
        Ok(Self(assignment.assembly.finish(cs)))
    }
}

impl fmt::Debug for CircuitLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CircuitLayout")
            .field("rows", &self.0.rows)
            .finish_non_exhaustive()
    }
}

struct CircuitAssignment<V> {
    assembly: Assembly<Fp>,
    visit: V,
    next: usize,
    current: Option<(usize, String)>,
}

impl<V: FnMut(usize, &str, CellAddress)> Assignment<Fp> for CircuitAssignment<V> {
    fn enter_region<NR: RegionAnnotation, N: FnOnce() -> NR>(&mut self, name: N) {
        let annotation = name();
        let name = annotation.as_str().to_owned();
        self.assembly.enter_region(|| annotation);
        self.current = Some((self.next, name));
        self.next += 1;
    }

    fn exit_region(&mut self) {
        self.assembly.exit_region();
        self.current = None;
    }

    fn assign_advice<T, VR, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        row: usize,
        to: T,
        cell: Cell,
        copied_from: Option<Cell>,
    ) -> Result<(), Error>
    where
        T: FnOnce() -> Value<VR>,
        VR: Into<Assigned<Fp>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        self.assembly
            .assign_advice(annotation, column, row, to, cell, copied_from)?;
        if let Some((index, name)) = &self.current {
            (self.visit)(*index, name, (column.index(), row));
        }
        Ok(())
    }

    fn enable_selector<A: FnOnce() -> AR, AR: SelectorAnnotation>(
        &mut self,
        annotation: A,
        selector: &Selector,
        row: usize,
    ) -> Result<(), Error> {
        self.assembly.enable_selector(annotation, selector, row)
    }

    fn query_instance(&self, column: Column<Instance>, row: usize) -> Result<Value<Fp>, Error> {
        self.assembly.query_instance(column, row)
    }

    fn assign_fixed<T, VR, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Fixed>,
        row: usize,
        to: T,
    ) -> Result<(), Error>
    where
        T: FnOnce() -> Value<VR>,
        VR: Into<Assigned<Fp>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        self.assembly.assign_fixed(annotation, column, row, to)
    }

    fn assign_table_cell<'ann>(
        &mut self,
        annotation: &dyn Fn() -> Box<dyn CellAnnotation + 'ann>,
        cell: TableCell,
        to: &mut dyn FnMut() -> Value<Assigned<Fp>>,
    ) -> Result<(), Error> {
        self.assembly.assign_table_cell(annotation, cell, to)
    }

    fn fill_table_column(
        &mut self,
        start: TableCell,
        to: Value<Assigned<Fp>>,
    ) -> Result<(), Error> {
        self.assembly.fill_table_column(start, to)
    }

    fn copy(
        &mut self,
        left_column: Column<Any>,
        left_row: usize,
        right_column: Column<Any>,
        right_row: usize,
    ) -> Result<(), Error> {
        self.assembly
            .copy(left_column, left_row, right_column, right_row)
    }

    fn fill_from_row(
        &mut self,
        column: Column<Fixed>,
        from_row: usize,
        to: Value<Assigned<Fp>>,
    ) -> Result<(), Error> {
        self.assembly.fill_from_row(column, from_row, to)
    }

    fn push_namespace<NR: NamespaceAnnotation, N: FnOnce() -> NR>(&mut self, name: N) {
        self.assembly.push_namespace(name);
    }

    fn pop_namespace(&mut self, name: Option<String>) {
        self.assembly.pop_namespace(name);
    }
}
