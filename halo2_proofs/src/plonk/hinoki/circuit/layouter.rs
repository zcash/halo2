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
//! tables, the equalities between cells, and the binary circuit that the
//! segments build, with the runs of its bits that cells hold.
//!
//! [`witness`] is for proving. It keeps the value of each advice cell and of
//! each input bit of the binary circuit. It does not run the body of a
//! segment: the key has the gates of the binary circuit, and the collector
//! evaluates them as it reaches each segment, which gives the value of each
//! cell that is assigned from bits.
//!
//! Both number cells and segments in the order of the circuit's calls, which
//! must not depend on the values that are known.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    ops::Range,
};

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use crate::{
    circuit::{
        binary::{
            AssignedBits, BinaryCircuit, BinaryCircuitBuilder, Evaluation, Segment, SegmentInput,
            SegmentOutput, WordAdditions,
        },
        layouter::RegionLayouter,
        Cell as CircuitCell, CellAnnotation, Layouter, NamespaceAnnotation, Region,
        RegionAnnotation, SelectorAnnotation, Table, TableLayouter, Value,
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

/// A run of slots of the binary circuit that a cell holds, least significant
/// bit first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plonk::hinoki) struct Binding {
    pub(in crate::plonk::hinoki) cell: Cell,
    pub(in crate::plonk::hinoki) start: usize,
    pub(in crate::plonk::hinoki) bits: usize,
}

/// The part of the binary circuit that one segment built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::plonk::hinoki) struct SegmentSlots {
    /// The slots of each input.
    pub(in crate::plonk::hinoki) inputs: Vec<Range<usize>>,
    /// The slots of each output.
    pub(in crate::plonk::hinoki) outputs: Vec<Range<usize>>,
    /// The numbers of gates and of word additions of the circuit once the
    /// segment was built.
    pub(in crate::plonk::hinoki) gates: usize,
    pub(in crate::plonk::hinoki) additions: usize,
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
    pub(in crate::plonk::hinoki) binary: BinaryCircuit,
    pub(in crate::plonk::hinoki) bindings: Vec<Binding>,
    pub(in crate::plonk::hinoki) segments: Vec<SegmentSlots>,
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
        builder: BinaryCircuitBuilder::new(),
        bindings: vec![],
        segments: vec![],
    };
    circuit.synthesize(config, HinokiLayouter(&mut collector))?;
    Ok(Collected {
        regions: collector.regions,
        advice_cells: collector.advice_cells as usize,
        tables: collector.tables,
        equalities: collector.equalities,
        binary: collector.builder.build(),
        bindings: collector.bindings,
        segments: collector.segments,
    })
}

struct Collector {
    regions: Vec<RegionCells>,
    advice_cells: Cell,
    tables: HashMap<usize, Vec<Fp>>,
    equalities: Vec<(Endpoint, Endpoint)>,
    builder: BinaryCircuitBuilder,
    bindings: Vec<Binding>,
    segments: Vec<SegmentSlots>,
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

