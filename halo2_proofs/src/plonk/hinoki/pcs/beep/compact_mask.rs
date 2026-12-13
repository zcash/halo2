//! Experimental lane-aware masking for the compact BEEP profile.
//!
//! The public mixer adds a scaled pad to each data word. Its anchor holds
//! the same pad, so assigning a matching coefficient at the anchor preserves
//! the opening. The lane rule covers the tested Boolean fold schedules.
//! Joint hiding for the full Fiat–Shamir transcript remains an open argument.

use super::{witness_masking, Hash, F};

pub(super) const PAD_WORDS: usize = 2048;

pub(super) struct Layout {
    pub(super) active: usize,
    pub(super) words: usize,
    pub(super) final_lanes: usize,
}

impl Layout {
    /// Select distinct pads within each lane and exclude pads in that lane.
    fn visit(&self, seed: &Hash, mut mix: impl FnMut(usize, usize, F)) -> Option<()> {
        let start = self.words.checked_sub(self.active)?;
        if start < PAD_WORDS {
            return None;
        }
        let mut hash = blake3::Hasher::new_derive_key("Halo2 BEEP compact mixer v1");
        hash.update(seed);
        let mut stream = hash.finalize_xof();
        let mut available = Vec::with_capacity(PAD_WORDS);
        for lane in 0..self.final_lanes {
            available.clear();
            available.extend((0..PAD_WORDS).filter(|i| i % self.final_lanes != lane));
            let first =
                start + (lane + self.final_lanes - start % self.final_lanes) % self.final_lanes;
            for (i, pos) in (first..self.words).step_by(self.final_lanes).enumerate() {
                let remaining = available.len().checked_sub(i).filter(|&n| n > 0)?;
                let mut bytes = [0; 8];
                stream.fill(&mut bytes);
                let j = i + (u64::from_le_bytes(bytes) % remaining as u64) as usize;
                available.swap(i, j);
                let scale = loop {
                    let mut bytes = [0; size_of::<F>()];
                    stream.fill(&mut bytes);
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
        let mut message = witness_masking::fields(PAD_WORDS)?;
        message.resize(self.words, F::ZERO);
        let start = self.words - self.active;
        self.visit(seed, |pos, pad, scale| {
            message[pos] = data[pos - start] + scale * message[pad];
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
            result[pad] += scale * weights[pos - start]
        })?;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::hinoki::binary_field::dot;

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
}
