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
//! There are two kinds of pass. One computes values: assignment and table closures
//! run, preserving their values and errors, and instance cells have their values.
//! The other computes no value: the closure of an assignment is not run, and the
//! value of an instance cell is unknown. A floor planner may measure a region the
//! second way before it places it, as `RegionShape` does, and then assign the region
//! with its values in the cells that it measured. Key generation computes no advice
//! or instance value, and proving computes no fixed value. The cells that a region
//! assigns and the selectors that it enables must therefore be the same in both
//! kinds of pass, whatever any floor planner does with them.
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

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use ff::Field;

use super::{
    layouter::RegionLayouter, Cell, Layouter, Region, RegionIndex, Table, TableLayouter, Value,
};
use crate::plonk::{
    Advice, Any, Assigned, Circuit, Column, ConstraintSystem, Error, Fixed, Instance, Selector,
    TableColumn,
};

mod gates;

pub(crate) use gates::{Constraint, ConstraintRead};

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

/// The cells that one `assign_table` call assigns, at the offsets of its table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableFootprint {
    pub(crate) name: String,
    /// The number of times that the call assigns each offset of each table column.
    pub(crate) cells: BTreeMap<(TableColumn, usize), usize>,
}

/// Logical requests, before gate reads have been evaluated.
#[derive(Default)]
pub(crate) struct RegionRequests {
    regions: Vec<RegionFootprint>,
    /// One footprint for each `assign_table` call, in synthesis order.
    tables: Vec<TableFootprint>,
    /// Region and table calls in synthesis order. Tables do not receive a region index.
    assignments: Vec<(String, Option<usize>)>,
    /// The region and offset of each assignment, enabled selector, and constrained
    /// cell whose offset no row can have. The footprints of the regions leave these
    /// out.
    unusable_offsets: BTreeSet<(usize, usize)>,
}

/// The offsets of a region below this bound can be rows of a circuit, whose rows
/// neither `MockProver` nor a `Rotation` numbers beyond an `i32`. The bound is the
/// same on every platform, and keeps the rows of a footprint, with the rotations of
/// the gates that read them, within an `i64`.
const REGION_OFFSET_BOUND: usize = 1 << 31;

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

    /// Finish only after physical synthesis has finalized the fixed columns, and before
    /// selector compression. `fixed_value` is asked only for the fixed cells that the
    /// region assigned, and unknown placement must remain unknown to it.
    pub(crate) fn finish<F: Field>(
        mut self,
        cs: &ConstraintSystem<F>,
        placements: &[RegionPlacement],
        mut fixed_value: impl FnMut(Option<usize>, Column<Fixed>, i64) -> Option<F>,
    ) -> (Vec<RegionFootprint>, Vec<RegionAdviceReads>) {
        let origins = self.origins(placements);
        let mut advice_reads = Vec::with_capacity(self.regions.len());
        for (region, origin) in self.regions.iter_mut().zip(origins) {
            let height = region_height(region);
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
        (self.regions, advice_reads)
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

fn region_height(region: &RegionFootprint) -> usize {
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

/// Synthesizes directly, preserving region/table order and known or unknown witnesses.
/// `instance_value` supplies instance witnesses and validates their bounds. This pass
/// does not evaluate gates, place regions, or invoke the circuit's floor planner.
pub(crate) fn collect_requests<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    mut instance_value: impl FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
) -> Result<RegionRequests, Error> {
    let mut requests = RegionRequests::default();
    let layouter = FootprintLayouter {
        regions: &mut requests.regions,
        tables: &mut requests.tables,
        assignments: &mut requests.assignments,
        unusable_offsets: &mut requests.unusable_offsets,
        instance_value: &mut instance_value,
        compute_values: true,
    };
    circuit.synthesize(config, layouter)?;
    Ok(requests)
}

/// Synthesizes as [`collect_requests`] does, computing no value: the closure of an
/// assignment is not run, and the value of every instance cell is unknown.
/// `instance_bounds` validates the bounds of an instance query, and supplies no
/// value. The requests of a circuit must be those of the pass that computes values.
pub(crate) fn collect_requests_without_values<F: Field, C: Circuit<F>>(
    circuit: &C,
    config: C::Config,
    mut instance_bounds: impl FnMut(Column<Instance>, usize) -> Result<(), Error>,
) -> Result<RegionRequests, Error> {
    let mut requests = RegionRequests::default();
    let layouter = FootprintLayouter {
        regions: &mut requests.regions,
        tables: &mut requests.tables,
        assignments: &mut requests.assignments,
        unusable_offsets: &mut requests.unusable_offsets,
        instance_value: &mut |column, row| instance_bounds(column, row).map(|()| Value::unknown()),
        compute_values: false,
    };
    circuit.synthesize(config, layouter)?;
    Ok(requests)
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
            region_height(region),
        ));
    }
    Ok(requests.regions)
}

