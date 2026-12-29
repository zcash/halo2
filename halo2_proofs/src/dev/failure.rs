use std::collections::{BTreeMap, HashSet};
use std::fmt;

use group::ff::Field;

use super::{
    metadata,
    util::{self, AnyQuery},
    MockProver, Region,
};
use crate::{
    circuit::layouter::RegionColumn,
    dev::Value,
    plonk::{Any, Column, ConstraintSystem, Expression, Gate, Instance},
};

mod emitter;

/// The location within the circuit at which a particular [`VerifyFailure`] occurred.
#[derive(Debug, PartialEq, Eq)]
pub enum FailureLocation {
    /// A location inside a region.
    InRegion {
        /// The region in which the failure occurred.
        region: metadata::Region,
        /// The offset (relative to the start of the region) at which the failure
        /// occurred.
        offset: usize,
    },
    /// A location outside of a region.
    OutsideRegion {
        /// The circuit row on which the failure occurred.
        row: usize,
    },
}

impl fmt::Display for FailureLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InRegion { region, offset } => write!(f, "in {region} at offset {offset}"),
            Self::OutsideRegion { row } => {
                write!(f, "outside any region, on row {row}")
            }
        }
    }
}

impl FailureLocation {
    pub(super) fn find_expressions<'a, F: Field>(
        cs: &ConstraintSystem<F>,
        regions: &[Region],
        failure_row: usize,
        failure_expressions: impl Iterator<Item = &'a Expression<F>>,
    ) -> Self {
        let failure_columns: HashSet<Column<Any>> = failure_expressions
            .flat_map(|expression| {
                expression.evaluate(
                    &|_| vec![],
                    &|_| panic!("virtual selectors are removed during optimization"),
                    &|query| vec![cs.fixed_queries[query.index].0.into()],
                    &|query| vec![cs.advice_queries[query.index].0.into()],
                    &|query| vec![cs.instance_queries[query.index].0.into()],
                    &|a| a,
                    &|mut a, mut b| {
                        a.append(&mut b);
                        a
                    },
                    &|mut a, mut b| {
                        a.append(&mut b);
                        a
                    },
                    &|a, _| a,
                )
            })
            .collect();

        Self::find(regions, failure_row, failure_columns)
    }

    /// Figures out whether the given row and columns overlap an assigned region.
    pub(super) fn find(
        regions: &[Region],
        failure_row: usize,
        failure_columns: HashSet<Column<Any>>,
    ) -> Self {
        regions
            .iter()
            .enumerate()
            .find(|(_, r)| {
                if let Some((start, end)) = r.rows {
                    // We match the region if any input columns overlap, rather than all of
                    // them, because matching complex selector columns is hard. As long as
                    // regions are rectangles, and failures occur due to assignments entirely
                    // within single regions, "any" will be equivalent to "all". If these
                    // assumptions change, we'll start getting bug reports from users :)
                    (start..=end).contains(&failure_row) && !failure_columns.is_disjoint(&r.columns)
                } else {
                    // Zero-area region
                    false
                }
            })
            .map(|(r_i, r)| FailureLocation::InRegion {
                region: (r_i, r.name.clone()).into(),
                offset: failure_row - r.rows.unwrap().0,
            })
            .unwrap_or_else(|| FailureLocation::OutsideRegion { row: failure_row })
    }
}

