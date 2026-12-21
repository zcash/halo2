//! Lane-aware witness masking for the compact BEEP profile.
//!
//! The public mixer adds a scaled pad to each data word. Its anchor holds
//! the same pad, so assigning a matching coefficient at the anchor preserves
//! the opening. The lane rule covers the tested Boolean fold schedules.
//! Joint hiding for the full Fiat–Shamir transcript remains an open argument.
//!
//! The mixer covers whole final-fold blocks. The final message sends one
//! combination of each block, and the row at the zero point opens the first
//! pad of every lane. A data word alone in its block would rest on a single
//! pad, so the words below the first data word in its block are mixed too.

use super::{random_fields, Hash, F};
use std::io::{BufReader, Read};

pub(super) const PAD_WORDS: usize = 2048;

pub(super) struct Layout {
    pub(super) active: usize,
    pub(super) words: usize,
    pub(super) final_lanes: usize,
}

impl Layout {
    /// Select distinct pads within each lane and exclude pads in that lane.
    /// Mixing starts at the block boundary at or below the first data word.
    fn visit(&self, seed: &Hash, mut mix: impl FnMut(usize, usize, F)) -> Option<()> {
        let start = self.words.checked_sub(self.active)?;
        let first_block = start - start % self.final_lanes;
        if first_block < PAD_WORDS {
            return None;
        }
        let mut hash = blake3::Hasher::new_derive_key("Halo2 BEEP compact mixer v1");
        hash.update(seed);
        // Read the same byte stream in large chunks so the XOF can fill multiple
        // blocks at once. Keep any unused bytes across lanes and scale retries.
        let mut stream = BufReader::new(hash.finalize_xof());
        let mut available = Vec::with_capacity(PAD_WORDS);
        for lane in 0..self.final_lanes {
            available.clear();
            available.extend((0..PAD_WORDS).filter(|i| i % self.final_lanes != lane));
            let first = first_block + lane;
            for (i, pos) in (first..self.words).step_by(self.final_lanes).enumerate() {
                let remaining = available.len().checked_sub(i).filter(|&n| n > 0)?;
                let mut bytes = [0; 8];
                stream.read_exact(&mut bytes).ok()?;
                let j = i + (u64::from_le_bytes(bytes) % remaining as u64) as usize;
                available.swap(i, j);
                let scale = loop {
                    let mut bytes = [0; size_of::<F>()];
                    stream.read_exact(&mut bytes).ok()?;
                    let scale = F::from_bytes(bytes);
                    if scale != F::ZERO {
                        break scale;
                    }
                };
                mix(pos, available[i], scale);
            }
        }
        Some(())
    }

    pub(super) fn mask(&self, words: &[F], seed: &Hash) -> Option<Vec<F>> {
        let (data, unused) = words.split_at_checked(self.active)?;
        if unused.iter().any(|&word| word != F::ZERO) {
            return None;
        }
        let mut message = random_fields(PAD_WORDS)?;
        message.resize(self.words, F::ZERO);
        let start = self.words - self.active;
        self.visit(seed, |pos, pad, scale| {
            // Words below `start` complete a block and hold no data.
            let word = pos.checked_sub(start).map_or(F::ZERO, |i| data[i]);
            message[pos] = word + scale * message[pad];
        })?;
        Some(message)
    }

