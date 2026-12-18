//! Records logical region footprints without placing regions in the circuit.
//!
//! Advice and fixed assignments add local cells; enabling a selector records its
//! local offset. Copies also require their source when it belongs to the current
//! region, as do local endpoints of equality and constant constraints. References
//! to other regions never allocate or claim local cells. Instance queries, global
//! instance constraints, constant placement, and table assignments do not add
//! local cells. Assignment and table closures still run, preserving their values
//! and errors.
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
//! Only fixed cells are zero when they are not assigned. An advice cell that a
//! region does not assign is never taken to be zero, because the prover fills it
//! as it likes: a gate that reads one is reported, whatever value it would hold.
//!
//! Production evaluation runs after placement, where the values that a region
//! assigned are read. Placement requires one complete translated
//! assignment/selector signature, supported by advice cell metadata or the recorded
//! region/table order. Identical unanchored signatures, empty regions, and custom
//! planners whose physical events do not match are deliberately left unmapped. The
//! fixed cells that such a region assigns are known only in a column that is
//! uniform across the entire domain, which can conservatively retain reads.
//! The verifier uses reads attributable to this region to check advice assignments.
//! Instance and fixed-column assignments are checked separately.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use ff::Field;

use super::{
    layouter::RegionLayouter, Cell, CellAnnotation, Layouter, NamespaceAnnotation, Region,
    RegionAnnotation, RegionIndex, SelectorAnnotation, Table, TableLayouter, Value,
};
use crate::plonk::{
    Advice, Any, Assigned, Circuit, Column, ConstraintSystem, Error, Fixed, Instance, Selector,
    TableColumn,
};

mod gates;
pub(crate) mod record;

pub(crate) use gates::{Constraint, ConstraintRead};
use record::{
    annotation_name, AssignmentKind, LayoutRecord, RecordedAssignment, RecordedConstraint,
    RecordedInstanceConstraint, RecordedInstanceValue, RecordedNamespace, RecordedRegion,
    RecordedSelector, RecordedTable, RecordedTableCell, RecordedValue,
};

/// Logical footprint and attributable advice reads, kept separate from shape equality.
#[derive(Debug)]
pub(crate) struct RegionAdviceReads {
    pub(crate) reads: BTreeSet<ConstraintRead>,
}

/// A region's assignments, selectors, and required reads, at relative offsets.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RegionFootprint {
    pub(crate) name: String,
    /// Cells assigned in this region, excluding references to existing cells.
    pub(crate) cells: BTreeSet<(Column<Any>, usize)>,
    pub(crate) selectors: BTreeSet<(usize, usize)>,
    /// Gate reads and local reference endpoints; negative rotations are retained.
    pub(crate) required: BTreeSet<(Column<Any>, i64)>,
}

/// Logical requests, before gate reads have been evaluated.
pub(crate) struct RegionRequests {
    regions: Vec<RegionFootprint>,
    /// Region and table calls in synthesis order. Tables do not receive a region index.
    assignments: Vec<(String, Option<usize>)>,
}

/// Physical events before selector compression, including regions used for tables.
pub(crate) struct RegionPlacement {
    pub(crate) name: String,
    pub(crate) cells: BTreeSet<(Column<Any>, usize)>,
    pub(crate) selectors: BTreeSet<(usize, usize)>,
    /// Logical region indices and origins supplied with advice assignments. An invalid
    /// translation is retained as `None`, rather than silently dropping its evidence.
    pub(crate) advice_origins: BTreeSet<(usize, Option<usize>)>,
}

/// Read opaque cell metadata here, without adding public accessors to `Cell`.
pub(crate) fn advice_origin(cell: Cell, row: usize) -> (usize, Option<usize>) {
    (*cell.region_index, row.checked_sub(cell.row_offset))
}

