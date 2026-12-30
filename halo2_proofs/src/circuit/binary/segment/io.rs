//! The inputs and the outputs of a segment, as a gadget names them and as it
//! holds them.
//!
//! A gadget names each input and each output of a segment in the call that
//! builds it. [`cell`], [`witness`], and [`input`] name inputs, and [`placed`]
//! and [`output`] name outputs. [`Layouter::assign_segment`] takes and returns
//! arrays and tuples of these, which are a [`SegmentInputs`] and a
//! [`SegmentOutputs`]. [`Segment::nest`] takes those that [`input`] and
//! [`output`] name, which are a [`NestedInputs`] and a [`NestedOutputs`].
//!
//! Outside its segment, an output is an [`AssignedBits`] or a [`PassedBits`]
//! in the arrangement that the segment returned it in, which is a
//! [`BitShape`].
//!
//! [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment

use std::{fmt, marker::PhantomData};

use ff::{Field, PrimeField};

#[cfg(doc)]
use super::Segment;
use super::{
    backend::SegmentAssignment,
    lowering::{LowerBits, LowerInputs, LowerOutputs, SegmentBits},
};
use crate::{
    circuit::{
        binary::{BinaryWire, Word},
        AssignedCell, CellAnnotation, Value,
    },
    plonk::Error,
};

/// Names `cell` as an input of a segment that is a word of `N` bits.
///
/// The cell is constrained to equal the word: a cell whose value is `2^N` or
/// more satisfies no circuit.
///
/// `N` is from one through the capacity of the field, so that each word is
/// the value of one cell. A segment that is given another width returns an
/// error.
pub fn cell<'a, const N: usize, F: PrimeField>(
    annotation: &'a dyn Fn() -> String,
    cell: &'a AssignedCell<F, F>,
) -> CellInput<'a, F, N> {
    CellInput { annotation, cell }
}

/// Names a word of `N` bits that no cell holds as an input of a segment.
///
/// `bit` gives the value of the bit of weight `2^i` of the word, for `i`
/// below `N`. A backend calls it only when it computes a witness.
pub fn witness<'a, const N: usize>(
    annotation: &'a dyn Fn() -> String,
    bit: &'a dyn Fn(usize) -> Value<bool>,
) -> WitnessInput<'a, N> {
    WitnessInput { annotation, bit }
}

/// Names bits that a nested segment takes. `annotation` is evaluated only by
/// a backend that keeps names.
pub fn input<A, AR, T>(annotation: A, bits: T) -> NestedInput<A, T>
where
    A: Fn() -> AR,
    AR: CellAnnotation,
{
    NestedInput { annotation, bits }
}

/// Names bits that a segment returns, and gives each a slot of its own, in
/// consecutive slots, so that cells can be assigned from them. `annotation` is
/// evaluated only by a backend that keeps names.
///
/// Bits that only later segments read need no slots: [`output`] names those.
pub fn placed<A, AR, T>(annotation: A, bits: T) -> PlacedOutput<A, T>
where
    A: Fn() -> AR,
    AR: CellAnnotation,
    T: NestedBits,
{
    PlacedOutput { annotation, bits }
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

/// A cell as an input of a segment that is a word of `N` bits. See [`cell`].
pub struct CellInput<'a, F: Field, const N: usize> {
    pub(super) annotation: &'a dyn Fn() -> String,
    pub(super) cell: &'a AssignedCell<F, F>,
}

impl<F: Field, const N: usize> fmt::Debug for CellInput<'_, F, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellInput")
            .field("cell", &self.cell.cell())
            .field("width", &N)
            .finish()
    }
}

/// A word of `N` bits that no cell holds, as an input of a segment. See
/// [`witness`].
pub struct WitnessInput<'a, const N: usize> {
    pub(super) annotation: &'a dyn Fn() -> String,
    pub(super) bit: &'a dyn Fn(usize) -> Value<bool>,
}

impl<const N: usize> fmt::Debug for WitnessInput<'_, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WitnessInput").field("width", &N).finish()
    }
}

/// Bits that a nested segment takes, with the name that it has for them. See
/// [`Segment::nest`].
#[derive(Clone, Debug)]
pub struct NestedInput<A, T> {
    pub(super) annotation: A,
    pub(super) bits: T,
}

/// Bits that a segment returns with slots, with the name that it has for
/// them. See [`placed`].
#[derive(Clone, Debug)]
pub struct PlacedOutput<A, T> {
    pub(super) annotation: A,
    pub(super) bits: T,
}

