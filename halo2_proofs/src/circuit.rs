//! Traits and structs for implementing circuit components.

use std::{
    any::{self, type_name, TypeId},
    fmt,
    marker::PhantomData,
    sync::Arc,
};

use ff::Field;
#[cfg(feature = "unstable-binary-circuits")]
use ff::PrimeField;
use pasta_curves::arithmetic::VartimeField;

use crate::plonk::{Advice, Any, Assigned, Column, Error, Fixed, Instance, Selector, TableColumn};

pub mod annotation;
pub use annotation::{
    CellAnnotation, ComponentId, CompositeAnnotation, NamespaceAnnotation, RegionAnnotation,
    SelectorAnnotation,
};

#[cfg(feature = "unstable-binary-circuits")]
#[cfg_attr(docsrs, doc(cfg(feature = "unstable-binary-circuits")))]
pub mod binary;
#[cfg(feature = "unstable-binary-circuits")]
use binary::{
    AssignedBits, Segment, SegmentBits, SegmentInputs, SegmentOutputs, WordAdditions, WordShape,
};

mod value;
pub use value::Value;

pub mod floor_planner;
pub use floor_planner::single_pass::SimpleFloorPlanner;

pub mod layouter;

pub(crate) mod footprint;

#[cfg(feature = "unstable-binary-circuits")]
pub(crate) mod segment_layouter;

#[cfg(test)]
mod tests;

mod table_layouter;
pub use table_layouter::TableLayouter;

/// A chip implements a set of instructions that can be used by gadgets.
///
/// The chip stores state that is required at circuit synthesis time in
/// [`Chip::Config`], which can be fetched via [`Chip::config`].
///
/// The chip also loads any fixed configuration needed at synthesis time
/// using its own implementation of `load`, and stores it in [`Chip::Loaded`].
/// This can be accessed via [`Chip::loaded`].
pub trait Chip<F: Field>: Sized {
    /// A type that holds the configuration for this chip, and any other state it may need
    /// during circuit synthesis, that can be derived during [`Circuit::configure`].
    ///
    /// [`Circuit::configure`]: crate::plonk::Circuit::configure
    type Config: fmt::Debug + Clone;

    /// A type that holds any general chip state that needs to be loaded at the start of
    /// [`Circuit::synthesize`]. This might simply be `()` for some chips.
    ///
    /// [`Circuit::synthesize`]: crate::plonk::Circuit::synthesize
    type Loaded: fmt::Debug + Clone;

    /// The chip holds its own configuration.
    fn config(&self) -> &Self::Config;

    /// Provides access to general chip state loaded at the beginning of circuit
    /// synthesis.
    ///
    /// Panics if called before `Chip::load`.
    fn loaded(&self) -> &Self::Loaded;
}

/// Index of a region in a layouter
#[derive(Clone, Copy, Debug)]
pub struct RegionIndex(usize);

impl From<usize> for RegionIndex {
    fn from(idx: usize) -> RegionIndex {
        RegionIndex(idx)
    }
}

impl std::ops::Deref for RegionIndex {
    type Target = usize;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Starting row of a region in a layouter
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionStart(usize);

impl From<usize> for RegionStart {
    fn from(idx: usize) -> RegionStart {
        RegionStart(idx)
    }
}

impl std::ops::Deref for RegionStart {
    type Target = usize;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// What replaces a value of `V` that a chip computes for an advice cell.
pub(crate) type Replace<V> = Arc<dyn Fn(&V) -> V + Send + Sync>;

/// The type of the value that a chip computes for an advice cell.
///
/// A region gives this to a backend that tests a circuit, such as [`MockProver`],
/// which answers with what replaces a value of the type.
///
/// [`MockProver`]: crate::dev::MockProver
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueType {
    id: TypeId,
    name: &'static str,
}

impl fmt::Debug for ValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl ValueType {
    /// Returns the type `V`.
    pub fn of<V: 'static>() -> Self {
        ValueType {
            id: TypeId::of::<V>(),
            name: type_name::<V>(),
        }
    }
}

/// One cell of a value that [`Region::assign_composite_advice`] assigns across
/// several: its annotation, its column, its offset, and the function that gives what
/// it holds.
///
/// The annotation is a function of the index of the cell among those of the value,
/// and what the cell holds is a function of the value and that index.
pub type CompositeCell<'a, V, VR, CR> = (
    &'a dyn Fn(usize) -> CR,
    Column<Advice>,
    usize,
    &'a dyn Fn(&V, usize) -> VR,
);

