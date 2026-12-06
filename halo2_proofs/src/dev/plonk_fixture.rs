//! Read-only access to synthesized PLONK fixtures.

use ff::Field;

use crate::plonk::{Advice, AdviceQuery, Any, Column, Expression, FixedQuery, InstanceQuery};

use super::{CellValue, MockProver};

/// Ordered columns and constraints of a synthesized fixture.
#[derive(Debug)]
pub struct PlonkLayout<F: Field> {
    /// Maximum constraint degree.
    pub degree: usize,
    /// Number of fixed columns, including compressed selectors.
    pub num_fixed_columns: usize,
    /// Number of advice columns.
    pub num_advice_columns: usize,
    /// Number of public input columns.
    pub num_instance_columns: usize,
    /// Column kind and index for each copy-permutation column.
    pub copy_columns: Vec<(Any, usize)>,
    /// Gate constraints in synthesis order.
    pub gates: Vec<Vec<Expression<F>>>,
    /// Lookup arguments in synthesis order.
    pub lookups: Vec<Lookup<F>>,
    /// Rotations used by the circuit's queries.
    pub rotations: Vec<i32>,
}

/// Ordered lookup input and table expressions.
#[derive(Debug)]
pub struct Lookup<F: Field> {
    /// Expressions for one tuple in the input.
    pub inputs: Vec<Expression<F>>,
    /// Expressions for one tuple in the table.
    pub table: Vec<Expression<F>>,
}

/// Read-only access to the layout and assignments of a prover fixture.
#[derive(Debug)]
pub struct PlonkFixture<'a, F: Field>(&'a MockProver<F>);

impl<F: Field> MockProver<F> {
    /// Borrow this synthesis as a typed PLONK fixture.
    pub fn plonk_fixture(&self) -> PlonkFixture<'_, F> {
        PlonkFixture(self)
    }
}

impl<F: Field> PlonkFixture<'_, F> {
    /// Copy the compressed constraint system's ordered metadata.
    pub fn layout(&self) -> PlonkLayout<F> {
        let cs = &self.0.cs;
        PlonkLayout {
            degree: cs.degree(),
            num_fixed_columns: cs.num_fixed_columns,
            num_advice_columns: cs.num_advice_columns,
            num_instance_columns: cs.num_instance_columns,
            copy_columns: cs
                .permutation
                .get_columns()
                .into_iter()
                .map(|column| (*column.column_type(), column.index()))
                .collect(),
            gates: cs
                .gates
                .iter()
                .map(|gate| gate.polynomials().to_vec())
                .collect(),
            lookups: cs
                .lookups
                .iter()
                .map(|lookup| Lookup {
                    inputs: lookup.input_expressions.clone(),
                    table: lookup.table_expressions.clone(),
                })
                .collect(),
            rotations: cs
                .advice_queries
                .iter()
                .map(|(_, rotation)| rotation.0)
                .chain(cs.fixed_queries.iter().map(|(_, rotation)| rotation.0))
                .chain(cs.instance_queries.iter().map(|(_, rotation)| rotation.0))
                .collect(),
        }
    }

    /// Return the pinned description used to compare fixture shapes.
    pub fn shape(&self) -> String {
        format!("{:?}", self.0.cs.pinned())
    }

    /// Return the log of the row count.
    pub fn row_log(&self) -> u32 {
        self.0.k
    }

    /// Return the number of usable rows.
    pub fn active_rows(&self) -> usize {
        self.0.usable_rows.end
    }

    /// Borrow the target (column, row) for each cell in the copy permutation.
    pub fn permutation(&self) -> &[Vec<(usize, usize)>] {
        &self.0.permutation.mapping
    }

    /// Read fixed columns, treating unassigned cells as zero.
    pub fn fixed(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .fixed
            .iter()
            .map(|column| column.iter().map(cell_value::<F>))
    }

    /// Read advice columns, treating unassigned cells as zero.
    pub fn advice(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .advice
            .iter()
            .map(|column| column.iter().map(cell_value::<F>))
    }

    /// Iterate the advice cells assigned in each region, as the region's name
    /// and the (column, row) of the cell. The order is unspecified.
    pub fn assigned_advice(&self) -> impl Iterator<Item = (&str, usize, usize)> + '_ {
        self.0.regions.iter().flat_map(|region| {
            region
                .cells
                .iter()
                .filter(|(column, _)| *column.column_type() == Any::Advice)
                .map(|(column, row)| (region.name.as_str(), column.index(), *row))
        })
    }

    /// Read public input columns padded with zeros to the row count.
    pub fn instances(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .instance
            .iter()
            .map(|column| column.iter().map(|value| value.value()))
    }
}

fn cell_value<F: Field>(cell: &CellValue<F>) -> F {
    match cell {
        CellValue::Assigned(value) => *value,
        CellValue::Unassigned | CellValue::Poison(_) => F::ZERO,
    }
}

/// Return an advice column's index among the advice columns.
pub fn advice_column_index(column: Column<Advice>) -> usize {
    column.index()
}

/// Return a fixed query's column index and row rotation.
pub fn fixed_query(query: FixedQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}

/// Return an advice query's column index and row rotation.
pub fn advice_query(query: AdviceQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}

/// Return an instance query's column index and row rotation.
pub fn instance_query(query: InstanceQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}
