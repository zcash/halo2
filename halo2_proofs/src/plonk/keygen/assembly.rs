use std::ops::Range;

use ff::Field;
use pasta_curves::arithmetic::VartimeField;

use super::super::{
    assigned::evaluate_columns_vartime,
    circuit::{
        Advice, Any, Assignment, Circuit, Column, ConstraintSystem, Fixed, FloorPlanner, Instance,
        Selector, TableCell, TableColumn,
    },
    permutation, Assigned, Error,
};
use crate::circuit::{
    Cell, CellAnnotation, NamespaceAnnotation, RegionAnnotation, SelectorAnnotation, Value,
};

/// Assembly to be used in circuit synthesis.
#[derive(Debug)]
pub(in crate::plonk) struct Assembly<F: Field> {
    pub(super) k: u32,
    pub(super) fixed: Vec<Vec<Assigned<F>>>,
    // An explicitly assigned zero occupies its cell just like any other value.
    fixed_assigned: Vec<Vec<bool>>,
    table_columns: Vec<TableColumn>,
    allocated_selectors: Vec<Selector>,
    num_advice_columns: usize,
    pub(super) permutation: permutation::keygen::Assembly,
    pub(super) selectors: Vec<Vec<bool>>,
    // A range of available rows for assignment and copies.
    pub(super) usable_rows: Range<usize>,
    // The advice columns that require binary bindings, and their assigned cells.
    #[cfg(feature = "unstable-hinoki")]
    binary_bound: Vec<usize>,
    #[cfg(feature = "unstable-hinoki")]
    binary_bound_cells: Vec<(usize, usize)>,
}

pub(in crate::plonk) struct Assembled<F: Field> {
    pub(in crate::plonk) cs: ConstraintSystem<F>,
    pub(in crate::plonk) fixed: Vec<Vec<F>>,
    pub(in crate::plonk) permutation: permutation::keygen::Mapping,
    pub(in crate::plonk) usable_rows: Range<usize>,
    pub(in crate::plonk) rows: usize,
    // The assigned cells, as distinct (column index, row) pairs in order, of the
    // advice columns that require binary bindings.
    #[cfg(feature = "unstable-hinoki")]
    pub(in crate::plonk) binary_bound_cells: Vec<(usize, usize)>,
}

pub(in crate::plonk) fn assemble<F, ConcreteCircuit>(
    k: u32,
    cs: ConstraintSystem<F>,
    config: ConcreteCircuit::Config,
    circuit: &ConcreteCircuit,
) -> Result<Assembled<F>, Error>
where
    F: VartimeField,
    ConcreteCircuit: Circuit<F>,
{
    let mut assembly = Assembly::new(k, &cs)?;

    // Synthesize the circuit to obtain URS
    ConcreteCircuit::FloorPlanner::synthesize(
        &mut assembly,
        circuit,
        config,
        cs.constants.clone(),
    )?;

    Ok(assembly.finish(cs))
}

impl<F: Field> Assembly<F> {
    pub(in crate::plonk) fn new(k: u32, cs: &ConstraintSystem<F>) -> Result<Self, Error> {
        cs.validate_queries(cs.selectors.len())?;
        let rows = 1usize.checked_shl(k).ok_or(Error::BoundsFailure)?;
        if rows < cs.minimum_rows() {
            return Err(Error::not_enough_rows_available(k));
        }

        Ok(Self {
            k,
            fixed: vec![vec![Assigned::Zero; rows]; cs.num_fixed_columns],
            fixed_assigned: vec![vec![false; rows]; cs.num_fixed_columns],
            table_columns: cs.table_columns.clone(),
            allocated_selectors: cs.selectors.clone(),
            num_advice_columns: cs.num_advice_columns,
            permutation: permutation::keygen::Assembly::new(rows, &cs.permutation),
            selectors: vec![vec![false; rows]; cs.selectors.len()],
            usable_rows: 0..rows - (cs.blinding_factors() + 1),
            #[cfg(feature = "unstable-hinoki")]
            binary_bound: cs.binary_bound_advice.keys().copied().collect(),
            #[cfg(feature = "unstable-hinoki")]
            binary_bound_cells: Vec::new(),
        })
    }

