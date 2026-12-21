//! EXPERIMENT (sparse lift): run the Pallas bit sumcheck and the integer
//! folds on the blocks of the witness that a Pallas word covers.

use super::{batch, Exchange, Hash, Packed, Shape, SumClaimGf, Weights, F, PACKING_LOG};

/// EXPERIMENT (sparse lift): the blocks of the witness that the Pallas side reads.
///
/// The Pallas side reads the witness only through its slots. A block of
/// `1 << block_log` bits is live when a slot covers one of its bits. The
/// compact vector is the list of the live blocks, in witness order, then
/// zero bits. The Pallas bit sumcheck and the lift use the compact vector.
/// The commitment and the BEEP opening use the full witness.
pub(in crate::plonk::bitz) struct SparseLift {
    pub(super) block_log: usize,
    /// The live block numbers, in increasing order.
    pub(super) blocks: Vec<u32>,
    /// The grid of the lift. A row is a bit of a block. A column is a live block.
    pub(super) shape: Shape,
    pub(super) frame: Hash,
}

impl SparseLift {
    /// The measured time of the lift follows `rows * (columns + ROW_COST)`.
    /// The work that all columns of a row share costs about 32 columns.
    const ROW_COST: usize = 32;

    fn cost(rows_log: usize, columns_log: usize) -> usize {
        ((1 << columns_log) + Self::ROW_COST) << rows_log
    }

