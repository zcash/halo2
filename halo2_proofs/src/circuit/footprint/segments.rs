//! Collects the segments of a binary circuit, as the regions of a circuit are
//! collected.
//!
//! A backend that supports binary circuits builds the segments of a circuit as
//! one binary circuit, in synthesis order, and so does a pass here: the slots
//! of a segment are slots of that circuit. A pass keeps the circuit, and for
//! each segment the slots of its inputs and its outputs, the cells that hold
//! bits of it, and how much of the circuit it built. A pass that keeps the
//! annotated record of a layout also keeps the names that the construction of
//! the circuit gives, each segment in a namespace of its name.
//!
//! A prover does not build the binary circuit again. It has the circuit that
//! key generation built, and evaluates the part of each segment when it has
//! the bits of the segment's inputs, which gives the value of every cell that
//! the circuit assigns from bits of the segment. A pass as proving does the
//! same with the circuit that the pass as key generation kept. It also runs
//! the body of each segment, because the segment that it builds must be the
//! one that the key fixes, as the footprint of a region must be.

use std::ops::Range;

use ff::Field;

use crate::{
    circuit::{
        binary::{
            BinaryCircuit, BinaryCircuitBuilder, Evaluation, Segment, SegmentBits, SegmentInput,
            SegmentOutput, Size, WordAdditions,
        },
        Cell, Value,
    },
    plonk::{Any, Column, Error},
};

/// An input of a segment.
#[derive(Clone, Debug)]
pub(crate) struct InputFootprint {
    pub(crate) name: String,
    /// The cell that holds the input, if one does.
    pub(crate) cell: Option<Cell>,
    /// The index of the earlier segment that the bits of the input are bits
    /// of, if they are.
    pub(crate) passed: Option<usize>,
    /// The slots of the input. An input that is bits of an earlier segment has
    /// the slots of those bits, and none if they have none.
    pub(crate) slots: Range<usize>,
    /// The number of bits of the input.
    pub(crate) width: usize,
}

/// An input of a segment that a cell holds, with the bits that a pass as
/// proving gave the segment for it.
#[derive(Debug)]
pub(crate) struct CellInput<'a> {
    /// The index of the segment among `assign_segment` calls, and its name.
    pub(crate) segment: (usize, &'a str),
    /// The name of the input.
    pub(crate) name: &'a str,
    /// The index of the region of the cell, its column, and its offset.
    pub(crate) cell: (usize, Column<Any>, usize),
    /// The bits, least significant first.
    pub(crate) bits: &'a [bool],
}

/// What a key fixes of one `assign_segment` call.
#[derive(Clone, Debug)]
pub(crate) struct SegmentFootprint {
    pub(crate) name: String,
    pub(crate) inputs: Vec<InputFootprint>,
    /// The slots of each output that has slots.
    pub(crate) outputs: Vec<Range<usize>>,
    /// For each output, in order, its width and whether it has slots: an
    /// output that only later segments read has none.
    pub(crate) returned: Vec<(usize, bool)>,
    /// Each cell that a region assigned from bits of the segment, with the
    /// slots of the bits, in synthesis order.
    pub(crate) cells: Vec<(Cell, Range<usize>)>,
    /// How much of the binary circuit had been built when the segment was
    /// opened.
    pub(crate) start: Size,
    /// How much of the binary circuit had been built when the segment was
    /// left.
    pub(crate) end: Size,
    /// The number of names that the construction of the binary circuit had
    /// given when the segment was left.
    pub(crate) names: usize,
}

impl SegmentFootprint {
    /// The inputs that the segment is given bits for: those that are not bits
    /// of an earlier segment.
    fn given_inputs(&self) -> impl Iterator<Item = &InputFootprint> {
        self.inputs.iter().filter(|input| input.passed.is_none())
    }

    /// The slots of each input that the segment is given bits for, and then of
    /// each output.
    fn runs(&self) -> impl Iterator<Item = &Range<usize>> {
        self.given_inputs()
            .map(|input| &input.slots)
            .chain(&self.outputs)
    }