/// A pointer to a cell within a circuit.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    /// Identifies the region in which this cell resides.
    region_index: RegionIndex,
    /// The relative offset of this cell within its region.
    row_offset: usize,
    /// The column of this cell.
    column: Column<Any>,
}

impl Cell {
    /// A cell of region 0, for tests that call a backend directly.
    #[cfg(test)]
    pub(crate) fn for_test(column: Column<Advice>, row_offset: usize) -> Self {
        Cell {
            region_index: RegionIndex(0),
            row_offset,
            column: column.into(),
        }
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        *self.region_index == *other.region_index
            && self.row_offset == other.row_offset
            && self.column == other.column
    }

    /// The region this cell belongs to.
    pub(crate) fn region_index(&self) -> RegionIndex {
        self.region_index
    }

    /// The cell's offset within its region.
    pub(crate) fn row_offset(&self) -> usize {
        self.row_offset
    }

    /// The column this cell lives in.
    pub(crate) fn column(&self) -> Column<Any> {
        self.column
    }
}

/// An assigned cell.
#[derive(Clone, Debug)]
pub struct AssignedCell<V, F: Field> {
    value: Value<V>,
    cell: Cell,
    _marker: PhantomData<F>,
}

impl<V, F: Field> AssignedCell<V, F> {
    /// Returns the value of the [`AssignedCell`].
    pub fn value(&self) -> Value<&V> {
        self.value.as_ref()
    }

    /// Returns the cell.
    pub fn cell(&self) -> Cell {
        self.cell
    }
}

impl<V, F: Field> AssignedCell<V, F>
where
    for<'v> Assigned<F>: From<&'v V>,
{
    /// Returns the field element value of the [`AssignedCell`].
    pub fn value_field(&self) -> Value<Assigned<F>> {
        self.value.to_field()
    }
}

impl<F: Field> AssignedCell<Assigned<F>, F> {
    /// Evaluates this assigned cell's value directly, performing an unbatched inversion
    /// if necessary.
    ///
    /// If the denominator is zero, the returned cell's value is zero.
    pub fn evaluate(self) -> AssignedCell<F, F> {
        AssignedCell {
            value: self.value.evaluate(),
            cell: self.cell,
            _marker: Default::default(),
        }
    }
}

impl<F: VartimeField> AssignedCell<Assigned<F>, F> {
    /// Evaluates this assigned cell's value directly, performing an unbatched inversion
    /// if necessary.
    ///
    /// If the denominator is zero, the returned cell's value is zero.
    ///
    /// Unlike [`AssignedCell::evaluate`], this will use a variable-time inversion.
    pub fn evaluate_vartime(self) -> AssignedCell<F, F> {
        AssignedCell {
            value: self.value.evaluate_vartime(),
            cell: self.cell,
            _marker: Default::default(),
        }
    }
}

impl<F: Field> From<AssignedCell<F, F>> for AssignedCell<Assigned<F>, F> {
    fn from(ac: AssignedCell<F, F>) -> Self {
        AssignedCell {
            value: ac.value.map(|a| a.into()),
            cell: ac.cell,
            _marker: Default::default(),
        }
    }
}

