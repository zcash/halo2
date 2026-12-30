//! The interface through which a gadget builds a part of a binary circuit.
//!
//! A gadget opens a segment with [`Layouter::assign_segment`]. The segment is a
//! computation from the inputs that the call declares to the outputs that its
//! body returns, and the body states the gates between them through a
//! [`Segment`]. A bit of the circuit is a [`BinaryWire`], which only these
//! operations hand out. A gadget supplies a value only for a witness input,
//! and reads none: each gate defines its bit from bits that already exist, so
//! the backend computes every bit.
//!
//! A segment reads no bit of another segment. The wires of a segment are
//! usable only until the next segment opens, and an operation that is given one
//! afterwards returns an error. Bits pass from one segment to a later one
//! through a cell: [`Region::assign_advice_from_bits`] assigns a run of bits
//! to a cell, and the later segment declares the cell as an input.
//!
//! An input and an output of a segment are named in the call. Inside a
//! segment, the function that builds an operation nests it with
//! [`Segment::nest`], which names the operation, its inputs, and its outputs.
//! A nested segment is held to what it declares as a segment is: it reads its
//! inputs and what it builds, and the segment around it reads its outputs. A
//! caller groups what it builds under a namespace, as the namespaces of a
//! layouter group regions. A backend that keeps no names evaluates none.
//!
//! Bits are no integer. Where a gadget reads bits as an integer, it makes a
//! [`Word`] or a [`ByteString`] of them with the [`BitOrder`] in which they
//! are one, and it names the order again where it writes one as bits. The
//! operations on integers, such as [`Segment::add_words`], take words. See
//! [`BitString`].
//!
//! A backend receives the gates and the names through [`SegmentAssignment`],
//! which [`BinaryCircuitBuilder`] implements.
//!
//! [`BitOrder`]: super::BitOrder
//! [`BitString`]: super::BitString
//! [`ByteString`]: super::ByteString
//!
//! [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment
//! [`Region::assign_advice_from_bits`]: crate::circuit::Region::assign_advice_from_bits

use std::{
    fmt,
    ops::{Deref, Range},
};

use ff::{Field, PrimeField};

use super::{BinaryCircuitBuilder, BinaryWire, Word};
use crate::{
    circuit::{AssignedCell, Cell, CellAnnotation, NamespaceAnnotation, Value},
    plonk::Error,
};

/// A run of bits that occupy consecutive allocated slots, least significant
/// first: an input or an output of a segment.
///
/// Only a run crosses between a binary circuit and a cell, because a binding
/// names a run of slots.
///
/// The bits of an input are wires of the segment that takes it. The bits of an
/// output are wires of the segment that returned it, which is closed: they name
/// the slots for [`Region::assign_advice_from_bits`], and no operation of a
/// later segment accepts them.
///
/// [`Region::assign_advice_from_bits`]: crate::circuit::Region::assign_advice_from_bits
#[derive(Clone, Debug)]
pub struct AssignedBits {
    wires: Vec<BinaryWire>,
    segment: usize,
    start: usize,
}

impl AssignedBits {
    /// The run of `width` bits at `start` in segment `segment` of a binary
    /// circuit that a backend has kept, for a backend that does not build the
    /// circuit again. Its wires are placeholders, constants that stand for no
    /// bit of the circuit: only the segment and the slots of the run say which
    /// bits these are.
    pub(crate) fn kept(segment: usize, slots: Range<usize>) -> Self {
        Self {
            wires: vec![BinaryWire::default(); slots.len()],
            segment,
            start: slots.start,
        }
    }

    /// The index of the segment that these bits are an input or an output of,
    /// as the backend numbered it when it opened the segment.
    pub fn segment(&self) -> usize {
        self.segment
    }

    /// The slots that these bits occupy in the binary circuit of the builder
    /// that allocated them.
    pub fn slots(&self) -> Range<usize> {
        self.start..self.start + self.wires.len()
    }

    /// The run of the bits of this run at `range`, or `None` if this run has
    /// fewer bits: a cell can hold some of the bits of an input or an output.
    pub fn get(&self, range: Range<usize>) -> Option<Self> {
        Some(Self {
            wires: self.wires.get(range.clone())?.to_vec(),
            segment: self.segment,
            start: self.start + range.start,
        })
    }
}

impl Deref for AssignedBits {
    type Target = [BinaryWire];

    fn deref(&self) -> &[BinaryWire] {
        &self.wires
    }
}

/// How many additions of a segment may be word additions, by the number of
/// operands. The additions that get one are the first that the segment builds.
///
/// A backend that has no word additions ignores this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordAdditions {
    /// The number of additions of two words.
    pub two_operand: usize,
    /// The number of additions of three words.
    pub three_operand: usize,
}

/// An input of a segment: the low bits of a cell, or bits that no cell holds.
pub struct SegmentInput<'a, F: Field> {
    annotation: &'a dyn Fn() -> String,
    width: usize,
    source: InputSource<'a, F>,
}

enum InputSource<'a, F: Field> {
    Cell {
        cell: &'a AssignedCell<F, F>,
        /// The low bits of a value, least significant first.
        low_bits: fn(&F, usize) -> Vec<bool>,
        max_width: usize,
    },
    Witness(&'a dyn Fn(usize) -> Value<bool>),
}