    fn write_fixed(
        &mut self,
        column: Column<Fixed>,
        row: usize,
        to: impl FnOnce() -> Value<Assigned<F>>,
    ) -> Result<(), Error> {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }
        let column = column.index();
        let assigned = self
            .fixed_assigned
            .get_mut(column)
            .ok_or(Error::BoundsFailure)?;
        if assigned[row] {
            return Err(Error::FixedCellAlreadyAssigned { column, row });
        }
        self.fixed[column][row] = to().assign()?;
        assigned[row] = true;
        Ok(())
    }

    fn fill_fixed(
        &mut self,
        column: Column<Fixed>,
        from_row: usize,
        to: Value<Assigned<F>>,
    ) -> Result<(), Error> {
        if !self.usable_rows.contains(&from_row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        let column = column.index();
        let rows = from_row..self.usable_rows.end;
        let assigned = self
            .fixed_assigned
            .get_mut(column)
            .ok_or(Error::BoundsFailure)?;
        if let Some(row) = rows.clone().find(|&row| assigned[row]) {
            return Err(Error::FixedCellAlreadyAssigned { column, row });
        }
        let filler = to.assign()?;
        self.fixed[column][rows.clone()].fill(filler);
        assigned[rows].fill(true);

        Ok(())
    }
}

impl<F: VartimeField> Assembly<F> {
    pub(in crate::plonk) fn finish(self, cs: ConstraintSystem<F>) -> Assembled<F> {
        let rows = 1usize << self.k;
        let mut fixed = evaluate_columns_vartime(self.fixed);
        let (cs, selector_polys) = cs.compress_selectors(self.selectors);
        fixed.extend(selector_polys);
        #[cfg(feature = "unstable-hinoki")]
        let binary_bound_cells = {
            let mut cells = self.binary_bound_cells;
            cells.sort_unstable();
            cells.dedup();
            cells
        };

        Assembled {
            cs,
            fixed,
            permutation: self.permutation.into_mapping(),
            usable_rows: self.usable_rows,
            rows,
            #[cfg(feature = "unstable-hinoki")]
            binary_bound_cells,
        }
    }
}

impl<F: Field> Assignment<F> for Assembly<F> {
    fn enter_region<NR, N>(&mut self, _: N)
    where
        NR: RegionAnnotation,
        N: FnOnce() -> NR,
    {
        // Do nothing; we don't care about regions in this context.
    }

    fn exit_region(&mut self) {
        // Do nothing; we don't care about regions in this context.
    }

    fn enable_selector<A, AR>(&mut self, _: A, selector: &Selector, row: usize) -> Result<(), Error>
    where
        A: FnOnce() -> AR,
        AR: SelectorAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        if !selector.is_valid(&self.allocated_selectors) {
            return Err(Error::InvalidQuery);
        }
        self.selectors[selector.0][row] = true;

