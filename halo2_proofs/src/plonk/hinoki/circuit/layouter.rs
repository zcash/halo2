//! Hinoki's layouters, which give a circuit no rows.
//!
//! Hinoki has no grid: its witness is one packed vector, and a cell needs an
//! index into it and nothing else. So Hinoki synthesizes a circuit without a
//! floor planner. A region has offsets, and each cell that the circuit assigns
//! gets the next index when it is first assigned. What a gate of a region reads
//! is a cell of that region, at the offset of the gate plus the rotation of the
//! query, whether or not the region assigned it.
//!
//! There are two collectors, for the two uses of a circuit, and each keeps
//! only what its use needs.
//!
//! [`collect`] is for key generation. It keeps what the circuit fixes: the
//! selectors, the fixed values, and the cells of each region, the lookup
//! tables, and the equalities between cells.
//!
//! [`witness`] is for proving. It keeps the value of each advice cell.
//!
//! Both number cells in the order of the circuit's calls, which must not
//! depend on the values that are known.

use std::{
    collections::{HashMap, HashSet},
    fmt,
};

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use crate::{
    circuit::{
        layouter::RegionLayouter, Cell as CircuitCell, CellAnnotation, Layouter,
        NamespaceAnnotation, Region, RegionAnnotation, SelectorAnnotation, Table, TableLayouter,
        Value,
    },
    plonk::{
        Advice, Any, Assigned, Circuit, Column, Error, Fixed, Instance, Selector, TableColumn,
    },
};

use super::layout::Cell;

/// One end of an equality between cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plonk::hinoki) enum Endpoint {
    Advice(Cell),
    /// A fixed cell of a region, by the index of the region, the index of the
    /// column, and the offset.
    Fixed(usize, usize, usize),
    Constant(Fp),
    /// An instance cell, by the index of the column and the row.
    Instance(usize, usize),
}

/// What a region fixes, by the index of a column or a selector and an offset.
#[derive(Clone, Debug, Default)]
pub(in crate::plonk::hinoki) struct RegionCells {
    /// One more than the largest offset that the region assigned or enabled a
    /// selector at.
    pub(in crate::plonk::hinoki) height: usize,
    pub(in crate::plonk::hinoki) selectors: HashSet<(usize, usize)>,
    pub(in crate::plonk::hinoki) fixed: HashMap<(usize, usize), Fp>,
    pub(in crate::plonk::hinoki) advice: HashMap<(usize, usize), Cell>,
}

/// What a circuit fixes.
#[derive(Clone, Debug)]
pub(in crate::plonk::hinoki) struct Collected {
    pub(in crate::plonk::hinoki) regions: Vec<RegionCells>,
    /// The number of advice cells that the circuit assigns.
    pub(in crate::plonk::hinoki) advice_cells: usize,
    /// The values of each column of each lookup table, by the index of the
    /// fixed column.
    pub(in crate::plonk::hinoki) tables: HashMap<usize, Vec<Fp>>,
    pub(in crate::plonk::hinoki) equalities: Vec<(Endpoint, Endpoint)>,
}

/// Synthesizes `circuit` as key generation does: the closure of a fixed or a
/// table assignment is run, that of an advice assignment is not, and the value
/// of an instance cell is unknown.
pub(in crate::plonk::hinoki) fn collect<C: Circuit<Fp>>(
    circuit: &C,
    config: C::Config,
) -> Result<Collected, Error> {
    let mut collector = Collector {
        regions: vec![],
        advice_cells: 0,
        tables: HashMap::new(),
        equalities: vec![],
    };
    circuit.synthesize(config, HinokiLayouter(&mut collector))?;
    Ok(Collected {
        regions: collector.regions,
        advice_cells: collector.advice_cells as usize,
        tables: collector.tables,
        equalities: collector.equalities,
    })
}

struct Collector {
    regions: Vec<RegionCells>,
    advice_cells: Cell,
    tables: HashMap<usize, Vec<Fp>>,
    equalities: Vec<(Endpoint, Endpoint)>,
}