impl RegionRequests {
    /// Finish only after physical synthesis has finalized the fixed columns, and before
    /// selector compression. `fixed_value` is asked only for the fixed cells that the
    /// region assigned, and unknown placement must remain unknown to it.
    pub(crate) fn finish<F: Field>(
        mut self,
        cs: &ConstraintSystem<F>,
        placements: &[RegionPlacement],
        mut fixed_value: impl FnMut(Option<usize>, Column<Fixed>, i64) -> Option<F>,
    ) -> Result<(Vec<RegionFootprint>, Vec<RegionAdviceReads>), Error> {
        let origins = self.origins(placements);
        let mut advice_reads = Vec::with_capacity(self.regions.len());
        for (region, origin) in self.regions.iter_mut().zip(origins) {
            let height = region_height(region)?;
            let cells = &region.cells;
            let (required, reads) = gates::required_cells_with_provenance(
                cs,
                &region.selectors,
                height,
                // A region's fixed cells are its own. One that it did not assign is
                // zero, whatever a layout puts at that row.
                |column, row| {
                    let assigned = usize::try_from(row)
                        .is_ok_and(|offset| cells.contains(&(column.into(), offset)));
                    if assigned {
                        fixed_value(origin, column, row)
                    } else {
                        Some(F::ZERO)
                    }
                },
                cells,
            );
            region.required.extend(required);
            advice_reads.push(RegionAdviceReads { reads });
        }
        Ok((self.regions, advice_reads))
    }

    fn origins(&self, placements: &[RegionPlacement]) -> Vec<Option<usize>> {
        // Order is supporting evidence, not a way to disambiguate identical signatures.
        // In particular, tables must not shift the indices of later logical regions.
        let same_order = self.assignments.len() == placements.len()
            && self
                .assignments
                .iter()
                .zip(placements)
                .all(|((name, _), placed)| name == &placed.name);
        self.regions
            .iter()
            .enumerate()
            .map(|(index, region)| {
                let mut candidates = placements.iter().enumerate().filter_map(|(i, placed)| {
                    let origin = translated_origin(region, placed)?;
                    let anchored = !placed.advice_origins.is_empty();
                    if anchored
                        && (placed.advice_origins.len() != 1
                            || !placed.advice_origins.contains(&(index, Some(origin))))
                    {
                        return None;
                    }
                    Some((i, origin, anchored))
                });
                let (physical, origin, anchored) = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                if anchored || (same_order && self.assignments[physical].1 == Some(index)) {
                    Some(origin)
                } else {
                    None
                }
            })
            .collect()
    }
}

/// Require one translation of the complete assignment and raw-selector signatures.
/// The earliest assigned row is not the origin when a region has leading holes.
fn translated_origin(region: &RegionFootprint, placed: &RegionPlacement) -> Option<usize> {
    if region.name != placed.name
        || region.cells.len() != placed.cells.len()
        || region.selectors.len() != placed.selectors.len()
    {
        return None;
    }
    let origin = if let Some(&(column, offset)) = region.cells.iter().next() {
        let &(physical_column, row) = placed.cells.iter().next()?;
        if column != physical_column {
            return None;
        }
        row.checked_sub(offset)?
    } else {
        let &(selector, offset) = region.selectors.iter().next()?;
        let &(physical_selector, row) = placed.selectors.iter().next()?;
        if selector != physical_selector {
            return None;
        }
        row.checked_sub(offset)?
    };
    let cells_match = region.cells.iter().all(|&(column, offset)| {
        origin
            .checked_add(offset)
            .is_some_and(|row| placed.cells.contains(&(column, row)))
    });
    let selectors_match = region.selectors.iter().all(|&(selector, offset)| {
        origin
            .checked_add(offset)
            .is_some_and(|row| placed.selectors.contains(&(selector, row)))
    });
    (cells_match && selectors_match).then_some(origin)
}

fn region_height(region: &RegionFootprint) -> Result<usize, Error> {
    // Include leading and interior gaps. Gate reads extend this once; local references
    // do not extend it, and fixed-value availability does not change the initial extent.
    region
        .cells
        .iter()
        .map(|&(_, offset)| offset)
        .chain(region.selectors.iter().map(|&(_, offset)| offset))
        .max()
        .map(|offset| offset.checked_add(1).ok_or(Error::BoundsFailure))
        .transpose()
        .map(|height| height.unwrap_or(0))
}

