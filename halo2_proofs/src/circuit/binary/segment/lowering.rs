//! The inputs and the outputs of a segment without their grouping and their
//! arrangement, as the layouters of this crate read them.
//!
//! A layouter reads what a gadget gave it through [`LowerInputs`] and
//! [`LowerOutputs`], which give each input as a [`SegmentInput`] and each
//! output as a [`SegmentOutput`], and which make the handles of the outputs
//! from the [`SegmentBits`] of each.

use std::{array, fmt, marker::PhantomData, ops::Range};

use ff::{Field, PrimeField};

use super::io::{
    try_array, AssignedBits, BitShape, CellInput, NestedBits, NestedInput, PlacedOutput,
    SegmentInputs, SegmentOutputs, WitnessInput,
};
use crate::{
    circuit::{
        binary::{BinaryWire, Word},
        AssignedCell, Cell, CellAnnotation, Value,
    },
    plonk::Error,
};

/// How a layouter of this crate reads the inputs of a segment, which a
/// [`SegmentInputs`] is, without their grouping.
///
/// No gadget names this trait: it is public only as a supertrait.
pub trait LowerInputs<F: Field, Bits> {
    /// Each input, in order.
    fn sources(&self) -> Vec<SegmentInput<'_, F>>;

    /// The bits of these inputs from `given`, which has the bits of each input
    /// of the segment in order.
    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<Bits, Error>;
}

/// The bits of the next input of a segment.
fn next_input<'a>(
    given: &mut dyn Iterator<Item = &'a SegmentBits>,
) -> Result<&'a SegmentBits, Error> {
    given
        .next()
        .ok_or(Error::BinaryCircuit("a segment was given too few inputs"))
}

impl<F: PrimeField, const N: usize> LowerInputs<F, Word<N>> for CellInput<'_, F, N> {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        vec![SegmentInput::from_cell_bits(self.annotation, self.cell, N)]
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<Word<N>, Error> {
        Word::from_wires(next_input(given)?.wires()).ok_or(Error::BinaryCircuit(
            "an input of a segment has another width than its cell is given as",
        ))
    }
}

impl<F: Field, const N: usize> LowerInputs<F, Word<N>> for WitnessInput<'_, N> {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        vec![SegmentInput::from_witness_bits(
            self.annotation,
            N,
            self.bit,
        )]
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<Word<N>, Error> {
        Word::from_wires(next_input(given)?.wires()).ok_or(Error::BinaryCircuit(
            "an input of a segment has another width than its word",
        ))
    }
}

impl<F: Field, A: Fn() -> AR, AR: CellAnnotation, S: BitShape> LowerInputs<F, S>
    for NestedInput<A, &AssignedBits<S>>
{
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        vec![SegmentInput::from_bits(
            || (self.annotation)().as_str().into(),
            &self.bits.bits,
        )]
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<S, Error> {
        S::from_wires(next_input(given)?.wires()).ok_or(Error::BinaryCircuit(
            "an input of a segment has another arrangement than its bits",
        ))
    }
}

impl<F: Field> LowerInputs<F, ()> for () {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        vec![]
    }

    fn bits(&self, _: &mut dyn Iterator<Item = &SegmentBits>) -> Result<(), Error> {
        Ok(())
    }
}

impl<F: Field, T: SegmentInputs<F>> LowerInputs<F, Vec<T::Bits>> for [T] {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        self.iter().flat_map(T::sources).collect()
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<Vec<T::Bits>, Error> {
        self.iter().map(|each| each.bits(given)).collect()
    }
}

impl<F: Field, T: SegmentInputs<F>> LowerInputs<F, Vec<T::Bits>> for Vec<T> {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        self.as_slice().sources()
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<Vec<T::Bits>, Error> {
        self.as_slice().bits(given)
    }
}

impl<F: Field, T: SegmentInputs<F>, const N: usize> LowerInputs<F, [T::Bits; N]> for [T; N] {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        self.as_slice().sources()
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<[T::Bits; N], Error> {
        try_array(self.each_ref().map(|each| each.bits(given)))
    }
}

impl<F: Field, T: SegmentInputs<F> + ?Sized> LowerInputs<F, T::Bits> for &T {
    fn sources(&self) -> Vec<SegmentInput<'_, F>> {
        T::sources(self)
    }

    fn bits(&self, given: &mut dyn Iterator<Item = &SegmentBits>) -> Result<T::Bits, Error> {
        T::bits(self, given)
    }
}

/// How a layouter of this crate reads the outputs of a segment, which a
/// [`SegmentOutputs`] is, without their grouping.
///
/// No gadget names this trait: it is public only as a supertrait.
pub trait LowerOutputs<Handles>: Sized {
    /// Each output, in order.
    fn flat(self) -> Vec<SegmentOutput>;

