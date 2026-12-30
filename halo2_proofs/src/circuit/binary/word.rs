//! The values that the bits of a segment are: bit strings, words, and byte
//! strings.
//!
//! A [`BitString`] is bits in the order that they are given: it is no
//! integer. A [`Word`] is an integer of a fixed number of bits, and a
//! [`ByteString`] is a sequence of bytes, each an integer below 256.
//!
//! An integer has no bit order. A [`BitOrder`] is named only where bits
//! become a word or a byte string, and where a word or a byte string becomes
//! bits, so that each place where a circuit reads bits as an integer, or
//! writes an integer as bits, says which order it uses.
//!
//! Bytes become words, and words bytes, by their values, in a [`ByteOrder`].

use std::{array, ops::Deref, ops::Range};

use super::{
    segment::{try_array, BitShape, NamedBits, NestedBits, PassWire, WordShape},
    BinaryWire,
};
use crate::plonk::Error;

/// The number of bits of a byte.
const BYTE_BITS: usize = u8::BITS as usize;

/// The order in which a sequence of bits is read as an integer.
///
/// A sequence of bits is no integer: a hash returns bits, and what reads them
/// says what they encode. Where bits become an integer, the circuit states the
/// order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BitOrder {
    /// The first bit is the least significant: bit `i` of `n` bits has the
    /// weight `2^i`.
    LeastSignificantFirst,
    /// The first bit is the most significant: bit `i` of `n` bits has the
    /// weight `2^(n - 1 - i)`.
    MostSignificantFirst,
}

impl BitOrder {
    /// Rearranges bits between this order and the order by weight, in which
    /// the bit at index `i` has the weight `2^i`.
    ///
    /// The rearrangement is its own inverse, so it converts in both
    /// directions.
    fn arrange<T>(self, bits: impl DoubleEndedIterator<Item = T>) -> Vec<T> {
        match self {
            BitOrder::LeastSignificantFirst => bits.collect(),
            BitOrder::MostSignificantFirst => bits.rev().collect(),
        }
    }
}

/// The order in which a sequence of bytes is read as an integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ByteOrder {
    /// The first byte is the least significant: byte `i` has the weight
    /// `256^i`.
    LittleEndian,
    /// The first byte is the most significant: byte `i` of `n` bytes has the
    /// weight `256^(n - 1 - i)`.
    BigEndian,
}

/// Bits of a segment, in the order that they are given.
///
/// A bit string is no integer: none of its bits is more significant than
/// another.
#[derive(Clone, Debug, Default)]
pub struct BitString(Vec<BinaryWire>);

impl Deref for BitString {
    type Target = [BinaryWire];

    fn deref(&self) -> &[BinaryWire] {
        &self.0
    }
}

/// An integer of `N` bits of a segment.
///
/// A bit of a word may be a constant or any affine form: it need not have a
/// slot.
///
/// A word has no bit order. [`Word::from_bits`] names the order in which it
/// reads bits, and [`Word::to_bits`] the order in which it writes them.
#[derive(Clone, Debug)]
pub struct Word<const N: usize> {
    /// The bits by weight: `bits[i]` has the weight `2^i`.
    bits: [BinaryWire; N],
}

impl<const N: usize> Word<N> {
    /// Reads `bits` as an integer in the bit order `order`.
    ///
    /// # Errors
    ///
    /// Returns an error unless there are `N` bits.
    pub fn from_bits(bits: &[BinaryWire], order: BitOrder) -> Result<Self, Error> {
        let bits = order
            .arrange(bits.iter().cloned())
            .try_into()
            .map_err(|_| Error::BinaryCircuit("a word is made from another number of bits"))?;
        Ok(Self { bits })
    }

    /// Returns the word of the constant `value`.
    ///
    /// # Errors
    ///
    /// Returns an error if `value` has more than `N` bits.
    pub fn constant(value: u64) -> Result<Self, Error> {
        if N < u64::BITS as usize && value >> N != 0 {
            return Err(Error::BinaryCircuit(
                "a constant has more bits than its word",
            ));
        }
        Ok(Self {
            bits: array::from_fn(|bit| {
                BinaryWire::constant(bit < u64::BITS as usize && value >> bit & 1 != 0)
            }),
        })
    }

    /// Returns the bits of this word in the bit order `order`.
    pub fn to_bits(&self, order: BitOrder) -> BitString {
        BitString(order.arrange(self.bits.iter().cloned()))
    }