impl<V: Clone, F: Field> AssignedCell<V, F>
where
    for<'v> Assigned<F>: From<&'v V>,
{
    /// Copies the value to a given advice cell and constrains them to be equal.
    ///
    /// Returns an error if either this cell or the given cell are in columns
    /// where equality has not been enabled.
    pub fn copy_advice<A, AR>(
        &self,
        annotation: A,
        region: &mut Region<'_, F>,
        column: Column<Advice>,
        offset: usize,
    ) -> Result<Self, Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let assigned_cell = region.assign_advice_with_metadata(
            annotation,
            column,
            offset,
            || self.value.clone(),
            Some(self.cell()),
            None,
        )?;
        region.constrain_equal(assigned_cell.cell(), self.cell())?;

        Ok(assigned_cell)
    }
}

/// A region of the circuit in which a [`Chip`] can assign cells.
///
/// Inside a region, the chip may freely use relative offsets; the [`Layouter`] will
/// treat these assignments as a single "region" within the circuit.
///
/// The [`Layouter`] is allowed to optimise between regions as it sees fit. Chips must use
/// [`Region::constrain_equal`] to copy in variables assigned in other regions.
///
/// TODO: It would be great if we could constrain the columns in these types to be
/// "logical" columns that are guaranteed to correspond to the chip (and have come from
/// `Chip::Config`).
#[derive(Debug)]
pub struct Region<'r, F: Field> {
    region: &'r mut dyn layouter::RegionLayouter<F>,
}

impl<'r, F: Field> From<&'r mut dyn layouter::RegionLayouter<F>> for Region<'r, F> {
    fn from(region: &'r mut dyn layouter::RegionLayouter<F>) -> Self {
        Region { region }
    }
}

impl<'r, F: Field> Region<'r, F> {
    /// Enables a selector at the given offset.
    pub(crate) fn enable_selector<A, AR>(
        &mut self,
        annotation: A,
        selector: &Selector,
        offset: usize,
    ) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: SelectorAnnotation,
    {
        self.region.enable_selector(
            &|| Box::new(annotation()) as Box<dyn SelectorAnnotation + '_>,
            selector,
            offset,
        )
    }

