//! Binary circuits built from affine forms and quadratic gates over bits.

use std::{collections::HashMap, hash::BuildHasher, ops::Range, sync::Arc};

use ff::PrimeField;
use pasta_curves::Fp;

use super::layout::CellAddress;

mod span;
pub(super) mod word_additions;
use span::Span;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Wire {
    Witness(u32),
    Derived(u32),
}

impl Wire {
    fn absolute(self, [witness, derived]: [u32; 2]) -> Self {
        match self {
            Self::Witness(index) => Self::Witness(witness + index),
            Self::Derived(index) => Self::Derived(derived + index),
        }
    }
}

/// A relative wire offset with its kind in the high bit.
#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
struct PackedWireOffset(u32);

impl PackedWireOffset {
    const DERIVED: u32 = 1 << (u32::BITS - 1);
    // Reserve one encoding for offsets stored in the full-width side table.
    const WIDE: Self = Self(u32::MAX);

    fn pack(wire: Wire) -> Option<Self> {
        let (tag, offset) = match wire {
            Wire::Witness(offset) => (0, offset),
            Wire::Derived(offset) => (Self::DERIVED, offset),
        };
        let encoded = tag | offset;
        (offset < Self::DERIVED && encoded != Self::WIDE.0).then_some(Self(encoded))
    }

    fn unpack_inline(self) -> Wire {
        if self.0 & Self::DERIVED != 0 {
            Wire::Derived(self.0 & !Self::DERIVED)
        } else {
            Wire::Witness(self.0)
        }
    }

    fn unpack(self) -> Option<Wire> {
        (self.0 != Self::WIDE.0).then(|| self.unpack_inline())
    }
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
struct AffineBuilder {
    constant: bool,
    wires: Vec<Wire>,
}

impl AffineBuilder {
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
}

/// Encode consecutive blocks of `items`, on the pool when there is one.
fn encode_blocks<T: Sync>(
    items: &[T],
    block: usize,
    encode: impl Fn(&[T]) -> Vec<u8> + Sync + Send,
) -> Vec<Vec<u8>> {
    #[cfg(feature = "multicore")]
    {
        use maybe_rayon::prelude::*;
        items.par_chunks(block).map(encode).collect()
    }
    #[cfg(not(feature = "multicore"))]
    {
        items.chunks(block).map(encode).collect()
    }
}

/// An affine form over committed bits and earlier derived forms.
#[derive(Clone, Debug)]
pub(crate) struct Affine {
    span: Span,
    bases: [u32; 2],
}

impl Affine {
    pub(crate) fn constant(&self) -> bool {
        self.span.constant()
    }
}

/// A bit or an affine XOR expression belonging to one circuit builder.
///
/// Wires cannot be constructed from unchecked indices. Constants can be used with
/// any builder; all other wires can only be used with their original builder.
#[derive(Clone, Debug, Default)]
pub struct BinaryWire {
    value: AffineBuilder,
    owner: Option<Arc<()>>,
}

impl BinaryWire {
    /// A constant bit that does not allocate a committed slot.
    pub fn constant(value: bool) -> Self {
        Self {
            value: AffineBuilder {
                constant: value,
                wires: Vec::new(),
            },
            owner: None,
        }
    }

