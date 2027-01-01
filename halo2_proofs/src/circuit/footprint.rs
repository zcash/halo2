//! Records logical region footprints without placing regions in the circuit.
//!
//! Advice and fixed assignments add local cells; enabling a selector records its
//! local offset. Copies also require their source when it belongs to the current
//! region, as do local endpoints of equality and constant constraints. References
//! to other regions never allocate or claim local cells. Instance queries, global
//! instance constraints, constant placement, and table assignments do not add
//! local cells.
//!
//! Each `assign_table` call has a footprint of its own: the offsets of each table
//! column that the call assigns, with the number of times that it assigns each.
//! Every assignment of a table is accepted and recorded, whatever the other
//! assignments of the circuit are.
//!
//! There are two kinds of pass, which compute the values that the two uses of a
//! circuit do. One is as key generation: the closure of a fixed or a table
//! assignment is run, the closure of an advice assignment is not, and the value of
//! an instance cell is unknown. The other is as proving: the closure of an advice
//! assignment is run, that of a fixed or a table assignment is not, and instance
//! cells have their values. The cells that a region assigns and the selectors that
//! it enables must be the same in both kinds of pass, because a proof is checked
//! against the key of the other.
//!
//! A pass as key generation has everything that a circuit fixes, and so everything
//! that this module says of a region: what it assigns, the values of its fixed
//! cells, the selectors that it enables, and what its constraints read. A pass as
//! proving adds only whether a region assigns and enables the same.
//!
//! After synthesis, the extent for evaluating gates starts at every row from zero
//! through the region's largest assignment or selector offset. Gates here include
//! the input expressions of each lookup, which the lookup argument applies at every
//! row as it does a gate polynomial. Surviving local gate reads in terms that
//! require an enabled selector extend this extent forward. All gates are then
//! evaluated over that fixed extent, including unconditional terms and terms
//! active with selectors disabled. These subsequent reads and local
//! references do not extend it recursively. Unconditional reads cannot extend the
//! extent merely because a selector happens to be enabled on their row.
//!
//! A region's cells are its own, so its gates are evaluated with the fixed values
//! that it assigns, and a fixed cell that it does not assign is zero. A value that
//! another region writes at the same row is never the region's: a layout that puts
//! one there has laid one region over another. Advice and instance witnesses are
//! not used.
//!
//! A region anchors a constraint at an offset where a selector that it enables, or
//! a fixed cell that it assigns, keeps a term of the constraint from vanishing.
//! Every cell that the surviving terms of that constraint read there is the
//! region's own, and so is the value of every selector that they read. A fixed cell
//! among them that the region does not assign is the region's cell, and is zero. A
//! selector among them that the region does not enable is the region's too, and is
//! disabled. A cell or a selector that vanishes with a zero factor is not read,
//! while the cells and selectors of the factor that is zero are.
//!
//! Only fixed cells are zero when they are not assigned. An advice cell that a
//! region does not assign is never taken to be zero, because the prover fills it
//! as it likes: a gate that reads one is reported, whatever value it would hold.
//!
//! The verifier uses the reads of the constraints that a region anchors to check
//! that the region assigns the advice cells among them, and that nothing else
//! assigns the fixed cells or enables the selectors among them.
//!
//! A pass as key generation can also keep what a description of the circuit needs
//! and a footprint discards: the [`record`] of the annotations, the order of the
//! assignments, the values of the tables, and the relations and values that the
//! circuit declares. The annotations of cells, of tables, and of declared values
//! are only evaluated for a caller that asks for the record.

use std::{
    any,
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use ff::Field;

#[cfg(feature = "unstable-binary-circuits")]
use super::binary::{Segment, SegmentBits, SegmentInputs, SegmentOutputs, WordAdditions};
use super::{
    layouter::RegionLayouter, Cell, CellAnnotation, CompositeAnnotation, Layouter,
    NamespaceAnnotation, Region, RegionAnnotation, RegionIndex, SelectorAnnotation, Table,
    TableLayouter, Value, ValueType,
};
use crate::plonk::{
    Advice, Any, Assigned, Circuit, Column, ConstraintSystem, Error, Fixed, Instance, Selector,
    TableColumn,
};

mod gates;
#[cfg(feature = "unstable-binary-circuits")]
mod segments;

#[cfg(feature = "unstable-binary-circuits")]
pub(crate) use segments::{integer, SegmentFootprint, SegmentRequests};
#[cfg(feature = "unstable-binary-circuits")]
use segments::{KeyEvaluation, Segments};
pub(crate) mod record;

pub(crate) use gates::{selector_of, unguarded, Constraint, RegionReads, Unguarded};
use record::{
    annotation_name, AssignmentKind, LayoutRecord, RecordedAssignment, RecordedConstraint,
    RecordedInstanceConstraint, RecordedInstanceValue, RecordedNamespace, RecordedRegion,
    RecordedTable, RecordedTableCell, RecordedValue,
};

/// The values that a synthesis computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    /// As key generation: the closure of a fixed or a table assignment is run, the
    /// closure of an advice assignment is not, and the value of an instance cell is
    /// unknown.
    KeyGeneration,
    /// As proving: the closure of an advice assignment is run, that of a fixed or a
    /// table assignment is not, and instance cells have their values.
    Proving,
}

/// A region's assignments, selectors, and references, at relative offsets.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RegionFootprint<F> {
    pub(crate) name: String,
    /// The names of the namespaces that the region was requested in, outermost
    /// first.
    pub(crate) namespaces: Vec<String>,
    /// Cells assigned in this region, excluding references to existing cells.
    pub(crate) cells: BTreeSet<(Column<Any>, usize)>,
    /// The value of each fixed cell assigned in this region, or `None` for a value
    /// that the pass did not compute. A later assignment replaces an earlier one.
    pub(crate) fixed: BTreeMap<(Column<Fixed>, usize), Option<F>>,
    pub(crate) selectors: BTreeSet<(usize, usize)>,
    /// The cells of this region that a copy, an equality constraint, or a constant
    /// constraint of the region refers to.
    pub(crate) references: BTreeSet<(Column<Any>, usize)>,
}

impl<F> RegionFootprint<F> {
    fn new(name: String, namespaces: Vec<String>) -> Self {
        RegionFootprint {
            name,
            namespaces,
            cells: BTreeSet::new(),
            fixed: BTreeMap::new(),
            selectors: BTreeSet::new(),
            references: BTreeSet::new(),
        }
    }
}