impl Collector {
    /// The end of an equality that `cell` is.
    fn endpoint(&self, cell: CircuitCell) -> Result<Endpoint, Error> {
        let (region, column, offset) = cell.in_region_parts();
        match column.column_type() {
            Any::Advice => self
                .regions
                .get(region)
                .and_then(|region| region.advice.get(&(column.index(), offset)))
                .map(|&cell| Endpoint::Advice(cell))
                .ok_or(Error::Synthesis),
            Any::Fixed => Ok(Endpoint::Fixed(region, column.index(), offset)),
            Any::Instance => Err(Error::Synthesis),
        }
    }
}

/// The layouter that [`collect`] synthesizes a circuit with.
struct HinokiLayouter<'a>(&'a mut Collector);

impl fmt::Debug for HinokiLayouter<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HinokiLayouter").finish_non_exhaustive()
    }
}

impl Layouter<Fp> for HinokiLayouter<'_> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, _name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, Fp>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let index = self.0.regions.len();
        self.0.regions.push(RegionCells::default());
        let mut region = CollectorRegion {
            collector: self.0,
            index,
        };
        assignment((&mut region as &mut dyn RegionLayouter<Fp>).into())
    }

    fn assign_table<A, N, NR>(&mut self, _name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, Fp>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let mut table = CollectorTable::default();
        assignment((&mut table as &mut dyn TableLayouter<Fp>).into())?;
        // As the tables of a floor planner: every column of a table has the
        // same number of cells, each assigned once, and belongs to one table.
        let mut length = None;
        for (column, cells) in table.columns {
            let cells = cells.into_iter().collect::<Option<Vec<_>>>();
            let cells = cells.filter(|cells| *length.get_or_insert(cells.len()) == cells.len());
            let cells = cells
                .filter(|cells| !cells.is_empty())
                .ok_or(Error::Synthesis)?;
            if self.0.tables.insert(column, cells).is_some() {
                return Err(Error::Synthesis);
            }
        }
        Ok(())
    }

    fn constrain_instance(
        &mut self,
        cell: CircuitCell,
        column: Column<Instance>,
        row: usize,
    ) -> Result<(), Error> {
        let cell = self.0.endpoint(cell)?;
        self.0
            .equalities
            .push((cell, Endpoint::Instance(column.index(), row)));
        Ok(())
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, _name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {}
}

struct CollectorRegion<'a> {
    collector: &'a mut Collector,
    index: usize,
}

impl fmt::Debug for CollectorRegion<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CollectorRegion")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl CollectorRegion<'_> {
    fn region(&mut self, offset: usize) -> Result<&mut RegionCells, Error> {
        let region = &mut self.collector.regions[self.index];
        region.height = region
            .height
            .max(offset.checked_add(1).ok_or(Error::BoundsFailure)?);
        Ok(region)
    }

    /// The advice cell of the region at `offset` of `column`, which gets an
    /// index if it has none.
    fn advice(&mut self, column: Column<Advice>, offset: usize) -> Result<Cell, Error> {
        let next = self.collector.advice_cells;
        let cell = *self
            .region(offset)?
            .advice
            .entry((column.index(), offset))
            .or_insert(next);
        if cell == next {
            self.collector.advice_cells = next.checked_add(1).ok_or(Error::BoundsFailure)?;
        }
        Ok(cell)
    }
}