impl<'a, F: Field> SegmentInput<'a, F> {
    /// The low `width` bits of `cell`, which the cell is constrained to equal:
    /// a cell whose value has a higher bit satisfies no circuit.
    ///
    /// `width` is from one through the bit length of the field.
    pub fn from_cell(
        annotation: &'a dyn Fn() -> String,
        cell: &'a AssignedCell<F, F>,
        width: usize,
    ) -> Self
    where
        F: PrimeField,
    {
        Self {
            annotation,
            width,
            source: InputSource::Cell {
                cell,
                low_bits: |value, width| {
                    let mut rest = *value;
                    (0..width)
                        .map(|_| {
                            let bit = bool::from(rest.is_odd());
                            if bit {
                                rest -= F::ONE;
                            }
                            rest *= F::TWO_INV;
                            bit
                        })
                        .collect()
                },
                max_width: F::NUM_BITS as usize,
            },
        }
    }

    /// `width` bits that no cell holds. `bit` gives the value of the bit at an
    /// index below `width`, and a backend calls it only when it computes a
    /// witness.
    pub fn from_witness(
        annotation: &'a dyn Fn() -> String,
        width: usize,
        bit: &'a dyn Fn(usize) -> Value<bool>,
    ) -> Self {
        Self {
            annotation,
            width,
            source: InputSource::Witness(bit),
        }
    }

    /// The name of this input.
    pub fn annotation(&self) -> String {
        (self.annotation)()
    }

    /// The number of bits of this input.
    pub fn width(&self) -> usize {
        self.width
    }

    /// The cell that holds the bits of this input, if one does.
    pub fn cell(&self) -> Option<Cell> {
        match &self.source {
            InputSource::Cell { cell, .. } => Some(cell.cell()),
            InputSource::Witness(_) => None,
        }
    }

    /// The values of the bits of this input, least significant first, if all
    /// are known. A backend calls this only when it computes a witness.
    pub fn bits(&self) -> Value<Vec<bool>> {
        match &self.source {
            InputSource::Cell { cell, low_bits, .. } => {
                cell.value().map(|value| low_bits(value, self.width))
            }
            InputSource::Witness(bit) => {
                (0..self.width)
                    .map(bit)
                    .fold(Value::known(vec![]), |bits, bit| {
                        bits.zip(bit).map(|(mut bits, bit)| {
                            bits.push(bit);
                            bits
                        })
                    })
            }
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        let max_width = match self.source {
            InputSource::Cell { max_width, .. } => max_width,
            InputSource::Witness(_) => usize::MAX,
        };
        if (1..=max_width).contains(&self.width) {
            Ok(())
        } else {
            Err("segment input width is zero or exceeds the bit length of the field")
        }
    }
}

impl<F: Field> fmt::Debug for SegmentInput<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegmentInput")
            .field("cell", &self.cell())
            .field("width", &self.width)
            .finish()
    }
}

/// An output of a segment: bits that the call gives consecutive slots to.
pub struct SegmentOutput {
    annotation: Box<dyn Fn() -> String>,
    bits: Vec<BinaryWire>,
}

impl SegmentOutput {
    /// Names `bits` as an output.
    pub fn new(annotation: impl Fn() -> String + 'static, bits: &[BinaryWire]) -> Self {
        Self {
            annotation: Box::new(annotation),
            bits: bits.to_vec(),
        }
    }

    /// The name of the output.
    pub fn annotation(&self) -> String {
        (self.annotation)()
    }

    /// The bits of the output, which need not have slots.
    pub fn bits(&self) -> &[BinaryWire] {
        &self.bits
    }
}

impl fmt::Debug for SegmentOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegmentOutput")
            .field("bits", &self.bits)
            .finish()
    }
}

/// The interface that a backend implements to receive the body of a segment.
///
/// It mirrors [`Segment`] operation for operation, over wires. The inputs and
/// the outputs of a segment are not operations of this trait: the backend's
/// [`Layouter::assign_segment`] allocates them.
///
/// [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment
pub trait SegmentAssignment {
    /// The bit `linear + left * right`. See [`Segment::assign`].
    fn assign(&mut self, linear: BinaryWire, product: [BinaryWire; 2])
        -> Result<BinaryWire, Error>;

    /// Names an affine form as one wire. See [`Segment::derive`].
    fn derive(&mut self, wire: BinaryWire) -> Result<BinaryWire, Error>;

    /// The wrapping sum of two or three words of `width` bits, each with its
    /// bits least significant first, as the sum is. See
    /// [`Segment::add_words`].
    fn add_words(
        &mut self,
        width: usize,
        operands: &[&[BinaryWire]],
    ) -> Result<Vec<BinaryWire>, Error>;

    /// Enters a namespace. See [`Segment::namespace`].
    ///
    /// A backend that keeps no names does not call `name`.
    fn push_namespace(&mut self, name: &mut dyn FnMut() -> String);

    /// Leaves the namespace that was entered last.
    fn pop_namespace(&mut self);

    /// Enters a nested segment, which reads only the wires that
    /// [`Self::admit`] passes in and the wires that are made in it. See
    /// [`Segment::nest`].
    fn enter_nested(&mut self);

    /// Leaves the nested segment that was entered last.
    fn exit_nested(&mut self);

    /// Passes a wire of the enclosing scope into the nested segment that is
    /// open, as a bit of an input of it.
    fn admit(&mut self, wire: &BinaryWire) -> Result<BinaryWire, Error>;

    /// Passes a wire of the nested segment that is open out to the enclosing
    /// scope, as a bit of an output of it.
    fn release(&mut self, wire: &BinaryWire) -> Result<BinaryWire, Error>;

