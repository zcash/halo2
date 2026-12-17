//! The one-block BLAKE3 derive-key function over the bits of a segment.

use core::array;

use halo2_proofs::{
    circuit::binary::{input, output, BinaryWire, Segment},
    plonk::Error,
};

use crate::{
    blake2b::MIX_COLUMNS,
    utilities::binary_arx::{constant_word, mix, xor_rotated_right, Word},
};

use super::{
    BLOCK_WORDS, CHUNK_END, CHUNK_START, CV_WORDS, DERIVE_KEY_MATERIAL, IV, PERMUTATION, ROOT,
    ROTATIONS, ROUNDS, WORD_BITS,
};

/// The number of additions of three words that [`derive_key_block`] builds: two in
/// each mix of each round.
pub const THREE_OPERAND_ADDITIONS: usize = ROUNDS * MIX_COLUMNS.len() * 2;

/// Hash one full block of material under a BLAKE3 derive-key context.
///
/// The block is sixteen 32-bit words in message order, with bits least
/// significant first within each word. The eight output words are in digest
/// order, in the same bit order. The hash names the block `m` and the digest
/// `h`, as the BLAKE3 specification does.
///
/// # Errors
///
/// Returns an error for bits of a different binary circuit.
pub fn derive_key_block(
    segment: &mut Segment<'_>,
    context: &str,
    block: &[[BinaryWire; WORD_BITS]; BLOCK_WORDS],
) -> Result<[[BinaryWire; WORD_BITS]; CV_WORDS], Error> {
    segment.nest(
        "BLAKE3 derive-key block",
        input(|| "m", block),
        |hash, block| {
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
                let scheduled = schedule.map(|word| block[word].clone());
                state = hash.nest(
                    "BLAKE3 round",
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
                schedule = PERMUTATION.map(|i| schedule[i]);
            }

            let digest = hash.nest(
                "BLAKE3 chaining value",
                input(|| "v", &state),
                |_, state| {
                    let mut digest: [Word<WORD_BITS>; CV_WORDS] =
                        array::from_fn(|_| constant_word(0));
                    for (i, word) in digest.iter_mut().enumerate() {
                        *word = xor_rotated_right(&state[i], &state[i + CV_WORDS], 0)?;
                    }
                    Ok(output(|| "h", digest))
                },
            )?;
            Ok(output(|| "h", digest))
        },
    )
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{BinaryCircuitBuilder, SegmentOutput, WordAdditions};

    use super::*;

    #[test]
    fn matches_native_blake3_with_and_without_word_additions() {
        const CONTEXT: &str = "halo2 word-addition BLAKE3 test";
        let material: [u8; ::blake3::BLOCK_LEN] = array::from_fn(|i| (i as u8).wrapping_mul(7));
        let input: Vec<_> = material
            .iter()
            .flat_map(|&byte| (0..u8::BITS).map(move |i| (byte >> i) & 1 != 0))
            .collect();
        for word_additions in [
            WordAdditions::default(),
            WordAdditions {
                two_operand: usize::MAX,
                three_operand: usize::MAX,
            },
        ] {
            let mut builder = BinaryCircuitBuilder::new();
            builder.open_segment(0, word_additions);
            let block = array::from_fn(|_| array::from_fn(|_| builder.input().unwrap()));
            let digest =
                derive_key_block(&mut Segment::new(&mut builder), CONTEXT, &block).unwrap();
            let digest: Vec<_> = digest.iter().flatten().cloned().collect();
            let output = builder
                .output_bits(&SegmentOutput::new(|| "digest".into(), &digest))
                .unwrap()
                .slots();
            let bits = builder.build().evaluate(&input).unwrap();
            let actual: Vec<_> = bits[output]
                .chunks_exact(u8::BITS as usize)
                .map(|byte| {
                    byte.iter()
                        .enumerate()
                        .fold(0u8, |value, (i, &bit)| value | (u8::from(bit) << i))
                })
                .collect();
            assert_eq!(actual, ::blake3::derive_key(CONTEXT, &material));
        }
    }
}