impl RegionLayouter<Fp> for CollectorRegion<'_> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error> {
        self.region(offset)?.selectors.insert((selector.0, offset));
        Ok(())
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        _to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
        copied_from: Option<CircuitCell>,
    ) -> Result<CircuitCell, Error> {
        let cell = self.advice(column, offset)?;
        if let Some(source) = copied_from {
            let source = self.collector.endpoint(source)?;
            self.collector
                .equalities
                .push((Endpoint::Advice(cell), source));
        }
        Ok(CircuitCell::in_region(self.index, column.into(), offset))
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        constant: Assigned<Fp>,
    ) -> Result<CircuitCell, Error> {
        let cell = self.advice(column, offset)?;
        self.collector.equalities.push((
            Endpoint::Advice(cell),
            Endpoint::Constant(constant.evaluate()),
        ));
        Ok(CircuitCell::in_region(self.index, column.into(), offset))
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(CircuitCell, Value<Fp>), Error> {
        let cell = self.advice(advice, offset)?;
        self.collector.equalities.push((
            Endpoint::Advice(cell),
            Endpoint::Instance(instance.index(), row),
        ));
        Ok((
            CircuitCell::in_region(self.index, advice.into(), offset),
            Value::unknown(),
        ))
    }

    fn instance_value(
        &mut self,
        _instance: Column<Instance>,
        _row: usize,
    ) -> Result<Value<Fp>, Error> {
        Ok(Value::unknown())
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
    ) -> Result<CircuitCell, Error> {
        let value = to().into_option().ok_or(Error::Synthesis)?.evaluate();
        self.region(offset)?
            .fixed
            .insert((column.index(), offset), value);
        Ok(CircuitCell::in_region(self.index, column.into(), offset))
    }

    fn constrain_constant(
        &mut self,
        cell: CircuitCell,
        constant: Assigned<Fp>,
    ) -> Result<(), Error> {
        let cell = self.collector.endpoint(cell)?;
        self.collector
            .equalities
            .push((cell, Endpoint::Constant(constant.evaluate())));
        Ok(())
    }

    fn constrain_equal(&mut self, left: CircuitCell, right: CircuitCell) -> Result<(), Error> {
        let ends = (
            self.collector.endpoint(left)?,
            self.collector.endpoint(right)?,
        );
        self.collector.equalities.push(ends);
        Ok(())
    }
}

/// The cells of one lookup table, by the index of the fixed column.
#[derive(Debug, Default)]
struct CollectorTable {
    columns: HashMap<usize, Vec<Option<Fp>>>,
}

impl TableLayouter<Fp> for CollectorTable {
    fn assign_cell<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: TableColumn,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
    ) -> Result<(), Error> {
        let value = to().into_option().ok_or(Error::Synthesis)?.evaluate();
        let cells = self.columns.entry(column.inner().index()).or_default();
        if cells.len() <= offset {
            cells.resize(offset.checked_add(1).ok_or(Error::BoundsFailure)?, None);
        }
        match cells[offset].replace(value) {
            Some(_) => Err(Error::Synthesis),
            None => Ok(()),
        }
    }
}

/// The values that a proof is of.
#[derive(Debug)]
pub(in crate::plonk::hinoki) struct Witness {
    /// The value of each advice cell that the circuit assigns, by its index.
    pub(in crate::plonk::hinoki) advice: Vec<Assigned<Fp>>,
}

/// Synthesizes `circuit` as proving does: the closure of an advice assignment
/// is run, that of a fixed or a table assignment is not, and instance cells
/// have the values of `instance`, with zero beyond the end of a column.
pub(in crate::plonk::hinoki) fn witness<C: Circuit<Fp>>(
    circuit: &C,
    config: C::Config,
    instance: &[&[Fp]],
) -> Result<Witness, Error> {
    let mut collector = WitnessCollector {
        instance,
        advice: vec![],
        regions: 0,
    };
    circuit.synthesize(config, HinokiWitnessLayouter(&mut collector))?;
    Ok(Witness {
        advice: collector.advice,
    })
}

struct WitnessCollector<'a> {
    instance: &'a [&'a [Fp]],
    advice: Vec<Assigned<Fp>>,
    /// The number of regions that the circuit has requested.
    regions: usize,
}

impl WitnessCollector<'_> {
    fn instance(&self, column: Column<Instance>, row: usize) -> Result<Fp, Error> {
        let column = self
            .instance
            .get(column.index())
            .ok_or(Error::BoundsFailure)?;
        Ok(column.get(row).copied().unwrap_or(Fp::ZERO))
    }
}

/// The layouter that [`witness`] synthesizes a circuit with.
struct HinokiWitnessLayouter<'a, 'b>(&'a mut WitnessCollector<'b>);

