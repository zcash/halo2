//! Metadata about circuits.

use crate::plonk::{self, Any};
use alloc::borrow::ToOwned;
use alloc::string::String;
use std::fmt;

/// Metadata about a column within a circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Column {
    /// The type of the column.
    pub(super) column_type: Any,
    /// The index of the column.
    pub(super) index: usize,
}

impl fmt::Display for Column {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Column('{:?}', {})", self.column_type, self.index)
    }
}

impl From<(Any, usize)> for Column {
    fn from((column_type, index): (Any, usize)) -> Self {
        Column { column_type, index }
    }
}

impl From<plonk::Column<Any>> for Column {
    fn from(column: plonk::Column<Any>) -> Self {
        Column {
            column_type: *column.column_type(),
            index: column.index(),
        }
    }
}

/// A "virtual cell" is a PLONK cell that has been queried at a particular relative offset
/// within a custom gate.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VirtualCell {
    name: &'static str,
    pub(super) column: Column,
    pub(super) rotation: i32,
}

impl From<(Column, i32)> for VirtualCell {
    fn from((column, rotation): (Column, i32)) -> Self {
        VirtualCell {
            name: "",
            column,
            rotation,
        }
    }
}

impl From<(&'static str, Column, i32)> for VirtualCell {
    fn from((name, column, rotation): (&'static str, Column, i32)) -> Self {
        VirtualCell {
            name,
            column,
            rotation,
        }
    }
}

impl From<plonk::VirtualCell> for VirtualCell {
    fn from(c: plonk::VirtualCell) -> Self {
        VirtualCell {
            name: "",
            column: c.column.into(),
            rotation: c.rotation.0,
        }
    }
}

impl fmt::Display for VirtualCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.column, self.rotation)?;
        if !self.name.is_empty() {
            write!(f, "({})", self.name)?;
        }
        Ok(())
    }
}

// Metadata about the part of a circuit that reads a cell when it is enabled at an
/// offset of a region: a gate, or the input expressions of a lookup.
#[derive(Debug, PartialEq, Eq)]
pub enum CellUser {
    /// A gate.
    Gate(Gate),
    /// The input expressions of a lookup.
    Lookup(Lookup),
}

impl fmt::Display for CellUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellUser::Gate(gate) => gate.fmt(f),
            CellUser::Lookup(lookup) => lookup.fmt(f),
        }
    }
}

impl From<Gate> for CellUser {
    fn from(gate: Gate) -> Self {
        CellUser::Gate(gate)
    }
}

impl From<Lookup> for CellUser {
    fn from(lookup: Lookup) -> Self {
        CellUser::Lookup(lookup)
    }
}

/// The gate with this index and name.
impl From<(usize, &'static str)> for CellUser {
    fn from(gate: (usize, &'static str)) -> Self {
        CellUser::Gate(gate.into())
    }
}

/// Metadata about a configured gate within a circuit.
#[derive(Debug, PartialEq, Eq)]
pub struct Gate {
    /// The index of the active gate. These indices are assigned in the order in which
    /// `ConstraintSystem::create_gate` is called during `Circuit::configure`.
    pub(super) index: usize,
    /// The name of the active gate. These are specified by the gate creator (such as
    /// a chip implementation), and is not enforced to be unique.
    pub(super) name: &'static str,
}

impl fmt::Display for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Gate {} ('{}')", self.index, self.name)
    }
}

impl From<(usize, &'static str)> for Gate {
    fn from((index, name): (usize, &'static str)) -> Self {
        Gate { index, name }
    }
}

/// Metadata about a configured lookup within a circuit.
#[derive(Debug, PartialEq, Eq)]
pub struct Lookup {
    /// The index of the lookup. These indices are assigned in the order in which
    /// `ConstraintSystem::lookup` is called during `Circuit::configure`.
    pub(super) index: usize,
}

impl fmt::Display for Lookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lookup {}", self.index)
    }
}

impl From<usize> for Lookup {
    fn from(index: usize) -> Self {
        Lookup { index }
    }
}

/// Metadata about a configured constraint within a circuit.
#[derive(Debug, PartialEq, Eq)]
pub struct Constraint {
    /// The gate containing the constraint.
    pub(super) gate: Gate,
    /// The index of the polynomial constraint within the gate. These indices correspond
    /// to the order in which the constraints are returned from the closure passed to
    /// `ConstraintSystem::create_gate` during `Circuit::configure`.
    pub(super) index: usize,
    /// The name of the constraint. This is specified by the gate creator (such as a chip
    /// implementation), and is not enforced to be unique.
    pub(super) name: &'static str,
}

impl fmt::Display for Constraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Constraint {}{} in gate {} ('{}')",
            self.index,
            if self.name.is_empty() {
                String::new()
            } else {
                format!(" ('{}')", self.name)
            },
            self.gate.index,
            self.gate.name,
        )
    }
}

impl From<(Gate, usize, &'static str)> for Constraint {
    fn from((gate, index, name): (Gate, usize, &'static str)) -> Self {
        Constraint { gate, index, name }
    }
}

/// Metadata about an assigned region within a circuit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// The index of the region. These indices are assigned in the order in which
    /// `Layouter::assign_region` is called during `Circuit::synthesize`.
    pub(super) index: usize,
    /// The name of the region. This is specified by the region creator (such as a chip
    /// implementation), and is not enforced to be unique.
    pub(super) name: String,
}

impl fmt::Display for Region {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Region {} ('{}')", self.index, self.name)
    }
}

impl From<(usize, String)> for Region {
    fn from((index, name): (usize, String)) -> Self {
        Region { index, name }
    }
}

impl From<(usize, &str)> for Region {
    fn from((index, name): (usize, &str)) -> Self {
        Region {
            index,
            name: name.to_owned(),
        }
    }
}

/// Metadata about an assigned lookup table within a circuit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// The index of the table. These indices are assigned in the order in which
    /// `Layouter::assign_table` is called during `Circuit::synthesize`.
    pub(super) index: usize,
    /// The name of the table. This is specified by the table creator (such as a chip
    /// implementation), and is not enforced to be unique.
    pub(super) name: String,
}

impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Table {} ('{}')", self.index, self.name)
    }
}

impl From<(usize, String)> for Table {
    fn from((index, name): (usize, String)) -> Self {
        Table { index, name }
    }
}

impl From<(usize, &str)> for Table {
    fn from((index, name): (usize, &str)) -> Self {
        Table {
            index,
            name: name.to_owned(),
        }
    }
}

/// Metadata about what assigned a cell within a circuit: a region, or an assignment
/// made outside any region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellOwner {
    /// The region that assigned the cell.
    Region(Region),
    /// No region. A floor planner assigns fixed cells outside any region: the
    /// constants that it places, and the padding of each lookup table.
    OutsideRegion,
}

impl fmt::Display for CellOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellOwner::Region(region) => region.fmt(f),
            CellOwner::OutsideRegion => write!(f, "outside any region"),
        }
    }
}

impl From<Region> for CellOwner {
    fn from(region: Region) -> Self {
        CellOwner::Region(region)
    }
}

/// The region with this index and name.
impl From<(usize, String)> for CellOwner {
    fn from(region: (usize, String)) -> Self {
        CellOwner::Region(region.into())
    }
}

/// The region with this index and name.
impl From<(usize, &str)> for CellOwner {
    fn from(region: (usize, &str)) -> Self {
        CellOwner::Region(region.into())
    }
}