struct FootprintLayouter<'a, F: Field> {
    regions: &'a mut Vec<RegionFootprint>,
    tables: &'a mut Vec<TableFootprint>,
    assignments: &'a mut Vec<(String, Option<usize>)>,
    unusable_offsets: &'a mut BTreeSet<(usize, usize)>,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
    /// Whether the closures of assignments are run.
    compute_values: bool,
}

impl<F: Field> Layouter<F> for FootprintLayouter<'_, F> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: Into<String>,
    {
        let mut footprint = RegionFootprint {
            name: name().into(),
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            required: BTreeSet::new(),
        };
        self.assignments
            .push((footprint.name.clone(), Some(self.regions.len())));
        let mut region = FootprintRegion {
            index: self.regions.len().into(),
            footprint: &mut footprint,
            instance_value: &mut *self.instance_value,
            compute_values: self.compute_values,
            unusable_offsets: BTreeSet::new(),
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
        Ok(result)
    }

    fn assign_table<A, N, NR>(&mut self, name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: Into<String>,
    {
        let mut footprint = TableFootprint {
            name: name().into(),
            cells: BTreeMap::new(),
        };
        // Keep tables in placement order without allocating a logical region index.
        self.assignments.push((footprint.name.clone(), None));
        // Tables are external to region footprints, but a pass that computes values
        // still runs their closures once so that synthesis observes their effects
        // and errors.
        let mut table = FootprintTable {
            footprint: &mut footprint,
            compute_values: self.compute_values,
        };
        let result = assignment((&mut table as &mut dyn TableLayouter<F>).into());
        // The cells that a table assigned before its closure returned an error are
        // recorded, for a circuit that carries on synthesizing.
        self.tables.push(footprint);
        result
    }

    fn constrain_instance(
        &mut self,
        _cell: Cell,
        _column: Column<Instance>,
        _row: usize,
    ) -> Result<(), Error> {
        // This global constraint does not assign or read within a current region.
        Ok(())
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, _name_fn: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {}
}

struct FootprintRegion<'a, F: Field> {
    index: RegionIndex,
    footprint: &'a mut RegionFootprint,
    instance_value: &'a mut dyn FnMut(Column<Instance>, usize) -> Result<Value<F>, Error>,
    /// Whether the closures of assignments are run.
    compute_values: bool,
    /// The offsets used that no row can have.
    unusable_offsets: BTreeSet<usize>,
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

    fn record_assignment(&mut self, column: Column<Any>, offset: usize) -> Cell {
        if self.usable(offset) {
            self.footprint.cells.insert((column, offset));
        }
        Cell {
            region_index: self.index,
            row_offset: offset,
            column,
        }
    }

    fn require_local(&mut self, cell: Cell) {
        if *cell.region_index == *self.index && self.usable(cell.row_offset) {
            // A usable offset is below `REGION_OFFSET_BOUND`.
            self.footprint
                .required
                .insert((cell.column, cell.row_offset as i64));
        }
    }
}

impl<F: Field> RegionLayouter<F> for FootprintRegion<'_, F> {
    fn enable_selector<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        if self.usable(offset) {
            self.footprint.selectors.insert((selector.0, offset));
        }
        Ok(())
    }

    fn assign_advice<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
        copied_from: Option<Cell>,
    ) -> Result<Cell, Error> {
        // Region retains the original value when this closure is evaluated, and an
        // unknown value when it is not.
        if self.compute_values {
            let _ = to();
        }
        if let Some(source) = copied_from {
            self.require_local(source);
        }
        Ok(self.record_assignment(column.into(), offset))
    }

    fn assign_advice_from_constant<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Advice>,
        offset: usize,
        _constant: Assigned<F>,
    ) -> Result<Cell, Error> {
        // Constant placement is a floor-planner detail, not a local assignment.
        Ok(self.record_assignment(column.into(), offset))
    }

    fn assign_advice_from_instance<'v>(
        &mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(Cell, Value<F>), Error> {
        let value = self.instance_value(instance, row)?;
        Ok((self.record_assignment(advice.into(), offset), value))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        (self.instance_value)(instance, row)
    }

    fn assign_fixed<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<Cell, Error> {
        if self.compute_values {
            let _ = to();
        }
        Ok(self.record_assignment(column.into(), offset))
    }

    fn constrain_constant(&mut self, cell: Cell, _constant: Assigned<F>) -> Result<(), Error> {
        self.require_local(cell);
        Ok(())
    }

    fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.require_local(left);
        self.require_local(right);
        Ok(())
    }
}

