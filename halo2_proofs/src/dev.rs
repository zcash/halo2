//! Tools for developing circuits.

use std::any;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::iter;
use std::ops::{Add, Mul, Neg, Range};
use std::sync::Arc;

use ff::Field;
use pasta_curves::arithmetic::VartimeField;

use crate::plonk::Assigned;
use crate::{
    circuit::{self, layouter::RegionColumn, Replace, ValueType},
    plonk::{
        permutation, Advice, Any, Assignment, Circuit, Column, ConstraintSystem, Error, Expression,
        Fixed, FloorPlanner, Instance, Selector, TableColumn,
    },
};

pub use crate::circuit::{
    CellAnnotation, CompositeAnnotation, NamespaceAnnotation, RegionAnnotation, SelectorAnnotation,
};

pub mod metadata;

pub mod lean;
mod util;

mod failure;
use crate::circuit::footprint::{
    self, selector_of, Constraint, Pass, RegionFootprint, RegionReads, ReplacedAdvice,
    TableFootprint,
};
pub use failure::{FailureLocation, VerifyFailure};

pub mod cost;
pub use cost::CircuitCost;

mod gates;
pub use gates::CircuitGates;

mod placement;
#[cfg(feature = "unstable-binary-circuits")]
use crate::circuit::{
    footprint::integer,
    footprint::SegmentFootprint,
    segment_layouter::{region_gap, SegmentLayouter},
};
use placement::{Placed, Placement, RegionPlacement};

mod sweep;
pub use sweep::{LieOutcome, Replacements, SiteGroup, SweepOutcome, SweptLies};

mod tfp;
pub use tfp::TracingFloorPlanner;

#[cfg(feature = "unstable-circuit-fixtures")]
#[cfg_attr(docsrs, doc(cfg(feature = "unstable-circuit-fixtures")))]
pub mod circuit_fixture;

#[cfg(feature = "dev-graph")]
mod graph;

#[cfg(feature = "dev-graph")]
#[cfg_attr(docsrs, doc(cfg(feature = "dev-graph")))]
pub use graph::{circuit_dot_graph, layout::CircuitLayout};

#[derive(Debug)]
struct Region {
    /// The name of the region. Not required to be unique.
    name: String,
    /// The columns involved in this region.
    columns: HashSet<Column<Any>>,
    /// The rows that this region starts and ends on, if known.
    rows: Option<(usize, usize)>,
    /// The selectors that have been enabled in this region. All other selectors are by
    /// construction not enabled.
    enabled_selectors: HashMap<Selector, Vec<usize>>,
    /// One entry per advice or fixed assignment, except redundant unchanged explicit
    /// self-copies, sorted by (column, absolute row) on exit.
    cells: Vec<(Column<Any>, usize)>,
    /// Placement evidence from the opaque logical metadata of advice assignments.
    advice_origins: std::collections::BTreeSet<(usize, Option<usize>)>,
    /// The names of the namespaces that were open when the region was entered,
    /// outermost first.
    namespaces: Vec<String>,
}

impl Region {
    fn update_extent(&mut self, column: Column<Any>, row: usize) {
        self.columns.insert(column);
        self.update_rows(row);
    }

    fn update_rows(&mut self, row: usize) {
        // The region start is the earliest row assigned to (or on which a selector
        // was enabled). The region end is the latest such row.
        let (mut start, mut end) = self.rows.unwrap_or((row, row));
        if row < start {
            // The first row assigned was not at start 0 within the region.
            start = row;
        }
        if row > end {
            end = row;
        }
        self.rows = Some((start, end));
    }
}

/// The value of a particular cell within the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellValue<F: Field> {
    // An unassigned cell.
    Unassigned,
    // A cell that has been assigned a value.
    Assigned(F),
    // A unique poisoned cell.
    Poison(usize),
}

/// A value within an expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
enum Value<F: Field> {
    Real(F),
    Poison,
}

impl<F: Field> From<CellValue<F>> for Value<F> {
    fn from(value: CellValue<F>) -> Self {
        match value {
            // Cells that haven't been explicitly assigned to, default to zero.
            CellValue::Unassigned => Value::Real(F::ZERO),
            CellValue::Assigned(v) => Value::Real(v),
            CellValue::Poison(_) => Value::Poison,
        }
    }
}

impl<F: Field> Neg for Value<F> {
    type Output = Self;

    fn neg(self) -> Self::Output {
        match self {
            Value::Real(a) => Value::Real(-a),
            _ => Value::Poison,
        }
    }
}

impl<F: Field> Add for Value<F> {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        match (self, rhs) {
            (Value::Real(a), Value::Real(b)) => Value::Real(a + b),
            _ => Value::Poison,
        }
    }
}

impl<F: Field> Mul for Value<F> {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        match (self, rhs) {
            (Value::Real(a), Value::Real(b)) => Value::Real(a * b),
            // If poison is multiplied by zero, then we treat the poison as unconstrained
            // and we don't propagate it.
            (Value::Real(x), Value::Poison) | (Value::Poison, Value::Real(x))
                if x.is_zero_vartime() =>
            {
                Value::Real(F::ZERO)
            }
            _ => Value::Poison,
        }
    }
}

impl<F: Field> Mul<F> for Value<F> {
    type Output = Self;

    fn mul(self, rhs: F) -> Self::Output {
        match self {
            Value::Real(lhs) => Value::Real(lhs * rhs),
            // If poison is multiplied by zero, then we treat the poison as unconstrained
            // and we don't propagate it.
            Value::Poison if rhs.is_zero_vartime() => Value::Real(F::ZERO),
            _ => Value::Poison,
        }
    }
}

/// The bits that a segment was given for an input that a cell holds.
#[cfg(feature = "unstable-binary-circuits")]
#[derive(Debug)]
struct SegmentInputBits<F> {
    /// The index of the segment among `assign_segment` calls, and its name.
    segment: (usize, String),
    /// The name of the input.
    input: String,
    /// The number of bits of the input.
    width: usize,
    column: Column<Any>,
    row: usize,
    /// The integer of the bits, which the cell must hold.
    value: F,
}

/// A value used only for full-domain gate evaluation.
///
/// Alongside the numeric value, track whether it is independent of advice and instance
/// cells. Only a zero with this property may mask poison; a witness-dependent zero might
/// have a different value in the unusable rows of a real proof.
#[derive(Clone, Copy, Debug)]
struct GateValue<F: Field> {
    value: Value<F>,
    witness_independent: bool,
}

impl<F: Field> GateValue<F> {
    fn fixed(value: Value<F>) -> Self {
        Self {
            value,
            witness_independent: true,
        }
    }

    fn witness(value: Value<F>) -> Self {
        Self {
            value,
            witness_independent: false,
        }
    }

    fn is_fixed_zero(&self) -> bool {
        self.witness_independent
            && matches!(self.value, Value::Real(value) if value.is_zero_vartime())
    }
}

impl<F: Field> Neg for GateValue<F> {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self {
            value: -self.value,
            witness_independent: self.witness_independent,
        }
    }
}

impl<F: Field> Add for GateValue<F> {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value + rhs.value,
            witness_independent: self.witness_independent && rhs.witness_independent,
        }
    }
}

impl<F: Field> Mul for GateValue<F> {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        if self.is_fixed_zero() || rhs.is_fixed_zero() {
            // Even a witness-dependent expression becomes independent when multiplied by
            // a fixed zero. Preserve this fact for enclosing expressions as well.
            Self::fixed(Value::Real(F::ZERO))
        } else {
            Self {
                // Do not use Value's multiplication, which also masks poison with
                // witness-dependent zeros.
                value: match (self.value, rhs.value) {
                    (Value::Real(a), Value::Real(b)) => Value::Real(a * b),
                    _ => Value::Poison,
                },
                witness_independent: self.witness_independent && rhs.witness_independent,
            }
        }
    }
}

impl<F: Field> Mul<F> for GateValue<F> {
    type Output = Self;

    fn mul(self, rhs: F) -> Self::Output {
        self * Self::fixed(Value::Real(rhs))
    }
}

