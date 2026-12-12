// A copy of halo2_gadgets at f8f290d6 (the BLAKE2b parameters of blake2b.rs and
// the function hash of blake2b/binary.rs), typed on plonk::bitz. See mod.rs.

use core::array;

use halo2_proofs::plonk::bitz::{BinaryCircuitBuilder, BinaryWire};

use super::{commit_word, constant_word, mix, try_word, Word};

const WORD_BYTES: usize = std::mem::size_of::<u64>();

/// BLAKE2b parameters from RFC 7693, Sections 2.1, 2.6 and 2.7.
const IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
pub(crate) const MIX_COLUMNS: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
];
const ROUNDS: usize = 12;
const BLAKE2B_ROTATIONS: [usize; 4] = [32, 24, 16, 63];
const BLOCK_WORDS: usize = 16;
const BLOCK_BYTES: usize = BLOCK_WORDS * WORD_BYTES;
/// The number of 64-bit words in a BLAKE2b-512 digest.
pub const DIGEST_WORDS: usize = IV.len();
const PARAMETER_WORD: u64 = 0x0101_0040; // Fanout 1, depth 1, no key, 64-byte digest.
/// The personalization fills the last two words of the parameter block.
pub const PERSONALIZATION_BYTES: usize = 2 * WORD_BYTES;

fn initial_state(personalization: &[u8; PERSONALIZATION_BYTES]) -> [u64; DIGEST_WORDS] {
    let mut initial = IV;
    initial[0] ^= PARAMETER_WORD;
    for (word, personal) in initial[6..]
        .iter_mut()
        .zip(personalization.as_chunks::<WORD_BYTES>().0)
    {
        *word ^= u64::from_le_bytes(*personal);
    }
    initial
}

fn compression_iv(bytes: usize, last: bool) -> [u64; DIGEST_WORDS] {
    let mut iv = IV;
    iv[4] ^= bytes as u64;
    if last {
        iv[6] = !iv[6];
    }
    iv
}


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
    if !message.len().is_multiple_of(u8::BITS as usize) {
        return Err("BLAKE2b input must contain whole bytes");
    }

    if circuit.folds_constants() {
        for wire in message {
            circuit.validate(wire)?;
        }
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
            *word = try_word(|bit| {
                word[bit]
                    .clone()
                    .xor(&state[i][bit])?
                    .xor(&state[i + DIGEST_WORDS][bit])
            })?;
        }
    }
    let mut digest = array::from_fn(|_| constant_word(0));
    for (output, word) in digest.iter_mut().zip(h) {
        *output = commit_word(circuit, word)?;
    }
    Ok(digest)
}

