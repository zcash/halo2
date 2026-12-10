//! Bounded word operations for hash circuits in the small prime field.

use super::{
    super::akita::field::Fq,
    relation::{Affine, Equation, Relation, Slot},
};
use crate::plonk::bitz::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire, CellAddress};

const CHUNK_BITS: usize = u32::BITS as usize;

#[derive(Clone, Copy, Debug)]
enum Bit {
    Constant(bool),
    Witness(usize),
    Xor([usize; 2]),
}

impl Bit {
    fn affine(self, slots: &[Slot]) -> Affine {
        match self {
            Self::Constant(bit) => Affine {
                constant: if bit { Fq::ONE } else { Fq::ZERO },
                ..Affine::default()
            },
            Self::Witness(index) => Affine::slot(slots[index]),
            Self::Xor(_) => unreachable!("deferred XOR is expanded before affine lowering"),
        }
    }

    fn read(self, bits: &[bool]) -> i64 {
        i64::from(match self {
            Self::Constant(bit) => bit,
            Self::Witness(index) => bits[index],
            Self::Xor([a, b]) => bits[a] ^ bits[b],
        })
    }
}

#[derive(Debug)]
struct Operation {
    linear: Vec<(Bit, i64)>,
    products: Vec<([Bit; 2], i64)>,
    start: usize,
    width: usize,
}

impl Operation {
    fn evaluate(&self, bits: &mut [bool]) -> Result<(), &'static str> {
        let linear: i64 = self
            .linear
            .iter()
            .map(|&(bit, weight)| bit.read(bits) * weight)
            .sum();
        let products: i64 = self
            .products
            .iter()
            .map(|&([a, b], weight)| a.read(bits) * b.read(bits) * weight)
            .sum();
        let value = linear + products;
        if !(0..1 << self.width).contains(&value) {
            return Err("word operation exceeds its output width");
        }
        for (i, bit) in bits[self.start..self.start + self.width]
            .iter_mut()
            .enumerate()
        {
            *bit = (value >> i) & 1 != 0;
        }
        Ok(())
    }

    fn constraint(&self, slots: &[Slot]) -> Equation {
        // Every operation uses at most three 32-bit addends and two carry bits.
        // The output width makes the equality exact over the small prime.
        let mut linear = Affine::default();
        let mut products = Vec::new();
        let mut add_linear = |bit: Bit, weight: i64| {
            let affine = bit.affine(slots);
            let weight = Fq::from_signed(i128::from(weight));
            linear.constant = linear.constant + affine.constant * weight;
            linear
                .terms
                .extend(affine.terms.into_iter().map(|(slot, c)| (slot, c * weight)));
        };
        let mut add_product = |[a, b]: [Bit; 2], weight| {
            let mut left = a.affine(slots);
            let weight = Fq::from_signed(i128::from(weight));
            left.constant = left.constant * weight;
            for (_, coefficient) in &mut left.terms {
                *coefficient = *coefficient * weight;
            }
            products.push([left, b.affine(slots)]);
        };
        match self.products.as_slice() {
            [([Bit::Xor([a, b]), c] | [c, Bit::Xor([a, b])], -2)] => {
                // z = (a XOR b) XOR c iff a XOR b = z XOR c.
                // The rearrangement keeps both products quadratic.
                let a = Bit::Witness(*a);
                let b = Bit::Witness(*b);
                let z = Bit::Witness(self.start);
                for (bit, weight) in [(a, 1), (b, 1), (z, -1), (*c, -1)] {
                    add_linear(bit, weight);
                }
                add_product([a, b], -2);
                add_product([z, *c], 2);
            }
            _ => {
                for &(bit, weight) in &self.linear {
                    match bit {
                        Bit::Xor([a, b]) => {
                            let [a, b] = [Bit::Witness(a), Bit::Witness(b)];
                            add_linear(a, weight);
                            add_linear(b, weight);
                            add_product([a, b], -2 * weight);
                        }
                        bit => add_linear(bit, weight),
                    }
                }
                for i in 0..self.width {
                    add_linear(Bit::Witness(self.start + i), -(1 << i));
                }
                for &(pair, weight) in &self.products {
                    add_product(pair, weight);
                }
            }
        }
        Equation { linear, products }
    }
}