    /// Assign an advice column value (witness).
    ///
    /// Even though `to` has `FnMut` bounds, it is guaranteed to be called at most once.
    pub fn assign_advice<'v, V, VR, A, AR>(
        &'v mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        to: V,
    ) -> Result<AssignedCell<VR, F>, Error>
    where
        V: FnMut() -> Value<VR> + 'v,
        for<'vr> Assigned<F>: From<&'vr VR>,
        VR: 'static,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        // A backend that tests a circuit answers with a function of this type.
        let replace = self
            .replaces_advice(
                &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
                column,
                offset,
                ValueType::of::<VR>(),
            )
            .and_then(|replace| replace.downcast_ref::<Replace<VR>>().cloned());
        self.assign_advice_with_metadata(annotation, column, offset, to, None, replace)
    }

    /// Assigns one value across several advice cells, and returns them as an array.
    ///
    /// Each entry of `cells` is one cell: its annotation, its column, its offset, and
    /// the function that gives what the cell holds. The annotation is a function of
    /// the index of the entry in `cells`, and what the cell holds is a function of
    /// the value and that index. The cells are assigned in the order of `cells`, each
    /// as [`Region::assign_advice`] assigns it, and are returned in that order.
    ///
    /// The backend is told that the cells hold one value, which `annotation`
    /// describes.
    ///
    /// Even though `to` has `FnMut` bounds, it is guaranteed to be called at most once.
    ///
    /// [`Region::assign_composite_advice_slice`] assigns a number of cells that is
    /// not known at compile time.
    pub fn assign_composite_advice<V, VR, A, AR, CR, const N: usize>(
        &mut self,
        annotation: A,
        to: impl FnMut() -> Value<V>,
        cells: [CompositeCell<'_, V, VR, CR>; N],
    ) -> Result<[AssignedCell<VR, F>; N], Error>
    where
        for<'vr> Assigned<F>: From<&'vr VR>,
        V: 'static,
        VR: 'static,
        A: Fn() -> AR,
        AR: CompositeAnnotation,
        CR: CellAnnotation,
    {
        let assigned = self.assign_composite_advice_slice(annotation, to, &cells)?;
        Ok(assigned
            .try_into()
            .unwrap_or_else(|_| unreachable!("one cell is assigned for each entry")))
    }

    /// Assigns one value across several advice cells, and returns them as a vector.
    ///
    /// This is [`Region::assign_composite_advice`] for a number of cells that is not
    /// known at compile time: `cells` holds the same entries, and the cells are
    /// assigned and returned in its order.
    ///
    /// Even though `to` has `FnMut` bounds, it is guaranteed to be called at most once.
    pub fn assign_composite_advice_slice<V, VR, A, AR, CR>(
        &mut self,
        annotation: A,
        mut to: impl FnMut() -> Value<V>,
        cells: &[CompositeCell<'_, V, VR, CR>],
    ) -> Result<Vec<AssignedCell<VR, F>>, Error>
    where
        for<'vr> Assigned<F>: From<&'vr VR>,
        V: 'static,
        VR: 'static,
        A: Fn() -> AR,
        AR: CompositeAnnotation,
        CR: CellAnnotation,
    {
        let coordinates: Vec<_> = cells
            .iter()
            .map(|&(_, column, offset, _)| (column, offset))
            .collect();
        let mut value = None;
        // A backend that tests a circuit calls this, and the cells then hold what
        // it replaces the value with.
        let mut replace = |replace: &dyn any::Any| {
            let Some(replace) = replace.downcast_ref::<Replace<V>>() else {
                return false;
            };
            let honest: Value<V> = value.take().unwrap_or_else(&mut to);
            value = Some(honest.map(|honest| replace(&honest)));
            true
        };
        self.region.composite_advice(
            &|| Box::new(annotation()) as Box<dyn CompositeAnnotation + '_>,
            ValueType::of::<V>(),
            &coordinates,
            &mut replace,
        );
        cells
            .iter()
            .enumerate()
            .map(|(index, &(cell_annotation, column, offset, part))| {
                self.assign_advice(
                    || cell_annotation(index),
                    column,
                    offset,
                    || {
                        let value = value.get_or_insert_with(&mut to).as_ref();
                        value.map(|value| part(value, index))
                    },
                )
            })
            .collect()
    }

    /// Tells the backend that the region is about to assign one value across
    /// `cells`. See
    /// [`RegionLayouter::composite_advice`](layouter::RegionLayouter::composite_advice).
    pub(crate) fn composite_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CompositeAnnotation + 'ann> + 'v),
        value_type: ValueType,
        cells: &[(Column<Advice>, usize)],
        replace: &mut dyn FnMut(&dyn any::Any) -> bool,
    ) {
        self.region
            .composite_advice(annotation, value_type, cells, replace)
    }

    /// Asks the backend for what replaces the value that a chip computes for this
    /// cell, which is of `value_type`. See
    /// [`RegionLayouter::replaces_advice`](layouter::RegionLayouter::replaces_advice).
    pub(crate) fn replaces_advice<'v, 'ann>(
        &'v mut self,
        annotation: &'v (dyn Fn() -> Box<dyn CellAnnotation + 'ann> + 'v),
        column: Column<Advice>,
        offset: usize,
        value_type: ValueType,
    ) -> Option<&'v dyn any::Any> {
        self.region
            .replaces_advice(annotation, column, offset, value_type)
    }

    pub(crate) fn assign_advice_with_metadata<'v, V, VR, A, AR>(
        &'v mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        mut to: V,
        copied_from: Option<Cell>,
        replace: Option<Replace<VR>>,
    ) -> Result<AssignedCell<VR, F>, Error>
    where
        V: FnMut() -> Value<VR> + 'v,
        for<'vr> Assigned<F>: From<&'vr VR>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let mut value = Value::unknown();
        let cell = self.region.assign_advice(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            column,
            offset,
            &mut || {
                let mut v = to();
                if let Some(replace) = &replace {
                    // The chip reads the replacement back from the cell, so every
                    // value that it computes from here follows the replacement.
                    v = v.map(|honest| replace(&honest));
                }
                let value_f = v.to_field();
                value = v;
                value_f
            },
            copied_from,
        )?;

        Ok(AssignedCell {
            value,
            cell,
            _marker: PhantomData,
        })
    }

    /// Assigns a constant value to the column `advice` at `offset` within this region.
    ///
    /// The constant value will be assigned to a cell within one of the fixed columns
    /// configured via `ConstraintSystem::enable_constant`.
    ///
    /// Returns the advice cell.
    pub fn assign_advice_from_constant<VR, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        constant: VR,
    ) -> Result<AssignedCell<VR, F>, Error>
    where
        for<'vr> Assigned<F>: From<&'vr VR>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let cell = self.region.assign_advice_from_constant(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            column,
            offset,
            (&constant).into(),
        )?;

        Ok(AssignedCell {
            value: Value::known(constant),
            cell,
            _marker: PhantomData,
        })
    }

    /// Assign each word of `words`, an output of a segment of the binary
    /// circuit, to a cell of the column `advice`.
    ///
    /// The cell at `offset` within this region holds the first word, and each
    /// cell below it the next.
    ///
    /// Returns the advice cells, each constrained to equal its word, with its
    /// value if known. The backend computes the values from the binary
    /// circuit.
    ///
    /// # Errors
    ///
    /// Returns an error if a word has no bits or more bits than the capacity
    /// of the field, because a cell cannot then hold every word.
    #[cfg(feature = "unstable-binary-circuits")]
    #[cfg_attr(docsrs, doc(cfg(feature = "unstable-binary-circuits")))]
    pub fn assign_advice_from_words<A, AR, S>(
        &mut self,
        annotation: A,
        advice: Column<Advice>,
        offset: usize,
        words: &AssignedBits<S>,
    ) -> Result<Vec<AssignedCell<F, F>>, Error>
    where
        F: PrimeField,
        A: Fn() -> AR,
        AR: CellAnnotation,
        S: WordShape,
    {
        if !(1..=F::CAPACITY as usize).contains(&S::BITS) {
            return Err(Error::BinaryCircuit(
                "a cell is assigned from a word of no bits, or of more bits than the capacity of the field",
            ));
        }
        words
            .words()
            .enumerate()
            .map(|(word, bits)| {
                self.assign_advice_from_word(&annotation, advice, offset + word, &bits)
            })
            .collect()
    }

    /// Assigns the integer that `word` is to a cell: for
    /// [`Self::assign_advice_from_words`], and for a region that wraps this
    /// one and that was asked through that method.
    #[cfg(feature = "unstable-binary-circuits")]
    pub(crate) fn assign_advice_from_word<A, AR>(
        &mut self,
        annotation: A,
        advice: Column<Advice>,
        offset: usize,
        word: &SegmentBits,
    ) -> Result<AssignedCell<F, F>, Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let (cell, value) = self.region.assign_advice_from_word(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            advice,
            offset,
            word,
        )?;

        Ok(AssignedCell {
            value,
            cell,
            _marker: PhantomData,
        })
    }

    /// Assign the value of the instance column's cell at absolute location
    /// `row` to the column `advice` at `offset` within this region.
    ///
    /// Returns the advice cell, and its value if known.
    pub fn assign_advice_from_instance<A, AR>(
        &mut self,
        annotation: A,
        instance: Column<Instance>,
        row: usize,
        advice: Column<Advice>,
        offset: usize,
    ) -> Result<AssignedCell<F, F>, Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let (cell, value) = self.region.assign_advice_from_instance(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            instance,
            row,
            advice,
            offset,
        )?;

        Ok(AssignedCell {
            value,
            cell,
            _marker: PhantomData,
        })
    }

    /// Returns the value of the instance column's cell at absolute location `row`.
    ///
    /// This method is only provided for convenience; it does not create any constraints.
    /// Callers still need to use [`Self::assign_advice_from_instance`] to constrain the
    /// instance values in their circuit.
    pub fn instance_value(
        &mut self,
        instance: Column<Instance>,
        row: usize,
    ) -> Result<Value<F>, Error> {
        self.region.instance_value(instance, row)
    }

    /// Assign a fixed value.
    ///
    /// Even though `to` has `FnMut` bounds, it is guaranteed to be called at most once.
    pub fn assign_fixed<'v, V, VR, A, AR>(
        &'v mut self,
        annotation: A,
        column: Column<Fixed>,
        offset: usize,
        mut to: V,
    ) -> Result<AssignedCell<VR, F>, Error>
    where
        V: FnMut() -> Value<VR> + 'v,
        for<'vr> Assigned<F>: From<&'vr VR>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let mut value = Value::unknown();
        let cell = self.region.assign_fixed(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            column,
            offset,
            &mut || {
                let v = to();
                let value_f = v.to_field();
                value = v;
                value_f
            },
        )?;

        Ok(AssignedCell {
            value,
            cell,
            _marker: PhantomData,
        })
    }

    /// Constrains a cell to have a constant value.
    ///
    /// Returns an error if the cell is in a column where equality has not been enabled.
    pub fn constrain_constant<VR>(&mut self, cell: Cell, constant: VR) -> Result<(), Error>
    where
        VR: Into<Assigned<F>>,
    {
        self.region.constrain_constant(cell, constant.into())
    }

    /// Constrains two cells to have the same value.
    ///
    /// Returns an error if either of the cells are in columns where equality
    /// has not been enabled.
    pub fn constrain_equal(&mut self, left: Cell, right: Cell) -> Result<(), Error> {
        self.region.constrain_equal(left, right)
    }
}

