use alloc::vec::Vec;
use ff::Field;
use pasta_curves::Fp;

use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Table, Value},
    dev::{MockProver, VerifyFailure},
    plonk::{
        Any, Circuit, Column, ConstraintSystem, Error, Expression, Fixed, TableColumn, TableError,
    },
};

/// The second table assigns offsets zero and one of each of its two columns.
const VALID: u8 = 0;
/// The second table assigns offset zero of its first column twice.
const FIRST_CELL_ASSIGNED_TWICE: u8 = 1;
/// The second table assigns offset one of its first column twice.
const LATER_CELL_ASSIGNED_TWICE: u8 = 2;
/// The second table assigns offsets zero and two of its first column, and offsets
/// zero through two of its second.
const OFFSET_SKIPPED: u8 = 3;
/// The second table assigns two offsets of its first column and three of its second.
const LENGTHS_DIFFER: u8 = 4;
/// The second table also assigns the two offsets of the column of the first table.
const COLUMN_SHARED: u8 = 5;
/// The second table first assigns the column of the first table, and its closure
/// returns any error of those assignments, whatever the circuit does with errors.
const COLUMN_SHARED_AND_CLOSURE_FAILS: u8 = 6;

/// Two lookup tables: the first of one column, and the second of two columns.
///
/// Two lookups use both columns of the second table, and a third lookup uses only
/// its second column. Each looks up zeros, which every table here contains.
///
/// With `RETURN_ERRORS`, the circuit returns each error of an assignment from its
/// synthesis. Without, it drops them and carries on.
struct Tables<const DEFECT: u8, const RETURN_ERRORS: bool>;

impl<const DEFECT: u8, const RETURN_ERRORS: bool> Tables<DEFECT, RETURN_ERRORS> {
    fn handle(result: Result<(), Error>) -> Result<(), Error> {
        if RETURN_ERRORS {
            result
        } else {
            Ok(())
        }
    }

    fn assign(table: &mut Table<'_, Fp>, column: TableColumn, offset: usize) -> Result<(), Error> {
        Self::handle(table.assign_cell(
            || "cell",
            column,
            offset,
            || Value::known(Fp::from(offset as u64)),
        ))
    }
}

impl<const DEFECT: u8, const RETURN_ERRORS: bool> Circuit<Fp> for Tables<DEFECT, RETURN_ERRORS> {
    type Config = [TableColumn; 3];
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let columns = [(); 3].map(|()| meta.lookup_table_column());
        let zeros = |columns: &[TableColumn]| -> Vec<_> {
            columns
                .iter()
                .map(|column| (Expression::Constant(Fp::ZERO), *column))
                .collect()
        };
        meta.lookup(|_| zeros(&columns[1..]));
        meta.lookup(|_| zeros(&columns[1..]));
        meta.lookup(|_| zeros(&columns[2..]));
        columns
    }

    fn synthesize(
        &self,
        [first, second, third]: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_table(
            || "first",
            |mut table| {
                Self::assign(&mut table, first, 0)?;
                Self::assign(&mut table, first, 1)
            },
        )?;
        Self::handle(layouter.assign_table(
            || "second",
            |mut table| {
                for offset in 0..2 {
                    if DEFECT == COLUMN_SHARED {
                        Self::assign(&mut table, first, offset)?;
                    }
                    if DEFECT == COLUMN_SHARED_AND_CLOSURE_FAILS {
                        table.assign_cell(|| "cell", first, offset, || Value::known(Fp::ZERO))?;
                    }
                }
                Self::assign(&mut table, second, 0)?;
                if DEFECT == FIRST_CELL_ASSIGNED_TWICE {
                    Self::assign(&mut table, second, 0)?;
                }
                if DEFECT != OFFSET_SKIPPED {
                    Self::assign(&mut table, second, 1)?;
                }
                if DEFECT == LATER_CELL_ASSIGNED_TWICE {
                    Self::assign(&mut table, second, 1)?;
                }
                if DEFECT == OFFSET_SKIPPED {
                    Self::assign(&mut table, second, 2)?;
                }
                let third_length = match DEFECT {
                    OFFSET_SKIPPED | LENGTHS_DIFFER => 3,
                    _ => 2,
                };
                for offset in 0..third_length {
                    Self::assign(&mut table, third, offset)?;
                }
                Ok(())
            },
        ))
    }
}

fn run<const DEFECT: u8, const RETURN_ERRORS: bool>() -> Result<MockProver<Fp>, Error> {
    MockProver::run(4, &Tables::<DEFECT, RETURN_ERRORS>, vec![])
}

/// The failures of a circuit that drops the errors of its assignments.
fn dropped<const DEFECT: u8>() -> Result<(), Vec<VerifyFailure>> {
    run::<DEFECT, false>().unwrap().verify()
}