/// Records every assignment of a table, and refuses none.
#[derive(Debug)]
struct FootprintTable<'a> {
    footprint: &'a mut TableFootprint,
    /// Whether the closures of assignments are run.
    compute_values: bool,
}

impl<F: Field> TableLayouter<F> for FootprintTable<'_> {
    fn assign_cell<'v>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> String + 'v),
        column: TableColumn,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<F>> + 'v),
    ) -> Result<(), Error> {
        if self.compute_values {
            let _ = to();
        }
        *self.footprint.cells.entry((column, offset)).or_default() += 1;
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
            ..Default::default()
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
            ..Default::default()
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
    fn a_pass_without_values_runs_no_assignment_closure() {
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

        let without_values = circuit();
        let mut queries = vec![];
        let footprints =
            collect_requests_without_values(&without_values, config.clone(), |column, row| {
                queries.push((column, row));
                Ok(())
            })
            .unwrap()
            .regions;
        assert_eq!(without_values.closures.get(), 0);
        assert_eq!(without_values.known.get(), 0);
        // The bounds of each instance query are still validated.
        assert_eq!(queries, vec![(config.instance, 0); 2]);
        assert!(matches!(
            collect_requests_without_values(&circuit(), config.clone(), |_, _| {
                Err(Error::BoundsFailure)
            }),
            Err(Error::BoundsFailure)
        ));
        assert_eq!(
            footprints,
            vec![RegionFootprint {
                name: "values".into(),
                cells: [
                    (config.advice.into(), 1),
                    (config.advice.into(), 3),
                    (config.fixed.into(), 2),
                ]
                .into_iter()
                .collect(),
                selectors: [(config.selector.0, 4)].into_iter().collect(),
                required: BTreeSet::new(),
            }],
        );

        let with_values = circuit();
        let requests =
            collect_requests(&with_values, config, |_, _| Ok(Value::known(Fp::ONE))).unwrap();
        assert_eq!(with_values.closures.get(), 3);
        assert_eq!(with_values.known.get(), 4);
        assert_eq!(requests.regions, footprints);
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

        let without_values = TablesCircuit {
            closures: Counter::new(0),
        };
        let requests =
            collect_requests_without_values(&without_values, [first, second], |_, _| Ok(()))
                .unwrap();
        assert_eq!(without_values.closures.get(), 0);
        assert_eq!(requests.tables(), expected);

        let with_values = TablesCircuit {
            closures: Counter::new(0),
        };
        let requests = collect_requests(&with_values, [first, second], |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap();
        assert_eq!(with_values.closures.get(), 5);
        assert_eq!(requests.tables(), expected);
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
                compute_values: true,
                unusable_offsets: BTreeSet::new(),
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
            compute_values: true,
            unusable_offsets: BTreeSet::new(),
        };
        assert_value_eq(
            region.instance_value(instance, 0).unwrap(),
            Value::unknown(),
        );
        let (_, value) = region
            .assign_advice_from_instance(&|| "unknown".into(), instance, 0, advice, 2)
            .unwrap();
        assert_value_eq(value, Value::unknown());
        assert!(matches!(
            region.assign_advice_from_instance(&|| "error".into(), instance, 1, advice, 3),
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
            compute_values: true,
            unusable_offsets: BTreeSet::new(),
        };
        let assigned = region.record_assignment(advice.into(), 0);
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
                &|| "local copy".into(),
                advice,
                1,
                &mut || Value::unknown(),
                Some(source),
            )
            .unwrap();
        region
            .assign_advice(
                &|| "foreign copy".into(),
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
