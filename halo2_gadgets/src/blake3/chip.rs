//! A single-chunk BLAKE3 derive-key gadget over Pallas.

use crate::blake2b::chip::{
    Blake2bHasher, CheckedNibble, Word, MIX_COLUMNS, NIBBLES_PER_BYTE, NIBBLE_BITS,
};
use halo2_proofs::plonk::Error;

#[cfg(feature = "unstable-binary-circuits")]
#[cfg_attr(docsrs, doc(cfg(feature = "unstable-binary-circuits")))]
pub mod binary;

const WORD_BITS: usize = u32::BITS as usize;
const WORD_NIBBLES: usize = WORD_BITS / NIBBLE_BITS;
const CV_WORDS: usize = 8;
const BLOCK_WORDS: usize = 2 * CV_WORDS;
const BLOCK_NIBBLES: usize = BLOCK_WORDS * WORD_NIBBLES;
const IV: [u32; 4] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a];
const ROTATIONS: [usize; 4] = [16, 12, 8, 7];
const PERMUTATION: [usize; BLOCK_WORDS] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const ROUNDS: usize = 7;
const CHUNK_START: u32 = 1 << 0;
const CHUNK_END: u32 = 1 << 1;
const ROOT: u32 = 1 << 3;
const DERIVE_KEY_MATERIAL: u32 = 1 << 6;

/// Number of nibbles in a 32-byte BLAKE3 digest.
pub const DIGEST_NIBBLES: usize = CV_WORDS * WORD_NIBBLES;

/// Constrain the BLAKE3 derive-key output for a nonempty input of at most one chunk.
/// The input and output are in least-significant-nibble-first order within a byte.
pub fn derive_key(
    hasher: &mut Blake2bHasher<'_, '_>,
    context: &str,
    input: &[CheckedNibble],
) -> Result<[CheckedNibble; DIGEST_NIBBLES], Error> {
    if input.is_empty()
        || !input.len().is_multiple_of(NIBBLES_PER_BYTE)
        || input.len() / NIBBLES_PER_BYTE > ::blake3::CHUNK_LEN
    {
        return Err(Error::Synthesis);
    }
    let zero = hasher.constant_word::<WORD_NIBBLES>(0)[0].clone();
    let key = ::blake3::hazmat::hash_derive_key_context(context);
    let mut cv: Vec<Word<WORD_NIBBLES>> = key
        .as_chunks::<{ size_of::<u32>() }>()
        .0
        .iter()
        .map(|chunk| hasher.constant_word(u64::from(u32::from_le_bytes(*chunk))))
        .collect();

    let last = input.len().div_ceil(BLOCK_NIBBLES) - 1;
    for (index, chunk) in input.chunks(BLOCK_NIBBLES).enumerate() {
        let mut message: Vec<_> = chunk.iter().map(|nibble| nibble.0.clone()).collect();
        message.resize(BLOCK_NIBBLES, zero.clone());
        let block = message.as_chunks::<WORD_NIBBLES>().0;
        let mut state = cv.clone();
        state.extend(IV.map(|word| hasher.constant_word(u64::from(word))));
        let mut flags = DERIVE_KEY_MATERIAL;
        if index == 0 {
            flags |= CHUNK_START;
        }
        if index == last {
            flags |= CHUNK_END | ROOT;
        }
        state.extend(
            [0, 0, (chunk.len() / NIBBLES_PER_BYTE) as u32, flags]
                .map(|word| hasher.constant_word(u64::from(word))),
        );

        let mut schedule: [usize; BLOCK_WORDS] = core::array::from_fn(|word| word);
        for _ in 0..ROUNDS {
            for (positions, words) in MIX_COLUMNS.into_iter().zip(schedule.as_chunks::<2>().0) {
                hasher.mix(
                    &mut state,
                    positions,
                    &block[words[0]],
                    &block[words[1]],
                    ROTATIONS,
                )?;
            }
            schedule = PERMUTATION.map(|word| schedule[word]);
        }

        let next_cv = (0..CV_WORDS)
            .map(|word| hasher.xor_rotated_right(&state[word], &state[word + CV_WORDS], 0))
            .collect::<Result<Vec<_>, _>>()?;
        if index == last {
            return Ok(next_cv
                .into_iter()
                .flatten()
                .map(CheckedNibble)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap());
        }
        cv = next_cv;
    }
    unreachable!("single nonempty chunk always has a root block")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blake2b::chip::Blake2bConfig;
    use halo2_proofs::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        dev::MockProver,
        plonk::{Circuit, Column, ConstraintSystem, Instance},
    };
    use pasta_curves::pallas::Base;

    const CONTEXT: &str = "Halo2 BLAKE3 gadget test";
    const ROW_LOG: u32 = 14;

    struct Hash(Vec<Value<u8>>);

    impl Circuit<Base> for Hash {
        type Config = (Blake2bConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(vec![Value::unknown(); self.0.len()])
        }

        fn configure(meta: &mut ConstraintSystem<Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let digest = meta.instance_column();
            meta.enable_equality(digest);
            (Blake2bConfig::configure(meta), digest)
        }

        fn synthesize(
            &self,
            (config, instance): Self::Config,
            mut layouter: impl Layouter<Base>,
        ) -> Result<(), Error> {
            config.load_table(&mut layouter)?;
            let digest = layouter.assign_region(
                || "BLAKE3 derive key",
                |mut region| {
                    let mut hasher = Blake2bHasher::new(&config, &mut region)?;
                    let input = hasher.assign_preimage(&self.0)?;
                    derive_key(&mut hasher, CONTEXT, &input)
                },
            )?;
            for (row, nibble) in digest.iter().enumerate() {
                layouter.constrain_instance(nibble.cell().cell(), instance, row)?;
            }
            Ok(())
        }
    }

    #[test]
    fn matches_blake3_for_full_and_partial_blocks() {
        // The exact block and a message with a partial final block exercise the
        // block length and root flags.
        let block_bytes = BLOCK_NIBBLES / NIBBLES_PER_BYTE;
        for len in [block_bytes, block_bytes + 1] {
            let message: Vec<_> = (0..len).map(|i| i as u8).collect();
            let circuit = Hash(message.iter().copied().map(Value::known).collect());
            let hash = ::blake3::derive_key(CONTEXT, &message);
            let public = hash
                .into_iter()
                .flat_map(|byte| [byte & 0xf, byte >> NIBBLE_BITS])
                .map(|nibble| Base::from(u64::from(nibble)))
                .collect();
            MockProver::run(ROW_LOG, &circuit, vec![public])
                .unwrap()
                .assert_satisfied();
        }
    }
}
