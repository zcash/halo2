//! EXPERIMENT (exponent rows): powers of a public base of GF(2^128) with
//! an exponent of committed bits.
//!
//! A row states `c = g^e`. `g` is a public constant. `e` is a list of at
//! most 128 committed bits, the lowest bit first. `c` is a committed word.
//! The identity is `g^e = prod_i (1 + e_i * (g^(2^i) + 1))` in
//! characteristic two. Each factor is linear in one committed bit. So all
//! rows are one forest of binary product trees of depth 7. The GKR in
//! `proof/gf_exp.rs` proves the forest.

use std::ops::Range;

use super::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire, GfRowError, GfWord, WORD_BITS};
use crate::plonk::bitz::binary_field::F128;

/// The largest number of bits of an exponent.
pub(crate) const EXPONENT_BITS: usize = 128;
/// The depth of the product tree of one row.
pub(crate) const TREE_LOG: usize = 7;

/// The row `word = base^exponent`.
#[derive(Clone, Debug)]
pub(crate) struct ExpRow {
    /// The index of the base in `ExpRows::bases`.
    pub(crate) base: u32,
    /// The slots of the exponent bits, as a range of `ExpRows::slots`.
    bits: Range<u32>,
    /// The start slot of the word.
    pub(crate) word: u32,
    /// Evaluation sets the word.
    output: bool,
    /// The row is evaluated before the gate with this index.
    before_gate: usize,
    /// The row is evaluated before the word addition with this index.
    before_addition: usize,
    /// The row is evaluated before the product row with this index.
    before_row: usize,
    /// EXPERIMENT (SHA3 line): the row is evaluated after this number of
    /// Keccak permutations. A permutation names the product row that
    /// follows it too, so the two need an order between them.
    after_keccak: usize,
}

/// All exponent rows of a circuit.
#[derive(Clone, Debug, Default)]
pub(crate) struct ExpRows {
    pub(crate) rows: Vec<ExpRow>,
    /// The slot arena of the exponent bits.
    slots: Vec<u32>,
    /// The distinct bases.
    pub(in crate::plonk::bitz) bases: Vec<F128>,
    /// For each base `g`, the values `g^(2^i)` for `i < 128`.
    pub(in crate::plonk::bitz) squares: Vec<Vec<F128>>,
}

impl ExpRows {
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The slots of the exponent bits of a row, the lowest bit first.
    pub(in crate::plonk::bitz) fn exponent(&self, row: &ExpRow) -> &[u32] {
        &self.slots[row.bits.start as usize..row.bits.end as usize]
    }

    /// Tell if the row at `index` runs before the given gate, word addition
    /// and product row.
    pub(in crate::plonk::bitz::circuit::binary_circuit) fn ready(
        &self,
        index: usize,
        gate: usize,
        addition: usize,
        row: usize,
        keccak: usize,
    ) -> bool {
        self.rows.get(index).is_some_and(|exp| {
            exp.before_gate <= gate
                && exp.before_addition <= addition
                && exp.before_row <= row
                && exp.after_keccak <= keccak
        })
    }

    /// The power of a row for the given bits.
    fn power(&self, row: &ExpRow, bits: &[bool]) -> F128 {
        let squares = &self.squares[row.base as usize];
        self.exponent(row)
            .iter()
            .zip(squares)
            .filter(|(&slot, _)| bits[slot as usize])
            .fold(F128::ONE, |product, (_, &square)| product * square)
    }

    /// Set the word of the row at `index` from the earlier bits.
    pub(in crate::plonk::bitz::circuit::binary_circuit) fn assign(
        &self,
        index: usize,
        bits: &mut [bool],
    ) {
        let row = &self.rows[index];
        if !row.output {
            return;
        }
        let value = self.power(row, bits).bits();
        for (i, bit) in bits[row.word as usize..][..WORD_BITS]
            .iter_mut()
            .enumerate()
        {
            *bit = (value >> i) & 1 != 0;
        }
    }

    pub(in crate::plonk::bitz::circuit::binary_circuit) fn absorb(
        &self,
        hash: &mut blake3::Hasher,
    ) {
        hash.update(b"bitz-gf-exponent-rows-v1");
        hash.update(&(self.rows.len() as u64).to_le_bytes());
        for row in &self.rows {
            hash.update(&self.bases[row.base as usize].to_bytes());
            let exponent = self.exponent(row);
            hash.update(&(exponent.len() as u64).to_le_bytes());
            for slot in exponent {
                hash.update(&slot.to_le_bytes());
            }
            hash.update(&row.word.to_le_bytes());
            hash.update(&[u8::from(row.output)]);
            for order in [row.before_gate, row.before_addition, row.before_row] {
                hash.update(&(order as u64).to_le_bytes());
            }
            // A circuit with no permutation keeps its digest.
            if row.after_keccak != 0 {
                hash.update(b"after keccak");
                hash.update(&(row.after_keccak as u64).to_le_bytes());
            }
        }
    }

