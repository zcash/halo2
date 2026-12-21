//! Word additions over a shared bit witness. Each wrapping addition
//! has an integer equation with an explicitly packed overflow.

use super::{BinaryCircuitBuilder, BinaryWire, Wire};

const WORD32: usize = u32::BITS as usize;
const WORD_WIDTH: usize = u64::BITS as usize;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Bit {
    Constant(bool),
    Witness { slot: u32, inverted: bool },
}

impl Bit {
    fn read(self, witness: &[bool]) -> bool {
        match self {
            Self::Constant(value) => value,
            Self::Witness { slot, inverted } => witness[slot as usize] ^ inverted,
        }
    }

    fn absorb(self, hash: &mut blake3::Hasher) {
        match self {
            Self::Constant(value) => hash.update(&[u8::from(value)]),
            Self::Witness { slot, inverted } => hash
                .update(&[2 + u8::from(inverted)])
                .update(&slot.to_le_bytes()),
        };
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Addition {
    inputs: Box<[Bit]>,
    pub(crate) width: usize,
    pub(crate) output: u32,
    pub(crate) carry_width: usize,
    pub(crate) before_gate: usize,
}

impl Addition {
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &[Bit]> {
        self.inputs.chunks_exact(self.width)
    }

    pub(crate) fn carry(&self) -> usize {
        self.output as usize + self.width
    }

    pub(super) fn evaluate(&self, witness: &mut [bool]) {
        let total = self.inputs().fold(0u128, |total, input| {
            let word = input.iter().enumerate().fold(0u64, |word, (i, bit)| {
                word | (u64::from(bit.read(witness)) << i)
            });
            total + u128::from(word)
        });
        let at = self.output as usize;
        for (i, bit) in witness[at..at + self.width + self.carry_width]
            .iter_mut()
            .enumerate()
        {
            *bit = (total >> i) & 1 != 0;
        }
    }

    pub(super) fn absorb(&self, hash: &mut blake3::Hasher) {
        for x in [
            self.width,
            self.output as usize,
            self.carry_width,
            self.before_gate,
            self.inputs.len(),
        ] {
            hash.update(&(x as u64).to_le_bytes());
        }
        for &bit in &self.inputs {
            bit.absorb(hash);
        }
    }
}

impl BinaryCircuitBuilder {
    /// Select how many two-operand and three-operand additions participating
    /// hash gadgets check as words. The limits control the packed witness
    /// growth from storing word outputs and affine input bits.
    pub fn with_word_additions(mut self, two_operand: usize, three_operand: usize) -> Self {
        self.word_addition_budgets = [two_operand, three_operand];
        self
    }

    /// Spend one word-addition check for this arity if the budget permits.
    pub fn use_word_addition(&mut self, operands: usize) -> bool {
        let remaining = match operands {
            2 => &mut self.word_addition_budgets[0],
            3 => &mut self.word_addition_budgets[1],
            _ => return false,
        };
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        true
    }

    /// Allocate the wrapping sum of two or three 32- or 64-bit words.
    /// The Pallas relation checks the sum and its overflow using the shared
    /// packed witness.
    pub fn add_words<const N: usize>(
        &mut self,
        words: &[&[BinaryWire; N]],
    ) -> Result<[BinaryWire; N], &'static str> {
        if !matches!(N, WORD32 | WORD_WIDTH) || !matches!(words.len(), 2 | 3) {
            return Err("unsupported word addition shape");
        }
        for &word in words {
            for bit in word {
                self.validate(bit)?;
            }
        }
        if words
            .iter()
            .all(|word| word.iter().all(|bit| bit.constant_value().is_some()))
        {
            let sum = words.iter().fold(0u64, |sum, word| {
                let value = word.iter().enumerate().fold(0u64, |value, (i, bit)| {
                    value | (u64::from(bit.constant_value().expect("constant operand")) << i)
                });
                sum.wrapping_add(value)
            });
            return Ok(core::array::from_fn(|i| {
                BinaryWire::constant((sum >> i) & 1 != 0)
            }));
        }
        let mut inputs = Vec::with_capacity(N * words.len());
        for &word in words {
            for wire in word {
                inputs.push(self.word_operand(wire)?);
            }
        }
        let carry_width = words.len() - 1;
        let output = self.slot()?;
        for _ in 1..N + carry_width {
            self.slot()?;
        }
        // EXPERIMENT (prover memory): a builder with slots only made the
        // slots above. It counts the addition.
        match &mut self.slots_only {
            Some(counts) => counts.additions += 1,
            None => self.circuit.additions.push(Addition {
                inputs: inputs.into_boxed_slice(),
                width: N,
                output,
                carry_width,
                before_gate: self.circuit.gates.len(),
            }),
        }
        Ok(core::array::from_fn(|i| self.wire(output + i as u32)))
    }

    fn word_operand(&mut self, wire: &BinaryWire) -> Result<Bit, &'static str> {
        let form = &wire.value;
        match form.wires.as_slice() {
            [] => Ok(Bit::Constant(form.constant)),
            &[Wire::Witness(slot)] => Ok(Bit::Witness {
                slot,
                inverted: form.constant,
            }),
            _ => {
                let slot = if let Some(&slot) = self.word_operands.get(form) {
                    slot
                } else {
                    let output = self.assign(wire.clone(), None)?;
                    let slot = self.wire_index(&output)? as u32;
                    self.word_operands.insert(form.clone(), slot);
                    slot
                };
                Ok(Bit::Witness {
                    slot,
                    inverted: false,
                })
            }
        }
    }
}
