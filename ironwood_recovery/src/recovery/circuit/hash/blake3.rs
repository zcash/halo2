//! BLAKE3 derive-key constraints for recovery keys and the legacy Merkle path.

use alloc::vec::Vec;

use crate::recovery::{node_context, RecoveryPath, DEPTH, LEAF_BYTES, LEAF_CONTEXT};

use super::{Cell, Hasher, Word, MIX_COLUMNS, NIBBLES_PER_BYTE, NIBBLE_BITS};
use halo2_proofs::{circuit::Value, plonk::Error};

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

    /// Hash the constrained cmx/rho encoding along a private legacy path.
    pub(in crate::recovery::circuit) fn legacy_root(
        &mut self,
        leaf: &[Cell],
        path: Value<&RecoveryPath>,
    ) -> Result<Vec<Cell>, Error> {
        assert_eq!(leaf.len(), LEAF_BYTES * NIBBLES_PER_BYTE);
        let mut hash = self.blake3(LEAF_CONTEXT, leaf)?;
        for level in 0..DEPTH {
            let sibling = path.map(|path| path.siblings[level]).transpose_array();
            let sibling = self.assign_preimage(&sibling)?;
            let bit = path.map(|path| (path.position >> level) & 1 == 1);
            let (left, right) = self.merkle_children(&hash, &sibling, bit)?;
            // The level is in the context, and the children fill one block.
            hash = self.blake3(&node_context(level), &[left, right].concat())?;
        }
        hash.as_chunks::<WORD_NIBBLES>()
            .0
            .iter()
            .map(|word| self.pack(word))
            .collect()
    }

    /// Order private children according to a single private position bit.
    pub(super) fn merkle_children(
        &mut self,
        digest: &[Cell],
        sibling: &[Cell],
        direction: Value<bool>,
    ) -> Result<(Vec<Cell>, Vec<Cell>), Error> {
        assert_eq!(digest.len(), sibling.len());
        let bit = self.region.assign_advice(
            || "position bit",
            self.config.carry,
            self.row,
            || direction.map(|b| super::Fp::from(u64::from(b))),
        )?;
        self.row += 1;
        let mut left = Vec::with_capacity(digest.len());
        let mut right = Vec::with_capacity(digest.len());
        for (a, b) in digest.iter().zip(sibling) {
            let row = self.row;
            self.config.swap.enable(self.region, row)?;
            bit.copy_advice(|| "direction", self.region, self.config.carry, row)?;
            a.copy_advice(|| "digest", self.region, self.config.left, row)?;
            b.copy_advice(|| "sibling", self.region, self.config.right, row)?;
            let values = a.value().zip(b.value()).zip(direction);
            left.push(self.region.assign_advice(
                || "left child",
                self.config.nibble,
                row,
                || values.map(|((a, b), right)| if right { *b } else { *a }),
            )?);
            right.push(self.region.assign_advice(
                || "right child",
                self.config.rotated,
                row,
                || values.map(|((a, b), right)| if right { *a } else { *b }),
            )?);
            self.row += 1;
        }
        Ok((left, right))
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use std::time::Instant;

    use crate::recovery::{LegacyLeaf, RecoveryTree};
    use halo2_proofs::{
        circuit::{Layouter, SimpleFloorPlanner},
        dev::MockProver,
        plonk::{Circuit, ConstraintSystem},
    };
    use orchard::{builder::testing::arb_spendable_note, value::NoteValue, NoteVersion};

    use super::{
        super::{Fp, HashConfig},
        *,
    };
    use proptest::{
        strategy::{Strategy, ValueTree},
        test_runner::TestRunner,
    };

    struct Membership {
        leaf: Value<LegacyLeaf>,
        path: Value<RecoveryPath>,
    }

    impl Circuit<Fp> for Membership {
        type Config = HashConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                leaf: Value::unknown(),
                path: Value::unknown(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> HashConfig {
            HashConfig::configure(meta)
        }

        fn synthesize(
            &self,
            config: HashConfig,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            config.load_table(&mut layouter)?;
            let root = layouter.assign_region(
                || "private rehashed legacy path",
                |mut region| {
                    let mut hasher = Hasher::new(&config, &mut region)?;
                    let leaf_bytes = self.leaf.map(|leaf| {
                        [leaf.cmx.to_bytes(), leaf.rho.to_bytes()]
                            .into_iter()
                            .flatten()
                            .collect::<alloc::vec::Vec<_>>()
                    });
                    let leaf_bytes = leaf_bytes.transpose_vec(LEAF_BYTES);
                    let leaf = hasher.assign_preimage(&leaf_bytes)?;
                    hasher.legacy_root(&leaf, self.path.as_ref())
                },
            )?;
            for (index, word) in root.iter().enumerate() {
                layouter.constrain_instance(word.cell(), config.instance, index)?;
            }
            Ok(())
        }
    }

    // 32 levels of one BLAKE3 compression each and one leaf compression.
    const ROW_LOG: u32 = 18;
    const NOTE_VALUE: u64 = 9;

    #[test]
    fn checks_private_depth_32_path_against_the_recovery_root() {
        let (_, note, _, _) = arb_spendable_note(NoteValue::from_raw(NOTE_VALUE), NoteVersion::V3)
            .new_tree(&mut TestRunner::deterministic())
            .unwrap()
            .current();
        let note_leaf = LegacyLeaf::from(&note);
        // Spend the second position so the circuit executes the right-child case.
        let tree = RecoveryTree::build([note_leaf, note_leaf]).unwrap();
        let membership = Membership {
            leaf: Value::known(note_leaf),
            path: Value::known(tree.path(1).unwrap()),
        };
        let root = tree
            .anchor()
            .root
            .as_chunks::<{ size_of::<u32>() }>()
            .0
            .iter()
            .map(|bytes| Fp::from(u64::from(u32::from_le_bytes(*bytes))))
            .collect::<Vec<_>>();
        let start = Instant::now();
        let prover = MockProver::run(ROW_LOG, &membership, vec![root.clone()]).unwrap();
        let synthesis = start.elapsed();
        let start = Instant::now();
        prover.assert_satisfied();
        let validation = start.elapsed();
        std::println!("legacy path synthesis {synthesis:?}, constraint validation {validation:?}");
        drop(prover);

        let mut wrong_root = root;
        wrong_root[0] += Fp::from(1);
        let prover = MockProver::run(ROW_LOG, &membership, vec![wrong_root]).unwrap();
        assert!(prover.verify().is_err());
    }
}
