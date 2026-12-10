//! Personalized BLAKE2b-512 over binary wires.

use core::array;

use halo2_proofs::plonk::bitz::{BinaryCircuitBuilder, BinaryWire, TanukiWordBuilder};

use crate::utilities::binary_arx::{constant_word, mix, Arx, Word};

use super::{
    compression_iv, initial_state, BLAKE2B_ROTATIONS, BLOCK_BYTES, BLOCK_WORDS, DIGEST_WORDS,
    MIX_COLUMNS, PERSONALIZATION_BYTES, ROUNDS, SIGMA,
};

const WORD_BITS: usize = u64::BITS as usize;
const BLOCK_BITS: usize = BLOCK_BYTES * u8::BITS as usize;

/// Hash a byte-aligned message with unkeyed, personalized BLAKE2b-512.
///
/// Input bits are least significant first within each byte. The eight digest
/// words are returned in digest order, with contiguous committed bits in
/// least-significant-first order within each word.
///
/// # Errors
///
/// Returns an error for an incomplete input byte, wires from a different
/// builder, or if the builder reaches its capacity.
pub fn hash(
    circuit: &mut BinaryCircuitBuilder,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], &'static str> {
    if circuit.folds_constants() {
        for wire in message {
            circuit.validate(wire)?;
        }
    }
    hash_arx(circuit, personalization, message)
}

/// Hash a byte-aligned message with personalized BLAKE2b-512 in the Tanuki relation.
///
/// The input order and committed digest layout match [`hash`].
pub fn hash_with_tanuki(
    circuit: &mut TanukiWordBuilder,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], &'static str> {
    hash_arx(circuit, personalization, message)
}

fn hash_arx(
    circuit: &mut impl Arx<WORD_BITS>,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], &'static str> {
    if !message.len().is_multiple_of(u8::BITS as usize) {
        return Err("BLAKE2b input must contain whole bytes");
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
                    circuit,
                    &mut state,
                    positions,
                    &block[*x],
                    &block[*y],
                    BLAKE2B_ROTATIONS,
                )?;
            }
        }
        for (i, word) in h.iter_mut().enumerate() {
            let feed_forward = circuit.xor_rotated_right(word, &state[i], 0, false)?;
            *word = circuit.xor_rotated_right(&feed_forward, &state[i + DIGEST_WORDS], 0, false)?;
        }
    }
    let mut digest = array::from_fn(|_| constant_word(0));
    for (output, word) in digest.iter_mut().zip(h) {
        *output = circuit.commit_word(word)?;
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const MAX_MESSAGE_BYTES: usize = 2 * BLOCK_BYTES + 1;
    // Each case tests several message lengths and two personalizations.
    const HASH_CASES: u32 = 2;

    fn byte_bits(byte: u8) -> impl Iterator<Item = bool> {
        (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(HASH_CASES))]

        #[test]
        fn personalized_hash_matches_native_for_block_boundaries(
            bytes in prop::collection::vec(any::<u8>(), MAX_MESSAGE_BYTES),
            alternate_personalization in any::<[u8; PERSONALIZATION_BYTES]>(),
        ) {
            let lengths = [0, 33, 65, 97, BLOCK_BYTES - 1, BLOCK_BYTES, BLOCK_BYTES + 1, MAX_MESSAGE_BYTES];
            for length in lengths {
                for personalization in [*b"halo2:BLAKE2b-ok", alternate_personalization] {
                    let inputs: Vec<_> = bytes[..length].iter().copied().flat_map(byte_bits).collect();
                    for mut builder in [
                        BinaryCircuitBuilder::new(),
                        BinaryCircuitBuilder::new().with_constant_folding(),
                        BinaryCircuitBuilder::new().with_constant_folding()
                            .with_word_additions(usize::MAX, usize::MAX),
                    ] {
                        let message: Vec<_> = inputs.iter().map(|_| builder.input().unwrap()).collect();
                        let digest = hash(&mut builder, &personalization, &message).unwrap();
                        let digest_slots: Vec<_> = digest.iter().flatten().map(|bit| builder.wire_index(bit).unwrap()).collect();
                        let circuit = builder.build();
                        let bits = circuit.evaluate(&inputs).unwrap();
                        let actual: Vec<_> = digest_slots.into_iter().map(|slot| bits[slot]).collect();
                        let expected = blake2b_simd::Params::new().personal(&personalization).hash(&bytes[..length]);
                        let expected: Vec<_> = expected.as_bytes().iter().copied().flat_map(byte_bits).collect();
                        prop_assert_eq!(actual, expected);
                        prop_assert_eq!(circuit.input_count(), inputs.len());
                    }
                }
            }
        }
    }
}
