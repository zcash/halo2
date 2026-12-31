//! BLAKE2s-256 over the bits of a segment, with a salt and a personalization.
//!
//! Both are words of the segment, so that the salt can carry the position of a node in
//! a tree, and a circuit can select the personalization.

use core::array;

use halo2_proofs::{
    circuit::binary::{input, output, ByteOrder, ByteString, Segment, Word},
    plonk::Error,
};

use crate::{
    blake2b::{IV, MIX_COLUMNS, PARAMETER_WORD, SIGMA},
    utilities::binary_arx::{constant_words, mix, try_words},
};

/// The number of bits in a BLAKE2s word.
pub const WORD_BITS: usize = u32::BITS as usize;
/// A BLAKE2s word.
pub type Blake2sWord = Word<WORD_BITS>;
/// The number of words in a BLAKE2s-256 digest.
pub const DIGEST_WORDS: usize = 8;
/// The number of words in a BLAKE2s block.
pub const BLOCK_WORDS: usize = 16;
/// The number of words in a salt, which come before the personalization in the
/// parameter block.
pub const SALT_WORDS: usize = 2;
/// The number of words in a personalization, which are the last of the parameter block.
pub const PERSONALIZATION_WORDS: usize = 2;
const WORD_BYTES: usize = size_of::<u32>();
/// The bytes of a personalization.
pub const PERSONALIZATION_BYTES: usize = PERSONALIZATION_WORDS * WORD_BYTES;
const DIGEST_BYTES: usize = DIGEST_WORDS * WORD_BYTES;
const BLOCK_BYTES: usize = BLOCK_WORDS * WORD_BYTES;
const ROUNDS: usize = 10;
const ROTATIONS: [usize; 4] = [16, 12, 8, 7];

/// The IV of BLAKE2s: the high half of each word of that of BLAKE2b (RFC 7693, § 2.6).
fn iv(word: usize) -> u64 {
    IV[word] >> WORD_BITS
}

/// The constant words of a personalization.
pub fn personalization(
    bytes: &[u8; PERSONALIZATION_BYTES],
) -> [Blake2sWord; PERSONALIZATION_WORDS] {
    ByteString::constant(bytes)
        .to_words(ByteOrder::LittleEndian)
        .expect("a personalization is whole words")
        .try_into()
        .expect("a personalization is two words")
}

/// The number of additions of three words that a hash here builds for a message of
/// `message_bytes` bytes: one in each round for each word that holds a byte of the
/// message. A mix adds a word of padding as an addition of two words.
///
/// [`salted_hash_block`] takes a whole block, whatever length its wire gives.
pub fn three_operand_additions(message_bytes: usize) -> usize {
    message_bytes.div_ceil(WORD_BYTES) * ROUNDS
}

/// Hash a message with unkeyed BLAKE2s-256 under `salt` and `personalization`.
///
/// The words of the salt and of the personalization are those of their bytes,
/// little-endian. The eight digest words are in digest order: the digest is the bytes
/// of each in turn, least significant first.
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn salted_hash(
    segment: &mut Segment<'_>,
    salt: &[Blake2sWord; SALT_WORDS],
    personalization: &[Blake2sWord; PERSONALIZATION_WORDS],
    message: &ByteString,
) -> Result<[Blake2sWord; DIGEST_WORDS], Error> {
    segment.nest(
        "BLAKE2s-256",
        (
            input(|| "salt", salt),
            input(|| "personalization", personalization),
            input(|| "message", message),
        ),
        |hash, (salt, personalization, message)| {
            let mut h = initial_state(&salt, &personalization)?;
            // BLAKE2s compresses one final block even when the message is empty.
            let blocks = message.len().div_ceil(BLOCK_BYTES).max(1);
            for index in 0..blocks {
                let end = ((index + 1) * BLOCK_BYTES).min(message.len());
                let bytes = message
                    .get(index * BLOCK_BYTES..end)
                    .expect("the block is within the message");
                let padding = ByteString::constant(&vec![0; BLOCK_BYTES - bytes.len()]);
                let block: [Blake2sWord; BLOCK_WORDS] = ByteString::concat(&[&bytes, &padding])
                    .to_words(ByteOrder::LittleEndian)?
                    .try_into()
                    .expect("a block is sixteen words");
                // The counter fits one word for any message that a circuit hashes.
                let counter = Word::constant(end as u64)?;
                h = compress(hash, &h, &block, &counter, index + 1 == blocks)?;
            }
            Ok(output(|| "digest", h))
        },
    )
}

