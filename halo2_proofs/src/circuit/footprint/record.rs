//! The annotated record of a circuit's logical layout.
//!
//! The footprint recorder fills these types in when a caller asks for them, during
//! the same synthesis pass that collects region footprints. They keep what a
//! footprint discards: synthesis order, the annotations the assignment API accepts,
//! the namespace stack, the values of tables, the relations a circuit declares
//! between cells, and the values the circuit declares. Witness values are never
//! kept.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    circuit::{Cell, ComponentId, RegionIndex},
    plonk::TableColumn,
};

/// The annotated logical layout of a circuit, in synthesis order.
#[derive(Debug)]
pub(crate) struct LayoutRecord<F> {
    pub(crate) regions: Vec<RecordedRegion<F>>,
    pub(crate) tables: Vec<RecordedTable<F>>,
    pub(crate) instance_constraints: Vec<RecordedInstanceConstraint>,
    pub(crate) values: Vec<RecordedValue>,
    pub(crate) intermediate_values: Vec<RecordedValue>,
    pub(crate) instance_values: Vec<RecordedInstanceValue>,
}

impl<F> Default for LayoutRecord<F> {
    fn default() -> Self {
        LayoutRecord {
            regions: vec![],
            tables: vec![],
            instance_constraints: vec![],
            values: vec![],
            intermediate_values: vec![],
            instance_values: vec![],
        }
    }
}

/// One region, as the circuit requested it.
#[derive(Debug)]
pub(crate) struct RecordedRegion<F> {
    /// The region's index, in synthesis order.
    pub(crate) index: RegionIndex,
    /// The region annotation's name.
    pub(crate) name: String,
    /// The namespace stack at the time the region was entered, outermost first.
    pub(crate) namespaces: Vec<RecordedNamespace>,
    /// Cell assignments, in synthesis order.
    pub(crate) assignments: Vec<RecordedAssignment<F>>,
    /// The fixed cells that the region assigned more than once, to values that
    /// differ, as a column index and an offset.
    pub(crate) conflicting_fixed: BTreeSet<(usize, usize)>,
    /// Relations declared within this region.
    pub(crate) constraints: Vec<RecordedConstraint<F>>,
}

/// A namespace on the stack when a region or table was entered.
///
/// A circuit may enter namespaces of the same name any number of times, so the
/// name does not say which of them a region is in. [`RecordedNamespace::entry`]
/// does: two regions or tables are in the same namespace exactly when their
/// stacks hold the same entry. The regions of a circuit therefore form a tree,
/// with a namespace at each inner node and a region at each leaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedNamespace {
    /// Which entry of a namespace this is: the number of namespaces the circuit
    /// had entered before it, in synthesis order.
    pub(crate) entry: usize,
    /// The namespace's name.
    pub(crate) name: String,
    /// The component the namespace identified, if it identified one.
    pub(crate) component: Option<ComponentId>,
}

/// A cell assignment, with the annotation the circuit supplied for it.
#[derive(Debug)]
pub(crate) struct RecordedAssignment<F> {
    /// Which assignment method produced this cell, and the value it fixed.
    pub(crate) kind: AssignmentKind<F>,
    /// The assigned cell, in region-relative coordinates.
    pub(crate) cell: Cell,
    /// The annotation's name, or `None` if the annotation was empty.
    pub(crate) name: Option<String>,
    /// The value type the annotation declared, if it declared one.
    pub(crate) cell_type: Option<String>,
}

/// The kind of assignment a recorded cell came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssignmentKind<F> {
    /// A witness assignment to an advice column.
    Advice,
    /// An assignment to a fixed column, with its value if it was known.
    Fixed(Option<F>),
    /// An advice cell bound to a constant.
    AdviceFromConstant(F),
    /// An advice cell bound to an instance value.
    AdviceFromInstance {
        /// The instance column index.
        column: usize,
        /// The absolute instance row.
        row: usize,
    },
}

/// A relation declared within a region.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RecordedConstraint<F> {
    /// Two cells were constrained equal.
    Equal(Cell, Cell),
    /// A cell was constrained to a constant.
    Constant(Cell, F),
}

/// One lookup table, as the circuit requested it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RecordedTable<F> {
    /// The table annotation's name.
    pub(crate) name: String,
    /// The namespace stack at the time the table was entered, outermost first.
    pub(crate) namespaces: Vec<RecordedNamespace>,
    /// Table cells, in synthesis order.
    pub(crate) cells: Vec<RecordedTableCell<F>>,
}

/// One cell of a lookup table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RecordedTableCell<F> {
    /// The index of the fixed column that stores the table column.
    ///
    /// A lookup argument's table expressions query this fixed column.
    pub(crate) fixed_column: usize,
    /// The cell's offset within the table.
    pub(crate) offset: usize,
    /// The annotation's name, or `None` if the annotation was empty.
    pub(crate) name: Option<String>,
    /// The cell's value, if it was known.
    pub(crate) value: Option<F>,
}

impl<F: Copy> RecordedTable<F> {
    /// The table as rows of values, over its fixed columns in ascending order: the
    /// indices of the columns, and at each offset the value of each column, or `None`
    /// where the table loaded no known value. A later assignment to a cell replaces
    /// an earlier one.
    pub(crate) fn rows(&self) -> (Vec<usize>, Vec<Vec<Option<F>>>) {
        let mut values = BTreeMap::new();
        for cell in &self.cells {
            values.insert((cell.offset, cell.fixed_column), cell.value);
        }
        let columns = values
            .keys()
            .map(|(_, column)| *column)
            .collect::<BTreeSet<_>>();
        let height = values.keys().map(|(offset, _)| offset + 1).max();
        let rows = (0..height.unwrap_or(0))
            .map(|offset| {
                columns
                    .iter()
                    .map(|column| values.get(&(offset, *column)).copied().flatten())
                    .collect()
            })
            .collect();
        (columns.into_iter().collect(), rows)
    }
}

impl<F> RecordedTableCell<F> {
    pub(super) fn new(
        column: TableColumn,
        offset: usize,
        name: Option<String>,
        value: Option<F>,
    ) -> Self {
        RecordedTableCell {
            fixed_column: column.inner().index(),
            offset,
            name,
            value,
        }
    }
}

/// A constraint binding a cell to an instance column, declared outside any region.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RecordedInstanceConstraint {
    /// The constrained cell.
    pub(crate) cell: Cell,
    /// The instance column index.
    pub(crate) instance_column: usize,
    /// The absolute instance row.
    pub(crate) row: usize,
}

/// A protocol-level value that a circuit declared some of its cells to hold.
#[derive(Debug)]
pub(crate) struct RecordedValue {
    /// The name of the value.
    pub(crate) name: String,
    /// The type the annotation declared for the value, if any.
    pub(crate) value_type: Option<String>,
    /// The cells that hold the value, in the order the circuit gave them.
    pub(crate) cells: Vec<Cell>,
}

/// A protocol-level value that a circuit declared an instance cell to hold.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RecordedInstanceValue {
    /// The name of the value.
    pub(crate) name: String,
    /// The type the annotation declared for the value, if any.
    pub(crate) value_type: Option<String>,
    /// The index of the instance column.
    pub(crate) instance_column: usize,
    /// The absolute row of the instance cell.
    pub(crate) row: usize,
}

/// Reads an annotation's name, treating an empty annotation as absent.
pub(crate) fn annotation_name(name: &str) -> Option<String> {
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}
