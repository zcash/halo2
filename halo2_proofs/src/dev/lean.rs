//! Transcribes a circuit's constraints and logical layout to Lean.
//!
//! [`transcribe`] runs `configure` and then synthesizes the circuit once, as key
//! generation does, against the recorder that collects the logical region
//! footprints `MockProver` checks. The closure of a fixed or a table assignment is
//! run, the closure of an advice assignment is not, and the value of an instance
//! cell is unknown. The circuit's floor planner is never invoked, so regions are
//! described by index and offset rather than by absolute row: this is the layout
//! the circuit asked for, before placement.
//!
//! A rendering states the circuit as it is. A circuit that renders may be one that
//! no witness satisfies or that no floor planner can lay out, and it is
//! `MockProver` that reports what is wrong with one. The rendering fails, with a
//! [`RenderError`], only where the logical layout does not determine what to
//! state.
//!
//! # Constraints
//!
//! Gates and lookup arguments are read from the [`ConstraintSystem`] that
//! `configure` built, before selector compression:
//!
//! - A gate is a `Prop`-valued structure `Gate.<gate>` over a `Region F` and an
//!   offset within it, with one field per constraint stating that its polynomial
//!   is zero, written as the arithmetic the circuit configured over column
//!   queries. A polynomial `x * (1 - x) * ... * (n - 1 - x)` is stated as
//!   `IsBool x` or `InRange n x`, which unfold to it.
//! - Selectors are fixed by the circuit, so they are not cells. A gate whose
//!   polynomials are all `selector * body` for one simple selector is its
//!   bodies. Any other gate, and every lookup argument that reads a selector,
//!   takes `sel`, the value of each selector at the offset, which a region
//!   supplies as `enabled [...]` with the selectors it enables there.
//! - A region applies a gate or a lookup argument at the offsets where the
//!   selectors it enables and the fixed cells it assigns switch the constraint
//!   on. Those offsets are the ones its footprint gives, which `MockProver`
//!   holds the region to as well: where a selector or a fixed cell of the region
//!   keeps a term of the constraint from vanishing. A constraint that reads an
//!   advice cell where no selector is enabled and every fixed cell is zero, or a
//!   gate that is not zero there, constrains rows that no region switches it on
//!   at, and fails the rendering.
//! - Gates share one definition exactly when they have the same name and state
//!   the same: the same parameters, and the same constraint names and
//!   polynomials in the same order, over the same columns, rotations, and
//!   selectors. Which gate of the constraint system it is, and which simple
//!   selector was split off it, is not compared. A region applies a shared
//!   definition wherever it applies one of its gates. A comment
//!   before the definition gives the indices of its gates.
//! - A table is `Table.<table>`, the list of its rows. A lookup argument takes
//!   no name, so it is `Lookup.lookup<i>` for its index `i`: a `Prop` stating
//!   that its inputs at an offset are together in a row of its table. Where
//!   nothing switches it on its inputs are constants, and
//!   `Lookup.lookup<i>.disabled` states that of the constants. Each table loads
//!   fixed columns of its own, and the table of a lookup argument is the one that
//!   loads the columns it looks its inputs up in.
//!
//! # Layout
//!
//! The annotations that name what is rendered are evaluated and kept: the region
//! name, the enclosing namespace stack with any [`ComponentId`], and each cell's
//! name and [`CellAnnotation::cell_type`]. Relations that take no annotation
//! (equality, constant, and instance constraints) are recorded as edges between
//! cells.
//!
//! The values a circuit fixes are kept: fixed cells, constants, and table cells.
//! Witness values are never computed, and instance values are unknown.
//!
//! A cell is a column and an offset within one region, and there are no rows
//! outside a region, so each region is its own `Region F`. Every cell that a
//! constraint applied in a region reads is the region's. A fixed cell among them
//! that the region did not assign is zero. An advice cell among them that the
//! region did not assign is read as any other, and nothing is stated of it. A
//! constraint that reads a cell before the first offset of its region fails the
//! rendering, as does a region that assigns a fixed cell values that differ, of
//! which only the last is fixed. A lookup argument's inputs are one tuple, so a
//! selector on one of them makes the region read all of them. Only instance
//! cells are addressed by absolute row. Everything the rendering states is a
//! field of a structure, named after what it states. With `D` the name passed
//! to [`Transcription::to_lean`], the rules are these.
//!
//! ## Numbering
//!
//! - Gate definitions, tables, shapes, the constraints of one gate, the cells of
//!   one shape, and the definitions of one family of namespaces are named after
//!   an annotation. The first of a name in its scope has it as written, and
//!   each later one gains a ` #k` suffix, where `k` counts from one the earlier
//!   items of that name: `«z»`, `«z #1»`, `«z #2»`.
//! - The children of one node of the tree of regions are numbered otherwise:
//!   where several have the same name, whether regions or namespaces, each
//!   gains a ` #k` suffix, where `k` counts from zero the earlier children of
//!   that name.
//! - An empty name is read as the kind of the item: `gate`, `constraint`,
//!   `table`, `shape`, `cell`, `region`, or `namespace`.
//!
//! ## Shapes
//!
//! - What a region states of its own cells is its *shape*, `Shape.<shape>`,
//!   named after the region's annotation: a `Prop`-valued structure over a
//!   `Region F`. Regions whose shapes render identically share one, and a
//!   comment before it gives their indices.
//! - Each cell the region assigned is the function `Cell.<shape>.<cell>`,
//!   reading its column at its offset, named after the cell's annotation and
//!   numbered in the order the region assigned them. A comment gives the
//!   column, the offset, and the type the circuit declared.
//! - The shape has one field per value or equality that the region gives one of
//!   its cells, as described under "Equalities", and then, by offset, one per
//!   gate or lookup argument applied there: `«<label> @ <offset>»`, where the
//!   label of `Gate.<gate>` is `<gate>` and that of `Lookup.lookup<i>` is
//!   `lookup<i>`.
//!
//! ## Namespaces
//!
//! - The regions form a tree: the circuit at the root, a namespace at each
//!   inner node, and a region at each leaf, with the children of a node in the
//!   order the circuit first entered them. Two namespaces of one name that the
//!   circuit entered separately are two nodes. A namespace that holds no region is not
//!   in the tree.
//! - A namespace other than the root that has exactly one child, a region or a
//!   namespace, is *collapsed*: it has no structures and no step in a path, and
//!   the child is a child of the node above in its place, named after the
//!   namespace. This is applied from the leaves up, so a chain of such
//!   namespaces is the child at its end, named after the outermost. The rules
//!   below are of the tree after collapsing.
//! - A child is named after its annotation, or after the outermost namespace
//!   collapsed into it.
//! - A namespace is two structures. `Cells F` has one field per child:
//!   `Region F` for a region, and the `Cells F` of a namespace. `Constraints c`
//!   is a `Prop` over the namespace's own `c : Cells F`, with one field per
//!   child, `Shape.<shape> c.<region>` or the `Constraints` of
//!   `c.<namespace>`, and then the equalities the namespace holds. It also
//!   takes `instances`, after `c`, exactly when an equality at or below it
//!   relates a cell to an instance cell.
//! - The structures of the root are `D.Cells F` and `D c instances`, over the
//!   instance cells by column and row. `D` also has the field
//!   `«lookup<i> disabled»` for each lookup argument.
//! - The fields of a child are in the order the circuit first entered the
//!   children. A comment titles each run of children of one kind,
//!   `-- Regions.` or `-- Child namespaces.`, and the equalities,
//!   `-- Equalities that leave a region.`, unless the structure has only one
//!   such group. The children have no titles where there are three or more and
//!   the two kinds alternate one at a time through them all.
//! - A namespace whose annotation gives a [`ComponentId`] is of the *family* of
//!   that component, and its structures are `Component.<component>.Cells` and
//!   `Component.<component>.Constraints`. Any other namespace is of the family
//!   of its own name, and its structures are `Namespace.<name>.Cells` and
//!   `Namespace.<name>.Constraints`. A namespace that gives no component and
//!   has namespaces collapsed into it is of the family of the component that
//!   the innermost of those gives, if any does.
//! - Namespaces share their two structures exactly when they are of one family
//!   and the structures state the same: children of the same field names in
//!   the same order, each a region of the same shape or a namespace of the same
//!   definition, and the same equalities, under the same field names, between
//!   the same cells as read from the namespace, or to the same constants or
//!   instance cells. Where a namespace is in the tree is not compared, and for
//!   a component nor is its name. Namespaces of different families never share
//!   a definition.
//! - The definitions of one family that differ are its variants, numbered in
//!   the order their first namespaces end: `Component.«ecc.mul»`, then
//!   `Component.«ecc.mul #1»`. The name of a field numbers siblings and the name
//!   of its type numbers variants, so the two numbers are unrelated. A comment
//!   before each definition gives the number of namespaces that share it and
//!   the path of the first.
//!
//! So with `c : D.Cells F` and `h : D c instances`, the region `b` in the
//! namespace `a` of several children is `c.a.b`, its shape is `h.a.b`, and a
//! gate of it is `h.a.b.«<gate> @ <offset>»`.
//!
//! ## Equalities
//!
//! The rendering states one field for each declaration that joins two values
//! not already joined, and nothing for one that is repeated, reversed, or implied
//! by those before it. A value is a cell, an instance cell, or a constant. What
//! joins two of them is an equality the circuit constrains between two cells, a
//! value a region fixes in a cell, a constant or instance cell that an advice
//! cell is assigned from or constrained to, or zero for a fixed cell that a
//! constraint reads and the region did not assign.
//!
//! The field is for the later of the two values, and states that it equals the
//! earlier, as the declaration tied them. A cell is later than every constant
//! and instance cell. Of two cells, the later is the one in the later region, or
//! in one region the one assigned later, with a cell the region never assigned
//! after those it did.
//!
//! Where the field is, and its name:
//!
//! - What a region declares of its own cells is in its shape: the values of its
//!   assignments in order, then the zeros, then its equalities and constants in
//!   order. The field is named after the cell, `«x»`, or
//!   `«advice <column> @ <offset>»` or `«fixed <column> @ <offset>»` for a cell
//!   the region never assigned.
//! - Every other declaration is read after the shapes, in synthesis order:
//!   region by region, the instance cells the region assigns advice cells from,
//!   then its equalities and constants that are not between its own cells, and
//!   after every region the cells the circuit constrains to instance cells. One
//!   that the shapes and the declarations before it already imply is dropped.
//!   Its field is in the `Constraints` of the lowest namespace that holds both
//!   values, or in `D`: for two cells, the deepest namespace both regions are
//!   in, and for a cell and a constant or instance cell, the namespace the
//!   cell's region is directly in. It is named by the path of the cell from that
//!   namespace and then the cell's name, separated by ` / `: `«swap / copy a»`
//!   for the cell `copy a` of the region `swap`, and
//!   `«hash / hash_to_point / x_a»` for a cell one namespace deeper.
//! - If a structure has more than one field for a cell, because several
//!   declarations each joined it to something new, the second gains the suffix
//!   ` (2)`, the third ` (3)`, and so on.
//!
//! ## Bound variables and rejected names
//!
//! A structure binds `r` for a region, `c` for the cells of a namespace, and
//! `instances`. Each gains primes until no cell and no child it is bound beside
//! has its name. A rendering in which two declarations would have one Lean
//! name, or a field or a namespace would hide a name that its structure refers
//! to, fails with a [`RenderError`], as does one whose logical layout does not
//! determine what a constraint reads.
//!
//! # Interface
//!
//! A statement about a circuit is about a few of its cells: the ones that hold the
//! values the protocol names. A circuit declares them with
//! [`Layouter::declare_value`] and [`Layouter::declare_instance`], which constrain
//! nothing. The rendering collects the declared cells into a `Witness` structure
//! and the declared instance cells into a `PublicInputs` structure, each with one
//! field per value, named after it, so that a specification can refer to a value
//! by name rather than by where the circuit put it. A value of one cell is an `F`,
//! of up to four a tuple, and of more a `Vector` in the order the circuit gave.
//!
//! A statement about a circuit also names values that are neither: ones the
//! circuit computes on the way, such as the output of a hash. A circuit declares
//! those with [`Layouter::declare_intermediate`], and the rendering collects them
//! into an `Intermediate` structure in the same way, so that what a gadget
//! computes can be stated over a named value.
//!
//! # Binary components
//!
//! Under `unstable-binary-circuits`, the same pass builds the binary circuit of
//! the segments that the circuit assigns with `Layouter::assign_segment`, and
//! keeps each cell that an input of a segment is read from or that a region
//! assigns from bits of a segment. `Transcription::binary` is that circuit as the
//! `binary` module reads it, which renders as a Lean module of its own. For a
//! circuit with a binary component the rendering of the arithmetic circuit also
//! declares, under `<definition>.BinaryBound`, a structure of the cells that
//! each segment binds, and `<definition>.binaryBound`, which reads each of those
//! cells by its path through the regions.
//!
//! [`Layouter::declare_intermediate`]: crate::circuit::Layouter::declare_intermediate
//! [`Layouter::declare_value`]: crate::circuit::Layouter::declare_value
//! [`Layouter::declare_instance`]: crate::circuit::Layouter::declare_instance
//!
//! # The Lean library
//!
//! A rendered module imports [`PRELUDE_MODULE`], which declares what the rendered
//! definitions are stated with. It is a module of the Lean library in the `lean`
//! directory of this repository, so a rendered module is checked in a Lean project
//! that depends on that library. See `lean/README.md`.
//!
//! A rendered module is a module of Lean's module system. It has this form, with
//! every declaration between the two `namespace` lines:
//!
//! ```text
//! module
//!
//! public import Halo2.Proofs.Prelude
//!
//! @[expose] public section
//!
//! namespace <namespace>
//! open Halo2
//! ...
//! end <namespace>
//! ```
//!
//! A module that imports a rendered one has the prelude too, and can name every
//! declaration of the rendering and unfold every definition, such as a cell
//! `Cell.<shape>.<cell>` to its column and offset. A comment may be put before
//! `module`, and nothing else.
//!
//! [`ComponentId`]: crate::circuit::ComponentId
//! [`CellAnnotation::cell_type`]: crate::circuit::CellAnnotation::cell_type