/// The cells that one `assign_table` call assigns, at the offsets of its table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableFootprint {
    pub(crate) name: String,
    /// The number of times that the call assigns each offset of each table column.
    pub(crate) cells: BTreeMap<(TableColumn, usize), usize>,
}

/// Logical requests, before gate reads have been evaluated.
#[derive(Debug)]
pub(crate) struct RegionRequests<F> {
    regions: Vec<RegionFootprint<F>>,
    /// One footprint for each `assign_table` call, in synthesis order.
    tables: Vec<TableFootprint>,
    /// Region and table calls in synthesis order. Tables do not receive a region index.
    assignments: Vec<(String, Option<usize>)>,
    /// The region and offset of each assignment, enabled selector, and constrained
    /// cell whose offset no row can have. The footprints of the regions leave these
    /// out.
    unusable_offsets: BTreeSet<(usize, usize)>,
    /// The segments of the binary circuit.
    #[cfg(feature = "unstable-binary-circuits")]
    segments: SegmentRequests,
}

/// The offsets of a region below this bound can be rows of a circuit, whose rows
/// neither `MockProver` nor a `Rotation` numbers beyond an `i32`. The bound is the
/// same on every platform, and keeps the rows of a footprint, with the rotations of
/// the gates that read them, within an `i64`.
const REGION_OFFSET_BOUND: usize = 1 << 31;

/// Read opaque cell metadata here, without adding public accessors to `Cell`.
/// An advice cell whose computed value a development backend replaces: its
/// region in synthesis order, its column, and its offset within the region. If
/// `composite`, it is the first cell of a value that the region assigns across
/// several cells, and the backend replaces that value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReplacedAdvice {
    pub(crate) region: usize,
    pub(crate) column: Column<Advice>,
    pub(crate) offset: usize,
    pub(crate) composite: bool,
}

pub(crate) fn advice_origin(cell: Cell, row: usize) -> (usize, Option<usize>) {
    (*cell.region_index, row.checked_sub(cell.row_offset))
}

impl<F: Field> RegionRequests<F> {
    /// Returns the footprint of each `assign_table` call, in synthesis order.
    pub(crate) fn tables(&self) -> &[TableFootprint] {
        &self.tables
    }

    /// Returns the index and name of each region with an offset that no row can
    /// have, and the offset.
    pub(crate) fn unusable_offsets(&self) -> impl Iterator<Item = (usize, &str, usize)> + '_ {
        self.unusable_offsets
            .iter()
            .map(|&(region, offset)| (region, self.regions[region].name.as_str(), offset))
    }

    /// Returns the segments of the binary circuit.
    #[cfg(feature = "unstable-binary-circuits")]
    pub(crate) fn segments(&self) -> &SegmentRequests {
        &self.segments
    }

    /// Returns the footprint of each region, in synthesis order.
    pub(crate) fn regions(&self) -> &[RegionFootprint<F>] {
        &self.regions
    }

    /// Returns the footprint of each region, in synthesis order.
    pub(crate) fn into_regions(self) -> Vec<RegionFootprint<F>> {
        self.regions
    }

    /// Returns the name of each region and table in synthesis order, with the index
    /// of a region. Tables do not receive a region index.
    pub(crate) fn order(&self) -> &[(String, Option<usize>)] {
        &self.assignments
    }

    /// Returns what the gates and the lookup inputs of `cs` read in each region, with
    /// the fixed values that the region assigned. `cs` is the constraint system
    /// before selector compression. A fixed value that the pass did not compute is
    /// unknown, which can conservatively retain reads.
    pub(crate) fn reads(&self, cs: &ConstraintSystem<F>) -> Vec<RegionReads> {
        self.regions
            .iter()
            .map(|region| {
                gates::required_cells_with_provenance(
                    cs,
                    &region.selectors,
                    region_height(region),
                    // A region's fixed cells are its own. One that it did not assign
                    // is zero, whatever a layout puts at that row.
                    |column, row| {
                        let assigned = usize::try_from(row)
                            .ok()
                            .and_then(|offset| region.fixed.get(&(column, offset)));
                        match assigned {
                            Some(value) => *value,
                            None => Some(F::ZERO),
                        }
                    },
                    &region.cells,
                )
            })
            .collect()
    }
}

fn region_height<F>(region: &RegionFootprint<F>) -> usize {
    // Include leading and interior gaps. Gate reads extend this once; local references
    // do not extend it, and fixed-value availability does not change the initial extent.
    // The offsets of a footprint are below `REGION_OFFSET_BOUND`.
    region
        .cells
        .iter()
        .map(|&(_, offset)| offset)
        .chain(region.selectors.iter().map(|&(_, offset)| offset))
        .max()
        .map_or(0, |offset| offset + 1)
}

/// Synthesizes directly, preserving region and table order, and computing the values
/// that `pass` does. `instance_value` supplies the values of instance cells and
/// validates their bounds; a pass as key generation asks it for the bounds, and
/// leaves the value unknown. This does not evaluate gates, place regions, or invoke
/// the circuit's floor planner.
pub(crate) fn collect_requests<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    pass: Pass,
    instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<RegionRequests<F>, Error> {
    collect(circuit, config, pass, None, None, &[], instance_value)
}

/// Synthesizes as [`collect_requests`] does in a pass as proving, for a circuit
/// whose requests in a pass as key generation are `key_generation`. A region
/// assigns what each of `replaced` gives, as a [`Replace<V>`](super::Replace), for
/// the value that the circuit computes for its cell.
///
/// A prover has the binary circuit that key generation built. So this pass
/// evaluates the binary circuit of `key_generation` as it reaches each segment,
/// which gives the value of each cell that the circuit assigns from bits.
pub(crate) fn collect_proving_requests<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    key_generation: &RegionRequests<F>,
    replaced: &[(ReplacedAdvice, &dyn any::Any)],
    instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<RegionRequests<F>, Error> {
    collect(
        circuit,
        config,
        Pass::Proving,
        None,
        Some(key_generation),
        replaced,
        instance_value,
    )
}

/// Synthesizes as [`collect_requests`] does in a pass as key generation, and also
/// keeps the annotated record of the layout. The annotations are only evaluated
/// here. The bounds of an instance query are not validated: the circuit is
/// synthesized without its instance columns.
pub(crate) fn collect_annotated<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
) -> Result<(RegionRequests<F>, LayoutRecord<F>), Error> {
    let mut record = LayoutRecord::default();
    let requests = collect(
        circuit,
        config,
        Pass::KeyGeneration,
        Some(&mut record),
        None,
        &[],
        |_, _| Ok(Value::unknown()),
    )?;
    Ok((requests, record))
}