    /// Whether `other` is this segment wherever the binary circuit has the
    /// two: in the name, in the cells and the widths of the inputs, in the
    /// bits of earlier segments that are inputs, in the widths of the outputs
    /// and whether each has slots, in the numbers of slots, gates, products,
    /// derived forms, and word additions that the body built, and in the
    /// cells that are assigned from its bits and the bits of each.
    fn has_shape_of(&self, other: &Self) -> bool {
        let inputs = |segment: &Self| {
            segment
                .inputs
                .iter()
                .map(|input| {
                    // Which bits of the earlier segment the input is shows
                    // in the gates that read it, which are compared too.
                    (input.cell.map(coordinates), input.passed, input.width)
                })
                .collect::<Vec<_>>()
        };
        let outputs = |segment: &Self| segment.returned.clone();
        let built = |segment: &Self| {
            let (start, end) = (segment.start, segment.end);
            [
                end.slots - start.slots,
                end.gates - start.gates,
                end.products - start.products,
                end.derived - start.derived,
                end.additions - start.additions,
            ]
        };
        let cells = |segment: &Self| {
            segment
                .cells
                .iter()
                .map(|(cell, slots)| {
                    let start = slots.start - segment.start.slots;
                    (coordinates(*cell), start..start + slots.len())
                })
                .collect::<Vec<_>>()
        };
        self.name == other.name
            && inputs(self) == inputs(other)
            && outputs(self) == outputs(other)
            && built(self) == built(other)
            && cells(self) == cells(other)
    }
}

/// The index of the region of a cell, its column, and its offset.
fn coordinates(cell: Cell) -> (usize, Column<Any>, usize) {
    (*cell.region_index, cell.column, cell.row_offset)
}

/// Why a pass has no values for the outputs of a segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unevaluated {
    /// The pass does not have the bits of the inputs of the segment, or of an
    /// earlier one, or computes no witness.
    #[default]
    Unknown,
    /// The segment, or an earlier one, is not the segment that the key has in
    /// its place.
    NotOfKey,
}

/// The values that a pass has for a segment.
#[derive(Debug)]
struct RunValues {
    /// The bits of each input that the segment is given bits for, if the pass
    /// was given all of them.
    inputs: Option<Vec<Vec<bool>>>,
    /// The bits of each output, if the segment was evaluated.
    outputs: Result<Vec<Vec<bool>>, Unevaluated>,
}

impl Default for RunValues {
    fn default() -> Self {
        RunValues {
            inputs: None,
            outputs: Err(Unevaluated::default()),
        }
    }
}

/// The integer that the bits `bits` of segment `bits.segment()` hold, if the
/// segment was evaluated.
fn value<F: Field>(
    segments: &[SegmentFootprint],
    values: &[RunValues],
    bits: &SegmentBits,
) -> Result<Value<F>, Error> {
    let (segment, values) = segments
        .get(bits.segment())
        .zip(values.get(bits.segment()))
        .ok_or(Error::BinaryCircuit("bits of a segment that is not open"))?;
    let slots = bits.slots().ok_or(Error::BinaryCircuit(
        "bits without slots are assigned to no cell",
    ))?;
    let (run, start) = segment
        .runs()
        .enumerate()
        .find(|(_, run)| run.start <= slots.start && slots.end <= run.end)
        .map(|(index, run)| (index, slots.start - run.start))
        .ok_or(Error::BinaryCircuit("bits outside their segment"))?;
    let values = match run.checked_sub(segment.given_inputs().count()) {
        None => values.inputs.as_ref().map(|inputs| &inputs[run]),
        Some(output) => values.outputs.as_ref().ok().map(|outputs| &outputs[output]),
    };
    Ok(match values {
        Some(values) => Value::known(integer(&values[start..start + slots.len()])),
        None => Value::unknown(),
    })
}

/// The segments that one synthesis requested, in order, as the one binary
/// circuit that they build.
#[derive(Debug, Default)]
pub(crate) struct SegmentRequests {
    circuit: BinaryCircuit,
    segments: Vec<SegmentFootprint>,
    values: Vec<RunValues>,
}