/// Bits that a nested segment returns, with the name that it has for them.
/// See [`Segment::nest`].
#[derive(Clone, Debug)]
pub struct NestedOutput<A, T> {
    pub(super) annotation: A,
    pub(super) bits: T,
}

/// The inputs of a segment: a cell that [`cell`] names, a word that no cell
/// holds and that [`witness`] names, an
/// output of an earlier segment that [`input`] names, or an array, a vector,
/// or a tuple of them.
pub trait SegmentInputs<F: Field>: LowerInputs<F, <Self as SegmentInputs<F>>::Bits> {
    /// The bits without their names, as the body of the segment holds them.
    type Bits;
}

impl<F: PrimeField, const N: usize> SegmentInputs<F> for CellInput<'_, F, N> {
    type Bits = Word<N>;
}

impl<F: Field, const N: usize> SegmentInputs<F> for WitnessInput<'_, N> {
    type Bits = Word<N>;
}

impl<F: Field, A: Fn() -> AR, AR: CellAnnotation, T: OutputBits> SegmentInputs<F>
    for NestedInput<A, &T>
{
    type Bits = T::Shape;
}

impl<F: Field> SegmentInputs<F> for () {
    type Bits = ();
}

impl<F: Field, T: SegmentInputs<F>> SegmentInputs<F> for [T] {
    type Bits = Vec<T::Bits>;
}

impl<F: Field, T: SegmentInputs<F>> SegmentInputs<F> for Vec<T> {
    type Bits = Vec<T::Bits>;
}

impl<F: Field, T: SegmentInputs<F>, const N: usize> SegmentInputs<F> for [T; N] {
    type Bits = [T::Bits; N];
}

impl<F: Field, T: SegmentInputs<F> + ?Sized> SegmentInputs<F> for &T {
    type Bits = T::Bits;
}

/// The outputs of a segment: bits that [`output`] names, which have no slots,
/// bits that [`placed`] names, which have, or an array or a tuple of them.
pub trait SegmentOutputs: LowerOutputs<<Self as SegmentOutputs>::Handles> {
    /// The outputs outside the segment, without their names.
    type Handles;
}

impl<A, AR, T> SegmentOutputs for NestedOutput<A, T>
where
    A: Fn() -> AR + 'static,
    AR: CellAnnotation,
    T: NestedBits,
    T::Passed: BitShape,
{
    type Handles = PassedBits<T::Passed>;
}

impl<A, AR, T> SegmentOutputs for PlacedOutput<A, T>
where
    A: Fn() -> AR + 'static,
    AR: CellAnnotation,
    T: NestedBits,
    T::Passed: BitShape,
{
    type Handles = AssignedBits<T::Passed>;
}

impl SegmentOutputs for () {
    type Handles = ();
}

impl<T: SegmentOutputs, const N: usize> SegmentOutputs for [T; N] {
    type Handles = [T::Handles; N];
}

macro_rules! segment_tuple {
    ($($each:ident),+) => {
        impl<Field_: Field, $($each: SegmentInputs<Field_>),+> SegmentInputs<Field_> for ($($each,)+) {
            type Bits = ($($each::Bits,)+);
        }

        impl<$($each: SegmentOutputs),+> SegmentOutputs for ($($each,)+) {
            type Handles = ($($each::Handles,)+);
        }
    };
}

segment_tuple!(A, B);
segment_tuple!(A, B, C);
segment_tuple!(A, B, C, D);
segment_tuple!(A, B, C, D, E);
segment_tuple!(A, B, C, D, E, G);
segment_tuple!(A, B, C, D, E, G, H);
segment_tuple!(A, B, C, D, E, G, H, I);

/// The inputs of a nested segment.
pub trait NestedInputs: Named {}

/// The outputs of a nested segment.
pub trait NestedOutputs: Named {}

/// The inputs or the outputs of a nested segment: a [`NestedInput`] or a
/// [`NestedOutput`], or an array or a tuple of them.
pub trait Named {
    /// The bits without their names, as the scope that they pass to holds
    /// them.
    type Bits;

