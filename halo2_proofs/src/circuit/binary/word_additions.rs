//! Word additions over a shared bit witness. Each wrapping addition
//! has an integer equation with an explicitly packed overflow.

use core::array;

use super::{BinaryCircuitBuilder, BinaryWire, Wire};

const WORD32: usize = u32::BITS as usize;
const WORD_WIDTH: usize = u64::BITS as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bit {
    Constant(bool),
    Witness { slot: u32, inverted: bool },
}

impl Bit {
    fn read(self, read: impl Fn(usize) -> bool) -> bool {
        match self {
            Self::Constant(value) => value,
            Self::Witness { slot, inverted } => read(slot as usize) ^ inverted,
        }
    }

    #[cfg(feature = "unstable-hinoki")]
    fn absorb(self, hash: &mut blake3::Hasher) {
        match self {
            Self::Constant(value) => hash.update(&[u8::from(value)]),
            Self::Witness { slot, inverted } => hash
                .update(&[2 + u8::from(inverted)])
                .update(&slot.to_le_bytes()),
        };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

    pub(super) fn total(&self, read: impl Fn(usize) -> bool) -> u128 {
        self.inputs().fold(0u128, |total, input| {
            let word = input.iter().enumerate().fold(0u64, |word, (i, bit)| {
                word | (u64::from(bit.read(&read)) << i)
            });
            total + u128::from(word)
        })
    }

    pub(super) fn evaluate(&self, witness: &mut [bool]) {
        let total = self.total(|slot| witness[slot]);
        let at = self.output as usize;
        for (i, bit) in witness[at..at + self.width + self.carry_width]
            .iter_mut()
            .enumerate()
        {
            *bit = (total >> i) & 1 != 0;
        }
    }

    #[cfg(feature = "unstable-hinoki")]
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
    /// Select how many of the two-operand and of the three-operand additions
    /// that follow are word additions. The limits control the packed witness
    /// growth from storing word outputs and affine input bits.
    pub fn with_word_additions(mut self, two_operand: usize, three_operand: usize) -> Self {
        self.word_addition_budgets = [two_operand, three_operand];
        self
    }

    /// Spend one word-addition check for this arity if the budget permits.
    fn use_word_addition(&mut self, operands: usize) -> bool {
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

    /// The wrapping sum of two or three 32- or 64-bit words.
    ///
    /// An operand that is all zeros is dropped. The sum of the operands that
    /// remain is a word addition while the budget for their number lasts, and
    /// is built from gates after that: a ripple-carry adder for two operands,
    /// and a carry-save step followed by one for three.
    ///
    /// The sum is built in a namespace, `add` or `add three`, whose inputs are
    /// the operands `a`, `b`, and `c`, and which names its result `sum`.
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
        let mut operands = words.to_vec();
        operands.retain(|word| word.iter().any(|bit| bit.constant_value() != Some(false)));
        match operands[..] {
            [] => Ok(array::from_fn(|_| BinaryWire::default())),
            [word] => Ok(word.clone()),
            [a, b] => self.add_two(a, b),
            [a, b, c] => self.add_three(a, b, c),
            _ => unreachable!("at most three operands"),
        }
    }

    fn add_two<const N: usize>(
        &mut self,
        a: &[BinaryWire; N],
        b: &[BinaryWire; N],
    ) -> Result<[BinaryWire; N], &'static str> {
        self.push_namespace(|| "add");
        self.annotate_input_wires(|| "a", a);
        self.annotate_input_wires(|| "b", b);
        let sum = if self.use_word_addition(2) {
            self.word_addition(&[a, b])
        } else {
            self.ripple_carry(a, b)
        };
        if let Ok(sum) = &sum {
            self.annotate_wires(|| "sum", sum);
        }
        self.pop_namespace();
        sum
    }