/// A test prover for debugging circuits.
///
/// The normal proving process, when applied to a buggy circuit implementation, might
/// return proofs that do not validate when they should, but it can't indicate anything
/// other than "something is invalid". `MockProver` can be used to figure out _why_ these
/// are invalid: it stores all the private inputs along with the circuit internals, and
/// then checks every constraint manually.
///
/// # Examples
///
/// ```
/// use group::ff::PrimeField;
/// use halo2_proofs::{
///     circuit::{Layouter, SimpleFloorPlanner, Value},
///     dev::{FailureLocation, MockProver, VerifyFailure},
///     pasta::Fp,
///     plonk::{Advice, Any, Circuit, Column, ConstraintSystem, Error, Selector},
///     poly::Rotation,
/// };
/// const K: u32 = 5;
///
/// #[derive(Copy, Clone)]
/// struct MyConfig {
///     a: Column<Advice>,
///     b: Column<Advice>,
///     c: Column<Advice>,
///     s: Selector,
/// }
///
/// #[derive(Clone, Default)]
/// struct MyCircuit {
///     a: Value<u64>,
///     b: Value<u64>,
/// }
///
/// impl<F: PrimeField> Circuit<F> for MyCircuit {
///     type Config = MyConfig;
///     type FloorPlanner = SimpleFloorPlanner;
///
///     fn without_witnesses(&self) -> Self {
///         Self::default()
///     }
///
///     fn configure(meta: &mut ConstraintSystem<F>) -> MyConfig {
///         let a = meta.advice_column();
///         let b = meta.advice_column();
///         let c = meta.advice_column();
///         let s = meta.selector();
///
///         meta.create_gate("R1CS constraint", |meta| {
///             let a = meta.query_advice(a, Rotation::cur());
///             let b = meta.query_advice(b, Rotation::cur());
///             let c = meta.query_advice(c, Rotation::cur());
///             let s = meta.query_selector(s);
///
///             // BUG: Should be a * b - c
///             Some(("buggy R1CS", s * (a * b + c)))
///         });
///
///         MyConfig { a, b, c, s }
///     }
///
///     fn synthesize(&self, config: MyConfig, mut layouter: impl Layouter<F>) -> Result<(), Error> {
///         layouter.assign_region(|| "Example region", |mut region| {
///             config.s.enable(&mut region, 0)?;
///             region.assign_advice(|| "a", config.a, 0, || {
///                 self.a.map(F::from)
///             })?;
///             region.assign_advice(|| "b", config.b, 0, || {
///                 self.b.map(F::from)
///             })?;
///             region.assign_advice(|| "c", config.c, 0, || {
///                 (self.a * self.b).map(F::from)
///             })?;
///             Ok(())
///         })
///     }
/// }
///
/// // Assemble the private inputs to the circuit.
/// let circuit = MyCircuit {
///     a: Value::known(2),
///     b: Value::known(4),
/// };
///
/// // This circuit has no public inputs.
/// let instance = vec![];
///
/// let prover = MockProver::<Fp>::run(K, &circuit, instance).unwrap();
/// assert_eq!(
///     prover.verify(),
///     Err(vec![VerifyFailure::ConstraintNotSatisfied {
///         constraint: ((0, "R1CS constraint").into(), 0, "buggy R1CS").into(),
///         location: FailureLocation::InRegion {
///             region: (0, "Example region").into(),
///             offset: 0,
///         },
///         cell_values: vec![
///             (((Any::Advice, 0).into(), 0).into(), "0x2".to_string()),
///             (((Any::Advice, 1).into(), 0).into(), "0x4".to_string()),
///             (((Any::Advice, 2).into(), 0).into(), "0x8".to_string()),
///         ],
///     }])
/// );
///
/// // If we provide a too-small K, we get an error.
/// assert!(matches!(
///     MockProver::<Fp>::run(2, &circuit, vec![]).unwrap_err(),
///     Error::NotEnoughRowsAvailable {
///         current_k,
///     } if current_k == 2,
/// ));
/// ```
#[derive(Debug)]
pub struct MockProver<F: Field> {
    k: u32,
    n: u32,
    cs: ConstraintSystem<F>,
    /// The index and name of each region that uses an offset that no row can have,
    /// and the offset.
    unusable_offsets: BTreeSet<(usize, String, usize)>,

    /// The regions that the circuit requests, before placement: those of
    /// `without_witnesses()` synthesized as key generation does, and those of the
    /// circuit synthesized as proving does, respectively.
    requested_regions: (Vec<RegionFootprint<F>>, Vec<RegionFootprint<F>>),
    /// The lookup tables that the same two syntheses assign, respectively.
    requested_tables: (Vec<TableFootprint>, Vec<TableFootprint>),
    /// What the gates and the lookup inputs read in each region of the synthesis as
    /// key generation.
    region_reads: Vec<RegionReads>,
    /// What the floor planner made of each region of the synthesis as key
    /// generation.
    region_placements: Vec<Placement>,
    /// The selectors in `region_reads`, by index.
    read_selectors: HashMap<usize, Selector>,
    /// The regions in the circuit.
    regions: Vec<Region>,
    /// The current region being assigned to. Will be `None` after the circuit has been
    /// synthesized.
    current_region: Option<Region>,
    /// The names of the namespaces that are open, outermost first.
    namespaces: Vec<String>,
    /// The indices in `regions` of the regions that were entered and never exited.
    abandoned_regions: Vec<usize>,

    // The fixed cells in the circuit, arranged as [column][row].
    fixed: Vec<Vec<CellValue<F>>>,
    /// One entry per fixed assignment made with no region open, as a floor planner
    /// assigns the constants that it places and the padding of each lookup table.
    fixed_outside_regions: Vec<(Column<Any>, usize)>,
    // The advice cells in the circuit, arranged as [column][row].
    advice: Vec<Vec<CellValue<F>>>,
    // The instance cells in the circuit, arranged as [column][row].
    instance: Vec<Vec<InstanceValue<F>>>,

    selectors: Vec<Vec<bool>>,

    /// Whether the circuit opens a segment of a binary circuit.
    #[cfg(feature = "unstable-binary-circuits")]
    has_segments: bool,
    /// Each segment of the binary circuit that the two syntheses request
    /// differently: its index, and its name in the synthesis as key generation
    /// and in the synthesis as proving.
    #[cfg(feature = "unstable-binary-circuits")]
    segment_mismatches: Vec<(usize, Option<String>, Option<String>)>,
    /// The bits that each segment was given for an input that a cell holds.
    #[cfg(feature = "unstable-binary-circuits")]
    segment_inputs: Vec<SegmentInputBits<F>>,

    permutation: permutation::keygen::Assembly,

    // A range of available rows for assignment and copies.
    usable_rows: Range<usize>,

    /// The lies that this prover tells.
    lies: Vec<Lie>,
    /// Whether the prover told each of those lies.
    lied: Vec<bool>,
    /// The advice cells whose computed values this prover could replace, when it
    /// lists them.
    advice_sites: Option<Vec<AdviceSite>>,
}

/// An advice cell whose value a chip computes, as a region of the circuit assigns
/// it, or a value that a region assigns across several advice cells.
///
/// [`MockProver::advice_sites`] lists these, and a [`Lie`] replaces the value of
/// one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdviceSite {
    namespaces: Vec<String>,
    region: usize,
    region_name: String,
    column: Column<Advice>,
    offset: usize,
    annotation: String,
    value_type: ValueType,
    /// What the circuit names the type of the value, if it names it.
    type_name: Option<String>,
    /// Whether this is a value that the region assigns across several cells, of
    /// which `column` and `offset` are the first.
    composite: bool,
}

impl AdviceSite {
    /// Returns the names of the namespaces that were open when the cell's region
    /// was entered, outermost first.
    pub fn namespaces(&self) -> &[String] {
        &self.namespaces
    }

    /// Returns the index of the cell's region, in the order of synthesis.
    pub fn region(&self) -> usize {
        self.region
    }

    /// Returns the name of the cell's region.
    pub fn region_name(&self) -> &str {
        &self.region_name
    }

    /// Returns the column of the cell, or of the first cell of a value that is
    /// assigned across several.
    pub fn column(&self) -> Column<Advice> {
        self.column
    }

    /// Returns the offset of the cell from the start of its region, or that of the
    /// first cell of a value that is assigned across several.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Returns the annotation that the circuit assigned the cell or the value with.
    pub fn annotation(&self) -> &str {
        &self.annotation
    }
}

/// How a [`Lie`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LieKind {
    Followed,
    Overridden,
}

/// A lie about an advice cell, for [`MockProver::run_with_lies`]: the cell, and
/// what replaces the value that the circuit computes for it.
#[derive(Clone, Debug)]
pub struct Lie {
    replaced: ReplacedAdvice,
    kind: LieKind,
    /// A [`Replace<V>`] for the type `V` of the value that is replaced.
    replace: Arc<dyn any::Any + Send + Sync>,
}

