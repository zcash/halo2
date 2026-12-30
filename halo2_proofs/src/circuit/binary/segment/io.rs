//! The inputs and the outputs of a nested segment, as a gadget names them.
//!
//! [`input`] and [`output`] name the inputs and the outputs of a nested
//! segment, and [`Segment::nest`] takes arrays and tuples of them, which are a
//! [`NestedInputs`] and a [`NestedOutputs`].

use std::fmt;

use super::backend::SegmentAssignment;
#[cfg(doc)]
use super::Segment;
use crate::{
    circuit::{binary::BinaryWire, CellAnnotation},
    plonk::Error,
};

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

/// Bits that a nested segment takes, with the name that it has for them. See
/// [`Segment::nest`].
#[derive(Clone, Debug)]
pub struct NestedInput<A, T> {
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
