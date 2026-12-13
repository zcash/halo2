//! Binary circuits built from affine forms and quadratic gates over bits.

use std::{
    collections::HashMap,
    hash::BuildHasher,
    num::NonZeroU64,
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

use ff::PrimeField;
use pasta_curves::Fp;
use smallvec::{smallvec, SmallVec};

use super::layout::CellAddress;

pub(crate) mod gf;
pub(crate) mod keccak;
mod span;
pub(super) mod word_additions;
use span::{Kind, Span};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Wire {
    Witness(u32),
    Derived(u32),
}

/// EXPERIMENT (engineering pass): the wires of a form are a `SmallVec`
/// (feature `union`: 24 bytes, the size of a `Vec`). Most forms have one
/// or two wires; they need no heap allocation. The
/// list of wires and its order are the list and the order of the `Vec`
/// before, and the hash of a `SmallVec` is the hash of its slice, as for a
/// `Vec`.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
struct AffineBuilder {
    constant: bool,
    wires: SmallVec<[Wire; 2]>,
}

impl AffineBuilder {
    fn bit(wire: Wire) -> Self {
        Self {
            constant: false,
            wires: smallvec![wire],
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

/// An affine form over committed bits and earlier derived forms.
///
/// EXPERIMENT (prover memory): a form has one base (8 bytes for a form, 12
/// before). The span tells the kind of the wires of the form (`Kind`). A
/// form with wires of one kind holds the base of these wires. A form with
/// both kinds holds the place of its two bases in
/// `BinaryCircuit::mixed_bases`. A gate has 28 bytes (40 before).
#[derive(Clone, Debug)]
pub(crate) struct Affine {
    span: Span,
    base: u32,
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
    owner: Option<Owner>,
}

impl BinaryWire {
    /// A constant bit that does not allocate a committed slot.
    pub fn constant(value: bool) -> Self {
        Self {
            value: AffineBuilder {
                constant: value,
                wires: SmallVec::new(),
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
            if left != right {
                return Err("binary wire belongs to another builder");
            }
        }
        Ok(Self {
            value: self.value.xor(&rhs.value),
            owner: self.owner.or_else(|| rhs.owner.clone()),
        })
    }
}

/// EXPERIMENT (engineering pass): the identity of a builder. A wire and a
/// GF word name their builder, so a builder refuses the wires of another
/// one. Each new builder takes the next number of a global counter, so two
/// builders never have the same number (the `Arc<()>` of the base gave the
/// same check). A number is `Copy`: a clone of a wire does not touch an
/// atomic count.
///
/// The number is not zero, so `Option<Owner>` has 8 bytes, as the
/// `Option<Arc<()>>` before: a wire keeps its size of 40 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Owner(NonZeroU64);

impl Default for Owner {
    /// A new identity, never given before in this process.
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // The counter starts at one and a process makes far fewer than
        // 2^64 builders, so the number is never zero. The fallback is the
        // number one, which only a wrapped counter could reach.
        Self(NonZeroU64::new(NEXT.fetch_add(1, Ordering::Relaxed)).unwrap_or(NonZeroU64::MIN))
    }
}

/// EXPERIMENT (engineering pass): the failure of
/// [`BinaryCircuitBuilder::xor_assign`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum XorAssignError {
    /// A wire belongs to another builder.
    OtherBuilder,
    /// A wire names a slot or a derived form that does not exist yet.
    OutOfRange,
}

impl std::fmt::Display for XorAssignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OtherBuilder => write!(f, "binary wire belongs to another builder"),
            Self::OutOfRange => write!(f, "binary wire index out of range"),
        }
    }
}

impl std::error::Error for XorAssignError {}