/// A lookup table in the circuit.
#[derive(Debug)]
pub struct Table<'r, F: Field> {
    table: &'r mut dyn TableLayouter<F>,
}

impl<'r, F: Field> From<&'r mut dyn TableLayouter<F>> for Table<'r, F> {
    fn from(table: &'r mut dyn TableLayouter<F>) -> Self {
        Table { table }
    }
}

impl<'r, F: Field> Table<'r, F> {
    /// Assigns a fixed value to a table cell.
    ///
    /// Returns an error if the table cell has already been assigned to.
    ///
    /// Even though `to` has `FnMut` bounds, it is guaranteed to be called at most once.
    pub fn assign_cell<'v, V, VR, A, AR>(
        &'v mut self,
        annotation: A,
        column: TableColumn,
        offset: usize,
        mut to: V,
    ) -> Result<(), Error>
    where
        V: FnMut() -> Value<VR> + 'v,
        VR: Into<Assigned<F>>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        self.table.assign_cell(
            &|| Box::new(annotation()) as Box<dyn CellAnnotation + '_>,
            column,
            offset,
            &mut || to().into_field(),
        )
    }
}

/// A layout strategy within a circuit. The layouter is chip-agnostic and applies its
/// strategy to the context and config it is given.
///
/// This abstracts over the circuit assignments, handling row indices etc.
///
pub trait Layouter<F: Field> {
    /// Represents the type of the "root" of this layouter, so that nested namespaces
    /// can minimize indirection.
    type Root: Layouter<F>;