    /// Names each of the bits and passes it over `crossing`, in order.
    fn named(self, crossing: &mut Crossing<'_>) -> Result<Self::Bits, Error>;
}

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

/// An output of a segment that has slots, outside the segment: a handle to
/// those bits in the arrangement `S` that the segment returned them in, as an
/// assigned cell is a handle to a cell of a region.
///
/// [`Region::assign_advice_from_words`] assigns one that is words to cells.
/// [`input`] gives the output to a later segment, whose body reads those bits
/// themselves. A segment returns one with [`placed`].
///
/// [`Region::assign_advice_from_words`]: crate::circuit::Region::assign_advice_from_words
pub struct AssignedBits<S> {
    pub(super) bits: SegmentBits,
    pub(super) _shape: PhantomData<fn() -> S>,
}

impl<S> AssignedBits<S> {
    /// The bits of each word, in order.
    pub(crate) fn words(&self) -> impl Iterator<Item = SegmentBits> + '_
    where
        S: WordShape,
    {
        (0..self.bits.len()).step_by(S::BITS.max(1)).map(|start| {
            self.bits
                .get(start..start + S::BITS)
                .expect("the output is whole words")
        })
    }
}

impl<S> Clone for AssignedBits<S> {
    fn clone(&self) -> Self {
        Self {
            bits: self.bits.clone(),
            _shape: PhantomData,
        }
    }
}

impl<S> fmt::Debug for AssignedBits<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssignedBits")
            .field("segment", &self.bits.segment())
            .field("slots", &self.bits.slots())
            .finish()
    }
}

/// An output of a segment that has no slots, outside the segment: a handle to
/// those bits in the arrangement `S` that the segment returned them in.
///
/// [`input`] gives it to a later segment, whose body reads those bits
/// themselves, and nothing else takes it: no cell is assigned from it. A
/// segment returns one with [`output`], which costs nothing, as an output of a
/// nested segment costs nothing. A segment that is given one and returns it
/// with [`placed`] gives it slots.
pub struct PassedBits<S> {
    pub(super) bits: SegmentBits,
    pub(super) _shape: PhantomData<fn() -> S>,
}

impl<S> Clone for PassedBits<S> {
    fn clone(&self) -> Self {
        Self {
            bits: self.bits.clone(),
            _shape: PhantomData,
        }
    }
}

impl<S> fmt::Debug for PassedBits<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PassedBits")
            .field("segment", &self.bits.segment())
            .field("len", &self.bits.len())
            .finish()
    }
}

/// An output of an earlier segment, which a segment can be given as an input.
pub trait OutputBits: LowerBits {
    /// The arrangement that the earlier segment returned the bits in.
    type Shape: BitShape;
}

impl<S: BitShape> OutputBits for AssignedBits<S> {
    type Shape = S;
}

impl<S: BitShape> OutputBits for PassedBits<S> {
    type Shape = S;
}

/// An arrangement of bits that a segment takes or returns.
///
/// It is a bit, a sequence of bits, a word, words of one width, or a byte
/// string: what [`NestedBits::Passed`] is.
pub trait BitShape: Sized {
    /// Returns `wires` in this arrangement, or `None` if the arrangement does
    /// not hold that many.
    ///
    /// The wires are as [`NamedBits::bits`] gives them.
    fn from_wires(wires: &[BinaryWire]) -> Option<Self>;
}

/// An arrangement of words of [`WordShape::BITS`] bits.
///
/// [`Region::assign_advice_from_words`] assigns each word of one to a cell.
///
/// [`Region::assign_advice_from_words`]: crate::circuit::Region::assign_advice_from_words
pub trait WordShape: BitShape {
    /// The number of bits of a word.
    const BITS: usize;
}

impl BitShape for BinaryWire {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        match wires {
            [wire] => Some(wire.clone()),
            _ => None,
        }
    }
}

impl BitShape for Vec<BinaryWire> {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        Some(wires.to_vec())
    }
}

impl<const N: usize> BitShape for [BinaryWire; N] {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        wires.to_vec().try_into().ok()
    }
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

/// What passes a wire into or out of a nested segment.
pub type PassWire<'a> = dyn FnMut(&BinaryWire) -> Result<BinaryWire, Error> + 'a;

/// The way into or out of a nested segment, which names the bits that pass
/// and passes each to the scope beyond.
pub struct Crossing<'a> {
    pub(super) assignment: &'a mut dyn SegmentAssignment,
    /// Whether the bits pass into the nested segment, as its inputs.
    pub(super) inward: bool,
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

/// The items of `items`, or the first error among them.
pub(crate) fn try_array<T, const N: usize>(items: [Result<T, Error>; N]) -> Result<[T; N], Error> {
    let items = items.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(<[T; N]>::try_from(items).unwrap_or_else(|_| unreachable!("an array of N has N items")))
}