        Ok(())
    }

    fn query_instance(&self, _: Column<Instance>, row: usize) -> Result<Value<F>, Error> {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        // There is no instance in this context.
        Ok(Value::unknown())
    }

    fn assign_advice<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Advice>,
        row: usize,
        _: V,
        _: Cell,
        _: Option<Cell>,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }
        if column.index() >= self.num_advice_columns {
            return Err(Error::InvalidQuery);
        }
        // Record delegated addresses without evaluating any advice.
        #[cfg(feature = "unstable-hinoki")]
        if self.binary_bound.contains(&column.index()) {
            self.binary_bound_cells.push((column.index(), row));
        }
        Ok(())
    }

    fn assign_fixed<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Fixed>,
        row: usize,
        to: V,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        if TableColumn::is_table(column, &self.table_columns) {
            return Err(Error::InvalidQuery);
        }
        self.write_fixed(column, row, || to().into_field())
    }

    fn assign_table_cell<'ann>(
        &mut self,
        _: &dyn Fn() -> Box<dyn CellAnnotation + 'ann>,
        cell: TableCell,
        to: &mut dyn FnMut() -> Value<Assigned<F>>,
    ) -> Result<(), Error> {
        if !cell.column.is_valid(&self.table_columns) {
            return Err(Error::InvalidQuery);
        }
        self.write_fixed(cell.column.inner(), cell.row, to)
    }

    fn fill_table_column(&mut self, start: TableCell, to: Value<Assigned<F>>) -> Result<(), Error> {
        if !start.column.is_valid(&self.table_columns) {
            return Err(Error::InvalidQuery);
        }
        self.fill_fixed(start.column.inner(), start.row, to)
    }

    fn copy(
        &mut self,
        left_column: Column<Any>,
        left_row: usize,
        right_column: Column<Any>,
        right_row: usize,
    ) -> Result<(), Error> {
        if !self.usable_rows.contains(&left_row) || !self.usable_rows.contains(&right_row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        self.permutation
            .copy(left_column, left_row, right_column, right_row)
    }

    fn fill_from_row(
        &mut self,
        column: Column<Fixed>,
        from_row: usize,
        to: Value<Assigned<F>>,
    ) -> Result<(), Error> {
        if TableColumn::is_table(column, &self.table_columns) {
            return Err(Error::InvalidQuery);
        }
        self.fill_fixed(column, from_row, to)
    }

    fn push_namespace<NR, N>(&mut self, _: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        // Do nothing; we don't care about namespaces in this context.
    }

    fn pop_namespace(&mut self, _: Option<String>) {
        // Do nothing; we don't care about namespaces in this context.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pasta_curves::Fp;

    #[test]
    fn fixed_assignments_and_padding_cannot_overwrite_each_other() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let f = cs.fixed_column();
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .assign_fixed(|| "", f, 2, || Value::known(Fp::ZERO))
            .unwrap();
        let fill = Value::known(Fp::ONE.into());
        assert!(matches!(
            assembly.fill_from_row(f, 1, fill),
            Err(Error::FixedCellAlreadyAssigned { row: 2, .. })
        ));
        // No partial fill before the conflicting row.
        assembly
            .assign_fixed(|| "", f, 1, || Value::known(Fp::ZERO))
            .unwrap();
        assembly.fill_from_row(f, 3, fill).unwrap();
        for row in [2, 3] {
            assert!(matches!(
                assembly.assign_fixed(|| "", f, row, || Value::known(Fp::from(2))),
                Err(Error::FixedCellAlreadyAssigned { .. })
            ));
        }
        assert_eq!(
            &assembly.finish(cs).fixed[0][1..4],
            &[Fp::ZERO, Fp::ZERO, Fp::ONE]
        );
    }

    #[test]
    fn table_and_ordinary_fixed_assignments_cannot_alias() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let stale_fixed = cs.clone().fixed_column();
        let stale_table = cs.clone().lookup_table_column();
        let live = cs.lookup_table_column();
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assert!(matches!(
            assembly.assign_fixed(|| "", stale_fixed, 0, || Value::known(Fp::ZERO)),
            Err(Error::InvalidQuery)
        ));
        let fill = Value::known(Fp::ZERO.into());
        assert!(matches!(
            assembly.fill_from_row(stale_fixed, 0, fill),
            Err(Error::InvalidQuery)
        ));
        assert!(matches!(
            assembly.fill_table_column(
                TableCell {
                    column: stale_table,
                    row: 0
                },
                fill
            ),
            Err(Error::InvalidQuery)
        ));
        let mut write = |t| {
            assembly.assign_table_cell(
                &|| Box::new(""),
                TableCell { column: t, row: 0 },
                &mut || Value::known(Fp::ONE.into()),
            )
        };
        assert!(matches!(write(stale_table), Err(Error::InvalidQuery)));
        write(live).unwrap();
    }
}