/// A word circuit that can bind its bits to the cells of an existing Halo 2 circuit.
pub struct TanukiWordCircuit {
    pub(super) bridge: BinaryCircuit,
    bits: usize,
    inputs: Vec<usize>,
    operations: Vec<Operation>,
}

impl std::fmt::Debug for TanukiWordCircuit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TanukiWordCircuit")
            .field("inputs", &self.inputs.len())
            .field("operations", &self.operations.len())
            .finish_non_exhaustive()
    }
}

impl TanukiWordCircuit {
    /// Number of bits in the fully evaluated trace.
    pub fn bit_count(&self) -> usize {
        self.bits
    }

    /// Take the allocation and cross-circuit bindings.
    pub fn take_bindings(&mut self) -> BinaryCircuit {
        std::mem::take(&mut self.bridge)
    }

    /// Number of external input bits, excluding evaluated word operations.
    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// Evaluate the word circuit from its external inputs, in allocation order.
    pub fn evaluate(&self, inputs: &[bool]) -> Result<Vec<bool>, &'static str> {
        if inputs.len() != self.inputs.len() {
            return Err("word circuit input length mismatch");
        }
        let mut bits = vec![false; self.bits];
        for (&position, &value) in self.inputs.iter().zip(inputs) {
            bits[position] = value;
        }
        for operation in &self.operations {
            operation.evaluate(&mut bits)?;
        }
        Ok(bits)
    }

    pub(in crate::plonk::bitz) fn constrain(&self, relation: &mut Relation, start: usize) {
        let slots: Vec<_> = (0..self.bits)
            .map(|i| relation.view(start + i, 1))
            .collect();
        relation.equations.extend(
            self.operations
                .iter()
                .map(|operation| operation.constraint(&slots)),
        );
    }
}

/// Build word operations with quadratic small-field constraints and exact integer carries.
#[derive(Default, Debug)]
pub struct TanukiWordBuilder {
    bridge: BinaryCircuitBuilder,
    inputs: Vec<usize>,
    operations: Vec<Operation>,
    deferred_xors: bool,
}

impl TanukiWordBuilder {
    /// Leave the first XOR in each eligible pair out of the packed witness.
    pub fn with_deferred_xors(mut self) -> Self {
        self.deferred_xors = true;
        self
    }