    /// Names the wires that `wires` returns in the current namespace: as an
    /// input of it, with `input`, or as built in it. With `word`, the wires
    /// are an array of words of that many wires each. See [`Segment::nest`]
    /// and [`Segment::annotate`].
    ///
    /// A backend that keeps no names calls neither `name` nor `wires`.
    fn annotate(
        &mut self,
        name: &mut dyn FnMut() -> String,
        wires: &mut dyn FnMut() -> Vec<BinaryWire>,
        word: Option<usize>,
        input: bool,
    );
}

impl SegmentAssignment for BinaryCircuitBuilder {
    fn assign(
        &mut self,
        linear: BinaryWire,
        product: [BinaryWire; 2],
    ) -> Result<BinaryWire, Error> {
        BinaryCircuitBuilder::assign(self, linear, Some(product)).map_err(Error::BinaryCircuit)
    }

    fn derive(&mut self, wire: BinaryWire) -> Result<BinaryWire, Error> {
        BinaryCircuitBuilder::derive(self, wire).map_err(Error::BinaryCircuit)
    }

    fn add_words(
        &mut self,
        width: usize,
        operands: &[&[BinaryWire]],
    ) -> Result<Vec<BinaryWire>, Error> {
        fn add<const N: usize>(
            builder: &mut BinaryCircuitBuilder,
            operands: &[&[BinaryWire]],
        ) -> Result<Vec<BinaryWire>, &'static str> {
            let words = operands
                .iter()
                .map(|&word| <&[BinaryWire; N]>::try_from(word))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "word addition operand has the wrong width")?;
            Ok(builder.add_words(&words)?.to_vec())
        }
        match width {
            32 => add::<32>(self, operands),
            64 => add::<64>(self, operands),
            _ => Err("unsupported word addition shape"),
        }
        .map_err(Error::BinaryCircuit)
    }

    fn push_namespace(&mut self, name: &mut dyn FnMut() -> String) {
        BinaryCircuitBuilder::push_namespace(self, name);
    }

    fn pop_namespace(&mut self) {
        BinaryCircuitBuilder::pop_namespace(self);
    }

    fn enter_nested(&mut self) {
        BinaryCircuitBuilder::enter_nested(self);
    }

    fn exit_nested(&mut self) {
        BinaryCircuitBuilder::exit_nested(self);
    }

    fn admit(&mut self, wire: &BinaryWire) -> Result<BinaryWire, Error> {
        BinaryCircuitBuilder::admit(self, wire.clone()).map_err(Error::BinaryCircuit)
    }

    fn release(&mut self, wire: &BinaryWire) -> Result<BinaryWire, Error> {
        BinaryCircuitBuilder::release(self, wire.clone()).map_err(Error::BinaryCircuit)
    }

    fn annotate(
        &mut self,
        name: &mut dyn FnMut() -> String,
        wires: &mut dyn FnMut() -> Vec<BinaryWire>,
        word: Option<usize>,
        input: bool,
    ) {
        if self.records_annotations() {
            self.annotate_bits(name(), Self::bits_of(&wires()), word, input);
        }
    }
}

impl BinaryCircuitBuilder {
    /// Opens a segment, as a backend does in `Layouter::assign_segment`: the
    /// runs of bits allocated from here are those of segment `index`, and at
    /// most `word_additions` of the additions that follow are word additions.
    ///
    /// The wires that the builder made before this call belong to the segments
    /// before this one, and no operation accepts them from here on.
    pub fn open_segment(&mut self, index: usize, word_additions: WordAdditions) {
        self.segment = index;
        self.open_segment_scope();
        self.word_addition_budgets = [word_additions.two_operand, word_additions.three_operand];
    }

    /// Allocates the bits of an input of a segment, in consecutive slots, and
    /// names them as the input does.
    pub fn input_bits<F: Field>(
        &mut self,
        input: &SegmentInput<'_, F>,
    ) -> Result<AssignedBits, Error> {
        input.validate().map_err(Error::BinaryCircuit)?;
        let start = self.bit_count();
        let wires = (0..input.width())
            .map(|_| self.input())
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::BinaryCircuit)?;
        self.annotate_wires(|| input.annotation(), &wires);
        Ok(AssignedBits {
            wires,
            segment: self.segment,
            start,
        })
    }

    /// Gives each bit of an output of a segment a slot of its own, in
    /// consecutive slots, and names them as the output does.
    pub fn output_bits(&mut self, output: &SegmentOutput) -> Result<AssignedBits, Error> {
        let start = self.bit_count();
        let wires = output
            .bits()
            .iter()
            .map(|bit| self.assign(bit.clone(), None))
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::BinaryCircuit)?;
        self.annotate_wires(|| output.annotation(), &wires);
        Ok(AssignedBits {
            wires,
            segment: self.segment,
            start,
        })
    }
}

/// The body of a segment: the gates that compute its outputs from its inputs.
///
/// This is the binary counterpart of [`Region`]: a typed interface over the
/// backend's [`SegmentAssignment`].
///
/// [`Region`]: crate::circuit::Region
pub struct Segment<'a> {
    assignment: &'a mut dyn SegmentAssignment,
    /// Whether this value entered a namespace, which it leaves when dropped.
    namespaced: bool,
    /// Whether this value entered a nested segment, which it leaves when
    /// dropped.
    nested: bool,
}

/// Bits that a part of a segment names: a bit, a sequence of bits, a word, an
/// array of words of one width, or a byte string.
pub trait NamedBits {
    /// The bits, in the order in which a name states them.
    ///
    /// The bits of a sequence are in its order. The bits of an integer, which
    /// a word and each byte of a byte string are, are by weight, the least
    /// significant first.
    fn bits(&self) -> Vec<BinaryWire>;

    /// The width of each word, if these bits are an array of words.
    fn word_width(&self) -> Option<usize> {
        None
    }
}