/// In characteristic two the output equals linear + left * right.
#[derive(Clone, Debug)]
pub(crate) struct Gate {
    pub(crate) output: u32,
    pub(crate) linear: Affine,
    pub(crate) product: Option<[Affine; 2]>,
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
    pub(crate) derived: Vec<Affine>,
    // Record consecutive groups of derivations once, at the gate where
    // the evaluated prefix advances.
    derivation_steps: Vec<(usize, usize)>,
    wire_offsets: Vec<Wire>,
    wide_spans: Vec<Range<usize>>,
    /// EXPERIMENT (prover memory): the witness base and the derived base
    /// of each form that has wires of both kinds.
    mixed_bases: Vec<[u32; 2]>,
    pub(crate) bits: usize,
    pub(crate) inputs: Vec<u32>,
    pub(crate) bindings: Vec<Binding>,
    pub(crate) additions: Vec<word_additions::Addition>,
    /// EXPERIMENT (GF rows): the products of words in GF(2^128).
    pub(crate) gf_rows: gf::Rows,
    /// EXPERIMENT (Keccak GKR): the Keccak-f\[1600\] permutations.
    pub(crate) keccak: keccak::Permutations,
    /// EXPERIMENT (exponent rows): the powers of public bases.
    pub(crate) gf_exps: gf::exp::ExpRows,
}

impl BinaryCircuit {
    fn store_wires(&mut self, wires: impl IntoIterator<Item = Wire>) -> Range<usize> {
        let start = self.wire_offsets.len();
        self.wire_offsets.extend(wires);
        start..self.wire_offsets.len()
    }