    pub(super) fn extend_weights(&self, weights: &[F], seed: &Hash) -> Option<Vec<F>> {
        let (weights, unused) = weights.split_at_checked(self.active)?;
        if unused.iter().any(|&weight| weight != F::ZERO) {
            return None;
        }
        let start = self.words - self.active;
        let mut result = vec![F::ZERO; self.words];
        result[start..].copy_from_slice(weights);
        self.visit(seed, |pos, pad, scale| {
            if let Some(i) = pos.checked_sub(start) {
                result[pad] += scale * weights[i];
            }
        })?;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::hinoki::binary_field::dot;

    #[test]
    fn buffered_mixer_matches_the_unbuffered_stream() {
        let layout = Layout {
            active: 5761,
            words: 8192,
            final_lanes: 128,
        };
        let seed = [7; 32];
        let mut visits = Vec::new();
        layout
            .visit(&seed, |pos, pad, scale| visits.push((pos, pad, scale)))
            .unwrap();

        // Replay the original small reads independently of the buffered
        // visitor. Each lane ends partway through a buffer for this layout.
        let mut hash = blake3::Hasher::new_derive_key("Halo2 BEEP compact mixer v1");
        hash.update(&seed);
        let mut stream = hash.finalize_xof();
        let mut visits = visits.into_iter();
        let first_block = (layout.words - layout.active) / layout.final_lanes;
        for lane in 0..layout.final_lanes {
            let mut pads: Vec<_> = (0..PAD_WORDS)
                .filter(|i| i % layout.final_lanes != lane)
                .collect();
            for (i, block) in (first_block..layout.words / layout.final_lanes).enumerate() {
                let pos = block * layout.final_lanes + lane;
                let mut index = [0; 8];
                stream.fill(&mut index);
                let offset = u64::from_le_bytes(index) % (pads.len() - i) as u64;
                pads.swap(i, i + offset as usize);
                let mut bytes = [0; 16];
                stream.fill(&mut bytes);
                let scale = F::from_bytes(bytes);
                assert_ne!(scale, F::ZERO, "the fixed seed requires no retries");
                assert_eq!(visits.next(), Some((pos, pads[i], scale)), "word {pos}");
            }
        }
        assert_eq!(visits.next(), None);
    }

    #[test]
    fn reweights_the_opening_and_assigns_distinct_unrevealed_pads() {
        let layout = Layout {
            active: 5500,
            words: 8192,
            final_lanes: 256,
        };
        let seed = [42; 32];
        let mut seen = vec![vec![false; PAD_WORDS]; layout.final_lanes];
        layout
            .visit(&seed, |pos, pad, scale| {
                let lane = pos % layout.final_lanes;
                assert_ne!(pad % layout.final_lanes, lane);
                assert_ne!(scale, F::ZERO);
                assert!(!std::mem::replace(&mut seen[lane][pad], true));
            })
            .unwrap();
        let values: Vec<_> = (0..layout.active)
            .map(|i| F::from_bits(72 + 891 * i as u128))
            .collect();
        let weights: Vec<_> = (0..layout.active)
            .map(|i| F::from_bits(33 + 19 * i as u128))
            .collect();
        let message = layout.mask(&values, &seed).unwrap();
        let physical = layout.extend_weights(&weights, &seed).unwrap();
        assert_eq!(dot(&physical, &message), dot(&weights, &values));
    }

    #[test]
    fn mixes_every_word_of_the_first_occupied_block() {
        // The first data word is the last word of its block.
        let layout = Layout {
            active: 5761,
            words: 8192,
            final_lanes: 128,
        };
        let start = layout.words - layout.active;
        let first_block = start - start % layout.final_lanes;
        assert_eq!(start, first_block + layout.final_lanes - 1);
        assert!(first_block > PAD_WORDS);

        let seed = [7; 32];
        let mut mixed = vec![false; layout.words];
        layout
            .visit(&seed, |pos, _, _| {
                assert!(!std::mem::replace(&mut mixed[pos], true));
            })
            .unwrap();
        for (pos, &mixed) in mixed.iter().enumerate() {
            assert_eq!(mixed, pos >= first_block);
        }

        let values: Vec<_> = (0..layout.active)
            .map(|i| F::from_bits(5 + 77 * i as u128))
            .collect();
        let weights: Vec<_> = (0..layout.active)
            .map(|i| F::from_bits(9 + 31 * i as u128))
            .collect();
        let message = layout.mask(&values, &seed).unwrap();
        let physical = layout.extend_weights(&weights, &seed).unwrap();
        // The added words hold a scaled pad and carry no opening weight.
        layout
            .visit(&seed, |pos, pad, scale| {
                if pos < start {
                    assert_eq!(message[pos], scale * message[pad]);
                    assert_eq!(physical[pos], F::ZERO);
                }
            })
            .unwrap();
        assert!(message[PAD_WORDS..first_block]
            .iter()
            .all(|&word| word == F::ZERO));
        assert_eq!(dot(&physical, &message), dot(&weights, &values));
    }
}