impl NamedBits for BinaryWire {
    fn bits(&self) -> Vec<BinaryWire> {
        vec![self.clone()]
    }
}

impl NamedBits for [BinaryWire] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.to_vec()
    }
}

impl<const N: usize> NamedBits for [BinaryWire; N] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.to_vec()
    }
}

impl NamedBits for Vec<BinaryWire> {
    fn bits(&self) -> Vec<BinaryWire> {
        self.clone()
    }
}

impl<T: NamedBits + ?Sized> NamedBits for &T {
    fn bits(&self) -> Vec<BinaryWire> {
        T::bits(self)
    }

    fn word_width(&self) -> Option<usize> {
        T::word_width(self)
    }
}

/// Bits that pass into or out of a nested segment. Each bit passes as a wire
/// of the scope that it passes to, so the bits arrive as values of their own.
pub trait NestedBits: NamedBits {
    /// The bits as the scope that they pass to holds them.
    type Passed;

    /// These bits with `pass` applied to each, in the order of
    /// [`NamedBits::bits`].
    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Self::Passed, Error>;
}

/// What passes a wire into or out of a nested segment.
pub type PassWire<'a> = dyn FnMut(&BinaryWire) -> Result<BinaryWire, Error> + 'a;

/// The items of `items`, or the first error among them.
pub(crate) fn try_array<T, const N: usize>(items: [Result<T, Error>; N]) -> Result<[T; N], Error> {
    let items = items.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(<[T; N]>::try_from(items).unwrap_or_else(|_| unreachable!("an array of N has N items")))
}

impl NestedBits for BinaryWire {
    type Passed = BinaryWire;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<BinaryWire, Error> {
        pass(self)
    }
}

impl NestedBits for [BinaryWire] {
    type Passed = Vec<BinaryWire>;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Vec<BinaryWire>, Error> {
        self.iter().map(pass).collect()
    }
}

impl<const N: usize> NestedBits for [BinaryWire; N] {
    type Passed = [BinaryWire; N];

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<[BinaryWire; N], Error> {
        try_array(self.each_ref().map(pass))
    }
}

impl NestedBits for Vec<BinaryWire> {
    type Passed = Vec<BinaryWire>;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Vec<BinaryWire>, Error> {
        self.as_slice().try_map(pass)
    }
}

impl<T: NestedBits + ?Sized> NestedBits for &T {
    type Passed = T::Passed;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<T::Passed, Error> {
        T::try_map(self, pass)
    }
}

/// Bits that a nested segment takes, with the name that it has for them. See
/// [`Segment::nest`].
#[derive(Clone, Debug)]
pub struct NestedInput<A, T> {
    annotation: A,
    bits: T,
}

/// Names bits that a nested segment takes. `annotation` is evaluated only by
/// a backend that keeps names.
pub fn input<A, AR, T>(annotation: A, bits: T) -> NestedInput<A, T>
where
    A: Fn() -> AR,
    AR: CellAnnotation,
    T: NamedBits,
{
    NestedInput { annotation, bits }
}

/// Bits that a nested segment returns, with the name that it has for them.
/// See [`Segment::nest`].
#[derive(Clone, Debug)]
pub struct NestedOutput<A, T> {
    annotation: A,
    bits: T,
}

/// Names bits that a nested segment returns. `annotation` is evaluated only
/// by a backend that keeps names.
pub fn output<A, AR, T>(annotation: A, bits: T) -> NestedOutput<A, T>
where
    A: Fn() -> AR,
    AR: CellAnnotation,
    T: NamedBits,
{
    NestedOutput { annotation, bits }
}

/// The way into or out of a nested segment, which names the bits that pass
/// and passes each to the scope beyond.
pub struct Crossing<'a> {
    assignment: &'a mut dyn SegmentAssignment,
    /// Whether the bits pass into the nested segment, as its inputs.
    inward: bool,
}

impl fmt::Debug for Crossing<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Crossing")
            .field("inward", &self.inward)
            .finish_non_exhaustive()
    }
}

impl Crossing<'_> {
    fn pass<T: NestedBits>(
        &mut self,
        name: &dyn Fn() -> String,
        bits: &T,
    ) -> Result<T::Passed, Error> {
        self.assignment.annotate(
            &mut || name(),
            &mut || bits.bits(),
            bits.word_width(),
            self.inward,
        );
        if self.inward {
            bits.try_map(&mut |wire| self.assignment.admit(wire))
        } else {
            bits.try_map(&mut |wire| self.assignment.release(wire))
        }
    }
}

/// The inputs or the outputs of a nested segment: a [`NestedInput`] or a
/// [`NestedOutput`], or an array or a tuple of them.
pub trait Named {
    /// The bits without their names, as the scope that they pass to holds
    /// them.
    type Bits;

    /// Names each of the bits and passes it over `crossing`, in order.
    fn named(self, crossing: &mut Crossing<'_>) -> Result<Self::Bits, Error>;
}

/// The inputs of a nested segment.
pub trait NestedInputs: Named {}

/// The outputs of a nested segment.
pub trait NestedOutputs: Named {}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NestedBits> Named for NestedInput<A, T> {
    type Bits = T::Passed;

    fn named(self, crossing: &mut Crossing<'_>) -> Result<T::Passed, Error> {
        crossing.pass(&|| (self.annotation)().as_str().into(), &self.bits)
    }
}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NestedBits> NestedInputs for NestedInput<A, T> {}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NestedBits> Named for NestedOutput<A, T> {
    type Bits = T::Passed;

    fn named(self, crossing: &mut Crossing<'_>) -> Result<T::Passed, Error> {
        crossing.pass(&|| (self.annotation)().as_str().into(), &self.bits)
    }
}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NestedBits> NestedOutputs for NestedOutput<A, T> {}

impl<T: Named, const N: usize> Named for [T; N] {
    type Bits = [T::Bits; N];