impl Lie {
    /// Returns a lie that the circuit goes on with.
    ///
    /// The cell `site` holds what `replace` returns for the value that the circuit
    /// computed for it. The region returns the replacement in the assigned cell,
    /// and the circuit computes every later value from it, as a prover would who
    /// lies about one value and follows the rules from there.
    ///
    /// If `site` is a value that a region assigns across several cells, `replace`
    /// replaces the whole value, and every one of its cells holds its part of the
    /// replacement.
    ///
    /// If the constraints accept the lie, none of them holds the cell to what
    /// the circuit computes for it. The witness generation of the circuit has to
    /// go on from the replacement, which it cannot do from every value.
    ///
    /// # Panics
    ///
    /// Panics if `V` is not the type of the value that the circuit computes for
    /// the cell.
    pub fn followed<V: 'static>(
        site: &AdviceSite,
        replace: impl Fn(&V) -> V + Send + Sync + 'static,
    ) -> Self {
        assert_eq!(
            ValueType::of::<V>(),
            site.value_type,
            "a lie that is followed replaces a value of the type that the circuit computes",
        );
        Lie::new(site, LieKind::Followed, replace)
    }

    /// Returns a lie that only the cell holds.
    ///
    /// The cell `site` holds what `replace` returns for the field element that the
    /// circuit computed for it. The circuit goes on with the value that it
    /// computed, so its witness generation runs as it does when no lie is told.
    ///
    /// If the constraints accept the lie, none of them reads the cell in a way
    /// that depends on its value. A constraint that only relates the cell to a
    /// later value rejects this lie, and would not reject one that was followed.
    ///
    /// # Panics
    ///
    /// Panics if `site` is a value that a region assigns across several cells: each
    /// of its cells is a site of its own for a lie that only a cell holds.
    pub fn overridden<F: Field>(
        site: &AdviceSite,
        replace: impl Fn(&F) -> F + Send + Sync + 'static,
    ) -> Self {
        assert!(
            !site.composite,
            "a lie that only a cell holds is about one cell",
        );
        Lie::new(site, LieKind::Overridden, replace)
    }

    fn new<V: 'static>(
        site: &AdviceSite,
        kind: LieKind,
        replace: impl Fn(&V) -> V + Send + Sync + 'static,
    ) -> Self {
        let replace: Replace<V> = Arc::new(replace);
        Lie {
            replaced: ReplacedAdvice {
                region: site.region,
                column: site.column,
                offset: site.offset,
                composite: site.composite,
            },
            kind,
            replace: Arc::new(replace),
        }
    }

    /// Returns the [`Replace<V>`] of this lie if it is of `kind` about `advice`.
    fn about(&self, advice: ReplacedAdvice, kind: LieKind) -> Option<&dyn any::Any> {
        (self.replaced == advice && self.kind == kind).then_some(&*self.replace as &dyn any::Any)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstanceValue<F: Field> {
    Assigned(F),
    Padding,
}

impl<F: Field> InstanceValue<F> {
    fn value(&self) -> F {
        match self {
            InstanceValue::Assigned(v) => *v,
            InstanceValue::Padding => F::ZERO,
        }
    }
}

impl<F: Field> MockProver<F> {
    /// Closes a region that was entered and never exited. A floor planner leaves a
    /// region open when its closure returns an error, and the region stays open if
    /// the circuit then carries on synthesizing instead of returning that error.
    fn abandon_open_region(&mut self) {
        if let Some(mut region) = self.current_region.take() {
            region.cells.sort_unstable();
            self.abandoned_regions.push(self.regions.len());
            self.regions.push(region);
        }
    }
}

impl<F: VartimeField> Assignment<F> for MockProver<F> {
    fn enter_region<NR, N>(&mut self, name: N)
    where
        NR: RegionAnnotation,
        N: FnOnce() -> NR,
    {
        self.abandon_open_region();
        self.current_region = Some(Region {
            name: name().as_str().to_string(),
            columns: HashSet::default(),
            rows: None,
            enabled_selectors: HashMap::default(),
            cells: vec![],
            advice_origins: Default::default(),
            namespaces: self.namespaces.clone(),
        });
    }

    fn exit_region(&mut self) {
        let mut region = self.current_region.take().unwrap();
        region.cells.sort_unstable();
        self.regions.push(region);
    }

    fn enable_selector<A, AR>(&mut self, _: A, selector: &Selector, row: usize) -> Result<(), Error>
    where
        A: FnOnce() -> AR,
        AR: SelectorAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        // Track that this selector was enabled. We require that all selectors are enabled
        // inside some region (i.e. no floating selectors).
        let region = self.current_region.as_mut().unwrap();
        // Enabling a selector uses a row of the region, just as assigning a cell does
        // (`RegionShape` measures regions the same way). Tracking it here means a
        // region containing only selectors still has a known start row.
        region.update_rows(row);
        region
            .enabled_selectors
            .entry(*selector)
            .or_default()
            .push(row);

        self.selectors[selector.0][row] = true;

        Ok(())
    }

    fn query_instance(
        &self,
        column: Column<Instance>,
        row: usize,
    ) -> Result<circuit::Value<F>, Error> {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        self.instance
            .get(column.index())
            .and_then(|column| column.get(row))
            .map(|v| circuit::Value::known(v.value()))
            .ok_or(Error::BoundsFailure)
    }

    fn composite_advice<A, AR>(
        &mut self,
        annotation: A,
        value_type: ValueType,
        cells: &[circuit::Cell],
        replace: &mut dyn FnMut(&dyn any::Any) -> bool,
    ) where
        A: FnOnce() -> AR,
        AR: CompositeAnnotation,
    {
        let Some((first, Ok(column))) = cells
            .first()
            .map(|cell| (cell, Column::<Advice>::try_from(cell.column())))
        else {
            return;
        };
        let (region, offset) = (*first.region_index(), first.row_offset());
        if let Some(sites) = &mut self.advice_sites {
            let (namespaces, region_name) = self
                .current_region
                .as_ref()
                .map(|region| (region.namespaces.clone(), region.name.clone()))
                .unwrap_or_default();
            let annotation = annotation();
            sites.push(AdviceSite {
                namespaces,
                region,
                region_name,
                column,
                offset,
                annotation: annotation.as_str().to_owned(),
                value_type,
                type_name: annotation.value_type().map(str::to_owned),
                composite: true,
            });
        }
        let value = ReplacedAdvice {
            region,
            column,
            offset,
            composite: true,
        };
        let lie = self
            .lies
            .iter()
            .enumerate()
            .find_map(|(index, lie)| Some((index, lie.about(value, LieKind::Followed)?)));
        if let Some((lie, replacement)) = lie {
            self.lied[lie] = replace(replacement);
        }
    }

    fn replaces_advice<A, AR>(
        &mut self,
        annotation: A,
        cell: circuit::Cell,
        value_type: ValueType,
    ) -> Option<&dyn any::Any>
    where
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        let column = Column::<Advice>::try_from(cell.column()).ok()?;
        let (region, offset) = (*cell.region_index(), cell.row_offset());
        if let Some(sites) = &mut self.advice_sites {
            let (namespaces, region_name) = self
                .current_region
                .as_ref()
                .map(|region| (region.namespaces.clone(), region.name.clone()))
                .unwrap_or_default();
            let annotation = annotation();
            sites.push(AdviceSite {
                namespaces,
                region,
                region_name,
                column,
                offset,
                annotation: annotation.as_str().to_owned(),
                value_type,
                type_name: annotation.cell_type().map(str::to_owned),
                composite: false,
            });
        }
        let cell = ReplacedAdvice {
            region,
            column,
            offset,
            composite: false,
        };
        let (lie, replace) = self
            .lies
            .iter()
            .enumerate()
            .find_map(|(index, lie)| Some((index, lie.about(cell, LieKind::Followed)?)))?;
        self.lied[lie] = true;
        Some(replace)
    }

    fn assign_advice<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Advice>,
        row: usize,
        to: V,
        cell: circuit::Cell,
        copied_from: Option<circuit::Cell>,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> circuit::Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        let assigned = self
            .advice
            .get_mut(column.index())
            .and_then(|v| v.get_mut(row))
            .ok_or(Error::BoundsFailure)?;
        let mut value = to().into_field().evaluate_vartime().assign()?;
        if copied_from.is_none() {
            let overridden = ReplacedAdvice {
                region: *cell.region_index(),
                column,
                offset: cell.row_offset(),
                composite: false,
            };
            let lie = self.lies.iter().enumerate().find_map(|(index, lie)| {
                let replace = lie.about(overridden, LieKind::Overridden)?;
                Some((index, replace.downcast_ref::<Replace<F>>()?))
            });
            if let Some((lie, replace)) = lie {
                value = replace(&value);
                self.lied[lie] = true;
            }
        }
        let value = CellValue::Assigned(value);
        let unchanged_self_copy =
            copied_from.is_some_and(|source| source.is_same(&cell)) && *assigned == value;

        if let Some(region) = self.current_region.as_mut() {
            region
                .advice_origins
                .insert(footprint::advice_origin(cell, row));
            // Keep the original write for ownership and failure locations. Only omit a
            // redundant, unchanged explicit self-copy already written in this region.
            if !unchanged_self_copy || !region.cells.contains(&(column.into(), row)) {
                region.update_extent(column.into(), row);
                region.cells.push((column.into(), row));
            }
        }

        *assigned = value;

        Ok(())
    }

    fn assign_fixed<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Fixed>,
        row: usize,
        to: V,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> circuit::Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        match self.current_region.as_mut() {
            Some(region) => {
                region.update_extent(column.into(), row);
                region.cells.push((column.into(), row));
            }
            None => self.fixed_outside_regions.push((column.into(), row)),
        }

        *self
            .fixed
            .get_mut(column.index())
            .and_then(|v| v.get_mut(row))
            .ok_or(Error::BoundsFailure)? =
            CellValue::Assigned(to().into_field().evaluate_vartime().assign()?);

        Ok(())
    }

    fn copy(
        &mut self,
        left_column: Column<Any>,
        left_row: usize,
        right_column: Column<Any>,
        right_row: usize,
    ) -> Result<(), crate::plonk::Error> {
        if !self.usable_rows.contains(&left_row) || !self.usable_rows.contains(&right_row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        self.permutation
            .copy(left_column, left_row, right_column, right_row)
    }

    fn fill_from_row(
        &mut self,
        col: Column<Fixed>,
        from_row: usize,
        to: circuit::Value<Assigned<F>>,
    ) -> Result<(), Error> {
        if !self.usable_rows.contains(&from_row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        for row in self.usable_rows.clone().skip(from_row) {
            self.assign_fixed(|| "", col, row, || to)?;
        }

        Ok(())
    }

    fn push_namespace<NR, N>(&mut self, name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        self.namespaces.push(name_fn().as_str().to_string());
    }

    fn pop_namespace(&mut self, _: Option<String>) {
        self.namespaces.pop();
    }
}

/// Returns the number of rows of a circuit of size `2^k`.
///
/// `MockProver` numbers its rows within an `i32`, as a `Rotation` does, and returns
/// [`Error::BoundsFailure`] for a circuit with more rows.
fn row_count(k: u32) -> Result<usize, Error> {
    1usize
        .checked_shl(k)
        .filter(|&n| i32::try_from(n).is_ok())
        .ok_or(Error::BoundsFailure)
}

impl<F: VartimeField + Ord> MockProver<F> {
    /// Runs a synthetic keygen-and-prove operation on the given circuit, collecting data
    /// about the constraints and their assignments. Two additional syntheses record
    /// the region-relative assignments and selector enables that the circuit
    /// requests, independently of floor planning. One synthesizes
    /// `without_witnesses()` as key generation does: the closure of a fixed or a
    /// table assignment is run, the closure of an advice assignment is not, and the
    /// value of an instance cell is unknown. The other synthesizes the circuit as
    /// proving does: the closure of an advice assignment is run, that of a fixed or
    /// a table assignment is not, and instance cells have their values.
    /// Differences are reported by [`Self::verify`], not as synthesis errors.
    ///
    /// An error is returned only when the arguments cannot be used, or the circuit
    /// cannot be synthesized: when `Circuit::synthesize` or the floor planner returns
    /// one. A defect of a circuit that synthesizes is collected, and reported by
    /// [`Self::verify`].
    ///
    /// Returns [`Error::BoundsFailure`] if `MockProver` cannot index `2^k` rows.
    pub fn run<ConcreteCircuit: Circuit<F>>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: Vec<Vec<F>>,
    ) -> Result<Self, Error> {
        Self::run_replacing(k, circuit, instance, vec![], false)
    }

    /// Lists the advice cells of a circuit whose values a chip computes, in the
    /// order in which the circuit assigns them.
    ///
    /// These are the cells that a region assigns with
    /// [`Region::assign_advice`](crate::circuit::Region::assign_advice). A cell that
    /// is a copy of another, or that is bound to a constant or to an instance
    /// cell, is not among them: an equality constraint holds its value.
    ///
    /// A value that a region assigns across several cells with
    /// [`Region::assign_composite_advice`](crate::circuit::Region::assign_composite_advice)
    /// is listed before its cells, which are listed as any others are.
    ///
    /// Returns the errors that [`Self::run`] does.
    pub fn advice_sites<ConcreteCircuit: Circuit<F>>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: Vec<Vec<F>>,
    ) -> Result<Vec<AdviceSite>, Error> {
        let prover = Self::run_replacing(k, circuit, instance, vec![], true)?;
        Ok(prover.advice_sites.unwrap_or_default())
    }

    /// Runs as [`Self::run`] does, and tells each of `lies`.
    ///
    /// If [`Self::verify`] then succeeds, the constraints accepted the lies
    /// together.
    ///
    /// Returns the errors that [`Self::run`] does. A circuit whose witness
    /// generation cannot go on from a replacement returns the error that it stops
    /// with.
    pub fn run_with_lies<ConcreteCircuit: Circuit<F>>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: Vec<Vec<F>>,
        lies: &[Lie],
    ) -> Result<Self, Error> {
        Self::run_replacing(k, circuit, instance, lies.to_vec(), false)
    }

    /// Returns whether this prover told every lie that [`Self::run_with_lies`] was
    /// given.
    ///
    /// A lie is not told if the circuit does not assign its cell, or if it
    /// replaces an element of another field.
    pub fn lied(&self) -> bool {
        self.lied.iter().all(|lied| *lied)
    }

    fn run_replacing<ConcreteCircuit: Circuit<F>>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: Vec<Vec<F>>,
        lies: Vec<Lie>,
        list_advice_sites: bool,
    ) -> Result<Self, Error> {
        let n = row_count(k)?;
        // A lie that is overridden leaves the circuit the values that it computes,
        // and so those that a segment takes from a cell.
        let followed: Vec<_> = lies
            .iter()
            .filter(|lie| lie.kind == LieKind::Followed)
            .map(|lie| (lie.replaced, &*lie.replace as &dyn any::Any))
            .collect();

        let mut cs = ConstraintSystem::default();
        let config = ConcreteCircuit::configure(&mut cs);
        let cs = cs;

        if n < cs.minimum_rows() {
            return Err(Error::not_enough_rows_available(k));
        }

        if instance.len() != cs.num_instance_columns {
            return Err(Error::InvalidInstances);
        }

        let instance = instance
            .into_iter()
            .map(|instance| {
                if instance.len() > n - (cs.blinding_factors() + 1) {
                    return Err(Error::InstanceTooLarge);
                }

                let mut instance_values = vec![InstanceValue::Padding; n];
                for (idx, value) in instance.into_iter().enumerate() {
                    instance_values[idx] = InstanceValue::Assigned(value);
                }

                Ok(instance_values)
            })
            .collect::<Result<Vec<_>, _>>()?;

        // Fixed columns contain no blinding factors.
        let fixed = vec![vec![CellValue::Unassigned; n]; cs.num_fixed_columns];
        let selectors = vec![vec![false; n]; cs.num_selectors];
        // Advice columns contain blinding factors.
        let blinding_factors = cs.blinding_factors();
        let usable_rows = n - (blinding_factors + 1);
        let advice = vec![
            {
                let mut column = vec![CellValue::Unassigned; n];
                // Poison unusable rows.
                for (i, cell) in column.iter_mut().enumerate().skip(usable_rows) {
                    *cell = CellValue::Poison(i);
                }
                column
            };
            cs.num_advice_columns
        ];
        let permutation = permutation::keygen::Assembly::new(n, &cs.permutation);
        let constants = cs.constants.clone();

        let instance_value = |col: Column<Instance>, row: usize| {
            instance
                .get(col.index())
                .and_then(|values| values.get(row))
                .map(|v| circuit::Value::known(v.value()))
                .ok_or(Error::BoundsFailure)
        };
        // The requests of a circuit may not depend on which values are computed: a
        // proof is checked against a key that was generated computing no advice or
        // instance value, and is created computing no fixed value.
        let key_generation = footprint::collect_requests(
            &circuit.without_witnesses(),
            config.clone(),
            Pass::KeyGeneration,
            instance_value,
        )?;
        let proving = footprint::collect_proving_requests(
            circuit,
            config.clone(),
            &key_generation,
            &followed,
            instance_value,
        )?;

        let mut prover = MockProver {
            requested_regions: (vec![], vec![]),
            requested_tables: (vec![], vec![]),
            region_reads: vec![],
            region_placements: vec![],
            read_selectors: HashMap::new(),
            k,
            n: n as u32,
            cs,
            unusable_offsets: BTreeSet::new(),
            regions: vec![],
            current_region: None,
            namespaces: vec![],
            abandoned_regions: vec![],
            fixed,
            fixed_outside_regions: vec![],
            advice,
            instance,
            selectors,
            #[cfg(feature = "unstable-binary-circuits")]
            has_segments: !(key_generation.segments().footprints().is_empty()
                && proving.segments().footprints().is_empty()),
            #[cfg(feature = "unstable-binary-circuits")]
            segment_mismatches: key_generation
                .segments()
                .mismatches(proving.segments())
                .map(|(index, a, b)| {
                    let name = |segment: Option<&SegmentFootprint>| {
                        segment.map(|segment| segment.name.clone())
                    };
                    (index, name(a), name(b))
                })
                .collect(),
            #[cfg(feature = "unstable-binary-circuits")]
            segment_inputs: vec![],
            permutation,
            usable_rows: 0..usable_rows,
            lied: vec![false; lies.len()],
            lies,
            advice_sites: list_advice_sites.then(Vec::new),
        };

        // A circuit with segments of a binary circuit runs only on a backend that
        // uses no floor planner, so it is not checked as its floor planner lays it
        // out: each region gets rows of its own.
        #[cfg(feature = "unstable-binary-circuits")]
        let has_segments = prover.has_segments;
        #[cfg(not(feature = "unstable-binary-circuits"))]
        let has_segments = false;
        if has_segments {
            #[cfg(feature = "unstable-binary-circuits")]
            {
                let mut regions = vec![];
                let gap = region_gap(&prover.cs);
                let layouter = SegmentLayouter::new(
                    &mut prover,
                    constants,
                    gap,
                    proving.segments(),
                    &mut regions,
                );
                circuit.synthesize(config, layouter)?;
                prover.segment_inputs = proving
                    .segments()
                    .cell_inputs()
                    .map(|input| {
                        let (region, column, offset) = input.cell;
                        SegmentInputBits {
                            segment: (input.segment.0, input.segment.1.to_owned()),
                            input: input.name.to_owned(),
                            width: input.bits.len(),
                            column,
                            row: regions[region] + offset,
                            value: integer(input.bits),
                        }
                    })
                    .collect();
            }
        } else {
            ConcreteCircuit::FloorPlanner::synthesize(&mut prover, circuit, config, constants)?;
        }
        prover.abandon_open_region();

        // Preserve the raw selectors until the gate and lookup input reads of the
        // requested regions have been evaluated.
        let placements = prover
            .regions
            .iter()
            .map(|region| RegionPlacement {
                name: region.name.clone(),
                namespaces: region.namespaces.clone(),
                cells: region.cells.iter().copied().collect(),
                selectors: region
                    .enabled_selectors
                    .iter()
                    .flat_map(|(selector, rows)| rows.iter().map(|&row| (selector.0, row)))
                    .collect(),
                advice_origins: region.advice_origins.clone(),
            })
            .collect::<Vec<_>>();
        prover.requested_tables = (key_generation.tables().to_vec(), proving.tables().to_vec());
        prover.unusable_offsets = [&key_generation, &proving]
            .into_iter()
            .flat_map(|requests| requests.unusable_offsets())
            .map(|(index, name, offset)| (index, name.to_owned(), offset))
            .collect();
        prover.region_reads = key_generation.reads(&prover.cs);
        prover.read_selectors = prover
            .region_reads
            .iter()
            .flat_map(|reads| &reads.selectors)
            .filter_map(|read| {
                Some((
                    read.selector,
                    selector_of(&prover.cs, read.constraint, read.selector)?,
                ))
            })
            .collect();
        prover.region_placements = placement::placed(
            key_generation.regions(),
            key_generation.order(),
            &placements,
        );
        prover.requested_regions = (key_generation.into_regions(), proving.into_regions());

        let (cs, selector_polys) = prover.cs.compress_selectors(prover.selectors.clone());
        prover.cs = cs;
        prover.fixed.extend(selector_polys.into_iter().map(|poly| {
            let mut v = vec![CellValue::Unassigned; n];
            for (v, p) in v.iter_mut().zip(&poly[..]) {
                *v = CellValue::Assigned(*p);
            }
            v
        }));

        Ok(prover)
    }

    /// The failures of the segments of the binary circuit.
    ///
    /// The gates of a segment are satisfied by construction, because this prover
    /// computes every bit that a gate defines, and so is a cell that is assigned
    /// from bits. What can fail is the part that the circuit supplies: a segment
    /// that is not the one that a key fixes, and a cell that a segment takes as an
    /// input and that does not hold the bits of the input.
    #[cfg(feature = "unstable-binary-circuits")]
    fn segment_failures(&self) -> Vec<VerifyFailure> {
        let mismatches =
            self.segment_mismatches
                .iter()
                .map(|(index, without_witnesses, with_witnesses)| {
                    VerifyFailure::SegmentShapeMismatch {
                        segment_index: *index,
                        without_witnesses: without_witnesses.clone(),
                        with_witnesses: with_witnesses.clone(),
                    }
                });
        let inputs = self.segment_inputs.iter().filter_map(|input| {
            let held = match input.column.column_type() {
                Any::Advice => &self.advice,
                Any::Fixed => &self.fixed,
                Any::Instance => return None,
            }
            .get(input.column.index())
            .and_then(|column| column.get(input.row));
            (held != Some(&CellValue::Assigned(input.value))).then(|| {
                VerifyFailure::SegmentInputOutOfRange {
                    segment_index: input.segment.0,
                    segment_name: input.segment.1.clone(),
                    input: input.input.clone(),
                    width: input.width,
                    column: input.column.into(),
                    location: FailureLocation::find(
                        &self.regions,
                        input.row,
                        HashSet::from([input.column]),
                    ),
                }
            })
        });
        mismatches.chain(inputs).collect()
    }

    /// Returns `Ok(())` if this `MockProver` is satisfied, or a list of errors indicating
    /// the reasons that the circuit is not satisfied.
    ///
    /// Note: When writing positive tests (i.e. checking that a circuit is valid), prefer using
    /// [`MockProver::assert_satisfied`] which provides more readable error output. This method
    /// is primarily intended for writing negative tests to check that specific invalid circuit
    /// constructions fail with expected errors.
    pub fn verify(&self) -> Result<(), Vec<VerifyFailure>> {
        let n = self.n;

        let mut errors = Vec::new();
        #[cfg(feature = "unstable-binary-circuits")]
        errors.extend(self.segment_failures());
        let (key_generation, proving) = &self.requested_regions;
        // A region's origin is always offset zero. A read before it is an error,
        // even if placement happens to put an assigned cell at the corresponding
        // physical address.
        for (region_index, (region, reads)) in
            key_generation.iter().zip(&self.region_reads).enumerate()
        {
            for &(column, offset) in reads.required.iter().filter(|(_, offset)| *offset < 0) {
                errors.push(VerifyFailure::CellBeforeRegion {
                    region: (region_index, region.name.clone()).into(),
                    column: column.into(),
                    offset,
                });
            }
        }
        let empty_cells = Default::default();
        let empty_selectors = Default::default();
        let mut mismatched = BTreeSet::new();
        for region_index in 0..key_generation.len().max(proving.len()) {
            let a = key_generation.get(region_index);
            let b = proving.get(region_index);
            let a_cells = a.map_or(&empty_cells, |r| &r.cells);
            let b_cells = b.map_or(&empty_cells, |r| &r.cells);
            let a_selectors = a.map_or(&empty_selectors, |r| &r.selectors);
            let b_selectors = b.map_or(&empty_selectors, |r| &r.selectors);
            let a_references = a.map_or(&empty_cells, |r| &r.references);
            let b_references = b.map_or(&empty_cells, |r| &r.references);
            if a.is_none()
                || b.is_none()
                || a_cells != b_cells
                || a_selectors != b_selectors
                || a_references != b_references
            {
                let cell = |&(col, offset): &(Column<Any>, usize)| (col.into(), offset);
                // A usable offset is below `2^31`.
                let read = |&(col, offset): &(Column<Any>, usize)| (col.into(), offset as i64);
                mismatched.insert(region_index);
                errors.push(VerifyFailure::RegionShapeMismatch {
                    region_index,
                    without_witnesses: a.map(|r| r.name.clone()),
                    with_witnesses: b.map(|r| r.name.clone()),
                    only_without_cells: a_cells.difference(b_cells).map(cell).collect(),
                    only_with_cells: b_cells.difference(a_cells).map(cell).collect(),
                    only_without_reads: a_references.difference(b_references).map(read).collect(),
                    only_with_reads: b_references.difference(a_references).map(read).collect(),
                    only_without_selectors: a_selectors.difference(b_selectors).copied().collect(),
                    only_with_selectors: b_selectors.difference(a_selectors).copied().collect(),
                });
            }
        }
        // A floor planner places each region as the circuit requested it. A region
        // that is one thing as key generation and another as proving is reported as
        // that, and is placed as proving requested it.
        errors.extend(
            key_generation
                .iter()
                .zip(&self.region_placements)
                .enumerate()
                .filter(|(index, (_, placement))| {
                    **placement == Placement::Absent && !mismatched.contains(index)
                })
                .map(|(index, (region, _))| VerifyFailure::RegionNotPlaced {
                    region: (index, region.name.clone()).into(),
                }),
        );
        errors.extend(self.unusable_offsets.iter().map(|(index, name, offset)| {
            VerifyFailure::RegionOffsetOutOfRange {
                region: (*index, name.clone()).into(),
                offset: *offset,
            }
        }));
        {
            // The cells assigned outside any region have one owner, as the cells of a
            // region do. It comes before the regions, whenever its cells were assigned.
            let mut outside = self.fixed_outside_regions.clone();
            outside.sort_unstable();
            let region = |index: usize| (index, self.regions[index].name.clone());
            let cell_owner = |index: Option<usize>| match index {
                Some(index) => metadata::CellOwner::Region(region(index).into()),
                None => metadata::CellOwner::OutsideRegion,
            };
            for (index, cells) in iter::once((None, &outside)).chain(
                self.regions
                    .iter()
                    .enumerate()
                    .map(|(index, region)| (Some(index), &region.cells)),
            ) {
                for writes in cells.chunk_by(|a, b| a == b) {
                    let (column, row) = writes[0];
                    if writes.len() > 1 {
                        errors.push(VerifyFailure::CellAssignedMultipleTimes {
                            region: cell_owner(index),
                            column,
                            row,
                        });
                    }
                }
            }

            // The footprint of a region is the cells that it assigns, the selectors
            // that it enables, and the cells and the selectors that the constraints it
            // uses read, assigned and enabled by it or not. No two footprints share a
            // cell or a selector, and none has a cell assigned outside any region.
            let reads: HashMap<_, _> = self
                .region_reads
                .iter()
                .zip(&self.region_placements)
                .filter_map(|(reads, placement)| {
                    let Placed { region, origin } = placement.placed()?;
                    Some((region, (reads, origin)))
                })
                .collect();
            let mut holders: HashMap<(RegionColumn, usize), Option<usize>> = outside
                .iter()
                .map(|&(column, row)| ((column.into(), row), None))
                .collect();
            for (index, placed) in self.regions.iter().enumerate() {
                let mut footprint: BTreeSet<(RegionColumn, usize)> = placed
                    .cells
                    .iter()
                    .map(|&(column, row)| (column.into(), row))
                    .collect();
                footprint.extend(
                    placed
                        .enabled_selectors
                        .iter()
                        .flat_map(|(&selector, rows)| rows.iter().map(move |&row| (selector, row)))
                        .map(|(selector, row)| (selector.into(), row)),
                );
                if let Some(&(reads, origin)) = reads.get(&index) {
                    footprint.extend(reads.cells.iter().filter_map(|read| {
                        let offset = usize::try_from(read.cell_offset).ok()?;
                        Some((read.column.into(), origin + offset))
                    }));
                    footprint.extend(reads.selectors.iter().filter_map(|read| {
                        let selector = *self.read_selectors.get(&read.selector)?;
                        Some((selector.into(), origin + read.constraint_offset))
                    }));
                }
                for (column, row) in footprint {
                    let first = *holders.entry((column, row)).or_insert(Some(index));
                    if first != Some(index) {
                        errors.push(VerifyFailure::RegionFootprintsOverlap {
                            first_region: cell_owner(first),
                            other_region: region(index).into(),
                            column,
                            row,
                        });
                    }
                }
            }
        }

        errors.extend(
            self.abandoned_regions
                .iter()
                .map(|&index| VerifyFailure::RegionAbandoned {
                    region: (index, self.regions[index].name.clone()).into(),
                }),
        );

        // Advice ownership follows surviving terms, not every query in a gate or a
        // lookup input that happens to mention an enabled selector. Check the
        // assignments of the logical region, never a value supplied by another
        // physical region.
        for (region_index, (region, reads)) in
            key_generation.iter().zip(&self.region_reads).enumerate()
        {
            let advice_reads = reads
                .cells
                .iter()
                .filter(|read| read.column.column_type() == &Any::Advice);
            for read in advice_reads {
                // Negative reads already have one CellBeforeRegion diagnostic above.
                let Ok(offset) = usize::try_from(read.cell_offset) else {
                    continue;
                };
                if !region.cells.contains(&(read.column, offset)) {
                    let region = (region_index, region.name.clone()).into();
                    let offset =
                        isize::try_from(offset).expect("cell offset does not fit in isize");
                    let user = match read.constraint {
                        Constraint::Gate(gate_index) => {
                            (gate_index, self.cs.gates[gate_index].name()).into()
                        }
                        Constraint::Lookup(lookup_index) => {
                            metadata::Lookup::from(lookup_index).into()
                        }
                    };
                    errors.push(VerifyFailure::CellNotAssigned {
                        user,
                        region,
                        user_offset: read.constraint_offset,
                        column: read.column,
                        offset,
                    });
                }
            }
        }

        // An instance cell that a gate reads where a region enables its selector must
        // be one that the circuit was given.
        let selector_errors = self.regions.iter().enumerate().flat_map(|(r_i, r)| {
            r.enabled_selectors.iter().flat_map(move |(selector, at)| {
                // Find the gates enabled by this selector
                self.cs
                    .gates
                    .iter()
                    // Assume that if a queried selector is enabled, the user wants to use the
                    // corresponding gate in some way.
                    //
                    // TODO: This will trip up on the reverse case, where leaving a selector
                    // un-enabled keeps a gate enabled. We could alternatively require that
                    // every selector is explicitly enabled or disabled on every row? But that
                    // seems messy and confusing.
                    .enumerate()
                    .filter(move |(_, g)| g.queried_selectors().contains(selector))
                    .flat_map(move |(gate_index, gate)| {
                        at.iter().flat_map(move |selector_row| {
                            gate.queried_cells().iter().filter_map(move |cell| {
                                // Determine where this cell should have been assigned.
                                // Selectors are queried with no rotation.
                                let cell_row = util::rotated_row(n, *selector_row, cell.rotation);

                                match cell.column.column_type() {
                                    // The advice cells that a region must assign are
                                    // checked above, and a fixed cell that a region
                                    // does not assign is zero.
                                    Any::Advice | Any::Fixed => None,
                                    Any::Instance => {
                                        // Handle instance cells, which are not in the region.
                                        let instance_value =
                                            &self.instance[cell.column.index()][cell_row];
                                        match instance_value {
                                            InstanceValue::Assigned(_) => None,
                                            _ => Some(VerifyFailure::InstanceCellNotAssigned {
                                                gate: (gate_index, gate.name()).into(),
                                                region: (r_i, r.name.clone()).into(),
                                                gate_offset: *selector_row,
                                                column: cell.column.try_into().unwrap(),
                                                row: cell_row,
                                            }),
                                        }
                                    }
                                }
                            })
                        })
                    })
            })
        });

        // Check that all gates are satisfied for all rows.
        let gate_errors =
            self.cs
                .gates
                .iter()
                .enumerate()
                .flat_map(|(gate_index, gate)| {
                    (0..n as usize).flat_map(move |row| {
                        let load_fixed = util::load(n, row, &self.cs.fixed_queries, &self.fixed);
                        let load_advice = util::load(n, row, &self.cs.advice_queries, &self.advice);
                        let load_instance =
                            util::load_instance(n, row, &self.cs.instance_queries, &self.instance);
                        gate.polynomials().iter().enumerate().filter_map(
                            move |(poly_index, poly)| match poly
                                .evaluate(
                                    &|scalar| GateValue::fixed(Value::Real(scalar)),
                                    &|_| {
                                        panic!("virtual selectors are removed during optimization")
                                    },
                                    &|query| GateValue::fixed(load_fixed(query)),
                                    &|query| GateValue::witness(load_advice(query)),
                                    &|query| GateValue::witness(load_instance(query)),
                                    &|a| -a,
                                    &|a, b| a + b,
                                    &|a, b| a * b,
                                    &|a, scalar| a * scalar,
                                )
                                .value
                            {
                                Value::Real(x) if x.is_zero_vartime() => None,
                                Value::Real(_) => Some(VerifyFailure::ConstraintNotSatisfied {
                                    constraint: (
                                        (gate_index, gate.name()).into(),
                                        poly_index,
                                        gate.constraint_name(poly_index),
                                    )
                                        .into(),
                                    location: FailureLocation::find_expressions(
                                        &self.cs,
                                        &self.regions,
                                        row,
                                        Some(poly).into_iter(),
                                    ),
                                    cell_values: util::cell_values(
                                        gate,
                                        poly,
                                        util::load(n, row, &self.cs.fixed_queries, &self.fixed),
                                        util::load(n, row, &self.cs.advice_queries, &self.advice),
                                        util::load_instance(
                                            n,
                                            row,
                                            &self.cs.instance_queries,
                                            &self.instance,
                                        ),
                                    ),
                                }),
                                Value::Poison => Some(VerifyFailure::ConstraintPoisoned {
                                    constraint: (
                                        (gate_index, gate.name()).into(),
                                        poly_index,
                                        gate.constraint_name(poly_index),
                                    )
                                        .into(),
                                }),
                            },
                        )
                    })
                });

        // The two syntheses assign the same tables unless the circuit depends on its
        // values, so an inconsistency of both is reported once.
        let (without, with) = &self.requested_tables;
        let mut table_errors = table_inconsistencies(without);
        for error in table_inconsistencies(with) {
            if !table_errors.contains(&error) {
                table_errors.push(error);
            }
        }
        errors.extend(table_errors);

        // A lookup into a table column with unassigned rows can succeed because
        // unassigned fixed cells evaluate to zero. Check assignment before evaluating
        // membership.
        let table_columns: std::collections::BTreeSet<_> = self
            .cs
            .lookups
            .iter()
            .flat_map(|lookup| {
                lookup.table_expressions.iter().map(|expr| match expr {
                    // ConstraintSystem::lookup constructs the table side from TableColumns.
                    Expression::Fixed(query) => self.cs.fixed_queries[query.index].0,
                    _ => unreachable!("lookup tables consist of fixed column queries"),
                })
            })
            .collect();
        for column in table_columns {
            if self.fixed[column.index()][self.usable_rows.clone()]
                .iter()
                .any(|cell| matches!(cell, CellValue::Unassigned))
            {
                errors.push(VerifyFailure::TableColumnNotAssigned {
                    column: Column::<Any>::from(column).into(),
                });
            }
        }

        // Check that all lookups exist in their respective tables.
        let lookup_errors =
            self.cs
                .lookups
                .iter()
                .enumerate()
                .flat_map(|(lookup_index, lookup)| {
                    let load = |expression: &Expression<F>, row| {
                        expression.evaluate(
                            &|scalar| Value::Real(scalar),
                            &|_| panic!("virtual selectors are removed during optimization"),
                            &|query| {
                                let query = self.cs.fixed_queries[query.index];
                                let column_index = query.0.index();
                                self.fixed[column_index][util::rotated_row(n, row, query.1)].into()
                            },
                            &|query| {
                                let query = self.cs.advice_queries[query.index];
                                let column_index = query.0.index();
                                self.advice[column_index][util::rotated_row(n, row, query.1)].into()
                            },
                            &|query| {
                                let query = self.cs.instance_queries[query.index];
                                let column_index = query.0.index();
                                Value::Real(
                                    self.instance[column_index][util::rotated_row(n, row, query.1)]
                                        .value(),
                                )
                            },
                            &|a| -a,
                            &|a, b| a + b,
                            &|a, b| a * b,
                            &|a, scalar| a * scalar,
                        )
                    };

                    assert!(lookup.table_expressions.len() == lookup.input_expressions.len());
                    assert!(self.usable_rows.end > 0);

                    // We optimize on the basis that the table might have been filled so that the last
                    // usable row now has the fill contents (it doesn't matter if there was no filling).
                    // Note that this "fill row" necessarily exists in the table, and we use that fact to
                    // slightly simplify the optimization: we're only trying to check that all input rows
                    // are contained in the table, and so we can safely just drop input rows that
                    // match the fill row.
                    let fill_row: Vec<_> = lookup
                        .table_expressions
                        .iter()
                        .map(move |c| load(c, self.usable_rows.end - 1))
                        .collect();

                    // In the real prover, the lookup expressions are never enforced on
                    // unusable rows, due to the (1 - (l_last(X) + l_blind(X))) term.
                    let mut table: Vec<Vec<_>> = self
                        .usable_rows
                        .clone()
                        .filter_map(|table_row| {
                            let t = lookup
                                .table_expressions
                                .iter()
                                .map(move |c| load(c, table_row))
                                .collect();

                            if t != fill_row {
                                Some(t)
                            } else {
                                None
                            }
                        })
                        .collect();
                    table.sort_unstable();

                    let mut inputs: Vec<(Vec<_>, usize)> = self
                        .usable_rows
                        .clone()
                        .filter_map(|input_row| {
                            let t = lookup
                                .input_expressions
                                .iter()
                                .map(move |c| load(c, input_row))
                                .collect();

                            if t != fill_row {
                                // Also keep track of the original input row, since we're going to sort.
                                Some((t, input_row))
                            } else {
                                None
                            }
                        })
                        .collect();
                    inputs.sort_unstable();

                    let mut i = 0;
                    inputs
                        .iter()
                        .filter_map(move |(input, input_row)| {
                            while i < table.len() && &table[i] < input {
                                i += 1;
                            }
                            if i == table.len() || &table[i] > input {
                                assert!(table.binary_search(input).is_err());

                                Some(VerifyFailure::Lookup {
                                    lookup_index,
                                    location: FailureLocation::find_expressions(
                                        &self.cs,
                                        &self.regions,
                                        *input_row,
                                        lookup.input_expressions.iter(),
                                    ),
                                })
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                });

        // Check that permutations preserve the original values of the cells.
        let perm_errors = {
            // Original values of columns involved in the permutation.
            let original = |column, row| {
                self.cs
                    .permutation
                    .get_columns()
                    .get(column)
                    .map(|c: &Column<Any>| match c.column_type() {
                        Any::Advice => self.advice[c.index()][row],
                        Any::Fixed => self.fixed[c.index()][row],
                        Any::Instance => {
                            let cell: &InstanceValue<F> = &self.instance[c.index()][row];
                            CellValue::Assigned(cell.value())
                        }
                    })
                    .unwrap()
            };

            // Iterate over each column of the permutation
            self.permutation
                .mapping
                .iter()
                .enumerate()
                .flat_map(move |(column, values)| {
                    // Iterate over each row of the column to check that the cell's
                    // value is preserved by the mapping.
                    values.iter().enumerate().filter_map(move |(row, cell)| {
                        let original_cell = original(column, row);
                        let permuted_cell = original(cell.0, cell.1);
                        let location = || {
                            let columns = self.cs.permutation.get_columns();
                            let column = columns.get(column).unwrap();
                            (
                                (*column).into(),
                                FailureLocation::find(
                                    &self.regions,
                                    row,
                                    Some(column).into_iter().cloned().collect(),
                                ),
                            )
                        };
                        let unassigned = |cell| matches!(cell, CellValue::Unassigned);
                        if unassigned(original_cell) && *cell != (column, row) {
                            let (column, location) = location();
                            Some(VerifyFailure::EqualityOnUnassignedCell { column, location })
                        } else if original_cell == permuted_cell || unassigned(permuted_cell) {
                            // A cell that was never assigned has no value to preserve,
                            // and is reported itself.
                            None
                        } else {
                            let (column, location) = location();
                            Some(VerifyFailure::Permutation { column, location })
                        }
                    })
                })
        };

        errors.extend(
            selector_errors
                .chain(gate_errors)
                .chain(lookup_errors)
                .chain(perm_errors),
        );
        if errors.is_empty() {
            Ok(())
        } else {
            // Remove any duplicate `ConstraintPoisoned` errors (we check all unavailable
            // rows in case the trigger is row-specific, but the error message only points
            // at the constraint).
            errors.dedup_by(|a, b| match (a, b) {
                (
                    a @ VerifyFailure::ConstraintPoisoned { .. },
                    b @ VerifyFailure::ConstraintPoisoned { .. },
                ) => a == b,
                _ => false,
            });
            Err(errors)
        }
    }

    /// Panics if the circuit being checked by this `MockProver` is not satisfied.
    ///
    /// Any verification failures will be pretty-printed to stderr before the function
    /// panics.
    ///
    /// Apart from the stderr output, this method is equivalent to:
    /// ```ignore
    /// assert_eq!(prover.verify(), Ok(()));
    /// ```
    pub fn assert_satisfied(&self) {
        if let Err(errs) = self.verify() {
            for err in errs {
                err.emit(self);
                eprintln!();
            }
            panic!("circuit was not satisfied");
        }
    }
}

/// The offsets at which a lookup table assigns one of its columns.
struct TableColumnOffsets {
    /// The first offset at which the table does not assign the column, if the table
    /// assigns it at a later one.
    skipped: Option<usize>,
    /// The last offset at which the table assigns the column.
    last: usize,
}

/// Returns the inconsistencies of the `assign_table` calls of one synthesis, table by
/// table: the cells that a table assigns more than once, the offsets that it skips in
/// a column, the different lengths of its columns, and the columns that an earlier
/// table also assigns.
fn table_inconsistencies(tables: &[TableFootprint]) -> Vec<VerifyFailure> {
    let metadata_column =
        |column: TableColumn| metadata::Column::from(Column::<Any>::from(column.inner()));
    let metadata_table = |index: usize| metadata::Table::from((index, tables[index].name.as_str()));

    let mut errors = vec![];
    let mut first_tables = BTreeMap::new();
    for (index, table) in tables.iter().enumerate() {
        let mut columns = BTreeMap::<TableColumn, TableColumnOffsets>::new();
        // The cells are in the order of their offsets within each column.
        for (&(column, offset), &assignments) in &table.cells {
            match columns.entry(column) {
                Entry::Vacant(entry) => {
                    entry.insert(TableColumnOffsets {
                        skipped: (offset != 0).then_some(0),
                        last: offset,
                    });
                }
                Entry::Occupied(mut entry) => {
                    let offsets = entry.get_mut();
                    if offsets.skipped.is_none() && offset != offsets.last + 1 {
                        offsets.skipped = Some(offsets.last + 1);
                    }
                    offsets.last = offset;
                }
            }
            if assignments > 1 {
                errors.push(VerifyFailure::TableCellAssignedMultipleTimes {
                    table: metadata_table(index),
                    column: metadata_column(column),
                    offset,
                });
            }
        }
        errors.extend(columns.iter().filter_map(|(&column, offsets)| {
            offsets
                .skipped
                .map(|offset| VerifyFailure::TableColumnOffsetNotAssigned {
                    table: metadata_table(index),
                    column: metadata_column(column),
                    offset,
                })
        }));
        let mut last_offsets = columns.values().map(|offsets| offsets.last);
        if let Some(first) = last_offsets.next() {
            if last_offsets.any(|last| last != first) {
                errors.push(VerifyFailure::TableColumnLengthsDiffer {
                    table: metadata_table(index),
                    last_offsets: columns
                        .iter()
                        .map(|(&column, offsets)| (metadata_column(column), offsets.last))
                        .collect(),
                });
            }
        }
        for &column in columns.keys() {
            match first_tables.entry(column) {
                Entry::Vacant(entry) => {
                    entry.insert(index);
                }
                Entry::Occupied(entry) => {
                    errors.push(VerifyFailure::TableColumnAssignedInMultipleTables {
                        first_table: metadata_table(*entry.get()),
                        other_table: metadata_table(index),
                        column: metadata_column(column),
                    });
                }
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    mod abandoned_region;
    mod advice_ownership;
    mod composite_advice;
    mod duplicate_assignments;
    mod equality;
    mod lies;
    mod outside_regions;
    mod poison;
    // The floor planners add an offset to the start of a region without a check, and
    // panic in a build with overflow checks. Debug assertions are taken to say whether
    // the build has them, as they do in the default profiles.
    #[cfg(not(debug_assertions))]
    mod region_offsets;
    mod region_overlap;
    mod region_placement;
    mod region_shape;
    mod tables;
    mod value_dependent_shape;

    use std::iter;

    use group::ff::Field;
    use pasta_curves::Fp;

    use super::{metadata, row_count, FailureLocation, MockProver, Placement, VerifyFailure};
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        plonk::{
            Advice, Any, Circuit, Column, ConstraintSystem, Error, Expression, Selector,
            TableColumn,
        },
        poly::Rotation,
    };

    #[test]
    fn footprint_uses_only_the_fixed_values_that_its_region_assigns() {
        #[derive(Clone)]
        struct FixedConfig {
            advice: Column<Advice>,
            fixed: Column<crate::plonk::Fixed>,
            table: TableColumn,
        }

        #[derive(Clone)]
        struct FixedCircuit;

        impl Circuit<Fp> for FixedCircuit {
            type Config = FixedConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                self.clone()
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let advice = meta.advice_column();
                let fixed = meta.fixed_column();
                let table = meta.lookup_table_column();
                meta.create_gate("fixed mask", |meta| {
                    let mask = meta.query_fixed(fixed);
                    let current = meta.query_advice(advice, Rotation::cur());
                    let previous = meta.query_advice(advice, Rotation::prev());
                    vec![mask * (current + previous)]
                });
                FixedConfig {
                    advice,
                    fixed,
                    table,
                }
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "prefix",
                    |mut region| {
                        region.assign_advice(
                            || "reserve rows",
                            config.advice,
                            2,
                            || Value::known(Fp::ZERO),
                        )?;
                        Ok(())
                    },
                )?;
                layouter.assign_table(
                    || "intervening table",
                    |mut table| {
                        table.assign_cell(|| "zero", config.table, 0, || Value::known(Fp::ZERO))
                    },
                )?;
                layouter.assign_region(
                    || "target with leading holes",
                    |mut region| {
                        region.assign_advice(
                            || "only assignment",
                            config.advice,
                            2,
                            || Value::known(Fp::ZERO),
                        )?;
                        Ok(())
                    },
                )?;
                // This region is laid out over the rows of the target, which is not a
                // valid layout: it switches the gate on at a row whose advice cells it
                // does not assign. The target does not assign the mask, so the mask is
                // zero in the target whatever this region writes at that row.
                layouter.assign_region(
                    || "later fixed mask",
                    |mut region| {
                        region.assign_fixed(
                            || "active at target's assigned row",
                            config.fixed,
                            5,
                            || Value::known(Fp::ONE),
                        )?;
                        Ok(())
                    },
                )
            }
        }

        let prover = MockProver::run(4, &FixedCircuit, vec![]).unwrap();
        let advice: Column<Any> = {
            let mut cs = ConstraintSystem::<Fp>::default();
            FixedCircuit::configure(&mut cs).advice.into()
        };
        // The other region's mask is laid at the target's local row two. The gate
        // stays off at every row of the target.
        let (requests, _) = &prover.requested_regions;
        assert_eq!(requests[1].name, "target with leading holes");
        let target = &prover.region_reads[1];
        assert!(target.required.iter().all(|(column, _)| *column != advice));
        // The mask region has leading holes too: its origin is not the row of its
        // only assignment, where its own coefficient switches the gate on.
        assert_eq!(requests[2].name, "later fixed mask");
        let mask = &prover.region_reads[2];
        assert!(mask.required.contains(&(advice, 4)));
        assert!(mask.required.contains(&(advice, 5)));
        assert!(!mask.required.contains(&(advice, 3)));
        // The region that assigns the coefficient uses the gate, so it must assign
        // the advice cells that the gate reads there. One of them is a cell of the
        // target as well.
        assert_eq!(
            prover.verify(),
            Err(iter::once(VerifyFailure::RegionFootprintsOverlap {
                first_region: metadata::Region::from((2, "target with leading holes")).into(),
                other_region: (3, "later fixed mask").into(),
                column: advice.into(),
                row: 5,
            })
            .chain(
                [4, 5]
                    .into_iter()
                    .map(|offset| VerifyFailure::CellNotAssigned {
                        user: (0, "fixed mask").into(),
                        region: (2, "later fixed mask".to_owned()).into(),
                        user_offset: 5,
                        column: advice,
                        offset,
                    })
            )
            .collect())
        );
    }

    #[test]
    fn a_footprint_that_matches_no_placed_region_uses_the_fixed_values_that_it_assigns() {
        #[derive(Clone)]
        struct FixedConfig {
            marker: Column<crate::plonk::Fixed>,
            mask: Column<crate::plonk::Fixed>,
        }

        struct FixedCircuit {
            mask: Fp,
        }

        impl Circuit<Fp> for FixedCircuit {
            type Config = FixedConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self { mask: self.mask }
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let advice = meta.advice_column();
                let marker = meta.fixed_column();
                let mask = meta.fixed_column();
                meta.create_gate("mask", |meta| {
                    vec![meta.query_fixed(mask) * meta.query_advice(advice, Rotation::prev())]
                });
                FixedConfig { marker, mask }
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                // The two fixed-only signatures are indistinguishable under a
                // translation, despite having an otherwise matching call order, so
                // neither region is matched to one that the floor planner placed.
                for _ in 0..2 {
                    layouter.assign_region(
                        || "ambiguous",
                        |mut region| {
                            region.assign_fixed(
                                || "marker",
                                config.marker,
                                0,
                                || Value::known(Fp::ZERO),
                            )?;
                            region.assign_fixed(
                                || "mask",
                                config.mask,
                                0,
                                || Value::known(self.mask),
                            )?;
                            Ok(())
                        },
                    )?;
                }
                Ok(())
            }
        }

        // A region has the value of the mask that it assigned, wherever it is placed.
        // A mask of zero removes the read before the region, and a mask of one
        // keeps it.
        for kept in [false, true] {
            let mask = Fp::from(u64::from(kept));
            let prover = MockProver::run(4, &FixedCircuit { mask }, vec![]).unwrap();
            assert_eq!(prover.region_placements, vec![Placement::Unidentified; 2]);
            for reads in &prover.region_reads {
                assert_eq!(reads.required.iter().any(|(_, row)| *row == -1), kept,);
            }
            if kept {
                assert!(prover
                    .verify()
                    .unwrap_err()
                    .iter()
                    .any(|failure| { matches!(failure, VerifyFailure::CellBeforeRegion { .. }) }));
            } else {
                assert_eq!(prover.verify(), Ok(()));
            }
        }
    }

    #[test]
    fn run_rejects_a_domain_that_it_cannot_index() {
        struct Empty;

        impl Circuit<Fp> for Empty {
            type Config = ();
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(_meta: &mut ConstraintSystem<Fp>) -> Self::Config {}

            fn synthesize(
                &self,
                _config: Self::Config,
                _layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                Ok(())
            }
        }

        // `2^31` rows fit neither an `i32` nor, from `2^usize::BITS`, a `usize`.
        for k in [31, 32, usize::BITS - 1, usize::BITS, u32::MAX] {
            assert!(matches!(row_count(k), Err(Error::BoundsFailure)));
            assert!(matches!(
                MockProver::run(k, &Empty, vec![]),
                Err(Error::BoundsFailure)
            ));
        }
        // The largest circuit that `run` accepts is too large to allocate in a test.
        assert!(matches!(row_count(30), Ok(n) if n == 1 << 30));
        assert_eq!(MockProver::run(4, &Empty, vec![]).unwrap().verify(), Ok(()));
    }

    #[test]
    fn unassigned_cell() {
        const K: u32 = 4;

        #[derive(Clone)]
        struct FaultyCircuitConfig {
            a: Column<Advice>,
            q: Selector,
        }

        struct FaultyCircuit {}

        impl Circuit<Fp> for FaultyCircuit {
            type Config = FaultyCircuitConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let a = meta.advice_column();
                let b = meta.advice_column();
                let q = meta.selector();

                meta.create_gate("Equality check", |cells| {
                    let a = cells.query_advice(a, Rotation::prev());
                    let b = cells.query_advice(b, Rotation::cur());
                    let q = cells.query_selector(q);

                    // If q is enabled, a and b must be assigned to.
                    vec![q * (a - b)]
                });

                FaultyCircuitConfig { a, q }
            }

            fn without_witnesses(&self) -> Self {
                Self {}
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "Faulty synthesis",
                    |mut region| {
                        // Enable the equality gate.
                        config.q.enable(&mut region, 1)?;

                        // Assign a = 0.
                        region.assign_advice(|| "a", config.a, 0, || Value::known(Fp::ZERO))?;

                        // BUG: Forget to assign b = 0! This could go unnoticed during
                        // development, because cell values default to zero, which in this
                        // case is fine, but for other assignments would be broken.
                        Ok(())
                    },
                )
            }
        }

        let prover = MockProver::run(K, &FaultyCircuit {}, vec![]).unwrap();
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::CellNotAssigned {
                user: (0, "Equality check").into(),
                region: (0, "Faulty synthesis".to_owned()).into(),
                user_offset: 1,
                column: Column::new(1, Any::Advice),
                offset: 1,
            }])
        );
    }

    #[test]
    fn unassigned_cell_in_selector_only_region() {
        const K: u32 = 4;

        #[derive(Clone)]
        struct FaultyCircuitConfig {
            q: Selector,
        }

        struct FaultyCircuit {}

        impl Circuit<Fp> for FaultyCircuit {
            type Config = FaultyCircuitConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let a = meta.advice_column();
                let q = meta.selector();

                meta.create_gate("Zero check", |cells| {
                    let a = cells.query_advice(a, Rotation::cur());
                    let q = cells.query_selector(q);

                    // If q is enabled, a must be assigned to.
                    vec![q * a]
                });

                FaultyCircuitConfig { q }
            }

            fn without_witnesses(&self) -> Self {
                Self {}
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "Faulty synthesis",
                    |mut region| {
                        // Enable the gate.
                        config.q.enable(&mut region, 0)?;

                        // BUG: Forget to assign a = 0! This could go unnoticed during
                        // development, because cell values default to zero, but the
                        // region now contains a selector and no cells at all.
                        Ok(())
                    },
                )
            }
        }

        let prover = MockProver::run(K, &FaultyCircuit {}, vec![]).unwrap();
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::CellNotAssigned {
                user: (0, "Zero check").into(),
                region: (0, "Faulty synthesis".to_owned()).into(),
                user_offset: 0,
                column: Column::new(0, Any::Advice),
                offset: 0,
            }])
        );
    }

    #[test]
    fn missing_lookup_table_columns() {
        // A tuple lookup and a second lookup share the first table column. Both
        // inputs are zero, so membership alone cannot detect a missing table.
        struct Tables {
            loaded: usize,
        }

        impl Circuit<Fp> for Tables {
            type Config = [TableColumn; 2];
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self {
                    loaded: self.loaded,
                }
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let tables = [meta.lookup_table_column(), meta.lookup_table_column()];
                let _unused = meta.lookup_table_column();
                meta.lookup(|_| {
                    tables
                        .map(|col| (Expression::Constant(Fp::ZERO), col))
                        .into()
                });
                meta.lookup(|_| vec![(Expression::Constant(Fp::ZERO), tables[0])]);
                tables
            }

            fn synthesize(
                &self,
                tables: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                for column in tables.into_iter().take(self.loaded) {
                    layouter.assign_table(
                        || "zero table",
                        |mut table| {
                            table.assign_cell(|| "zero", column, 0, || Value::known(Fp::ZERO))
                        },
                    )?;
                }
                Ok(())
            }
        }

        for loaded in 0..=2 {
            let prover = MockProver::run(4, &Tables { loaded }, vec![]).unwrap();
            let missing: Vec<_> = (loaded..2)
                .map(|index| VerifyFailure::TableColumnNotAssigned {
                    column: (Any::Fixed, index).into(),
                })
                .collect();
            if missing.is_empty() {
                prover.assert_satisfied();
            } else {
                assert_eq!(prover.verify(), Err(missing));
            }
        }
    }

    #[test]
    fn bad_lookup() {
        const K: u32 = 4;

        #[derive(Clone)]
        struct FaultyCircuitConfig {
            a: Column<Advice>,
            q: Selector,
            table: TableColumn,
        }

        struct FaultyCircuit {}

        impl Circuit<Fp> for FaultyCircuit {
            type Config = FaultyCircuitConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let a = meta.advice_column();
                let q = meta.complex_selector();
                let table = meta.lookup_table_column();

                meta.lookup(|cells| {
                    let a = cells.query_advice(a, Rotation::cur());
                    let q = cells.query_selector(q);

                    // If q is enabled, a must be in the table.
                    // When q is not enabled, lookup the default value instead.
                    let not_q = Expression::Constant(Fp::one()) - q.clone();
                    let default = Expression::Constant(Fp::from(2));
                    vec![(q * a + not_q * default, table)]
                });

                FaultyCircuitConfig { a, q, table }
            }

            fn without_witnesses(&self) -> Self {
                Self {}
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_table(
                    || "Doubling table",
                    |mut table| {
                        (1..(1 << (K - 1)))
                            .map(|i| {
                                table.assign_cell(
                                    || format!("table[{}] = {}", i, 2 * i),
                                    config.table,
                                    i - 1,
                                    || Value::known(Fp::from(2 * i as u64)),
                                )
                            })
                            .try_fold((), |_, res| res)
                    },
                )?;

                layouter.assign_region(
                    || "Good synthesis",
                    |mut region| {
                        // Enable the lookup on rows 0 and 1.
                        config.q.enable(&mut region, 0)?;
                        config.q.enable(&mut region, 1)?;

                        // Assign a = 2 and a = 6.
                        region.assign_advice(
                            || "a = 2",
                            config.a,
                            0,
                            || Value::known(Fp::from(2)),
                        )?;
                        region.assign_advice(
                            || "a = 6",
                            config.a,
                            1,
                            || Value::known(Fp::from(6)),
                        )?;

                        Ok(())
                    },
                )?;

                layouter.assign_region(
                    || "Faulty synthesis",
                    |mut region| {
                        // Enable the lookup on rows 0 and 1.
                        config.q.enable(&mut region, 0)?;
                        config.q.enable(&mut region, 1)?;

                        // Assign a = 4.
                        region.assign_advice(
                            || "a = 4",
                            config.a,
                            0,
                            || Value::known(Fp::from(4)),
                        )?;

                        // BUG: Assign a = 5, which doesn't exist in the table!
                        region.assign_advice(
                            || "a = 5",
                            config.a,
                            1,
                            || Value::known(Fp::from(5)),
                        )?;

                        Ok(())
                    },
                )
            }
        }

        let prover = MockProver::run(K, &FaultyCircuit {}, vec![]).unwrap();
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::Lookup {
                lookup_index: 0,
                location: FailureLocation::InRegion {
                    region: (2, "Faulty synthesis").into(),
                    offset: 1,
                }
            }])
        );
    }
}
