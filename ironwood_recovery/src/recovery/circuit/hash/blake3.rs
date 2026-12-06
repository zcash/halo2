//! BLAKE3 derive-key constraints for recovery keys.

use alloc::vec::Vec;

use super::{Cell, Hasher, Word, MIX_COLUMNS, NIBBLES_PER_BYTE, NIBBLE_BITS};
use halo2_proofs::plonk::Error;

const WORD_BITS: usize = u32::BITS as usize;
pub(super) const WORD_NIBBLES: usize = WORD_BITS / NIBBLE_BITS;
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

impl Hasher<'_, '_> {
    /// Return the 32-byte derive-key output for one BLAKE3 chunk.
    pub(in crate::recovery::circuit) fn blake3(
        &mut self,
        context: &str,
        input: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        assert!(!input.is_empty());
        assert_eq!(input.len() % NIBBLES_PER_BYTE, 0);
        assert!(input.len() / NIBBLES_PER_BYTE <= ::blake3::CHUNK_LEN);
        let zero = self.constant::<WORD_NIBBLES>(0)[0].clone();
        let key = ::blake3::hazmat::hash_derive_key_context(context);
        let mut cv: Vec<Word<WORD_NIBBLES>> = key
            .as_chunks::<{ size_of::<u32>() }>()
            .0
            .iter()
            .map(|chunk| self.constant(u64::from(u32::from_le_bytes(*chunk))))
            .collect();

        let last = input.len().div_ceil(BLOCK_NIBBLES) - 1;
        for (index, chunk) in input.chunks(BLOCK_NIBBLES).enumerate() {
            let mut message = chunk.to_vec();
            message.resize(BLOCK_NIBBLES, zero.clone());
            let block = message.as_chunks::<WORD_NIBBLES>().0;
            let mut state = cv.clone();
            state.extend(IV.map(|word| self.constant(u64::from(word))));
            let mut flags = DERIVE_KEY_MATERIAL;
            if index == 0 {
                flags |= CHUNK_START;
            }
            if index == last {
                flags |= CHUNK_END | ROOT;
            }
            state.extend(
                [0, 0, (chunk.len() / NIBBLES_PER_BYTE) as u32, flags]
                    .map(|word| self.constant(u64::from(word))),
            );

            let mut schedule: [usize; BLOCK_WORDS] = core::array::from_fn(|word| word);
            for _ in 0..ROUNDS {
                for (positions, words) in MIX_COLUMNS.into_iter().zip(schedule.as_chunks::<2>().0) {
                    self.mix(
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
                .map(|word| self.xor_rotated_right(&state[word], &state[word + CV_WORDS], 0))
                .collect::<Result<Vec<_>, _>>()?;
            if index == last {
                return Ok(next_cv.into_iter().flatten().collect());
            }
            cv = next_cv;
        }
        unreachable!("single nonempty chunk always has a root block")
    }
}