    fn named(self, crossing: &mut Crossing<'_>) -> Result<Self::Bits, Error> {
        try_array(self.map(|each| each.named(crossing)))
    }
}

impl<T: NestedInputs, const N: usize> NestedInputs for [T; N] {}

impl<T: NestedOutputs, const N: usize> NestedOutputs for [T; N] {}

macro_rules! named_tuple {
    ($($each:ident),+) => {
        impl<$($each: Named),+> Named for ($($each,)+) {
            type Bits = ($($each::Bits,)+);

            #[expect(non_snake_case, reason = "the fields take the names of their types")]
            fn named(self, crossing: &mut Crossing<'_>) -> Result<Self::Bits, Error> {
                let ($($each,)+) = self;
                Ok(($($each.named(crossing)?,)+))
            }
        }

        impl<$($each: NestedInputs),+> NestedInputs for ($($each,)+) {}

        impl<$($each: NestedOutputs),+> NestedOutputs for ($($each,)+) {}
    };
}

named_tuple!(A, B);
named_tuple!(A, B, C);
named_tuple!(A, B, C, D);
named_tuple!(A, B, C, D, E);
named_tuple!(A, B, C, D, E, F);
named_tuple!(A, B, C, D, E, F, G);
named_tuple!(A, B, C, D, E, F, G, H);

impl Drop for Segment<'_> {
    fn drop(&mut self) {
        if self.nested {
            self.assignment.exit_nested();
        }
        if self.namespaced {
            self.assignment.pop_namespace();
        }
    }
}

impl fmt::Debug for Segment<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Segment").finish_non_exhaustive()
    }
}

impl<'a> Segment<'a> {
    /// The body of a segment that `assignment` receives.
    pub fn new(assignment: &'a mut dyn SegmentAssignment) -> Self {
        Self {
            assignment,
            namespaced: false,
            nested: false,
        }
    }

    /// Enters a namespace: whatever is built through the returned segment is
    /// grouped under `name`, until the returned segment is dropped.
    ///
    /// A caller enters one to tell apart what it builds. The function that
    /// builds an operation names it with [`Self::nest`]. A namespace only
    /// names: it allocates nothing, changes no gate, and reads whatever the
    /// segment around it reads.
    pub fn namespace<NR, N>(&mut self, name: N) -> Segment<'_>
    where
        NR: NamespaceAnnotation,
        N: FnOnce() -> NR,
    {
        let mut name = Some(name);
        self.assignment.push_namespace(&mut || {
            let name = name.take().expect("a namespace is named once");
            name().as_str().into()
        });
        Segment {
            assignment: self.assignment,
            namespaced: true,
            nested: false,
        }
    }

    /// Builds a nested segment: a computation from `inputs` to the outputs
    /// that `body` returns, grouped under `name`. `body` receives the bits of
    /// the inputs, in the order and the grouping of `inputs`.
    ///
    /// `body` computes from those bits, from constants, and from what it
    /// builds. A wire of the segment around it that is not among `inputs` is
    /// not a bit that it can read, and an operation that is given one returns
    /// [`Error::BinaryCircuit`]. Likewise the segment around it reads only the
    /// outputs: a wire that `body` built and did not return is refused there.
    ///
    /// The function that builds an operation calls this, so that every use of
    /// the operation has the same name, the same inputs, and the same
    /// outputs. A caller that tells its uses of the operation apart enters a
    /// [`Self::namespace`] around the call.
    ///
    /// Nesting allocates nothing and changes no gate, and a backend that
    /// keeps no names evaluates none.
    pub fn nest<I: NestedInputs, O: NestedOutputs>(
        &mut self,
        name: &'static str,
        inputs: I,
        body: impl FnOnce(&mut Segment<'_>, I::Bits) -> Result<O, Error>,
    ) -> Result<O::Bits, Error> {
        let mut nested = self.namespace(|| name);
        nested.assignment.enter_nested();
        nested.nested = true;
        let inputs = inputs.named(&mut Crossing {
            assignment: &mut *nested.assignment,
            inward: true,
        })?;
        let outputs = body(&mut nested, inputs)?;
        outputs.named(&mut Crossing {
            assignment: &mut *nested.assignment,
            inward: false,
        })
    }

    /// Names bits that this segment builds on the way to its outputs, whether
    /// or not they needed a gate: what a reader of it would look for.
    pub fn annotate<A, AR, B>(&mut self, annotation: A, bits: &B)
    where
        A: Fn() -> AR,
        AR: CellAnnotation,
        B: NamedBits + ?Sized,
    {
        self.annotate_named(&|| annotation().as_str().into(), &bits, false);
    }

    fn annotate_named(&mut self, name: &dyn Fn() -> String, bits: &dyn NamedBits, input: bool) {
        self.assignment.annotate(
            &mut || name(),
            &mut || bits.bits(),
            bits.word_width(),
            input,
        );
    }

    /// The bit `left * right`.
    ///
    /// Allocates a gate unless the product folds. See [`Self::assign`].
    pub fn and(&mut self, left: &BinaryWire, right: &BinaryWire) -> Result<BinaryWire, Error> {
        self.assign(&BinaryWire::default(), [left, right])
    }

    /// The bit `linear + left * right`.
    ///
    /// Allocates a gate unless the product folds: a product with a constant
    /// factor, of a bit with itself, or of a bit with its complement is an
    /// affine form of the operands, which allocates nothing.
    pub fn assign(
        &mut self,
        linear: &BinaryWire,
        [left, right]: [&BinaryWire; 2],
    ) -> Result<BinaryWire, Error> {
        self.assignment
            .assign(linear.clone(), [left.clone(), right.clone()])
    }

    /// Names an affine form as one wire, without allocating a bit, so that
    /// later operations read one wire in place of the form.
    pub fn derive(&mut self, bit: &BinaryWire) -> Result<BinaryWire, Error> {
        self.assignment.derive(bit.clone())
    }

    /// Returns the wrapping sum of two or three words of `N` bits, where `N`
    /// is 32 or 64.
    ///
    /// A bit of an operand may be a constant or any affine form. The backend
    /// decides how the sum is built.
    pub fn add_words<const N: usize>(&mut self, operands: &[&Word<N>]) -> Result<Word<N>, Error> {
        Word::sum(operands, |words| self.assignment.add_words(N, words))
    }
}

#[cfg(test)]
mod tests {
    use pasta_curves::{EqAffine, Fp};

