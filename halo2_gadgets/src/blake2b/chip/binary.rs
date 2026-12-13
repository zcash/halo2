//! Personalized BLAKE2b-512 over the bits of a segment.
//!
//! [`Blake2bConfig::hash`] opens the segment of a hash and makes cells of its
//! digest. This module holds the gates.
//!
//! [`Blake2bConfig::hash`]: super::Blake2bConfig::hash

use halo2_proofs::{
    circuit::binary::{ByteOrder, ByteString, Segment, Word},
    plonk::Error,
};

use crate::utilities::binary_arx::{constant_words, mix};

use super::{
    compression_iv, initial_state, BLAKE2B_ROTATIONS, BLOCK_BYTES, BLOCK_WORDS, DIGEST_WORDS,
    MIX_COLUMNS, PERSONALIZATION_BYTES, ROUNDS, SIGMA,
};

const WORD_BITS: usize = u64::BITS as usize;

/// The number of additions of three words that [`hash`] builds for a message of
/// `message_bytes` bytes: one in each round for each word that holds a byte of the
/// message. A mix adds a word of padding as an addition of two words.
pub fn three_operand_additions(message_bytes: usize) -> usize {
    message_bytes.div_ceil(WORD_BITS / u8::BITS as usize) * ROUNDS
}

/// Hash a message with unkeyed, personalized BLAKE2b-512.
///
/// The eight digest words are returned in digest order: the digest is the
/// bytes of each in turn, least significant first.
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn hash(
    segment: &mut Segment<'_>,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &ByteString,
) -> Result<[Word<WORD_BITS>; DIGEST_WORDS], Error> {
    let mut h = constant_words::<WORD_BITS, DIGEST_WORDS>(initial_state(personalization))?;
    // BLAKE2b compresses one final block even when the message is empty.
    let blocks = message.len().div_ceil(BLOCK_BYTES).max(1);
    for index in 0..blocks {
        let end = ((index + 1) * BLOCK_BYTES).min(message.len());
        let bytes = message
            .get(index * BLOCK_BYTES..end)
            .expect("the block is within the message");
        let padding = ByteString::constant(&vec![0; BLOCK_BYTES - bytes.len()]);
        let block = ByteString::concat(&[&bytes, &padding])
            .to_words::<WORD_BITS>(ByteOrder::LittleEndian)?;
        let iv = constant_words(compression_iv(end, index + 1 == blocks))?;
        let mut state: Vec<Word<WORD_BITS>> = h.iter().cloned().chain(iv).collect();
        debug_assert_eq!(state.len(), BLOCK_WORDS);
        for round in 0..ROUNDS {
            let order = SIGMA[round % SIGMA.len()];
            for (positions, [x, y]) in MIX_COLUMNS.into_iter().zip(order.as_chunks::<2>().0) {
                mix(
                    segment,
                    &mut state,
                    positions,
                    &block[*x],
                    &block[*y],
                    BLAKE2B_ROTATIONS,
                )?;
            }
        }
        for (i, word) in h.iter_mut().enumerate() {
            *word = word.xor(&state[i])?.xor(&state[i + DIGEST_WORDS])?;
        }
    }
    Ok(h)
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{
        BinaryCircuitBuilder, BinaryWire, BitOrder, WordAdditions,
    };
    use proptest::prelude::*;

    use super::*;

    const MAX_MESSAGE_BYTES: usize = 2 * BLOCK_BYTES + 1;
    // Each case tests several message lengths and two personalizations.
    const HASH_CASES: u32 = 2;

    fn byte_bits(byte: u8) -> impl Iterator<Item = bool> {
        (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0)
    }

    /// The bytes that `bits` are, with the first bit of each the least
    /// significant.
    fn message_bytes(bits: &[BinaryWire]) -> ByteString {
        ByteString::from_bits(bits, BitOrder::LeastSignificantFirst).unwrap()
    }

    /// The bits of the bytes of `digest`, each with the least significant
    /// first.
    fn digest_bits(digest: &[Word<WORD_BITS>]) -> Vec<BinaryWire> {
        ByteString::from_words(digest, ByteOrder::LittleEndian)
            .unwrap()
            .to_bits(BitOrder::LeastSignificantFirst)
            .to_vec()
    }

    /// The number of bits of the circuit that hashes a message of `bytes` bytes with
    /// `three_operand` additions of three words as word additions.
    fn hash_bits(bytes: usize, three_operand: usize) -> usize {
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(
            0,
            WordAdditions {
                two_operand: 0,
                three_operand,
            },
        );
        let message: Vec<_> = (0..bytes * u8::BITS as usize)
            .map(|_| builder.input().unwrap())
            .collect();
        let digest = hash(
            &mut Segment::new(&mut builder),
            b"halo2:BLAKE2b-ok",
            &message_bytes(&message),
        )
        .unwrap();
        for bit in digest_bits(&digest) {
            builder.assign(bit, None).unwrap();
        }
        builder.build().bit_count()
    }

    #[test]
    fn a_hash_builds_the_three_operand_additions_of_its_message() {
        for bytes in [1, 8, 9, 33, 65, BLOCK_BYTES, BLOCK_BYTES + 1, 169] {
            let additions = three_operand_additions(bytes);
            let unbounded = hash_bits(bytes, usize::MAX);
            assert_eq!(hash_bits(bytes, additions), unbounded, "{bytes} bytes");
            assert_ne!(hash_bits(bytes, additions - 1), unbounded, "{bytes} bytes");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(HASH_CASES))]

        #[test]
        fn personalized_hash_matches_native_for_block_boundaries(
            bytes in prop::collection::vec(any::<u8>(), MAX_MESSAGE_BYTES),
            alternate_personalization in any::<[u8; PERSONALIZATION_BYTES]>(),
        ) {
            let lengths = [0, 33, 65, 97, BLOCK_BYTES - 1, BLOCK_BYTES, BLOCK_BYTES + 1, MAX_MESSAGE_BYTES];
            let all = WordAdditions { two_operand: usize::MAX, three_operand: usize::MAX };
            for length in lengths {
                for personalization in [*b"halo2:BLAKE2b-ok", alternate_personalization] {
                    let inputs: Vec<_> = bytes[..length].iter().copied().flat_map(byte_bits).collect();
                    for word_additions in [WordAdditions::default(), all] {
                        let mut builder = BinaryCircuitBuilder::new();
                        builder.open_segment(0, word_additions);
                        let message: Vec<_> = inputs.iter().map(|_| builder.input().unwrap()).collect();
                        let digest = hash(&mut Segment::new(&mut builder), &personalization, &message_bytes(&message)).unwrap();
                        let start = builder.bit_count();
                        for bit in digest_bits(&digest) {
                            builder.assign(bit, None).unwrap();
                        }
                        let slots = start..builder.bit_count();
                        let circuit = builder.build();
                        let bits = circuit.evaluate(&inputs).unwrap();
                        let expected = blake2b_simd::Params::new().personal(&personalization).hash(&bytes[..length]);
                        let expected: Vec<_> = expected.as_bytes().iter().copied().flat_map(byte_bits).collect();
                        prop_assert_eq!(&bits[slots], &expected[..]);
                        prop_assert_eq!(circuit.input_count(), inputs.len());
                    }
                }
            }
        }
    }
}