    /// Returns the bitwise XOR of this word and `other`.
    ///
    /// The XOR allocates nothing.
    ///
    /// # Errors
    ///
    /// Returns an error if the words have bits of different segments.
    pub fn xor(&self, other: &Self) -> Result<Self, Error> {
        let bits = try_array(array::from_fn(|bit| {
            self.bits[bit].clone().xor(&other.bits[bit])
        }))?;
        Ok(Self { bits })
    }

    /// Returns this word rotated by `amount` bits towards its least
    /// significant bit.
    ///
    /// The rotation allocates nothing.
    pub fn rotate_right(&self, amount: usize) -> Self {
        Self {
            bits: array::from_fn(|bit| self.bits[(bit + amount) % N].clone()),
        }
    }

    /// Returns the sum of `operands` that `add` builds.
    ///
    /// `add` receives the bits of each operand by weight, and returns those of
    /// the sum by weight.
    ///
    /// # Errors
    ///
    /// Returns an error if `add` returns other than `N` bits.
    pub(crate) fn sum(
        operands: &[&Self],
        add: impl FnOnce(&[&[BinaryWire]]) -> Result<Vec<BinaryWire>, Error>,
    ) -> Result<Self, Error> {
        let words: Vec<&[BinaryWire]> = operands.iter().map(|word| word.bits.as_slice()).collect();
        let bits = add(&words)?
            .try_into()
            .map_err(|_| Error::BinaryCircuit("word addition has the wrong width"))?;
        Ok(Self { bits })
    }
}

/// A sequence of bytes of a segment.
///
/// Each byte is an integer below 256. The bytes are in the order of the
/// string: a byte string is no integer, and has no byte order.
///
/// A byte has no bit order. [`ByteString::from_bits`] names the order in
/// which it reads the eight bits of each byte, and [`ByteString::to_bits`]
/// the order in which it writes them.
#[derive(Clone, Debug, Default)]
pub struct ByteString {
    /// The bytes, in the order of the string. Each byte is its eight bits by
    /// weight: `bytes[j][i]` is the bit of byte `j` that has the weight `2^i`.
    bytes: Vec<[BinaryWire; BYTE_BITS]>,
}

impl ByteString {
    /// Reads each eight of `bits` as a byte in the bit order `order`.
    ///
    /// The bytes are in the order of `bits`.
    ///
    /// # Errors
    ///
    /// Returns an error unless the number of bits is a multiple of eight.
    pub fn from_bits(bits: &[BinaryWire], order: BitOrder) -> Result<Self, Error> {
        let (bytes, rest) = bits.as_chunks::<BYTE_BITS>();
        if !rest.is_empty() {
            return Err(Error::BinaryCircuit(
                "a byte string is made from a number of bits that is not of whole bytes",
            ));
        }
        Ok(Self {
            bytes: bytes
                .iter()
                .map(|byte| {
                    order
                        .arrange(byte.iter().cloned())
                        .try_into()
                        .unwrap_or_else(|_| unreachable!("a byte has eight bits"))
                })
                .collect(),
        })
    }

