//! Binary circuits built from affine forms and quadratic gates over bits.

use std::sync::Arc;

use ff::PrimeField;
use pasta_curves::Fp;

use super::layout::CellAddress;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Wire {
    Witness(u32),
    Derived(u32),
}

/// An affine form over committed bits and earlier derived forms.
#[derive(Clone, Debug, Default)]
pub(crate) struct Affine {
    pub(crate) constant: bool,
    pub(crate) wires: Vec<Wire>,
}

impl Affine {
    fn bit(wire: Wire) -> Self {
        Self {
            constant: false,
            wires: vec![wire],
        }
    }

    fn xor(mut self, rhs: &Self) -> Self {
        self.constant ^= rhs.constant;
        for &wire in &rhs.wires {
            if let Some(index) = self.wires.iter().position(|&other| wire == other) {
                self.wires.swap_remove(index);
            } else {
                self.wires.push(wire);
            }
        }
        self
    }

    pub(crate) fn evaluate(&self, bits: &[bool], derived: &[bool]) -> bool {
        self.wires.iter().fold(self.constant, |sum, &wire| {
            sum ^ match wire {
                Wire::Witness(slot) => bits[slot as usize],
                Wire::Derived(index) => derived[index as usize],
            }
        })
    }
}

/// A bit or an affine XOR expression belonging to one circuit builder.
///
/// Wires cannot be constructed from unchecked indices. Constants can be used with
/// any builder; all other wires can only be used with their original builder.
#[derive(Clone, Debug, Default)]
pub struct BinaryWire {
    value: Affine,
    owner: Option<Arc<()>>,
}

impl BinaryWire {
    /// A constant bit that does not allocate a committed slot.
    pub fn constant(value: bool) -> Self {
        Self {
            value: Affine {
                constant: value,
                wires: Vec::new(),
            },
            owner: None,
        }
    }

    /// XOR two affine expressions without allocating a gate.
    pub fn xor(self, rhs: &Self) -> Result<Self, &'static str> {
        if let (Some(left), Some(right)) = (&self.owner, &rhs.owner) {
            if !Arc::ptr_eq(left, right) {
                return Err("binary wire belongs to another builder");
            }
        }
        Ok(Self {
            value: self.value.xor(&rhs.value),
            owner: self.owner.or_else(|| rhs.owner.clone()),
        })
    }
}

/// In characteristic two the output equals linear + left * right.
#[derive(Clone, Debug)]
pub(crate) struct Gate {
    pub(crate) output: u32,
    pub(crate) linear: Affine,
    pub(crate) product: Option<[Affine; 2]>,
    derived_count: usize,
}

/// A contiguous, little-endian group of bits bound to a field cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) start: usize,
    pub(crate) bits: usize,
    pub(crate) cell: CellAddress,
}

/// A binary relation and its connections to cells in a field circuit.
///
/// Inputs are supplied in allocation order. Gate outputs occupy the same bit
/// vector as inputs, and are evaluated in construction order. Empty circuits and
/// circuits containing only affine gates are supported.
#[derive(Clone, Debug, Default)]
pub struct BinaryCircuit {
    pub(crate) gates: Vec<Gate>,
    pub(crate) products: Vec<usize>,
    pub(crate) derived: Vec<Affine>,
    pub(crate) bits: usize,
    pub(crate) inputs: Vec<u32>,
    pub(crate) bindings: Vec<Binding>,
}

impl BinaryCircuit {
    /// Start building a binary circuit.
    pub fn builder() -> BinaryCircuitBuilder {
        BinaryCircuitBuilder::default()
    }

    /// Number of externally supplied input bits.
    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// Number of input and gate-output bits in the evaluated witness.
    pub fn bit_count(&self) -> usize {
        self.bits
    }