/// The reasons why a particular circuit is not satisfied.
#[derive(Debug, PartialEq, Eq)]
pub enum VerifyFailure {
    /// A gate or a lookup input requires a local cell before the start of its region.
    CellBeforeRegion {
        /// The region whose gate requires the cell.
        region: metadata::Region,
        /// The column containing the cell.
        column: metadata::Column,
        /// The negative offset relative to the region origin, before floor planning.
        offset: i64,
    },
    /// `Circuit::without_witnesses()` synthesized as key generation does, and the
    /// circuit synthesized as proving does, differ in which region-relative cells
    /// were assigned, which selectors were enabled, which of its cells a region
    /// refers to, or whether a region was requested.
    ///
    /// Either `Circuit::without_witnesses()` changed what the circuit requests, or
    /// a region requests cells or selectors depending on whether a value has been
    /// computed. Key generation runs the closure of a fixed or a table assignment
    /// and not that of an advice assignment, and the value of an instance cell is
    /// unknown to it. Proving runs the closure of an advice assignment and not that
    /// of a fixed or a table assignment, and has the value of each instance cell. A
    /// proof is checked against a key, so a region that is not the same in both is
    /// not the region that the key fixes.
    RegionShapeMismatch {
        /// Position among `assign_region` calls (tables are not counted).
        region_index: usize,
        /// Name in the synthesis as key generation, or `None` if absent.
        without_witnesses: Option<String>,
        /// Name in the synthesis as proving, or `None` if absent.
        with_witnesses: Option<String>,
        /// (Column, offset) assignments made only as key generation.
        only_without_cells: Vec<(metadata::Column, usize)>,
        /// (Column, offset) assignments made only as proving.
        only_with_cells: Vec<(metadata::Column, usize)>,
        /// Cells of the region (column, region-relative offset) that a copy or a
        /// constraint refers to only as key generation.
        only_without_reads: Vec<(metadata::Column, i64)>,
        /// Cells of the region (column, region-relative offset) that a copy or a
        /// constraint refers to only as proving.
        only_with_reads: Vec<(metadata::Column, i64)>,
        /// (Selector index, offset) enables made only as key generation.
        only_without_selectors: Vec<(usize, usize)>,
        /// (Selector index, offset) enables made only as proving.
        only_with_selectors: Vec<(usize, usize)>,
    },
    /// A segment of the binary circuit is not the same in `Circuit::without_witnesses()`
    /// synthesized as key generation does and in the circuit synthesized as proving
    /// does: in the cells and the widths of its inputs, in the widths of its outputs,
    /// in the gates that its body built, in the cells that are assigned from its bits
    /// and the bits of each, or in whether it was requested.
    ///
    /// A backend may keep the segment that key generation built and not run its body
    /// again, so the body must build the same gates whatever values are known.
    #[cfg(feature = "unstable-binary-circuits")]
    SegmentShapeMismatch {
        /// Position among `assign_segment` calls.
        segment_index: usize,
        /// Name in the synthesis as key generation, or `None` if absent.
        without_witnesses: Option<String>,
        /// Name in the synthesis as proving, or `None` if absent.
        with_witnesses: Option<String>,
    },
    /// A cell that a segment of the binary circuit takes as an input holds a value
    /// that is not an integer of the width of the input, so the bits of the input
    /// cannot equal the cell.
    #[cfg(feature = "unstable-binary-circuits")]
    SegmentInputOutOfRange {
        /// Position of the segment among `assign_segment` calls.
        segment_index: usize,
        /// The name of the segment.
        segment_name: String,
        /// The name of the input.
        input: String,
        /// The number of bits of the input.
        width: usize,
        /// The column of the cell.
        column: metadata::Column,
        /// The location of the cell.
        location: FailureLocation,
    },
    /// A region assigns a cell, enables a selector, or constrains one of its cells
    /// at an offset of `2^31` or more, which no row of a circuit can have.
    ///
    /// A floor planner can add such an offset to the start of the region without
    /// noticing that the sum overflows, and so place the cell in a row before the
    /// region. The offset is left out of the requested shape of the region. A floor
    /// planner that finds the sum to lie beyond the circuit fails synthesis instead,
    /// and `MockProver::run` returns its error.
    RegionOffsetOutOfRange {
        /// The region that uses the offset.
        region: metadata::Region,
        /// The offset (relative to the start of the region).
        offset: usize,
    },
    /// An advice or fixed cell was assigned more than once within one region, or a
    /// fixed cell was assigned more than once outside any region, where a floor
    /// planner places constants and pads lookup tables.
    ///
    /// An explicit [`AssignedCell::copy_advice`](crate::circuit::AssignedCell::copy_advice)
    /// onto its own cell is exempt only if the value is unchanged and the original
    /// assignment belongs to this region.
    CellAssignedMultipleTimes {
        /// The region in which the assignments occurred, or
        /// [`CellOwner::OutsideRegion`](metadata::CellOwner::OutsideRegion) for
        /// assignments made outside any region.
        region: metadata::CellOwner,
        /// The column containing the cell.
        column: Column<Any>,
        /// The absolute row of the cell.
        row: usize,
    },
    /// A region that the circuit requests is not among the regions that the floor
    /// planner placed.
    ///
    /// A floor planner chooses where a region goes, and never what is in it: the
    /// cells that the region assigns and the selectors that it enables are placed
    /// at one row per offset. No placed region has the cells and the selectors of
    /// this one.
    RegionNotPlaced {
        /// The region, by its position among the regions that the circuit
        /// requests.
        region: metadata::Region,
    },
    /// The footprints of two regions overlap, or the footprint of a region has a
    /// cell that was assigned outside any region.
    ///
    /// The footprint of a region is the cells that it assigns, the selectors that
    /// it enables, and the cells and the selectors that the gates and the lookups
    /// it uses read there, whether or not the region assigns or enables them: a
    /// fixed cell that it does not assign is zero, and a selector that it does not
    /// enable is disabled. A floor planner that puts a cell or a selector of two
    /// footprints at one row has laid one region over the other, and whether the
    /// circuit is satisfied depends on the layout, even if both assign the cell
    /// the same value.
    ///
    /// A floor planner assigns fixed cells outside regions: the constants that it
    /// places, and the padding of each lookup table from its last row through the
    /// last usable row. Such a cell belongs to no region, so it is in no footprint.
    RegionFootprintsOverlap {
        /// The first region with this cell or selector in its footprint, or
        /// [`CellOwner::OutsideRegion`](metadata::CellOwner::OutsideRegion) for a
        /// cell that was assigned outside any region, whenever that was.
        first_region: metadata::CellOwner,
        /// A subsequent region with it in its footprint.
        other_region: metadata::Region,
        /// The column or the selector.
        column: RegionColumn,
        /// The absolute row.
        row: usize,
    },
    /// The closure of a region returned an error after the region was entered, and
    /// the circuit carried on synthesizing instead of returning that error.
    ///
    /// The cells that the region assigned before the error stay in the circuit.
    RegionAbandoned {
        /// The region whose closure returned an error.
        region: metadata::Region,
    },
    /// A cell used in an active gate, or in the input expressions of an enabled
    /// lookup, was not assigned to.
    CellNotAssigned {
        /// The active gate or lookup that queries this cell.
        user: metadata::CellUser,
        /// The region in which this cell should be assigned.
        region: metadata::Region,
        /// The offset (relative to the start of the region) at which the active gate or
        /// lookup queries this cell.
        user_offset: usize,
        /// The column in which this cell should be assigned.
        column: Column<Any>,
        /// The offset (relative to the start of the region) at which this cell should be
        /// assigned. This may be negative (for example, if a selector enables a gate at
        /// offset 0, but the gate uses `Rotation::prev()`).
        offset: isize,
    },
    /// An instance cell used in an active gate was not assigned to.
    InstanceCellNotAssigned {
        /// The index of the active gate.
        gate: metadata::Gate,
        /// The region in which this gate was activated.
        region: metadata::Region,
        /// The offset (relative to the start of the region) at which the active gate
        /// queries this cell.
        gate_offset: usize,
        /// The column in which this cell should be assigned.
        column: Column<Instance>,
        /// The absolute row at which this cell should be assigned.
        row: usize,
    },
    /// A constraint was not satisfied for a particular row.
    ConstraintNotSatisfied {
        /// The polynomial constraint that is not satisfied.
        constraint: metadata::Constraint,
        /// The location at which this constraint is not satisfied.
        ///
        /// `FailureLocation::OutsideRegion` is usually caused by a constraint that does
        /// not contain a selector, and as a result is active on every row.
        location: FailureLocation,
        /// The values of the virtual cells used by this constraint.
        cell_values: Vec<(metadata::VirtualCell, String)>,
    },
    /// A constraint was active on an unusable row, and is likely missing a selector.
    ConstraintPoisoned {
        /// The polynomial constraint that is not satisfied.
        constraint: metadata::Constraint,
    },
    /// A lookup table assigned one of its cells more than once.
    ///
    /// This is reported even if the assigned values agree.
    TableCellAssignedMultipleTimes {
        /// The table in which the assignments occurred.
        table: metadata::Table,
        /// The fixed column backing the table column that contains the cell.
        column: metadata::Column,
        /// The offset of the cell (relative to the start of the table).
        offset: usize,
    },
    /// A lookup table assigned a column at some offset, and did not assign it at
    /// every offset before that one.
    ///
    /// The rows of a table are the offsets from zero through the last that it
    /// assigns, and each of its columns needs a value in every one of them. An
    /// unassigned fixed cell is zero, whatever the table was meant to hold there.
    TableColumnOffsetNotAssigned {
        /// The table that assigned the column.
        table: metadata::Table,
        /// The fixed column backing the table column.
        column: metadata::Column,
        /// The first offset (relative to the start of the table) at which the table
        /// did not assign the column.
        offset: usize,
    },
    /// A lookup table assigned its columns through different last offsets.
    ///
    /// A row of a table is one tuple of values, with one value from each column of
    /// the table, so every column must have the same number of rows.
    TableColumnLengthsDiffer {
        /// The table that assigned the columns.
        table: metadata::Table,
        /// The fixed column backing each table column that the table assigned, with
        /// the last offset (relative to the start of the table) at which the table
        /// assigned it.
        last_offsets: Vec<(metadata::Column, usize)>,
    },
    /// A table column was assigned by more than one lookup table.
    ///
    /// A [`TableColumn`](crate::plonk::TableColumn) can only contain a single table.
    /// The table side of a lookup argument reads every row of the column, so a table
    /// has a value in every usable row of each of its columns, unlike a region,
    /// which other regions can sit around in the same columns. Each table that a
    /// circuit assigns must therefore have columns of its own, at whatever offsets
    /// the tables assign them. Any number of lookups may use one table, or some of
    /// its columns.
    TableColumnAssignedInMultipleTables {
        /// The first table to assign this column.
        first_table: metadata::Table,
        /// A subsequent table to assign this column.
        other_table: metadata::Table,
        /// The fixed column backing the table column.
        column: metadata::Column,
    },
    /// A column that a lookup uses as a table column has usable rows that were never
    /// assigned.
    ///
    /// An unassigned fixed cell is zero, so a lookup of zeros into such a column
    /// succeeds whatever values the table was given.
    TableColumnNotAssigned {
        /// The fixed column backing the table column.
        column: metadata::Column,
    },
    /// A lookup input did not exist in its corresponding table.
    Lookup {
        /// The index of the lookup that is not satisfied. These indices are assigned in
        /// the order in which `ConstraintSystem::lookup` is called during
        /// `Circuit::configure`.
        lookup_index: usize,
        /// The location at which the lookup is not satisfied.
        ///
        /// `FailureLocation::InRegion` is most common, and may be due to the intentional
        /// use of a lookup (if its inputs are conditional on a complex selector), or an
        /// unintentional lookup constraint that overlaps the region (indicating that the
        /// lookup's inputs should be made conditional).
        ///
        /// `FailureLocation::OutsideRegion` is uncommon, and could mean that:
        /// - The input expressions do not correctly constrain a default value that exists
        ///   in the table when the lookup is not being used.
        /// - The input expressions use a column queried at a non-zero `Rotation`, and the
        ///   lookup is active on a row adjacent to an unrelated region.
        location: FailureLocation,
    },
    /// An equality constraint, or a constraint to a constant, was placed on a cell
    /// that was never assigned.
    EqualityOnUnassignedCell {
        /// The column of the cell.
        column: metadata::Column,
        /// The location of the cell.
        location: FailureLocation,
    },
    /// A permutation did not preserve the original value of a cell.
    Permutation {
        /// The column in which this permutation is not satisfied.
        column: metadata::Column,
        /// The location at which the permutation is not satisfied.
        location: FailureLocation,
    },
}