    /// Returns the byte string of the constants `bytes`.
    pub fn constant(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes
                .iter()
                .map(|byte| array::from_fn(|bit| BinaryWire::constant(byte >> bit & 1 != 0)))
                .collect(),
        }
    }

    /// Returns the number of bytes.
    #[expect(
        clippy::len_without_is_empty,
        reason = "nothing asks whether a byte string is empty"
    )]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Returns the bits of the bytes, byte by byte, each byte in the bit
    /// order `order`.
    pub fn to_bits(&self, order: BitOrder) -> BitString {
        BitString(
            self.bytes
                .iter()
                .flat_map(|byte| order.arrange(byte.iter().cloned()))
                .collect(),
        )
    }

    /// Returns the bytes at `range`, or `None` if there are fewer.
    pub fn get(&self, range: Range<usize>) -> Option<Self> {
        Some(Self {
            bytes: self.bytes.get(range)?.to_vec(),
        })
    }

    /// Returns the bytes of each of `parts`, in order.
    pub fn concat(parts: &[&Self]) -> Self {
        Self {
            bytes: parts
                .iter()
                .flat_map(|part| part.bytes.iter().cloned())
                .collect(),
        }
    }

    /// Reads each `N / 8` bytes as a word of `N` bits in the byte order
    /// `order`.
    ///
    /// # Errors
    ///
    /// Returns an error unless `N` is a multiple of eight and the bytes are a
    /// whole number of words.
    pub fn to_words<const N: usize>(&self, order: ByteOrder) -> Result<Vec<Word<N>>, Error> {
        if N == 0 || !N.is_multiple_of(BYTE_BITS) {
            return Err(Error::BinaryCircuit("a word is not of whole bytes"));
        }
        let word_bytes = N / BYTE_BITS;
        if !self.bytes.len().is_multiple_of(word_bytes) {
            return Err(Error::BinaryCircuit("a byte string is not of whole words"));
        }
        Ok(self
            .bytes
            .chunks(word_bytes)
            .map(|bytes| Word {
                bits: array::from_fn(|bit| {
                    let byte = match order {
                        ByteOrder::LittleEndian => bit / BYTE_BITS,
                        ByteOrder::BigEndian => word_bytes - 1 - bit / BYTE_BITS,
                    };
                    bytes[byte][bit % BYTE_BITS].clone()
                }),
            })
            .collect())
    }

    /// Returns the bytes of each of `words` in turn, in the byte order
    /// `order`.
    ///
    /// # Errors
    ///
    /// Returns an error unless `N` is a multiple of eight.
    pub fn from_words<const N: usize>(words: &[Word<N>], order: ByteOrder) -> Result<Self, Error> {
        let mut all = vec![];
        for word in words {
            let (bytes, rest) = word.bits.as_chunks::<BYTE_BITS>();
            if !rest.is_empty() {
                return Err(Error::BinaryCircuit("a word is not of whole bytes"));
            }
            match order {
                ByteOrder::LittleEndian => all.extend_from_slice(bytes),
                ByteOrder::BigEndian => all.extend(bytes.iter().rev().cloned()),
            }
        }
        Ok(Self { bytes: all })
    }
}

impl NamedBits for BitString {
    fn bits(&self) -> Vec<BinaryWire> {
        self.0.clone()
    }
}

impl NestedBits for BitString {
    type Passed = BitString;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<BitString, Error> {
        self.0.iter().map(pass).collect::<Result<_, _>>().map(Self)
    }
}

/// A word is named by its bits by weight, the least significant first, so
/// that what a name states is the integer.
impl<const N: usize> NamedBits for Word<N> {
    fn bits(&self) -> Vec<BinaryWire> {
        self.bits.to_vec()
    }
}

impl<const N: usize> NestedBits for Word<N> {
    type Passed = Word<N>;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Word<N>, Error> {
        Ok(Word {
            bits: try_array(self.bits.each_ref().map(pass))?,
        })
    }
}

impl<const N: usize> NamedBits for [Word<N>] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.iter().flat_map(NamedBits::bits).collect()
    }

    fn word_width(&self) -> Option<usize> {
        Some(N)
    }
}

impl<const N: usize> NestedBits for [Word<N>] {
    type Passed = Vec<Word<N>>;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Vec<Word<N>>, Error> {
        self.iter().map(|word| word.try_map(pass)).collect()
    }
}

impl<const N: usize> NamedBits for Vec<Word<N>> {
    fn bits(&self) -> Vec<BinaryWire> {
        self.as_slice().bits()
    }

    fn word_width(&self) -> Option<usize> {
        Some(N)
    }
}

impl<const N: usize> NestedBits for Vec<Word<N>> {
    type Passed = Vec<Word<N>>;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<Vec<Word<N>>, Error> {
        self.as_slice().try_map(pass)
    }
}

impl<const N: usize, const M: usize> NamedBits for [Word<N>; M] {
    fn bits(&self) -> Vec<BinaryWire> {
        self.as_slice().bits()
    }

    fn word_width(&self) -> Option<usize> {
        Some(N)
    }
}

impl<const N: usize, const M: usize> NestedBits for [Word<N>; M] {
    type Passed = [Word<N>; M];

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<[Word<N>; M], Error> {
        try_array(self.each_ref().map(|word| word.try_map(pass)))
    }
}

/// A byte string is named by the bits of its bytes in turn, each by weight,
/// the least significant first, so that what a name states of a byte is the
/// integer.
impl NamedBits for ByteString {
    fn bits(&self) -> Vec<BinaryWire> {
        self.bytes.iter().flatten().cloned().collect()
    }
}