    pub(in crate::plonk::bitz::circuit::binary_circuit) fn shrink_to_fit(&mut self) {
        self.rows.shrink_to_fit();
        self.slots.shrink_to_fit();
    }
}

impl BinaryCircuit {
    /// Number of exponent rows over GF(2^128).
    pub fn gf_exp_count(&self) -> usize {
        self.gf_exps.rows.len()
    }

    /// Tell if the evaluated bits satisfy each exponent row.
    /// `bits` is the output of [`Self::evaluate`].
    pub fn gf_exps_satisfied(&self, bits: &[bool]) -> bool {
        let exps = &self.gf_exps;
        exps.rows.iter().all(|row| {
            let word = bits[row.word as usize..][..WORD_BITS]
                .iter()
                .enumerate()
                .fold(0u128, |value, (i, &bit)| value | (u128::from(bit) << i));
            exps.power(row, bits).bits() == word
        })
    }
}

impl BinaryCircuitBuilder {
    /// The slot of each exponent bit. An exponent has 1 to 128 bits, and
    /// each bit is an allocated slot. The slots can be in any place.
    fn gf_exponent(&self, exponent: &[BinaryWire]) -> Result<Vec<u32>, GfRowError> {
        if exponent.is_empty() || exponent.len() > EXPONENT_BITS {
            return Err(GfRowError::ExponentWidth);
        }
        exponent
            .iter()
            .map(|wire| {
                self.validate(wire).map_err(|_| GfRowError::ForeignWire)?;
                let slot = self.wire_index(wire).map_err(|_| GfRowError::NotASlot)?;
                // A valid slot index fits `u32`.
                Ok(slot as u32)
            })
            .collect()
    }

    fn gf_exp_store(
        &mut self,
        base: u128,
        exponent: &[BinaryWire],
        word: u32,
        output: bool,
    ) -> Result<(), GfRowError> {
        let slots = self.gf_exponent(exponent)?;
        // EXPERIMENT (prover memory): a builder with slots only checked
        // the exponent above. It counts the row.
        if let Some(counts) = &mut self.slots_only {
            counts.gf_exps += 1;
            return Ok(());
        }
        let index = |x: usize| u32::try_from(x).map_err(|_| GfRowError::TooManyRows);
        let exps = &mut self.circuit.gf_exps;
        let base = F128::from_bits(base);
        let base = match exps.bases.iter().position(|&other| other == base) {
            Some(base) => base,
            None => {
                let mut square = base;
                exps.squares.push(
                    (0..EXPONENT_BITS)
                        .map(|_| {
                            let current = square;
                            square = square * square;
                            current
                        })
                        .collect(),
                );
                exps.bases.push(base);
                exps.bases.len() - 1
            }
        };
        let start = exps.slots.len();
        let bits = index(start)?..index(start + slots.len())?;
        exps.slots.extend(slots);
        exps.rows.push(ExpRow {
            base: index(base)?,
            bits,
            word,
            output,
            before_gate: self.circuit.gates.len(),
            before_addition: self.circuit.additions.len(),
            before_row: self.circuit.gf_rows.rows.len(),
            after_keccak: self.circuit.keccak.len(),
        });
        Ok(())
    }

    /// Number of exponent rows so far.
    pub fn gf_exp_count(&self) -> usize {
        self.counts().gf_exps()
    }

    /// Allocate the word `base^exponent` in GF(2^128) and add its row.
    ///
    /// `base` is a public constant. Bit `i` of it is the coefficient of
    /// X^i. `exponent` holds 1 to 128 allocated slots, the lowest bit
    /// first. The row costs 128 witness bits and no bit gate.
    pub fn gf_exp(&mut self, base: u128, exponent: &[BinaryWire]) -> Result<GfWord, GfRowError> {
        self.gf_exponent(exponent)?;
        let word = self.gf_allocate()?;
        self.gf_exp_store(base, exponent, word.start, true)?;
        Ok(word)
    }

    /// Add the row `word = base^exponent` on an existing word. The row
    /// allocates no slot. The prover fails when the inputs do not satisfy it.
    pub fn gf_exp_enforce(
        &mut self,
        base: u128,
        exponent: &[BinaryWire],
        word: &GfWord,
    ) -> Result<(), GfRowError> {
        self.gf_owned(Some(&word.owner))?;
        self.gf_exp_store(base, exponent, word.start, false)
    }
}