impl fmt::Display for VerifyFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CellBeforeRegion { region, column, offset } => write!(f, "{region} requires {column} at offset {offset}, before the start of the region."),
            Self::RegionShapeMismatch { region_index, without_witnesses, with_witnesses, only_without_cells, only_with_cells, only_without_selectors, only_with_selectors, only_with_reads, only_without_reads } => {
                write!(f, "Region {region_index} differs between without_witnesses() synthesized as key generation ({}) and the circuit synthesized as proving ({}).", without_witnesses.as_deref().unwrap_or("<absent>"), with_witnesses.as_deref().unwrap_or("<absent>"))?;
                for (label, cells, selectors, reads) in [("as key generation only", only_without_cells, only_without_selectors, only_without_reads), ("as proving only", only_with_cells, only_with_selectors, only_with_reads)] {
                    for (column, offset) in reads { write!(f, "\n  {label}: requires {column} at offset {offset}")?; }
                    for (column, offset) in cells { write!(f, "\n  {label}: {column} at offset {offset}")?; }
                    for (selector, offset) in selectors { write!(f, "\n  {label}: selector {selector} at offset {offset}")?; }
                }
                Ok(())
            }
            Self::RegionOffsetOutOfRange { region, offset } => write!(
                f,
                "{region} uses offset {offset}, which no row can have."
            ),
            Self::CellAssignedMultipleTimes {
                region,
                column,
                row,
            } => match region {
                metadata::CellOwner::Region(region) => write!(
                    f,
                    "{region} assigned column {column:?} at absolute row {row} more than once."
                ),
                metadata::CellOwner::OutsideRegion => write!(
                    f,
                    "Column {column:?} at absolute row {row} was assigned more than once outside any region."
                ),
            },
            Self::RegionNotPlaced { region } => write!(
                f,
                "{region} of the circuit is not among the regions that the floor planner placed."
            ),
            Self::RegionFootprintsOverlap {
                first_region,
                other_region,
                column,
                row,
            } => match first_region {
                metadata::CellOwner::Region(first_region) => write!(
                    f,
                    "The footprints of {first_region} and {other_region} overlap: both have {column:?} at absolute row {row}."
                ),
                metadata::CellOwner::OutsideRegion => write!(
                    f,
                    "The footprint of {other_region} has {column:?} at absolute row {row}, which was assigned outside any region."
                ),
            },
            #[cfg(feature = "unstable-binary-circuits")]
            Self::SegmentShapeMismatch { segment_index, without_witnesses, with_witnesses } => write!(
                f,
                "Segment {segment_index} differs between without_witnesses() synthesized as key generation ({}) and the circuit synthesized as proving ({}).",
                without_witnesses.as_deref().unwrap_or("<absent>"),
                with_witnesses.as_deref().unwrap_or("<absent>"),
            ),
            #[cfg(feature = "unstable-binary-circuits")]
            Self::SegmentInputOutOfRange { segment_index, segment_name, input, width, column, location } => write!(
                f,
                "Segment {segment_index} ('{segment_name}') takes {width} bits as its input '{input}' from the cell in {column} {location}, whose value is not an integer of {width} bits.",
            ),
            Self::RegionAbandoned { region } => write!(
                f,
                "{region} was abandoned: its closure returned an error, and synthesis continued."
            ),
            Self::CellNotAssigned {
                user,
                region,
                user_offset,
                column,
                offset,
            } => {
                write!(
                    f,
                    "{region} uses {user} at offset {user_offset}, which requires cell in column {column:?} at offset {offset} to be assigned."
                )
            }
            Self::InstanceCellNotAssigned {
                gate,
                region,
                gate_offset,
                column,
                row,
            } => {
                write!(
                    f,
                    "{region} uses {gate} at offset {gate_offset}, which requires cell in instance column {column:?} at row {row} to be assigned."
                )
            }
            Self::ConstraintNotSatisfied {
                constraint,
                location,
                cell_values,
            } => {
                writeln!(f, "{constraint} is not satisfied {location}")?;
                for (name, value) in cell_values {
                    writeln!(f, "- {name} = {value}")?;
                }
                Ok(())
            }
            Self::ConstraintPoisoned { constraint } => {
                write!(
                    f,
                    "{constraint} is active on an unusable row - missing selector?"
                )
            }
            Self::TableCellAssignedMultipleTimes {
                table,
                column,
                offset,
            } => write!(
                f,
                "{table} assigned {column} at offset {offset} more than once."
            ),
            Self::TableColumnOffsetNotAssigned {
                table,
                column,
                offset,
            } => write!(
                f,
                "{table} did not assign {column} at offset {offset}, and assigned it at a later offset."
            ),
            Self::TableColumnLengthsDiffer {
                table,
                last_offsets,
            } => {
                write!(f, "{table} assigned columns of different lengths.")?;
                for (column, offset) in last_offsets {
                    write!(f, "\n  {column} through offset {offset}")?;
                }
                Ok(())
            }
            Self::TableColumnAssignedInMultipleTables {
                first_table,
                other_table,
                column,
            } => write!(f, "{first_table} and {other_table} both assigned {column}."),
            Self::TableColumnNotAssigned { column } => write!(f, "Lookup table column {column} is not assigned in every usable row; did you forget to load the table?"),
            Self::Lookup {
                lookup_index,
                location,
            } => write!(f, "Lookup {lookup_index} is not satisfied {location}"),
            Self::EqualityOnUnassignedCell { column, location } => {
                write!(
                    f,
                    "Equality constraint on a cell that was never assigned ({column:?}, {location})"
                )
            }
            Self::Permutation { column, location } => {
                write!(
                    f,
                    "Equality constraint not satisfied by cell ({column:?}, {location})"
                )
            }
        }
    }
}