    /// Assign a region of gates to an absolute row number.
    ///
    /// Inside the closure, the chip may freely use relative offsets; the `Layouter` will
    /// treat these assignments as a single "region" within the circuit. Outside this
    /// closure, the `Layouter` is allowed to optimise as it sees fit.
    ///
    /// ```ignore
    /// fn assign_region(&mut self, || "region name", |region| {
    ///     let config = chip.config();
    ///     region.assign_advice(config.a, offset, || { Some(value)});
    /// });
    /// ```
    fn assign_region<A, AR, N, NR>(&mut self, name: N, assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation;

    /// Assign a table region to an absolute row number.
    ///
    /// ```ignore
    /// fn assign_table(&mut self, || "table name", |table| {
    ///     let config = chip.config();
    ///     table.assign_fixed(config.a, offset, || { Some(value)});
    /// });
    /// ```
    fn assign_table<A, N, NR>(&mut self, name: N, assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation;

    /// Builds a segment: a part of the binary circuit that computes its
    /// outputs from `inputs`.
    ///
    /// `inputs` is a cell that [`binary::cell`] names, a word that no cell
    /// holds and that [`binary::witness`] names, an output of an earlier
    /// segment that [`binary::input`] names, or an array, a vector, or a
    /// tuple of them. `assignment` receives
    /// the bits of the inputs, in the order and the grouping of `inputs`, and
    /// returns the outputs: bits that [`binary::output`] or [`binary::placed`]
    /// names, or an array or a tuple of them. The call returns the outputs in
    /// that grouping, each in the arrangement that `assignment` returned it
    /// in. At most `word_additions` of the additions that `assignment` builds
    /// are word additions.
    ///
    /// A segment is to the binary circuit what a nested segment is to the
    /// segment around it. `assignment` computes from the bits of `inputs` and
    /// from constants only, and an operation that is given any other bit
    /// returns [`Error::BinaryCircuit`]. An output that [`binary::output`]
    /// names is a [`binary::PassedBits`]: it costs nothing, and only a later
    /// segment takes it, as an input that reads those bits themselves. An
    /// output that [`binary::placed`] names is a [`binary::AssignedBits`],
    /// which has slots: [`Region::assign_advice_from_words`] assigns one that
    /// is words to cells, and a later segment takes it as well.
    ///
    /// A backend may keep what `assignment` built and not call it again, so
    /// `assignment` must build the same gates whenever it is called.
    ///
    /// A layouter of a backend that does not support binary circuits returns
    /// [`Error::BinaryCircuitUnsupported`].
    #[cfg(feature = "unstable-binary-circuits")]
    #[cfg_attr(docsrs, doc(cfg(feature = "unstable-binary-circuits")))]
    fn assign_segment<I, O, A, N, NR>(
        &mut self,
        _name: N,
        _word_additions: WordAdditions,
        _inputs: I,
        _assignment: A,
    ) -> Result<O::Handles, Error>
    where
        I: SegmentInputs<F>,
        O: SegmentOutputs,
        A: FnMut(Segment<'_>, I::Bits) -> Result<O, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        Err(Error::BinaryCircuitUnsupported)
    }

    /// Constrains a [`Cell`] to equal an instance column's row value at an
    /// absolute position.
    fn constrain_instance(
        &mut self,
        cell: Cell,
        column: Column<Instance>,
        row: usize,
    ) -> Result<(), Error>;

    /// Declares that the cells `cells` returns, in order, hold the protocol-level
    /// value that `annotation` names.
    ///
    /// A declaration constrains nothing and places nothing. It tells tooling
    /// that describes the circuit which cells a statement about the circuit is
    /// about, as opposed to the cells that only carry intermediate values.
    ///
    /// Neither closure is called unless the layouter records declarations, so a
    /// declaration costs nothing when creating or verifying a proof.
    fn declare_value<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        let _ = (annotation, cells);
        Ok(())
    }

    /// Declares that the cells `cells` returns, in order, hold the intermediate
    /// value that `annotation` names: one the circuit computes from its witnesses
    /// and public inputs, and that a statement about the circuit names on the way
    /// to its conclusion, such as the output of a hash.
    ///
    /// Like [`Layouter::declare_value`], a declaration constrains nothing, and
    /// neither closure is called unless the layouter records declarations.
    fn declare_intermediate<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        let _ = (annotation, cells);
        Ok(())
    }

