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
//! An input and an output of a segment are named in the call. Inside a
//! segment, the function that builds an operation nests it with
//! [`Segment::nest`], which names the operation, its inputs, and its outputs,
//! and a caller groups what it builds under a namespace, as the namespaces of
//! a layouter group regions. A backend that keeps no names evaluates none.
//!
//! A backend receives the gates and the names through [`SegmentAssignment`],
//! which [`BinaryCircuitBuilder`] implements.
//!
//! [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment

use std::{
    array, fmt,
    ops::{Deref, Range},
};

use ff::{Field, PrimeField};

use super::{BinaryCircuitBuilder, BinaryWire};
use crate::{
    circuit::{AssignedCell, Cell, CellAnnotation, NamespaceAnnotation, Value},
    plonk::Error,
};

/// A run of bits that occupy consecutive allocated slots, least significant
/// first: an input or an output of a segment.
///
/// Only a run crosses between a binary circuit and a cell, because a binding
/// names a run of slots.
#[derive(Clone, Debug)]
pub struct AssignedBits {
    wires: Vec<BinaryWire>,
    segment: usize,
    start: usize,
}

impl AssignedBits {
    /// The run of `width` bits at `start` in segment `segment` of a binary
    /// circuit that a backend has kept, for a backend that does not build the
    /// circuit again. The bits are placeholders that no operation accepts.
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

    /// The wrapping sum of two or three words of `width` bits. See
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
    pub fn open_segment(&mut self, index: usize, word_additions: WordAdditions) {
        self.segment = index;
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
}

/// Bits that a part of a segment names: a bit, a sequence of bits, or an array
/// of words of one width.
pub trait NamedBits {
    /// The bits, in order.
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

impl<const N: usize> NamedBits for [[BinaryWire; N]] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.as_flattened().to_vec()
    }

    fn word_width(&self) -> Option<usize> {
        Some(N)
    }
}