    /// Select the block size for the given slot intervals `(bit, width)`.
    /// `accept` tells if the profile can use a given lift grid.
    /// Return `None` when the estimated time of the lift on the compact
    /// vector is more than three quarters of its time on the full grid.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::plonk::bitz) fn new(
        shape: Shape,
        slots: impl Iterator<Item = (usize, usize)>,
        accept: impl Fn(Shape) -> bool,
    ) -> Option<Self> {
        Self::with_block_log(shape, slots, accept, None)
    }

    /// EXPERIMENT (deferred claims): `block_log` selects one block size, as
    /// the variable `HALO2_BITZ_SPARSE_BLOCK_LOG` does. The switch `lift<b>`
    /// of the profile gives it.
    pub(in crate::plonk::bitz) fn with_block_log(
        shape: Shape,
        slots: impl Iterator<Item = (usize, usize)>,
        accept: impl Fn(Shape) -> bool,
        block_log: Option<usize>,
    ) -> Option<Self> {
        let log = shape.log_bits();
        let mut live = vec![false; 1 << (log - PACKING_LOG)];
        for (bit, width) in slots {
            if width != 0 {
                let last = (bit + width - 1) >> PACKING_LOG;
                live.get_mut(bit >> PACKING_LOG..=last)?.fill(true);
            }
        }
        // A lift below this cost takes almost no time. Below it, prefer
        // large blocks, because each block adds three integers to the proof.
        let dense = Self::cost(shape.rows_log, shape.columns_log);
        let floor = dense / 64;
        let mut best: Option<(usize, usize, Vec<bool>)> = None;
        let trace = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
        // For measurements only: `HALO2_BITZ_SPARSE_BLOCK_LOG` selects one
        // block size and turns off the limits of the rule.
        let forced = block_log.or_else(|| {
            std::env::var("HALO2_BITZ_SPARSE_BLOCK_LOG")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
        });
        for block_log in PACKING_LOG..=shape.rows_log {
            let count = live.iter().filter(|&&block| block).count().max(1);
            let columns_log = count.next_power_of_two().ilog2() as usize;
            let cost = Self::cost(block_log, columns_log).max(floor);
            if trace {
                println!(
                    "sparse lift candidate block_log={block_log} blocks={count} cost={cost} dense={dense}"
                );
            }
            // The proof holds three integers for each column of the lift.
            // Do not use more than two times the columns of the grid.
            let allowed = match forced {
                Some(forced) => forced == block_log,
                None => {
                    columns_log <= shape.columns_log + 1
                        && best.as_ref().is_none_or(|(least, _, _)| cost <= *least)
                }
            };
            if allowed && Shape::new(block_log, columns_log).is_some_and(&accept) {
                best = Some((cost, block_log, live.clone()));
            }
            live = live.chunks(2).map(|pair| pair.contains(&true)).collect();
        }
        let (cost, block_log, live) = best?;
        let blocks: Vec<u32> = (0..live.len() as u32)
            .filter(|&block| live[block as usize])
            .collect();
        let columns_log = blocks.len().max(1).next_power_of_two().ilog2() as usize;
        if (forced.is_none() && 4 * cost > 3 * dense) || block_log + columns_log > log {
            return None;
        }
        let shape = Shape::new(block_log, columns_log)?;
        let mut hasher = blake3::Hasher::new_derive_key("zcash/halo2-bitz/sparse-lift/v1");
        hasher.update(&shape.frame());
        hasher.update(&(blocks.len() as u64).to_le_bytes());
        for block in &blocks {
            hasher.update(&block.to_le_bytes());
        }
        Some(Self {
            block_log,
            blocks,
            shape,
            frame: *hasher.finalize().as_bytes(),
        })
    }

    pub(in crate::plonk::bitz) fn shape(&self) -> Shape {
        self.shape
    }

    pub(in crate::plonk::bitz) fn blocks(&self) -> usize {
        self.blocks.len()
    }

    /// A digest of the block list. The transcripts absorb it.
    pub(in crate::plonk::bitz) fn frame(&self) -> &Hash {
        &self.frame
    }

    /// Give the position of a witness bit in the compact vector.
    /// Return `None` when the bit is not in a live block.
    pub(in crate::plonk::bitz) fn compact_bit(&self, bit: usize) -> Option<usize> {
        let block = u32::try_from(bit >> self.block_log).ok()?;
        let index = self.blocks.binary_search(&block).ok()?;
        Some((index << self.block_log) | (bit & ((1 << self.block_log) - 1)))
    }

    /// Copy the live blocks into a zero vector of `1 << log` bits.
    pub(in crate::plonk::bitz) fn compact(&self, witness: &Packed, log: usize) -> Packed {
        let words = 1usize << (self.block_log - u64::BITS.ilog2() as usize);
        let mut compact = Packed::new(1 << log);
        for (target, &block) in compact.words.chunks_exact_mut(words).zip(&self.blocks) {
            let start = block as usize * words;
            target.copy_from_slice(&witness.words[start..start + words]);
        }
        compact
    }

    /// Batch the lift's terminal claim with the binary claim. Then write the
    /// lift's weights as terms on the opening grid.
    pub(in crate::plonk::bitz) fn batch(
        &self,
        exchange: &mut Exchange<'_>,
        shape: Shape,
        mut arithmetic: SumClaimGf,
        binary: Option<SumClaimGf>,
    ) -> Option<SumClaimGf> {
        // The first term is on the lift grid. The private folds add terms
        // for the pad bits. These terms are on the opening grid.
        if arithmetic.terms.is_empty() {
            return None;
        }
        let (rows, columns) = arithmetic.terms.remove(0);
        if rows.len() != self.shape.rows() || columns.len() != self.shape.columns() {
            return None;
        }
        let mut claim = batch(exchange, arithmetic, binary);
        let lazy = self.embed(shape, &rows, &columns, &mut claim.terms);
        // EXPERIMENT (prover memory): the blocks in the column of a lazy
        // term go to the sums of the lazy rows, and to their second run.
        if !lazy.is_empty() {
            let rows_of = claim.lazy_rows()?;
            for &(bit, weight) in &lazy {
                for (i, &row) in rows.iter().enumerate() {
                    rows_of.add(bit + i, weight * row)?;
                }
            }
            // The blocks share the row weights.
            rows_of.record(Box::new(move |_, _, low| {
                low.add_runs(lazy.iter().copied(), &rows)
            }));
        }
        Some(claim)
    }

    /// Bit `row` of live block `j` has the weight `rows[row] * columns[j]`.
    /// All other bits have the weight zero.
    ///
    /// Return the blocks that are in the column of a term with no rows (a
    /// lazy term): the first bit of the block and its weight.
    fn embed(
        &self,
        shape: Shape,
        rows: &[F],
        columns: &[F],
        terms: &mut Vec<Weights>,
    ) -> Vec<(usize, F)> {
        let mut lazy = Vec::new();
        // A term with one nonzero column weight can take more row weights.
        // This keeps the number of terms of the ring switch small.
        let mut owner = vec![None; shape.columns()];
        for (index, (_, weights)) in terms.iter().enumerate() {
            let mut nonzero = weights.iter().enumerate().filter(|(_, w)| **w != F::ZERO);
            if let (Some((column, weight)), None) = (nonzero.next(), nonzero.next()) {
                owner[column].get_or_insert((index, weight.inverse()));
            }
        }
        if self.blocks.is_empty() && terms.is_empty() {
            terms.push((vec![F::ZERO; shape.rows()], vec![F::ZERO; shape.columns()]));
        }
        let block = 1usize << self.block_log;
        for (&source, &column_weight) in self.blocks.iter().zip(columns) {
            let bit = (source as usize) << self.block_log;
            let column = bit >> shape.rows_log;
            let offset = bit & (shape.rows() - 1);
            let (index, scale) = *owner[column].get_or_insert_with(|| {
                let mut unit = vec![F::ZERO; shape.columns()];
                unit[column] = F::ONE;
                terms.push((vec![F::ZERO; shape.rows()], unit));
                (terms.len() - 1, F::ONE)
            });
            let weight = column_weight * scale;
            if terms[index].0.is_empty() {
                lazy.push((bit, weight));
                continue;
            }
            for (target, &row) in terms[index].0[offset..offset + block].iter_mut().zip(rows) {
                *target += weight * row;
            }
        }
        lazy
    }
}