use std::{error, fmt};

use ff::Field;

#[cfg(feature = "unstable-binary-circuits")]
use self::binary::{BinaryError, BinaryTranscription};
use crate::{
    circuit::{
        footprint::{
            self, record::LayoutRecord, Constraint, RegionReads, RegionRequests, Unguarded,
        },
        Cell,
    },
    plonk::{Circuit, ConstraintSystem, Error},
};

#[cfg(feature = "unstable-binary-circuits")]
pub mod binary;
mod constraints;
mod output;

/// The Lean module that every rendered transcription imports.
///
/// It is a module of the Lean library in the `lean` directory of this repository.
/// It declares what the rendered definitions are stated with, such as `Region` and
/// `IsBool`, and nothing else. It imports nothing, assumes no axiom, and is
/// the same for every circuit.
pub const PRELUDE_MODULE: &str = "Halo2.Proofs.Prelude";

/// Synthesizes `circuit` as key generation does, and returns its constraints and
/// annotated logical layout.
///
/// The closure of a fixed or a table assignment is run, the closure of an advice
/// assignment is not, and the value of an instance cell is unknown. The circuit is
/// synthesized as it is given, and its floor planner is not invoked.
///
/// Returns [`Error::BoundsFailure`] for a circuit with a region that uses an offset
/// that no row can have, whose layout cannot be stated.
pub fn transcribe<F: Field, C: Circuit<F>>(circuit: &C) -> Result<Transcription<F>, Error> {
    let mut constraint_system = ConstraintSystem::default();
    let config = C::configure(&mut constraint_system);

    let (requests, layout) = footprint::collect_annotated(circuit, config)?;
    if requests.unusable_offsets().next().is_some() {
        return Err(Error::BoundsFailure);
    }
    #[cfg(feature = "unstable-binary-circuits")]
    let binary = {
        let segments = requests.segments();
        (!segments.footprints().is_empty())
            .then(|| BinaryTranscription::new(segments.circuit(), &binary::bindings(segments)))
    };
    Ok(Transcription {
        reads: requests.reads(&constraint_system),
        unguarded: footprint::unguarded(&constraint_system),
        constraint_system,
        requests,
        layout,
        #[cfg(feature = "unstable-binary-circuits")]
        binary_bound: binary
            .as_ref()
            .and_then(|binary| binary.as_ref().ok())
            .map(BinaryTranscription::bound_cells),
        #[cfg(not(feature = "unstable-binary-circuits"))]
        binary_bound: None,
        #[cfg(feature = "unstable-binary-circuits")]
        binary,
    })
}

/// A circuit's constraints and logical layout, before floor planning.
///
/// It is what [`transcribe`] read from a circuit, and holds nothing else: it cannot
/// be built or changed otherwise, so its rendering is of the circuit.
#[derive(Debug)]
pub struct Transcription<F: Field> {
    /// The constraint system `configure` built, before selector compression.
    constraint_system: ConstraintSystem<F>,
    /// The footprint of each region, in synthesis order.
    requests: RegionRequests<F>,
    /// What the gates and the lookup inputs read in each region, and where each
    /// region applies them.
    reads: Vec<RegionReads>,
    /// What each gate and the inputs of each lookup are where nothing switches them
    /// on.
    unguarded: Vec<(Constraint, Unguarded<F>)>,
    /// The annotations, the order of the assignments, the tables, and the relations
    /// and values that the circuit declares.
    layout: LayoutRecord<F>,
    /// The cells that the binary component of the circuit binds, for a circuit
    /// that has one that was read.
    binary_bound: Option<BinaryBound>,
    /// The binary component of the circuit, for a circuit that has one, or why
    /// it cannot be read as the namespaces of its construction.
    #[cfg(feature = "unstable-binary-circuits")]
    binary: Option<Result<BinaryTranscription, BinaryError>>,
}

#[cfg(feature = "unstable-binary-circuits")]
impl<F: Field> Transcription<F> {
    /// The binary circuit that the segments of the circuit build, in synthesis
    /// order, or `None` for a circuit that is only arithmetic.
    ///
    /// The rendering of [`Self::to_lean`] declares the structures of the cells
    /// that the binary circuit binds, which
    /// [`BinaryTranscription::to_lean`] refers to with
    /// [`BoundCells`](binary::BoundCells).
    pub fn binary(&self) -> Result<Option<&BinaryTranscription>, BinaryError> {
        match &self.binary {
            None => Ok(None),
            Some(Ok(binary)) => Ok(Some(binary)),
            Some(Err(error)) => Err(error.clone()),
        }
    }
}

/// The cells of a circuit that the binary circuit of its segments binds, by the
/// names that the binary circuit gives them: a value of a structure whose fields
/// are cells, or are values of other such structures.
#[derive(Clone, Debug)]
struct BinaryBound {
    /// The structures, each after the structures of its fields. The last is the
    /// structure of the cells that the whole binary circuit binds.
    structures: Vec<BoundStructure>,
    /// The cells that the whole binary circuit binds: the value of each field of
    /// the last structure, in order.
    cells: Vec<BoundValue>,
}

/// A structure of cells that a part of a binary circuit binds.
#[derive(Clone, Debug)]
struct BoundStructure {
    /// The name of the part.
    name: String,
    /// The name of each field, and what it holds.
    fields: Vec<(String, BoundField)>,
}

/// What a field of a [`BoundStructure`] holds.
#[cfg_attr(
    not(any(test, feature = "unstable-binary-circuits")),
    expect(dead_code, reason = "only a circuit with a binary circuit binds cells")
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundField {
    /// This number of cells.
    Cells(usize),
    /// A value of the structure at this index of [`BinaryBound::structures`].
    Structure(usize),
}

/// The value of a field of a [`BoundStructure`].
#[cfg_attr(
    not(any(test, feature = "unstable-binary-circuits")),
    expect(dead_code, reason = "only a circuit with a binary circuit binds cells")
)]
#[derive(Clone, Debug)]
enum BoundValue {
    /// The cells, in order.
    Cells(Vec<Cell>),
    /// The value of each field of the structure, in order.
    Structure(Vec<BoundValue>),
}

/// A circuit that [`Transcription::to_lean`] cannot state in Lean.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    /// A gate or lookup argument queries an instance column, which reads an
    /// absolute row from a position relative to a region.
    InstanceQuery {
        /// The gate or lookup argument.
        constraint: String,
    },
    /// No table loads every column a lookup argument looks its inputs up in.
    LookupWithoutTable {
        /// The index of the lookup argument.
        lookup: usize,
    },
    /// A region assigned a fixed cell whose value was unknown during synthesis.
    UnknownFixedValue {
        /// The name of the region.
        region: String,
        /// The index of the fixed column.
        column: usize,
        /// The offset of the cell within the region.
        offset: usize,
    },
    /// A region assigned a fixed cell more than once, to values that differ. Only
    /// the last value is fixed.
    FixedCellAssignedTwice {
        /// The name of the region.
        region: String,
        /// The index of the fixed column.
        column: usize,
        /// The offset of the cell within the region.
        offset: usize,
    },
    /// A table loaded no known value into one of its columns at one of its rows.
    UnknownTableValue {
        /// The name of the table.
        table: String,
        /// The index of the fixed column behind the table column.
        column: usize,
        /// The offset of the cell within the table.
        offset: usize,
    },
    /// A gate or lookup argument applied in a region reads a cell before the first
    /// offset of the region.
    ReadOutsideRegion {
        /// The name of the region.
        region: String,
        /// The Lean name of the gate or lookup argument.
        constraint: String,
        /// The offset it reads, relative to the region.
        offset: i64,
    },
    /// A gate or a lookup argument constrains the rows where no selector is enabled
    /// and every fixed cell is zero: it reads an advice cell there, or is a gate
    /// that is not zero there. No region applies it at those rows, and before floor
    /// planning there is no cell outside a region for it to read.
    UnguardedConstraint {
        /// The gate or lookup argument.
        constraint: String,
    },
    /// The circuit declared a value, or an intermediate value, held by no cell.
    ValueWithoutCells {
        /// The name of the value.
        name: String,
    },
    /// Two declarations of the rendering would have the same Lean name: two cells
    /// of a region, two children of a namespace, or a child and a declaration the
    /// rendering makes beside it.
    DuplicateName {
        /// The Lean name.
        name: String,
    },
    /// A field of a structure would hide a name that the fields after it refer to.
    ShadowingField {
        /// The Lean name of the structure.
        structure: String,
        /// The Lean name of the field.
        field: String,
    },
    /// The definition that namespaces share would be declared in a Lean namespace
    /// that hides one its structures refer to.
    ShadowingNamespace {
        /// The Lean namespace.
        namespace: String,
    },
    /// The cells that the binary circuit binds are not a value of the structures
    /// that the binary circuit names them by.
    BinaryBound,
    /// The binary circuit of the segments cannot be read as the namespaces of its
    /// construction.
    #[cfg(feature = "unstable-binary-circuits")]
    BinaryCircuit(BinaryError),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::InstanceQuery { constraint } => {
                write!(f, "{constraint} queries an instance column")
            }
            RenderError::LookupWithoutTable { lookup } => {
                write!(f, "no table loads the columns of lookup {lookup}")
            }
            RenderError::UnknownFixedValue {
                region,
                column,
                offset,
            } => write!(
                f,
                "region \"{region}\" assigns no known value to fixed column {column} at offset {offset}"
            ),
            RenderError::FixedCellAssignedTwice {
                region,
                column,
                offset,
            } => write!(
                f,
                "region \"{region}\" assigns fixed column {column} at offset {offset} more than once, to values that differ"
            ),
            RenderError::UnknownTableValue {
                table,
                column,
                offset,
            } => write!(
                f,
                "table \"{table}\" loads no known value into fixed column {column} at offset {offset}"
            ),
            RenderError::ReadOutsideRegion {
                region,
                constraint,
                offset,
            } => write!(
                f,
                "{constraint} applied in region \"{region}\" reads offset {offset}, before the region"
            ),
            RenderError::UnguardedConstraint { constraint } => write!(
                f,
                "{constraint} constrains the rows where no selector is enabled and every fixed cell is zero"
            ),
            RenderError::ValueWithoutCells { name } => {
                write!(f, "the declared value \"{name}\" is held by no cell")
            }
            RenderError::DuplicateName { name } => {
                write!(f, "the rendering declares {name} more than once")
            }
            RenderError::ShadowingField { structure, field } => write!(
                f,
                "the field {field} of {structure} hides a name the structure refers to"
            ),
            RenderError::BinaryBound => write!(
                f,
                "the cells that the binary circuit binds are not a value of their structures"
            ),
            #[cfg(feature = "unstable-binary-circuits")]
            RenderError::BinaryCircuit(error) => write!(f, "{error}"),
            RenderError::ShadowingNamespace { namespace } => write!(
                f,
                "the namespace {namespace} hides a name that the structures declared in it refer to"
            ),
        }
    }
}

