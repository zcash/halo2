//! The one-block BLAKE3 derive-key function over binary wires.

use core::array;

use halo2_proofs::plonk::hinoki::{BinaryCircuitBuilder, BinaryWire};

use crate::{
    blake2b::MIX_COLUMNS,
    utilities::binary_arx::{commit_word, constant_word, mix, xor_rotated_right, Word},
};

use super::{
    BLOCK_WORDS, CHUNK_END, CHUNK_START, CV_WORDS, DERIVE_KEY_MATERIAL, IV, PERMUTATION, ROOT,
    ROTATIONS, ROUNDS, WORD_BITS,
};

/// Hash one full block of material under a BLAKE3 derive-key context.
///
/// The block is sixteen 32-bit words in message order, with bits least
/// significant first within each word. The eight output words are in digest
/// order with contiguous committed bits in the same bit order.
///
/// # Errors
///
/// Returns an error for wires from a different builder or if the builder
/// reaches its capacity.
pub fn derive_key_block(
    circuit: &mut BinaryCircuitBuilder,
    context: &str,
    block: &[[BinaryWire; WORD_BITS]; BLOCK_WORDS],
) -> Result<[[BinaryWire; WORD_BITS]; CV_WORDS], &'static str> {
    if circuit.folds_constants() {
        for wire in block.iter().flatten() {
            circuit.validate(wire)?;
        }
    }
    let key = ::blake3::hazmat::hash_derive_key_context(context);
    let key_words = key.as_chunks::<{ size_of::<u32>() }>().0;
    let mut state: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|i| {
        let word = if i < CV_WORDS {
            u32::from_le_bytes(key_words[i])
        } else if i < CV_WORDS + IV.len() {
            IV[i - CV_WORDS]
        } else {
            // Counter low and high, byte length, and flags.
            let parameters = [
                0,
                0,
                ::blake3::BLOCK_LEN as u32,
                CHUNK_START | CHUNK_END | ROOT | DERIVE_KEY_MATERIAL,
            ];
            parameters[i - CV_WORDS - IV.len()]
        };
        constant_word(u64::from(word))
    });
    let mut schedule: [usize; BLOCK_WORDS] = array::from_fn(|i| i);
    for _ in 0..ROUNDS {
        for (positions, [x, y]) in MIX_COLUMNS.into_iter().zip(schedule.as_chunks::<2>().0) {
            mix(
                circuit, &mut state, positions, &block[*x], &block[*y], ROTATIONS,
            )?;
        }
        schedule = PERMUTATION.map(|i| schedule[i]);
    }

    let mut digest = array::from_fn(|_| constant_word(0));
    for (i, word) in digest.iter_mut().enumerate() {
        *word = commit_word(
            circuit,
            xor_rotated_right(&state[i], &state[i + CV_WORDS], 0)?,
        )?;
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_additions_match_native_blake3() {
        const CONTEXT: &str = "halo2 word-addition BLAKE3 test";
        let material: [u8; ::blake3::BLOCK_LEN] = array::from_fn(|i| (i as u8).wrapping_mul(7));
        let input = material
            .iter()
            .flat_map(|&byte| (0..u8::BITS).map(move |i| (byte >> i) & 1 != 0));
        let mut builder = BinaryCircuitBuilder::new()
            .with_constant_folding()
            .with_word_additions(usize::MAX, usize::MAX);
        let block = array::from_fn(|_| array::from_fn(|_| builder.input().unwrap()));
        let digest = derive_key_block(&mut builder, CONTEXT, &block).unwrap();
        let output: Vec<_> = digest
            .iter()
            .flatten()
            .map(|bit| builder.wire_index(bit).unwrap())
            .collect();
        let bits = builder
            .build()
            .evaluate(&input.collect::<Vec<_>>())
            .unwrap();
        let actual: Vec<_> = output
            .chunks_exact(u8::BITS as usize)
            .map(|slots| {
                slots
                    .iter()
                    .enumerate()
                    .fold(0u8, |value, (i, &slot)| value | (u8::from(bits[slot]) << i))
            })
            .collect();
        assert_eq!(actual, ::blake3::derive_key(CONTEXT, &material));
    }
}