    /// The bit value when this wire is a literal constant.
    pub fn constant_value(&self) -> Option<bool> {
        self.value.wires.is_empty().then_some(self.value.constant)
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
}

/// A contiguous, little-endian group of bits bound to a field cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) start: usize,
    pub(crate) bits: usize,
    pub(crate) cell: CellAddress,
    // Checked against the advice column at key generation. The digest commits
    // to the gates and bindings themselves, independently of this check.
    pub(crate) context: Box<[u8]>,
}

/// A binary relation and its connections to cells in a field circuit.
///
/// Inputs are supplied in allocation order. Gate outputs occupy the same bit
/// vector as inputs, and are evaluated in construction order. Empty circuits and
/// circuits containing only affine gates are supported.
#[derive(Clone, Debug, Default)]
pub struct BinaryCircuit {
    pub(crate) gates: Vec<Gate>,
    pub(crate) products: Vec<u32>,
    // Only the gates in `products` have factor pairs, in the same order.
    product_factors: Vec<[Affine; 2]>,
    pub(crate) derived: Vec<Affine>,
    // Gate index and inclusive last derived-wire index at each prefix change.
    derivation_steps: Vec<(u32, u32)>,
    wire_offsets: Vec<PackedWireOffset>,
    wide_wire_offsets: HashMap<usize, Wire>,
    wide_spans: Vec<Range<usize>>,
    pub(crate) bits: usize,
    pub(crate) inputs: Vec<u32>,
    pub(crate) bindings: Vec<Binding>,
    pub(crate) additions: Vec<word_additions::Addition>,
    // Effective constants after substituting the derived wires, in gate,
    // left-factor and right-factor order. Derived from the hashed circuit.
    projected_constants: [Vec<u64>; 3],
}

impl BinaryCircuit {
    fn project_constants(&self) -> [Vec<u64>; 3] {
        let mut derived = Vec::with_capacity(self.derived.len());
        let evaluate = |affine: &Affine, derived: &[bool]| {
            self.fold_wires(affine, affine.constant(), |value, wire| match wire {
                Wire::Witness(_) => value,
                Wire::Derived(i) => value ^ derived[i as usize],
            })
        };
        for affine in &self.derived {
            derived.push(evaluate(affine, &derived));
        }
        let pack = |flags: &mut dyn Iterator<Item = bool>| {
            let mut words = Vec::new();
            for (i, flag) in flags.enumerate() {
                if flag {
                    if i / 64 >= words.len() {
                        words.resize(i / 64 + 1, 0);
                    }
                    words[i / 64] |= 1 << (i % 64);
                }
            }
            words.shrink_to_fit();
            words
        };
        let gates = pack(&mut self.gates.iter().map(|g| evaluate(&g.linear, &derived)));
        let [left, right] = [0, 1].map(|factor| {
            pack(
                &mut self
                    .product_factors
                    .iter()
                    .map(|f| evaluate(&f[factor], &derived)),
            )
        });
        [gates, left, right]
    }

