//! `hash_to_field` of [RFC 9380] with `expand_message_xmd` over BLAKE2b-512, as the
//! Pasta curves' group hash uses it, over the bits of a segment.
//!
//! [RFC 9380]: https://www.rfc-editor.org/rfc/rfc9380

#[cfg(test)]
use core::array;

use halo2_proofs::{
    circuit::binary::{input, output, ByteOrder, ByteString, Segment, Word},
    plonk::Error,
};

use crate::{
    blake2b::{binary, DIGEST_WORDS, PERSONALIZATION_BYTES},
    utilities::binary_arx::{constant_words, try_words},
};

const WORD_BITS: usize = u64::BITS as usize;
const DIGEST_BYTES: usize = DIGEST_WORDS * size_of::<u64>();
/// BLAKE2b's input block, which `expand_message_xmd` puts before the message as zeros.
const BLOCK_BYTES: usize = 128;
/// The Pasta curves' group hash always expands a message to two field elements.
pub const ELEMENTS: usize = 2;
/// The length of the expansion in two bytes, then the index of the first digest.
const LENGTH_AND_INDEX: [u8; 3] = [0, (ELEMENTS * DIGEST_BYTES) as u8, 0];
/// `expand_message_xmd` hashes with BLAKE2b's default, all-zero personalization.
const PERSONALIZATION: [u8; PERSONALIZATION_BYTES] = [0; PERSONALIZATION_BYTES];

/// The 512-bit integer that [`hash_to_field`] gives for one field element, as eight
/// 64-bit words, least significant first.
pub type Integer = [Word<WORD_BITS>; DIGEST_WORDS];

/// The separator of a hash to the base field of `curve_id` under the group hash's
/// `domain_prefix`, followed by its length, which has to fit in a byte.
fn domain_separator(domain_prefix: &str, curve_id: &str) -> Result<Vec<u8>, Error> {
    let mut domain = format!("{domain_prefix}-{curve_id}_XMD:BLAKE2b_SSWU_RO_").into_bytes();
    let length = u8::try_from(domain.len())
        .map_err(|_| Error::BinaryCircuit("a domain separator is longer than 255 bytes"))?;
    domain.push(length);
    Ok(domain)
}

/// The number of additions of three words that [`hash_to_field`] builds for a
/// message of `message_bytes` bytes.
///
/// # Errors
///
/// Returns an error if the domain separator is longer than 255 bytes.
pub fn three_operand_additions(
    domain_prefix: &str,
    curve_id: &str,
    message_bytes: usize,
) -> Result<usize, Error> {
    let domain = domain_separator(domain_prefix, curve_id)?.len();
    let first = BLOCK_BYTES + message_bytes + LENGTH_AND_INDEX.len() + domain;
    let next = DIGEST_BYTES + 1 + domain;
    Ok(binary::three_operand_additions(first) + ELEMENTS * binary::three_operand_additions(next))
}

/// The two 512-bit integers that hashing `message` to the base field of `curve_id`
/// under the group hash's `domain_prefix` reduces.
///
/// Reduce them with
/// [`ReductionConfig::reduce`](crate::utilities::reduction::ReductionConfig::reduce).
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit, or if the domain
/// separator is longer than 255 bytes.
pub fn hash_to_field(
    segment: &mut Segment<'_>,
    domain_prefix: &str,
    curve_id: &str,
    message: &ByteString,
) -> Result<[Integer; ELEMENTS], Error> {
    let domain = ByteString::constant(&domain_separator(domain_prefix, curve_id)?);
    segment.nest(
        "hash to field",
        input(|| "message", message),
        |hash, message| {
            let first = ByteString::concat(&[
                &ByteString::constant(&[0; BLOCK_BYTES]),
                &message,
                &ByteString::constant(&LENGTH_AND_INDEX),
                &domain,
            ]);
            let first = binary::hash(hash, &PERSONALIZATION, &first)?;

            let mut integers = Vec::with_capacity(ELEMENTS);
            let mut previous: Integer = constant_words([0; DIGEST_WORDS])?;
            for index in 1..=ELEMENTS as u8 {
                let mixed: Integer = try_words(|word| first[word].xor(&previous[word]))?;
                let block = ByteString::concat(&[
                    &ByteString::from_words(&mixed, ByteOrder::LittleEndian)?,
                    &ByteString::constant(&[index]),
                    &domain,
                ]);
                previous = binary::hash(hash, &PERSONALIZATION, &block)?;
                // An integer is the big-endian reading of its digest, whose words are
                // little-endian.
                let mut integer = ByteString::from_words(&previous, ByteOrder::LittleEndian)?
                    .to_words(ByteOrder::BigEndian)?;
                integer.reverse();
                integers.push(Integer::try_from(integer).expect("a digest has eight words"));
            }
            let integers: [Integer; ELEMENTS] =
                integers.try_into().expect("an integer for each element");
            Ok(integers.map(|integer| output(|| "integer", integer)))
        },
    )
}

