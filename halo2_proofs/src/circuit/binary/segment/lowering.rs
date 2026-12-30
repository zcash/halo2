//! The inputs and the outputs of a segment as a layouter takes them, and the
//! bits that it holds of each.

use std::{
    fmt,
    ops::{Deref, Range},
};

use ff::{Field, PrimeField};

use crate::circuit::{binary::BinaryWire, AssignedCell, Cell, Value};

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

    pub(super) fn validate(&self) -> Result<(), &'static str> {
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

impl Deref for SegmentBits {
    type Target = [BinaryWire];

    fn deref(&self) -> &[BinaryWire] {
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