fn collect<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    pass: Pass,
    record: Option<&mut LayoutRecord<F>>,
    #[cfg_attr(
        not(feature = "unstable-binary-circuits"),
        expect(unused_variables, reason = "only a binary circuit is evaluated")
    )]
    key_generation: Option<&RegionRequests<F>>,
    replaced: &[(ReplacedAdvice, &dyn any::Any)],
    mut instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<RegionRequests<F>, Error> {
    let mut requests = RegionRequests {
        regions: vec![],
        tables: vec![],
        assignments: vec![],
        unusable_offsets: BTreeSet::new(),
        #[cfg(feature = "unstable-binary-circuits")]
        segments: SegmentRequests::default(),
    };
    #[cfg(feature = "unstable-binary-circuits")]
    let mut segments = Segments::new(record.is_some());
    let layouter = FootprintLayouter {
        regions: &mut requests.regions,
        tables: &mut requests.tables,
        assignments: &mut requests.assignments,
        unusable_offsets: &mut requests.unusable_offsets,
        #[cfg(feature = "unstable-binary-circuits")]
        segments: &mut segments,
        #[cfg(feature = "unstable-binary-circuits")]
        key_evaluation: key_generation.map(|requests| KeyEvaluation::new(&requests.segments)),
        instance_value: &mut |column, row| {
            let value = instance_value(column, row)?;
            Ok(match pass {
                Pass::KeyGeneration => Value::unknown(),
                Pass::Proving => value,
            })
        },
        pass,
        replaced,
        record,
        namespaces: vec![],
        namespaces_entered: 0,
    };
    circuit.synthesize(config, layouter)?;
    #[cfg(feature = "unstable-binary-circuits")]
    {
        requests.segments = segments.finish();
    }
    Ok(requests)
}

struct FootprintLayouter<'a, F: Field> {
    regions: &'a mut Vec<RegionFootprint<F>>,
    tables: &'a mut Vec<TableFootprint>,
    assignments: &'a mut Vec<(String, Option<usize>)>,
    unusable_offsets: &'a mut BTreeSet<(usize, usize)>,
    #[cfg(feature = "unstable-binary-circuits")]
    segments: &'a mut Segments,
    /// The evaluation of the binary circuit that the pass as key generation
    /// built, in a pass as proving that was given it.
    #[cfg(feature = "unstable-binary-circuits")]
    key_evaluation: Option<KeyEvaluation<'a>>,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
    pass: Pass,
    /// The advice cells whose computed values each pass replaces, each with
    /// what replaces its value.
    replaced: &'a [(ReplacedAdvice, &'a dyn any::Any)],
    /// The annotated record of the layout, when the caller asked for it.
    record: Option<&'a mut LayoutRecord<F>>,
    /// The namespaces that are open, outermost first.
    namespaces: Vec<RecordedNamespace>,
    /// The number of namespaces entered so far.
    namespaces_entered: usize,
}

impl<F: Field> Layouter<F> for FootprintLayouter<'_, F> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let mut footprint = RegionFootprint::new(
            name().as_str().to_string(),
            self.namespaces
                .iter()
                .map(|namespace| namespace.name.clone())
                .collect(),
        );
        self.assignments
            .push((footprint.name.clone(), Some(self.regions.len())));
        let index: RegionIndex = self.regions.len().into();
        let mut recorded = self.record.is_some().then(|| RecordedRegion {
            index,
            name: footprint.name.clone(),
            namespaces: self.namespaces.clone(),
            assignments: vec![],
            conflicting_fixed: BTreeSet::new(),
            constraints: vec![],
        });
        let mut region = FootprintRegion {
            index,
            footprint: &mut footprint,
            instance_value: &mut *self.instance_value,
            pass: self.pass,
            replaced: self.replaced,
            unusable_offsets: BTreeSet::new(),
            #[cfg(feature = "unstable-binary-circuits")]
            segments: &mut *self.segments,
            record: recorded.as_mut(),
        };
        let result = assignment((&mut region as &mut dyn RegionLayouter<F>).into())?;
        let index = self.regions.len();
        self.unusable_offsets.extend(
            region
                .unusable_offsets
                .iter()
                .map(|&offset| (index, offset)),
        );
        self.regions.push(footprint);
        if let (Some(record), Some(recorded)) = (self.record.as_deref_mut(), recorded) {
            record.regions.push(recorded);
        }
        Ok(result)
    }

    fn assign_table<A, N, NR>(&mut self, name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let mut footprint = TableFootprint {
            name: name().as_str().to_string(),
            cells: BTreeMap::new(),
        };
        // Keep tables in placement order without allocating a logical region index.
        self.assignments.push((footprint.name.clone(), None));
        // Tables are external to region footprints, but a pass as key generation
        // still runs their closures once so that synthesis observes their effects
        // and errors.
        let mut recorded = self.record.is_some().then(|| RecordedTable {
            name: footprint.name.clone(),
            namespaces: self.namespaces.clone(),
            cells: vec![],
        });
        let mut table = FootprintTable {
            footprint: &mut footprint,
            pass: self.pass,
            record: recorded.as_mut(),
        };
        let result = assignment((&mut table as &mut dyn TableLayouter<F>).into());
        // The cells that a table assigned before its closure returned an error are
        // recorded, for a circuit that carries on synthesizing.
        self.tables.push(footprint);
        result?;
        if let (Some(record), Some(recorded)) = (self.record.as_deref_mut(), recorded) {
            record.tables.push(recorded);
        }
        Ok(())
    }

    #[cfg(feature = "unstable-binary-circuits")]
    fn assign_segment<I, O, A, N, NR>(
        &mut self,
        name: N,
        word_additions: WordAdditions,
        inputs: I,
        mut assignment: A,
    ) -> Result<O::Handles, Error>
    where
        I: SegmentInputs<F>,
        O: SegmentOutputs,
        A: FnMut(Segment<'_>, I::Bits) -> Result<O, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        // The body of a segment is run in both kinds of pass, as the closure of a
        // region is.
        let returned = self.segments.assign(
            self.key_evaluation.as_mut(),
            name().as_str().to_string(),
            word_additions,
            &inputs.sources(),
            |segment, given| {
                let bits = inputs.bits(&mut given.iter())?;
                Ok(assignment(segment, bits)?.flat())
            },
        )?;
        O::handles(&mut returned.into_iter())
    }

    fn constrain_instance(
        &mut self,
        cell: Cell,
        column: Column<Instance>,
        row: usize,
    ) -> Result<(), Error> {
        // This global constraint does not assign or read within a current region.
        if let Some(record) = self.record.as_deref_mut() {
            record
                .instance_constraints
                .push(RecordedInstanceConstraint {
                    cell,
                    instance_column: column.index(),
                    row,
                });
        }
        Ok(())
    }

    fn declare_value<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        if let Some(record) = self.record.as_deref_mut() {
            let annotation = annotation();
            record.values.push(RecordedValue {
                name: annotation.as_str().to_owned(),
                value_type: annotation.cell_type().map(str::to_owned),
                cells: cells().into_iter().collect(),
            });
        }
        Ok(())
    }

    fn declare_intermediate<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        if let Some(record) = self.record.as_deref_mut() {
            let annotation = annotation();
            record.intermediate_values.push(RecordedValue {
                name: annotation.as_str().to_owned(),
                value_type: annotation.cell_type().map(str::to_owned),
                cells: cells().into_iter().collect(),
            });
        }
        Ok(())
    }

    fn declare_instance<A, AR>(
        &mut self,
        annotation: A,
        column: Column<Instance>,
        row: usize,
    ) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        if let Some(record) = self.record.as_deref_mut() {
            let annotation = annotation();
            record.instance_values.push(RecordedInstanceValue {
                name: annotation.as_str().to_owned(),
                value_type: annotation.cell_type().map(str::to_owned),
                instance_column: column.index(),
                row,
            });
        }
        Ok(())
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        let annotation = name_fn();
        self.namespaces.push(RecordedNamespace {
            entry: self.namespaces_entered,
            name: annotation.as_str().to_owned(),
            component: annotation.component().cloned(),
        });
        self.namespaces_entered += 1;
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {
        self.namespaces.pop();
    }
}

