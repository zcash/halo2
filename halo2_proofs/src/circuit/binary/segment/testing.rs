//! What the tests of the segment modules share.

use pasta_curves::Fp;

use super::{SegmentBits, SegmentInput};
use crate::circuit::{
    binary::{BinaryCircuitBuilder, BinaryWire, BitOrder, Word},
    Value,
};

pub(super) type Word32 = Word<32>;

/// The word that the first 32 of `bits` are, least significant first.
pub(super) fn word(bits: &[BinaryWire]) -> Word32 {
    Word::from_bits(&bits[..32], BitOrder::LeastSignificantFirst).unwrap()
}

/// Allocates an input of `width` witness bits.
pub(super) fn witness(builder: &mut BinaryCircuitBuilder, name: &str, width: usize) -> SegmentBits {
    builder
        .input_bits::<Fp>(&SegmentInput::from_witness_bits(
            &|| name.into(),
            width,
            &|_| Value::unknown(),
        ))
        .unwrap()
}
