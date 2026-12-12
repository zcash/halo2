//! EXPERIMENT: building blocks of a circuit that verifies a Hinoki proof.
//!
//! The gadgets use the binary builder of Hinoki: BLAKE3 from bit gates and
//! field arithmetic from the product rows over GF(2^128) words.
//! This crate is not a verifier of a real proof. No gadget reads the bytes
//! of an inner proof yet.

pub mod blake3;
pub mod field;
pub mod merkle;
pub mod native;
pub mod sha3;
pub mod statement;
pub mod sumcheck;
pub mod transcript;

use std::fmt;

use halo2_proofs::plonk::bitz::{
    BinaryCircuit, BinaryCircuitBuilder, BinaryWire, GfLinear, GfRowError, GfWord, KeccakError,
    XorAssignError,
};

/// The number of bits of a word of GF(2^128).
pub const WORD_BITS: usize = 128;

/// A failure of a gadget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GadgetError {
    /// The bit builder refused an operation: a wire of another builder, or no room.
    Builder,
    /// The builder refused a GF word or a GF row.
    Gf(GfRowError),
    /// The builder refused a Keccak permutation.
    Keccak(KeccakError),
    /// EXPERIMENT (engineering pass): the builder refused a sum in place.
    XorAssign(XorAssignError),
    /// A bit string is not a whole number of bytes, or has the wrong length.
    Length,
    /// A list of words or challenges has the wrong length.
    Shape,
    /// EXPERIMENT (trim checks): the lift grid has too many rows for a
    /// circuit without the comparison of the fold sums. A fold sum must
    /// be below the order of the generator, `2^128 - 1`.
    LiftRows,
}

impl fmt::Display for GadgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builder => f.write_str("the bit builder refused an operation"),
            Self::Gf(error) => write!(f, "{error}"),
            Self::Keccak(error) => write!(f, "{error}"),
            Self::XorAssign(error) => write!(f, "{error}"),
            Self::Length => f.write_str("a bit string has the wrong length"),
            Self::Shape => f.write_str("a list of words has the wrong length"),
            Self::LiftRows => {
                f.write_str("the lift grid has too many rows for fold sums without a comparison")
            }
        }
    }
}

impl std::error::Error for GadgetError {}

impl From<GfRowError> for GadgetError {
    fn from(error: GfRowError) -> Self {
        Self::Gf(error)
    }
}

impl From<XorAssignError> for GadgetError {
    fn from(error: XorAssignError) -> Self {
        Self::XorAssign(error)
    }
}

impl From<KeccakError> for GadgetError {
    fn from(error: KeccakError) -> Self {
        Self::Keccak(error)
    }
}

/// Convert a failure of the bit builder. The builder reports text only.
pub(crate) fn bit<T>(result: Result<T, &'static str>) -> Result<T, GadgetError> {
    result.map_err(|_| GadgetError::Builder)
}

/// A circuit under construction: the builder, the values of its inputs,
/// the bits that must be zero, and counters.
pub struct Circuit {
    /// The binary builder of Hinoki.
    pub builder: BinaryCircuitBuilder,
    /// The value of each input bit, in allocation order.
    pub inputs: Vec<bool>,
    /// The number of BLAKE3 compressions built so far.
    pub compressions: usize,
    zeros: Vec<BinaryWire>,
}

impl Circuit {
    /// A new circuit. With `word_additions`, the 32-bit additions of BLAKE3
    /// are word additions in the Pallas relation. Without, they are bit gates.
    pub fn new(word_additions: bool) -> Self {
        let builder = BinaryCircuitBuilder::new().with_constant_folding();
        let builder = if word_additions {
            builder.with_word_additions(usize::MAX, usize::MAX)
        } else {
            builder
        };
        Self {
            builder,
            inputs: Vec::new(),
            compressions: 0,
            zeros: Vec::new(),
        }
    }

