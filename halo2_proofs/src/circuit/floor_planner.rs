//! Implementations of common circuit floor planners.

pub(super) mod single_pass;

mod v1;
pub use v1::{V1Pass, V1};

#[cfg(test)]
mod tests;

use std::fmt;

use ff::Field;

use super::{
    layouter::{RegionColumn, RegionLayouter, RegionShape},
    Cell, CellAnnotation, Region, RegionAnnotation, RegionStart, SelectorAnnotation, Value,
};
use crate::plonk::{Advice, Any, Assigned, Assignment, Column, Error, Fixed, Instance, Selector};

impl Cell {
    fn absolute_row(self, starts: &[RegionStart]) -> Result<usize, Error> {
        starts
            .get(*self.region_index)
            .ok_or(Error::RegionShapeMismatch)?
            .checked_add(self.row_offset)
            .ok_or(Error::BoundsFailure)
    }
}

/// Both planners reserve a rectangle of columns and rows during measurement.
/// A second invocation of the region closure may see values that were unknown
/// during measurement. Check its writes before handing them to the backend.
struct RegionAssignment<'a, F: Field, CS> {
    cs: &'a mut CS,
    starts: &'a [RegionStart],
    shape: RegionShape,
    constants: &'a mut Vec<(Assigned<F>, Cell)>,
}

impl<F: Field, CS> fmt::Debug for RegionAssignment<'_, F, CS> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegionAssignment")
            .field("region_index", &self.shape.region_index)
            .finish()
    }
}

impl<F: Field, CS: Assignment<F>> RegionAssignment<'_, F, CS> {
    fn assign<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.cs.enter_region(name);
        let region: &mut dyn RegionLayouter<F> = self;
        let result = assignment(region.into());
        self.cs.exit_region();
        result
    }

    fn row(&self, column: RegionColumn, offset: usize) -> Result<usize, Error> {
        if offset >= self.shape.row_count || !self.shape.columns.contains(&column) {
            return Err(Error::RegionShapeMismatch);
        }
        self.starts[*self.shape.region_index]
            .checked_add(offset)
            .ok_or(Error::BoundsFailure)
    }
}

impl<F: Field, CS: Assignment<F>> RegionLayouter<F> for RegionAssignment<'_, F, CS> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        self.cs
            .enable_selector(annotation, selector, self.row((*selector).into(), offset)?)
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        let cell = Cell {
            region_index: self.shape.region_index,
            row_offset: offset,
            column: column.into(),
        };
        self.cs.assign_advice(
            annotation,
            column,
            self.row(Column::<Any>::from(column).into(), offset)?,
            to,
            cell,
            copied_from,
        )?;

        Ok(cell)
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        constant: Assigned<F>,
    ) -> Result<Cell, Error> {
        let advice = self.assign_advice(
            annotation,
            column,
            offset,
            &mut || Value::known(constant),
            None,
        )?;
        self.constrain_constant(advice, constant)?;

        Ok(advice)
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.cs.query_instance(instance, row)?;

        let cell =
            self.assign_advice(annotation, advice, offset, &mut || value.to_field(), None)?;

        self.cs.copy(
            cell.column,
            cell.absolute_row(self.starts)?,
            instance.into(),
            row,
        )?;

        Ok((cell, value))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        self.cs.query_instance(instance, row)
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        self.cs.assign_fixed(
            annotation,
            column,
            self.row(Column::<Any>::from(column).into(), offset)?,
            to,
        )?;

        Ok(Cell {
            region_index: self.shape.region_index,
            row_offset: offset,
            column: column.into(),
        })
    }

    fn constrain_constant(&mut self, cell: Cell, constant: Assigned<F>) -> Result<(), Error> {
        self.constants.push((constant, cell));
        Ok(())
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.cs.copy(
            left.column,
            left.absolute_row(self.starts)?,
            right.column,
            right.absolute_row(self.starts)?,
        )?;

        Ok(())
    }
}