impl NestedBits for ByteString {
    type Passed = ByteString;

    fn try_map(&self, pass: &mut PassWire<'_>) -> Result<ByteString, Error> {
        Ok(ByteString {
            bytes: self
                .bytes
                .iter()
                .map(|byte| try_array(byte.each_ref().map(&mut *pass)))
                .collect::<Result<_, _>>()?,
        })
    }
}

impl BitShape for BitString {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        Some(Self(wires.to_vec()))
    }
}

impl<const N: usize> BitShape for Word<N> {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        Some(Self {
            bits: wires.to_vec().try_into().ok()?,
        })
    }
}

impl<const N: usize> WordShape for Word<N> {
    const BITS: usize = N;
}

impl<const N: usize> BitShape for Vec<Word<N>> {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        if N == 0 || !wires.len().is_multiple_of(N) {
            return None;
        }
        wires.chunks(N).map(Word::from_wires).collect()
    }
}

impl<const N: usize> WordShape for Vec<Word<N>> {
    const BITS: usize = N;
}

impl<const N: usize, const M: usize> BitShape for [Word<N>; M] {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        Vec::<Word<N>>::from_wires(wires)?.try_into().ok()
    }
}

impl<const N: usize, const M: usize> WordShape for [Word<N>; M] {
    const BITS: usize = N;
}