/// Hash a message with unkeyed BLAKE2s-256 under `personalization` and no salt, as
/// Sapling's `CRH^ivk`, `DiversifyHash` and `PRF^nf` do. Otherwise as [`salted_hash`].
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn hash(
    segment: &mut Segment<'_>,
    personalization: &[Blake2sWord; PERSONALIZATION_WORDS],
    message: &ByteString,
) -> Result<[Blake2sWord; DIGEST_WORDS], Error> {
    let salt = constant_words([0; SALT_WORDS])?;
    salted_hash(segment, &salt, personalization, message)
}

/// Hash a message of one block with unkeyed BLAKE2s-256 under `salt` and
/// `personalization`, where the byte length of the message is the word `length`.
///
/// The block holds the message and then zeros, which the caller has to give: BLAKE2s
/// pads a short block with zeros. Otherwise as [`salted_hash`].
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn salted_hash_block(
    segment: &mut Segment<'_>,
    salt: &[Blake2sWord; SALT_WORDS],
    personalization: &[Blake2sWord; PERSONALIZATION_WORDS],
    block: &[Blake2sWord; BLOCK_WORDS],
    length: &Blake2sWord,
) -> Result<[Blake2sWord; DIGEST_WORDS], Error> {
    segment.nest(
        "BLAKE2s-256",
        (
            input(|| "salt", salt),
            input(|| "personalization", personalization),
            input(|| "block", block),
            input(|| "length", length),
        ),
        |hash, (salt, personalization, block, length)| {
            let h = initial_state(&salt, &personalization)?;
            let digest = compress(hash, &h, &block, &length, true)?;
            Ok(output(|| "digest", digest))
        },
    )
}

/// The chaining value before the first block of a hash.
fn initial_state(
    salt: &[Blake2sWord; SALT_WORDS],
    personalization: &[Blake2sWord; PERSONALIZATION_WORDS],
) -> Result<[Blake2sWord; DIGEST_WORDS], Error> {
    let mut h: [Blake2sWord; DIGEST_WORDS] = constant_words(array::from_fn(iv))?;
    h[0] = Word::constant(iv(0) ^ PARAMETER_WORD ^ DIGEST_BYTES as u64)?;
    let parameters = salt.iter().chain(personalization);
    for (word, parameter) in h[DIGEST_WORDS / 2..].iter_mut().zip(parameters) {
        *word = word.xor(parameter)?;
    }
    Ok(h)
}