/// The error that `MockProver::run` returns when the circuit returns the errors of
/// its assignments, which is that of the table layouter of the floor planner.
fn returned<const DEFECT: u8>() -> TableError {
    match run::<DEFECT, true>() {
        Err(Error::TableError(error)) => error,
        Err(error) => panic!("expected a table error, and got {error:?}"),
        Ok(_) => panic!("expected a table error, and the circuit ran"),
    }
}

fn not_assigned(column: usize) -> VerifyFailure {
    VerifyFailure::TableColumnNotAssigned {
        column: (Any::Fixed, column).into(),
    }
}

#[test]
fn valid_tables_and_the_lookups_that_share_them_are_accepted() {
    // The two lookups into both columns of the second table, and the lookup into one
    // of its columns, share a table. No column is assigned by more than one table.
    assert_eq!(dropped::<VALID>(), Ok(()));
    assert_eq!(run::<VALID, true>().unwrap().verify(), Ok(()));
}

#[test]
fn a_table_cell_assigned_twice_is_reported() {
    // The table layouter of the floor planner assigns the cell both times, which is
    // also reported as the physical cell of the region that the table is laid out in.
    let failures = |offset| {
        Err(vec![
            VerifyFailure::CellAssignedMultipleTimes {
                region: (1, "second").into(),
                column: Column::<Fixed>::new(1, Fixed).into(),
                row: offset,
            },
            VerifyFailure::TableCellAssignedMultipleTimes {
                table: (1, "second").into(),
                column: (Any::Fixed, 1).into(),
                offset,
            },
        ])
    };

    assert!(matches!(
        returned::<FIRST_CELL_ASSIGNED_TWICE>(),
        TableError::OverwriteDefault(..)
    ));
    assert_eq!(dropped::<FIRST_CELL_ASSIGNED_TWICE>(), failures(0));

    // That table layouter has no error for a later cell, so there is none to return.
    assert_eq!(
        run::<LATER_CELL_ASSIGNED_TWICE, true>().unwrap().verify(),
        failures(1)
    );
    assert_eq!(dropped::<LATER_CELL_ASSIGNED_TWICE>(), failures(1));
}

#[test]
fn a_skipped_table_offset_is_reported() {
    assert!(matches!(
        returned::<OFFSET_SKIPPED>(),
        TableError::ColumnNotAssigned(_)
    ));
    // The floor planner does not pad the table, so its columns are also reported as
    // unassigned in some usable row.
    assert_eq!(
        dropped::<OFFSET_SKIPPED>(),
        Err(vec![
            VerifyFailure::TableColumnOffsetNotAssigned {
                table: (1, "second").into(),
                column: (Any::Fixed, 1).into(),
                offset: 1,
            },
            not_assigned(1),
            not_assigned(2),
        ])
    );
}

#[test]
fn table_columns_of_different_lengths_are_reported() {
    assert!(matches!(
        returned::<LENGTHS_DIFFER>(),
        TableError::UnevenColumnLengths(..)
    ));
    // The floor planner does not pad the table, so its columns are also reported as
    // unassigned in some usable row.
    assert_eq!(
        dropped::<LENGTHS_DIFFER>(),
        Err(vec![
            VerifyFailure::TableColumnLengthsDiffer {
                table: (1, "second").into(),
                last_offsets: vec![((Any::Fixed, 1).into(), 1), ((Any::Fixed, 2).into(), 2)],
            },
            not_assigned(1),
            not_assigned(2),
        ])
    );
}

#[test]
fn a_column_assigned_in_two_tables_is_reported() {
    let shared = || VerifyFailure::TableColumnAssignedInMultipleTables {
        first_table: (0, "first").into(),
        other_table: (1, "second").into(),
        column: (Any::Fixed, 0).into(),
    };

    assert!(matches!(
        returned::<COLUMN_SHARED>(),
        TableError::UsedColumn(_)
    ));
    assert_eq!(dropped::<COLUMN_SHARED>(), Err(vec![shared()]));

    assert!(matches!(
        returned::<COLUMN_SHARED_AND_CLOSURE_FAILS>(),
        TableError::UsedColumn(_)
    ));
    // The floor planner stops assigning the table at the error of its closure, and
    // the circuit goes on to its end without the table, whose columns the lookups
    // use.
    assert_eq!(
        dropped::<COLUMN_SHARED_AND_CLOSURE_FAILS>(),
        Err(vec![
            VerifyFailure::RegionAbandoned {
                region: (1, "second").into(),
            },
            shared(),
            not_assigned(1),
            not_assigned(2),
        ])
    );
}