/// The cells that an expression queries, with their rotations, in the order of the
/// expression.
fn queried_cells<F: Field>(expression: &Expression<F>) -> Vec<(metadata::Column, i32)> {
    fn cell(query: impl Into<AnyQuery>) -> Vec<(metadata::Column, i32)> {
        let query = query.into();
        vec![(
            (query.column_type, query.column_index).into(),
            query.rotation.0,
        )]
    }
    let concat = |mut left: Vec<_>, right: Vec<_>| {
        left.extend(right);
        left
    };
    expression.evaluate(
        &|_| vec![],
        &|_| vec![],
        &cell,
        &cell,
        &cell,
        &|cells| cells,
        &concat,
        &concat,
        &|cells, _| cells,
    )
}

/// Renders `VerifyFailure::CellNotAssigned`.
///
/// ```text
/// error: cell not assigned
///   Cell layout in region 'Faulty synthesis':
///     | Offset | A0 | A1 |
///     +--------+----+----+
///     |    0   | x0 |    |
///     |    1   |    |  X | <--{ X marks the spot! 🦜
///
///   Gate 'Equality check' (applied at offset 1) queries these cells.
/// ```
///
/// For the input expressions of a lookup, the last line is
/// `Lookup 0 (applied at offset 1) queries these cells.`
fn render_cell_not_assigned<F: Field>(
    cs: &ConstraintSystem<F>,
    user: &metadata::CellUser,
    region: &metadata::Region,
    user_offset: usize,
    column: Column<Any>,
    offset: isize,
) {
    let queried: Vec<(metadata::Column, i32)> = match user {
        metadata::CellUser::Gate(gate) => cs.gates[gate.index]
            .queried_cells()
            .iter()
            .map(|cell| (cell.column.into(), cell.rotation.0))
            .collect(),
        metadata::CellUser::Lookup(lookup) => cs.lookups[lookup.index]
            .input_expressions
            .iter()
            .flat_map(queried_cells)
            .collect(),
    };
    // Collect the necessary rendering information:
    // - The columns involved in this gate or lookup.
    // - How many cells are in each column.
    // - The grid of cell values, indexed by rotation.
    let mut columns = BTreeMap::<metadata::Column, usize>::default();
    let mut layout = BTreeMap::<i32, BTreeMap<metadata::Column, _>>::default();
    let column = metadata::Column::from(column);
    for (i, &(cell_column, rotation)) in queried.iter().enumerate() {
        *columns.entry(cell_column).or_default() += 1;
        layout
            .entry(rotation)
            .or_default()
            .entry(cell_column)
            .or_insert_with(|| {
                if cell_column == column && user_offset as i32 + rotation == offset as i32 {
                    "X".to_string()
                } else {
                    format!("x{i}")
                }
            });
    }

    eprintln!("error: cell not assigned");
    emitter::render_cell_layout(
        "  ",
        &FailureLocation::InRegion {
            region: region.clone(),
            offset: user_offset,
        },
        &columns,
        &layout,
        |row_offset, rotation| {
            if (row_offset.unwrap() + rotation) as isize == offset {
                eprint!(" <--{{ X marks the spot! 🦜");
            }
        },
    );
    eprintln!();
    match user {
        metadata::CellUser::Gate(gate) => eprintln!(
            "  Gate '{}' (applied at offset {}) queries these cells.",
            gate.name, user_offset
        ),
        metadata::CellUser::Lookup(lookup) => {
            eprintln!("  {lookup} (applied at offset {user_offset}) queries these cells.")
        }
    }
}