    use super::*;
    use crate::{
        circuit::{
            binary::{
                annotations::{names, Event},
                BitOrder,
            },
            Layouter, SimpleFloorPlanner,
        },
        plonk::{keygen_vk, Advice, Circuit, Column, ConstraintSystem},
        poly::commitment::Params,
    };

    type Word32 = Word<32>;

    /// The word that the first 32 of `bits` are, least significant first.
    fn word(bits: &[BinaryWire]) -> Word32 {
        Word::from_bits(&bits[..32], BitOrder::LeastSignificantFirst).unwrap()
    }

    /// Allocates an input of `width` witness bits.
    fn witness(builder: &mut BinaryCircuitBuilder, name: &str, width: usize) -> AssignedBits {
        builder
            .input_bits::<Fp>(&SegmentInput::from_witness(&|| name.into(), width, &|_| {
                Value::unknown()
            }))
            .unwrap()
    }

    fn word_bits(value: u32) -> impl Iterator<Item = bool> {
        (0..u32::BITS).map(move |bit| value >> bit & 1 != 0)
    }

    /// The body of a segment that computes `((a + b) ^ (a >>> 7)) & !b` and
    /// `a + 0`.
    fn body(mut segment: Segment<'_>, a: &Word32, b: &Word32) -> Result<Vec<SegmentOutput>, Error> {
        let sum = segment.add_words(&[a, b])?;
        let mixed = segment.nest(
            "mix",
            (input(|| "a", a), input(|| "b", b), input(|| "sum", &sum)),
            |mix, (a, b, sum)| {
                let [a, b, sum] =
                    [&a, &b, &sum].map(|word| word.to_bits(BitOrder::LeastSignificantFirst));
                let mut mixed = Vec::new();
                for i in 0..32 {
                    let rotated = sum[i].clone().xor(&a[(i + 7) % 32])?;
                    mixed.push(mix.and(&rotated, &b[i].clone().not())?);
                }
                Ok(output(|| "mixed", mixed))
            },
        )?;
        let zero = Word::constant(0)?;
        let unchanged = segment.add_words(&[a, &zero])?;
        Ok(vec![
            SegmentOutput::new(|| "mixed".into(), &mixed),
            SegmentOutput::new(
                || "unchanged".into(),
                &unchanged.to_bits(BitOrder::LeastSignificantFirst),
            ),
        ])
    }

    #[test]
    fn a_segment_computes_its_outputs_from_its_inputs() {
        for budget in [
            WordAdditions::default(),
            WordAdditions {
                two_operand: 1,
                three_operand: 0,
            },
        ] {
            let mut builder = BinaryCircuitBuilder::new();
            builder.open_segment(0, budget);
            let [a, b] = ["a", "b"].map(|name| witness(&mut builder, name, 32));
            let outputs = body(Segment::new(&mut builder), &word(&a), &word(&b)).unwrap();
            assert_eq!(outputs[0].annotation(), "mixed");
            let before = builder.bit_count();
            let runs: Vec<_> = outputs
                .iter()
                .map(|output| builder.output_bits(output).unwrap())
                .collect();
            // Each bit of an output has a slot of its own, in order.
            assert_eq!(builder.bit_count(), before + 64);
            let indices: Vec<Vec<usize>> = runs
                .iter()
                .map(|run| {
                    run.iter()
                        .map(|bit| builder.wire_index(bit).unwrap())
                        .collect()
                })
                .collect();
            for run in &indices {
                assert!(run.windows(2).all(|pair| pair[1] == pair[0] + 1));
            }
            let circuit = builder.build();
            assert_eq!(
                circuit.additions.len(),
                budget.two_operand,
                "a sum with a zero operand takes no budget"
            );
            for (x, y) in [(0, 0), (u32::MAX, 1), (0x9e37_79b9, 0x7f4a_7c15)] {
                let inputs: Vec<_> = word_bits(x).chain(word_bits(y)).collect();
                let bits = circuit.evaluate(&inputs).unwrap();
                let value = |run: usize| {
                    indices[run]
                        .iter()
                        .enumerate()
                        .fold(0, |word, (i, &slot)| word | (u32::from(bits[slot]) << i))
                };
                assert_eq!(value(0), (x.wrapping_add(y) ^ x.rotate_right(7)) & !y);
                assert_eq!(value(1), x);
            }
        }
    }