    /// These outputs from `returned`, which has the bits of each output of
    /// the segment in order.
    fn handles(returned: &mut dyn Iterator<Item = SegmentBits>) -> Result<Handles, Error>;
}

/// The bits of the next output of a segment.
fn next_output(returned: &mut dyn Iterator<Item = SegmentBits>) -> Result<SegmentBits, Error> {
    returned
        .next()
        .ok_or(Error::BinaryCircuit("a segment returned too few outputs"))
}

impl<A, AR, T> LowerOutputs<AssignedBits<T::Passed>> for PlacedOutput<A, T>
where
    A: Fn() -> AR + 'static,
    AR: CellAnnotation,
    T: NestedBits,
    T::Passed: BitShape,
{
    fn flat(self) -> Vec<SegmentOutput> {
        let annotation = self.annotation;
        vec![SegmentOutput::new(
            move || annotation().as_str().into(),
            &self.bits.bits(),
        )]
    }

    fn handles(
        returned: &mut dyn Iterator<Item = SegmentBits>,
    ) -> Result<AssignedBits<T::Passed>, Error> {
        Ok(AssignedBits {
            bits: next_output(returned)?,
            _shape: PhantomData,
        })
    }
}

impl LowerOutputs<()> for () {
    fn flat(self) -> Vec<SegmentOutput> {
        vec![]
    }

    fn handles(_: &mut dyn Iterator<Item = SegmentBits>) -> Result<(), Error> {
        Ok(())
    }
}

impl<T: SegmentOutputs, const N: usize> LowerOutputs<[T::Handles; N]> for [T; N] {
    fn flat(self) -> Vec<SegmentOutput> {
        self.into_iter().flat_map(T::flat).collect()
    }

    fn handles(returned: &mut dyn Iterator<Item = SegmentBits>) -> Result<[T::Handles; N], Error> {
        try_array(array::from_fn(|_| T::handles(returned)))
    }
}

macro_rules! lower_tuple {
    ($($each:ident),+) => {
        impl<Field_: Field, $($each: SegmentInputs<Field_>),+> LowerInputs<Field_, ($($each::Bits,)+)>
            for ($($each,)+)
        {
            #[expect(non_snake_case, reason = "the fields take the names of their types")]
            fn sources(&self) -> Vec<SegmentInput<'_, Field_>> {
                let ($($each,)+) = self;
                let mut sources = vec![];
                $(sources.extend($each.sources());)+
                sources
            }

            #[expect(non_snake_case, reason = "the fields take the names of their types")]
            fn bits(
                &self,
                given: &mut dyn Iterator<Item = &SegmentBits>,
            ) -> Result<($($each::Bits,)+), Error> {
                let ($($each,)+) = self;
                Ok(($($each.bits(given)?,)+))
            }
        }

        impl<$($each: SegmentOutputs),+> LowerOutputs<($($each::Handles,)+)> for ($($each,)+) {
            #[expect(non_snake_case, reason = "the fields take the names of their types")]
            fn flat(self) -> Vec<SegmentOutput> {
                let ($($each,)+) = self;
                let mut outputs = vec![];
                $(outputs.extend($each.flat());)+
                outputs
            }

            fn handles(
                returned: &mut dyn Iterator<Item = SegmentBits>,
            ) -> Result<($($each::Handles,)+), Error> {
                Ok(($($each::handles(returned)?,)+))
            }
        }
    };
}

lower_tuple!(A, B);
lower_tuple!(A, B, C);
lower_tuple!(A, B, C, D);
lower_tuple!(A, B, C, D, E);
lower_tuple!(A, B, C, D, E, G);
lower_tuple!(A, B, C, D, E, G, H);
lower_tuple!(A, B, C, D, E, G, H, I);

/// An input of a segment without its arrangement: a cell, bits that no cell
/// holds, or bits of an earlier segment.
///
/// No gadget names this type: it is public only for [`LowerInputs`].
pub struct SegmentInput<'a, F: Field> {
    annotation: Box<dyn Fn() -> String + 'a>,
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
    Bits(&'a SegmentBits),
}

