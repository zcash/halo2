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
//! A segment reads no bit of another segment but its inputs. The wires of a
//! segment are usable only until the next segment opens, and an operation that
//! is given one afterwards returns an error. Outside the segment that built
//! it, an output is a handle to those bits, as an assigned cell is a handle to
//! a cell of a region. The handle has the arrangement of the bits that the
//! segment returned, and gives no bit of them: only the body of a segment
//! builds on bits, and nothing outside a segment reorders the bits of an
//! output or takes some of them. [`input`] names a handle as an input of a
//! later segment, which copies no bit and builds no gate. An output that
//! [`placed`] names is an [`AssignedBits`], which has slots, and which
//! [`Region::assign_advice_from_words`] assigns to cells if it is words. An
//! output that [`output`] names is a [`PassedBits`], which has none: it is
//! for bits that only later segments read.
//!
//! An input and an output of a segment are named in the call, as those of a
//! nested segment are. Inside a segment, the function that builds an operation
//! nests it with [`Segment::nest`], which names the operation, its inputs, and
//! its outputs.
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
//! [`BinaryCircuitBuilder`]: super::BinaryCircuitBuilder
//! [`BitOrder`]: super::BitOrder
//! [`BitString`]: super::BitString
//! [`ByteString`]: super::ByteString
//!
//! [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment
//! [`Region::assign_advice_from_words`]: crate::circuit::Region::assign_advice_from_words

use std::fmt;

use super::{BinaryWire, Word};
use crate::{
    circuit::{CellAnnotation, NamespaceAnnotation},
    plonk::Error,
};

mod backend;
mod io;
mod lowering;
#[cfg(test)]
mod testing;

pub use backend::SegmentAssignment;
pub(crate) use io::try_array;
pub use io::{
    cell, input, output, placed, witness, AssignedBits, BitShape, CellInput, Crossing, Named,
    NamedBits, NestedBits, NestedInput, NestedInputs, NestedOutput, NestedOutputs, OutputBits,
    PassWire, PassedBits, PlacedOutput, SegmentInputs, SegmentOutputs, WitnessInput, WordShape,
};
pub use lowering::{SegmentBits, SegmentInput, SegmentOutput};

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

#[cfg(test)]
mod tests {
    use std::marker::PhantomData;

    use pasta_curves::{EqAffine, Fp};

    use super::{
        testing::{witness, word, Word32},
        *,
    };
    use crate::{
        circuit::{
            binary::{
                annotations::{names, Event},
                BinaryCircuitBuilder, BitOrder,
            },
            Layouter, SimpleFloorPlanner,
        },
        plonk::{keygen_vk, Advice, Circuit, Column, ConstraintSystem},
        poly::commitment::Params,
    };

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
            let outputs = body(
                Segment::new(&mut builder),
                &word(a.wires()),
                &word(b.wires()),
            )
            .unwrap();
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
                    run.wires()
                        .iter()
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
    fn a_nested_segment_reads_its_inputs_and_what_it_builds() {
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(0, WordAdditions::default());
        let bits = witness(&mut builder, "bits", 3);
        let [a, b, c] = [0, 1, 2].map(|bit| bits.wires()[bit].clone());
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
        let outputs = body(
            Segment::new(&mut builder),
            &word(a.wires()),
            &word(b.wires()),
        )
        .unwrap();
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
        let bits = witness(&mut builder, "bits", 6).wires().to_vec();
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
        let [a, b] = ["a", "b"].map(|name| word(witness(&mut builder, name, 32).wires()));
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
                let bits = AssignedBits::<Word<8>> {
                    bits,
                    _shape: PhantomData,
                };
                layouter.assign_region(
                    || "bits to a cell",
                    |mut region| {
                        region
                            .assign_advice_from_words(|| "byte", config.advice, 0, &bits)
                            .map(|_| ())
                    },
                )
            } else {
                layouter.namespace(|| "gadget").assign_segment(
                    || "segment",
                    WordAdditions::default(),
                    (),
                    |_, ()| Ok(()),
                )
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