impl error::Error for RenderError {}

#[cfg(test)]
mod tests {
    use std::{cell::Cell as Counter, collections::BTreeSet};

    use pasta_curves::Fp;

    use super::*;
    use crate::{
        circuit::{
            footprint::record::{
                AssignmentKind, RecordedConstraint, RecordedInstanceValue, RecordedNamespace,
                RecordedTableCell,
            },
            Cell, CellAnnotation, ComponentId, Layouter, NamespaceAnnotation, SimpleFloorPlanner,
            Value,
        },
        plonk::{
            Advice, Any, Circuit, Column, Constraint, ConstraintSystem, Error, Expression, Fixed,
            Instance, Selector, TableColumn,
        },
        poly::Rotation,
    };

    /// A cell annotation that declares a value type.
    struct Typed {
        name: &'static str,
        ty: &'static str,
    }

    impl CellAnnotation for Typed {
        fn as_str(&self) -> &str {
            self.name
        }

        fn cell_type(&self) -> Option<&str> {
            Some(self.ty)
        }
    }

    /// A namespace annotation that identifies a component.
    struct Named {
        name: &'static str,
        component: Option<ComponentId>,
    }

    impl NamespaceAnnotation for Named {
        fn as_str(&self) -> &str {
            self.name
        }

        fn component(&self) -> Option<&ComponentId> {
            self.component.as_ref()
        }
    }

    #[derive(Clone)]
    struct TestCircuit {
        with_witness: bool,
    }

    #[derive(Clone, Debug)]
    struct Config {
        a: Column<Advice>,
        f: Column<Fixed>,
        s: Selector,
        q: Selector,
        t: TableColumn,
    }

    impl Circuit<Fp> for TestCircuit {
        type Config = Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                with_witness: false,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let f = meta.fixed_column();
            meta.enable_equality(a);
            meta.enable_equality(f);
            let s = meta.selector();
            let q = meta.complex_selector();
            let t = meta.lookup_table_column();

            meta.create_gate("mul", |meta| {
                let s = meta.query_selector(s);
                let a = meta.query_advice(a, Rotation::cur());
                let f = meta.query_fixed(f);
                let one = Expression::Constant(Fp::ONE);
                let constraints: Vec<Constraint<Fp>> = vec![
                    ("product", s.clone() * (a.clone() * f - one)).into(),
                    (s * a).into(),
                ];
                constraints
            });

            meta.lookup(|meta| {
                let q = meta.query_selector(q);
                let a = meta.query_advice(a, Rotation::cur());
                vec![(q * a, t)]
            });

            Config { a, f, s, q, t }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cell = layouter.assign_region(
                || "outer",
                |mut region| {
                    let x = region.assign_advice(
                        || Typed {
                            name: "x",
                            ty: "Fp",
                        },
                        config.a,
                        1,
                        || {
                            if self.with_witness {
                                Value::known(Fp::from(7))
                            } else {
                                Value::unknown()
                            }
                        },
                    )?;
                    region.assign_fixed(
                        || Typed {
                            name: "k",
                            ty: "Fp",
                        },
                        config.f,
                        1,
                        || Value::known(Fp::from(3)),
                    )?;
                    config.s.enable(&mut region, 1)?;
                    config.q.enable(&mut region, 1)?;
                    let cell = x.cell();
                    region.constrain_constant(cell, Fp::from(7))?;
                    Ok(cell)
                },
            )?;

            layouter.assign_region(
                || "second",
                |mut region| {
                    let y =
                        region.assign_advice(|| "y", config.a, 2, || Value::known(Fp::from(9)))?;
                    // The circuit declares this equality twice.
                    region.constrain_equal(cell, y.cell())?;
                    region.constrain_equal(cell, y.cell())
                },
            )?;

            let mut nested = layouter.namespace(|| Named {
                name: "gadget",
                component: Some(ComponentId::new("test-component")),
            });
            nested.assign_region(
                || "nested",
                |mut region| {
                    region.assign_advice(|| "z", config.a, 0, || Value::known(Fp::from(1)))?;
                    Ok(())
                },
            )?;
            nested.assign_table(
                || "lookup",
                |mut table| {
                    table.assign_cell(
                        || Typed {
                            name: "row0",
                            ty: "Fp",
                        },
                        config.t,
                        0,
                        || Value::known(Fp::from(0)),
                    )
                },
            )?;
            drop(nested);