/// Renders `VerifyFailure::ConstraintNotSatisfied`.
///
/// ```text
/// error: constraint not satisfied
///   Cell layout in region 'somewhere':
///     | Offset | A0 |
///     +--------+----+
///     |    0   | x0 | <--{ Gate 'foo' applied here
///     |    1   | x1 |
///
///   Constraint 'bar':
///     x1 + x1 * 0x100 + x1 * 0x10000 + x1 * 0x100_0000 - x0 = 0
///
///   Assigned cell values:
///     x0 = 0x5
///     x1 = 0x5
/// ```
fn render_constraint_not_satisfied<F: Field>(
    gates: &[Gate<F>],
    constraint: &metadata::Constraint,
    location: &FailureLocation,
    cell_values: &[(metadata::VirtualCell, String)],
) {
    // Collect the necessary rendering information:
    // - The columns involved in this constraint.
    // - How many cells are in each column.
    // - The grid of cell values, indexed by rotation.
    let mut columns = BTreeMap::<metadata::Column, usize>::default();
    let mut layout = BTreeMap::<i32, BTreeMap<metadata::Column, _>>::default();
    for (i, (cell, _)) in cell_values.iter().enumerate() {
        *columns.entry(cell.column).or_default() += 1;
        layout
            .entry(cell.rotation)
            .or_default()
            .entry(cell.column)
            .or_insert(format!("x{i}"));
    }

    eprintln!("error: constraint not satisfied");
    emitter::render_cell_layout("  ", location, &columns, &layout, |_, rotation| {
        if rotation == 0 {
            eprint!(" <--{{ Gate '{}' applied here", constraint.gate.name);
        }
    });

    // Print the unsatisfied constraint, in terms of the local variables.
    eprintln!();
    eprintln!("  Constraint '{}':", constraint.name);
    eprintln!(
        "    {} = 0",
        emitter::expression_to_string(
            &gates[constraint.gate.index].polynomials()[constraint.index],
            &layout
        )
    );

    // Print the map from local variables to assigned values.
    eprintln!();
    eprintln!("  Assigned cell values:");
    for (i, (_, value)) in cell_values.iter().enumerate() {
        eprintln!("    x{i} = {value}");
    }
}