    fn ripple_carry<const N: usize>(
        &mut self,
        a: &[BinaryWire; N],
        b: &[BinaryWire; N],
    ) -> Result<[BinaryWire; N], &'static str> {
        let mut carry = BinaryWire::default();
        let mut sum = array::from_fn(|_| BinaryWire::default());
        for i in 0..N {
            let bit = a[i].clone().checked_xor(&b[i])?.checked_xor(&carry)?;
            if i + 1 < N {
                carry = self.majority(&carry, &a[i], &b[i])?;
            }
            sum[i] = self.derive(bit)?;
        }
        Ok(sum)
    }

    fn add_three<const N: usize>(
        &mut self,
        a: &[BinaryWire; N],
        b: &[BinaryWire; N],
        c: &[BinaryWire; N],
    ) -> Result<[BinaryWire; N], &'static str> {
        self.push_namespace(|| "add three");
        self.annotate_input_wires(|| "a", a);
        self.annotate_input_wires(|| "b", b);
        self.annotate_input_wires(|| "c", c);
        let sum = if self.use_word_addition(3) {
            self.word_addition(&[a, b, c])
        } else {
            self.carry_save(a, b, c)
        };
        if let Ok(sum) = &sum {
            self.annotate_wires(|| "sum", sum);
        }
        self.pop_namespace();
        sum
    }

    /// Carry-save addition writes a + b + c as parity + 2 * majority.
    fn carry_save<const N: usize>(
        &mut self,
        a: &[BinaryWire; N],
        b: &[BinaryWire; N],
        c: &[BinaryWire; N],
    ) -> Result<[BinaryWire; N], &'static str> {
        let mut parity = array::from_fn(|_| BinaryWire::default());
        let mut majority = array::from_fn(|_| BinaryWire::default());
        for i in 0..N {
            parity[i] = a[i].clone().checked_xor(&b[i])?.checked_xor(&c[i])?;
        }
        for i in 1..N {
            majority[i] = self.majority(&a[i - 1], &b[i - 1], &c[i - 1])?;
        }
        self.annotate_wires(|| "parity", &parity);
        self.annotate_wires(|| "majority", &majority);
        self.add_words(&[&parity, &majority])
    }

    /// The majority of three bits.
    fn majority(
        &mut self,
        a: &BinaryWire,
        b: &BinaryWire,
        c: &BinaryWire,
    ) -> Result<BinaryWire, &'static str> {
        self.assign(
            a.clone(),
            Some([a.clone().checked_xor(b)?, a.clone().checked_xor(c)?]),
        )
    }

    /// Allocate the wrapping sum of two or three words as a word addition. The
    /// Pallas relation checks the sum and its overflow using the shared packed
    /// witness.
    fn word_addition<const N: usize>(
        &mut self,
        words: &[&[BinaryWire; N]],
    ) -> Result<[BinaryWire; N], &'static str> {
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
            return Ok(array::from_fn(|i| {
                BinaryWire::constant((sum >> i) & 1 != 0)
            }));
        }
        let mut inputs = Vec::with_capacity(N * words.len());
        for &word in words {
            for wire in word {
                inputs.push(self.word_operand(wire)?);
            }
        }
        if self.records_annotations() {
            // The slots that the addition reads, which hold the words that it
            // is given. A word that is a constant is in no slot.
            for (index, word) in inputs.chunks_exact(N).enumerate() {
                if word.iter().all(|bit| matches!(bit, Bit::Constant(_))) {
                    continue;
                }
                let bits = word
                    .iter()
                    .map(|&bit| match bit {
                        Bit::Constant(value) => (value, Vec::new()),
                        Bit::Witness { slot, inverted } => (inverted, vec![Wire::Witness(slot)]),
                    })
                    .collect();
                self.annotate_bits(format!("addend[{index}]"), bits, None, false);
            }
        }
        let carry_width = words.len() - 1;
        let output = self.slot()?;
        for _ in 1..N + carry_width {
            self.slot()?;
        }
        self.circuit.additions.push(Addition {
            inputs: inputs.into_boxed_slice(),
            width: N,
            output,
            carry_width,
            before_gate: self.circuit.gates.len(),
        });
        Ok(array::from_fn(|i| self.wire(output + i as u32)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::binary::{annotations::names, BinaryCircuit};

    const OPERANDS: [[u32; 3]; 4] = [
        [0, 0, 0],
        [u32::MAX, 1, u32::MAX],
        [0x9e37_79b9, 0x7f4a_7c15, 0xf39c_c060],
        [0x8000_0000, 0x8000_0000, 0x0000_0001],
    ];

    fn word_bits(value: u32) -> impl Iterator<Item = bool> {
        (0..u32::BITS).map(move |bit| value >> bit & 1 != 0)
    }

    /// Builds the sum of `count` input words and one constant, and returns the
    /// builder's slot count before the sum with the circuit and the sum's wires.
    fn sum_circuit(
        builder: BinaryCircuitBuilder,
        count: usize,
        constant: u32,
    ) -> (BinaryCircuit, Vec<usize>, usize) {
        let mut builder = builder;
        let words: Vec<[BinaryWire; WORD32]> = (0..count)
            .map(|_| array::from_fn(|_| builder.input().unwrap()))
            .collect();
        let constant: [BinaryWire; WORD32] =
            array::from_fn(|bit| BinaryWire::constant(constant >> bit & 1 != 0));
        let mut operands: Vec<_> = words.iter().collect();
        operands.push(&constant);
        let before = builder.bit_count();
        let sum = builder.add_words(&operands).unwrap();
        // Give each bit of the sum a slot, so that it can be read.
        let slots = sum
            .into_iter()
            .map(|bit| {
                let bit = builder.assign(bit, None).unwrap();
                builder.wire_index(&bit).unwrap()
            })
            .collect();
        (builder.build(), slots, before)
    }

    fn check(circuit: &BinaryCircuit, slots: &[usize], count: usize, constant: u32) {
        for operands in OPERANDS {
            let inputs: Vec<_> = operands[..count]
                .iter()
                .flat_map(|&word| word_bits(word))
                .collect();
            let bits = circuit.evaluate(&inputs).unwrap();
            let expected = operands[..count]
                .iter()
                .fold(constant, |sum, &word| sum.wrapping_add(word));
            let sum = slots
                .iter()
                .enumerate()
                .fold(0u32, |sum, (i, &slot)| sum | (u32::from(bits[slot]) << i));
            assert_eq!(sum, expected);
        }
    }

    #[test]
    fn sums_are_built_from_gates_without_a_budget() {
        for (count, constant) in [(1, 0x1234_5678), (2, 0), (2, 0xdead_beef)] {
            let (circuit, slots, _) = sum_circuit(BinaryCircuitBuilder::new(), count, constant);
            assert!(circuit.additions.is_empty());
            check(&circuit, &slots, count, constant);
        }
    }

    #[test]
    fn sums_are_word_additions_within_the_budget() {
        for (count, constant, budgets) in [(1, 0x1234_5678, [1, 0]), (2, 0xdead_beef, [0, 1])] {
            let builder = BinaryCircuitBuilder::new().with_word_additions(budgets[0], budgets[1]);
            let (circuit, slots, _) = sum_circuit(builder, count, constant);
            assert_eq!(circuit.additions.len(), 1);
            assert!(circuit.products.is_empty());
            check(&circuit, &slots, count, constant);
        }
    }

    #[test]
    fn the_budget_is_spent_in_order() {
        let mut builder = BinaryCircuitBuilder::new().with_word_additions(1, 0);
        let words: [[BinaryWire; WORD32]; 2] =
            array::from_fn(|_| array::from_fn(|_| builder.input().unwrap()));
        builder.add_words(&[&words[0], &words[1]]).unwrap();
        builder.add_words(&[&words[0], &words[1]]).unwrap();
        let circuit = builder.build();
        assert_eq!(circuit.additions.len(), 1);
        assert_eq!(circuit.products.len(), WORD32 - 1);
    }

    #[test]
    fn a_zero_operand_is_dropped() {
        // Two words and a zero are added as two words, and take that budget.
        let builder = BinaryCircuitBuilder::new().with_word_additions(1, 0);
        let (circuit, slots, _) = sum_circuit(builder, 2, 0);
        assert_eq!(circuit.additions.len(), 1);
        assert_eq!(circuit.additions[0].carry_width, 1);
        check(&circuit, &slots, 2, 0);

        // One word and a zero is that word, and allocates nothing.
        let builder = BinaryCircuitBuilder::new().with_word_additions(1, 1);
        let (circuit, slots, before) = sum_circuit(builder, 1, 0);
        assert!(circuit.additions.is_empty());
        assert_eq!(circuit.bits, before + WORD32);
        check(&circuit, &slots, 1, 0);
    }

    #[test]
    fn a_sum_is_named_in_its_own_namespace() {
        let mut builder = BinaryCircuitBuilder::new()
            .with_annotations()
            .with_word_additions(0, 1);
        let words: [[BinaryWire; WORD32]; 3] =
            array::from_fn(|_| array::from_fn(|_| builder.input().unwrap()));
        let zero: [BinaryWire; WORD32] = array::from_fn(|_| BinaryWire::default());
        builder
            .add_words(&[&words[0], &words[1], &words[2]])
            .unwrap();
        builder.add_words(&[&words[0], &zero, &words[2]]).unwrap();
        builder
            .add_words(&[&words[0], &words[1], &words[2]])
            .unwrap();
        let events = builder.build().annotations.unwrap().events;
        assert_eq!(
            names(&events),
            [
                // A word addition, within the budget.
                "enter add three",
                "a: 32, input",
                "b: 32, input",
                "c: 32, input",
                "addend[0]: 32",
                "addend[1]: 32",
                "addend[2]: 32",
                "sum: 32",
                "exit",
                // A zero operand is dropped, and the others are added as two.
                "enter add",
                "a: 32, input",
                "b: 32, input",
                "sum: 32",
                "exit",
                // Carry-save gates, after the budget.
                "enter add three",
                "a: 32, input",
                "b: 32, input",
                "c: 32, input",
                "parity: 32",
                "majority: 32",
                "enter add",
                "a: 32, input",
                "b: 32, input",
                "sum: 32",
                "exit",
                "sum: 32",
                "exit",
            ]
        );
    }
}
