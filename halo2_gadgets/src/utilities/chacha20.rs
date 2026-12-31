//! The ChaCha20 keystream ([RFC 8439]) over the bits of a segment, as Sapling and
//! Orchard note encryption use it.
//!
//! [RFC 8439]: https://www.rfc-editor.org/rfc/rfc8439

use halo2_proofs::{
    circuit::binary::{input, output, Segment, Word},
    plonk::Error,
};

use crate::{
    blake2b::MIX_COLUMNS,
    utilities::binary_arx::{try_words, xor_rotated_right},
};

/// The width of a ChaCha20 word.
pub const WORD_BITS: usize = u32::BITS as usize;
/// The words of a ChaCha20 key.
pub const KEY_WORDS: usize = 8;
/// The words of a ChaCha20 block.
pub const BLOCK_WORDS: usize = 16;
/// "expand 32-byte k", as little-endian words.
const CONSTANTS: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];
/// The state word that holds the block counter. The nonce words after it are zero.
const COUNTER_WORD: usize = CONSTANTS.len() + KEY_WORDS;
const DOUBLE_ROUNDS: usize = 10;
/// The left rotations of a quarter round, 16, 12, 8 and 7, as right rotations.
const ROTATIONS: [usize; 4] = [16, 20, 24, 25];

/// The number of additions of two words that [`keystream`] builds: four in each
/// quarter round, and one for each word of the block at the end.
pub const TWO_OPERAND_ADDITIONS: usize =
    DOUBLE_ROUNDS * MIX_COLUMNS.len() * ROTATIONS.len() + BLOCK_WORDS;

/// The first `WORDS` words of the ChaCha20 block of `key` at `counter`, with an
/// all-zero nonce.
///
/// The words are those of the bytes of the key and of the keystream, little-endian.
/// The block names the key `k` and the keystream `s`.
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn keystream<const WORDS: usize>(
    segment: &mut Segment<'_>,
    key: &[Word<WORD_BITS>; KEY_WORDS],
    counter: u32,
) -> Result<[Word<WORD_BITS>; WORDS], Error> {
    const { assert!(WORDS <= BLOCK_WORDS, "a ChaCha20 block has sixteen words") };
    segment.nest("ChaCha20 block", input(|| "k", key), |block, key| {
        let initial: [Word<WORD_BITS>; BLOCK_WORDS] = try_words(|i| match i {
            0..4 => Word::constant(u64::from(CONSTANTS[i])),
            4..COUNTER_WORD => Ok(key[i - CONSTANTS.len()].clone()),
            COUNTER_WORD => Word::constant(u64::from(counter)),
            _ => Word::constant(0),
        })?;
        let mut state = initial.clone();
        for _ in 0..DOUBLE_ROUNDS {
            state = block.nest(
                "ChaCha20 double round",
                input(|| "x", &state),
                |round, mut state| {
                    // The columns and then the diagonals of a double round are BLAKE's.
                    for [a, b, c, d] in MIX_COLUMNS {
                        for ((sum, addend, mixed), rotation) in
                            [(a, b, d), (c, d, b), (a, b, d), (c, d, b)]
                                .into_iter()
                                .zip(ROTATIONS)
                        {
                            state[sum] = round.add_words(&[&state[sum], &state[addend]])?;
                            state[mixed] = xor_rotated_right(&state[mixed], &state[sum], rotation)?;
                        }
                    }
                    Ok(output(|| "x'", state))
                },
            )?;
        }
        let words: [Word<WORD_BITS>; WORDS] =
            try_words(|i| block.add_words(&[&initial[i], &state[i]]))?;
        Ok(output(|| "s", words))
    })
}

#[cfg(test)]
mod tests {
    use core::array;

    use halo2_proofs::circuit::binary::{
        BinaryCircuitBuilder, BinaryWire, BitOrder, WordAdditions,
    };

    use super::*;

    /// RFC 8439, appendix A.1, test vector 3: the key ends in one and the counter is one.
    #[test]
    fn matches_rfc_8439() {
        const KEYSTREAM: [u8; 4 * BLOCK_WORDS] = [
            0x3a, 0xeb, 0x52, 0x24, 0xec, 0xf8, 0x49, 0x92, 0x9b, 0x9d, 0x82, 0x8d, 0xb1, 0xce,
            0xd4, 0xdd, 0x83, 0x20, 0x25, 0xe8, 0x01, 0x8b, 0x81, 0x60, 0xb8, 0x22, 0x84, 0xf3,
            0xc9, 0x49, 0xaa, 0x5a, 0x8e, 0xca, 0x00, 0xbb, 0xb4, 0xa7, 0x3b, 0xda, 0xd1, 0x92,
            0xb5, 0xc4, 0x2f, 0x73, 0xf2, 0xfd, 0x4e, 0x27, 0x36, 0x44, 0xc8, 0xb3, 0x61, 0x25,
            0xa6, 0x4a, 0xdd, 0xeb, 0x00, 0x6c, 0x13, 0xa0,
        ];
        let mut key = [false; KEY_WORDS * WORD_BITS];
        key[(4 * KEY_WORDS - 1) * u8::BITS as usize] = true;
        let expected: Vec<_> = KEYSTREAM
            .iter()
            .flat_map(|byte| (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0))
            .collect();
        for two_operand in [0, TWO_OPERAND_ADDITIONS] {
            let mut builder = BinaryCircuitBuilder::new();
            builder.open_segment(
                0,
                WordAdditions {
                    two_operand,
                    three_operand: 0,
                },
            );
            let order = BitOrder::LeastSignificantFirst;
            let key_words = array::from_fn(|_| {
                let bits: [BinaryWire; WORD_BITS] = array::from_fn(|_| builder.input().unwrap());
                Word::from_bits(&bits, order).unwrap()
            });
            let words: [_; BLOCK_WORDS] =
                keystream(&mut Segment::new(&mut builder), &key_words, 1).unwrap();
            let start = builder.bit_count();
            for bit in words.iter().flat_map(|word| word.to_bits(order).to_vec()) {
                builder.assign(bit, None).unwrap();
            }
            let slots = start..builder.bit_count();
            let bits = builder.build().evaluate(&key).unwrap();
            assert_eq!(&bits[slots], &expected[..]);
        }
    }
}