#[cfg(test)]
/// The integers of [`hash_to_field`], computed natively.
pub(crate) fn integers(
    domain_prefix: &str,
    curve_id: &str,
    message: &[u8],
) -> [[u64; DIGEST_WORDS]; ELEMENTS] {
    let domain = domain_separator(domain_prefix, curve_id).unwrap();
    let hash = |parts: &[&[u8]]| {
        let mut state = blake2b_simd::Params::new().to_state();
        for part in parts {
            state.update(part);
        }
        *state.update(&domain).finalize().as_array()
    };
    let first = hash(&[&[0; BLOCK_BYTES], message, &LENGTH_AND_INDEX]);
    let mut previous = [0; DIGEST_BYTES];
    let mut index = 0;
    [(); ELEMENTS].map(|()| {
        index += 1;
        let mixed: [u8; DIGEST_BYTES] = array::from_fn(|i| first[i] ^ previous[i]);
        previous = hash(&[&mixed, &[index]]);
        let words = previous.as_chunks::<{ size_of::<u64>() }>().0;
        array::from_fn(|i| u64::from_be_bytes(words[DIGEST_WORDS - 1 - i]))
    })
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{BinaryCircuitBuilder, BitOrder, WordAdditions};

    use super::*;

    const DOMAIN: &str = "z.cash:test";
    const CURVE: &str = "pallas";

    fn byte_bits(bytes: &[u8]) -> Vec<bool> {
        bytes
            .iter()
            .flat_map(|byte| (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0))
            .collect()
    }

    #[test]
    fn matches_the_native_integers() {
        for message in [&b""[..], b"an 11 byte!", &[0xa7; 40]] {
            let additions = three_operand_additions(DOMAIN, CURVE, message.len()).unwrap();
            for three_operand in [0, additions] {
                let mut builder = BinaryCircuitBuilder::new();
                builder.open_segment(
                    0,
                    WordAdditions {
                        two_operand: 0,
                        three_operand,
                    },
                );
                let input = byte_bits(message);
                let wires: Vec<_> = input.iter().map(|_| builder.input().unwrap()).collect();
                let order = BitOrder::LeastSignificantFirst;
                let message_bytes = ByteString::from_bits(&wires, order).unwrap();
                let integers_out = hash_to_field(
                    &mut Segment::new(&mut builder),
                    DOMAIN,
                    CURVE,
                    &message_bytes,
                )
                .unwrap();
                let start = builder.bit_count();
                for word in integers_out.as_flattened() {
                    for bit in word.to_bits(order).iter() {
                        builder.assign(bit.clone(), None).unwrap();
                    }
                }
                let slots = start..builder.bit_count();
                let bits = builder.build().evaluate(&input).unwrap();
                let words: Vec<u64> = bits[slots]
                    .chunks_exact(WORD_BITS)
                    .map(|word| {
                        word.iter()
                            .enumerate()
                            .fold(0, |sum, (bit, &set)| sum | u64::from(set) << bit)
                    })
                    .collect();
                let expected = integers(DOMAIN, CURVE, message);
                assert_eq!(words, expected.as_flattened());
            }
        }
    }

    #[test]
    fn a_domain_separator_has_at_most_255_bytes() {
        for (prefix_bytes, fits) in [(227, true), (228, false)] {
            let prefix = "a".repeat(prefix_bytes);
            assert_eq!(three_operand_additions(&prefix, CURVE, 0).is_ok(), fits);
        }
    }
}