impl SegmentRequests {
    /// The binary circuit that the segments build, with the names that its
    /// construction gave if the pass kept the annotated record of the layout.
    pub(crate) fn circuit(&self) -> &BinaryCircuit {
        &self.circuit
    }

    /// Returns the footprint of each segment, in synthesis order.
    pub(crate) fn footprints(&self) -> &[SegmentFootprint] {
        &self.segments
    }

    /// Each segment that is one thing in this synthesis and another in `other`,
    /// or that only one of the two has: its index, and its footprint in each.
    ///
    /// A segment is the same in both if it has the same shape and its body
    /// built the same gates, derived forms, and word additions. What the two
    /// bodies built is compared only if the segments start at the same place
    /// in the two circuits, which they do unless an earlier segment differs.
    pub(crate) fn mismatches<'a>(
        &'a self,
        other: &'a Self,
    ) -> impl Iterator<
        Item = (
            usize,
            Option<&'a SegmentFootprint>,
            Option<&'a SegmentFootprint>,
        ),
    > + 'a {
        (0..self.segments.len().max(other.segments.len())).filter_map(move |index| {
            let (a, b) = (self.segments.get(index), other.segments.get(index));
            let same = match (a, b) {
                (Some(a), Some(b)) => {
                    a.has_shape_of(b)
                        && (a.start != b.start
                            || self.circuit.has_part_of(&other.circuit, a.start, a.end))
                }
                _ => false,
            };
            (!same).then_some((index, a, b))
        })
    }

    /// Each input that a cell holds and that the pass was given the bits of, in
    /// synthesis order.
    pub(crate) fn cell_inputs(&self) -> impl Iterator<Item = CellInput<'_>> {
        self.segments
            .iter()
            .zip(&self.values)
            .enumerate()
            .flat_map(|(index, (segment, values))| {
                let given = values.inputs.iter().flatten();
                segment
                    .given_inputs()
                    .zip(given)
                    .filter_map(move |(input, bits)| {
                        Some(CellInput {
                            segment: (index, &segment.name),
                            name: &input.name,
                            cell: coordinates(input.cell?),
                            bits,
                        })
                    })
            })
    }

    /// The integer whose little-endian bits are `bits`, if the pass has the
    /// values of the bits.
    pub(crate) fn value<F: Field>(&self, bits: &SegmentBits) -> Result<Value<F>, Error> {
        value(&self.segments, &self.values, bits)
    }

    /// Whether the pass has no values for the outputs of the segment at `index`
    /// because the segment, or an earlier one, is not the segment that the key
    /// has in its place. [`Self::mismatches`] has such a segment.
    pub(crate) fn is_not_of_key(&self, index: usize) -> bool {
        self.values
            .get(index)
            .is_some_and(|values| values.outputs == Err(Unevaluated::NotOfKey))
    }
}

/// The evaluation of the binary circuit that a pass as key generation built,
/// by a pass as proving.
#[derive(Debug)]
pub(crate) struct KeyEvaluation<'a> {
    key: &'a SegmentRequests,
    /// The evaluation, while every segment so far has been given the inputs
    /// that the key fixes, and then why it ended.
    evaluation: Result<Evaluation<'a>, Unevaluated>,
}

impl<'a> KeyEvaluation<'a> {
    pub(crate) fn new(key: &'a SegmentRequests) -> Self {
        KeyEvaluation {
            key,
            evaluation: Ok(Evaluation::new(&key.circuit)),
        }
    }
}