/// The advice cells that gates and the inputs of lookups read in a recorded region
/// without the region assigning them.
///
/// A read counts when its term survives the selectors the region enables and the
/// fixed values it assigns, and the region's own selectors or fixed assignments
/// anchor it. A fixed cell the region did not assign is zero, as it is for the
/// region's footprint. Reads before the region's first offset are left to the
/// caller.
pub(crate) fn unassigned_advice_reads<F: Field>(
    cs: &ConstraintSystem<F>,
    region: &RecordedRegion<F>,
) -> Result<Vec<ConstraintRead>, Error> {
    let mut fixed = BTreeMap::new();
    let footprint = RegionFootprint {
        name: region.name.clone(),
        cells: region
            .assignments
            .iter()
            .map(|assignment| {
                let cell = assignment.cell;
                if let AssignmentKind::Fixed(value) = assignment.kind {
                    // A later assignment to a fixed cell replaces an earlier one.
                    fixed.insert((cell.column.index(), cell.row_offset), value);
                }
                (cell.column, cell.row_offset)
            })
            .collect(),
        selectors: region
            .selectors
            .iter()
            .map(|activation| (activation.selector, activation.offset))
            .collect(),
        required: BTreeSet::new(),
    };
    let (_, reads) = gates::required_cells_with_provenance(
        cs,
        &footprint.selectors,
        region_height(&footprint)?,
        |column, row| {
            let assigned = usize::try_from(row)
                .ok()
                .and_then(|offset| fixed.get(&(column.index(), offset)));
            match assigned {
                Some(value) => *value,
                None => Some(F::ZERO),
            }
        },
        &footprint.cells,
    );
    Ok(reads
        .into_iter()
        .filter(|read| {
            read.column.column_type() == &Any::Advice
                && usize::try_from(read.cell_offset)
                    .is_ok_and(|offset| !footprint.cells.contains(&(read.column, offset)))
        })
        .collect())
}

/// Synthesizes directly, preserving region/table order and known or unknown witnesses.
/// `instance_value` supplies instance witnesses and validates their bounds. This pass
/// does not evaluate gates, place regions, or invoke the circuit's floor planner.
pub(crate) fn collect_requests<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    mut instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<RegionRequests, Error> {
    let mut requests = RegionRequests {
        regions: vec![],
        assignments: vec![],
    };
    let layouter = FootprintLayouter {
        regions: &mut requests.regions,
        assignments: &mut requests.assignments,
        instance_value: &mut instance_value,
        record: None,
        namespaces: vec![],
        namespaces_entered: 0,
    };
    circuit.synthesize(config, layouter)?;
    Ok(requests)
}

/// Synthesizes as [`collect_requests`] does, and also keeps the annotated layout.
///
/// Annotations are only evaluated on this path, so [`collect_requests`] never pays
/// for them.
pub(crate) fn collect_record<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    mut instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<(RegionRequests, LayoutRecord<F>), Error> {
    let mut requests = RegionRequests {
        regions: vec![],
        assignments: vec![],
    };
    let mut record = LayoutRecord::default();
    let layouter = FootprintLayouter {
        regions: &mut requests.regions,
        assignments: &mut requests.assignments,
        instance_value: &mut instance_value,
        record: Some(&mut record),
        namespaces: vec![],
        namespaces_entered: 0,
    };
    circuit.synthesize(config, layouter)?;
    Ok((requests, record))
}

/// Conservative, placement-independent collection retained for tests. All fixed cell
/// values are unknown; production code finishes captured requests after placement.
#[cfg(test)]
fn collect<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    cs: &ConstraintSystem<F>,
    instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<Vec<RegionFootprint>, Error> {
    let mut requests = collect_requests(circuit, config, instance_value)?;
    for region in &mut requests.regions {
        region.required.extend(gates::required_cells(
            cs,
            &region.selectors,
            region_height(region)?,
        ));
    }
    Ok(requests.regions)
}

