//! The interface through which a backend receives the body of a segment.

use ff::Field;

use super::lowering::{SegmentBits, SegmentInput, SegmentOutput};
#[cfg(doc)]
use super::Segment;
use crate::{
    circuit::binary::{BinaryCircuitBuilder, BinaryWire, WordAdditions},
    plonk::Error,
};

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
    ) -> Result<SegmentBits, Error> {
        input.validate().map_err(Error::BinaryCircuit)?;
        let start = self.bit_count();
        let wires = (0..input.width())
            .map(|_| self.input())
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::BinaryCircuit)?;
        self.annotate_wires(|| input.annotation(), &wires);
        Ok(SegmentBits {
            wires,
            segment: self.segment,
            start,
        })
    }

    /// Gives each bit of an output of a segment a slot of its own, in
    /// consecutive slots, and names them as the output does.
    pub fn output_bits(&mut self, output: &SegmentOutput) -> Result<SegmentBits, Error> {
        let start = self.bit_count();
        let wires = output
            .bits()
            .iter()
            .map(|bit| self.assign(bit.clone(), None))
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::BinaryCircuit)?;
        self.annotate_wires(|| output.annotation(), &wires);
        Ok(SegmentBits {
            wires,
            segment: self.segment,
            start,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::binary::segment::{
        testing::{witness, word},
        Segment,
    };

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
}