impl KeyEvaluation<'_> {
    /// Evaluates the segment at `index` of the key, which a pass has `segment`
    /// in the place of, from the bits `given` for its inputs, and returns the
    /// values of its outputs. `given` has the bits of each input that is not
    /// bits of an earlier segment, which the evaluation already has.
    ///
    /// A prover that is not given the inputs that the key fixes, in number and
    /// in width, has no witness. So the evaluation ends at a segment whose
    /// inputs are not those of the key or are not known, and no later segment
    /// is evaluated. The values of a segment whose outputs are not those of the
    /// key are not kept.
    fn evaluate(
        &mut self,
        index: usize,
        segment: &SegmentFootprint,
        given: Option<&[Vec<bool>]>,
    ) -> Result<Vec<Vec<bool>>, Unevaluated> {
        let ended = self.inputs_of_key(index, given).err();
        if let Some(ended) = ended {
            self.evaluation = Err(ended);
        }
        let evaluation = self.evaluation.as_mut().map_err(|ended| *ended)?;
        let fixed = &self.key.segments[index];
        for (input, bits) in fixed.given_inputs().zip(given.into_iter().flatten()) {
            evaluation.set_inputs(input.slots.start, bits);
        }
        evaluation.advance(fixed.end.gates, fixed.end.additions);
        if fixed.returned != segment.returned {
            return Err(Unevaluated::NotOfKey);
        }
        fixed
            .outputs
            .iter()
            .map(|slots| evaluation.slots(slots.clone()).map(<[bool]>::to_vec))
            .collect::<Option<Vec<_>>>()
            .ok_or(Unevaluated::NotOfKey)
    }

    /// Whether the evaluation can go on to the segment at `index` of the key,
    /// given the bits `given` for its inputs.
    fn inputs_of_key(&self, index: usize, given: Option<&[Vec<bool>]>) -> Result<(), Unevaluated> {
        if let Err(ended) = &self.evaluation {
            return Err(*ended);
        }
        let fixed = self.key.segments.get(index).ok_or(Unevaluated::NotOfKey)?;
        let given = given.ok_or(Unevaluated::Unknown)?;
        let same_inputs = fixed.given_inputs().count() == given.len()
            && fixed
                .given_inputs()
                .zip(given)
                .all(|(input, bits)| input.slots.len() == bits.len());
        if same_inputs {
            Ok(())
        } else {
            Err(Unevaluated::NotOfKey)
        }
    }
}

/// Collects the segments of one synthesis.
#[derive(Debug)]
pub(crate) struct Segments {
    builder: BinaryCircuitBuilder,
    segments: Vec<SegmentFootprint>,
    values: Vec<RunValues>,
}

impl Segments {
    /// A collector that keeps the names that the construction of the binary
    /// circuit gives if `annotated` is set.
    pub(crate) fn new(annotated: bool) -> Self {
        let builder = BinaryCircuitBuilder::new();
        Segments {
            builder: if annotated {
                builder.with_annotations()
            } else {
                builder
            },
            segments: vec![],
            values: vec![],
        }
    }

