//! Personalized BLAKE2b-512 over the bits of a segment.
//!
//! [`Blake2bConfig::hash`] opens the segment of a hash and makes cells of its
//! digest. This module holds the gates.
//!
//! [`Blake2bConfig::hash`]: super::Blake2bConfig::hash

use core::array;

use halo2_proofs::{
    circuit::binary::{BinaryWire, Segment},
    plonk::Error,
};

use crate::utilities::binary_arx::{constant_word, mix, try_word, Word};

use super::{
    compression_iv, initial_state, BLAKE2B_ROTATIONS, BLOCK_BYTES, BLOCK_WORDS, DIGEST_WORDS,
    MIX_COLUMNS, PERSONALIZATION_BYTES, ROUNDS, SIGMA,
};

const WORD_BITS: usize = u64::BITS as usize;
const BLOCK_BITS: usize = BLOCK_BYTES * u8::BITS as usize;

/// The number of additions of three words that [`hash`] builds for a message of
/// `message_bytes` bytes: one in each round for each word that holds a byte of the
/// message. A mix adds a word of padding as an addition of two words.
pub fn three_operand_additions(message_bytes: usize) -> usize {
    message_bytes.div_ceil(WORD_BITS / u8::BITS as usize) * ROUNDS
}

/// Hash a byte-aligned message with unkeyed, personalized BLAKE2b-512.
///
/// Input bits are least significant first within each byte. The eight digest
/// words are returned in digest order, with bits least significant first
/// within each word.
///
/// # Errors
///
/// Returns an error for an incomplete input byte, or for bits of a different
/// binary circuit.
pub fn hash(
    segment: &mut Segment<'_>,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], Error> {
    if !message.len().is_multiple_of(u8::BITS as usize) {
        return Err(Error::BinaryCircuit(
            "BLAKE2b input must contain whole bytes",
        ));
    }

    let mut h = initial_state(personalization).map(constant_word::<WORD_BITS>);
    // BLAKE2b compresses one final block even when the message is empty.
    let blocks = message.len().div_ceil(BLOCK_BITS).max(1);
    for index in 0..blocks {
        let end = ((index + 1) * BLOCK_BITS).min(message.len());
        let bits = &message[index * BLOCK_BITS..end];
        let block: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|word| {
            array::from_fn(|bit| {
                bits.get(word * WORD_BITS + bit)
                    .cloned()
                    .unwrap_or_default()
            })
        });
        let iv = compression_iv(end / u8::BITS as usize, index + 1 == blocks);
        let mut state: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|i| {
            if i < DIGEST_WORDS {
                h[i].clone()
            } else {
                constant_word(iv[i - DIGEST_WORDS])
            }
        });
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
            *word = try_word(|bit| {
                word[bit]
                    .clone()
                    .xor(&state[i][bit])?
                    .xor(&state[i + DIGEST_WORDS][bit])
            })?;
        }
    }
    Ok(h)
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{BinaryCircuitBuilder, SegmentOutput, WordAdditions};
    use proptest::prelude::*;

    use super::*;

    const MAX_MESSAGE_BYTES: usize = 2 * BLOCK_BYTES + 1;
    // Each case tests several message lengths and two personalizations.
    const HASH_CASES: u32 = 2;

    fn byte_bits(byte: u8) -> impl Iterator<Item = bool> {
        (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0)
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
            &message,
        )
        .unwrap();
        let digest: Vec<_> = digest.iter().flatten().cloned().collect();
        builder
            .output_bits(&SegmentOutput::new(|| "digest".into(), &digest))
            .unwrap();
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
                        let digest = hash(&mut Segment::new(&mut builder), &personalization, &message).unwrap();
                        let digest: Vec<_> = digest.iter().flatten().cloned().collect();
                        let slots = builder
                            .output_bits(&SegmentOutput::new(|| "digest".into(), &digest))
                            .unwrap()
                            .slots();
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