    /// Declares that the cell of the instance column `column` at the absolute row
    /// `row` holds the protocol-level value that `annotation` names.
    ///
    /// Like [`Layouter::declare_value`], a declaration constrains nothing.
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
        let _ = (annotation, column, row);
        Ok(())
    }

    /// Gets the "root" of this assignment, bypassing the namespacing.
    ///
    /// Not intended for downstream consumption; use [`Layouter::namespace`] instead.
    fn get_root(&mut self) -> &mut Self::Root;

    /// Creates a new (sub)namespace and enters into it.
    ///
    /// Not intended for downstream consumption; use [`Layouter::namespace`] instead.
    fn push_namespace<NR, N>(&mut self, name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR;

    /// Exits out of the existing namespace.
    ///
    /// Not intended for downstream consumption; use [`Layouter::namespace`] instead.
    fn pop_namespace(&mut self, gadget_name: Option<String>);

    /// Enters into a namespace.
    fn namespace<NR, N>(&mut self, name_fn: N) -> NamespacedLayouter<'_, F, Self::Root>
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        self.get_root().push_namespace(name_fn);

        NamespacedLayouter(self.get_root(), PhantomData)
    }
}

/// This is a "namespaced" layouter which borrows a `Layouter` (pushing a namespace
/// context) and, when dropped, pops out of the namespace context.
#[derive(Debug)]
pub struct NamespacedLayouter<'a, F: Field, L: Layouter<F> + 'a>(&'a mut L, PhantomData<F>);

impl<'a, F: Field, L: Layouter<F> + 'a> Layouter<F> for NamespacedLayouter<'a, F, L> {
    type Root = L::Root;

    fn assign_region<A, AR, N, NR>(&mut self, name: N, assignment: A) -> Result<AR, Error>
    where
        A: FnMut(Region<'_, F>) -> Result<AR, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.0.assign_region(name, assignment)
    }

    fn assign_table<A, N, NR>(&mut self, name: N, assignment: A) -> Result<(), Error>
    where
        A: FnMut(Table<'_, F>) -> Result<(), Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.0.assign_table(name, assignment)
    }

    #[cfg(feature = "unstable-binary-circuits")]
    fn assign_segment<I, O, A, N, NR>(
        &mut self,
        name: N,
        word_additions: WordAdditions,
        inputs: I,
        assignment: A,
    ) -> Result<O::Handles, Error>
    where
        I: SegmentInputs<F>,
        O: SegmentOutputs,
        A: FnMut(Segment<'_>, I::Bits) -> Result<O, Error>,
        N: Fn() -> NR,
        NR: RegionAnnotation,
    {
        self.0
            .assign_segment(name, word_additions, inputs, assignment)
    }

    fn constrain_instance(
        &mut self,
        cell: Cell,
        column: Column<Instance>,
        row: usize,
    ) -> Result<(), Error> {
        self.0.constrain_instance(cell, column, row)
    }

    fn declare_value<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        self.0.declare_value(annotation, cells)
    }

    fn declare_intermediate<A, AR, C, CI>(&mut self, annotation: A, cells: C) -> Result<(), Error>
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        C: FnOnce() -> CI,
        CI: IntoIterator<Item = Cell>,
    {
        self.0.declare_intermediate(annotation, cells)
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
        self.0.declare_instance(annotation, column, row)
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self.0.get_root()
    }

    fn push_namespace<NR, N>(&mut self, _name_fn: N)
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        panic!("Only the root's push_namespace should be called");
    }

    fn pop_namespace(&mut self, _gadget_name: Option<String>) {
        panic!("Only the root's pop_namespace should be called");
    }
}

impl<'a, F: Field, L: Layouter<F> + 'a> Drop for NamespacedLayouter<'a, F, L> {
    fn drop(&mut self) {
        let gadget_name = {
            #[cfg(feature = "gadget-traces")]
            {
                let mut gadget_name = None;
                let mut is_second_frame = false;
                backtrace::trace(|frame| {
                    if is_second_frame {
                        // Resolve this instruction pointer to a symbol name.
                        backtrace::resolve_frame(frame, |symbol| {
                            gadget_name = symbol.name().map(|name| format!("{name:#}"));
                        });

                        // We are done!
                        false
                    } else {
                        // We want the next frame.
                        is_second_frame = true;
                        true
                    }
                });
                gadget_name
            }

            #[cfg(not(feature = "gadget-traces"))]
            None
        };

        self.get_root().pop_namespace(gadget_name);
    }
}