    /// Allocate an externally supplied bit.
    pub fn input(&mut self) -> Result<BinaryWire, &'static str> {
        let wire = self.bridge.input()?;
        self.inputs.push(self.bridge.wire_index(&wire)?);
        Ok(wire)
    }

    fn bit(&self, wire: &BinaryWire) -> Result<Bit, &'static str> {
        if let Some(value) = wire.constant_value() {
            Ok(Bit::Constant(value))
        } else {
            match self.bridge.wire_index(wire) {
                Ok(slot) => Ok(Bit::Witness(slot)),
                Err(_) => self.bridge.xor_sources(wire).map(Bit::Xor),
            }
        }
    }

    /// Return the slot index of an assigned bit in the fully evaluated circuit.
    pub fn wire_index(&self, wire: &BinaryWire) -> Result<usize, &'static str> {
        self.bridge.wire_index(wire)
    }

    /// Bind a contiguous bit interval to a field cell, in little-endian order.
    pub fn bind(&mut self, cell: CellAddress, bits: &[BinaryWire]) -> Result<(), &'static str> {
        self.bridge.bind(cell, bits)
    }

    fn operation(
        &mut self,
        linear: Vec<(Bit, i64)>,
        products: Vec<([Bit; 2], i64)>,
        width: usize,
    ) -> Result<Vec<BinaryWire>, &'static str> {
        let start = self.bridge.bit_count();
        let output = (0..width)
            .map(|_| self.bridge.input())
            .collect::<Result<_, _>>()?;
        self.operations.push(Operation {
            linear,
            products,
            start,
            width,
        });
        Ok(output)
    }

    /// Allocate an assigned bit equal to the input.
    pub fn assign(&mut self, input: &BinaryWire) -> Result<BinaryWire, &'static str> {
        Ok(self
            .operation(vec![(self.bit(input)?, 1)], vec![], 1)?
            .pop()
            .unwrap())
    }

    /// Use the XOR expression directly when the next operation is an addition.
    pub fn xor_for_addition(
        &mut self,
        a: &BinaryWire,
        b: &BinaryWire,
    ) -> Result<BinaryWire, &'static str> {
        if self.deferred_xors
            && matches!(
                (self.bit(a)?, self.bit(b)?),
                (Bit::Witness(_), Bit::Witness(_))
            )
        {
            self.bridge.xor(a, b)
        } else {
            self.xor(a, b)
        }
    }

    /// Allocate the XOR of two bits.
    pub fn xor(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str> {
        let mut left = self.bit(a)?;
        let right = self.bit(b)?;
        if matches!((left, right), (Bit::Xor(_), Bit::Xor(_))) {
            let assigned = self.assign(a)?;
            left = self.bit(&assigned)?;
        }
        Ok(self
            .operation(vec![(left, 1), (right, 1)], vec![([left, right], -2)], 1)?
            .pop()
            .unwrap())
    }

    /// Allocate the bit selected by `flag`, with `b` selected when the flag is set.
    pub fn select(
        &mut self,
        a: &BinaryWire,
        b: &BinaryWire,
        flag: &BinaryWire,
    ) -> Result<BinaryWire, &'static str> {
        let mut materialize = |wire: &BinaryWire| -> Result<Bit, &'static str> {
            let bit = self.bit(wire)?;
            if matches!(bit, Bit::Xor(_)) {
                let assigned = self.assign(wire)?;
                self.bit(&assigned)
            } else {
                Ok(bit)
            }
        };
        let (a, b, flag) = (materialize(a)?, materialize(b)?, materialize(flag)?);
        Ok(self
            .operation(vec![(a, 1)], vec![([b, flag], 1), ([a, flag], -1)], 1)?
            .pop()
            .unwrap())
    }

    /// Add two or three words modulo their width, using bounded 32-bit chunks.
    pub fn add<const N: usize>(
        &mut self,
        a: &[BinaryWire; N],
        b: &[BinaryWire; N],
        c: Option<&[BinaryWire; N]>,
    ) -> Result<[BinaryWire; N], &'static str> {
        if !(1..=64).contains(&N) {
            return Err("unsupported word width");
        }
        let carry_width = if c.is_some() { 2 } else { 1 };
        let mut carries = Vec::new();
        let mut result = Vec::with_capacity(N);
        for start in (0..N).step_by(CHUNK_BITS) {
            let end = N.min(start + CHUNK_BITS);
            let width = end - start;
            let mut terms: Vec<_> = carries
                .iter()
                .enumerate()
                .map(|(i, &carry)| (carry, 1 << i))
                .collect();
            for word in [Some(a), Some(b), c].into_iter().flatten() {
                for (i, bit) in word[start..end].iter().enumerate() {
                    terms.push((self.bit(bit)?, 1 << i));
                }
            }
            let mut output = self.operation(terms, vec![], width + carry_width)?;
            carries = output[width..]
                .iter()
                .map(|wire| self.bit(wire))
                .collect::<Result<_, _>>()?;
            output.truncate(width);
            result.extend(output);
        }
        Ok(result.try_into().expect("one bit per word position"))
    }

    /// Finish construction of the word circuit.
    pub fn build(self) -> TanukiWordCircuit {
        TanukiWordCircuit {
            bits: self.bridge.bit_count(),
            bridge: self.bridge.build(),
            inputs: self.inputs,
            operations: self.operations,
        }
    }
}