    /// Allocate one input bit with its value.
    pub fn input_bit(&mut self, value: bool) -> Result<BinaryWire, GadgetError> {
        self.inputs.push(value);
        bit(self.builder.input())
    }

    /// Allocate input bytes. Each byte gives eight wires, the lowest bit first.
    pub fn input_bytes(&mut self, bytes: &[u8]) -> Result<Vec<BinaryWire>, GadgetError> {
        let mut wires = Vec::with_capacity(8 * bytes.len());
        for byte in bytes {
            for i in 0..8 {
                wires.push(self.input_bit((byte >> i) & 1 != 0)?);
            }
        }
        Ok(wires)
    }

    /// Allocate an input word of GF(2^128) with its value.
    pub fn input_word(&mut self, value: u128) -> Result<GfWord, GadgetError> {
        self.inputs
            .extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        Ok(self.builder.gf_input()?)
    }

    /// Require each bit to be zero. `finish` adds the rows for all such bits.
    pub fn assert_zero(&mut self, bits: &[BinaryWire]) {
        self.zeros.extend_from_slice(bits);
    }

    /// Require two bit strings of the same length to be equal.
    pub fn assert_equal(
        &mut self,
        left: &[BinaryWire],
        right: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if left.len() != right.len() {
            return Err(GadgetError::Length);
        }
        for (a, b) in left.iter().zip(right) {
            let difference = bit(self.builder.xor(a, b))?;
            self.zeros.push(difference);
        }
        Ok(())
    }

    /// Require two forms over GF words to be equal. The cost is one row.
    pub fn assert_equal_words(
        &mut self,
        left: &GfLinear,
        right: &GfLinear,
    ) -> Result<(), GadgetError> {
        Ok(self.builder.gf_enforce_zero(&left.clone().plus(right)?)?)
    }

    /// Give committed slots to the bits that must be zero, 128 for each row,
    /// and add one row `word = 0` for each group.
    pub fn flush_zeros(&mut self) -> Result<(), GadgetError> {
        let zeros = std::mem::take(&mut self.zeros);
        for group in zeros.chunks(WORD_BITS) {
            let mut slots = Vec::with_capacity(WORD_BITS);
            for i in 0..WORD_BITS {
                let wire = group.get(i).cloned().unwrap_or_default();
                slots.push(bit(self.builder.assign(wire, None))?);
            }
            let word = self.builder.gf_word(&slots)?;
            self.builder.gf_enforce_zero(&GfLinear::word(&word))?;
        }
        Ok(())
    }

    /// The same as `flush_zeros` under a condition: each row is
    /// `word * on = 0`. With `on = 1` the bits must be zero. With `on = 0`
    /// the rows hold for any bits.
    pub fn flush_zeros_when(&mut self, on: &GfLinear) -> Result<(), GadgetError> {
        let zeros = std::mem::take(&mut self.zeros);
        for group in zeros.chunks(WORD_BITS) {
            let mut slots = Vec::with_capacity(WORD_BITS);
            for i in 0..WORD_BITS {
                let wire = group.get(i).cloned().unwrap_or_default();
                slots.push(bit(self.builder.assign(wire, None))?);
            }
            let word = self.builder.gf_word(&slots)?;
            self.builder
                .gf_enforce(&GfLinear::word(&word), on, &GfLinear::constant(0))?;
        }
        Ok(())
    }

    /// Finish the circuit. Return it with the values of its inputs.
    pub fn finish(mut self) -> Result<(BinaryCircuit, Vec<bool>), GadgetError> {
        self.flush_zeros()?;
        Ok((self.builder.build(), self.inputs))
    }
}

/// The wires of constant bytes, the lowest bit of each byte first.
pub fn constant_bytes(bytes: &[u8]) -> Vec<BinaryWire> {
    bytes
        .iter()
        .flat_map(|byte| (0..8).map(move |i| BinaryWire::constant((byte >> i) & 1 != 0)))
        .collect()
}