    /// Evaluate the gates using exactly one value for every allocated input.
    pub fn evaluate(&self, values: &[bool]) -> Result<Vec<bool>, &'static str> {
        self.evaluate_recording_products(values, |_| {})
    }

    /// Record the operands of each product gate in construction order.
    pub(crate) fn evaluate_recording_products(
        &self,
        values: &[bool],
        mut record: impl FnMut([bool; 2]),
    ) -> Result<Vec<bool>, &'static str> {
        if values.len() != self.inputs.len() {
            return Err("binary input length mismatch");
        }
        let mut bits = vec![false; self.bits];
        for (&slot, &value) in self.inputs.iter().zip(values) {
            bits[slot as usize] = value;
        }
        let mut derived = Vec::with_capacity(self.derived.len());
        for gate in &self.gates {
            self.evaluate_through(&bits, &mut derived, gate.derived_count);
            let product = gate.product.as_ref().is_some_and(|[a, b]| {
                let a = a.evaluate(&bits, &derived);
                let b = b.evaluate(&bits, &derived);
                record([a, b]);
                a & b
            });
            bits[gate.output as usize] = gate.linear.evaluate(&bits, &derived) ^ product;
        }
        Ok(bits)
    }

    fn evaluate_through(&self, bits: &[bool], derived: &mut Vec<bool>, count: usize) {
        for affine in &self.derived[derived.len()..count] {
            derived.push(affine.evaluate(bits, derived));
        }
    }

    pub(crate) fn absorb(&self, hash: &mut blake3::Hasher) {
        let has_derived = !self.derived.is_empty();
        let affine = |hash: &mut blake3::Hasher, value: &Affine| {
            hash.update(&[u8::from(value.constant)]);
            hash.update(&(value.wires.len() as u64).to_le_bytes());
            for &wire in &value.wires {
                let (tag, index) = match wire {
                    Wire::Witness(slot) => (0, slot),
                    Wire::Derived(index) => (1, index),
                };
                if has_derived {
                    hash.update(&[tag]);
                }
                hash.update(&index.to_le_bytes());
            }
        };
        if has_derived {
            hash.update(b"bitz-binary-circuit-v2");
            hash.update(&(self.derived.len() as u64).to_le_bytes());
            for value in &self.derived {
                affine(hash, value);
            }
        } else {
            hash.update(b"bitz-binary-circuit-v1");
        }
        hash.update(&(self.bits as u64).to_le_bytes());
        hash.update(&(self.inputs.len() as u64).to_le_bytes());
        for slot in &self.inputs {
            hash.update(&slot.to_le_bytes());
        }
        hash.update(&(self.gates.len() as u64).to_le_bytes());
        for gate in &self.gates {
            hash.update(&gate.output.to_le_bytes());
            if has_derived {
                hash.update(&(gate.derived_count as u64).to_le_bytes());
            }
            affine(hash, &gate.linear);
            hash.update(&[u8::from(gate.product.is_some())]);
            if let Some([left, right]) = &gate.product {
                affine(hash, left);
                affine(hash, right);
            }
        }
        hash.update(&(self.bindings.len() as u64).to_le_bytes());
        for binding in &self.bindings {
            for value in [binding.start, binding.bits, binding.cell.0, binding.cell.1] {
                hash.update(&(value as u64).to_le_bytes());
            }
        }
    }

    pub(crate) fn bind_range(
        &mut self,
        cell: CellAddress,
        start: usize,
        bits: usize,
    ) -> Result<(), &'static str> {
        if bits == 0 || bits > Fp::NUM_BITS as usize {
            return Err("binary binding width must be between 1 and Fp::NUM_BITS");
        }
        if start.checked_add(bits).is_none_or(|end| end > self.bits) {
            return Err("binary binding range out of bounds");
        }
        self.bindings.push(Binding { start, bits, cell });
        Ok(())
    }
}

/// Constructs a binary circuit while checking every wire's origin and range.
#[derive(Debug, Default)]
pub struct BinaryCircuitBuilder {
    circuit: BinaryCircuit,
    owner: Arc<()>,
}

impl BinaryCircuitBuilder {
    /// Construct an empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of slots allocated so far.
    pub fn bit_count(&self) -> usize {
        self.circuit.bits
    }