impl fmt::Debug for HinokiWitnessLayouter<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HinokiWitnessLayouter")
            .finish_non_exhaustive()
    }
}

impl Layouter<Fp> for HinokiWitnessLayouter<'_, '_> {
    type Root = Self;

    fn assign_region<A, AR, N, NR>(&mut self, _name: N, mut assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, Fp>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let index = self.0.regions;
        self.0.regions += 1;
        let mut region = WitnessRegion {
            collector: self.0,
            index,
            cells: HashMap::new(),
        };
        assignment((&mut region as &mut dyn RegionLayouter<Fp>).into())
    }

    fn assign_table<A, N, NR>(&mut self, _name: N, mut assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, Fp>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        assignment((&mut WitnessTable as &mut dyn TableLayouter<Fp>).into())
    }

    fn constrain_instance(
        &mut self,
        _cell: CircuitCell,
        _column: Column<Instance>,
        _row: usize,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }

    fn push_namespace<NR, N>(&mut self, _name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {}
}

struct WitnessRegion<'a, 'b> {
    collector: &'a mut WitnessCollector<'b>,
    index: usize,
    /// The index of each advice cell of the region, by the index of its column
    /// and its offset.
    cells: HashMap<(usize, usize), usize>,
}

impl fmt::Debug for WitnessRegion<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WitnessRegion")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl WitnessRegion<'_, '_> {
    /// Gives the advice cell at `offset` of `column` the value `value`, which
    /// replaces a value that the region gave it before.
    fn assign(
        &mut self,
        column: Column<Advice>,
        offset: usize,
        value: Value<Assigned<Fp>>,
    ) -> Result<CircuitCell, Error> {
        let value = value.into_option().ok_or(Error::Synthesis)?;
        let advice = &mut self.collector.advice;
        let cell = *self
            .cells
            .entry((column.index(), offset))
            .or_insert(advice.len());
        if cell == advice.len() {
            advice.push(value);
        } else {
            advice[cell] = value;
        }
        Ok(CircuitCell::in_region(self.index, column.into(), offset))
    }
}

impl RegionLayouter<Fp> for WitnessRegion<'_, '_> {
    fn enable_selector<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn SelectorAnnotation + 'ann> + 'v),
        _selector: &Selector,
        _offset: usize,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn assign_advice<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
        _copied_from: Option<CircuitCell>,
    ) -> Result<CircuitCell, Error> {
        self.assign(column, offset, to())
    }

    fn assign_advice_from_constant<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        constant: Assigned<Fp>,
    ) -> Result<CircuitCell, Error> {
        self.assign(column, offset, Value::known(constant))
    }

    fn assign_advice_from_instance<'v, 'ann>(
        &mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<(CircuitCell, Value<Fp>), Error> {
        let value = self.collector.instance(instance, row)?;
        let cell = self.assign(advice, offset, Value::known(value.into()))?;
        Ok((cell, Value::known(value)))
    }

    fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<Fp>, Error> {
        self.collector.instance(instance, row).map(Value::known)
    }

    fn assign_fixed<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Fixed>,
        offset: usize,
        _to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
    ) -> Result<CircuitCell, Error> {
        Ok(CircuitCell::in_region(self.index, column.into(), offset))
    }

    fn constrain_constant(
        &mut self,
        _cell: CircuitCell,
        _constant: Assigned<Fp>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn constrain_equal(&mut self, _left: CircuitCell, _right: CircuitCell) -> Result<(), Error> {
        Ok(())
    }
}

/// A lookup table of a proof, whose cells the key has.
#[derive(Debug)]
struct WitnessTable;

impl TableLayouter<Fp> for WitnessTable {
    fn assign_cell<'v, 'ann>(
        &'v mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        _column: TableColumn,
        _offset: usize,
        _to: &'v mut (dyn FnMut() -> Value<Assigned<Fp>> + 'v),
    ) -> Result<(), Error> {
        Ok(())
    }
}