impl<const N: usize, const M: usize> NamedBits for [[BinaryWire; N]; M] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.as_flattened().to_vec()
    }

    fn word_width(&self) -> Option<usize> {
        Some(N)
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

/// The inputs or the outputs of a nested segment: a [`NestedInput`] or a
/// [`NestedOutput`], or an array or a tuple of them.
pub trait Named {
    /// The bits without their names.
    type Bits;

    /// Passes each name and its bits to `name`, in order, and returns the
    /// bits.
    fn named(self, name: &mut dyn FnMut(&dyn Fn() -> String, &dyn NamedBits)) -> Self::Bits;
}

/// The inputs of a nested segment.
pub trait NestedInputs: Named {}

/// The outputs of a nested segment.
pub trait NestedOutputs: Named {}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NamedBits> Named for NestedInput<A, T> {
    type Bits = T;

    fn named(self, name: &mut dyn FnMut(&dyn Fn() -> String, &dyn NamedBits)) -> T {
        name(&|| (self.annotation)().as_str().into(), &self.bits);
        self.bits
    }
}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NamedBits> NestedInputs for NestedInput<A, T> {}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NamedBits> Named for NestedOutput<A, T> {
    type Bits = T;

    fn named(self, name: &mut dyn FnMut(&dyn Fn() -> String, &dyn NamedBits)) -> T {
        name(&|| (self.annotation)().as_str().into(), &self.bits);
        self.bits
    }
}

impl<A: Fn() -> AR, AR: CellAnnotation, T: NamedBits> NestedOutputs for NestedOutput<A, T> {}

impl<T: Named, const N: usize> Named for [T; N] {
    type Bits = [T::Bits; N];

    fn named(self, name: &mut dyn FnMut(&dyn Fn() -> String, &dyn NamedBits)) -> Self::Bits {
        self.map(|each| each.named(name))
    }
}

impl<T: NestedInputs, const N: usize> NestedInputs for [T; N] {}

impl<T: NestedOutputs, const N: usize> NestedOutputs for [T; N] {}

macro_rules! named_tuple {
    ($($each:ident),+) => {
        impl<$($each: Named),+> Named for ($($each,)+) {
            type Bits = ($($each::Bits,)+);

            #[expect(non_snake_case, reason = "the fields take the names of their types")]
            fn named(
                self,
                name: &mut dyn FnMut(&dyn Fn() -> String, &dyn NamedBits),
            ) -> Self::Bits {
                let ($($each,)+) = self;
                ($($each.named(name),)+)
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
        }
    }

    /// Enters a namespace: whatever is built through the returned segment is
    /// grouped under `name`, until the returned segment is dropped.
    ///
    /// A caller enters one to tell apart what it builds. The function that
    /// builds an operation names it with [`Self::nest`]. A namespace only
    /// names: it allocates nothing and changes no gate.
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
        }
    }

    /// Builds a nested segment: a computation from `inputs` to the outputs
    /// that `body` returns, grouped under `name`. `body` receives the bits of
    /// the inputs, in the order and the grouping of `inputs`.
    ///
    /// The function that builds an operation calls this, so that every use of
    /// the operation has the same name, the same inputs, and the same
    /// outputs. A caller that tells its uses of the operation apart enters a
    /// [`Self::namespace`] around the call.
    ///
    /// Nesting only names: it allocates nothing and changes no gate, and a
    /// backend that keeps no names evaluates none.
    pub fn nest<I: NestedInputs, O: NestedOutputs>(
        &mut self,
        name: &'static str,
        inputs: I,
        body: impl FnOnce(&mut Segment<'_>, I::Bits) -> Result<O, Error>,
    ) -> Result<O::Bits, Error> {
        let mut nested = self.namespace(|| name);
        let inputs = inputs.named(&mut |name, bits| nested.annotate_named(name, bits, true));
        let outputs = body(&mut nested, inputs)?;
        Ok(outputs.named(&mut |name, bits| nested.annotate_named(name, bits, false)))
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

    /// The wrapping sum of two or three words of `N` bits, where `N` is 32 or
    /// 64. A bit of an operand may be a constant or any affine form.
    ///
    /// The backend decides how the sum is built.
    pub fn add_words<const N: usize>(
        &mut self,
        operands: &[&[BinaryWire; N]],
    ) -> Result<[BinaryWire; N], Error> {
        let words: Vec<Vec<BinaryWire>> = operands
            .iter()
            .map(|word| word.iter().map(|bit| bit.clone()).collect())
            .collect();
        let words: Vec<&[BinaryWire]> = words.iter().map(Vec::as_slice).collect();
        let mut sum = self.assignment.add_words(N, &words)?.into_iter();
        if sum.len() != N {
            return Err(Error::BinaryCircuit("word addition has the wrong width"));
        }
        Ok(array::from_fn(|_| sum.next().expect("the sum has N bits")))
    }
}

#[cfg(test)]
mod tests {
    use pasta_curves::{EqAffine, Fp};

    use super::*;
    use crate::{
        circuit::{
            binary::annotations::{names, Event},
            Layouter, SimpleFloorPlanner,
        },
        plonk::{keygen_vk, Advice, Circuit, Column, ConstraintSystem},
        poly::commitment::Params,
    };

    type Word = [BinaryWire; 32];

    fn word(bits: &[BinaryWire]) -> Word {
        array::from_fn(|i| bits[i].clone())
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
    fn body(mut segment: Segment<'_>, a: &Word, b: &Word) -> Result<Vec<SegmentOutput>, Error> {
        let sum = segment.add_words(&[a, b])?;
        let mixed = segment.nest(
            "mix",
            (input(|| "a", a), input(|| "b", b), input(|| "sum", &sum)),
            |mix, (a, b, sum)| {
                let mut mixed = Vec::new();
                for i in 0..32 {
                    let rotated = sum[i].clone().xor(&a[(i + 7) % 32])?;
                    mixed.push(mix.and(&rotated, &b[i].clone().not())?);
                }
                Ok(output(|| "mixed", mixed))
            },
        )?;
        let zero: Word = array::from_fn(|_| BinaryWire::constant(false));
        let unchanged = segment.add_words(&[a, &zero])?;
        Ok(vec![
            SegmentOutput::new(|| "mixed".into(), &mixed),
            SegmentOutput::new(|| "unchanged".into(), &unchanged),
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
        let words = bits.as_chunks::<2>().0;
        segment.annotate(|| "words", words);
        segment.annotate(|| "bits of the words", &bits[..]);
        segment.annotate(|| "bit", &bits[0]);
        let none: &[[BinaryWire; 2]] = &[];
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
        a: &Word,
        b: &Word,
        mask: &Word,
    ) -> Result<(Word, Word), Error> {
        segment.nest(
            "masked sum",
            (input(|| "a", a), input(|| "b", b), input(|| "mask", mask)),
            |nested, (a, b, mask)| {
                let sum = nested.add_words(&[a, b])?;
                let mut masked = sum.clone();
                for (bit, mask) in masked.iter_mut().zip(mask) {
                    *bit = nested.and(bit, mask)?;
                }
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