struct FootprintRegion<'a, F: Field> {
    index: RegionIndex,
    footprint: &'a mut RegionFootprint<F>,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
    pass: Pass,
    replaced: &'a [(ReplacedAdvice, &'a dyn any::Any)],
    /// The offsets used that no row can have.
    unusable_offsets: BTreeSet<usize>,
    #[cfg(feature = "unstable-binary-circuits")]
    segments: &'a mut Segments,
    /// The region's annotated record, when the caller asked for it.
    record: Option<&'a mut RecordedRegion<F>>,
}

impl<F: Field> fmt::Debug for FootprintRegion<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FootprintRegion")
            .field("index", &self.index)
            .field("footprint", &self.footprint)
            .finish_non_exhaustive()
    }
}

impl<F: Field> FootprintRegion<'_, F> {
    /// Returns whether a row can have the offset, and records the offset otherwise.
    fn usable(&mut self, offset: usize) -> bool {
        let usable = offset < REGION_OFFSET_BOUND;
        if !usable {
            self.unusable_offsets.insert(offset);
        }
        usable
    }

    fn record_assignment<'ann>(
        &mut self,
        kind: impl FnOnce() -> AssignmentKind<F>,
        column: Column<Any>,
        offset: usize,
        annotation: &dyn Fn() -> Box<dyn CellAnnotation + 'ann>,
    ) -> Cell {
        if self.usable(offset) {
            self.footprint.cells.insert((column, offset));
        }
        let cell = Cell {
            region_index: self.index,
            row_offset: offset,
            column,
        };
        if let Some(record) = self.record.as_deref_mut() {
            let annotation = annotation();
            record.assignments.push(RecordedAssignment {
                kind: kind(),
                cell,
                name: annotation_name(annotation.as_str()),
                cell_type: annotation.cell_type().map(str::to_owned),
            });
        }
        cell
    }

    fn require_local(&mut self, cell: Cell) {
        if *cell.region_index == *self.index && self.usable(cell.row_offset) {
            self.footprint
                .references
                .insert((cell.column, cell.row_offset));
        }
    }
}

impl<F: Field> RegionLayouter<F> for FootprintRegion<'_, F> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        if self.usable(offset) {
            self.footprint.selectors.insert((selector.0, offset));
        }
        Ok(())
    }

    fn composite_advice<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CompositeAnnotation + 'ann> + 'v),
        _value_type: ValueType,
        cells: &[(Column<Advice>, usize)],
        replace: &mut dyn FnMut(&dyn any::Any) -> bool,
    ) {
        let Some(&(column, offset)) = cells.first() else {
            return;
        };
        let value = ReplacedAdvice {
            region: *self.index,
            column,
            offset,
            composite: true,
        };
        let replacement = self
            .replaced
            .iter()
            .find_map(|&(replaced, replacement)| (replaced == value).then_some(replacement));
        if let Some(replacement) = replacement {
            replace(replacement);
        }
    }

    fn replaces_advice<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        _value_type: ValueType,
    ) -> Option<&'v dyn any::Any> {
        let cell = ReplacedAdvice {
            region: *self.index,
            column,
            offset,
            composite: false,
        };
        self.replaced
            .iter()
            .find_map(|&(replaced, replace)| (replaced == cell).then_some(replace))
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        // Region retains the original value when this closure is evaluated, and an
        // unknown value when it is not.
        if self.pass == Pass::Proving {
            let _ = to();
        }
        if let Some(source) = copied_from {
            self.require_local(source);
        }
        Ok(self.record_assignment(|| AssignmentKind::Advice, column.into(), offset, annotation))
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        constant: Assigned<F>,
    ) -> Result<Cell, Error> {
        // Constant placement is a floor-planner detail, not a local assignment.
        Ok(self.record_assignment(
            || AssignmentKind::AdviceFromConstant(constant.evaluate()),
            column.into(),
            offset,
            annotation,
        ))
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.instance_value(instance, row)?;
        let cell = self.record_assignment(
            || AssignmentKind::AdviceFromInstance {
                column: instance.index(),
                row,
            },
            advice.into(),
            offset,
            annotation,
        );
        Ok((cell, value))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        (self.instance_value)(instance, row)
    }

    #[cfg(feature = "unstable-binary-circuits")]
    fn assign_advice_from_word<'v, 'ann>(
        &mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        advice: Column<Advice>,
        offset: usize,
        bits: &SegmentBits,
    ) -> Result<(Cell, Value<F>), Error> {
        let cell =
            self.record_assignment(|| AssignmentKind::Advice, advice.into(), offset, annotation);
        let value = self.segments.assign_cell(cell, bits)?;
        Ok((cell, value))
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        let value = match self.pass {
            Pass::KeyGeneration => to().into_option().map(Assigned::evaluate),
            Pass::Proving => None,
        };
        if self.usable(offset) {
            let earlier = self.footprint.fixed.insert((column, offset), value);
            // Only the last value assigned to a fixed cell is fixed.
            let conflicts = earlier.is_some_and(|earlier| earlier != value);
            if let (Some(record), true) = (self.record.as_deref_mut(), conflicts) {
                record.conflicting_fixed.insert((column.index(), offset));
            }
        }
        Ok(self.record_assignment(
            || AssignmentKind::Fixed(value),
            column.into(),
            offset,
            annotation,
        ))
    }

    fn constrain_constant(&mut self, cell: Cell, constant: Assigned<F>) -> Result<(), Error> {
        self.require_local(cell);
        if let Some(record) = self.record.as_deref_mut() {
            record
                .constraints
                .push(RecordedConstraint::Constant(cell, constant.evaluate()));
        }
        Ok(())
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.require_local(left);
        self.require_local(right);
        if let Some(record) = self.record.as_deref_mut() {
            record
                .constraints
                .push(RecordedConstraint::Equal(left, right));
        }
        Ok(())
    }
}