    fn validate(&self, wire: &BinaryWire) -> Result<(), &'static str> {
        if let Some(owner) = &wire.owner {
            if !Arc::ptr_eq(owner, &self.owner) {
                return Err("binary wire belongs to another builder");
            }
        }
        if wire.value.wires.iter().any(|&wire| match wire {
            Wire::Witness(slot) => slot as usize >= self.circuit.bits,
            Wire::Derived(index) => index as usize >= self.circuit.derived.len(),
        }) {
            return Err("binary wire index out of range");
        }
        Ok(())
    }

    fn slot(&mut self) -> Result<u32, &'static str> {
        let slot = self
            .circuit
            .bits
            .try_into()
            .map_err(|_| "too many binary slots")?;
        self.circuit.bits = self
            .circuit
            .bits
            .checked_add(1)
            .ok_or("too many binary slots")?;
        Ok(slot)
    }

    fn wire(&self, slot: u32) -> BinaryWire {
        BinaryWire {
            value: Affine::bit(Wire::Witness(slot)),
            owner: Some(self.owner.clone()),
        }
    }

    /// Allocate an input bit, supplied in this method's call order.
    pub fn input(&mut self) -> Result<BinaryWire, &'static str> {
        let slot = self.slot()?;
        self.circuit.inputs.push(slot);
        Ok(self.wire(slot))
    }

    /// Form an affine XOR without allocating a gate.
    pub fn xor(&self, left: &BinaryWire, right: &BinaryWire) -> Result<BinaryWire, &'static str> {
        self.validate(left)?;
        self.validate(right)?;
        left.clone().xor(right)
    }

    /// Retain an affine expression as a single wire without committing another bit.
    ///
    /// A derived wire can be used in later gates and affine expressions. Use
    /// [`Self::assign`] to give it a committed slot when binding it to a field cell.
    pub fn derive(&mut self, wire: BinaryWire) -> Result<BinaryWire, &'static str> {
        self.validate(&wire)?;
        if wire.value.wires.len() <= 1 {
            return Ok(wire);
        }
        let index = self
            .circuit
            .derived
            .len()
            .try_into()
            .map_err(|_| "too many binary derivations")?;
        self.circuit.derived.push(wire.value);
        Ok(BinaryWire {
            value: Affine::bit(Wire::Derived(index)),
            owner: Some(self.owner.clone()),
        })
    }

    /// Allocate a gate computing the AND of two bits or affine expressions.
    pub fn and(
        &mut self,
        left: &BinaryWire,
        right: &BinaryWire,
    ) -> Result<BinaryWire, &'static str> {
        self.assign(BinaryWire::default(), Some([left.clone(), right.clone()]))
    }

    /// Allocate a gate computing `linear + left * right` in characteristic two.
    ///
    /// Omitting the product allocates an affine gate. Constant factors are folded
    /// into the linear expression, retaining the same allocated output slot.
    pub fn assign(
        &mut self,
        linear: BinaryWire,
        product: Option<[BinaryWire; 2]>,
    ) -> Result<BinaryWire, &'static str> {
        self.validate(&linear)?;
        if let Some([left, right]) = &product {
            self.validate(left)?;
            self.validate(right)?;
        }
        let mut linear = linear.value;
        let mut product = product.map(|[left, right]| [left.value, right.value]);
        if let Some([left, right]) = &product {
            if left.wires.is_empty() {
                if left.constant {
                    linear = linear.xor(right);
                }
                product = None;
            } else if right.wires.is_empty() {
                if right.constant {
                    linear = linear.xor(left);
                }
                product = None;
            }
        }
        let output = self.slot()?;
        if product.is_some() {
            self.circuit.products.push(self.circuit.gates.len());
        }
        self.circuit.gates.push(Gate {
            output,
            linear,
            product,
            derived_count: self.circuit.derived.len(),
        });
        Ok(self.wire(output))
    }

    /// Return a checked slot index for an input or allocated gate output.
    ///
    /// An unassigned affine expression is not a slot. Allocate it with `assign`
    /// before using it in a contiguous group of bound bits.
    pub fn wire_index(&self, wire: &BinaryWire) -> Result<usize, &'static str> {
        self.validate(wire)?;
        match (wire.value.constant, wire.value.wires.as_slice()) {
            (false, [Wire::Witness(slot)]) => Ok(*slot as usize),
            _ => Err("binary wire is not an allocated slot"),
        }
    }

    /// Bind contiguous slots, least-significant bit first, to a field cell.
    ///
    /// Widths from one through `Fp::NUM_BITS` are accepted, including a full-width
    /// canonical field representation. Field-relation compilation must enforce
    /// that a full-width value is below the modulus, not just equal modulo it.
    /// Repeated or noncontiguous slots and unassigned affine forms are rejected.
    pub fn bind(&mut self, cell: CellAddress, wires: &[BinaryWire]) -> Result<(), &'static str> {
        if wires.is_empty() || wires.len() > Fp::NUM_BITS as usize {
            return Err("binary binding width must be between 1 and Fp::NUM_BITS");
        }
        let start = self.wire_index(&wires[0])?;
        for (offset, wire) in wires.iter().enumerate() {
            if self.wire_index(wire)? != start + offset {
                return Err("binary binding slots must be contiguous");
            }
        }
        self.circuit.bind_range(cell, start, wires.len())
    }

    /// Finish construction. All stored indices have already been checked.
    pub fn build(self) -> BinaryCircuit {
        self.circuit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_forms_evaluate_across_committed_gates() {
        let mut builder = BinaryCircuit::builder();
        let a = builder.input().unwrap();
        let b = builder.input().unwrap();
        let parity = builder.derive(a.clone().xor(&b).unwrap()).unwrap();
        assert!(builder.wire_index(&parity).is_err());
        let product = builder.and(&parity, &a).unwrap();
        let shifted = product
            .clone()
            .xor(&parity)
            .unwrap()
            .xor(&BinaryWire::constant(true))
            .unwrap();
        let shifted = builder.derive(shifted).unwrap();
        let output = builder.assign(shifted, None).unwrap();
        let index = builder.wire_index(&output).unwrap();
        let circuit = builder.build();
        assert_eq!(circuit.bit_count(), 4);
        assert_eq!(circuit.derived.len(), 2);
        for a in [false, true] {
            for b in [false, true] {
                let bits = circuit.evaluate(&[a, b]).unwrap();
                let parity = a ^ b;
                assert_eq!(bits[index], (parity & a) ^ parity ^ true);
            }
        }
    }

    #[test]
    fn empty_affine_and_product_circuits_evaluate() {
        assert!(BinaryCircuit::default().evaluate(&[]).unwrap().is_empty());
        let mut builder = BinaryCircuit::builder();
        let a = builder.input().unwrap();
        let b = builder.input().unwrap();
        let parity = builder.xor(&a, &b).unwrap();
        let parity = builder.assign(parity, None).unwrap();
        let product = builder.and(&a, &b).unwrap();
        builder.and(&product, &parity).unwrap();
        let indices = [
            builder.wire_index(&parity).unwrap(),
            builder.wire_index(&product).unwrap(),
        ];
        let circuit = builder.build();
        for a in [false, true] {
            for b in [false, true] {
                let bits = circuit.evaluate(&[a, b]).unwrap();
                assert_eq!(bits[indices[0]], a ^ b);
                assert_eq!(bits[indices[1]], a & b);
                let mut products = Vec::new();
                let recorded = circuit
                    .evaluate_recording_products(&[a, b], |pair| products.push(pair))
                    .unwrap();
                assert_eq!(recorded, bits);
                assert_eq!(products, [[a, b], [a & b, a ^ b]]);
            }
        }
        assert!(circuit.evaluate(&[true]).is_err());
        assert!(circuit.evaluate(&[true, false, true]).is_err());
        let mut builder = BinaryCircuit::builder();
        builder.assign(BinaryWire::constant(true), None).unwrap();
        let circuit = builder.build();
        assert!(circuit.products.is_empty());
        assert_eq!(circuit.evaluate(&[]).unwrap(), [true]);
    }

    #[test]
    fn foreign_and_invalid_wires_are_rejected_without_mutation() {
        let mut builder = BinaryCircuit::builder();
        let own = builder.input().unwrap();
        let foreign = BinaryCircuit::builder().input().unwrap();
        assert!(builder.xor(&own, &foreign).is_err());
        assert!(own.clone().xor(&foreign).is_err());
        assert!(builder.and(&own, &foreign).is_err());
        assert!(builder.assign(foreign.clone(), None).is_err());
        assert!(builder.bind((0, 0), &[foreign]).is_err());
        let invalid = builder.wire(5);
        assert!(builder.wire_index(&invalid).is_err());
        assert!(builder.assign(invalid, None).is_err());
        assert_eq!(builder.bit_count(), 1);
        assert_eq!(builder.build().evaluate(&[true]).unwrap(), [true]);
    }

    #[test]
    fn bindings_accept_full_width_but_require_contiguous_slots() {
        let mut builder = BinaryCircuit::builder();
        let wires: Vec<_> = (0..Fp::NUM_BITS)
            .map(|_| builder.input().unwrap())
            .collect();
        builder.bind((3, 7), &wires).unwrap();
        assert!(builder.bind((3, 8), &[]).is_err());
        assert!(builder
            .bind((3, 8), &[wires[1].clone(), wires[0].clone()])
            .is_err());
        let affine = wires[0].clone().xor(&wires[1]).unwrap();
        assert!(builder.bind((3, 8), &[affine]).is_err());
        let extra = builder.input().unwrap();
        let mut too_wide = wires;
        too_wide.push(extra);
        assert!(builder.bind((3, 8), &too_wide).is_err());
        let mut circuit = builder.build();
        assert_eq!(circuit.bindings[0].bits, Fp::NUM_BITS as usize);
        assert!(circuit.bind_range((3, 8), usize::MAX, 1).is_err());
        assert!(circuit.bind_range((3, 8), circuit.bits, 1).is_err());
        assert!(circuit.bind_range((3, 8), 0, 0).is_err());
        assert_eq!(circuit.bindings.len(), 1);
    }

    #[test]
    fn absorption_includes_input_order_and_cell_bindings() {
        let mut builder = BinaryCircuit::builder();
        let bit = builder.input().unwrap();
        let unbound = builder.circuit.clone();
        builder.bind((2, 3), &[bit]).unwrap();
        let bound = builder.build();
        let digest = |circuit: &BinaryCircuit| {
            let mut hash = blake3::Hasher::new();
            circuit.absorb(&mut hash);
            hash.finalize()
        };
        assert_ne!(digest(&unbound), digest(&bound));
        let mut changed = bound.clone();
        changed.bindings[0].cell.1 += 1;
        assert_ne!(digest(&bound), digest(&changed));
        let mut builder = BinaryCircuit::builder();
        builder.input().unwrap();
        builder.input().unwrap();
        let ordered = builder.build();
        let mut reversed = ordered.clone();
        reversed.inputs.reverse();
        assert_ne!(digest(&ordered), digest(&reversed));
    }

    #[test]
    fn constant_factors_fold_into_affine_gates() {
        let mut builder = BinaryCircuit::builder();
        let input = builder.input().unwrap();
        let true_bit = BinaryWire::constant(true);
        let false_bit = BinaryWire::constant(false);
        builder.and(&input, &true_bit).unwrap();
        builder.and(&false_bit, &input).unwrap();
        builder
            .assign(true_bit.clone(), Some([true_bit, input]))
            .unwrap();
        let circuit = builder.build();
        assert!(circuit.products.is_empty());
        for bit in [false, true] {
            assert_eq!(circuit.evaluate(&[bit]).unwrap(), [bit, bit, false, !bit]);
        }
    }
}