    /// Builds a segment, and evaluates the segment that `key` has in its place.
    pub(crate) fn assign<F: Field, A>(
        &mut self,
        key: Option<&mut KeyEvaluation<'_>>,
        name: String,
        word_additions: WordAdditions,
        inputs: &[SegmentInput<'_, F>],
        mut assignment: A,
    ) -> Result<Vec<SegmentBits>, Error>
    where
        A: FnMut(Segment<'_>, &[SegmentBits]) -> Result<Vec<SegmentOutput>, Error>,
    {
        let builder = &mut self.builder;
        let start = builder.size();
        builder.open_segment(self.segments.len(), word_additions);
        builder.push_namespace(|| name.as_str());
        let input_bits = inputs
            .iter()
            .map(|input| builder.input_bits(input))
            .collect::<Result<Vec<_>, _>>()?;
        let outputs = assignment(Segment::new(builder), &input_bits)?;
        let output_bits = outputs
            .iter()
            .map(|output| builder.output_bits(output))
            .collect::<Result<Vec<_>, _>>()?;
        let names = builder.annotation_count();
        builder.pop_namespace();

        let segment = SegmentFootprint {
            name,
            inputs: inputs
                .iter()
                .zip(&input_bits)
                .map(|(input, bits)| InputFootprint {
                    name: input.annotation(),
                    cell: input.cell(),
                    passed: input.passed().map(SegmentBits::segment),
                    slots: bits.slots().unwrap_or_default(),
                    width: bits.len(),
                })
                .collect(),
            outputs: output_bits.iter().filter_map(SegmentBits::slots).collect(),
            returned: output_bits
                .iter()
                .map(|bits| (bits.len(), bits.slots().is_some()))
                .collect(),
            cells: vec![],
            start,
            end: builder.size(),
            names,
        };
        let values = key.map_or_else(RunValues::default, |key| {
            // Only a pass that computes a witness asks for the bits of an input.
            let given = inputs
                .iter()
                .filter(|input| input.passed().is_none())
                .map(|input| input.bits().into_option())
                .collect::<Option<Vec<_>>>();
            RunValues {
                outputs: key.evaluate(self.segments.len(), &segment, given.as_deref()),
                inputs: given,
            }
        });
        self.segments.push(segment);
        self.values.push(values);
        Ok(output_bits)
    }

    /// Records that `cell` is assigned from `bits`, and returns the integer
    /// that the bits hold, if their segment was evaluated.
    pub(crate) fn assign_cell<F: Field>(
        &mut self,
        cell: Cell,
        bits: &SegmentBits,
    ) -> Result<Value<F>, Error> {
        let value = value(&self.segments, &self.values, bits)?;
        let slots = bits.slots().ok_or(Error::BinaryCircuit(
            "bits without slots are assigned to no cell",
        ))?;
        self.segments[bits.segment()].cells.push((cell, slots));
        Ok(value)
    }

    /// What the synthesis requested.
    pub(crate) fn finish(self) -> SegmentRequests {
        SegmentRequests {
            circuit: self.builder.build(),
            segments: self.segments,
            values: self.values,
        }
    }
}

/// The integer whose little-endian bits are `bits`.
pub(crate) fn integer<F: Field>(bits: &[bool]) -> F {
    bits.iter().rev().fold(F::ZERO, |sum, &bit| {
        sum.double() + if bit { F::ONE } else { F::ZERO }
    })
}

#[cfg(test)]
mod tests {
    use pasta_curves::Fp;

    use super::*;
    use crate::{
        circuit::{
            binary::{self, placed, BitOrder, Word},
            footprint::{
                collect_annotated, collect_proving_requests, collect_requests, Pass, RegionRequests,
            },
            Layouter, SimpleFloorPlanner,
        },
        plonk::{Advice, Circuit, Column, ConstraintSystem},
    };

    /// Two segments, the second of which takes a cell that is assigned from
    /// bits of the first: `a & w`, and then its complement and the product of
    /// its two low bits.
    #[derive(Clone, Default)]
    struct Chain {
        a: Value<u64>,
        w: Value<u8>,
    }

    impl Circuit<Fp> for Chain {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let cells = meta.advice_column();
            meta.enable_equality(cells);
            cells
        }

        fn synthesize(
            &self,
            cells: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let a = layouter.assign_region(
                || "a",
                |mut region| region.assign_advice(|| "a", cells, 0, || self.a.map(Fp::from)),
            )?;
            let w = self.w;
            let first = layouter.assign_segment(
                || "first",
                WordAdditions::default(),
                (
                    binary::cell::<8, _>(&|| "a".into(), &a),
                    binary::witness::<8>(&|| "w".into(), &|bit| w.map(|w| w >> bit & 1 == 1)),
                ),
                |mut segment, (a, w)| {
                    let [a, w] = [a, w].map(|word| word.to_bits(BitOrder::LeastSignificantFirst));
                    let and = (0..8)
                        .map(|bit| segment.and(&a[bit], &w[bit]))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(placed(
                        || "and",
                        Word::<8>::from_bits(&and, BitOrder::LeastSignificantFirst)?,
                    ))
                },
            )?;
            let c = layouter.assign_region(
                || "c",
                |mut region| region.assign_advice_from_words(|| "c", cells, 0, &first),
            )?;
            let (not, _) = layouter.assign_segment(
                || "second",
                WordAdditions::default(),
                binary::cell::<8, _>(&|| "c".into(), &c[0]),
                |mut segment, c| {
                    let c = c.to_bits(BitOrder::LeastSignificantFirst);
                    let not = c.iter().map(|bit| bit.clone().not()).collect::<Vec<_>>();
                    let [low, high] = [&not[..4], &not[4..]].map(|nibble| {
                        Word::<4>::from_bits(nibble, BitOrder::LeastSignificantFirst)
                    });
                    let not = [low?, high?];
                    let both = segment.and(&c[0], &c[1])?;
                    Ok((placed(|| "not", not), placed(|| "both", both)))
                },
            )?;
            layouter.assign_region(
                || "d",
                |mut region| {
                    region.assign_advice_from_words(|| "d", cells, 0, &not)?;
                    Ok(())
                },
            )
        }
    }

    fn config() -> Column<Advice> {
        Chain::configure(&mut ConstraintSystem::default())
    }

    #[test]
    fn a_segment_does_not_read_a_bit_of_an_earlier_segment() {
        let witness = |_| Value::known(true);
        let inputs = [SegmentInput::<Fp>::from_witness_bits(
            &|| "w".into(),
            2,
            &witness,
        )];
        let mut segments = Segments::new(false);
        let first = segments
            .assign(
                None,
                "first".into(),
                WordAdditions::default(),
                &inputs,
                |mut segment, inputs| {
                    let [left, right] = [0, 1].map(|bit| &inputs[0].wires()[bit]);
                    let and = segment.and(left, right)?;
                    Ok(vec![SegmentOutput::new(|| "and".into(), &[and])])
                },
            )
            .unwrap();
        // The second segment reads a bit of the first that it does not take
        // as an input, which no body can: an output of
        // `Layouter::assign_segment` has no wires to read.
        let result = segments.assign(
            None,
            "second".into(),
            WordAdditions::default(),
            &inputs,
            |mut segment, inputs| {
                let and = segment.and(&inputs[0].wires()[0], &first[0].wires()[0])?;
                Ok(vec![SegmentOutput::new(|| "and".into(), &[and])])
            },
        );
        assert!(matches!(
            result,
            Err(Error::BinaryCircuit(
                "binary wire belongs to another segment"
            ))
        ));
    }

    fn key_generation() -> RegionRequests<Fp> {
        collect_requests(&Chain::default(), config(), Pass::KeyGeneration, |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap()
    }

    fn proving(circuit: &Chain, key_generation: &RegionRequests<Fp>) -> RegionRequests<Fp> {
        collect_proving_requests(circuit, config(), key_generation, &[], |_, _| {
            Err(Error::BoundsFailure)
        })
        .unwrap()
    }

    /// The integer that the pass of `requests` has for `slots` of a segment.
    fn held(requests: &RegionRequests<Fp>, segment: usize, slots: Range<usize>) -> Option<Fp> {
        requests
            .segments()
            .value(&SegmentBits::kept(segment, slots))
            .unwrap()
            .into_option()
    }

    #[test]
    fn the_segments_of_a_circuit_are_one_binary_circuit() {
        let requests = key_generation();
        let segments = requests.segments();
        let [first, second] = segments.footprints() else {
            panic!("the circuit opens two segments");
        };
        let slots = |segment: &SegmentFootprint| {
            (
                segment.runs().cloned().collect::<Vec<_>>(),
                segment
                    .cells
                    .iter()
                    .map(|(cell, slots)| (*cell.region_index, cell.row_offset, slots.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        // The gates of the body have the slots between the inputs and the
        // outputs.
        assert_eq!(
            slots(first),
            (vec![0..8, 8..16, 24..32], vec![(1, 0, 24..32)])
        );
        // The second segment continues the circuit of the first.
        assert_eq!(second.start, first.end);
        assert_eq!(
            slots(second),
            (
                vec![32..40, 41..49, 49..50],
                vec![(2, 0, 41..45), (2, 1, 45..49)]
            )
        );
        assert_eq!(segments.circuit().bit_count(), second.end.slots);
        assert_eq!(segments.circuit().gates.len(), second.end.gates);

        // Only an input that is read from a cell has one.
        let cells = |segment: &SegmentFootprint| {
            segment
                .inputs
                .iter()
                .map(|input| input.cell.map(|cell| *cell.region_index))
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(first), [Some(0), None]);
        assert_eq!(cells(second), [Some(1)]);
    }

    #[test]
    fn a_pass_as_proving_evaluates_the_circuit_of_the_key() {
        let key_generation = key_generation();
        let circuit = Chain {
            a: Value::known(0b1_1100_1010),
            w: Value::known(0b1010_0110),
        };
        // `a & w` is `0b1000_0010`, of the low eight bits of `a`.
        let requests = proving(&circuit, &key_generation);
        assert_eq!(held(&requests, 0, 24..32), Some(Fp::from(0b1000_0010)));
        assert_eq!(held(&requests, 1, 32..40), Some(Fp::from(0b1000_0010)));
        assert_eq!(held(&requests, 1, 41..49), Some(Fp::from(0b0111_1101)));
        assert_eq!(held(&requests, 1, 41..45), Some(Fp::from(0b1101)));
        assert_eq!(held(&requests, 1, 45..49), Some(Fp::from(0b0111)));
        assert_eq!(held(&requests, 1, 49..50), Some(Fp::ZERO));
        // Each pass builds the segments that the other does.
        for (a, b) in key_generation
            .segments()
            .footprints()
            .iter()
            .zip(requests.segments().footprints())
        {
            assert!(a.has_shape_of(b));
        }

        // The pass has the bits that it gave each segment for a cell.
        let inputs = requests
            .segments()
            .cell_inputs()
            .map(|input| {
                let (region, _, offset) = input.cell;
                (
                    input.segment,
                    input.name,
                    region,
                    offset,
                    integer(input.bits),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            inputs,
            [
                ((0, "first"), "a", 0, 0, Fp::from(0b1100_1010)),
                ((1, "second"), "c", 1, 0, Fp::from(0b1000_0010)),
            ]
        );
        assert_eq!(key_generation.segments().cell_inputs().count(), 0);

        // A pass as key generation computes no value.
        assert_eq!(held(&key_generation, 0, 24..32), None);
        // Without the inputs of a segment, neither it nor a later segment has
        // values.
        let unknown = Chain {
            w: Value::unknown(),
            ..circuit
        };
        let requests = proving(&unknown, &key_generation);
        assert_eq!(held(&requests, 0, 24..32), None);
        assert_eq!(held(&requests, 1, 41..49), None);
    }

    #[test]
    fn bits_that_are_not_of_a_run_of_their_segment_are_rejected() {
        let requests = key_generation();
        let value = |segment, slots| {
            requests
                .segments()
                .value::<Fp>(&SegmentBits::kept(segment, slots))
        };
        assert!(matches!(value(2, 0..8), Err(Error::BinaryCircuit(_))));
        assert!(matches!(value(0, 28..36), Err(Error::BinaryCircuit(_))));
        assert!(matches!(value(0, 16..24), Err(Error::BinaryCircuit(_))));
        assert!(matches!(value(1, 24..32), Err(Error::BinaryCircuit(_))));
        // Bits without slots are assigned to no cell.
        assert!(matches!(
            requests
                .segments()
                .value::<Fp>(&SegmentBits::kept_passed(0, 8)),
            Err(Error::BinaryCircuit(_))
        ));
    }

    #[test]
    fn only_the_annotated_record_keeps_the_names_of_the_binary_circuit() {
        let plain = key_generation();
        assert!(plain.segments().circuit().annotations.is_none());
        assert!(plain
            .segments()
            .footprints()
            .iter()
            .all(|segment| segment.names == 0));

        let (annotated, _) = collect_annotated(&Chain::default(), config()).unwrap();
        let segments = annotated.segments();
        let names = segments
            .circuit()
            .annotations
            .as_ref()
            .expect("the pass keeps the names")
            .events
            .len();
        let [first, second] = segments.footprints() else {
            panic!("the circuit opens two segments");
        };
        // A segment is left after its names, with the exit of its namespace.
        assert!(0 < first.names && first.names < second.names);
        assert_eq!(second.names + 1, names);
        // The names change nothing that the circuit has.
        for (a, b) in plain.segments().footprints().iter().zip([first, second]) {
            assert!(a.has_shape_of(b));
            assert_eq!((a.start, a.end), (b.start, b.end));
        }
    }
}