            // The same region again, outside the namespace.
            layouter.assign_region(
                || "nested",
                |mut region| {
                    region.assign_advice(|| "z", config.a, 0, || Value::known(Fp::from(1)))?;
                    Ok(())
                },
            )
        }
    }

    fn transcribe_test_circuit() -> Transcription<Fp> {
        transcribe(&TestCircuit { with_witness: true }).expect("synthesis succeeds")
    }

    #[test]
    fn records_regions_and_assignments() {
        let transcription = transcribe_test_circuit();
        assert_eq!(transcription.layout.regions.len(), 4);

        let outer = &transcription.layout.regions[0];
        assert_eq!(outer.name, "outer");
        assert!(outer.namespaces.is_empty());
        assert_eq!(outer.assignments.len(), 2);

        let x = &outer.assignments[0];
        assert_eq!(x.kind, AssignmentKind::Advice);
        assert_eq!(x.name.as_deref(), Some("x"));
        assert_eq!(x.cell_type.as_deref(), Some("Fp"));
        assert_eq!(*x.cell.region_index(), 0);
        assert_eq!(x.cell.row_offset(), 1);
        assert_eq!(x.cell.column().column_type(), &Any::Advice);

        let k = &outer.assignments[1];
        assert_eq!(k.kind, AssignmentKind::Fixed(Some(Fp::from(3))));
        assert_eq!(k.name.as_deref(), Some("k"));
        assert_eq!(k.cell.row_offset(), 1);

        assert_eq!(
            transcription.requests.regions()[0].selectors,
            BTreeSet::from([(0, 1), (1, 1)])
        );
        assert!(matches!(
            &outer.constraints[..],
            &[RecordedConstraint::Constant(cell, value)]
                if cell.is_same(&x.cell) && value == Fp::from(7),
        ));

        let second = &transcription.layout.regions[1];
        assert_eq!(second.assignments[0].name.as_deref(), Some("y"));
        assert_eq!(second.constraints.len(), 2);
        for constraint in &second.constraints {
            assert!(matches!(
                constraint,
                RecordedConstraint::Equal(left, right)
                    if left.is_same(&x.cell) && right.is_same(&second.assignments[0].cell),
            ));
        }
    }

    #[test]
    fn records_namespaces_and_components() {
        let transcription = transcribe_test_circuit();

        // Regions outside a namespace carry no namespace stack.
        assert!(transcription.layout.regions[0].namespaces.is_empty());
        assert!(transcription.layout.regions[1].namespaces.is_empty());

        // The nested region records the enclosing namespace and its component.
        let nested = &transcription.layout.regions[2];
        assert_eq!(nested.name, "nested");
        assert_eq!(
            nested.namespaces,
            vec![RecordedNamespace {
                entry: 0,
                name: "gadget".to_owned(),
                component: Some(ComponentId::new("test-component")),
            }]
        );

        // A table entered through the same namespace records it too.
        assert_eq!(transcription.layout.tables.len(), 1);
        let table = &transcription.layout.tables[0];
        assert_eq!(table.name, "lookup");
        assert_eq!(table.namespaces, nested.namespaces);
        // The table column is stored in the second fixed column.
        assert_eq!(
            table.cells,
            vec![RecordedTableCell {
                fixed_column: 1,
                offset: 0,
                name: Some("row0".to_owned()),
                value: Some(Fp::ZERO),
            }]
        );
    }

    #[test]
    fn transcribes_as_key_generation_synthesizes() {
        /// Counts the closures that a synthesis runs.
        struct Counts {
            advice: Counter<usize>,
            fixed: Counter<usize>,
            table: Counter<usize>,
        }

        impl Circuit<Fp> for Counts {
            type Config = (Column<Advice>, Column<Fixed>, TableColumn);
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                unreachable!("a circuit is transcribed as it is given")
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                (
                    meta.advice_column(),
                    meta.fixed_column(),
                    meta.lookup_table_column(),
                )
            }

            fn synthesize(
                &self,
                (a, f, t): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                let count = |counter: &Counter<usize>| {
                    counter.set(counter.get() + 1);
                    Value::known(Fp::ONE)
                };
                layouter.assign_region(
                    || "region",
                    |mut region| {
                        let advice = region.assign_advice(|| "a", a, 0, || count(&self.advice))?;
                        advice
                            .value()
                            .map(|_| panic!("no advice value is computed"));
                        region.assign_fixed(|| "f", f, 0, || count(&self.fixed))?;
                        Ok(())
                    },
                )?;
                layouter.assign_table(
                    || "table",
                    |mut table| table.assign_cell(|| "t", t, 0, || count(&self.table)),
                )
            }
        }

        let circuit = Counts {
            advice: Counter::new(0),
            fixed: Counter::new(0),
            table: Counter::new(0),
        };
        transcribe(&circuit).expect("synthesis succeeds");
        // The circuit is synthesized once.
        assert_eq!(circuit.advice.get(), 0);
        assert_eq!(circuit.fixed.get(), 1);
        assert_eq!(circuit.table.get(), 1);
    }

    #[test]
    fn a_region_with_an_offset_that_no_row_can_have_is_rejected() {
        struct Offset(usize);

        impl Circuit<Fp> for Offset {
            type Config = (Column<Advice>, Selector);
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self(self.0)
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                (meta.advice_column(), meta.selector())
            }

            fn synthesize(
                &self,
                (advice, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "region",
                    |mut region| {
                        region.assign_advice(|| "cell", advice, 0, || Value::known(Fp::ONE))?;
                        selector.enable(&mut region, self.0)
                    },
                )
            }
        }

        assert!(transcribe(&Offset((1 << 31) - 1)).is_ok());
        for offset in [1 << 31, usize::MAX] {
            assert!(matches!(
                transcribe(&Offset(offset)),
                Err(Error::BoundsFailure)
            ));
        }
    }

    /// A circuit that declares equalities repeatedly, in both directions, and where
    /// earlier ones already imply them.
    struct Copies;

    impl Circuit<Fp> for Copies {
        type Config = (Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let i = meta.instance_column();
            meta.enable_equality(a);
            meta.enable_equality(i);
            (a, i)
        }

        fn synthesize(
            &self,
            (column, instance): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let mut assign = |others: &[Cell]| {
                layouter.assign_region(
                    || "pair",
                    |mut region| {
                        let first = region
                            .assign_advice(|| "p", column, 0, || Value::known(Fp::ONE))?
                            .cell();
                        let second = region
                            .assign_advice(|| "q", column, 1, || Value::known(Fp::ONE))?
                            .cell();
                        region.constrain_equal(first, second)?;
                        region.constrain_equal(second, first)?;
                        region.constrain_equal(first, first)?;
                        for other in others {
                            region.constrain_equal(first, *other)?;
                            region.constrain_equal(*other, second)?;
                        }
                        Ok(first)
                    },
                )
            };
            let first = assign(&[])?;
            let second = assign(&[first])?;
            assign(&[second, first])?;

            let fourth = assign(&[])?;
            let fifth = assign(&[])?;
            let sixth = assign(&[])?;
            layouter.constrain_instance(fourth, instance, 0)?;
            layouter.constrain_instance(fifth, instance, 0)?;
            layouter.constrain_instance(fourth, instance, 0)?;
            layouter.constrain_instance(sixth, instance, 1)
        }
    }

    /// A circuit whose gate reads an advice cell `ROTATION` offsets from the only
    /// offset its region uses, and a fixed cell the region does not assign.
    struct Reads<const ROTATION: i32>;

    impl<const ROTATION: i32> Circuit<Fp> for Reads<ROTATION> {
        type Config = (Column<Advice>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let f = meta.fixed_column();
            let s = meta.selector();
            meta.create_gate("read", |meta| {
                let s = meta.query_selector(s);
                let a = meta.query_advice(a, Rotation(ROTATION));
                let f = meta.query_fixed(f);
                vec![s * (a - f)]
            });
            (a, s)
        }

        fn synthesize(
            &self,
            (a, s): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "reader",
                |mut region| {
                    s.enable(&mut region, 0)?;
                    region.assign_advice(|| "a", a, 0, || Value::known(Fp::ONE))?;
                    Ok(())
                },
            )
        }
    }

    /// A circuit whose gate reads the advice cell after the only one its region
    /// assigns, in a term that a fixed cell of the region scales by `guard`.
    struct GuardedRead {
        /// The value the region assigns to the guard, if it assigns one.
        guard: Option<u64>,
    }

    impl Circuit<Fp> for GuardedRead {
        type Config = (Column<Advice>, Column<Fixed>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self { guard: self.guard }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let f = meta.fixed_column();
            let s = meta.selector();
            meta.create_gate("guarded", |meta| {
                let s = meta.query_selector(s);
                let cur = meta.query_advice(a, Rotation::cur());
                let next = meta.query_advice(a, Rotation::next());
                let f = meta.query_fixed(f);
                vec![s * (cur + f * next)]
            });
            (a, f, s)
        }

        fn synthesize(
            &self,
            (a, f, s): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "reader",
                |mut region| {
                    s.enable(&mut region, 0)?;
                    region.assign_advice(|| "a", a, 0, || Value::known(Fp::ZERO))?;
                    if let Some(guard) = self.guard {
                        region.assign_fixed(|| "f", f, 0, || Value::known(Fp::from(guard)))?;
                    }
                    Ok(())
                },
            )
        }
    }

    /// A circuit whose lookup argument reads two advice cells, and whose region
    /// assigns the first and assigns the second when `assigns_second`.
    struct LookupReads {
        assigns_second: bool,
    }

    impl Circuit<Fp> for LookupReads {
        type Config = (Column<Advice>, Column<Advice>, Selector, TableColumn);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                assigns_second: self.assigns_second,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let b = meta.advice_column();
            let s = meta.complex_selector();
            let t = meta.lookup_table_column();
            meta.lookup(|meta| {
                let s = meta.query_selector(s);
                let a = meta.query_advice(a, Rotation::cur());
                let b = meta.query_advice(b, Rotation::cur());
                vec![(s * (a + b), t)]
            });
            (a, b, s, t)
        }

        fn synthesize(
            &self,
            (a, b, s, t): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_table(
                || "table",
                |mut table| table.assign_cell(|| "t", t, 0, || Value::known(Fp::ZERO)),
            )?;
            layouter.assign_region(
                || "reader",
                |mut region| {
                    s.enable(&mut region, 0)?;
                    region.assign_advice(|| "a", a, 0, || Value::known(Fp::ZERO))?;
                    if self.assigns_second {
                        region.assign_advice(|| "b", b, 0, || Value::known(Fp::ZERO))?;
                    }
                    Ok(())
                },
            )
        }
    }

    /// A circuit that declares which of its cells hold protocol-level values.
    struct Declares;

    impl Circuit<Fp> for Declares {
        type Config = (Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let i = meta.instance_column();
            meta.enable_equality(a);
            meta.enable_equality(i);
            (a, i)
        }

        fn synthesize(
            &self,
            (a, i): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cells = layouter.assign_region(
                || "load",
                |mut region| {
                    ["secret", "point x", "point y", "scratch", "digest"]
                        .into_iter()
                        .enumerate()
                        .map(|(offset, name)| {
                            region
                                .assign_advice(|| name, a, offset, || Value::known(Fp::ONE))
                                .map(|assigned| assigned.cell())
                        })
                        .collect::<Result<Vec<_>, _>>()
                },
            )?;
            layouter.constrain_instance(cells[0], i, 2)?;

            layouter.declare_value(|| "secret", || cells[..1].iter().copied())?;
            // A namespace does not hide a declaration.
            layouter.namespace(|| "inner").declare_value(
                || Typed {
                    name: "point",
                    ty: "Point",
                },
                || cells[1..3].iter().copied(),
            )?;
            layouter.declare_intermediate(|| "digest", || cells[4..].iter().copied())?;
            layouter.declare_instance(|| "commitment", i, 2)
        }
    }

    #[test]
    fn records_declared_values() {
        let transcription = transcribe(&Declares).expect("synthesis succeeds");

        assert_eq!(transcription.layout.values.len(), 2);
        assert_eq!(transcription.layout.values[0].name, "secret");
        assert_eq!(transcription.layout.values[1].name, "point");
        assert_eq!(
            transcription.layout.values[1].value_type.as_deref(),
            Some("Point")
        );
        assert_eq!(transcription.layout.values[1].cells.len(), 2);
        assert_eq!(transcription.layout.intermediate_values.len(), 1);
        assert_eq!(transcription.layout.intermediate_values[0].name, "digest");
        assert_eq!(
            transcription.layout.instance_values,
            [RecordedInstanceValue {
                name: "commitment".to_owned(),
                value_type: None,
                instance_column: 0,
                row: 2,
            }]
        );
    }

    #[test]
    fn renders_declared_values_as_an_interface() {
        let lean = transcribe(&Declares)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // The undeclared `scratch` cell is not part of the interface.
        assert!(lean.contains(
            "structure sample.Witness (F : Type) where\n  \
             «secret» : F\n  \
             /-- Type: Point. -/\n  \
             «point» : F × F\n"
        ));
        assert!(lean.contains(
            "def sample.witness (c : sample.Cells F) : sample.Witness F where\n  \
             «secret» := Cell.«load».«secret» c.«load»\n  \
             «point» := (Cell.«load».«point x» c.«load», Cell.«load».«point y» c.«load»)\n"
        ));
        assert!(lean.contains(
            "structure sample.Intermediate (F : Type) where\n  \
             «digest» : F\n\n\
             /-- The declared values, read from the cells of each region. -/\n\
             def sample.intermediate (c : sample.Cells F) : sample.Intermediate F where\n  \
             «digest» := Cell.«load».«digest» c.«load»\n"
        ));
        assert!(lean.contains(
            "structure sample.PublicInputs (F : Type) where\n  \
             «commitment» : F\n"
        ));
        assert!(lean.contains(
            "def sample.publicInputs (instances : Nat → Nat → F) : sample.PublicInputs F where\n  \
             «commitment» := instances 0 2\n"
        ));
    }

    /// A circuit that declares a value, or an intermediate value, held by `cells`
    /// of its cells.
    struct DeclaresCells {
        cells: usize,
        intermediate: bool,
    }

    impl Circuit<Fp> for DeclaresCells {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                cells: self.cells,
                intermediate: self.intermediate,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.advice_column()
        }

        fn synthesize(
            &self,
            a: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cells = layouter.assign_region(
                || "load",
                |mut region| {
                    (0..self.cells)
                        .map(|offset| {
                            region
                                .assign_advice(|| "v", a, offset, || Value::known(Fp::ONE))
                                .map(|assigned| assigned.cell())
                        })
                        .collect::<Result<Vec<_>, _>>()
                },
            )?;
            if self.intermediate {
                layouter.declare_intermediate(|| "value", || cells.iter().copied())
            } else {
                layouter.declare_value(|| "value", || cells.iter().copied())
            }
        }
    }

    #[test]
    fn a_value_held_by_no_cell_is_rejected() {
        for intermediate in [false, true] {
            let render = |cells| {
                transcribe(&DeclaresCells {
                    cells,
                    intermediate,
                })
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample")
            };

            assert!(render(1).is_ok());
            assert_eq!(
                render(0),
                Err(RenderError::ValueWithoutCells {
                    name: "value".to_owned(),
                })
            );
        }
    }

    #[test]
    fn renders_the_cells_that_a_binary_circuit_binds_as_structures() {
        let mut transcription = transcribe(&Declares).expect("synthesis succeeds");
        assert!(!transcription
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders")
            .contains("BinaryBound"));

        let point = transcription.layout.values[1].cells.clone();
        let secret = transcription.layout.values[0].cells.clone();
        transcription.binary_bound = Some(BinaryBound {
            structures: vec![
                BoundStructure {
                    name: "hash".to_owned(),
                    fields: vec![("preimage".to_owned(), BoundField::Cells(2))],
                },
                BoundStructure {
                    name: "circuit".to_owned(),
                    fields: vec![
                        ("hash".to_owned(), BoundField::Structure(0)),
                        ("root".to_owned(), BoundField::Cells(1)),
                    ],
                },
            ],
            cells: vec![
                BoundValue::Structure(vec![BoundValue::Cells(point)]),
                BoundValue::Cells(secret.clone()),
            ],
        });
        let lean = transcription
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");
        assert!(
            lean.contains(
                "/-- The cells that `hash` of the binary circuit binds. -/\n\
                 structure sample.BinaryBound.«hash» (F : Type) where\n  \
                 «preimage» : Vector F 2\n\n\
                 /-- The cells that `circuit` of the binary circuit binds. -/\n\
                 structure sample.BinaryBound.«circuit» (F : Type) where\n  \
                 «hash» : sample.BinaryBound.«hash» F\n  \
                 «root» : F\n\n\
                 /-- The cells that the binary circuit binds, read from the cells of each \
                 region. -/\n\
                 def sample.binaryBound (c : sample.Cells F) :\n    \
                 sample.BinaryBound.«circuit» F where\n  \
                 «hash» := {\n    \
                 «preimage» := #v[\n      \
                 Cell.«load».«point x» c.«load»,\n      \
                 Cell.«load».«point y» c.«load»\n    \
                 ]\n  \
                 }\n  \
                 «root» := Cell.«load».«secret» c.«load»\n"
            ),
            "{lean}"
        );

        // A value that does not have the fields of its structure.
        transcription.binary_bound.as_mut().unwrap().cells[1] = BoundValue::Cells(vec![]);
        assert_eq!(
            transcription.to_lean("Zcash.Transcription", "sample"),
            Err(RenderError::BinaryBound)
        );
    }

    #[test]
    fn a_circuit_that_declares_nothing_has_no_interface() {
        let lean = render_test_circuit();
        assert!(!lean.contains("Witness"));
        assert!(!lean.contains("Intermediate"));
        assert!(!lean.contains("PublicInputs"));
        assert!(!lean.contains("BinaryBound"));
    }

    /// Writes the module rendered for the declaring circuit to
    /// `LEAN_INTERFACE_OUT`, so that it can be elaborated with `lean`.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_interface() {
        let path = std::env::var_os("LEAN_INTERFACE_OUT")
            .expect("set LEAN_INTERFACE_OUT to the destination file");
        let lean = transcribe(&Declares)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");
        std::fs::write(path, lean).expect("the destination is writable");
    }

    fn render_test_circuit() -> String {
        transcribe_test_circuit()
            .to_lean("Zcash.Transcription", "sample")
            .expect("the test circuit renders")
    }

    #[test]
    fn renders_constraints_as_lean_definitions() {
        let lean = render_test_circuit();

        // `s * (a * f - 1)`, named, and `s * a`, unnamed, without the selector `s`.
        assert!(lean.contains(
            "/-- Gate 0: mul. Applies where a region enables selector 0. -/\n\
             structure Gate.«mul» (r : Region F) (offset : Int) : Prop where\n  \
             «product» :\n    \
             ((r.advice 0 offset * r.fixed 0 offset) - 1) = 0\n  \
             «constraint» :\n    \
             r.advice 0 offset = 0\n"
        ));

        // Where its selector is enabled, the advice cell is looked up in the one row
        // of the table, whose column is the second fixed column. Where it is not,
        // zero is.
        assert!(lean.contains(
            "/-- Table 0: lookup. Namespaces: gadget [test-component]. One row per line, over fixed column 1. -/\n\
             def Table.«lookup» : List (F) := [\n  0\n]\n"
        ));
        assert!(lean.contains(
            "def Lookup.lookup0 (r : Region F) (offset : Int) (sel : Nat → F) : Prop :=\n  \
             ∃ fixed1 : F, All [\n    \
             fixed1 ∈ Table.«lookup»,\n    \
             (sel 1 * r.advice 0 offset) = fixed1\n  ]\n"
        ));
        assert!(lean.contains(
            "def Lookup.lookup0.disabled : Prop :=\n  \
             ∃ fixed1 : F, All [\n    \
             fixed1 ∈ Table.«lookup»,\n    \
             0 = fixed1\n  ]\n"
        ));
    }

    #[test]
    fn renders_region_shapes_as_lean_definitions() {
        let lean = render_test_circuit();

        // Each assigned cell reads its column at its offset within the region, and
        // is defined in a namespace of its own for the shape.
        assert!(lean.contains(
            "namespace Cell.«outer»\n\
             /-- Advice column 0, offset 1 (type Fp). -/\n\
             def «x» (r : Region F) : F := r.advice 0 1\n\
             /-- Fixed column 0, offset 1 (type Fp). -/\n\
             def «k» (r : Region F) : F := r.fixed 0 1\n\
             end Cell.«outer»\n"
        ));

        // The shape fixes `k` and pins `x`, each in a field named after the cell,
        // and applies the gate and the lookup at the offset where it enables the
        // selector of each.
        assert!(lean.contains(
            "structure Shape.«outer» (r : Region F) : Prop where\n  \
             -- Cells the region fixes or holds equal.\n  \
             «k» : Cell.«outer».«k» r = 3\n  \
             «x» : Cell.«outer».«x» r = 7\n  \
             -- Gates and lookup arguments, by offset.\n  \
             «mul @ 1» : Gate.«mul» r 1\n  \
             «lookup0 @ 1» : Lookup.lookup0 r 1 (enabled [0, 1])\n"
        ));

        // An equality that crosses regions is not part of either shape, and a
        // region that enables no selector applies nothing.
        assert!(lean.contains("structure Shape.«second» (r : Region F) : Prop\n\n"));
    }

    #[test]
    fn regions_that_render_identically_share_a_shape() {
        let lean = render_test_circuit();

        assert!(lean.contains("/-! Shape.«nested»: used by 2 region(s): 2, 3. -/\n"));
        assert_eq!(lean.matches("structure Shape.«nested» (r").count(), 1);
        assert_eq!(lean.matches("namespace Cell.«nested»\n").count(), 1);
    }

    #[test]
    fn renders_the_circuit_over_the_cells_of_each_region() {
        let lean = render_test_circuit();

        // The namespace `gadget` holds one region, so that region is the field
        // `gadget`. `y` is stated equal to `x`, the cell of another region that
        // the circuit constrained it to, at the root, which is the lowest node
        // that holds both regions.
        assert!(lean.contains(
            "/-- The cells of every region of the circuit. -/\n\
             structure sample.Cells (F : Type) where\n  \
             «outer» : Region F\n  \
             «second» : Region F\n  \
             «gadget» : Region F\n  \
             «nested» : Region F\n\n\
             /-- The circuit, over the cells of each region and the instance cells by column\n\
             and row. -/\n\
             structure sample (c : sample.Cells F) (instances : Nat → Nat → F) : Prop where\n  \
             -- Regions.\n  \
             «outer» : Shape.«outer» c.«outer»\n  \
             «second» : Shape.«second» c.«second»\n  \
             «gadget» : Shape.«nested» c.«gadget»\n  \
             «nested» : Shape.«nested» c.«nested»\n  \
             -- Equalities that leave a region.\n  \
             «second / y» : Cell.«second».«y» c.«second» = Cell.«outer».«x» c.«outer»\n  \
             -- Lookup arguments where none of their selectors is enabled.\n  \
             «lookup0 disabled» : Lookup.lookup0.disabled (F := F)\n\n\
             end\n\n\
             end Layout\n"
        ));
    }

    #[test]
    fn an_unassigned_fixed_cell_that_a_gate_reads_is_zero() {
        let lean = transcribe(&Reads::<0>)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        assert!(lean.contains(
            "structure Shape.«reader» (r : Region F) : Prop where\n  \
             -- Cells the region fixes or holds equal.\n  \
             «fixed 0 @ 0» : r.fixed 0 0 = 0\n  \
             -- Gates and lookup arguments, by offset.\n  \
             «read @ 0» : Gate.«read» r 0\n"
        ));
    }

    #[test]
    fn an_equality_is_stated_once_however_often_it_is_declared() {
        let lean = transcribe(&Copies)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // Within a region, the reversed and the self equality add nothing: the
        // cell assigned second is stated equal to the one assigned first.
        assert!(lean.contains(
            "structure Shape.«pair» (r : Region F) : Prop where\n  \
             -- Cells the region fixes or holds equal.\n  \
             «q» : Cell.«pair».«q» r = Cell.«pair».«p» r\n\n"
        ));

        // Six regions share the shape. Each of the second and third states the
        // first equality it declared with an earlier region, and nothing for the
        // ones that the shapes and that equality already imply. A cell that the
        // circuit constrains to an instance cell is stated equal to it, once.
        assert!(lean.contains(
            "  «pair #5» : Shape.«pair» c.«pair #5»\n  \
             -- Equalities that leave a region.\n  \
             «pair #1 / p» : Cell.«pair».«p» c.«pair #1» = Cell.«pair».«p» c.«pair #0»\n  \
             «pair #2 / p» : Cell.«pair».«p» c.«pair #2» = Cell.«pair».«p» c.«pair #1»\n  \
             «pair #3 / p» : Cell.«pair».«p» c.«pair #3» = instances 0 0\n  \
             «pair #4 / p» : Cell.«pair».«p» c.«pair #4» = instances 0 0\n  \
             «pair #5 / p» : Cell.«pair».«p» c.«pair #5» = instances 0 1\n\n\
             end\n"
        ));
    }

    /// A circuit that configures one chip twice, each with its own selector, and
    /// uses each once inside a namespace of two regions. The second configuration
    /// is on the column of the first if `SAME_COLUMN` is set.
    struct Twins<const SAME_COLUMN: bool>;

    impl<const SAME_COLUMN: bool> Circuit<Fp> for Twins<SAME_COLUMN> {
        type Config = [(Column<Advice>, Selector); 2];
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let first = meta.advice_column();
            let second = meta.advice_column();
            [first, if SAME_COLUMN { first } else { second }].map(|column| {
                let s = meta.selector();
                meta.create_gate("double", |meta| {
                    let s = meta.query_selector(s);
                    let x = meta.query_advice(column, Rotation::cur());
                    let y = meta.query_advice(column, Rotation::next());
                    vec![("double", s * (y - x.clone() - x))]
                });
                (column, s)
            })
        }

        fn synthesize(
            &self,
            chips: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            for (column, selector) in chips {
                let mut call = layouter.namespace(|| "call");
                for name in ["use", "again"] {
                    call.assign_region(
                        || name,
                        |mut region| {
                            selector.enable(&mut region, 0)?;
                            region.assign_advice(|| "x", column, 0, || Value::known(Fp::ONE))?;
                            region
                                .assign_advice(|| "y", column, 1, || Value::known(Fp::from(2)))
                                .map(|_| ())
                        },
                    )?;
                }
            }
            Ok(())
        }
    }

    /// A circuit that enters a namespace of one name twice, beside a region of that
    /// name, and whose cells are named as the variables a rendering binds.
    struct Levels;

    impl Circuit<Fp> for Levels {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            meta.enable_equality(a);
            a
        }

        fn synthesize(
            &self,
            a: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let mut steps = vec![];
            for _ in 0..2 {
                let step = layouter.namespace(|| "level").assign_region(
                    || "step",
                    |mut region| {
                        let r = region
                            .assign_advice(|| "r", a, 0, || Value::known(Fp::ONE))?
                            .cell();
                        let c = region
                            .assign_advice(|| "c", a, 1, || Value::known(Fp::ONE))?
                            .cell();
                        region.constrain_equal(c, r)?;
                        for previous in &steps {
                            region.constrain_equal(*previous, c)?;
                        }
                        Ok(r)
                    },
                )?;
                steps.push(step);
            }
            layouter.assign_region(
                || "level",
                |mut region| {
                    let last =
                        region.assign_advice(|| "instances", a, 0, || Value::known(Fp::ONE))?;
                    region.constrain_equal(last.cell(), steps[1])
                },
            )
        }
    }

    #[test]
    fn a_chip_configured_twice_has_one_gate_and_one_shape() {
        let lean = transcribe(&Twins::<true>)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // The two gates have one name and state the same of the same column, so
        // they are one definition, whichever selector enables each.
        assert_eq!(lean.matches("\nstructure Gate.").count(), 1);
        assert!(lean.contains(
            "/-- Gates 0, 1: double. Applies where a region enables selector 0 or 1. -/\n\
             structure Gate.«double» (r : Region F) (offset : Int) : Prop where\n  \
             «double» :\n    \
             ((r.advice 0 (offset + 1) - r.advice 0 offset) - r.advice 0 offset) = 0\n"
        ));

        // A region that enables either selector applies that definition, so the
        // regions of the two chips share their shapes, and the calls around them
        // then share one definition too.
        assert_eq!(lean.matches("\nstructure Shape.").count(), 2);
        assert!(lean.contains("/-! Shape.«use»: used by 2 region(s): 0, 2. -/\n"));
        assert!(lean.contains("/-! Shape.«again»: used by 2 region(s): 1, 3. -/\n"));
        assert!(lean.contains("  «double @ 0» : Gate.«double» r 0\n"));
        assert!(
            lean.contains("/-! Namespace.«call»: used by 2 namespace(s), first at «call #0». -/\n")
        );
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             «call #0» : Namespace.«call».Cells F\n  \
             «call #1» : Namespace.«call».Cells F\n\n"
        ));
    }

    #[test]
    fn a_chip_configured_on_other_columns_has_a_variant_of_each_gate() {
        let lean = transcribe(&Twins::<false>)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // The second gate reads another column, so it states something else and
        // is a variant, and the shapes and the calls that apply it are too.
        assert!(lean.contains(
            "/-- Gate 0: double. Applies where a region enables selector 0. -/\n\
             structure Gate.«double» (r : Region F) (offset : Int) : Prop where\n"
        ));
        assert!(lean.contains(
            "/-- Gate 1: double. Applies where a region enables selector 1. -/\n\
             structure Gate.«double #1» (r : Region F) (offset : Int) : Prop where\n  \
             «double» :\n    \
             ((r.advice 1 (offset + 1) - r.advice 1 offset) - r.advice 1 offset) = 0\n"
        ));
        assert!(lean.contains("/-! Shape.«use»: used by 1 region(s): 0. -/\n"));
        assert!(lean.contains("/-! Shape.«use #1»: used by 1 region(s): 2. -/\n"));
        assert!(lean.contains("  «double @ 0» : Gate.«double» r 0\n"));
        assert!(lean.contains("  «double #1 @ 0» : Gate.«double #1» r 0\n"));
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             «call #0» : Namespace.«call».Cells F\n  \
             «call #1» : Namespace.«call #1».Cells F\n\n"
        ));
    }

    fn render_levels() -> String {
        transcribe(&Levels)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders")
    }

    #[test]
    fn records_each_entry_of_a_namespace() {
        let transcription = transcribe(&Levels).expect("synthesis succeeds");
        let entries = transcription
            .layout
            .regions
            .iter()
            .map(|region| {
                region
                    .namespaces
                    .iter()
                    .map(|namespace| (namespace.name.as_str(), namespace.entry))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(entries, [vec![("level", 0)], vec![("level", 1)], vec![]]);
    }

    #[test]
    fn children_of_one_name_are_numbered_among_their_siblings() {
        let lean = render_levels();

        // Each namespace named `level` holds one region, which takes its place,
        // and the three children of that name are numbered among themselves.
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             «level #0» : Region F\n  \
             «level #1» : Region F\n  \
             «level #2» : Region F\n"
        ));
    }

    #[test]
    fn a_cell_states_the_earlier_cell_it_was_tied_to_under_its_own_path() {
        let lean = render_levels();

        // Within a region, `c` is stated equal to `r`, which was assigned first.
        // The circuit also tied the `c` of the second region to the `r` of the
        // first, and the last region's cell to the `r` of the second. Each field
        // is for the later cell, named by its path from the node that holds both
        // cells, and states the equality as it was declared.
        assert!(lean.contains(
            "structure sample (c' : sample.Cells F) (instances' : Nat → Nat → F) : Prop where\n  \
             -- Regions.\n  \
             «level #0» : Shape.«step» c'.«level #0»\n  \
             «level #1» : Shape.«step» c'.«level #1»\n  \
             «level #2» : Shape.«level» c'.«level #2»\n  \
             -- Equalities that leave a region.\n  \
             «level #1 / c» : Cell.«step».«c» c'.«level #1» = Cell.«step».«r» c'.«level #0»\n  \
             «level #2 / instances» : Cell.«level».«instances» c'.«level #2» = Cell.«step».«r» c'.«level #1»\n"
        ));
    }

    /// A circuit whose first region, in a namespace, ties a cell to two earlier
    /// ones, and which constrains that cell to an instance cell. The namespace
    /// holds a second region if `pad` is set.
    struct Ties {
        pad: bool,
    }

    impl Circuit<Fp> for Ties {
        type Config = (Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Ties { pad: self.pad }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let i = meta.instance_column();
            meta.enable_equality(a);
            meta.enable_equality(i);
            (a, i)
        }

        fn synthesize(
            &self,
            (column, instance): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let mut inner = layouter.namespace(|| "inner");
            let y = inner.assign_region(
                || "load",
                |mut region| {
                    let mut assign = |name: &'static str, offset| {
                        region
                            .assign_advice(|| name, column, offset, || Value::known(Fp::ONE))
                            .map(|assigned| assigned.cell())
                    };
                    let (a, b, y) = (assign("a", 0)?, assign("b", 1)?, assign("y", 2)?);
                    region.constrain_equal(y, a)?;
                    region.constrain_equal(b, y)?;
                    region.constrain_equal(a, b)?;
                    Ok(y)
                },
            )?;
            if self.pad {
                inner.assign_region(
                    || "pad",
                    |mut region| {
                        region
                            .assign_advice(|| "p", column, 0, || Value::known(Fp::ONE))
                            .map(|_| ())
                    },
                )?;
            }
            drop(inner);
            layouter.constrain_instance(y, instance, 3)
        }
    }

    #[test]
    fn a_cell_tied_to_two_earlier_values_has_a_field_for_each() {
        let lean = transcribe(&Ties { pad: true })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // The third equality joins nothing that the first two did not.
        assert!(lean.contains(
            "structure Shape.«load» (r : Region F) : Prop where\n  \
             -- Cells the region fixes or holds equal.\n  \
             «y» : Cell.«load».«y» r = Cell.«load».«a» r\n  \
             «y (2)» : Cell.«load».«y» r = Cell.«load».«b» r\n\n"
        ));
    }

    #[test]
    fn a_namespace_takes_the_instance_cells_only_if_it_reads_them() {
        let lean = transcribe(&Ties { pad: true })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // A cell tied to an instance cell states so in the namespace its region
        // is directly in, which then takes the instance cells.
        assert!(lean.contains(
            "structure Namespace.«inner».Constraints (c : Namespace.«inner».Cells F) (instances : Nat → Nat → F) : Prop where\n  \
             -- Regions.\n  \
             «load» : Shape.«load» c.«load»\n  \
             «pad» : Shape.«pad» c.«pad»\n  \
             -- Equalities that leave a region.\n  \
             «load / y» : Cell.«load».«y» c.«load» = instances 0 3\n\n"
        ));
        assert!(lean.contains("  «inner» : Namespace.«inner».Constraints c.«inner» instances\n"));

        // One that does not is a `Prop` over its own cells alone.
        assert!(render_calls(&[]).contains(
            "structure Namespace.«pair».Constraints (c : Namespace.«pair».Cells F) : Prop where\n"
        ));
    }

    #[test]
    fn an_equality_of_a_collapsed_namespace_is_stated_by_the_namespace_above_it() {
        let lean = transcribe(&Ties { pad: false })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        // The namespace holds one region, so the region takes its place and its
        // name. The cell's tie to an instance cell is then the root's, named by
        // the path from there.
        assert!(!lean.contains("Namespace."));
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             «inner» : Region F\n\n"
        ));
        assert!(lean.contains(
            "structure sample (c : sample.Cells F) (instances : Nat → Nat → F) : Prop where\n  \
             -- Regions.\n  \
             «inner» : Shape.«load» c.«inner»\n  \
             -- Equalities that leave a region.\n  \
             «inner / y» : Cell.«load».«y» c.«inner» = instances 0 3\n\n"
        ));
    }

    /// A circuit of namespaces that each hold one child: one around a region, a
    /// chain of two around a region, and chains that end at a namespace of two
    /// regions, one of them through a namespace that identifies a component.
    struct Chains;

    impl Chains {
        fn load(
            layouter: &mut impl Layouter<Fp>,
            column: Column<Advice>,
            name: &'static str,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || name,
                |mut region| {
                    region
                        .assign_advice(|| "x", column, 0, || Value::known(Fp::ONE))
                        .map(|_| ())
                },
            )
        }
    }

    impl Circuit<Fp> for Chains {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.advice_column()
        }

        fn synthesize(
            &self,
            column: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            Self::load(&mut layouter.namespace(|| "wrapper"), column, "leaf")?;
            for _ in 0..2 {
                let mut caller = layouter.namespace(|| "caller");
                let mut gadget = caller.namespace(|| Named {
                    name: "gadget",
                    component: Some(ComponentId::new("unit")),
                });
                Self::load(&mut gadget, column, "leaf")?;
            }
            for component in [Some("unit"), None] {
                let mut caller = layouter.namespace(|| "use");
                let mut gadget = caller.namespace(|| Named {
                    name: "gadget",
                    component: component.map(ComponentId::new),
                });
                let mut body = gadget.namespace(|| "body");
                Self::load(&mut body, column, "first")?;
                Self::load(&mut body, column, "second")?;
            }
            Ok(())
        }
    }

    /// A circuit of `steps` regions, each followed by a namespace of two regions,
    /// and two more regions after them if `closed` is set.
    struct Alternates {
        steps: usize,
        closed: bool,
    }

    impl Circuit<Fp> for Alternates {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Alternates {
                steps: self.steps,
                closed: self.closed,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.advice_column()
        }

        fn synthesize(
            &self,
            column: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            for _ in 0..self.steps {
                Chains::load(&mut layouter, column, "turn")?;
                let mut step = layouter.namespace(|| "step");
                Chains::load(&mut step, column, "first")?;
                Chains::load(&mut step, column, "second")?;
            }
            if self.closed {
                Chains::load(&mut layouter, column, "turn")?;
                Chains::load(&mut layouter, column, "end")?;
            }
            Ok(())
        }
    }

    #[test]
    fn children_that_alternate_one_at_a_time_are_not_titled() {
        let render = |steps, closed| {
            transcribe(&Alternates { steps, closed })
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample")
                .expect("the circuit renders")
        };

        // Regions and namespaces alternate through all the children, so a title
        // would precede each field, and none is given.
        let lean = render(2, false);
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             «turn #0» : Region F\n  \
             «step #0» : Namespace.«step».Cells F\n  \
             «turn #1» : Region F\n  \
             «step #1» : Namespace.«step».Cells F\n\n"
        ));
        assert!(lean.contains(
            "structure sample (c : sample.Cells F) (instances : Nat → Nat → F) : Prop where\n  \
             «turn #0» : Shape.«turn» c.«turn #0»\n  \
             «step #0» : Namespace.«step».Constraints c.«step #0»\n  \
             «turn #1» : Shape.«turn» c.«turn #1»\n  \
             «step #1» : Namespace.«step».Constraints c.«step #1»\n\n"
        ));

        // One region and one namespace do not alternate, and each is titled.
        let lean = render(1, false);
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             -- Regions.\n  \
             «turn» : Region F\n  \
             -- Child namespaces.\n  \
             «step» : Namespace.«step».Cells F\n\n"
        ));

        // Two regions together at the end are a run, so each run is titled.
        let lean = render(2, true);
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             -- Regions.\n  \
             «turn #0» : Region F\n  \
             -- Child namespaces.\n  \
             «step #0» : Namespace.«step».Cells F\n  \
             -- Regions.\n  \
             «turn #1» : Region F\n  \
             -- Child namespaces.\n  \
             «step #1» : Namespace.«step».Cells F\n  \
             -- Regions.\n  \
             «turn #2» : Region F\n  \
             «end» : Region F\n\n"
        ));
    }

    fn render_chains() -> String {
        transcribe(&Chains)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders")
    }

    #[test]
    fn a_namespace_of_one_child_is_collapsed_into_the_child() {
        let lean = render_chains();

        // A namespace around one region is a field of the region itself, under
        // the name of the namespace, and so is a chain of two, under the name of
        // the outer one. The fields are numbered among their siblings after
        // that. A chain that ends at a namespace of two regions is a field of
        // that namespace's definition, which is named after the component that
        // a namespace of the chain identified, or else after its own name.
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             -- Regions.\n  \
             «wrapper» : Region F\n  \
             «caller #0» : Region F\n  \
             «caller #1» : Region F\n  \
             -- Child namespaces.\n  \
             «use #0» : Component.«unit».Cells F\n  \
             «use #1» : Namespace.«body».Cells F\n\n"
        ));
        assert!(lean.contains(
            "structure sample (c : sample.Cells F) (instances : Nat → Nat → F) : Prop where\n  \
             -- Regions.\n  \
             «wrapper» : Shape.«leaf» c.«wrapper»\n  \
             «caller #0» : Shape.«leaf» c.«caller #0»\n  \
             «caller #1» : Shape.«leaf» c.«caller #1»\n  \
             -- Child namespaces.\n  \
             «use #0» : Component.«unit».Constraints c.«use #0»\n  \
             «use #1» : Namespace.«body».Constraints c.«use #1»\n\n"
        ));

        // Only the two namespaces of two regions have definitions.
        assert_eq!(lean.matches("\nstructure Component.").count(), 2);
        assert_eq!(lean.matches("\nstructure Namespace.").count(), 2);
        assert!(lean.contains(
            "/-! Component.«unit»: used by 1 namespace(s), first at «use #0». -/\n\n\
             structure Component.«unit».Cells (F : Type) where\n  \
             «first» : Region F\n  \
             «second» : Region F\n\n"
        ));
    }

    /// How one call of the sub-circuit of [`Calls`] relates its two cells.
    #[derive(Clone, Copy, PartialEq)]
    enum Call {
        /// The call constrains its second cell equal to its first.
        Tied,
        /// The call constrains nothing.
        Loose,
        /// The call constrains both of its cells equal to a cell outside it, and
        /// then its second cell equal to its first.
        TiedOutside,
    }

    /// A circuit that calls one sub-circuit, of two regions in a namespace, once
    /// for each of `calls`, and then twice more inside one namespace.
    struct Calls {
        calls: Vec<Call>,
    }

    impl Calls {
        fn call(
            layouter: &mut impl Layouter<Fp>,
            column: Column<Advice>,
            outside: Cell,
            call: Call,
        ) -> Result<(), Error> {
            let mut layouter = layouter.namespace(|| "call");
            let x = layouter.assign_region(
                || "in",
                |mut region| {
                    let x = region
                        .assign_advice(|| "x", column, 0, || Value::known(Fp::ONE))?
                        .cell();
                    if call == Call::TiedOutside {
                        region.constrain_equal(x, outside)?;
                    }
                    Ok(x)
                },
            )?;
            layouter.assign_region(
                || "out",
                |mut region| {
                    let y = region
                        .assign_advice(|| "y", column, 0, || Value::known(Fp::ONE))?
                        .cell();
                    if call == Call::TiedOutside {
                        region.constrain_equal(y, outside)?;
                    }
                    if call != Call::Loose {
                        region.constrain_equal(y, x)?;
                    }
                    Ok(())
                },
            )
        }
    }

    impl Circuit<Fp> for Calls {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Calls {
                calls: self.calls.clone(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            meta.enable_equality(a);
            a
        }

        fn synthesize(
            &self,
            column: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let outside = layouter.assign_region(
                || "outer",
                |mut region| {
                    region
                        .assign_advice(|| "e", column, 0, || Value::known(Fp::ONE))
                        .map(|assigned| assigned.cell())
                },
            )?;
            for call in &self.calls {
                Self::call(&mut layouter, column, outside, *call)?;
            }
            let mut pair = layouter.namespace(|| "pair");
            Self::call(&mut pair, column, outside, Call::Tied)?;
            Self::call(&mut pair, column, outside, Call::Tied)
        }
    }

    fn render_calls(calls: &[Call]) -> String {
        transcribe(&Calls {
            calls: calls.to_vec(),
        })
        .expect("synthesis succeeds")
        .to_lean("Zcash.Transcription", "sample")
        .expect("the circuit renders")
    }

    #[test]
    fn calls_of_one_sub_circuit_share_one_definition() {
        let lean = render_calls(&[Call::Tied, Call::Tied]);

        // Every call states the same of the same cells, so there is one
        // definition, named after the annotation of the namespace. Its equality
        // is between two of its own regions, and is written from its own cells.
        assert!(lean.contains(
            "/-! Namespace.«call»: used by 4 namespace(s), first at «call #0». -/\n\n\
             structure Namespace.«call».Cells (F : Type) where\n  \
             «in» : Region F\n  \
             «out» : Region F\n\n\
             structure Namespace.«call».Constraints (c : Namespace.«call».Cells F) : Prop where\n  \
             -- Regions.\n  \
             «in» : Shape.«in» c.«in»\n  \
             «out» : Shape.«out» c.«out»\n  \
             -- Equalities that leave a region.\n  \
             «out / y» : Cell.«out».«y» c.«out» = Cell.«in».«x» c.«in»\n\n\
             /-! Namespace.«pair»: used by 1 namespace(s), first at «pair». -/\n\n\
             structure Namespace.«pair».Cells (F : Type) where\n  \
             «call #0» : Namespace.«call».Cells F\n  \
             «call #1» : Namespace.«call».Cells F\n\n\
             structure Namespace.«pair».Constraints (c : Namespace.«pair».Cells F) : Prop where\n  \
             «call #0» : Namespace.«call».Constraints c.«call #0»\n  \
             «call #1» : Namespace.«call».Constraints c.«call #1»\n\n\
             /-- The cells of every region of the circuit. -/\n\
             structure sample.Cells (F : Type) where\n  \
             -- Regions.\n  \
             «outer» : Region F\n  \
             -- Child namespaces.\n  \
             «call #0» : Namespace.«call».Cells F\n  \
             «call #1» : Namespace.«call».Cells F\n  \
             «pair» : Namespace.«pair».Cells F\n"
        ));
        assert_eq!(lean.matches("structure Namespace.«call").count(), 2);
    }

    #[test]
    fn calls_that_differ_in_one_equality_do_not_share_a_definition() {
        let lean = render_calls(&[Call::Tied, Call::Loose]);

        // The second call lacks the equality of the first, so it is a variant of
        // its own. The first definition of a family has the bare name and each
        // later one is numbered among them. The calls inside `pair` share the
        // definition of the first.
        assert!(
            lean.contains("/-! Namespace.«call»: used by 3 namespace(s), first at «call #0». -/\n")
        );
        assert!(lean.contains(
            "/-! Namespace.«call #1»: used by 1 namespace(s), first at «call #1». -/\n\n\
             structure Namespace.«call #1».Cells (F : Type) where\n  \
             «in» : Region F\n  \
             «out» : Region F\n\n\
             structure Namespace.«call #1».Constraints (c : Namespace.«call #1».Cells F) : Prop where\n  \
             «in» : Shape.«in» c.«in»\n  \
             «out» : Shape.«out» c.«out»\n\n"
        ));
        assert!(lean.contains(
            "  «call #0» : Namespace.«call».Constraints c.«call #0»\n  \
             «call #1» : Namespace.«call #1».Constraints c.«call #1»\n  \
             «pair» : Namespace.«pair».Constraints c.«pair»\n"
        ));
        assert!(lean.contains("  «call #1» : Namespace.«call».Constraints c.«call #1»\n"));
    }

    #[test]
    fn an_equality_that_ties_outside_a_call_imply_is_not_stated_by_a_shared_definition() {
        let lean = render_calls(&[Call::Tied, Call::TiedOutside]);

        // The second call declares the equality of the first, after tying both of
        // its cells to a cell outside it. Those two ties are the root's, and
        // already imply the equality, so the call does not state it, and does not
        // share the definition of the first call, which does.
        assert!(lean.contains(
            "structure Namespace.«call #1».Constraints (c : Namespace.«call #1».Cells F) : Prop where\n  \
             «in» : Shape.«in» c.«in»\n  \
             «out» : Shape.«out» c.«out»\n\n"
        ));
        assert!(lean.contains(
            "  «call #0» : Namespace.«call».Constraints c.«call #0»\n  \
             «call #1» : Namespace.«call #1».Constraints c.«call #1»\n  \
             «pair» : Namespace.«pair».Constraints c.«pair»\n  \
             -- Equalities that leave a region.\n  \
             «call #1 / in / x» : Cell.«in».«x» c.«call #1».«in» = Cell.«outer».«e» c.«outer»\n  \
             «call #1 / out / y» : Cell.«out».«y» c.«call #1».«out» = Cell.«outer».«e» c.«outer»\n"
        ));

        // What it does state is what a call that constrains nothing states, so
        // those two share a definition.
        let lean = render_calls(&[Call::Loose, Call::TiedOutside]);
        assert!(
            lean.contains("/-! Namespace.«call»: used by 2 namespace(s), first at «call #0». -/\n")
        );
        assert!(lean.contains(
            "/-! Namespace.«call #1»: used by 2 namespace(s), first at «pair».«call #0». -/\n"
        ));
    }

    /// A circuit of four namespaces that state the same of the same cells, the
    /// first two of which identify one component, and a region of the name of
    /// their two regions that states something else.
    struct Families;

    impl Circuit<Fp> for Families {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.advice_column()
        }

        fn synthesize(
            &self,
            column: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let calls = [
                ("first", Some("unit")),
                ("second", Some("unit")),
                ("third", None),
                ("fourth", None),
            ];
            for (name, component) in calls {
                let mut layouter = layouter.namespace(|| Named {
                    name,
                    component: component.map(ComponentId::new),
                });
                Self::load(&mut layouter, column, 2)?;
                Self::load(&mut layouter, column, 2)?;
            }
            Self::load(&mut layouter, column, 3)
        }
    }

    impl Families {
        fn load(
            layouter: &mut impl Layouter<Fp>,
            column: Column<Advice>,
            cells: usize,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "load",
                |mut region| {
                    for offset in 0..cells {
                        region.assign_advice(|| "x", column, offset, || Value::known(Fp::ONE))?;
                    }
                    Ok(())
                },
            )
        }
    }

    fn render_families() -> String {
        transcribe(&Families)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders")
    }

    #[test]
    fn a_definition_is_shared_within_a_component_or_a_name() {
        let lean = render_families();

        // The four namespaces state the same of the same cells. The two that
        // identify a component share its definition, whatever they are named.
        // The other two are named differently, so each has its own.
        assert!(lean.contains(
            "/-! Component.«unit»: used by 2 namespace(s), first at «first». -/\n\n\
             structure Component.«unit».Cells (F : Type) where\n  \
             «load #0» : Region F\n  \
             «load #1» : Region F\n\n\
             structure Component.«unit».Constraints (c : Component.«unit».Cells F) : Prop where\n  \
             «load #0» : Shape.«load» c.«load #0»\n  \
             «load #1» : Shape.«load» c.«load #1»\n\n\
             /-! Namespace.«third»: used by 1 namespace(s), first at «third». -/\n\n\
             structure Namespace.«third».Cells (F : Type) where\n  \
             «load #0» : Region F\n  \
             «load #1» : Region F\n\n\
             structure Namespace.«third».Constraints (c : Namespace.«third».Cells F) : Prop where\n  \
             «load #0» : Shape.«load» c.«load #0»\n  \
             «load #1» : Shape.«load» c.«load #1»\n\n\
             /-! Namespace.«fourth»: used by 1 namespace(s), first at «fourth». -/\n\n"
        ));
        assert!(lean.contains(
            "structure sample.Cells (F : Type) where\n  \
             -- Child namespaces.\n  \
             «first» : Component.«unit».Cells F\n  \
             «second» : Component.«unit».Cells F\n  \
             «third» : Namespace.«third».Cells F\n  \
             «fourth» : Namespace.«fourth».Cells F\n  \
             -- Regions.\n  \
             «load» : Region F\n"
        ));
    }

    #[test]
    fn a_repeated_name_is_numbered_among_those_of_the_same_name() {
        let lean = render_families();

        // The first cell and the first shape of a name keep it, and each later
        // one counts those of its own name before it.
        assert!(lean.contains(
            "/-! Shape.«load»: used by 8 region(s): 0, 1, 2, 3, 4, 5, 6, 7. -/\n\n\
             namespace Cell.«load»\n\
             /-- Advice column 0, offset 0. -/\n\
             def «x» (r : Region F) : F := r.advice 0 0\n\
             /-- Advice column 0, offset 1. -/\n\
             def «x #1» (r : Region F) : F := r.advice 0 1\n\
             end Cell.«load»\n"
        ));
        assert!(lean.contains(
            "/-! Shape.«load #1»: used by 1 region(s): 8. -/\n\n\
             namespace Cell.«load #1»\n\
             /-- Advice column 0, offset 0. -/\n\
             def «x» (r : Region F) : F := r.advice 0 0\n\
             /-- Advice column 0, offset 1. -/\n\
             def «x #1» (r : Region F) : F := r.advice 0 1\n\
             /-- Advice column 0, offset 2. -/\n\
             def «x #2» (r : Region F) : F := r.advice 0 2\n\
             end Cell.«load #1»\n"
        ));
        assert!(lean.contains("  «load» : Shape.«load #1» c.«load»\n"));
    }

    #[test]
    fn a_namespace_named_as_a_namespace_its_structures_refer_to_is_rejected() {
        struct Hides;

        impl Circuit<Fp> for Hides {
            type Config = Column<Advice>;
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                meta.advice_column()
            }

            fn synthesize(
                &self,
                column: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                for _ in 0..2 {
                    let mut layouter = layouter.namespace(|| "Shape");
                    for _ in 0..2 {
                        layouter.assign_region(
                            || "load",
                            |mut region| {
                                region
                                    .assign_advice(|| "x", column, 0, || Value::known(Fp::ONE))
                                    .map(|_| ())
                            },
                        )?;
                    }
                }
                Ok(())
            }
        }

        // The fields are `Shape #0` and `Shape #1`, which hide nothing, but the
        // one definition would be declared in `Namespace.Shape`, where
        // `Shape.<shape>` would be read as a declaration of that namespace.
        assert_eq!(
            transcribe(&Hides)
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample"),
            Err(RenderError::ShadowingNamespace {
                namespace: "Namespace.«Shape»".to_owned(),
            })
        );
    }

    #[test]
    fn a_variable_is_not_named_as_a_field_is() {
        let lean = render_levels();

        assert!(lean.contains(
            "structure Shape.«step» (r' : Region F) : Prop where\n  \
             -- Cells the region fixes or holds equal.\n  \
             «c» : Cell.«step».«c» r' = Cell.«step».«r» r'\n"
        ));
        assert!(lean.contains("structure Shape.«level» (r : Region F) : Prop\n"));
    }

    /// A circuit of one region, which fixes one cell.
    struct OneCell {
        region: &'static str,
        cell: &'static str,
    }

    impl Circuit<Fp> for OneCell {
        type Config = Column<Fixed>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                region: self.region,
                cell: self.cell,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.fixed_column()
        }

        fn synthesize(
            &self,
            f: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || self.region,
                |mut region| {
                    region.assign_fixed(|| self.cell, f, 0, || Value::known(Fp::ONE))?;
                    Ok(())
                },
            )
        }
    }

    fn render_one_cell(region: &'static str, cell: &'static str) -> Result<String, RenderError> {
        transcribe(&OneCell { region, cell })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
    }

    /// A circuit that enters a namespace of one name twice, and assigns two regions
    /// in each so that neither is collapsed into its child.
    struct Spaces {
        name: &'static str,
    }

    impl Circuit<Fp> for Spaces {
        type Config = Column<Fixed>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self { name: self.name }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.fixed_column()
        }

        fn synthesize(
            &self,
            f: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            for _ in 0..2 {
                let mut namespace = layouter.namespace(|| self.name);
                for _ in 0..2 {
                    namespace.assign_region(
                        || "load",
                        |mut region| {
                            region.assign_fixed(|| "x", f, 0, || Value::known(Fp::ONE))?;
                            Ok(())
                        },
                    )?;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn a_name_cannot_close_the_comment_that_mentions_it() {
        const NAME: &str = "x -/ axiom injected : False /-";

        // The name is one Lean identifier wherever it is declared or referred to,
        // and is escaped in the comment above the shape of its region.
        let region = render_one_cell(NAME, "x").expect("the circuit renders");
        assert!(region.contains(
            "\n/-! Shape.«x - / axiom injected : False / -»: used by 1 region(s): 0. -/\n"
        ));
        assert!(region.contains(
            "structure Shape.«x -/ axiom injected : False /-» (r : Region F) : Prop where\n"
        ));

        let namespaces = transcribe(&Spaces { name: NAME })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");
        assert!(namespaces.contains(
            "\n/-! Namespace.«x - / axiom injected : False / -»: used by 2 namespace(s), \
             first at «x - / axiom injected : False / - #0». -/\n"
        ));
        // Outside identifiers, the name's text appears only inside comments.
        for lean in [region, namespaces] {
            let code = lean
                .split('«')
                .map(|part| part.split_once('»').map_or(part, |(_, after)| after))
                .collect::<String>();
            let mut parts = code.split("/-");
            let outside = parts
                .next()
                .into_iter()
                .chain(parts.map(|part| part.split_once("-/").map_or("", |(_, after)| after)));
            for text in outside {
                assert!(!text.contains("axiom"), "{text}");
            }
        }
    }

    #[test]
    fn a_name_declared_twice_is_rejected() {
        assert!(render_one_cell("load", "x").is_ok());

        // The field of a region named `Cells` would be the projection
        // `sample.Cells`, which is the structure of the circuit's cells.
        assert_eq!(
            render_one_cell("Cells", "x"),
            Err(RenderError::DuplicateName {
                name: "sample.«Cells»".to_owned(),
            })
        );
    }

    #[test]
    fn a_field_that_hides_a_name_is_rejected() {
        // The fields after one named `F` would read it as the field.
        assert_eq!(
            render_one_cell("load", "F"),
            Err(RenderError::ShadowingField {
                structure: "Shape.«load»".to_owned(),
                field: "«F»".to_owned(),
            })
        );
    }

    /// A circuit whose region assigns one fixed cell as often as `values` is long.
    struct Refixes {
        values: &'static [u64],
    }

    impl Circuit<Fp> for Refixes {
        type Config = Column<Fixed>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                values: self.values,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            meta.fixed_column()
        }

        fn synthesize(
            &self,
            f: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "load",
                |mut region| {
                    for value in self.values {
                        region.assign_fixed(|| "f", f, 0, || Value::known(Fp::from(*value)))?;
                    }
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn a_fixed_cell_assigned_two_values_is_rejected() {
        let render = |values| {
            transcribe(&Refixes { values })
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample")
        };

        assert!(render(&[1])
            .expect("the circuit renders")
            .contains("«f» : Cell.«load».«f» r = 1\n"));
        // The same value twice fixes one value.
        assert!(render(&[1, 1])
            .expect("the circuit renders")
            .contains("«f» : Cell.«load».«f» r = 1\n"));
        assert_eq!(
            render(&[1, 2]),
            Err(RenderError::FixedCellAssignedTwice {
                region: "load".to_owned(),
                column: 0,
                offset: 0,
            })
        );
    }

    #[test]
    fn a_read_before_the_start_of_a_region_is_rejected() {
        let rendered = transcribe(&Reads::<-1>)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample");

        assert_eq!(
            rendered,
            Err(RenderError::ReadOutsideRegion {
                region: "reader".to_owned(),
                constraint: "Gate.«read»".to_owned(),
                offset: -1,
            })
        );
    }

    #[test]
    fn a_gate_that_reads_an_advice_cell_the_region_did_not_assign_is_stated() {
        // The circuit is stated as it is: `MockProver` reports the cell.
        let lean = transcribe(&Reads::<1>)
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");

        assert!(lean.contains("    (r.advice 0 (offset + 1) - r.fixed 0 offset) = 0\n"));
        assert!(lean.contains("«read @ 0» : Gate.«read» r 0\n"));
    }

    #[test]
    fn a_gate_is_stated_whatever_a_fixed_cell_of_the_region_cancels() {
        let render = |guard| {
            transcribe(&GuardedRead { guard })
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample")
        };

        assert!(render(Some(0))
            .expect("the circuit renders")
            .contains("«guarded @ 0» : Gate.«guarded» r 0\n"));
        // A guard that the region does not assign is zero, and cancels the read too.
        assert!(render(None).expect("the circuit renders").contains(
            "«fixed 0 @ 0» : r.fixed 0 0 = 0\n  \
             -- Gates and lookup arguments, by offset.\n  \
             «guarded @ 0» : Gate.«guarded» r 0\n"
        ));
        assert!(render(Some(1)).expect("the circuit renders").contains(
            "«f» : Cell.«reader».«f» r = 1\n  \
             -- Gates and lookup arguments, by offset.\n  \
             «guarded @ 0» : Gate.«guarded» r 0\n"
        ));
    }

    #[test]
    fn a_lookup_that_reads_an_advice_cell_the_region_did_not_assign_is_stated() {
        for assigns_second in [true, false] {
            let lean = transcribe(&LookupReads { assigns_second })
                .expect("synthesis succeeds")
                .to_lean("Zcash.Transcription", "sample")
                .expect("the circuit renders");
            assert!(lean.contains("«lookup0 @ 0» : Lookup.lookup0 r 0 (enabled [0])\n"));
        }
    }

    #[test]
    fn renders_an_exposed_lean_module_that_imports_the_prelude() {
        let lean = render_test_circuit();
        assert!(lean.starts_with(
            "module\n\n\
             public import Halo2.Proofs.Prelude\n\n\
             @[expose] public section\n\n\
             namespace Zcash.Transcription\nopen Halo2\n"
        ));
        assert!(!lean.contains("structure Region"));
        assert!(lean.ends_with("end Zcash.Transcription\n"));
    }

    /// Writes the rendered module to `LEAN_TRANSCRIPTION_OUT`, so that it can be
    /// elaborated with `lean` in a project that depends on the Lean library.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_transcription() {
        let path = std::env::var_os("LEAN_TRANSCRIPTION_OUT")
            .expect("set LEAN_TRANSCRIPTION_OUT to the destination file");
        std::fs::write(path, render_test_circuit()).expect("the destination is writable");
    }

    /// Writes the module rendered for the circuit of repeated ties to
    /// `LEAN_TIES_OUT`, so that it can be elaborated with `lean`.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_ties() {
        let path =
            std::env::var_os("LEAN_TIES_OUT").expect("set LEAN_TIES_OUT to the destination file");
        let lean = transcribe(&Ties { pad: true })
            .expect("synthesis succeeds")
            .to_lean("Zcash.Transcription", "sample")
            .expect("the circuit renders");
        std::fs::write(path, lean).expect("the destination is writable");
    }

    /// Writes the rendering of a circuit whose namespaces share definitions to
    /// `LEAN_CALLS_OUT`, so that it can be elaborated with `lean`.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_calls() {
        let path =
            std::env::var_os("LEAN_CALLS_OUT").expect("set LEAN_CALLS_OUT to the destination file");
        let lean = render_calls(&[Call::Tied, Call::Loose, Call::TiedOutside]);
        std::fs::write(path, lean).expect("the destination is writable");
    }

    /// Writes the rendering of a circuit whose namespaces identify components to
    /// `LEAN_FAMILIES_OUT`, so that it can be elaborated with `lean`.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_families() {
        let path = std::env::var_os("LEAN_FAMILIES_OUT")
            .expect("set LEAN_FAMILIES_OUT to the destination file");
        std::fs::write(path, render_families()).expect("the destination is writable");
    }

    /// Writes the module rendered for the circuit of repeated namespaces to
    /// `LEAN_LEVELS_OUT`, so that it can be elaborated with `lean`.
    #[test]
    #[ignore = "writes the rendered Lean module to a caller-chosen path"]
    fn write_sample_levels() {
        let path = std::env::var_os("LEAN_LEVELS_OUT")
            .expect("set LEAN_LEVELS_OUT to the destination file");
        std::fs::write(path, render_levels()).expect("the destination is writable");
    }
}