/// Renders `VerifyFailure::Lookup`.
///
/// ```text
/// error: lookup input does not exist in table
///   (L0) ∉ (F0)
///
///   Lookup inputs:
///     L0 = x1 * x0 + (1 - x1) * 0x2
///     ^
///     | Cell layout in region 'Faulty synthesis':
///     |   | Offset | A0 | F1 |
///     |   +--------+----+----+
///     |   |    1   | x0 | x1 | <--{ Lookup inputs queried here
///     |
///     | Assigned cell values:
///     |   x0 = 0x5
///     |   x1 = 1
/// ```
fn render_lookup<F: Field>(
    prover: &MockProver<F>,
    lookup_index: usize,
    location: &FailureLocation,
) {
    let n = prover.n;
    let cs = &prover.cs;
    let lookup = &cs.lookups[lookup_index];

    // Get the absolute row on which the lookup's inputs are being queried, so we can
    // fetch the input values.
    let row = match location {
        FailureLocation::InRegion { region, offset } => {
            prover.regions[region.index].rows.unwrap().0 + offset
        }
        FailureLocation::OutsideRegion { row } => *row,
    };

    // Recover the fixed columns from the table expressions. We don't allow composite
    // expressions for the table side of lookups.
    let table_columns = lookup.table_expressions.iter().map(|expr| {
        expr.evaluate(
            &|_| panic!("no constants in table expressions"),
            &|_| panic!("no selectors in table expressions"),
            &|query| format!("F{}", query.column_index),
            &|_| panic!("no advice columns in table expressions"),
            &|_| panic!("no instance columns in table expressions"),
            &|_| panic!("no negations in table expressions"),
            &|_, _| panic!("no sums in table expressions"),
            &|_, _| panic!("no products in table expressions"),
            &|_, _| panic!("no scaling in table expressions"),
        )
    });

    fn cell_value<'a, F: Field, Q: Into<AnyQuery> + Copy>(
        column_type: Any,
        load: impl Fn(Q) -> Value<F> + 'a,
    ) -> impl Fn(Q) -> BTreeMap<metadata::VirtualCell, String> + 'a {
        move |query| {
            let AnyQuery {
                column_index,
                rotation,
                ..
            } = query.into();
            Some((
                ((column_type, column_index).into(), rotation.0).into(),
                match load(query) {
                    Value::Real(v) => util::format_value(v),
                    Value::Poison => "poison".into(),
                },
            ))
            .into_iter()
            .collect()
        }
    }

    eprintln!("error: lookup input does not exist in table");
    eprint!("  (");
    for i in 0..lookup.input_expressions.len() {
        eprint!("{}L{}", if i == 0 { "" } else { ", " }, i);
    }
    eprint!(") ∉ (");
    for (i, column) in table_columns.enumerate() {
        eprint!("{}{}", if i == 0 { "" } else { ", " }, column);
    }
    eprintln!(")");

    eprintln!();
    eprintln!("  Lookup inputs:");
    for (i, input) in lookup.input_expressions.iter().enumerate() {
        // Fetch the cell values (since we don't store them in VerifyFailure::Lookup).
        let cell_values = input.evaluate(
            &|_| BTreeMap::default(),
            &|_| panic!("virtual selectors are removed during optimization"),
            &cell_value(
                Any::Fixed,
                &util::load(n, row, &cs.fixed_queries, &prover.fixed),
            ),
            &cell_value(
                Any::Advice,
                &util::load(n, row, &cs.advice_queries, &prover.advice),
            ),
            &cell_value(
                Any::Instance,
                &util::load_instance(n, row, &cs.instance_queries, &prover.instance),
            ),
            &|a| a,
            &|mut a, mut b| {
                a.append(&mut b);
                a
            },
            &|mut a, mut b| {
                a.append(&mut b);
                a
            },
            &|a, _| a,
        );

        // Collect the necessary rendering information:
        // - The columns involved in this constraint.
        // - How many cells are in each column.
        // - The grid of cell values, indexed by rotation.
        let mut columns = BTreeMap::<metadata::Column, usize>::default();
        let mut layout = BTreeMap::<i32, BTreeMap<metadata::Column, _>>::default();
        for (i, (cell, _)) in cell_values.iter().enumerate() {
            *columns.entry(cell.column).or_default() += 1;
            layout
                .entry(cell.rotation)
                .or_default()
                .entry(cell.column)
                .or_insert(format!("x{i}"));
        }

        if i != 0 {
            eprintln!();
        }
        eprintln!(
            "    L{} = {}",
            i,
            emitter::expression_to_string(input, &layout)
        );
        eprintln!("    ^");
        emitter::render_cell_layout("    | ", location, &columns, &layout, |_, rotation| {
            if rotation == 0 {
                eprint!(" <--{{ Lookup inputs queried here");
            }
        });

        // Print the map from local variables to assigned values.
        eprintln!("    |");
        eprintln!("    | Assigned cell values:");
        for (i, (_, value)) in cell_values.iter().enumerate() {
            eprintln!("    |   x{i} = {value}");
        }
    }
}

impl VerifyFailure {
    /// Emits this failure in pretty-printed format to stderr.
    pub(super) fn emit<F: Field>(&self, prover: &MockProver<F>) {
        match self {
            Self::CellNotAssigned {
                user,
                region,
                user_offset,
                column,
                offset,
            } => render_cell_not_assigned(&prover.cs, user, region, *user_offset, *column, *offset),
            Self::ConstraintNotSatisfied {
                constraint,
                location,
                cell_values,
            } => {
                render_constraint_not_satisfied(&prover.cs.gates, constraint, location, cell_values)
            }
            Self::Lookup {
                lookup_index,
                location,
            } => render_lookup(prover, *lookup_index, location),
            _ => eprintln!("{self}"),
        }
    }
}