    pub(crate) fn projection_constant_indices(&self) -> [impl Iterator<Item = usize> + '_; 3] {
        self.projected_constants.each_ref().map(|words| {
            words.iter().copied().enumerate().flat_map(|(i, mut bits)| {
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let position = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(i * 64 + position)
                })
            })
        })
    }

    fn store_wires(&mut self, wires: Vec<Wire>) -> Range<usize> {
        let start = self.wire_offsets.len();
        let wide = &mut self.wide_wire_offsets;
        self.wire_offsets
            .extend(wires.into_iter().enumerate().map(|(i, wire)| {
                PackedWireOffset::pack(wire).unwrap_or_else(|| {
                    wide.insert(start + i, wire);
                    PackedWireOffset::WIDE
                })
            }));
        start..self.wire_offsets.len()
    }

    fn offsets(&self, range: Range<usize>) -> impl ExactSizeIterator<Item = Wire> + '_ {
        let start = range.start;
        self.wire_offsets[range]
            .iter()
            .copied()
            .enumerate()
            .map(move |(i, offset)| {
                offset
                    .unpack()
                    .unwrap_or_else(|| self.wide_wire_offsets[&(start + i)])
            })
    }

    pub(crate) fn wires(&self, affine: &Affine) -> impl ExactSizeIterator<Item = Wire> + '_ {
        let bases = affine.bases;
        self.offsets(affine.span.range(&self.wide_spans))
            .map(move |wire| wire.absolute(bases))
    }

    #[inline]
    pub(crate) fn fold_wires<B>(
        &self,
        affine: &Affine,
        init: B,
        mut f: impl FnMut(B, Wire) -> B,
    ) -> B {
        if self.wide_wire_offsets.is_empty() {
            let range = affine.span.range(&self.wide_spans);
            // With an empty wide-offset table, every entry is inline.
            self.wire_offsets[range].iter().fold(init, |acc, offset| {
                f(acc, offset.unpack_inline().absolute(affine.bases))
            })
        } else {
            self.wires(affine).fold(init, f)
        }
    }

    fn evaluate_affine(&self, affine: &Affine, values: &[bool]) -> bool {
        self.fold_wires(affine, affine.constant(), |sum, wire| {
            let index = match wire {
                Wire::Witness(index) => index as usize,
                Wire::Derived(index) => self.bits + index as usize,
            };
            sum ^ values[index]
        })
    }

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
        // Append derived values in evaluation order so future values remain
        // outside the initialized witness buffer.
        let capacity = self
            .bits
            .checked_add(self.derived.len())
            .ok_or("binary witness too large")?;
        let mut bits = Vec::with_capacity(capacity);
        bits.resize(self.bits, false);
        for (&slot, &value) in self.inputs.iter().zip(values) {
            bits[slot as usize] = value;
        }
        let mut additions = self.additions.iter().peekable();
        for (index, (gate, factors, through)) in self.scheduled_gates().enumerate() {
            while let Some(addition) = additions.next_if(|add| add.before_gate == index) {
                addition.evaluate(&mut bits[..self.bits]);
            }
            for affine in &self.derived[bits.len() - self.bits..through] {
                bits.push(self.evaluate_affine(affine, &bits));
            }
            let product = factors.is_some_and(|[a, b]| {
                let a = self.evaluate_affine(a, &bits);
                let b = self.evaluate_affine(b, &bits);
                record([a, b]);
                a & b
            });
            bits[gate.output as usize] = self.evaluate_affine(&gate.linear, &bits) ^ product;
        }
        for addition in additions {
            addition.evaluate(&mut bits[..self.bits]);
        }
        bits.truncate(self.bits);
        Ok(bits)
    }

    pub(crate) fn gates_with_products(
        &self,
    ) -> impl ExactSizeIterator<Item = (&Gate, Option<&[Affine; 2]>)> {
        self.gates_in(0..self.gates.len()).1
    }

    /// Iterate over a contiguous block of gates with its first product index.
    pub(crate) fn gates_in(
        &self,
        range: Range<usize>,
    ) -> (
        usize,
        impl ExactSizeIterator<Item = (&Gate, Option<&[Affine; 2]>)>,
    ) {
        assert_eq!(self.products.len(), self.product_factors.len());
        let gate_start = range.start;
        let product_start = self
            .products
            .partition_point(|&gate| (gate as usize) < gate_start);
        let mut products = self.products[product_start..]
            .iter()
            .copied()
            .zip(&self.product_factors[product_start..]);
        let mut next = products.next();
        let gates = range.clone().zip(&self.gates[range]).map(move |(i, gate)| {
            let factors = match next {
                Some((index, factors)) if index as usize == i => {
                    next = products.next();
                    Some(factors)
                }
                _ => None,
            };
            (gate, factors)
        });
        (product_start, gates)
    }

    fn scheduled_gates(&self) -> impl Iterator<Item = (&Gate, Option<&[Affine; 2]>, usize)> {
        let mut schedule = self.derivation_steps.iter().copied();
        let mut next = schedule.next();
        let mut through = 0;
        self.gates_with_products()
            .enumerate()
            .map(move |(i, (gate, factors))| {
                if let Some((index, last)) = next {
                    if index as usize == i {
                        through = last as usize + 1;
                        next = schedule.next();
                    }
                }
                (gate, factors, through)
            })
    }

    pub(crate) fn absorb(&self, hash: &mut blake3::Hasher) {
        let hash = &mut crate::plonk::hinoki::transcript::BufferedHasher::new(hash);
        let has_derived = !self.derived.is_empty();
        let affine = |out: &mut Vec<u8>, value: &Affine| {
            out.push(u8::from(value.constant()));
            let wires = self.wires(value);
            out.extend_from_slice(&(wires.len() as u64).to_le_bytes());
            for wire in wires {
                let (tag, index) = match wire {
                    Wire::Witness(slot) => (0, slot),
                    Wire::Derived(index) => (1, index),
                };
                if has_derived {
                    out.push(tag);
                }
                out.extend_from_slice(&index.to_le_bytes());
            }
        };
        // Blocks are encoded on the pool and hashed in their order, so the
        // digest is that of one pass over the same bytes.
        const BLOCK: usize = 4096;
        let window = BLOCK * 4 * crate::multicore::current_num_threads().max(1);
        if has_derived {
            hash.update(b"bitz-binary-circuit-v2");
            hash.update(&(self.derived.len() as u64).to_le_bytes());
            for values in self.derived.chunks(window) {
                let blocks = encode_blocks(values, BLOCK, |values| {
                    let mut out = Vec::new();
                    for value in values {
                        affine(&mut out, value);
                    }
                    out
                });
                for block in blocks {
                    hash.update_block(&block);
                }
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
        let scheduled: Vec<_> = self.scheduled_gates().collect();
        for gates in scheduled.chunks(window) {
            let blocks = encode_blocks(gates, BLOCK, |gates| {
                let mut out = Vec::new();
                for &(gate, factors, through) in gates {
                    out.extend_from_slice(&gate.output.to_le_bytes());
                    if has_derived {
                        out.extend_from_slice(&(through as u64).to_le_bytes());
                    }
                    affine(&mut out, &gate.linear);
                    out.push(u8::from(factors.is_some()));
                    if let Some([left, right]) = factors {
                        affine(&mut out, left);
                        affine(&mut out, right);
                    }
                }
                out
            });
            for block in blocks {
                hash.update_block(&block);
            }
        }
        if !self.additions.is_empty() {
            hash.update(b"bitz-word-additions-v1");
            hash.update(&(self.additions.len() as u64).to_le_bytes());
            for addition in &self.additions {
                addition.absorb(hash.hasher());
            }
        }
        hash.update(&(self.bindings.len() as u64).to_le_bytes());
        for binding in &self.bindings {
            for value in [binding.start, binding.bits, binding.cell.0, binding.cell.1] {
                hash.update(&(value as u64).to_le_bytes());
            }
        }
    }

    fn bind_range(
        &mut self,
        cell: CellAddress,
        start: usize,
        bits: usize,
        context: &[u8],
    ) -> Result<(), &'static str> {
        if bits == 0 || bits > Fp::NUM_BITS as usize {
            return Err("binary binding width must be between 1 and Fp::NUM_BITS");
        }
        if start.checked_add(bits).is_none_or(|end| end > self.bits) {
            return Err("binary binding range out of bounds");
        }
        self.bindings.push(Binding {
            start,
            bits,
            cell,
            context: context.into(),
        });
        Ok(())
    }
}

