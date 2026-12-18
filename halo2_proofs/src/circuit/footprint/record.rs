//! The annotated record of a circuit's logical layout.
//!
//! The footprint recorder fills these types in when a caller asks for them, during
//! the same synthesis pass that collects region footprints. They keep what a
//! footprint discards: synthesis order, the annotations the assignment API accepts,
//! the namespace stack, tables, the relations a circuit declares between cells, and
//! the values the circuit fixes. Witness values are never kept.

use crate::{
    circuit::{Cell, ComponentId, RegionIndex},
    plonk::TableColumn,
};

/// The annotated logical layout of a circuit, in synthesis order.
#[derive(Clone, Debug)]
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
#[derive(Clone, Debug)]
pub struct RecordedRegion<F> {
    /// The region's index, in synthesis order.
    pub index: RegionIndex,
    /// The region annotation's name.
    pub name: String,
    /// The namespace stack at the time the region was entered, outermost first.
    pub namespaces: Vec<RecordedNamespace>,
    /// Cell assignments, in synthesis order.
    pub assignments: Vec<RecordedAssignment<F>>,
    /// Selector activations, in synthesis order.
    pub selectors: Vec<RecordedSelector>,
    /// Relations declared within this region.
    pub constraints: Vec<RecordedConstraint<F>>,
}

/// A namespace on the stack when a region or table was entered.
///
/// A circuit may enter namespaces of the same name any number of times, so the
/// name does not say which of them a region is in. [`RecordedNamespace::entry`]
/// does: two regions or tables are in the same namespace exactly when their
/// stacks hold the same entry. The regions of a circuit therefore form a tree,
/// with a namespace at each inner node and a region at each leaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedNamespace {
    /// Which entry of a namespace this is: the number of namespaces the circuit
    /// had entered before it, in synthesis order.
    pub entry: usize,
    /// The namespace's name.
    pub name: String,
    /// The component the namespace identified, if it identified one.
    pub component: Option<ComponentId>,
}

/// A cell assignment, with the annotation the circuit supplied for it.
#[derive(Clone, Debug)]
pub struct RecordedAssignment<F> {
    /// Which assignment method produced this cell, and the value it fixed.
    pub kind: AssignmentKind<F>,
    /// The assigned cell, in region-relative coordinates.
    pub cell: Cell,
    /// The annotation's name, or `None` if the annotation was empty.
    pub name: Option<String>,
    /// The value type the annotation declared, if it declared one.
    pub cell_type: Option<String>,
    /// The source cell of an explicit advice copy.
    pub copied_from: Option<Cell>,
    /// Whether the witness was known during this synthesis.
    pub has_witness: bool,
}

/// The kind of assignment a recorded cell came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentKind<F> {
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

/// A selector activation within a region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedSelector {
    /// The selector's index.
    pub selector: usize,
    /// The offset within the region at which it was enabled.
    pub offset: usize,
    /// The annotation's name, or `None` if the annotation was empty.
    pub name: Option<String>,
}

/// A relation declared within a region.
#[derive(Clone, Copy, Debug)]
pub enum RecordedConstraint<F> {
    /// Two cells were constrained equal.
    Equal(Cell, Cell),
    /// A cell was constrained to a constant.
    Constant(Cell, F),
}

/// One lookup table, as the circuit requested it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedTable<F> {
    /// The table annotation's name.
    pub name: String,
    /// The namespace stack at the time the table was entered, outermost first.
    pub namespaces: Vec<RecordedNamespace>,
    /// Table cells, in synthesis order.
    pub cells: Vec<RecordedTableCell<F>>,
}

/// One cell of a lookup table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedTableCell<F> {
    /// The index of the fixed column that stores the table column.
    ///
    /// A lookup argument's table expressions query this fixed column.
    pub fixed_column: usize,
    /// The cell's offset within the table.
    pub offset: usize,
    /// The annotation's name, or `None` if the annotation was empty.
    pub name: Option<String>,
    /// The cell's value, if it was known.
    pub value: Option<F>,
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
pub struct RecordedInstanceConstraint {
    /// The constrained cell.
    pub cell: Cell,
    /// The instance column index.
    pub instance_column: usize,
    /// The absolute instance row.
    pub row: usize,
}

/// A protocol-level value that a circuit declared some of its cells to hold.
#[derive(Clone, Debug)]
pub struct RecordedValue {
    /// The name of the value.
    pub name: String,
    /// The type the annotation declared for the value, if any.
    pub value_type: Option<String>,
    /// The cells that hold the value, in the order the circuit gave them.
    pub cells: Vec<Cell>,
}

/// A protocol-level value that a circuit declared an instance cell to hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedInstanceValue {
    /// The name of the value.
    pub name: String,
    /// The type the annotation declared for the value, if any.
    pub value_type: Option<String>,
    /// The index of the instance column.
    pub instance_column: usize,
    /// The absolute row of the instance cell.
    pub row: usize,
}

/// Reads an annotation's name, treating an empty annotation as absent.
pub(crate) fn annotation_name(name: &str) -> Option<String> {
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}