/// Records every assignment of a table, and refuses none.
struct FootprintTable<'a, F> {
    footprint: &'a mut TableFootprint,
    pass: Pass,
    /// The table's annotated record, when the caller asked for it.
    record: Option<&'a mut RecordedTable<F>>,
}

impl<F> fmt::Debug for FootprintTable<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FootprintTable").finish_non_exhaustive()
    }
}

impl<F: Field> TableLayouter<F> for FootprintTable<'_, F> {
    fn assign_cell<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: TableColumn,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<(), Error> {
        let value = match self.pass {
            Pass::KeyGeneration => to().into_option(),
            Pass::Proving => None,
        };
        *self.footprint.cells.entry((column, offset)).or_default() += 1;
        if let Some(record) = self.record.as_deref_mut() {
            record.cells.push(RecordedTableCell::new(
                column,
                offset,
                annotation_name(annotation().as_str()),
                value.map(Assigned::evaluate),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell as Counter;

    use pasta_curves::Fp;

    use crate::{
        circuit::SimpleFloorPlanner,
        plonk::{Assignment, FloorPlanner},
        poly::Rotation,
    };

    use super::*;

    fn assert_value_eq(actual: Value<Fp>, expected: Value<Fp>) {
        match (actual.assign(), expected.assign()) {
            (Ok(actual), Ok(expected)) => assert_eq!(actual, expected),
            (Err(Error::Synthesis), Err(Error::Synthesis)) => (),
            (actual, expected) => panic!("different witness values: {actual:?} != {expected:?}"),
        }
    }

    /// Any use of the circuit's physical floor planner would fail these tests.
    struct UnusedFloorPlanner;

    impl FloorPlanner for UnusedFloorPlanner {
        fn synthesize<F: Field, CS: Assignment<F>, C: Circuit<F>>(
            _cs: &mut CS,
            _circuit: &C,
            _config: C::Config,
            _constants: Vec<Column<Fixed>>,
        ) -> Result<(), Error> {
            panic!("footprint collection must not invoke a floor planner")
        }
    }

    #[derive(Clone)]
    struct Config {
        advice: Column<Advice>,
        fixed: Column<Fixed>,
        instance: Column<Instance>,
        selector: Selector,
        table: TableColumn,
    }

    struct TestCircuit {
        value: Value<Fp>,
        pass: Pass,
        region_calls: Counter<usize>,
        advice_calls: Counter<usize>,
        fixed_calls: Counter<usize>,
        table_calls: Counter<usize>,
    }

    impl TestCircuit {
        fn new(value: Value<Fp>, pass: Pass) -> Self {
            Self {
                value,
                pass,
                region_calls: Counter::new(0),
                advice_calls: Counter::new(0),
                fixed_calls: Counter::new(0),
                table_calls: Counter::new(0),
            }
        }
    }

    impl Circuit<Fp> for TestCircuit {
        type Config = Config;
        type FloorPlanner = UnusedFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::new(Value::unknown(), self.pass)
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            Config {
                advice: meta.advice_column(),
                fixed: meta.fixed_column(),
                instance: meta.instance_column(),
                selector: meta.selector(),
                table: meta.lookup_table_column(),
            }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            // A cell has the value that its closure returned, if the pass ran it.
            let computed = |pass, value| {
                if self.pass == pass {
                    value
                } else {
                    Value::unknown()
                }
            };
            let first = layouter.namespace(|| "namespace").assign_region(
                || "first",
                |mut region| {
                    self.region_calls.set(self.region_calls.get() + 1);
                    let advice = region.assign_advice(
                        || "advice",
                        config.advice,
                        3,
                        || {
                            self.advice_calls.set(self.advice_calls.get() + 1);
                            self.value
                        },
                    )?;
                    let fixed = region.assign_fixed(
                        || "fixed",
                        config.fixed,
                        2,
                        || {
                            self.fixed_calls.set(self.fixed_calls.get() + 1);
                            self.value
                        },
                    )?;
                    assert_value_eq(advice.value().copied(), computed(Pass::Proving, self.value));
                    assert_value_eq(
                        fixed.value().copied(),
                        computed(Pass::KeyGeneration, self.value),
                    );
                    let constant = region.assign_advice_from_constant(
                        || "constant",
                        config.advice,
                        4,
                        Fp::from(7),
                    )?;
                    assert_value_eq(constant.value().copied(), Value::known(Fp::from(7)));
                    region.constrain_constant(advice.cell(), Fp::from(7))?;
                    region.constrain_equal(advice.cell(), constant.cell())?;
                    config.selector.enable(&mut region, 5)?;
                    config.selector.enable(&mut region, 5)?;
                    // Duplicate logical writes are sets, not physical assignments.
                    advice.copy_advice(|| "copy", &mut region, config.advice, 3)?;
                    Ok(advice)
                },
            )?;

            layouter.assign_table(
                || "table",
                |mut table| {
                    table.assign_cell(
                        || "table value",
                        config.table,
                        0,
                        || {
                            self.table_calls.set(self.table_calls.get() + 1);
                            self.value
                        },
                    )
                },
            )?;

            layouter.assign_region(
                || "instances",
                |mut region| {
                    let eleven = computed(Pass::Proving, Value::known(Fp::from(11)));
                    let zero = computed(Pass::Proving, Value::known(Fp::ZERO));
                    assert_value_eq(region.instance_value(config.instance, 0)?, eleven);
                    assert_value_eq(region.instance_value(config.instance, 1)?, zero);
                    let assigned = region.assign_advice_from_instance(
                        || "instance",
                        config.instance,
                        0,
                        config.advice,
                        8,
                    )?;
                    assert_value_eq(assigned.value().copied(), eleven);
                    let padding = region.assign_advice_from_instance(
                        || "padding",
                        config.instance,
                        1,
                        config.advice,
                        9,
                    )?;
                    assert_value_eq(padding.value().copied(), zero);
                    first.copy_advice(|| "cross-region copy", &mut region, config.advice, 0)?;
                    Ok(())
                },
            )?;
            layouter.constrain_instance(first.cell(), config.instance, 0)?;
            layouter.assign_region(|| "empty", |_region| Ok(()))
        }
    }

    #[test]
    fn collects_logical_requests_and_preserves_values() {
        for pass in [Pass::KeyGeneration, Pass::Proving] {
            for value in [Value::known(Fp::from(7)), Value::unknown()] {
                let mut meta = ConstraintSystem::default();
                let config = TestCircuit::configure(&mut meta);
                let circuit = TestCircuit::new(value, pass);
                let instance = [vec![Fp::from(11), Fp::ZERO]];
                let requests = collect_requests(&circuit, config.clone(), pass, |column, row| {
                    instance
                        .get(column.index())
                        .and_then(|column| column.get(row))
                        .copied()
                        .map(Value::known)
                        .ok_or(Error::BoundsFailure)
                })
                .unwrap();

                let key_generation = usize::from(pass == Pass::KeyGeneration);
                assert_eq!(circuit.region_calls.get(), 1);
                assert_eq!(circuit.advice_calls.get(), 1 - key_generation);
                assert_eq!(circuit.fixed_calls.get(), key_generation);
                assert_eq!(circuit.table_calls.get(), key_generation);
                let fixed_value = match pass {
                    Pass::KeyGeneration => value.into_option(),
                    Pass::Proving => None,
                };
                assert_eq!(
                    requests.regions(),
                    vec![
                        RegionFootprint {
                            name: "first".into(),
                            namespaces: vec!["namespace".into()],
                            cells: [
                                (config.advice.into(), 3),
                                (config.advice.into(), 4),
                                (config.fixed.into(), 2),
                            ]
                            .into_iter()
                            .collect(),
                            fixed: BTreeMap::from([((config.fixed, 2), fixed_value)]),
                            selectors: [(config.selector.0, 5)].into_iter().collect(),
                            references: [(config.advice.into(), 3), (config.advice.into(), 4)]
                                .into_iter()
                                .collect(),
                        },
                        RegionFootprint {
                            name: "instances".into(),
                            namespaces: vec![],
                            cells: [
                                (config.advice.into(), 0),
                                (config.advice.into(), 8),
                                (config.advice.into(), 9),
                            ]
                            .into_iter()
                            .collect(),
                            fixed: BTreeMap::new(),
                            selectors: BTreeSet::new(),
                            references: [(config.advice.into(), 0)].into_iter().collect(),
                        },
                        RegionFootprint::new("empty".into(), vec![]),
                    ],
                );
            }
        }
    }

    #[test]
    fn a_pass_runs_the_closures_that_its_use_of_the_circuit_runs() {
        struct CountingCircuit {
            closures: Counter<usize>,
            known: Counter<usize>,
        }

        impl CountingCircuit {
            fn value(&self) -> Value<Fp> {
                self.closures.set(self.closures.get() + 1);
                Value::known(Fp::ONE)
            }

            fn observe(&self, value: Value<&Fp>) {
                value.map(|_| self.known.set(self.known.get() + 1));
            }
        }

        impl Circuit<Fp> for CountingCircuit {
            type Config = Config;
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                unreachable!("the passes synthesize the circuit that they are given")
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                TestCircuit::configure(meta)
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "values",
                    |mut region| {
                        let advice =
                            region.assign_advice(|| "advice", config.advice, 1, || self.value())?;
                        self.observe(advice.value());
                        let fixed =
                            region.assign_fixed(|| "fixed", config.fixed, 2, || self.value())?;
                        self.observe(fixed.value());
                        self.observe(region.instance_value(config.instance, 0)?.as_ref());
                        let instance = region.assign_advice_from_instance(
                            || "instance",
                            config.instance,
                            0,
                            config.advice,
                            3,
                        )?;
                        self.observe(instance.value());
                        config.selector.enable(&mut region, 4)
                    },
                )?;
                layouter.assign_table(
                    || "table",
                    |mut table| table.assign_cell(|| "cell", config.table, 0, || self.value()),
                )
            }
        }

        let mut meta = ConstraintSystem::default();
        let config = CountingCircuit::configure(&mut meta);
        let circuit = || CountingCircuit {
            closures: Counter::new(0),
            known: Counter::new(0),
        };
        let footprint = |fixed_value| RegionFootprint {
            name: "values".into(),
            namespaces: vec![],
            cells: [
                (config.advice.into(), 1),
                (config.advice.into(), 3),
                (config.fixed.into(), 2),
            ]
            .into_iter()
            .collect(),
            fixed: BTreeMap::from([((config.fixed, 2), fixed_value)]),
            selectors: [(config.selector.0, 4)].into_iter().collect(),
            references: BTreeSet::new(),
        };

        // As key generation: the closures of the fixed cell and of the table cell
        // are run, and only the fixed cell has a value.
        let key_generation = circuit();
        let mut queries = vec![];
        let requests = collect_requests(
            &key_generation,
            config.clone(),
            Pass::KeyGeneration,
            |column, row| {
                queries.push((column, row));
                Ok(Value::known(Fp::ONE))
            },
        )
        .unwrap();
        assert_eq!(key_generation.closures.get(), 2);
        assert_eq!(key_generation.known.get(), 1);
        // The bounds of each instance query are still validated.
        assert_eq!(queries, vec![(config.instance, 0); 2]);
        assert!(matches!(
            collect_requests(&circuit(), config.clone(), Pass::KeyGeneration, |_, _| {
                Err(Error::BoundsFailure)
            }),
            Err(Error::BoundsFailure)
        ));
        assert_eq!(requests.regions(), vec![footprint(Some(Fp::ONE))]);

        // As proving: the closure of the advice cell is run, and the advice cell,
        // the instance cell, and the advice cell assigned from it have values.
        let proving = circuit();
        let requests = collect_requests(&proving, config.clone(), Pass::Proving, |_, _| {
            Ok(Value::known(Fp::ONE))
        })
        .unwrap();
        assert_eq!(proving.closures.get(), 1);
        assert_eq!(proving.known.get(), 3);
        assert_eq!(requests.regions(), vec![footprint(None)]);
    }

    #[test]
    fn records_every_assignment_of_each_table() {
        struct TablesCircuit {
            closures: Counter<usize>,
        }

        impl TablesCircuit {
            fn assign(
                &self,
                table: &mut Table<'_, Fp>,
                column: TableColumn,
                offset: usize,
            ) -> Result<(), Error> {
                table.assign_cell(
                    || "cell",
                    column,
                    offset,
                    || {
                        self.closures.set(self.closures.get() + 1);
                        Value::known(Fp::ONE)
                    },
                )
            }
        }

        impl Circuit<Fp> for TablesCircuit {
            type Config = [TableColumn; 2];
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                unreachable!("the passes synthesize the circuit that they are given")
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                [(); 2].map(|()| meta.lookup_table_column())
            }

            fn synthesize(
                &self,
                [first, second]: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_table(
                    || "repeats and skips",
                    |mut table| {
                        self.assign(&mut table, first, 0)?;
                        self.assign(&mut table, first, 0)?;
                        self.assign(&mut table, first, 3)?;
                        self.assign(&mut table, second, 1)
                    },
                )?;
                layouter.assign_region(|| "region", |_region| Ok(()))?;
                layouter.assign_table(|| "empty", |_table| Ok(()))?;
                let failed = layouter.assign_table(
                    || "shares a column and fails",
                    |mut table| {
                        self.assign(&mut table, second, 0)?;
                        Err(Error::Synthesis)
                    },
                );
                assert!(matches!(failed, Err(Error::Synthesis)));
                Ok(())
            }
        }

        let mut meta = ConstraintSystem::default();
        let [first, second] = TablesCircuit::configure(&mut meta);
        let expected = vec![
            TableFootprint {
                name: "repeats and skips".into(),
                cells: BTreeMap::from([((first, 0), 2), ((first, 3), 1), ((second, 1), 1)]),
            },
            TableFootprint {
                name: "empty".into(),
                cells: BTreeMap::new(),
            },
            TableFootprint {
                name: "shares a column and fails".into(),
                cells: BTreeMap::from([((second, 0), 1)]),
            },
        ];

        let key_generation = TablesCircuit {
            closures: Counter::new(0),
        };
        let requests = collect_requests(
            &key_generation,
            [first, second],
            Pass::KeyGeneration,
            |_, _| Err(Error::BoundsFailure),
        )
        .unwrap();
        assert_eq!(key_generation.closures.get(), 5);
        assert_eq!(requests.tables(), expected);

        let proving = TablesCircuit {
            closures: Counter::new(0),
        };
        let requests = collect_requests(&proving, [first, second], Pass::Proving, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        assert_eq!(proving.closures.get(), 0);
        assert_eq!(requests.tables(), expected);
    }

    #[test]
    fn instance_queries_check_matrix_bounds() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let other_instance = meta.instance_column();
        let mut footprint = RegionFootprint::<Fp>::new("bounds".into(), vec![]);
        for values in [vec![], vec![vec![Value::known(Fp::ZERO)]]] {
            let mut query = |column: Column<Instance>, row| {
                values
                    .get(column.index())
                    .and_then(|column| column.get(row))
                    .copied()
                    .ok_or(Error::BoundsFailure)
            };
            let mut region = FootprintRegion {
                index: 0.into(),
                footprint: &mut footprint,
                instance_value: &mut query,
                pass: Pass::Proving,
                replaced: &[],
                unusable_offsets: BTreeSet::new(),
                #[cfg(feature = "unstable-binary-circuits")]
                segments: &mut Segments::new(false),
                record: None,
            };
            if values.is_empty() {
                assert!(matches!(
                    region.instance_value(instance, 0),
                    Err(Error::BoundsFailure)
                ));
            } else {
                assert_value_eq(
                    region.instance_value(instance, 0).unwrap(),
                    Value::known(Fp::ZERO),
                );
            }
            for (column, row) in [(instance, 1), (other_instance, 0)] {
                assert!(matches!(
                    region.instance_value(column, row),
                    Err(Error::BoundsFailure)
                ));
            }
        }
        assert!(footprint.cells.is_empty());
        assert!(footprint.references.is_empty());
    }

    #[test]
    fn instance_callback_preserves_unknown_values_and_errors() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let advice = meta.advice_column();
        let mut footprint = RegionFootprint::<Fp>::new("unknown instance".into(), vec![]);
        let mut calls = 0;
        let mut query = |column, row| {
            calls += 1;
            assert_eq!(column, instance);
            match row {
                0 => Ok(Value::unknown()),
                _ => Err(Error::Synthesis),
            }
        };
        let mut region = FootprintRegion {
            index: 0.into(),
            footprint: &mut footprint,
            instance_value: &mut query,
            pass: Pass::Proving,
            replaced: &[],
            unusable_offsets: BTreeSet::new(),
            #[cfg(feature = "unstable-binary-circuits")]
            segments: &mut Segments::new(false),
            record: None,
        };
        assert_value_eq(
            region.instance_value(instance, 0).unwrap(),
            Value::unknown(),
        );
        let (_, value) = region
            .assign_advice_from_instance(
                &|| Box::new("unknown") as Box<dyn CellAnnotation>,
                instance,
                0,
                advice,
                2,
            )
            .unwrap();
        assert_value_eq(value, Value::unknown());
        assert!(matches!(
            region.assign_advice_from_instance(
                &|| Box::new("error") as Box<dyn CellAnnotation>,
                instance,
                1,
                advice,
                3,
            ),
            Err(Error::Synthesis)
        ));
        assert_eq!(calls, 3);
        assert_eq!(footprint.cells, [(advice.into(), 2)].into_iter().collect());
    }

    #[test]
    fn local_references_are_required_but_not_assigned() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let advice = meta.advice_column();
        let external = meta.advice_column();
        let mut footprint = RegionFootprint::<Fp>::new("references".into(), vec![]);
        let mut region = FootprintRegion {
            index: 1.into(),
            footprint: &mut footprint,
            instance_value: &mut |_, _| Err(Error::BoundsFailure),
            pass: Pass::Proving,
            replaced: &[],
            unusable_offsets: BTreeSet::new(),
            #[cfg(feature = "unstable-binary-circuits")]
            segments: &mut Segments::new(false),
            record: None,
        };
        let assigned =
            region.record_assignment(|| AssignmentKind::Advice, advice.into(), 0, &|| {
                Box::new("") as Box<dyn CellAnnotation>
            });
        // A cell handle can refer to a local endpoint without assigning it here.
        // Change copies of an existing handle, keeping construction in the recorder.
        let mut local = assigned;
        local.row_offset = 7;
        let mut foreign = assigned;
        foreign.region_index = 0.into();
        foreign.row_offset = 20;
        foreign.column = external.into();
        region.constrain_equal(local, foreign).unwrap();
        let mut constant = local;
        constant.row_offset = 8;
        region.constrain_constant(constant, Fp::ONE.into()).unwrap();
        region.constrain_constant(foreign, Fp::ONE.into()).unwrap();
        let mut source = local;
        source.row_offset = 9;
        region
            .assign_advice(
                &|| Box::new("local copy") as Box<dyn CellAnnotation>,
                advice,
                1,
                &mut || Value::unknown(),
                Some(source),
            )
            .unwrap();
        region
            .assign_advice(
                &|| Box::new("foreign copy") as Box<dyn CellAnnotation>,
                advice,
                2,
                &mut || Value::unknown(),
                Some(foreign),
            )
            .unwrap();
        assert_eq!(
            footprint.cells,
            [(advice.into(), 0), (advice.into(), 1), (advice.into(), 2)]
                .into_iter()
                .collect()
        );
        assert_eq!(
            footprint.references,
            [(advice.into(), 7), (advice.into(), 8), (advice.into(), 9)]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn unconditional_gate_reads_and_local_references_do_not_extend_extent() {
        struct HeightCircuit;

        impl Circuit<Fp> for HeightCircuit {
            type Config = (Column<Advice>, Column<Advice>, Selector);
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let written = meta.advice_column();
                let queried = meta.advice_column();
                let selector = meta.selector();
                meta.create_gate("unconditional rotated read", |meta| {
                    vec![meta.query_advice(queried, Rotation(2))]
                });
                (written, queried, selector)
            }

            fn synthesize(
                &self,
                (written, _, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(|| "empty", |_| Ok(()))?;
                layouter.assign_region(
                    || "write with leading and interior gaps",
                    |mut region| {
                        let cell = region.assign_advice(
                            || "last write",
                            written,
                            3,
                            || Value::known(Fp::ZERO),
                        )?;
                        let mut reference = cell.cell();
                        reference.row_offset = 20;
                        region.constrain_constant(reference, Fp::ZERO)
                    },
                )?;
                layouter.assign_region(
                    || "selector only",
                    |mut region| selector.enable(&mut region, 5),
                )
            }
        }

        let mut meta = ConstraintSystem::default();
        let config = HeightCircuit::configure(&mut meta);
        let requests = collect_requests(&HeightCircuit, config, Pass::KeyGeneration, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let (footprints, reads) = (requests.regions(), requests.reads(&meta));
        let (written, queried, selector) = config;
        assert!(reads[0].required.is_empty());
        assert_eq!(
            footprints[1].cells,
            [(written.into(), 3)].into_iter().collect()
        );
        assert_eq!(
            footprints[1].references,
            BTreeSet::from([(written.into(), 20)])
        );
        assert_eq!(
            reads[1].required,
            (2..6).map(|offset| (queried.into(), offset)).collect()
        );
        assert!(footprints[2].cells.is_empty());
        assert_eq!(
            footprints[2].selectors,
            [(selector.0, 5)].into_iter().collect()
        );
        assert_eq!(
            reads[2].required,
            (2..8).map(|offset| (queried.into(), offset)).collect()
        );
    }

    #[test]
    fn selector_reads_extend_gate_evaluation_beyond_the_last_event() {
        struct ForwardCircuit;

        impl Circuit<Fp> for ForwardCircuit {
            type Config = (Column<Advice>, Column<Advice>, Column<Advice>, Selector);
            type FloorPlanner = UnusedFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let anchored = meta.advice_column();
                let off_pattern = meta.advice_column();
                let ungated = meta.advice_column();
                let selector = meta.complex_selector();
                meta.create_gate("selector-anchored forward read", |meta| {
                    vec![meta.query_selector(selector) * meta.query_advice(anchored, Rotation(3))]
                });
                meta.create_gate("reads throughout the forward extent", |meta| {
                    vec![
                        (crate::plonk::Expression::Constant(Fp::ONE)
                            - meta.query_selector(selector))
                            * meta.query_advice(off_pattern, Rotation::cur()),
                        meta.query_advice(ungated, Rotation(2)),
                    ]
                });
                (anchored, off_pattern, ungated, selector)
            }

            fn synthesize(
                &self,
                (anchored, _, _, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "forward read after final event",
                    |mut region| {
                        region.assign_advice(
                            || "anchor",
                            anchored,
                            2,
                            || Value::known(Fp::ZERO),
                        )?;
                        selector.enable(&mut region, 2)
                    },
                )
            }
        }

        let mut meta = ConstraintSystem::default();
        let config = ForwardCircuit::configure(&mut meta);
        let (anchored, off_pattern, ungated, selector) = config;
        let requests = collect_requests(&ForwardCircuit, config, Pass::KeyGeneration, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let footprint = &requests.regions()[0];
        assert_eq!(footprint.cells, BTreeSet::from([(anchored.into(), 2)]));
        assert_eq!(footprint.selectors, BTreeSet::from([(selector.0, 2)]));
        assert_eq!(
            requests.reads(&meta)[0].required,
            [(anchored.into(), 5)]
                .into_iter()
                .chain([0, 1, 3, 4, 5].map(|row| (off_pattern.into(), row)))
                .chain((2..=7).map(|row| (ungated.into(), row)))
                .collect()
        );
    }

    #[test]
    fn propagates_synthesis_and_table_errors() {
        struct FailingCircuit(bool);

        impl Circuit<Fp> for FailingCircuit {
            type Config = ();
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self(self.0)
            }

            fn configure(_meta: &mut ConstraintSystem<Fp>) -> Self::Config {}

            fn synthesize(
                &self,
                _config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                if self.0 {
                    layouter.assign_table(|| "failure", |_table| Err(Error::Synthesis))
                } else {
                    layouter.assign_region(|| "failure", |_region| Err(Error::Synthesis))
                }
            }
        }

        for table in [false, true] {
            assert!(matches!(
                collect_requests(&FailingCircuit(table), (), Pass::KeyGeneration, |_, _| {
                    Err(Error::BoundsFailure)
                }),
                Err(Error::Synthesis)
            ));
        }
    }
}