/// A multiply-and-fold hash for the builder's own tables, whose keys are wire
/// lists that the builder made itself. Each word is mixed in one multiplication.
#[derive(Clone, Copy, Debug, Default)]
struct FormHasher(u64);

impl std::hash::Hasher for FormHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    #[inline]
    fn write_u64(&mut self, word: u64) {
        let mixed = u128::from(self.0.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ word)
            * u128::from(0x2545_f491_4f6c_dd1du64);
        self.0 = (mixed as u64) ^ ((mixed >> 64) as u64);
    }
    #[inline]
    fn write_u8(&mut self, word: u8) {
        self.write_u64(word.into());
    }
    #[inline]
    fn write_u32(&mut self, word: u32) {
        self.write_u64(word.into());
    }
    #[inline]
    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }
    #[inline]
    fn write_isize(&mut self, word: isize) {
        self.write_u64(word as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

type FormBuild = std::hash::BuildHasherDefault<FormHasher>;

/// Constructs a binary circuit while checking every wire's origin and range.
#[derive(Debug, Default)]
pub struct BinaryCircuitBuilder {
    circuit: BinaryCircuit,
    owner: Arc<()>,
    shared_forms: HashMap<u64, Span, FormBuild>,
    fold_constants: bool,
    word_addition_budgets: [usize; 2],
    word_operands: HashMap<AffineBuilder, u32, FormBuild>,
}

impl BinaryCircuitBuilder {
    /// Construct an empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enable constant folding in participating hash gadgets.
    ///
    /// This can change the allocated wire layout and the resulting circuit digest.
    pub fn with_constant_folding(mut self) -> Self {
        self.fold_constants = true;
        self
    }

    /// Whether participating hash gadgets should fold constant inputs.
    pub fn folds_constants(&self) -> bool {
        self.fold_constants
    }

    fn store_affine(&mut self, mut expression: AffineBuilder) -> Result<Affine, &'static str> {
        if expression.wires.is_empty() {
            return Ok(Affine {
                span: Span::new(0..0, expression.constant, &mut self.circuit.wide_spans)?,
                bases: [0; 2],
            });
        }

        // Reuse an ordered list of offsets across expressions at different indices.
        let mut bases = [u32::MAX; 2];
        for &wire in &expression.wires {
            match wire {
                Wire::Witness(index) => bases[0] = bases[0].min(index),
                Wire::Derived(index) => bases[1] = bases[1].min(index),
            }
        }
        for wire in &mut expression.wires {
            match wire {
                Wire::Witness(index) => *index -= bases[0],
                Wire::Derived(index) => *index -= bases[1],
            }
        }
        // A fingerprint finds a candidate. Compare the ordered wire kinds
        // and offsets before reusing its range.
        let fingerprint = self.shared_forms.hasher().hash_one(&expression.wires);
        let existing = self
            .shared_forms
            .get(&fingerprint)
            .filter(|span| {
                self.circuit
                    .offsets(span.range(&self.circuit.wide_spans))
                    .eq(expression.wires.iter().copied())
            })
            .copied();
        let span = if let Some(span) = existing {
            span
        } else {
            let range = self.circuit.store_wires(expression.wires);
            let span = Span::new(range, false, &mut self.circuit.wide_spans)?;
            self.shared_forms.entry(fingerprint).or_insert(span);
            span
        };
        Ok(Affine {
            span: span.with_constant(expression.constant),
            bases,
        })
    }

    /// Number of slots allocated so far.
    pub fn bit_count(&self) -> usize {
        self.circuit.bits
    }

    /// Check that a wire belongs to this builder or is a shared constant.
    pub fn validate(&self, wire: &BinaryWire) -> Result<(), &'static str> {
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
            value: AffineBuilder::bit(Wire::Witness(slot)),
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
        let affine = self.store_affine(wire.value)?;
        self.circuit.derived.push(affine);
        Ok(BinaryWire {
            value: AffineBuilder::bit(Wire::Derived(index)),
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
        let linear = self.store_affine(linear)?;
        let product = product
            .map(|[left, right]| -> Result<_, &'static str> {
                Ok([self.store_affine(left)?, self.store_affine(right)?])
            })
            .transpose()?;
        let output = self.slot()?;
        // Each gate allocates a slot, so the gate index also fits u32.
        let gate_index = self.circuit.gates.len();
        if let Some(factors) = product {
            self.circuit.products.push(gate_index as u32);
            self.circuit.product_factors.push(factors);
        }
        if let Some(last) = self.circuit.derived.len().checked_sub(1) {
            // `derive` checks each derived-wire index before adding it.
            let last = last as u32;
            let schedule = &mut self.circuit.derivation_steps;
            if schedule
                .last()
                .is_none_or(|&(_, previous)| previous != last)
            {
                schedule.push((gate_index as u32, last));
            }
        }
        self.circuit.gates.push(Gate { output, linear });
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
        self.bind_with_context(cell, wires, &[])
    }

    /// Bind wires as in [`Self::bind`], checking at key generation that `context`
    /// matches the one declared by the field circuit for this column.
    ///
    /// Use the same parameters here as in the operation that produced the wires.
    /// See [`ConstraintSystem::require_binary_binding_with_context`].
    ///
    /// [`ConstraintSystem::require_binary_binding_with_context`]: crate::plonk::ConstraintSystem::require_binary_binding_with_context
    pub fn bind_with_context(
        &mut self,
        cell: CellAddress,
        wires: &[BinaryWire],
        context: &[u8],
    ) -> Result<(), &'static str> {
        if wires.is_empty() || wires.len() > Fp::NUM_BITS as usize {
            return Err("binary binding width must be between 1 and Fp::NUM_BITS");
        }
        let start = self.wire_index(&wires[0])?;
        for (offset, wire) in wires.iter().enumerate() {
            if self.wire_index(wire)? != start + offset {
                return Err("binary binding slots must be contiguous");
            }
        }
        self.circuit.bind_range(cell, start, wires.len(), context)
    }

    /// Finish construction. All stored indices have already been checked.
    pub fn build(self) -> BinaryCircuit {
        let mut circuit = self.circuit;
        drop(self.shared_forms);
        circuit.projected_constants = circuit.project_constants();
        circuit.gates.shrink_to_fit();
        circuit.derived.shrink_to_fit();
        circuit.products.shrink_to_fit();
        circuit.product_factors.shrink_to_fit();
        circuit.derivation_steps.shrink_to_fit();
        circuit.wire_offsets.shrink_to_fit();
        circuit.wide_spans.shrink_to_fit();
        circuit.inputs.shrink_to_fit();
        circuit.bindings.shrink_to_fit();
        circuit.additions.shrink_to_fit();
        circuit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_packed_and_full_width_wire_offsets() {
        let limit = PackedWireOffset::DERIVED;
        let wires = [
            Wire::Witness(0),
            Wire::Derived(0),
            Wire::Witness(limit - 1),
            Wire::Derived(limit - 2),
            Wire::Derived(limit - 1),
            Wire::Witness(limit),
            Wire::Derived(limit),
            Wire::Witness(u32::MAX),
            Wire::Derived(u32::MAX),
        ];
        let mut circuit = BinaryCircuit::default();
        circuit.store_wires(vec![Wire::Witness(7)]);
        let range = circuit.store_wires(wires.to_vec());

        assert_eq!(std::mem::size_of::<PackedWireOffset>(), 4);
        assert_eq!(circuit.wide_wire_offsets.len(), 5);
        assert_eq!(range, 1..1 + wires.len());
        assert!(circuit.offsets(range).eq(wires));
    }

    #[test]
    fn shares_translated_lists_with_committed_and_derived_wires() {
        let mut builder = BinaryCircuit::builder();
        let inputs: [_; 6] = core::array::from_fn(|_| builder.input().unwrap());
        for (a, b, reversed) in [(0, 1, false), (2, 3, false), (4, 5, true)] {
            let parity = inputs[a].clone().xor(&inputs[b]).unwrap();
            let derived = builder.derive(parity).unwrap();
            let form = if reversed {
                derived.xor(&inputs[a]).unwrap()
            } else {
                inputs[a].clone().xor(&derived).unwrap()
            };
            builder.assign(form, None).unwrap();
        }
        let circuit = builder.build();
        assert_eq!(circuit.gates[0].linear.span, circuit.gates[1].linear.span);
        assert_ne!(circuit.gates[1].linear.span, circuit.gates[2].linear.span);
        let expected = [
            [Wire::Witness(0), Wire::Derived(0)],
            [Wire::Witness(2), Wire::Derived(1)],
            [Wire::Derived(2), Wire::Witness(4)],
        ];
        for (gate, expected) in circuit.gates.iter().zip(expected) {
            assert!(circuit.wires(&gate.linear).eq(expected));
        }
        let inputs = [true, true, false, true, false, false];
        assert_eq!(
            &circuit.evaluate(&inputs).unwrap()[inputs.len()..],
            &[true, true, false]
        );
    }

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
        assert!(circuit.bind_range((3, 8), usize::MAX, 1, &[]).is_err());
        assert!(circuit.bind_range((3, 8), circuit.bits, 1, &[]).is_err());
        assert!(circuit.bind_range((3, 8), 0, 0, &[]).is_err());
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