    #[test]
    fn a_run_within_a_run_has_its_slots() {
        let mut builder = BinaryCircuitBuilder::new();
        witness(&mut builder, "skipped", 3);
        let bits = witness(&mut builder, "bits", 8);
        let run = bits.get(2..6).expect("the run is within the bits");
        assert_eq!((run.segment(), run.slots()), (bits.segment(), 5..9));
        assert_eq!(run.len(), 4);
        assert!(bits.get(6..9).is_none());
    }

    #[test]
    fn bits_of_different_circuits_do_not_mix() {
        let mut builder = BinaryCircuitBuilder::new();
        let own = witness(&mut builder, "bit", 1);
        let foreign = witness(&mut BinaryCircuitBuilder::new(), "bit", 1);
        assert!(matches!(
            own[0].clone().xor(&foreign[0]),
            Err(Error::BinaryCircuit(_))
        ));
        let mut segment = Segment::new(&mut builder);
        assert!(matches!(
            segment.and(&own[0], &foreign[0]),
            Err(Error::BinaryCircuit(_))
        ));
        // A constant belongs to every circuit.
        let folded = segment.and(&own[0], &BinaryWire::constant(true)).unwrap();
        assert_eq!(folded.constant_value(), None);
        drop(segment);
        assert_eq!(builder.bit_count(), 1);
    }

    #[test]
    fn bits_of_an_earlier_segment_do_not_enter_a_later_one() {
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(0, WordAdditions::default());
        let earlier = witness(&mut builder, "earlier", 2);
        let kept = Segment::new(&mut builder)
            .and(&earlier[0], &earlier[1])
            .unwrap();
        builder.open_segment(1, WordAdditions::default());
        let own = witness(&mut builder, "own", 1);
        let another_segment = |result: Result<_, Error>| {
            assert!(matches!(
                result,
                Err(Error::BinaryCircuit(
                    "binary wire belongs to another segment"
                ))
            ));
        };
        // Without the builder, the XOR knows only that the scopes differ.
        assert!(matches!(
            own[0].clone().xor(&earlier[0]),
            Err(Error::BinaryCircuit(
                "binary wires belong to different segments or nested segments"
            ))
        ));
        let mut segment = Segment::new(&mut builder);
        another_segment(segment.and(&own[0], &earlier[0]).map(|_| ()));
        another_segment(segment.and(&kept, &kept).map(|_| ()));
        another_segment(segment.derive(&earlier[0]).map(|_| ()));
        let [own_word, earlier_word] =
            [&own, &earlier].map(|bits| word(&vec![bits[0].clone(); 32]));
        another_segment(segment.add_words(&[&own_word, &earlier_word]).map(|_| ()));
        // A constant belongs to every segment.
        segment.and(&own[0], &BinaryWire::constant(true)).unwrap();
        drop(segment);
        another_segment(
            builder
                .output_bits(&SegmentOutput::new(|| "earlier".into(), &earlier))
                .map(|_| ()),
        );
        // The segment gave no bit a slot beyond its input.
        assert_eq!(builder.bit_count(), 4);
    }

    #[test]
    fn a_nested_segment_reads_its_inputs_and_what_it_builds() {
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(0, WordAdditions::default());
        let bits = witness(&mut builder, "bits", 3);
        let [a, b, c] = [0, 1, 2].map(|bit| bits[bit].clone());
        let another_nested = |result: Result<(), Error>| {
            assert!(matches!(
                result,
                Err(Error::BinaryCircuit(
                    "binary wire is not an input of the nested segment that reads it"
                ))
            ));
        };
        let mut segment = Segment::new(&mut builder);
        // A wire of the enclosing segment that is not an input.
        another_nested(
            segment
                .nest("and", input(|| "a", &a), |nested, a| {
                    Ok(output(|| "and", nested.and(&a, &b)?))
                })
                .map(|_| ()),
        );
        // A wire that is built in a nested segment and is not an output.
        let mut kept = None;
        let and = segment
            .nest(
                "and",
                (input(|| "a", &a), input(|| "b", &b)),
                |nested, (a, b)| {
                    let and = nested.and(&a, &b)?;
                    kept = Some(nested.and(&and, &BinaryWire::constant(true))?);
                    // An affine form of the inputs, and a nested segment inside.
                    let either = a.clone().xor(&b)?.xor(&and)?;
                    let inner =
                        nested.nest("inner", input(|| "either", &either), |inner, either| {
                            Ok(output(|| "both", inner.and(&either, &either)?))
                        })?;
                    Ok(output(|| "and", nested.and(&inner, &and)?))
                },
            )
            .unwrap();
        let kept = kept.expect("the nested segment ran");
        another_nested(segment.and(&kept, &c).map(|_| ()));
        // An output is a wire of the enclosing segment, and an input still is.
        segment.and(&and, &c).unwrap();
        segment.and(&a, &b).unwrap();
        // A segment that fails is left.
        another_nested(
            segment
                .nest("fails", input(|| "a", &a), |nested, _| {
                    nested.and(&b, &c).map(|bit| output(|| "bit", bit))
                })
                .map(|_| ()),
        );
        segment.and(&a, &c).unwrap();
        // A namespace only names, and reads what encloses it.
        segment.namespace(|| "named").and(&b, &c).unwrap();
    }