impl<'a, F: Field> SegmentInput<'a, F> {
    /// The integer that `cell` holds, as `width` bits with the least
    /// significant first, which the cell is constrained to equal.
    pub(crate) fn from_cell_bits(
        annotation: &'a dyn Fn() -> String,
        cell: &'a AssignedCell<F, F>,
        width: usize,
    ) -> Self
    where
        F: PrimeField,
    {
        Self {
            annotation: Box::new(annotation),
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
                max_width: F::CAPACITY as usize,
            },
        }
    }

    /// `width` bits that no cell holds. `bit` gives the value of the bit at an
    /// index below `width`, and a backend calls it only when it computes a
    /// witness.
    pub(crate) fn from_witness_bits(
        annotation: &'a dyn Fn() -> String,
        width: usize,
        bit: &'a dyn Fn(usize) -> Value<bool>,
    ) -> Self {
        Self {
            annotation: Box::new(annotation),
            width,
            source: InputSource::Witness(bit),
        }
    }

    /// The bits `bits` of an earlier segment: the segment that takes this
    /// input reads those bits themselves. It allocates
    /// no bit and builds no gate.
    ///
    /// A backend rejects bits of a segment that is not earlier, and bits of
    /// another binary circuit.
    pub(crate) fn from_bits(annotation: impl Fn() -> String + 'a, bits: &'a SegmentBits) -> Self {
        Self {
            annotation: Box::new(annotation),
            width: bits.len(),
            source: InputSource::Bits(bits),
        }
    }

    /// The name of this input.
    pub(crate) fn annotation(&self) -> String {
        (self.annotation)()
    }

    /// The number of bits of this input.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// The cell that holds the bits of this input, if one does.
    pub(crate) fn cell(&self) -> Option<Cell> {
        match &self.source {
            InputSource::Cell { cell, .. } => Some(cell.cell()),
            InputSource::Witness(_) | InputSource::Bits(_) => None,
        }
    }

    /// The bits of an earlier segment that this input is, if it is of one.
    pub(crate) fn passed(&self) -> Option<&SegmentBits> {
        match self.source {
            InputSource::Bits(bits) => Some(bits),
            InputSource::Cell { .. } | InputSource::Witness(_) => None,
        }
    }

    /// The values of the bits of this input, least significant first, if all
    /// are known. A backend calls this only when it computes a witness, and
    /// not for bits of an earlier segment, whose values the input does not
    /// supply.
    pub(crate) fn bits(&self) -> Value<Vec<bool>> {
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
            InputSource::Bits(_) => Value::unknown(),
        }
    }

    pub(super) fn validate(&self) -> Result<(), &'static str> {
        let max_width = match self.source {
            InputSource::Cell { max_width, .. } => max_width,
            InputSource::Witness(_) | InputSource::Bits(_) => usize::MAX,
        };
        if (1..=max_width).contains(&self.width) {
            Ok(())
        } else {
            Err("segment input width is zero or exceeds the capacity of the field")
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

/// An output of a segment without its arrangement: bits that the call gives
/// consecutive slots to.
///
/// No gadget names this type: it is public only for [`LowerOutputs`].
pub struct SegmentOutput {
    annotation: Box<dyn Fn() -> String>,
    bits: Vec<BinaryWire>,
}

impl SegmentOutput {
    /// Names `bits` as an output, which is given consecutive slots: a cell can
    /// be assigned from it, and a later segment can be given it.
    pub(crate) fn new(annotation: impl Fn() -> String + 'static, bits: &[BinaryWire]) -> Self {
        Self {
            annotation: Box::new(annotation),
            bits: bits.to_vec(),
        }
    }

    /// The name of the output.
    pub(crate) fn annotation(&self) -> String {
        (self.annotation)()
    }

    /// The bits of the output, which need not have slots.
    pub(crate) fn bits(&self) -> &[BinaryWire] {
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

/// A run of bits of a segment, in consecutive slots: an input or an output of
/// it, or a word of an output.
///
/// A region is given the word that it assigns a cell from as one. A gadget
/// holds an output as an [`AssignedBits`].
#[derive(Clone, Debug)]
pub struct SegmentBits {
    pub(super) wires: Vec<BinaryWire>,
    pub(super) segment: usize,
    pub(super) start: usize,
}

impl SegmentBits {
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

    /// The index of the segment that built these bits, as the backend numbered
    /// it when it opened the segment. Bits of an earlier segment that a
    /// segment is given as an input are of the segment that built them.
    pub(crate) fn segment(&self) -> usize {
        self.segment
    }

    /// The slots that these bits occupy in the binary circuit of the builder
    /// that allocated them.
    pub(crate) fn slots(&self) -> Range<usize> {
        self.start..self.start + self.wires.len()
    }

    /// The bits of these at `range`, or `None` if there are fewer.
    pub(crate) fn get(&self, range: Range<usize>) -> Option<Self> {
        Some(Self {
            wires: self.wires.get(range.clone())?.to_vec(),
            segment: self.segment,
            start: self.start + range.start,
        })
    }
}

impl SegmentBits {
    /// The number of bits.
    pub(crate) fn len(&self) -> usize {
        self.wires.len()
    }

    /// The bits as wires. Those of an input are wires of the segment that
    /// takes it. Those of an output are wires of the segment that returned it,
    /// which is closed, so no operation of a later segment accepts them.
    pub(crate) fn wires(&self) -> &[BinaryWire] {
        &self.wires
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::witness;
    use crate::circuit::binary::BinaryCircuitBuilder;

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
}