    /// The slots that `bits` occupy, which are those of a segment of this
    /// circuit.
    fn slots(&self, bits: &AssignedBits) -> Result<Range<usize>, Error> {
        let known = bits.segment() < self.segments.len()
            && bits.iter().all(|bit| self.builder.validate(bit).is_ok());
        known
            .then(|| bits.slots())
            .ok_or(Error::BinaryCircuit("bits of another binary circuit"))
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

    fn assign_segment<A, N, NR>(
        &mut self,
        _name: N,
        word_additions: WordAdditions,
        inputs: &[SegmentInput<'_, Fp>],
        mut assignment: A,
    ) -> Result<Vec<AssignedBits>, Error>
    where
        A: FnMut(Segment<'_>, &[AssignedBits]) -> Result<Vec<SegmentOutput>, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let collector = &mut *self.0;
        collector
            .builder
            .open_segment(collector.segments.len(), word_additions);
        let mut input_bits = Vec::with_capacity(inputs.len());
        for input in inputs {
            let bits = collector.builder.input_bits(input)?;
            if let Some(cell) = input.cell() {
                let Endpoint::Advice(cell) = collector.endpoint(cell)? else {
                    return Err(Error::BinaryCircuit(
                        "a segment input is not an advice cell",
                    ));
                };
                collector.bindings.push(Binding {
                    cell,
                    start: bits.slots().start,
                    bits: bits.len(),
                });
            }
            input_bits.push(bits);
        }
        let outputs = assignment(Segment::new(&mut collector.builder), &input_bits)?;
        let output_bits = outputs
            .iter()
            .map(|output| collector.builder.output_bits(output))
            .collect::<Result<Vec<_>, _>>()?;
        let size = collector.builder.size();
        collector.segments.push(SegmentSlots {
            inputs: input_bits.iter().map(AssignedBits::slots).collect(),
            outputs: output_bits.iter().map(AssignedBits::slots).collect(),
            gates: size.gates,
            additions: size.additions,
        });
        Ok(output_bits)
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

    fn assign_advice_from_bits<'v, 'ann>(
        &mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        advice: Column<Advice>,
        offset: usize,
        bits: &AssignedBits,
    ) -> Result<(CircuitCell, Value<Fp>), Error> {
        let slots = self.collector.slots(bits)?;
        let cell = self.advice(advice, offset)?;
        self.collector.bindings.push(Binding {
            cell,
            start: slots.start,
            bits: slots.len(),
        });
        Ok((
            CircuitCell::in_region(self.index, advice.into(), offset),
            Value::unknown(),
        ))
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
    /// The value of each input bit of the binary circuit, in order.
    pub(in crate::plonk::hinoki) inputs: Vec<bool>,
}

/// Synthesizes `circuit` as proving does: the closure of an advice assignment
/// is run, that of a fixed or a table assignment is not, and instance cells
/// have the values of `instance`, with zero beyond the end of a column.
///
/// `binary` and `segments` are the binary circuit and its segments, as
/// [`collect`] returned them for the circuit without its witnesses.
pub(in crate::plonk::hinoki) fn witness<C: Circuit<Fp>>(
    circuit: &C,
    config: C::Config,
    instance: &[&[Fp]],
    binary: &BinaryCircuit,
    segments: &[SegmentSlots],
) -> Result<Witness, Error> {
    let mut collector = WitnessCollector {
        instance,
        advice: vec![],
        regions: 0,
        inputs: Vec::with_capacity(binary.input_count()),
        evaluation: Evaluation::new(binary),
        segments,
        opened: 0,
    };
    circuit.synthesize(config, HinokiWitnessLayouter(&mut collector))?;
    // A circuit that opens fewer segments than its key has is not the circuit
    // of the key.
    if collector.opened != segments.len() {
        return Err(Error::Synthesis);
    }
    Ok(Witness {
        advice: collector.advice,
        inputs: collector.inputs,
    })
}

struct WitnessCollector<'a> {
    instance: &'a [&'a [Fp]],
    advice: Vec<Assigned<Fp>>,
    /// The number of regions that the circuit has requested.
    regions: usize,
    inputs: Vec<bool>,
    evaluation: Evaluation<'a>,
    segments: &'a [SegmentSlots],
    /// The number of segments that the circuit has opened.
    opened: usize,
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

    fn assign_segment<A, N, NR>(
        &mut self,
        _name: N,
        _word_additions: WordAdditions,
        inputs: &[SegmentInput<'_, Fp>],
        _assignment: A,
    ) -> Result<Vec<AssignedBits>, Error>
    where
        A: FnMut(Segment<'_>, &[AssignedBits]) -> Result<Vec<SegmentOutput>, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        let collector = &mut *self.0;
        let index = collector.opened;
        let segment = collector.segments.get(index).ok_or(Error::Synthesis)?;
        if segment.inputs.len() != inputs.len() {
            return Err(Error::Synthesis);
        }
        for (input, slots) in inputs.iter().zip(&segment.inputs) {
            let bits = input.bits().into_option().ok_or(Error::Synthesis)?;
            if bits.len() != slots.len() {
                return Err(Error::Synthesis);
            }
            collector.evaluation.set_inputs(slots.start, &bits);
            collector.inputs.extend(bits);
        }
        collector
            .evaluation
            .advance(segment.gates, segment.additions);
        collector.opened += 1;
        Ok(segment
            .outputs
            .iter()
            .map(|slots| AssignedBits::kept(index, slots.clone()))
            .collect())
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

    fn assign_advice_from_bits<'v, 'ann>(
        &mut self,
        _annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        advice: Column<Advice>,
        offset: usize,
        bits: &AssignedBits,
    ) -> Result<(CircuitCell, Value<Fp>), Error> {
        let slots = (bits.segment() < self.collector.opened)
            .then(|| self.collector.evaluation.slots(bits.slots()))
            .flatten()
            .ok_or(Error::BinaryCircuit("bits of another binary circuit"))?;
        let value = slots.iter().rev().fold(Fp::ZERO, |sum, &bit| {
            sum.double() + if bit { Fp::ONE } else { Fp::ZERO }
        });
        let cell = self.assign(advice, offset, Value::known(value.into()))?;
        Ok((cell, Value::known(value)))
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

#[cfg(test)]
pub(in crate::plonk::hinoki) mod tests {
    use pasta_curves::pallas::Base as Fp;

    use super::{collect, witness, Binding, Endpoint};
    use crate::{
        circuit::{
            binary::{BinaryWire, SegmentInput, SegmentOutput, WordAdditions},
            floor_planner, Layouter, Value,
        },
        plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Fixed, Instance, Selector},
        poly::Rotation,
    };

    #[derive(Clone, Debug)]
    pub(in crate::plonk::hinoki) struct Config {
        operands: Column<Advice>,
        sum: Column<Advice>,
        expected: Column<Advice>,
        check: Selector,
        scale: Column<Fixed>,
        public: Column<Instance>,
    }

    /// Checks `scale * (a + 7 + w)`, with the sum modulo `2^32`, against a
    /// public input. A segment computes the sum from a witness cell, a constant
    /// cell, and witness bits.
    #[derive(Clone, Debug, Default)]
    pub(in crate::plonk::hinoki) struct Sum {
        pub(in crate::plonk::hinoki) a: Value<u32>,
        pub(in crate::plonk::hinoki) w: Value<u32>,
    }

    impl Sum {
        pub(in crate::plonk::hinoki) const SCALE: u64 = 3;

        pub(in crate::plonk::hinoki) fn of(a: u32, w: u32) -> Self {
            Self {
                a: Value::known(a),
                w: Value::known(w),
            }
        }

        pub(in crate::plonk::hinoki) fn public(a: u32, w: u32) -> Fp {
            Fp::from(Self::SCALE * u64::from(a.wrapping_add(7).wrapping_add(w)))
        }
    }

    impl Circuit<Fp> for Sum {
        type Config = Config;
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            let config = Config {
                operands: meta.advice_column(),
                sum: meta.advice_column(),
                expected: meta.advice_column(),
                check: meta.selector(),
                scale: meta.fixed_column(),
                public: meta.instance_column(),
            };
            meta.enable_equality(config.operands);
            meta.enable_equality(config.expected);
            meta.enable_equality(config.public);
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            meta.create_gate("the scaled sum is as expected", |meta| {
                let check = meta.query_selector(config.check);
                let scale = meta.query_fixed(config.scale);
                let sum = meta.query_advice(config.sum, Rotation::cur());
                let expected = meta.query_advice(config.expected, Rotation::next());
                vec![check * (scale * sum - expected)]
            });
            config
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            let (a, b) = layouter.assign_region(
                || "operands",
                |mut region| {
                    let a = region.assign_advice(
                        || "a",
                        config.operands,
                        0,
                        || self.a.map(|a| Fp::from(u64::from(a))),
                    )?;
                    let b = region.assign_advice_from_constant(
                        || "b",
                        config.operands,
                        1,
                        Fp::from(7),
                    )?;
                    Ok((a, b))
                },
            )?;
            let w = self.w;
            let outputs = layouter.assign_segment(
                || "sum",
                WordAdditions::default(),
                &[
                    SegmentInput::from_cell(&|| "a".into(), &a, 32),
                    SegmentInput::from_cell(&|| "b".into(), &b, 32),
                    SegmentInput::from_witness(&|| "w".into(), 32, &|bit| {
                        w.map(|w| w >> bit & 1 == 1)
                    }),
                ],
                |mut segment, inputs| {
                    let [a, b, w] = [0, 1, 2].map(|input| {
                        <[BinaryWire; 32]>::try_from(inputs[input].to_vec())
                            .expect("each input has 32 bits")
                    });
                    let sum = segment.add_words(&[&a, &b, &w])?;
                    Ok(vec![SegmentOutput::new(|| "sum".into(), &sum)])
                },
            )?;
            let expected = layouter.assign_region(
                || "check",
                |mut region| {
                    config.check.enable(&mut region, 0)?;
                    region.assign_fixed(
                        || "scale",
                        config.scale,
                        0,
                        || Value::known(Fp::from(Self::SCALE)),
                    )?;
                    let sum =
                        region.assign_advice_from_bits(|| "sum", config.sum, 0, &outputs[0])?;
                    region.assign_advice(
                        || "expected",
                        config.expected,
                        1,
                        || sum.value().map(|sum| *sum * Fp::from(Self::SCALE)),
                    )
                },
            )?;
            layouter.constrain_instance(expected.cell(), config.public, 0)
        }
    }

    fn configured() -> Config {
        Sum::configure(&mut ConstraintSystem::default())
    }

    #[test]
    fn cells_are_numbered_in_the_order_of_their_first_assignment() {
        let collected = collect(&Sum::default(), configured()).unwrap();
        assert_eq!(collected.advice_cells, 4);
        assert_eq!(
            collected
                .regions
                .iter()
                .map(|region| region.height)
                .collect::<Vec<_>>(),
            [2, 2]
        );
        assert_eq!(collected.regions[1].selectors.len(), 1);
        assert_eq!(collected.regions[1].fixed[&(0, 0)], Fp::from(Sum::SCALE));
        assert_eq!(
            collected.equalities,
            [
                (Endpoint::Advice(1), Endpoint::Constant(Fp::from(7))),
                (Endpoint::Advice(3), Endpoint::Instance(0, 0)),
            ]
        );
        // The cells `a` and `b` hold the first two inputs, and the cell `sum`
        // holds the output.
        let [segment] = &collected.segments[..] else {
            panic!("one segment");
        };
        assert_eq!(segment.inputs, [0..32, 32..64, 64..96]);
        assert_eq!(
            collected.bindings,
            [
                Binding {
                    cell: 0,
                    start: 0,
                    bits: 32
                },
                Binding {
                    cell: 1,
                    start: 32,
                    bits: 32
                },
                Binding {
                    cell: 2,
                    start: segment.outputs[0].start,
                    bits: 32
                },
            ]
        );
        assert_eq!(collected.binary.input_count(), 96);
    }

    #[test]
    fn a_witness_has_the_cells_that_the_binary_circuit_computes() {
        let collected = collect(&Sum::default(), configured()).unwrap();
        for (a, w) in [(5, 9), (u32::MAX, 9)] {
            let public = [Sum::public(a, w)];
            let witness = witness(
                &Sum::of(a, w),
                configured(),
                &[&public],
                &collected.binary,
                &collected.segments,
            )
            .unwrap();
            let sum = u64::from(a.wrapping_add(7).wrapping_add(w));
            assert_eq!(
                witness
                    .advice
                    .iter()
                    .map(|value| value.evaluate())
                    .collect::<Vec<_>>(),
                [
                    Fp::from(u64::from(a)),
                    Fp::from(7),
                    Fp::from(sum),
                    Fp::from(Sum::SCALE * sum),
                ]
            );
            let bits = |word: u32| (0..32).map(move |bit| word >> bit & 1 == 1);
            assert_eq!(
                witness.inputs,
                bits(a).chain(bits(7)).chain(bits(w)).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_witness_of_another_circuit_is_rejected() {
        let collected = collect(&Sum::default(), configured()).unwrap();
        let public = [Sum::public(5, 9)];
        // A key whose binary circuit has no segment.
        assert!(matches!(
            witness(
                &Sum::of(5, 9),
                configured(),
                &[&public],
                &collected.binary,
                &[]
            ),
            Err(Error::Synthesis)
        ));
        // A witness that is not known.
        assert!(matches!(
            witness(
                &Sum::default(),
                configured(),
                &[&public],
                &collected.binary,
                &collected.segments
            ),
            Err(Error::Synthesis)
        ));
    }
}