/// The chaining value after `block`, from the chaining value `h` before it, with
/// `bytes` bytes of the message hashed and `last` set for the final block.
fn compress(
    segment: &mut Segment<'_>,
    h: &[Blake2sWord; DIGEST_WORDS],
    block: &[Blake2sWord; BLOCK_WORDS],
    bytes: &Blake2sWord,
    last: bool,
) -> Result<[Blake2sWord; DIGEST_WORDS], Error> {
    segment.nest(
        "BLAKE2s compression",
        (input(|| "h", h), input(|| "m", block), input(|| "t", bytes)),
        |compression, (h, block, bytes)| {
            let mut tail: [Blake2sWord; DIGEST_WORDS] = constant_words(array::from_fn(iv))?;
            tail[4] = tail[4].xor(&bytes)?;
            if last {
                tail[6] = Word::constant(iv(6) ^ u64::from(u32::MAX))?;
            }
            let mut state: [Blake2sWord; BLOCK_WORDS] = array::from_fn(|i| {
                if i < DIGEST_WORDS {
                    h[i].clone()
                } else {
                    tail[i - DIGEST_WORDS].clone()
                }
            });
            for scheduled in &SIGMA[..ROUNDS] {
                let scheduled = scheduled.map(|word| block[word].clone());
                state = compression.nest(
                    "BLAKE2s round",
                    (input(|| "v", state), input(|| "scheduled m", &scheduled)),
                    |round, (mut state, scheduled)| {
                        for (positions, [x, y]) in
                            MIX_COLUMNS.into_iter().zip(scheduled.as_chunks::<2>().0)
                        {
                            mix(round, &mut state, positions, x, y, ROTATIONS)?;
                        }
                        Ok(output(|| "v'", state))
                    },
                )?;
            }
            let next: [Blake2sWord; DIGEST_WORDS] =
                try_words(|i| h[i].xor(&state[i])?.xor(&state[i + DIGEST_WORDS]))?;
            Ok(output(|| "h'", next))
        },
    )
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{BinaryCircuitBuilder, BitOrder, WordAdditions};

    use super::*;

    const SALT: [u8; blake2s_simd::SALTBYTES] = [0xff, 0, 0, 0, 0x67, 0x45, 0x23, 0x81];
    const PERSONALIZATION: &[u8; PERSONALIZATION_BYTES] = b"testTree";

    fn bits(bytes: &[u8]) -> Vec<bool> {
        bytes
            .iter()
            .flat_map(|&byte| (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0))
            .collect()
    }

    /// Splits the words of the first bytes of `bytes` from the bytes after them.
    fn split_words<const N: usize>(bytes: &ByteString) -> ([Blake2sWord; N], ByteString) {
        let words = bytes.get(0..N * WORD_BYTES).unwrap();
        let words = words.to_words(ByteOrder::LittleEndian).unwrap();
        let rest = bytes.get(N * WORD_BYTES..bytes.len()).unwrap();
        (words.try_into().unwrap(), rest)
    }

    /// The digest that `hash` builds from the bytes `inputs`, in a segment with
    /// `word_additions`.
    fn digest(
        inputs: &[u8],
        word_additions: WordAdditions,
        hash: impl FnOnce(&mut Segment<'_>, &ByteString) -> [Blake2sWord; DIGEST_WORDS],
    ) -> Vec<bool> {
        let inputs = bits(inputs);
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(0, word_additions);
        let wires: Vec<_> = inputs.iter().map(|_| builder.input().unwrap()).collect();
        let order = BitOrder::LeastSignificantFirst;
        let bytes = ByteString::from_bits(&wires, order).unwrap();
        let digest = hash(&mut Segment::new(&mut builder), &bytes);
        let digest = ByteString::from_words(&digest, ByteOrder::LittleEndian).unwrap();
        let start = builder.bit_count();
        for bit in digest.to_bits(order).iter() {
            builder.assign(bit.clone(), None).unwrap();
        }
        let slots = start..builder.bit_count();
        builder.build().evaluate(&inputs).unwrap()[slots].to_vec()
    }

    /// The bits of the native digest of `message` under [`SALT`] and [`PERSONALIZATION`].
    fn native(message: &[u8]) -> Vec<bool> {
        let hash = blake2s_simd::Params::new()
            .hash_length(DIGEST_BYTES)
            .salt(&SALT)
            .personal(PERSONALIZATION)
            .hash(message);
        bits(hash.as_bytes())
    }

    #[test]
    fn a_salted_hash_matches_native_at_block_boundaries() {
        let all = WordAdditions {
            two_operand: usize::MAX,
            three_operand: usize::MAX,
        };
        for length in [0, 11, BLOCK_BYTES, BLOCK_BYTES + 1, 2 * BLOCK_BYTES + 5] {
            let message: Vec<u8> = (0..length).map(|i| (i * 31 + 5) as u8).collect();
            for additions in [WordAdditions::default(), all] {
                let actual = digest(
                    &[&SALT[..], &message].concat(),
                    additions,
                    |segment, bytes| {
                        let (salt, message) = split_words(bytes);
                        let personal = personalization(PERSONALIZATION);
                        salted_hash(segment, &salt, &personal, &message).unwrap()
                    },
                );
                assert_eq!(actual, native(&message), "{length}");
            }
        }
    }

    #[test]
    fn an_unsalted_hash_takes_its_personalization_from_wires() {
        let message: Vec<u8> = (0..BLOCK_BYTES).map(|i| (i * 31 + 5) as u8).collect();
        for personal in [b"Zcashivk", b"Zcash_nf"] {
            let inputs = [&personal[..], &message].concat();
            let actual = digest(&inputs, WordAdditions::default(), |segment, bytes| {
                let (personal, message) = split_words(bytes);
                hash(segment, &personal, &message).unwrap()
            });
            let expected = blake2s_simd::Params::new()
                .personal(personal)
                .hash(&message);
            assert_eq!(actual, bits(expected.as_bytes()));
        }
    }

    #[test]
    fn a_block_hashes_the_length_that_its_wire_gives() {
        for length in [DIGEST_BYTES, BLOCK_BYTES] {
            let mut block = [0u8; BLOCK_BYTES];
            for (i, byte) in block[..length].iter_mut().enumerate() {
                *byte = (i as u8).wrapping_mul(7) | 1;
            }
            let inputs = [&SALT[..], &block, &(length as u32).to_le_bytes()].concat();
            let actual = digest(&inputs, WordAdditions::default(), |segment, bytes| {
                let (salt, rest) = split_words(bytes);
                let (block, rest) = split_words(&rest);
                let ([length], _) = split_words(&rest);
                let personal = personalization(PERSONALIZATION);
                salted_hash_block(segment, &salt, &personal, &block, &length).unwrap()
            });
            assert_eq!(actual, native(&block[..length]), "{length}");
        }
    }
}