    #[test]
    fn a_segment_names_its_parts() {
        let mut builder = BinaryCircuitBuilder::new().with_annotations();
        let [a, b] = ["a", "b"].map(|name| witness(&mut builder, name, 32));
        let outputs = body(Segment::new(&mut builder), &word(&a), &word(&b)).unwrap();
        for output in &outputs {
            builder.output_bits(output).unwrap();
        }
        let events = builder.build().annotations.unwrap().events;
        assert_eq!(
            names(&events),
            [
                "a: 32",
                "b: 32",
                "enter add",
                "a: 32, input",
                "b: 32, input",
                "sum: 32",
                "exit",
                "enter mix",
                "a: 32, input",
                "b: 32, input",
                "sum: 32, input",
                "mixed: 32",
                "exit",
                "mixed: 32",
                "unchanged: 32",
            ]
        );
    }

    #[test]
    fn words_are_named_as_an_array_of_their_width() {
        let mut builder = BinaryCircuitBuilder::new().with_annotations();
        let bits = witness(&mut builder, "bits", 6).to_vec();
        let mut segment = Segment::new(&mut builder);
        let words: Vec<Word<2>> = bits
            .chunks(2)
            .map(|word| Word::from_bits(word, BitOrder::LeastSignificantFirst).unwrap())
            .collect();
        segment.annotate(|| "words", &words);
        segment.annotate(|| "bits of the words", &bits[..]);
        segment.annotate(|| "bit", &bits[0]);
        let none: &[Word<2>] = &[];
        segment.annotate(|| "none", none);
        drop(segment);
        let events = builder.build().annotations.unwrap().events;
        let named: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Wires {
                    name, bits, word, ..
                } if name != "bits" => Some((&name[..], bits.len(), *word)),
                _ => None,
            })
            .collect();
        assert_eq!(
            named,
            [
                ("words", 6, Some(2)),
                ("bits of the words", 6, None),
                ("bit", 1, None),
                ("none", 0, Some(2)),
            ]
        );
    }

    /// An operation that names itself: the sum of two words, and that sum
    /// with every bit that `mask` clears removed.
    fn masked_sum(
        segment: &mut Segment<'_>,
        a: &Word32,
        b: &Word32,
        mask: &Word32,
    ) -> Result<(Word32, Word32), Error> {
        segment.nest(
            "masked sum",
            (input(|| "a", a), input(|| "b", b), input(|| "mask", mask)),
            |nested, (a, b, mask)| {
                let sum = nested.add_words(&[&a, &b])?;
                let order = BitOrder::LeastSignificantFirst;
                let masked = sum
                    .to_bits(order)
                    .iter()
                    .zip(mask.to_bits(order).iter())
                    .map(|(bit, mask)| nested.and(bit, mask))
                    .collect::<Result<Vec<_>, _>>()?;
                let masked = Word::from_bits(&masked, order)?;
                Ok((output(|| "sum", sum), output(|| "masked", masked)))
            },
        )
    }

    #[test]
    fn a_nested_segment_names_its_inputs_and_its_outputs() {
        let mut builder = BinaryCircuitBuilder::new().with_annotations();
        let [a, b] = ["a", "b"].map(|name| word(&witness(&mut builder, name, 32)));
        let mut segment = Segment::new(&mut builder);
        let (sum, masked) = masked_sum(&mut segment, &a, &b, &a).unwrap();
        segment.annotate(|| "both", &[sum, masked]);
        drop(segment);
        let events = builder.build().annotations.unwrap().events;
        assert_eq!(
            names(&events),
            [
                "a: 32",
                "b: 32",
                "enter masked sum",
                "a: 32, input",
                "b: 32, input",
                "mask: 32, input",
                "enter add",
                "a: 32, input",
                "b: 32, input",
                "sum: 32",
                "exit",
                "sum: 32",
                "masked: 32",
                "exit",
                "both: 64",
            ]
        );
    }

    #[test]
    fn a_backend_that_keeps_no_names_evaluates_none() {
        let mut builder = BinaryCircuitBuilder::new();
        let mut segment = Segment::new(&mut builder);
        let bit = BinaryWire::constant(true);
        drop(segment.namespace(|| -> String { panic!("evaluated") }));
        segment.annotate(|| -> String { panic!("evaluated") }, &bit);
        segment
            .nest(
                "nested",
                input(|| -> String { panic!("evaluated") }, &bit),
                |_, bit| Ok(output(|| -> String { panic!("evaluated") }, bit.clone())),
            )
            .unwrap();
        drop(segment);
        assert!(builder.build().annotations.is_none());
    }

    #[derive(Clone)]
    struct BinaryMode {
        advice: Column<Advice>,
    }

    /// A circuit that opens a segment, or that turns bits into a cell.
    #[derive(Default)]
    struct Unsupported {
        from_bits: bool,
    }

    impl Circuit<Fp> for Unsupported {
        type Config = BinaryMode;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                from_bits: self.from_bits,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let advice = meta.advice_column();
            meta.enable_equality(advice);
            BinaryMode { advice }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            if self.from_bits {
                let bits = witness(&mut BinaryCircuitBuilder::new(), "byte", 8);
                layouter.assign_region(
                    || "bits to a cell",
                    |mut region| {
                        region
                            .assign_advice_from_bits(|| "byte", config.advice, 0, &bits)
                            .map(|_| ())
                    },
                )
            } else {
                layouter
                    .namespace(|| "gadget")
                    .assign_segment(
                        || "segment",
                        WordAdditions::default(),
                        &[],
                        |_, _| Ok(vec![]),
                    )
                    .map(|_| ())
            }
        }
    }

    #[test]
    fn a_backend_without_binary_circuits_rejects_a_circuit_that_uses_one() {
        for from_bits in [false, true] {
            assert!(matches!(
                keygen_vk(&Params::<EqAffine>::new(4), &Unsupported { from_bits }),
                Err(Error::BinaryCircuitUnsupported)
            ));
        }
    }
}