struct FootprintLayouter<'a, F: Field> {
    regions: &'a mut Vec<RegionFootprint>,
    assignments: &'a mut Vec<(String, Option<usize>)>,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
    /// The annotated layout, when the caller asked for it.
    record: Option<&'a mut LayoutRecord<F>>,
    /// The namespace stack, maintained only while recording the annotated layout.
    namespaces: Vec<RecordedNamespace>,
    /// The number of namespaces entered so far while recording the annotated layout.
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
        let mut footprint = RegionFootprint {
            name: name().as_str().to_string(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        self.assignments
            .push((footprint.name.clone(), Some(self.regions.len())));
        let index: RegionIndex = self.regions.len().into();
        let mut recorded = self.record.is_some().then(|| RecordedRegion {
            index,
            name: footprint.name.clone(),
            namespaces: self.namespaces.clone(),
            assignments: vec![],
            selectors: vec![],
            constraints: vec![],
        });
        let mut region = FootprintRegion {
            index,
            footprint: &mut footprint,
            instance_value: &mut *self.instance_value,
            record: recorded.as_mut(),
        };
        let result = assignment((&mut region as &mut dyn RegionLayouter<F>).into())?;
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
        // Keep tables in placement order without allocating a logical region index.
        let name = name().as_str().to_string();
        let mut recorded = self.record.is_some().then(|| RecordedTable {
            name: name.clone(),
            namespaces: self.namespaces.clone(),
            cells: vec![],
        });
        self.assignments.push((name, None));
        // Tables are external to region footprints, but their closures still run
        // once so that synthesis observes their effects and errors.
        let mut table = FootprintTable {
            record: recorded.as_mut(),
        };
        assignment((&mut table as &mut dyn TableLayouter<F>).into())?;
        if let (Some(record), Some(recorded)) = (self.record.as_deref_mut(), recorded) {
            record.tables.push(recorded);
        }
        Ok(())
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
        if self.record.is_some() {
            let annotation = name_fn();
            self.namespaces.push(RecordedNamespace {
                entry: self.namespaces_entered,
                name: annotation.as_str().to_owned(),
                component: annotation.component().cloned(),
            });
            self.namespaces_entered += 1;
        }
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {
        self.namespaces.pop();
    }
}

struct FootprintRegion<'a, F: Field> {
    index: RegionIndex,
    footprint: &'a mut RegionFootprint,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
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
    fn record_assignment<'ann>(
        &mut self,
        kind: impl FnOnce() -> AssignmentKind<F>,
        column: Column<Any>,
        offset: usize,
        annotation: &dyn Fn() -> Box<dyn CellAnnotation + 'ann>,
        copied_from: Option<Cell>,
        has_witness: bool,
    ) -> Cell {
        self.footprint.cells.insert((column, offset));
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
                copied_from,
                has_witness,
            });
        }
        cell
    }

    fn require_local(&mut self, cell: Cell) -> Result<(), Error> {
        if *cell.region_index == *self.index {
            let offset = i64::try_from(cell.row_offset).map_err(|_| Error::BoundsFailure)?;
            self.footprint.required.insert((cell.column, offset));
        }
        Ok(())
    }
}

impl<F: Field> RegionLayouter<F> for FootprintRegion<'_, F> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        self.footprint.selectors.insert((selector.0, offset));
        if let Some(record) = self.record.as_deref_mut() {
            record.selectors.push(RecordedSelector {
                selector: selector.0,
                offset,
                name: annotation_name(annotation().as_str()),
            });
        }
        Ok(())
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        // Region retains the original value when this closure is evaluated.
        let has_witness = to().into_option().is_some();
        if let Some(source) = copied_from {
            self.require_local(source)?;
        }
        Ok(self.record_assignment(
            || AssignmentKind::Advice,
            column.into(),
            offset,
            annotation,
            copied_from,
            has_witness,
        ))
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
            None,
            true,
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
        let has_witness = value.into_option().is_some();
        let cell = self.record_assignment(
            || AssignmentKind::AdviceFromInstance {
                column: instance.index(),
                row,
            },
            advice.into(),
            offset,
            annotation,
            None,
            has_witness,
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

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        let value = to().into_option();
        let has_witness = value.is_some();
        Ok(self.record_assignment(
            || AssignmentKind::Fixed(value.map(Assigned::evaluate)),
            column.into(),
            offset,
            annotation,
            None,
            has_witness,
        ))
    }

    fn constrain_constant(&mut self, cell: Cell, constant: Assigned<F>) -> Result<(), Error> {
        self.require_local(cell)?;
        if let Some(record) = self.record.as_deref_mut() {
            record
                .constraints
                .push(RecordedConstraint::Constant(cell, constant.evaluate()));
        }
        Ok(())
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.require_local(left)?;
        self.require_local(right)?;
        if let Some(record) = self.record.as_deref_mut() {
            record
                .constraints
                .push(RecordedConstraint::Equal(left, right));
        }
        Ok(())
    }
}