impl BitShape for ByteString {
    fn from_wires(wires: &[BinaryWire]) -> Option<Self> {
        let (bytes, rest) = wires.as_chunks::<BYTE_BITS>();
        rest.is_empty().then(|| Self {
            bytes: bytes.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use BitOrder::{LeastSignificantFirst, MostSignificantFirst};
    use ByteOrder::{BigEndian, LittleEndian};

    /// Constant bits with the values of `bits`.
    fn constants(bits: &[u8]) -> Vec<BinaryWire> {
        bits.iter()
            .map(|&bit| BinaryWire::constant(bit != 0))
            .collect()
    }

    /// The values of `bits`, which are constants.
    fn values(bits: &[BinaryWire]) -> Vec<u8> {
        bits.iter()
            .map(|bit| u8::from(bit.constant_value().expect("the bit is a constant")))
            .collect()
    }

    /// The integer of `word`, whose bits are constants.
    fn integer<const N: usize>(word: &Word<N>) -> u64 {
        values(&word.bits)
            .iter()
            .rev()
            .fold(0, |sum, &bit| sum << 1 | u64::from(bit))
    }

    #[test]
    fn a_word_is_the_integer_of_its_bits_in_the_order_that_it_reads_them() {
        let bits = constants(&[1, 1, 0, 1, 0, 0, 0, 0]);
        let low = Word::<8>::from_bits(&bits, LeastSignificantFirst).unwrap();
        let high = Word::<8>::from_bits(&bits, MostSignificantFirst).unwrap();
        assert_eq!(integer(&low), 0b0000_1011);
        assert_eq!(integer(&high), 0b1101_0000);
        // A word writes the bits that it read in the order that it read them
        // in, and those bits reversed in the other order.
        assert_eq!(values(&low.to_bits(LeastSignificantFirst)), values(&bits));
        assert_eq!(values(&high.to_bits(MostSignificantFirst)), values(&bits));
        assert_eq!(
            values(&low.to_bits(MostSignificantFirst)),
            [0, 0, 0, 0, 1, 0, 1, 1]
        );

        assert!(Word::<8>::from_bits(&bits[..7], LeastSignificantFirst).is_err());
    }

    #[test]
    fn a_constant_word_is_its_value() {
        let word = Word::<8>::constant(0b0000_1011).unwrap();
        assert_eq!(integer(&word), 0b0000_1011);
        assert_eq!(
            values(&word.to_bits(LeastSignificantFirst)),
            [1, 1, 0, 1, 0, 0, 0, 0]
        );
        assert_eq!(
            values(&word.to_bits(MostSignificantFirst)),
            [0, 0, 0, 0, 1, 0, 1, 1]
        );

        assert!(Word::<8>::constant(0x100).is_err());
        assert_eq!(integer(&Word::<64>::constant(u64::MAX).unwrap()), u64::MAX);
    }

    #[test]
    fn the_operations_of_a_word_are_those_of_its_integer() {
        let word = |value| Word::<8>::constant(value).unwrap();
        let a = word(0b1100_1010);
        assert_eq!(integer(&a.xor(&word(0b1010_0101)).unwrap()), 0b0110_1111);
        assert_eq!(integer(&a.rotate_right(3)), 0b0101_1001);
        assert_eq!(integer(&a.rotate_right(8)), integer(&a));
        let sum = Word::sum(&[&a, &a], |words| Ok(words[0].to_vec())).unwrap();
        assert_eq!(integer(&sum), integer(&a));
        assert!(Word::sum(&[&a], |words| Ok(words[0][..7].to_vec())).is_err());

        // A word is the same operand whichever order it read its bits in.
        let bits = a.to_bits(MostSignificantFirst);
        let again = Word::<8>::from_bits(&bits, MostSignificantFirst).unwrap();
        assert_eq!(integer(&a.xor(&again).unwrap()), 0);
    }

    #[test]
    fn a_byte_string_writes_the_bits_that_it_read() {
        let bits = constants(&[1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1]);
        for order in [LeastSignificantFirst, MostSignificantFirst] {
            let bytes = ByteString::from_bits(&bits, order).unwrap();
            assert_eq!(bytes.len(), 2);
            assert_eq!(values(&bytes.to_bits(order)), values(&bits));
        }
        assert!(ByteString::from_bits(&bits[..12], LeastSignificantFirst).is_err());

        // Each order is of the bits of a byte, and not of the bytes.
        let low = ByteString::constant(&[0x0b, 0xc0]);
        assert_eq!(values(&low.to_bits(LeastSignificantFirst)), values(&bits));
        let high = ByteString::constant(&[0xd0, 0x03]);
        assert_eq!(values(&high.to_bits(MostSignificantFirst)), values(&bits));
    }

    #[test]
    fn bytes_are_words_by_their_values() {
        let string = ByteString::constant(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        let little = string.to_words::<32>(LittleEndian).unwrap();
        assert_eq!(
            little.iter().map(integer).collect::<Vec<_>>(),
            [0x6745_2301, 0xefcd_ab89]
        );
        let big = string.to_words::<32>(BigEndian).unwrap();
        assert_eq!(
            big.iter().map(integer).collect::<Vec<_>>(),
            [0x0123_4567, 0x89ab_cdef]
        );

        // The words are the bytes again, in the same order of bytes.
        for (words, order) in [(&little, LittleEndian), (&big, BigEndian)] {
            let again = ByteString::from_words(words, order).unwrap();
            assert_eq!(
                values(&again.to_bits(LeastSignificantFirst)),
                values(&string.to_bits(LeastSignificantFirst))
            );
        }

        assert!(string.to_words::<12>(LittleEndian).is_err());
        let short = string.get(0..6).unwrap();
        assert!(short.to_words::<32>(LittleEndian).is_err());
        let odd = Word::<12>::constant(1).unwrap();
        assert!(ByteString::from_words(&[odd], LittleEndian).is_err());
    }

    #[test]
    fn bytes_in_one_order_of_bits_and_bytes_are_the_bits_of_their_words() {
        // The bits of the bytes are the bits of the words where the first bit
        // of a byte and the first byte of a word are both the least
        // significant, or both the most significant.
        let bits = constants(&[1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1]);
        for (bit_order, byte_order) in [
            (LeastSignificantFirst, LittleEndian),
            (MostSignificantFirst, BigEndian),
        ] {
            let words = ByteString::from_bits(&bits, bit_order)
                .unwrap()
                .to_words::<16>(byte_order)
                .unwrap();
            assert_eq!(values(&words[0].to_bits(bit_order)), values(&bits));
            assert_eq!(
                integer(&words[0]),
                integer(&Word::<16>::from_bits(&bits, bit_order).unwrap())
            );
        }
    }

    #[test]
    fn a_byte_string_is_cut_and_joined_by_bytes() {
        let bytes = ByteString::constant(&[1, 2]);
        assert_eq!(ByteString::concat(&[]).len(), 0);
        let both = ByteString::concat(&[&bytes, &bytes.get(1..2).unwrap()]);
        assert_eq!(
            values(&both.to_bits(LeastSignificantFirst)),
            values(&ByteString::constant(&[1, 2, 2]).to_bits(LeastSignificantFirst))
        );
        assert!(bytes.get(1..3).is_none());
    }
}
