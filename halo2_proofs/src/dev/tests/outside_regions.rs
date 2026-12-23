use alloc::vec::Vec;
use std::ops::Range;

use pasta_curves::Fp;

use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    dev::{metadata::CellOwner, MockProver, VerifyFailure},
    plonk::{
        Advice, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error, Fixed,
        TableColumn,
    },
};

/// The floor planner assigns one constant at row zero of fixed column zero, and pads
/// the table in fixed column one from row two.
struct ConstantAndTable;

impl Circuit<Fp> for ConstantAndTable {
    type Config = (Column<Advice>, TableColumn);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        meta.enable_equality(advice);
        let constants = meta.fixed_column();
        meta.enable_constant(constants);
        (advice, meta.lookup_table_column())
    }

    fn synthesize(
        &self,
        (advice, table): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "constant",
            |mut region| {
                region.assign_advice_from_constant(|| "seven", advice, 0, Fp::from(7))?;
                Ok(())
            },
        )?;
        layouter.assign_table(
            || "table",
            |mut table_cells| {
                for row in 0..2 {
                    table_cells.assign_cell(
                        || "row",
                        table,
                        row,
                        || Value::known(Fp::from(row as u64)),
                    )?;
                }
                Ok(())
            },
        )
    }
}

fn prover() -> MockProver<Fp> {
    MockProver::run(4, &ConstantAndTable, vec![]).unwrap()
}

fn constants() -> Column<Fixed> {
    Column::new(0, Fixed)
}

fn table() -> Column<Fixed> {
    Column::new(1, Fixed)
}

/// Replays the backend events of a floor planner that lays a region over a cell.
fn overlapping_region(column: Column<Fixed>, row: usize, value: u64) -> MockProver<Fp> {
    let mut prover = prover();
    prover.enter_region(|| "overlap");
    prover
        .assign_fixed(|| "overlap", column, row, || Value::known(Fp::from(value)))
        .unwrap();
    prover.exit_region();
    prover
}

#[test]
fn constants_and_table_padding_are_assigned_once() {
    assert_eq!(prover().verify(), Ok(()));
}

#[test]
fn a_region_may_not_assign_a_constant_that_the_planner_placed() {
    // The region writes the value that the constant already has.
    assert_eq!(
        overlapping_region(constants(), 0, 7).verify(),
        Err(vec![VerifyFailure::CellAssignedInMultipleRegions {
            first_region: CellOwner::OutsideRegion,
            other_region: (2, "overlap").into(),
            column: constants().into(),
            row: 0,
        }])
    );
    // The planner placed no constant in the next row of the column.
    assert_eq!(overlapping_region(constants(), 1, 7).verify(), Ok(()));
}

#[test]
fn a_cell_outside_any_region_is_assigned_once() {
    let failures = |column: Column<Fixed>, rows: Range<usize>| {
        Err(rows
            .map(|row| VerifyFailure::CellAssignedMultipleTimes {
                region: CellOwner::OutsideRegion,
                column: column.into(),
                row,
            })
            .collect::<Vec<_>>())
    };

    let mut repeated_constant = prover();
    repeated_constant
        .assign_fixed(|| "constant", constants(), 0, || Value::known(Fp::from(7)))
        .unwrap();
    assert_eq!(repeated_constant.verify(), failures(constants(), 0..1));

    let mut constant_in_padding = prover();
    constant_in_padding
        .assign_fixed(|| "constant", table(), 6, || Value::known(Fp::from(0)))
        .unwrap();
    assert_eq!(constant_in_padding.verify(), failures(table(), 6..7));

    // Two paddings of one column share every row from the later of their first rows
    // through the last usable row.
    let mut repeated_padding = prover();
    repeated_padding
        .fill_from_row(table(), 4, Value::known(Assigned::from(Fp::from(0))))
        .unwrap();
    let usable_rows = repeated_padding.usable_rows.end;
    assert_eq!(repeated_padding.verify(), failures(table(), 4..usable_rows));

    let mut new_constant = prover();
    new_constant
        .assign_fixed(|| "constant", constants(), 1, || Value::known(Fp::from(7)))
        .unwrap();
    assert_eq!(new_constant.verify(), Ok(()));
}

/// A table of two rows, and a region that writes `OFFSET` of a fixed column. With
/// `SHARED`, the fixed column is the column of the table.
struct TableAndRegion<const SHARED: bool, const OFFSET: usize>;

impl<const SHARED: bool, const OFFSET: usize> Circuit<Fp> for TableAndRegion<SHARED, OFFSET> {
    type Config = (TableColumn, Column<Fixed>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        // A table column does not give out its fixed column. A clone of the
        // constraint system allocates a fixed column with the same index.
        let alias = meta.clone().fixed_column();
        let table = meta.lookup_table_column();
        let own = meta.fixed_column();
        (table, if SHARED { alias } else { own })
    }

    fn synthesize(
        &self,
        (table_column, fixed): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_table(
            || "table",
            |mut table| {
                for row in 0..2 {
                    table.assign_cell(
                        || "cell",
                        table_column,
                        row,
                        || Value::known(Fp::from(row as u64)),
                    )?;
                }
                Ok(())
            },
        )?;
        layouter.assign_region(
            || "region",
            |mut region| {
                region
                    .assign_fixed(|| "cell", fixed, OFFSET, || Value::known(Fp::from(7)))
                    .map(|_| ())
            },
        )
    }
}

fn table_and_region<const SHARED: bool, const OFFSET: usize>() -> Result<(), Vec<VerifyFailure>> {
    MockProver::run(4, &TableAndRegion::<SHARED, OFFSET>, vec![])
        .unwrap()
        .verify()
}

/// The failure of the region that writes a row of the table column.
fn shared_cell(first_region: CellOwner, row: usize) -> Result<(), Vec<VerifyFailure>> {
    Err(vec![VerifyFailure::CellAssignedInMultipleRegions {
        first_region,
        other_region: (1, "region").into(),
        column: Column::new(0, Any::Fixed),
        row,
    }])
}

#[test]
fn a_region_with_its_own_fixed_column_is_accepted() {
    assert_eq!(table_and_region::<false, 1>(), Ok(()));
    assert_eq!(table_and_region::<false, 5>(), Ok(()));
}

#[test]
fn a_region_may_not_assign_a_row_of_a_table() {
    assert_eq!(
        table_and_region::<true, 1>(),
        shared_cell((0, "table").into(), 1)
    );
}

#[test]
fn a_region_may_not_assign_the_padding_of_a_table() {
    // The table layouter fills the column from the row after the last of the table,
    // outside the region of the table.
    assert_eq!(
        table_and_region::<true, 2>(),
        shared_cell(CellOwner::OutsideRegion, 2)
    );
    assert_eq!(
        table_and_region::<true, 5>(),
        shared_cell(CellOwner::OutsideRegion, 5)
    );
}