struct FootprintTable<'a, F> {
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
        let value = to().into_option();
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

    #[test]
    fn placement_matching_preserves_holes_tables_and_raw_selectors() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let fixed = cs.fixed_column();
        let selector = cs.selector();
        let requests = RegionRequests {
            regions: vec![
                RegionFootprint {
                    name: "fixed only".into(),
                    cells: BTreeSet::from([(fixed.into(), 3)]),
                    selectors: BTreeSet::new(),
                    required: BTreeSet::new(),
                },
                RegionFootprint {
                    name: "selector only".into(),
                    cells: BTreeSet::new(),
                    selectors: BTreeSet::from([(selector.0, 4)]),
                    required: BTreeSet::new(),
                },
            ],
            assignments: vec![
                ("table".into(), None),
                ("fixed only".into(), Some(0)),
                ("selector only".into(), Some(1)),
            ],
        };
        let mut placements = vec![
            RegionPlacement {
                name: "table".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "fixed only".into(),
                cells: BTreeSet::from([(fixed.into(), 13)]),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "selector only".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::from([(selector.0, 24)]),
                advice_origins: BTreeSet::new(),
            },
        ];
        assert_eq!(requests.origins(&placements), vec![Some(10), Some(20)]);
        // No guessed pairing after an unrecorded physical region is inserted.
        placements.insert(
            0,
            RegionPlacement {
                name: "planner region".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
        );
        assert_eq!(requests.origins(&placements), vec![None, None]);
    }

    #[test]
    fn ambiguous_placement_is_unknown_until_advice_metadata_disambiguates_it() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let advice = cs.advice_column();
        let selector = cs.selector();
        let requests = RegionRequests {
            regions: (0..2)
                .map(|_| RegionFootprint {
                    name: "repeated".into(),
                    cells: BTreeSet::from([(advice.into(), 2)]),
                    selectors: BTreeSet::from([(selector.0, 3)]),
                    required: BTreeSet::new(),
                })
                .collect(),
            assignments: vec![("repeated".into(), Some(0)), ("repeated".into(), Some(1))],
        };
        let mut placements = [7, 12].map(|origin| RegionPlacement {
            name: "repeated".into(),
            cells: BTreeSet::from([(advice.into(), origin + 2)]),
            selectors: BTreeSet::from([(selector.0, origin + 3)]),
            advice_origins: BTreeSet::new(),
        });
        assert_eq!(requests.origins(&placements), vec![None, None]);
        for (index, placed) in placements.iter_mut().enumerate() {
            placed.advice_origins.insert((index, Some([7, 12][index])));
        }
        assert_eq!(requests.origins(&placements), vec![Some(7), Some(12)]);
        // Even matching advice metadata cannot excuse a mismatched raw selector.
        placements[0].selectors = BTreeSet::from([(selector.0, 11)]);
        assert_eq!(requests.origins(&placements), vec![None, Some(12)]);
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
        region_calls: Counter<usize>,
        advice_calls: Counter<usize>,
        fixed_calls: Counter<usize>,
        table_calls: Counter<usize>,
    }

    impl TestCircuit {
        fn new(value: Value<Fp>) -> Self {
            Self {
                value,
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
            Self::new(Value::unknown())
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
                    assert_value_eq(advice.value().copied(), self.value);
                    assert_value_eq(fixed.value().copied(), self.value);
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
                    assert_value_eq(
                        region.instance_value(config.instance, 0)?,
                        Value::known(Fp::from(11)),
                    );
                    assert_value_eq(
                        region.instance_value(config.instance, 1)?,
                        Value::known(Fp::ZERO),
                    );
                    let assigned = region.assign_advice_from_instance(
                        || "instance",
                        config.instance,
                        0,
                        config.advice,
                        8,
                    )?;
                    assert_value_eq(assigned.value().copied(), Value::known(Fp::from(11)));
                    let padding = region.assign_advice_from_instance(
                        || "padding",
                        config.instance,
                        1,
                        config.advice,
                        9,
                    )?;
                    assert_value_eq(padding.value().copied(), Value::known(Fp::ZERO));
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
        for value in [Value::known(Fp::from(7)), Value::unknown()] {
            let mut meta = ConstraintSystem::default();
            let config = TestCircuit::configure(&mut meta);
            let circuit = TestCircuit::new(value);
            let instance = [vec![Fp::from(11), Fp::ZERO]];
            let footprints = collect(&circuit, config.clone(), &meta, |column, row| {
                instance
                    .get(column.index())
                    .and_then(|column| column.get(row))
                    .copied()
                    .map(Value::known)
                    .ok_or(Error::BoundsFailure)
            })
            .unwrap();

            assert_eq!(circuit.region_calls.get(), 1);
            assert_eq!(circuit.advice_calls.get(), 1);
            assert_eq!(circuit.fixed_calls.get(), 1);
            assert_eq!(circuit.table_calls.get(), 1);
            assert_eq!(
                footprints,
                vec![
                    RegionFootprint {
                        name: "first".into(),
                        cells: [
                            (config.advice.into(), 3),
                            (config.advice.into(), 4),
                            (config.fixed.into(), 2),
                        ]
                        .into_iter()
                        .collect(),
                        selectors: [(config.selector.0, 5)].into_iter().collect(),
                        required: [(config.advice.into(), 3), (config.advice.into(), 4)]
                            .into_iter()
                            .collect(),
                    },
                    RegionFootprint {
                        name: "instances".into(),
                        cells: [
                            (config.advice.into(), 0),
                            (config.advice.into(), 8),
                            (config.advice.into(), 9),
                        ]
                        .into_iter()
                        .collect(),
                        selectors: BTreeSet::new(),
                        required: [(config.advice.into(), 0)].into_iter().collect(),
                    },
                    RegionFootprint {
                        name: "empty".into(),
                        cells: BTreeSet::new(),
                        selectors: BTreeSet::new(),
                        required: BTreeSet::new(),
                    },
                ],
            );
        }
    }

    #[test]
    fn instance_queries_check_matrix_bounds() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let other_instance = meta.instance_column();
        let mut footprint = RegionFootprint {
            name: "bounds".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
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
        assert!(footprint.required.is_empty());
    }

    #[test]
    fn instance_callback_preserves_unknown_values_and_errors() {
        let mut meta = ConstraintSystem::<Fp>::default();
        let instance = meta.instance_column();
        let advice = meta.advice_column();
        let mut footprint = RegionFootprint {
            name: "unknown instance".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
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
        let mut footprint = RegionFootprint {
            name: "references".into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        let mut region = FootprintRegion {
            index: 1.into(),
            footprint: &mut footprint,
            instance_value: &mut |_, _| Err(Error::BoundsFailure),
            record: None,
        };
        let assigned = region.record_assignment(
            || AssignmentKind::Advice,
            advice.into(),
            0,
            &|| Box::new("") as Box<dyn CellAnnotation>,
            None,
            false,
        );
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
            footprint.required,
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
        let footprints = collect(&HeightCircuit, config, &meta, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let (written, queried, selector) = config;
        assert!(footprints[0].required.is_empty());
        assert_eq!(
            footprints[1].cells,
            [(written.into(), 3)].into_iter().collect()
        );
        assert_eq!(
            footprints[1].required,
            (2..6)
                .map(|offset| (queried.into(), offset))
                .chain([(written.into(), 20)])
                .collect()
        );
        assert!(footprints[2].cells.is_empty());
        assert_eq!(
            footprints[2].selectors,
            [(selector.0, 5)].into_iter().collect()
        );
        assert_eq!(
            footprints[2].required,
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
        let footprints = collect(&ForwardCircuit, config, &meta, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        let footprint = &footprints[0];
        assert_eq!(footprint.cells, BTreeSet::from([(anchored.into(), 2)]));
        assert_eq!(footprint.selectors, BTreeSet::from([(selector.0, 2)]));
        assert_eq!(
            footprint.required,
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
                collect(
                    &FailingCircuit(table),
                    (),
                    &ConstraintSystem::default(),
                    |_, _| Err(Error::BoundsFailure)
                ),
                Err(Error::Synthesis)
            ));
        }
    }
}