    fn offsets(&self, range: Range<usize>) -> impl ExactSizeIterator<Item = Wire> + '_ {
        self.wire_offsets[range].iter().copied()
    }

    /// The base of the witness wires and the base of the derived wires of
    /// a form. A form reads only the base of a kind that it has.
    #[inline(always)]
    fn bases(&self, affine: &Affine) -> [u32; 2] {
        // Most forms have no derived wire: one test and no table.
        if affine.span.kind() == Kind::Witness {
            return [affine.base, 0];
        }
        self.other_bases(affine)
    }

    /// `bases` for a form with a derived wire.
    #[cold]
    #[inline(never)]
    fn other_bases(&self, affine: &Affine) -> [u32; 2] {
        match affine.span.kind() {
            Kind::Mixed => self
                .mixed_bases
                .get(affine.base as usize)
                .copied()
                // `store_affine` made the entry of this form.
                .unwrap_or_default(),
            _ => [0, affine.base],
        }
    }

    pub(crate) fn wires(&self, affine: &Affine) -> impl ExactSizeIterator<Item = Wire> + '_ {
        let [witness, derived] = self.bases(affine);
        self.offsets(affine.span.range(&self.wide_spans))
            .map(move |wire| match wire {
                Wire::Witness(index) => Wire::Witness(witness + index),
                Wire::Derived(index) => Wire::Derived(derived + index),
            })
    }

    fn evaluate_affine(&self, affine: &Affine, values: &[bool]) -> bool {
        let [witness, derived] = self.bases(affine);
        let derived_start = self.bits;
        self.offsets(affine.span.range(&self.wide_spans))
            .fold(affine.constant(), |sum, wire| {
                let index = match wire {
                    Wire::Witness(index) => (witness + index) as usize,
                    Wire::Derived(index) => derived_start + (derived + index) as usize,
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
        let mut additions = self.additions.iter().enumerate().peekable();
        // EXPERIMENT (GF rows): set the output word of each product row that
        // was made before the given gate and the given word addition.
        let mut next_row = 0;
        // EXPERIMENT (Keccak GKR): the permutations run in the same order.
        // A permutation runs before each row that was made after it.
        // EXPERIMENT (exponent rows): the exponent rows run in the same
        // order too. An exponent row names the product row and the
        // permutation that follow it.
        let mut next_keccak = 0;
        let mut next_exp = 0;
        let has_rows =
            !self.gf_rows.is_empty() || !self.keccak.is_empty() || !self.gf_exps.is_empty();
        let mut gf_rows = |bits: &mut [bool], gate: usize, addition: usize| {
            if !has_rows {
                return;
            }
            loop {
                if self
                    .gf_exps
                    .ready(next_exp, gate, addition, next_row, next_keccak)
                {
                    self.gf_exps.assign(next_exp, bits);
                    next_exp += 1;
                } else if self.keccak.ready(next_keccak, gate, addition, next_row) {
                    self.keccak.assign(next_keccak, bits);
                    next_keccak += 1;
                } else if self.gf_rows.ready(next_row, gate, addition) {
                    self.gf_rows.assign(next_row, bits);
                    next_row += 1;
                } else {
                    break;
                }
            }
        };
        for (index, (gate, through)) in self.scheduled_gates().enumerate() {
            while let Some((order, addition)) =
                additions.next_if(|(_, add)| add.before_gate == index)
            {
                gf_rows(&mut bits[..self.bits], index, order);
                addition.evaluate(&mut bits[..self.bits]);
            }
            gf_rows(&mut bits[..self.bits], index, usize::MAX);
            for affine in &self.derived[bits.len() - self.bits..through] {
                bits.push(self.evaluate_affine(affine, &bits));
            }
            let product = gate.product.as_ref().is_some_and(|[a, b]| {
                let a = self.evaluate_affine(a, &bits);
                let b = self.evaluate_affine(b, &bits);
                record([a, b]);
                a & b
            });
            bits[gate.output as usize] = self.evaluate_affine(&gate.linear, &bits) ^ product;
        }
        for (order, addition) in additions {
            gf_rows(&mut bits[..self.bits], usize::MAX, order);
            addition.evaluate(&mut bits[..self.bits]);
        }
        gf_rows(&mut bits[..self.bits], usize::MAX, usize::MAX);
        bits.truncate(self.bits);
        Ok(bits)
    }

    fn scheduled_gates(&self) -> impl Iterator<Item = (&Gate, usize)> {
        let mut schedule = self.derivation_steps.iter().copied().peekable();
        let mut through = 0;
        self.gates.iter().enumerate().map(move |(i, gate)| {
            if let Some((_, count)) = schedule.next_if(|(gate, _)| *gate == i) {
                through = count;
            }
            (gate, through)
        })
    }

    pub(crate) fn absorb(&self, hash: &mut blake3::Hasher) {
        let has_derived = !self.derived.is_empty();
        let affine = |hash: &mut blake3::Hasher, value: &Affine| {
            hash.update(&[u8::from(value.constant())]);
            let wires = self.wires(value);
            hash.update(&(wires.len() as u64).to_le_bytes());
            for wire in wires {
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
        for (gate, through) in self.scheduled_gates() {
            hash.update(&gate.output.to_le_bytes());
            if has_derived {
                hash.update(&(through as u64).to_le_bytes());
            }
            affine(hash, &gate.linear);
            hash.update(&[u8::from(gate.product.is_some())]);
            if let Some([left, right]) = &gate.product {
                affine(hash, left);
                affine(hash, right);
            }
        }
        if !self.additions.is_empty() {
            hash.update(b"bitz-word-additions-v1");
            hash.update(&(self.additions.len() as u64).to_le_bytes());
            for addition in &self.additions {
                addition.absorb(hash);
            }
        }
        if !self.gf_rows.is_empty() {
            self.gf_rows.absorb(hash);
        }
        if !self.gf_exps.is_empty() {
            self.gf_exps.absorb(hash);
        }
        if !self.keccak.is_empty() {
            self.keccak.absorb(hash);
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
        self.check_range(start, bits)?;
        self.bindings.push(Binding {
            start,
            bits,
            cell,
            context: context.into(),
        });
        Ok(())
    }

    /// Check the range of a binding.
    fn check_range(&self, start: usize, bits: usize) -> Result<(), &'static str> {
        if bits == 0 || bits > Fp::NUM_BITS as usize {
            return Err("binary binding width must be between 1 and Fp::NUM_BITS");
        }
        if start.checked_add(bits).is_none_or(|end| end > self.bits) {
            return Err("binary binding range out of bounds");
        }
        Ok(())
    }
}

/// EXPERIMENT (prover memory): the sizes of a circuit, or of a circuit
/// under construction (`BinaryCircuitBuilder::counts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CircuitCounts {
    bits: usize,
    inputs: usize,
    gates: usize,
    products: usize,
    derived: usize,
    additions: usize,
    gf_rows: usize,
    gf_exps: usize,
    permutations: usize,
}

impl CircuitCounts {
    /// The input bits and the gate output bits.
    pub fn bits(&self) -> usize {
        self.bits
    }

    /// The input bits.
    pub fn inputs(&self) -> usize {
        self.inputs
    }

    /// The bit gates.
    pub fn gates(&self) -> usize {
        self.gates
    }

    /// The bit gates with a product.
    pub fn products(&self) -> usize {
        self.products
    }

    /// The derived forms.
    pub fn derived(&self) -> usize {
        self.derived
    }

    /// The word additions.
    pub fn additions(&self) -> usize {
        self.additions
    }

    /// The product rows of words in GF(2^128).
    pub fn gf_rows(&self) -> usize {
        self.gf_rows
    }

    /// The exponent rows.
    pub fn gf_exps(&self) -> usize {
        self.gf_exps
    }

    /// The Keccak-f\[1600\] permutations.
    pub fn permutations(&self) -> usize {
        self.permutations
    }
}

impl BinaryCircuit {
    /// EXPERIMENT (prover memory): the sizes of this circuit.
    pub fn counts(&self) -> CircuitCounts {
        CircuitCounts {
            bits: self.bits,
            inputs: self.inputs.len(),
            gates: self.gates.len(),
            products: self.products.len(),
            derived: self.derived.len(),
            additions: self.additions.len(),
            gf_rows: self.gf_rows.rows.len(),
            gf_exps: self.gf_exps.rows.len(),
            permutations: self.keccak.len(),
        }
    }
}

/// Constructs a binary circuit while checking every wire's origin and range.
#[derive(Debug, Default)]
pub struct BinaryCircuitBuilder {
    circuit: BinaryCircuit,
    /// EXPERIMENT (prover memory): `Some` for a builder that stores no
    /// circuit (`slots_only`): the sizes of what a full builder stores.
    /// The field `bits` is not in use: `circuit.bits` counts the slots.
    slots_only: Option<CircuitCounts>,
    owner: Owner,
    shared_forms: HashMap<u64, Range<usize>>,
    fold_constants: bool,
    word_addition_budgets: [usize; 2],
    word_operands: HashMap<AffineBuilder, u32>,
    /// EXPERIMENT (GF rows): the index of each word in `gf_rows.words`.
    gf_words: HashMap<u32, u32>,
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

    /// EXPERIMENT (prover memory): make room for a known number of gates.
    /// Without this call the gate list grows by a factor of two each time
    /// it is full. Its capacity is then up to two times its length, and a
    /// growth holds the old list and the new list.
    pub fn reserve_gates(&mut self, gates: usize) {
        if self.slots_only.is_some() {
            return;
        }
        let more = gates.saturating_sub(self.circuit.gates.len());
        self.circuit.gates.reserve_exact(more);
    }

    /// EXPERIMENT (prover memory): a builder that stores no circuit.
    ///
    /// It gives each input, each gate output, each word and each
    /// permutation output the slot that a full builder gives, and it
    /// makes each check of a wire. It stores no gate, no form, no row and
    /// no permutation: it counts them (`counts`). `build` then gives a
    /// circuit that holds only the number of bits.
    ///
    /// Use: a prover that has the key of the circuit builds the circuit
    /// again only to place its input values. The key holds the circuit.
    /// The caller must compare `counts` with the counts of the circuit of
    /// the key (`BinaryCircuit::counts`).
    pub fn slots_only(mut self) -> Self {
        self.slots_only = Some(CircuitCounts::default());
        self
    }

    /// EXPERIMENT (prover memory): the sizes of the circuit so far. A
    /// full builder and a builder with slots only give the same counts
    /// for the same calls.
    pub fn counts(&self) -> CircuitCounts {
        match self.slots_only {
            Some(counts) => CircuitCounts {
                bits: self.circuit.bits,
                ..counts
            },
            None => self.circuit.counts(),
        }
    }

    /// The number of derived forms so far.
    fn derived_len(&self) -> usize {
        self.slots_only
            .map_or(self.circuit.derived.len(), |counts| counts.derived)
    }

    fn store_affine(&mut self, mut expression: AffineBuilder) -> Result<Affine, &'static str> {
        if expression.wires.is_empty() {
            return Ok(Affine {
                span: Span::new(
                    0..0,
                    expression.constant,
                    Kind::Witness,
                    &mut self.circuit.wide_spans,
                )?,
                base: 0,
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
            .filter(|range| {
                self.circuit
                    .offsets((*range).clone())
                    .eq(expression.wires.iter().copied())
            })
            .cloned();
        let range = existing.unwrap_or_else(|| {
            let range = self.circuit.store_wires(expression.wires);
            self.shared_forms
                .entry(fingerprint)
                .or_insert(range.clone());
            range
        });
        // A base is `u32::MAX` when the form has no wire of its kind.
        let (kind, base) = match bases {
            [witness, u32::MAX] => (Kind::Witness, witness),
            [u32::MAX, derived] => (Kind::Derived, derived),
            both => {
                let place = u32::try_from(self.circuit.mixed_bases.len())
                    .map_err(|_| "too many affine forms with witness and derived wires")?;
                self.circuit.mixed_bases.push(both);
                (Kind::Mixed, place)
            }
        };
        Ok(Affine {
            span: Span::new(
                range,
                expression.constant,
                kind,
                &mut self.circuit.wide_spans,
            )?,
            base,
        })
    }

    /// Number of slots allocated so far.
    pub fn bit_count(&self) -> usize {
        self.circuit.bits
    }

    /// Check that a wire belongs to this builder or is a shared constant.
    pub fn validate(&self, wire: &BinaryWire) -> Result<(), &'static str> {
        if let Some(owner) = &wire.owner {
            if owner != &self.owner {
                return Err("binary wire belongs to another builder");
            }
        }
        if wire.value.wires.iter().any(|&wire| match wire {
            Wire::Witness(slot) => slot as usize >= self.circuit.bits,
            Wire::Derived(index) => index as usize >= self.derived_len(),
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

    /// EXPERIMENT (engineering pass): the checks of `validate`, with a
    /// typed error.
    fn check_wire(&self, wire: &BinaryWire) -> Result<(), XorAssignError> {
        if let Some(owner) = &wire.owner {
            if owner != &self.owner {
                return Err(XorAssignError::OtherBuilder);
            }
        }
        if wire.value.wires.iter().any(|&wire| match wire {
            Wire::Witness(slot) => slot as usize >= self.circuit.bits,
            Wire::Derived(index) => index as usize >= self.derived_len(),
        }) {
            return Err(XorAssignError::OutOfRange);
        }
        Ok(())
    }

    /// EXPERIMENT (engineering pass): `*sum = self.xor(sum, rhs)` without a
    /// copy of `sum`. A loop that adds many wires to one sum with `xor`
    /// copies the sum in each step, so its cost grows with the square of
    /// the number of wires. The result is the result of `xor`: the same
    /// wires in the same order, the same constant and the same owner. On a
    /// failure `sum` does not change.
    pub fn xor_assign(&self, sum: &mut BinaryWire, rhs: &BinaryWire) -> Result<(), XorAssignError> {
        self.check_wire(sum)?;
        self.check_wire(rhs)?;
        let value = std::mem::take(&mut sum.value);
        sum.value = value.xor(&rhs.value);
        if sum.owner.is_none() {
            sum.owner = rhs.owner.clone();
        }
        Ok(())
    }

    /// Allocate an input bit, supplied in this method's call order.
    pub fn input(&mut self) -> Result<BinaryWire, &'static str> {
        let slot = self.slot()?;
        match &mut self.slots_only {
            Some(counts) => counts.inputs += 1,
            None => self.circuit.inputs.push(slot),
        }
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
            .derived_len()
            .try_into()
            .map_err(|_| "too many binary derivations")?;
        match &mut self.slots_only {
            Some(counts) => counts.derived += 1,
            None => {
                let affine = self.store_affine(wire.value)?;
                self.circuit.derived.push(affine);
            }
        }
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
        // EXPERIMENT (prover memory): a builder with slots only gives the
        // output slot and counts the gate.
        if let Some(counts) = &mut self.slots_only {
            counts.gates += 1;
            counts.products += usize::from(product.is_some());
            let output = self.slot()?;
            return Ok(self.wire(output));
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
        if product.is_some() {
            self.circuit.products.push(gate_index as u32);
        }
        let through = self.circuit.derived.len();
        let schedule = &mut self.circuit.derivation_steps;
        if through != schedule.last().map_or(0, |&(_, count)| count) {
            schedule.push((gate_index, through));
        }
        self.circuit.gates.push(Gate {
            output,
            linear,
            product,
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
        // EXPERIMENT (prover memory): a builder with slots only checks
        // the range and stores no binding.
        if self.slots_only.is_some() {
            return self.circuit.check_range(start, wires.len());
        }
        self.circuit.bind_range(cell, start, wires.len(), context)
    }

    /// Finish construction. All stored indices have already been checked.
    pub fn build(self) -> BinaryCircuit {
        let mut circuit = self.circuit;
        drop(self.shared_forms);
        circuit.gates.shrink_to_fit();
        circuit.derived.shrink_to_fit();
        circuit.products.shrink_to_fit();
        circuit.derivation_steps.shrink_to_fit();
        circuit.wire_offsets.shrink_to_fit();
        circuit.wide_spans.shrink_to_fit();
        circuit.mixed_bases.shrink_to_fit();
        circuit.gf_rows.shrink_to_fit();
        circuit.keccak.shrink_to_fit();
        circuit.gf_exps.shrink_to_fit();
        circuit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// EXPERIMENT (engineering pass): a wire keeps the size of the base
    /// (a `Vec` of wires and an `Option<Arc<()>>`): 40 bytes.
    #[test]
    fn a_wire_has_forty_bytes() {
        assert_eq!(std::mem::size_of::<Option<Owner>>(), 8);
        assert_eq!(std::mem::size_of::<AffineBuilder>(), 32);
        assert_eq!(std::mem::size_of::<BinaryWire>(), 40);
    }

    /// EXPERIMENT (engineering pass): `xor_assign` gives the result of
    /// `xor`: the same wires in the same order, the same constant and the
    /// same owner. A wire of another builder fails and leaves the sum.
    #[test]
    fn xor_assign_is_xor_in_place() {
        let mut builder = BinaryCircuit::builder();
        let inputs: Vec<_> = (0..6).map(|_| builder.input().unwrap()).collect();
        let derived = builder
            .derive(inputs[0].clone().xor(&inputs[1]).unwrap())
            .unwrap();
        // Terms with repeats (a wire leaves the sum), constants and a
        // derived wire.
        let terms = [
            BinaryWire::constant(true),
            inputs[2].clone(),
            inputs[3].clone(),
            derived.clone(),
            inputs[2].clone(),
            inputs[4].clone().xor(&inputs[5]).unwrap(),
            BinaryWire::constant(true),
            inputs[3].clone(),
            inputs[5].clone(),
            BinaryWire::constant(true),
        ];
        let mut by_xor = BinaryWire::default();
        let mut in_place = BinaryWire::default();
        for term in &terms {
            by_xor = builder.xor(&by_xor, term).unwrap();
            builder.xor_assign(&mut in_place, term).unwrap();
            assert_eq!(in_place.value, by_xor.value);
            assert_eq!(in_place.owner, by_xor.owner);
        }
        let mut other = BinaryCircuit::builder();
        let foreign = other.input().unwrap();
        let before = in_place.value.clone();
        assert_eq!(
            builder.xor_assign(&mut in_place, &foreign),
            Err(XorAssignError::OtherBuilder)
        );
        assert_eq!(in_place.value, before);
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

    /// EXPERIMENT (prover memory): a gate has 28 bytes and a form has 8.
    /// A form with wires of both kinds keeps its two bases in the side
    /// table, and each kind of form gives its wires back.
    #[test]
    fn a_gate_is_compact_and_each_kind_of_form_keeps_its_wires() {
        assert_eq!(std::mem::size_of::<Affine>(), 8);
        assert_eq!(std::mem::size_of::<Gate>(), 28);
        let mut builder = BinaryCircuit::builder();
        let inputs: [_; 8] = core::array::from_fn(|_| builder.input().unwrap());
        let first = builder
            .derive(inputs[0].clone().xor(&inputs[1]).unwrap())
            .unwrap();
        let second = builder
            .derive(inputs[2].clone().xor(&inputs[3]).unwrap())
            .unwrap();
        // Wires of the witness only, of derived forms only, and of both.
        let witness = inputs[5].clone().xor(&inputs[7]).unwrap();
        let derived = first.clone().xor(&second).unwrap();
        let mixed = inputs[6].clone().xor(&second).unwrap();
        builder
            .assign(witness, Some([derived, mixed.clone()]))
            .unwrap();
        builder.assign(mixed, None).unwrap();
        let circuit = builder.build();
        let [left, right] = circuit.gates[0].product.as_ref().unwrap();
        assert_eq!(circuit.gates[0].linear.span.kind(), Kind::Witness);
        assert_eq!(left.span.kind(), Kind::Derived);
        assert_eq!(right.span.kind(), Kind::Mixed);
        assert!(circuit
            .wires(&circuit.gates[0].linear)
            .eq([Wire::Witness(5), Wire::Witness(7)]));
        assert!(circuit.wires(left).eq([Wire::Derived(0), Wire::Derived(1)]));
        assert!(circuit
            .wires(right)
            .eq([Wire::Witness(6), Wire::Derived(1)]));
        assert!(circuit
            .wires(&circuit.gates[1].linear)
            .eq([Wire::Witness(6), Wire::Derived(1)]));
        // The two forms with both kinds have an entry each.
        assert_eq!(circuit.mixed_bases, [[6, 1], [6, 1]]);
        let values = [true, false, true, true, false, true, true, false];
        let bits = circuit.evaluate(&values).unwrap();
        // first = 1, second = 0: (1 ^ 0) ^ ((1 ^ 0) & (1 ^ 0)) = 0.
        assert!(!bits[8]);
        assert!(bits[9]);
    }

    /// EXPERIMENT (prover memory): a builder with slots only gives the
    /// wires and the counts of a full builder for the same calls, and it
    /// stores no circuit.
    #[test]
    fn a_builder_with_slots_only_gives_the_slots_of_a_full_builder() {
        // Each kind of call. Return the form of each wire that a call gave.
        fn script(builder: &mut BinaryCircuitBuilder) -> Vec<String> {
            let mut seen = Vec::new();
            let mut see = |wires: &[BinaryWire]| {
                seen.extend(wires.iter().map(|wire| format!("{:?}", wire.value)));
            };
            let inputs: Vec<_> = (0..1700).map(|_| builder.input().unwrap()).collect();
            let parity = builder.xor(&inputs[0], &inputs[1]).unwrap();
            let derived = builder.derive(parity.clone()).unwrap();
            see(&[parity.clone(), derived.clone()]);
            // A gate, a gate with a constant factor, and an affine gate.
            let gates = [
                builder.and(&inputs[2], &derived).unwrap(),
                builder
                    .and(&inputs[3], &BinaryWire::constant(true))
                    .unwrap(),
                builder.assign(parity.clone(), None).unwrap(),
            ];
            see(&gates);
            builder.bind((0, 0), &gates[..2]).unwrap();
            assert!(builder.bind((0, 1), &[parity.clone()]).is_err());
            assert!(builder.bind((0, 1), &[]).is_err());
            // Words, a product row, a zero check and an exponent row.
            let a = builder.gf_input().unwrap();
            let b = builder.gf_word(&inputs[100..228]).unwrap();
            let c = builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
            builder
                .gf_enforce_zero(&gf::GfLinear::word(&c).plus_word(1, &c).unwrap())
                .unwrap();
            let power = builder.gf_exp(3, &inputs[300..364]).unwrap();
            see(&builder.gf_bits(&c).unwrap());
            see(&builder.gf_bits(&power).unwrap());
            assert!(builder.gf_exp(3, &[parity.clone()]).is_err());
            // A permutation whose input has a derived wire: the builder
            // gives that wire a slot first.
            let mut state = inputs[..keccak::STATE_BITS].to_vec();
            state[7] = state[7].clone().xor(&derived).unwrap();
            let output = builder.keccak_f1600(&state).unwrap();
            see(&output[..3]);
            see(&output[keccak::STATE_BITS - 1..]);
            assert!(builder.keccak_f1600(&state[1..]).is_err());
            // A word addition with an operand that is not a slot, two
            // times: the second addition reads the slot of the first.
            let left: [BinaryWire; 32] = core::array::from_fn(|i| inputs[400 + i].clone());
            let mut right: [BinaryWire; 32] = core::array::from_fn(|i| inputs[500 + i].clone());
            right[5] = parity.clone();
            see(&builder.add_words(&[&left, &right]).unwrap());
            see(&builder.add_words(&[&right, &left]).unwrap());
            // A wire of another builder and a wire that does not exist.
            let foreign = BinaryCircuit::builder().input().unwrap();
            assert!(builder.and(&inputs[0], &foreign).is_err());
            let missing = BinaryWire {
                value: AffineBuilder::bit(Wire::Derived(7)),
                owner: Some(builder.owner.clone()),
            };
            assert!(builder.assign(missing, None).is_err());
            see(&[builder.and(&inputs[9], &inputs[10]).unwrap()]);
            seen
        }
        let new = || {
            BinaryCircuit::builder()
                .with_constant_folding()
                .with_word_additions(usize::MAX, usize::MAX)
        };
        let mut full = new();
        let mut light = new().slots_only();
        light.reserve_gates(1 << 20);
        assert_eq!(script(&mut light), script(&mut full));
        let counts = full.counts();
        assert_eq!(light.counts(), counts);
        assert_eq!(light.bit_count(), full.bit_count());
        assert_eq!(light.keccak_count(), 1);
        assert_eq!(light.gf_row_count(), 2);
        assert_eq!(light.gf_exp_count(), 1);
        let (full, light) = (full.build(), light.build());
        assert_eq!(full.counts(), counts);
        assert_eq!(
            (counts.inputs(), counts.derived(), counts.additions()),
            (1700 + 128, 1, 2)
        );
        assert!(counts.gates() >= 5 && counts.products() == 2);
        // The light circuit holds the number of bits and nothing else.
        assert_eq!(light.bit_count(), full.bit_count());
        assert_eq!(
            light.counts(),
            CircuitCounts {
                bits: counts.bits(),
                ..CircuitCounts::default()
            }
        );
        assert_eq!(light.gates.capacity(), 0);
        assert!(light.wire_offsets.is_empty() && light.bindings.is_empty());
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
