//! Lift the Halo2 layout to equations over Pallas itself.

mod separated_binary;
mod split_lookup;

pub(in crate::plonk::hinoki) use separated_binary::{BoundBits, SeparatedBinary};

use std::{collections::BTreeMap, sync::Arc};

use crate::plonk::ConstraintSystem;
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::hinoki::{BinaryCircuit, InstanceShape};

use super::{
    layout::{self, Atom, Cell, Expr, Layout},
    layouter::Collected,
};
#[cfg(test)]
pub(in crate::plonk::hinoki) use split_lookup::SelectionRow;

pub(in crate::plonk::hinoki) use split_lookup::{
    monomial_coefficients, SplitSelection, HIGH_BITS, HIGH_SUBSETS, SELECTION_LOG, SIDE_BITS,
    SIDE_SUBSETS,
};

type Var = u32;
const WORD_BITS: usize = u64::BITS as usize;
const XOR_TABLE_BITS: usize = 4;

#[derive(Clone, Copy)]
pub struct WordShape {
    pub bit: usize,
    pub width: u8,
}

impl WordShape {
    fn max(self) -> u128 {
        (1u128 << self.width) - 1
    }
}

pub struct Packed {
    pub words: Vec<u64>,
}

impl Packed {
    pub fn new(bits: usize) -> Self {
        Self {
            words: vec![0; bits.div_ceil(64)],
        }
    }

    pub(crate) fn bit(&self, index: usize) -> bool {
        self.words[index / 64] >> (index % 64) & 1 != 0
    }

    pub fn read(&self, at: WordShape) -> u64 {
        let index = at.bit / 64;
        let shift = at.bit % 64;
        let hi = if shift + usize::from(at.width) > 64 {
            self.words[index + 1] << (64 - shift)
        } else {
            0
        };
        ((self.words[index] >> shift) | hi) & at.max() as u64
    }

    fn write(&mut self, at: WordShape, value: u64) -> Result<(), &'static str> {
        if u128::from(value) > at.max() {
            return Err("integer witness exceeds its width");
        }
        let index = at.bit / 64;
        let shift = at.bit % 64;
        self.words[index] = (self.words[index] & !((at.max() as u64) << shift)) | (value << shift);
        if shift + usize::from(at.width) > 64 {
            let mask = at.max() as u64 >> (64 - shift);
            self.words[index + 1] = (self.words[index + 1] & !mask) | (value >> (64 - shift));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plonk::hinoki) enum Value {
    Constant(Fp),
    Var(Var),
}

impl Value {
    pub(in crate::plonk::hinoki) fn evaluate(self, values: &[Fp]) -> Fp {
        match self {
            Self::Constant(value) => value,
            Self::Var(var) => values[var as usize],
        }
    }
}

#[derive(Clone, Default)]
struct Poly {
    constant: Fp,
    linear: Vec<(Var, Fp)>,
    products: Vec<FactoredProduct>,
}

type LinearForm = Vec<(Var, Fp)>;

#[derive(Clone)]
pub(crate) struct FactoredProduct {
    pub(crate) left: LinearForm,
    pub(crate) right: LinearForm,
    extra: Vec<LinearForm>,
    pub(crate) coefficient: Fp,
}

impl FactoredProduct {
    pub(crate) fn len(&self) -> usize {
        2 + self.extra.len()
    }

    pub(crate) fn forms(&self) -> impl Iterator<Item = &LinearForm> {
        [&self.left, &self.right].into_iter().chain(&self.extra)
    }

    fn scaled(&self, coefficient: Fp) -> Self {
        let mut result = self.clone();
        result.coefficient *= coefficient;
        result
    }

    fn times_linear(&self, form: &LinearForm) -> Self {
        let mut result = self.clone();
        result.extra.push(form.clone());
        result
    }

    fn times_product(&self, other: &Self) -> Self {
        let mut result = self.scaled(other.coefficient);
        result.extra.extend(other.forms().cloned());
        result
    }
}

pub(crate) fn linear_value(terms: &[(Var, Fp)], values: &[Fp]) -> Fp {
    terms.iter().fold(Fp::ZERO, |sum, &(var, weight)| {
        sum + weight * values[var as usize]
    })
}

impl Poly {
    fn value(value: Value) -> Self {
        match value {
            Value::Constant(constant) => Self {
                constant,
                ..Self::default()
            },
            Value::Var(var) => Self {
                linear: vec![(var, Fp::ONE)],
                ..Self::default()
            },
        }
    }

    fn add(mut self, other: Self) -> Self {
        self.constant += other.constant;
        self.linear.extend(other.linear);
        self.products.extend(other.products);
        self
    }

    fn scale(mut self, coefficient: Fp) -> Self {
        self.constant *= coefficient;
        self.linear.iter_mut().for_each(|(_, c)| *c *= coefficient);
        self.products
            .iter_mut()
            .for_each(|term| term.coefficient *= coefficient);
        self
    }

    fn normalize(&mut self) {
        let mut linear = BTreeMap::new();
        for (var, c) in self.linear.drain(..) {
            *linear.entry(var).or_insert(Fp::ZERO) += c;
        }
        self.linear
            .extend(linear.into_iter().filter(|(_, c)| *c != Fp::ZERO));
        self.products.retain(|term| term.coefficient != Fp::ZERO);
    }

    fn evaluate(&self, values: &[Fp]) -> Fp {
        let mut y = self.constant;
        for &(a, c) in &self.linear {
            y += c * values[a as usize];
        }
        for term in &self.products {
            y += term.forms().fold(term.coefficient, |product, form| {
                product * linear_value(form, values)
            });
        }
        y
    }

    fn key(&self) -> Vec<u8> {
        let mut key = self.constant.to_repr().to_vec();
        key.extend_from_slice(&(self.linear.len() as u32).to_le_bytes());
        for (word, coefficient) in &self.linear {
            key.extend_from_slice(&word.to_le_bytes());
            key.extend_from_slice(coefficient.to_repr().as_ref());
        }
        for term in &self.products {
            for form in term.forms() {
                key.extend_from_slice(&(form.len() as u32).to_le_bytes());
                for (word, coefficient) in form {
                    key.extend_from_slice(&word.to_le_bytes());
                    key.extend_from_slice(coefficient.to_repr().as_ref());
                }
            }
            key.extend_from_slice(term.coefficient.to_repr().as_ref());
        }
        key
    }
}

// Each slot denotes the integer encoded by these bits, reduced into
// Pallas. Bit views can refer to an interval already allocated.
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    pub(crate) bit: usize,
    pub(crate) width: usize,
}

impl Slot {
    pub(crate) fn words(self) -> impl Iterator<Item = WordShape> {
        (0..self.width)
            .step_by(WORD_BITS)
            .map(move |offset| WordShape {
                bit: self.bit + offset,
                width: (self.width - offset).min(WORD_BITS) as u8,
            })
    }

    fn read(self, packed: &Packed) -> Fp {
        let mut limbs = [0; 4];
        for (limb, word) in limbs.iter_mut().zip(self.words()) {
            *limb = packed.read(word);
        }
        Fp::from_raw(limbs)
    }

    fn write(self, packed: &mut Packed, value: Fp) -> Result<(), &'static str> {
        let repr = value.to_repr();
        if usize::from(layout::bits(value)) > self.width {
            return Err("Pallas witness exceeds its packed width");
        }
        for (word, limb) in self.words().zip(repr.as_chunks::<8>().0) {
            packed.write(word, u64::from_le_bytes(*limb))?;
        }
        Ok(())
    }
}

enum Step {
    Read(Var, Cell),
    Evaluate(Var, Poly),
    BitProduct {
        output: Var,
        left: Var,
        right: Var,
    },
    Packed(Var),
    LookupCounts(usize),
    Select {
        inputs: Vec<Value>,
        table: Arc<[Vec<Fp>]>,
        selectors: Vec<Var>,
    },
}

pub(crate) struct Equation {
    pub(crate) constant: Fp,
    pub(crate) linear: Vec<(Var, Fp)>,
}

pub(crate) struct Product {
    pub(crate) equation: usize,
    pub(crate) factors: FactoredProduct,
}

/// A Boolean multiplication equation, kept in operand order for the
/// quadratic gate sumcheck to combine terms with a shared right factor.
pub(in crate::plonk::hinoki) struct BitProduct {
    pub(in crate::plonk::hinoki) equation: usize,
    pub(in crate::plonk::hinoki) output: Var,
    pub(in crate::plonk::hinoki) left: Var,
    pub(in crate::plonk::hinoki) right: Var,
}

/// The plain table contains (index, x, y). The tagged table contains
/// (enabled, index, x, y) and has one all-zero disabled row.
#[derive(Clone, Copy)]
pub(in crate::plonk::hinoki) enum LookupKind {
    Plain,
    Tagged,
}

impl LookupKind {
    pub(in crate::plonk::hinoki) fn columns(self) -> usize {
        match self {
            Self::Plain => 3,
            Self::Tagged => 4,
        }
    }

    fn row_index(self, row: &[Fp; 4]) -> Option<usize> {
        match self {
            Self::Plain => table_index(row[0]),
            Self::Tagged if row[0] == Fp::ONE => table_index(row[1]).map(|index| index + 1),
            Self::Tagged if *row == [Fp::ZERO; 4] => Some(0),
            Self::Tagged => None,
        }
    }
}

pub(in crate::plonk::hinoki) struct IndexedLookup {
    pub(in crate::plonk::hinoki) kind: LookupKind,
    pub(in crate::plonk::hinoki) table: Vec<[Fp; 4]>,
    pub(in crate::plonk::hinoki) inputs: Vec<[Value; 4]>,
    pub(in crate::plonk::hinoki) counts: Vec<Var>,
}

/// Recognize either complete ten-bit encoding with its exact declared key positions.
/// Declarations select a candidate format; every table tuple is still validated.
fn indexed_table(lookup: &layout::Lookup) -> Option<(LookupKind, Vec<[Fp; 4]>)> {
    let kind = match (lookup.table.first()?.len(), lookup.key_positions.as_slice()) {
        (3, [0]) => LookupKind::Plain,
        (4, [0, 1]) => LookupKind::Tagged,
        _ => return None,
    };
    let len = (1 << 10) + usize::from(matches!(kind, LookupKind::Tagged));
    if lookup.table.len() != len {
        return None;
    }
    let mut rows = vec![None; len];
    for entry in &lookup.table {
        if entry.len() != kind.columns() {
            return None;
        }
        let mut row = [Fp::ZERO; 4];
        row[..entry.len()].copy_from_slice(entry);
        let index = kind.row_index(&row)?;
        if rows.get_mut(index)?.replace(row).is_some() {
            return None;
        }
    }
    Some((kind, rows.into_iter().collect::<Option<_>>()?))
}

fn table_index(value: Fp) -> Option<usize> {
    let bytes = value.to_repr();
    bytes[2..]
        .iter()
        .all(|&byte| byte == 0)
        .then(|| usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
}

pub(crate) struct Relation {
    pub(crate) equations: Vec<Equation>,
    pub(crate) products: Vec<Product>,
    pub(in crate::plonk::hinoki) bit_products: Vec<BitProduct>,
    pub(crate) factored: bool,
    pub(in crate::plonk::hinoki) lookups: Vec<IndexedLookup>,
    pub(in crate::plonk::hinoki) selections: Vec<SplitSelection>,
    pub(crate) slots: Vec<Slot>,
    pub(crate) public: Vec<(usize, Cell)>,
    pub(crate) bits: usize,
    pub(crate) binary_start: usize,
    pub(crate) binary: BinaryCircuit,
    pub(in crate::plonk::hinoki) separated_binary: Option<SeparatedBinary>,
    pub(crate) instance_shape: Option<InstanceShape>,
    pub(crate) instance_columns: usize,
    /// The length of an instance column.
    pub(crate) instance_rows: usize,
    pub(crate) advice_len: usize,
    steps: Vec<Step>,
}

struct Compiler {
    relation: Relation,
    widths: Vec<u8>,
    sources: Vec<Option<Var>>,
    views: BTreeMap<usize, Var>,
    materialized: BTreeMap<Vec<u8>, Var>,
}

impl Relation {
    /// Compile the relation of a circuit from what Hinoki's layouter collected
    /// of it, and from its constraint system before selector compression.
    pub(in crate::plonk::hinoki) fn compile_collected(
        cs: &ConstraintSystem<Fp>,
        collected: Collected,
        instance_shape: Option<InstanceShape>,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Self, &'static str> {
        if !collected.binary.derived.is_empty() {
            return Err("derived binary wires are not supported");
        }
        let (mut layout, aliases) =
            Layout::compile_collected(cs, &collected, instance_shape.as_ref())?;
        let bindings = collected
            .bindings
            .iter()
            .map(|binding| {
                let atom = layout.resolve_cell(&aliases, binding.cell);
                layout.bound(atom, binding.bits)?;
                Ok((binding.start, binding.bits, atom))
            })
            .collect::<Result<Vec<_>, &'static str>>()?;
        drop(aliases);
        Self::compile_layout(
            layout,
            bindings,
            collected.binary,
            instance_shape,
            cs.num_instance_columns,
            eliminate_linear_advice,
            separate_at,
        )
    }

    fn compile_layout(
        mut layout: Layout,
        bindings: Vec<(usize, usize, Atom)>,
        binary: BinaryCircuit,
        instance_shape: Option<InstanceShape>,
        instance_columns: usize,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Self, &'static str> {
        layout.propagate_widths();
        if eliminate_linear_advice {
            layout.eliminate_linear_advice(bindings.iter().filter_map(
                |&(_, _, atom)| match atom {
                    Atom::Cell(cell) => Some(cell),
                    Atom::Const(_) => None,
                },
            ));
        }
        let tables: Vec<_> = layout.lookups.iter().map(indexed_table).collect();
        let mut c = Compiler {
            sources: vec![None; layout.widths.len()],
            views: BTreeMap::new(),
            materialized: BTreeMap::new(),
            widths: layout.widths,
            relation: Self {
                equations: Vec::new(),
                products: Vec::new(),
                bit_products: Vec::new(),
                factored: tables.iter().any(Option::is_some),
                lookups: Vec::new(),
                selections: Vec::new(),
                slots: Vec::new(),
                public: Vec::new(),
                bits: 0,
                binary_start: 0,
                binary,
                separated_binary: None,
                instance_shape,
                instance_columns,
                instance_rows: layout.instance_rows,
                advice_len: layout.advice_len,
                steps: Vec::new(),
            },
        };
        for (_, gate) in layout.gates {
            // A rewritten gate may expose a range that was absent when the
            // slot widths were inferred. Use the packed range checks only when
            // the stored width is already small enough. Keep public checks
            // explicit in the reduced layout so they bind to their instances.
            let range = gate.range().filter(|&(cell, mask)| {
                let largest_root = mask.ilog2();
                let width = u32::BITS - largest_root.leading_zeros();
                u32::from(c.widths[cell as usize]) <= width
                    && (!eliminate_linear_advice || (cell as usize) < c.relation.advice_len)
            });
            if let Some((cell, 7)) = range {
                let value = c.read(Atom::Cell(cell))?;
                let lo = c.bit(value, 0);
                let hi = c.bit(value, 1);
                let exclusion = c.multiply(Poly::value(lo), Poly::value(hi))?;
                c.emit(exclusion)?;
            } else if !range.is_some_and(|(_, mask)| {
                let n = mask.count_ones();
                n >= 2 && n.is_power_of_two() && u32::from(mask) == (1u32 << n) - 1
            }) {
                if let Some((constant, terms)) = gate.boolean_affine() {
                    let mut poly = Poly {
                        constant,
                        ..Poly::default()
                    };
                    for (cell, coefficient) in terms {
                        poly = poly.add(Poly::value(c.read(Atom::Cell(cell))?).scale(coefficient));
                    }
                    c.assign(poly, 1)?;
                } else {
                    let poly = c.expression(gate)?;
                    c.emit(poly)?;
                }
            }
        }
        for (lookup, table) in layout.lookups.into_iter().zip(tables) {
            c.lookup(lookup, table, separate_at.is_some())?;
        }
        match separate_at.filter(|_| c.relation.binary.bits != 0) {
            Some(rows) => c.bind_separated_binary(bindings, rows)?,
            None => c.bind_binary(bindings)?,
        }
        if c.relation.factored {
            c.relation.products.sort_by_key(|term| term.factors.len());
        }
        c.relation
            .bit_products
            .sort_unstable_by_key(|p| (p.right, p.equation));
        println!("layout materialized_fields={}", c.materialized.len());
        Ok(c.relation)
    }

    pub(in crate::plonk::hinoki) fn compact_opening_work(&self) -> bool {
        !self.lookups.is_empty() || !self.selections.is_empty()
    }

    /// Check public-input dimensions and any declared lengths and value bounds.
    pub(crate) fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        instance.len() == self.instance_columns
            && instance
                .iter()
                .all(|column| column.len() <= self.instance_rows)
            && self
                .instance_shape
                .as_ref()
                .is_none_or(|shape| shape.accepts(instance))
    }

    pub(crate) fn public_cell(&self, instance: &[&[Fp]], cell: Cell) -> Fp {
        let index = cell as usize - self.advice_len;
        instance[index / self.instance_rows]
            .get(index % self.instance_rows)
            .copied()
            .unwrap_or(Fp::ZERO)
    }

    pub(crate) fn witness_from_advice(
        &self,
        instance: &[&[Fp]],
        inputs: &[bool],
        advice: impl Fn(usize) -> Fp,
    ) -> Result<(Packed, Vec<Fp>, Vec<[bool; 2]>), &'static str> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance columns");
        }
        let mut packed = Packed::new(self.bits);
        let mut binary_operands = Vec::with_capacity(self.binary.products.len());
        let binary_bits = self
            .binary
            .evaluate_recording_products(inputs, |pair| binary_operands.push(pair))?;
        // The compiler checked the binary placement. The witness is
        // still zero, so each evaluated bit can be packed directly.
        for (index, set) in binary_bits.into_iter().enumerate() {
            let bit = self
                .separated_binary
                .as_ref()
                .map_or(self.binary_start + index, |placement| {
                    placement.address(index)
                });
            packed.words[bit / u64::BITS as usize] |= u64::from(set) << (bit % u64::BITS as usize);
        }
        let mut values = vec![Fp::ZERO; self.slots.len()];
        let cell_value = |cell: Cell| {
            let index = cell as usize;
            if index < self.advice_len {
                advice(index)
            } else {
                self.public_cell(instance, cell)
            }
        };
        for step in &self.steps {
            let (var, value) = match step {
                Step::Read(var, cell) => (*var, cell_value(*cell)),
                Step::Evaluate(var, poly) => (*var, poly.evaluate(&values)),
                Step::BitProduct {
                    output,
                    left,
                    right,
                } => {
                    let left = packed.bit(self.slots[*left as usize].bit);
                    let right = packed.bit(self.slots[*right as usize].bit);
                    let output = *output as usize;
                    let bit = u64::from(left & right);
                    packed.write(
                        WordShape {
                            bit: self.slots[output].bit,
                            width: 1,
                        },
                        bit,
                    )?;
                    values[output] = Fp::from(bit);
                    continue;
                }
                Step::Packed(var) => {
                    values[*var as usize] = self.slots[*var as usize].read(&packed);
                    continue;
                }
                Step::LookupCounts(index) => {
                    let lookup = &self.lookups[*index];
                    let mut counts = vec![0u64; lookup.table.len()];
                    for input in &lookup.inputs {
                        let row = input.map(|value| value.evaluate(&values));
                        let index = lookup.kind.row_index(&row).ok_or("invalid lookup index")?;
                        if lookup.table.get(index) != Some(&row) {
                            return Err("lookup fails");
                        }
                        counts[index] += 1;
                    }
                    for (&slot, count) in lookup.counts.iter().zip(counts) {
                        let slot = slot as usize;
                        let count = Fp::from(count);
                        values[slot] = count;
                        self.slots[slot].write(&mut packed, count)?;
                    }
                    continue;
                }
                Step::Select {
                    inputs,
                    table,
                    selectors,
                } => {
                    let candidate: Vec<_> =
                        inputs.iter().map(|value| value.evaluate(&values)).collect();
                    let chosen = table
                        .iter()
                        .position(|row| row == &candidate)
                        .ok_or("lookup fails")?;
                    let var = selectors[chosen] as usize;
                    values[var] = Fp::ONE;
                    self.slots[var].write(&mut packed, Fp::ONE)?;
                    continue;
                }
            };
            values[var as usize] = value;
            self.slots[var as usize].write(&mut packed, value)?;
        }
        Ok((packed, values, binary_operands))
    }
}

impl Compiler {
    fn bind_binary(&mut self, bindings: Vec<(usize, usize, Atom)>) -> Result<(), &'static str> {
        let offset = self.relation.bits;
        self.relation.binary_start = offset;
        self.relation.bits = offset
            .checked_add(self.relation.binary.bits)
            .ok_or("binary witness too large")?;
        self.bind_word_additions(offset)?;
        for (start, width, atom) in bindings {
            if start
                .checked_add(width)
                .is_none_or(|end| end > self.relation.binary.bits)
            {
                return Err("invalid binary binding interval");
            }
            let view = self.view(offset + start, width);
            self.relation.steps.push(Step::Packed(view));
            if width == Fp::NUM_BITS as usize {
                self.canonical(Value::Var(view))?;
            }
            let value = self.read(atom)?;
            self.emit(Poly::value(Value::Var(view)).add(Poly::value(value).scale(-Fp::ONE)))?;
        }
        Ok(())
    }

    fn bind_word_additions(&mut self, offset: usize) -> Result<(), &'static str> {
        // Word outputs and their inputs share the preceding binary allocation.
        let additions = std::mem::take(&mut self.relation.binary.additions);
        let mut words = BTreeMap::new();
        for add in &additions {
            self.emit_word_addition(offset, add, &mut words)?;
        }
        self.relation.binary.additions = additions;
        Ok(())
    }

    /// The packed slots bound the residual below the Pallas modulus in
    /// absolute value, so the field equality also holds over the integers.
    fn emit_word_addition(
        &mut self,
        offset: usize,
        add: &crate::circuit::binary::word_additions::Addition,
        words: &mut BTreeMap<(usize, usize), Var>,
    ) -> Result<(), &'static str> {
        use crate::circuit::binary::word_additions::Bit;

        let mut equation = Poly::default();
        for input in add.inputs() {
            let mut i = 0;
            while i < input.len() {
                let coefficient = Fp::from(1u64 << i);
                match input[i] {
                    Bit::Constant(value) => {
                        if value {
                            equation.constant += coefficient;
                        }
                        i += 1;
                    }
                    Bit::Witness {
                        slot,
                        inverted: true,
                    } => {
                        equation.constant += coefficient;
                        let var = self.word_view(words, offset + slot as usize, 1);
                        equation.linear.push((var, -coefficient));
                        i += 1;
                    }
                    Bit::Witness {
                        slot,
                        inverted: false,
                    } => {
                        let first = i;
                        i += 1;
                        while input.get(i).is_some_and(|bit| {
                            matches!(bit, Bit::Witness { slot: next, inverted: false } if *next as usize == slot as usize + i - first)
                        }) {
                            i += 1;
                        }
                        let var = self.word_view(words, offset + slot as usize, i - first);
                        equation.linear.push((var, coefficient));
                    }
                }
            }
        }
        let result = self.word_view(words, offset + add.output as usize, add.width);
        let carry_out = self.word_view(words, offset + add.carry(), add.carry_width);
        equation.linear.push((result, -Fp::ONE));
        equation
            .linear
            .push((carry_out, -Fp::from_u128(1u128 << add.width)));
        self.emit(equation)
    }

    fn word_view(
        &mut self,
        words: &mut BTreeMap<(usize, usize), Var>,
        bit: usize,
        width: usize,
    ) -> Var {
        *words.entry((bit, width)).or_insert_with(|| {
            let var = self.view(bit, width);
            self.relation.steps.push(Step::Packed(var));
            var
        })
    }

    /// Require a full-width binary integer to be the canonical field representative.
    fn canonical(&mut self, value: Value) -> Result<(), &'static str> {
        let mut modulus = (-Fp::ONE).to_repr();
        modulus[0] = modulus[0].checked_add(1).expect("Pallas modulus low byte");
        let mut less = Poly::value(Value::Constant(Fp::ZERO));
        for i in 0..Fp::NUM_BITS as usize {
            let x = Poly::value(self.bit(value, i));
            let one_minus_x = Poly::value(Value::Constant(Fp::ONE)).add(x.clone().scale(-Fp::ONE));
            let smaller = if modulus[i / 8] >> (i % 8) & 1 != 0 {
                one_minus_x.add(self.multiply(x, less)?)
            } else {
                self.multiply(one_minus_x, less)?
            };
            less = Poly::value(Value::Var(self.assign(smaller, 1)?));
        }
        self.emit(less.add(Poly::value(Value::Constant(-Fp::ONE))))
    }

    fn view(&mut self, bit: usize, width: usize) -> Var {
        let var = self.relation.slots.len().try_into().unwrap();
        self.relation.slots.push(Slot { bit, width });
        var
    }

    fn allocate(&mut self, width: usize) -> Var {
        let bit = self.relation.bits;
        self.relation.bits += width;
        self.view(bit, width)
    }

    fn read(&mut self, atom: Atom) -> Result<Value, &'static str> {
        let Atom::Cell(cell) = atom else {
            let Atom::Const(value) = atom else {
                unreachable!()
            };
            return Ok(Value::Constant(value));
        };
        if let Some(var) = self.sources[cell as usize] {
            return Ok(Value::Var(var));
        }
        let width = self.widths[cell as usize] as usize;
        let public = cell as usize >= self.relation.advice_len;
        if width == 0 && !public {
            return Ok(Value::Constant(Fp::ZERO));
        }
        let var = self.allocate(width);
        self.sources[cell as usize] = Some(var);
        self.relation.steps.push(Step::Read(var, cell));
        if public {
            self.relation
                .public
                .push((self.relation.equations.len(), cell));
            self.emit(Poly::value(Value::Var(var)))?;
        }
        Ok(Value::Var(var))
    }

    fn bit(&mut self, value: Value, index: usize) -> Value {
        match value {
            Value::Constant(value) => Value::Constant(Fp::from(u64::from(
                value.to_repr()[index / 8] >> (index % 8) & 1,
            ))),
            Value::Var(var) => {
                let slot = self.relation.slots[var as usize];
                if index >= slot.width {
                    return Value::Constant(Fp::ZERO);
                }
                if slot.width == 1 {
                    return Value::Var(var);
                }
                let bit = slot.bit + index;
                let view = if let Some(&view) = self.views.get(&bit) {
                    view
                } else {
                    let view = self.view(bit, 1);
                    self.relation.steps.push(Step::Packed(view));
                    self.views.insert(bit, view);
                    view
                };
                Value::Var(view)
            }
        }
    }

    fn expression(&mut self, expression: Expr) -> Result<Poly, &'static str> {
        Ok(match expression {
            Expr::Atom(atom) => Poly::value(self.read(atom)?),
            Expr::Neg(value) => self.expression(*value)?.scale(-Fp::ONE),
            Expr::Scale(c, value) => self.expression(*value)?.scale(c),
            Expr::Add(a, b) => self.expression(*a)?.add(self.expression(*b)?),
            Expr::Mul(a, b) => {
                let a = self.expression(*a)?;
                let b = self.expression(*b)?;
                self.multiply(a, b)?
            }
        })
    }

    fn multiply(&mut self, mut a: Poly, mut b: Poly) -> Result<Poly, &'static str> {
        // A product of affine forms fits in one sumcheck term. Only
        // materialize a nonlinear operand when necessary to cap the degree.
        a.normalize();
        b.normalize();
        if a.products.is_empty() && a.linear.is_empty() {
            return Ok(b.scale(a.constant));
        }
        if b.products.is_empty() && b.linear.is_empty() {
            return Ok(a.scale(b.constant));
        }
        if !self.relation.factored {
            for poly in [&mut a, &mut b] {
                if !poly.products.is_empty() {
                    *poly = self.materialize(std::mem::take(poly))?;
                }
            }
        }
        let linear = a
            .linear
            .iter()
            .map(|&(var, c)| (var, c * b.constant))
            .chain(b.linear.iter().map(|&(var, c)| (var, c * a.constant)))
            .collect();
        let mut products = Vec::new();
        if !a.linear.is_empty() && !b.linear.is_empty() {
            products.push(FactoredProduct {
                left: a.linear.clone(),
                right: b.linear.clone(),
                extra: Vec::new(),
                coefficient: Fp::ONE,
            });
        }
        // Distribute over sums while retaining each affine factor. These
        // products are evaluated in prover scratch space during sumcheck.
        for term in &a.products {
            if b.constant != Fp::ZERO {
                products.push(term.scaled(b.constant));
            }
            if !b.linear.is_empty() {
                products.push(term.times_linear(&b.linear));
            }
            products.extend(b.products.iter().map(|other| term.times_product(other)));
        }
        for term in &b.products {
            if a.constant != Fp::ZERO {
                products.push(term.scaled(a.constant));
            }
            if !a.linear.is_empty() {
                products.push(term.times_linear(&a.linear));
            }
        }
        Ok(Poly {
            constant: a.constant * b.constant,
            linear,
            products,
        })
    }

    fn assign(&mut self, poly: Poly, bits: usize) -> Result<Var, &'static str> {
        let var = self.allocate(bits);
        self.relation.steps.push(Step::Evaluate(var, poly.clone()));
        self.emit(poly.add(Poly::value(Value::Var(var)).scale(-Fp::ONE)))?;
        Ok(var)
    }

    fn materialize(&mut self, mut poly: Poly) -> Result<Poly, &'static str> {
        poly.normalize();
        if poly.linear.is_empty() && poly.products.is_empty() {
            return Ok(poly);
        }
        let key = poly.key();
        let var = if let Some(&var) = self.materialized.get(&key) {
            var
        } else {
            let var = self.assign(poly, Fp::NUM_BITS as usize)?;
            self.materialized.insert(key, var);
            var
        };
        Ok(Poly::value(Value::Var(var)))
    }

    fn emit(&mut self, mut poly: Poly) -> Result<(), &'static str> {
        poly.normalize();
        let equation = self.relation.equations.len();
        self.relation.equations.push(Equation {
            constant: poly.constant,
            linear: poly.linear,
        });
        self.relation.products.extend(
            poly.products
                .into_iter()
                .map(|factors| Product { equation, factors }),
        );
        Ok(())
    }

    fn lookup_inputs(&mut self, row: Vec<Expr>, widths: &[u8]) -> Result<Vec<Value>, &'static str> {
        row.into_iter()
            .zip(widths)
            .map(|(expr, &width)| {
                if let Some(atom) = expr.atom() {
                    self.read(atom)
                } else {
                    let expression = self.expression(expr)?;
                    Ok(Value::Var(self.assign(expression, usize::from(width))?))
                }
            })
            .collect()
    }

    fn lookup(
        &mut self,
        lookup: layout::Lookup,
        indexed: Option<(LookupKind, Vec<[Fp; 4]>)>,
        split_indexed: bool,
    ) -> Result<(), &'static str> {
        let widths = lookup.column_widths();
        if let Some((kind, table)) = indexed {
            let inputs: Vec<[Value; 4]> = lookup
                .inputs
                .into_iter()
                .map(|row| {
                    if row.len() != kind.columns() {
                        return Err("wrong indexed lookup arity");
                    }
                    let values = self.lookup_inputs(row, &widths)?;
                    let mut fields = [Value::Constant(Fp::ZERO); 4];
                    fields[..values.len()].copy_from_slice(&values);
                    Ok(fields)
                })
                .collect::<Result<_, _>>()?;
            if split_indexed {
                return self.split_lookup(kind, &table, inputs);
            }
            let width = (usize::BITS - inputs.len().leading_zeros()) as usize;
            let counts = (0..table.len()).map(|_| self.allocate(width)).collect();
            self.relation
                .steps
                .push(Step::LookupCounts(self.relation.lookups.len()));
            self.relation.lookups.push(IndexedLookup {
                kind,
                table,
                inputs,
                counts,
            });
            return Ok(());
        }
        let table: Arc<[Vec<Fp>]> = lookup.table.into();
        let arity = widths.len();
        let length = table.len();
        if arity == 1
            && length.is_power_of_two()
            && table
                .iter()
                .all(|row| u32::from(layout::bits(row[0])) <= length.ilog2())
        {
            // A cell's width already enforces membership in a complete
            // range table. A compound input needs its own bounded value.
            for row in lookup.inputs {
                let mut row = row.into_iter();
                let expression = row.next().ok_or("missing range input")?;
                if let Some(atom) = expression.atom() {
                    if let Atom::Const(x) = atom {
                        if u32::from(layout::bits(x)) > length.ilog2() {
                            return Err("constant outside range table");
                        }
                    }
                } else {
                    let expression = self.expression(expression)?;
                    self.assign(expression, usize::from(widths[0]))?;
                }
            }
            return Ok(());
        }

        let nibble_count = 1 << XOR_TABLE_BITS;
        let xor_table = arity == 4
            && length == nibble_count * nibble_count
            && table.iter().all(|row| {
                let bytes = [row[0], row[1], row[2], row[3]].map(|x| x.to_repr());
                let [a, b, c, msb] = bytes.each_ref().map(|b| b[0]);
                bytes.iter().all(|b| b[1..].iter().all(|&x| x == 0))
                    && usize::from(a) < nibble_count
                    && usize::from(b) < nibble_count
                    && c == a ^ b
                    && msb == c >> (XOR_TABLE_BITS - 1)
            });
        for row in lookup.inputs {
            let inputs = self.lookup_inputs(row, &widths)?;
            if xor_table {
                for (&value, width) in
                    inputs
                        .iter()
                        .zip([XOR_TABLE_BITS, XOR_TABLE_BITS, XOR_TABLE_BITS, 1])
                {
                    if let Value::Constant(x) = value {
                        if usize::from(layout::bits(x)) > width {
                            return Err("constant outside XOR table");
                        }
                    }
                }
                for i in 0..XOR_TABLE_BITS {
                    let a = Poly::value(self.bit(inputs[0], i));
                    let b = Poly::value(self.bit(inputs[1], i));
                    let c = Poly::value(self.bit(inputs[2], i));
                    let product = self.multiply(a.clone(), b.clone())?.scale(-Fp::from(2));
                    self.emit(a.add(b).add(c.scale(-Fp::ONE)).add(product))?;
                }
                let a = Poly::value(self.bit(inputs[2], XOR_TABLE_BITS - 1));
                let b = Poly::value(self.bit(inputs[3], 0));
                self.emit(a.add(b.scale(-Fp::ONE)))?;
            } else {
                let selectors: Vec<_> = (0..length).map(|_| self.allocate(1)).collect();
                self.emit(Poly {
                    constant: -Fp::ONE,
                    linear: selectors.iter().map(|&v| (v, Fp::ONE)).collect(),
                    products: Vec::new(),
                })?;
                for (i, &input) in inputs.iter().enumerate() {
                    let selected = Poly {
                        linear: selectors
                            .iter()
                            .zip(table.iter())
                            .map(|(&v, row)| (v, row[i]))
                            .collect(),
                        ..Poly::default()
                    };
                    self.emit(selected.add(Poly::value(input).scale(-Fp::ONE)))?;
                }
                self.relation.steps.push(Step::Select {
                    inputs,
                    table: Arc::clone(&table),
                    selectors,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap as Map, HashSet},
        ops::Range,
    };

    use super::*;
    use crate::{
        circuit::Value as CircuitValue,
        plonk::{
            hinoki::circuit::layouter::{Binding, Endpoint, RegionCells},
            Any, Assigned, Column, ConstraintSystem, Error, Expression, Fixed,
        },
        poly::Rotation,
    };

    /// A circuit of one region in which every advice cell is assigned, column by
    /// column, so that the cell of column `c` at offset `r` has the index
    /// `c * rows + r`.
    struct Grid {
        rows: usize,
        region: RegionCells,
        equalities: Vec<(Endpoint, Endpoint)>,
    }

    /// What a [`Grid`] fixes, with its constraint system.
    struct Data {
        cs: ConstraintSystem<Fp>,
        collected: Collected,
        rows: usize,
    }

    impl Grid {
        fn new(k: u32, cs: &ConstraintSystem<Fp>) -> Self {
            let rows = 1 << k;
            let advice = (0..cs.num_advice_columns)
                .flat_map(|column| {
                    (0..rows).map(move |row| ((column, row), (column * rows + row) as Cell))
                })
                .collect();
            Self {
                rows,
                region: RegionCells {
                    height: rows,
                    selectors: HashSet::new(),
                    fixed: Map::new(),
                    advice,
                },
                equalities: vec![],
            }
        }

        fn assign_fixed<V: Into<Assigned<Fp>>>(
            &mut self,
            _annotation: impl Fn() -> &'static str,
            column: Column<Fixed>,
            row: usize,
            to: impl FnOnce() -> CircuitValue<V>,
        ) -> Result<(), Error> {
            let value = to()
                .into_option()
                .ok_or(Error::Synthesis)?
                .into()
                .evaluate();
            self.region.fixed.insert((column.index(), row), value);
            Ok(())
        }

        fn endpoint(&self, column: Column<Any>, row: usize) -> Endpoint {
            match column.column_type() {
                Any::Advice => Endpoint::Advice((column.index() * self.rows + row) as Cell),
                Any::Fixed => Endpoint::Fixed(0, column.index(), row),
                Any::Instance => Endpoint::Instance(column.index(), row),
            }
        }

        fn copy(
            &mut self,
            left: Column<Any>,
            left_row: usize,
            right: Column<Any>,
            right_row: usize,
        ) -> Result<(), Error> {
            let ends = (
                self.endpoint(left, left_row),
                self.endpoint(right, right_row),
            );
            self.equalities.push(ends);
            Ok(())
        }

        /// The columns of a lookup table are whole columns of the region, in
        /// which a cell that is not assigned is zero.
        fn finish(mut self, cs: ConstraintSystem<Fp>) -> Data {
            fn table_columns(expr: &Expression<Fp>, columns: &mut Vec<usize>) {
                match expr {
                    Expression::Fixed(query) => columns.push(query.column_index),
                    Expression::Negated(a) | Expression::Scaled(a, _) => table_columns(a, columns),
                    Expression::Sum(a, b) | Expression::Product(a, b) => {
                        table_columns(a, columns);
                        table_columns(b, columns);
                    }
                    _ => {}
                }
            }
            let mut columns = vec![];
            for expr in cs
                .lookups
                .iter()
                .flat_map(|lookup| &lookup.table_expressions)
            {
                table_columns(expr, &mut columns);
            }
            // An equality with a fixed cell that is not assigned is one with zero.
            for end in self.equalities.iter().flat_map(|(a, b)| [*a, *b]) {
                if let Endpoint::Fixed(_, column, row) = end {
                    self.region.fixed.entry((column, row)).or_insert(Fp::ZERO);
                }
            }
            let tables = columns
                .into_iter()
                .map(|column| {
                    let cells = (0..self.rows)
                        .map(|row| self.region.fixed.get(&(column, row)).copied())
                        .map(|value| value.unwrap_or(Fp::ZERO))
                        .collect();
                    (column, cells)
                })
                .collect();
            Data {
                collected: Collected {
                    advice_cells: cs.num_advice_columns * self.rows,
                    regions: vec![self.region],
                    tables,
                    equalities: self.equalities,
                    binary: BinaryCircuit::default(),
                    bindings: vec![],
                    segments: vec![],
                },
                cs,
                rows: self.rows,
            }
        }
    }

    fn compile(data: &Data, shape: Option<InstanceShape>) -> Result<Relation, &'static str> {
        compile_binary(data, shape, BinaryCircuit::default(), false, None)
    }

    fn compile_with_binary(
        data: &Data,
        shape: Option<InstanceShape>,
        bound: impl Into<Bound>,
        eliminate_linear_advice: bool,
    ) -> Result<Relation, &'static str> {
        compile_binary(data, shape, bound, eliminate_linear_advice, None)
    }

    /// A binary circuit, and the runs of its slots that are bound to cells. A
    /// cell is named by the index of its advice column and its offset.
    struct Bound {
        binary: BinaryCircuit,
        runs: Vec<((usize, usize), Range<usize>)>,
    }

    impl From<BinaryCircuit> for Bound {
        fn from(binary: BinaryCircuit) -> Self {
            Self {
                binary,
                runs: vec![],
            }
        }
    }

    fn compile_binary(
        data: &Data,
        shape: Option<InstanceShape>,
        bound: impl Into<Bound>,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Relation, &'static str> {
        let Bound { binary, runs } = bound.into();
        let bindings = runs
            .into_iter()
            .map(|((column, offset), slots)| Binding {
                cell: (column * data.rows + offset) as Cell,
                start: slots.start,
                bits: slots.len(),
            })
            .collect();
        let collected = Collected {
            binary,
            bindings,
            ..data.collected.clone()
        };
        Relation::compile_collected(
            &data.cs,
            collected,
            shape,
            eliminate_linear_advice,
            separate_at,
        )
    }

    /// The witness of `relation` for the advice columns of `data`.
    fn witness_with_binary(
        relation: &Relation,
        data: &Data,
        advice: &[Vec<Fp>],
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<(Packed, Vec<Fp>, Vec<[bool; 2]>), &'static str> {
        relation.witness_from_advice(instance, inputs, |cell| {
            advice[cell / data.rows][cell % data.rows]
        })
    }

    fn binary_data(public: bool) -> Data {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        cs.enable_equality(advice);
        let instance = public.then(|| {
            let column = cs.instance_column();
            cs.enable_equality(column);
            column
        });
        let mut assembly = Grid::new(4, &cs);
        if let Some(instance) = instance {
            assembly.copy(advice.into(), 0, instance.into(), 0).unwrap();
        }
        assembly.finish(cs)
    }

    /// A binary circuit of `width` inputs, which are the bits of `cell`.
    fn bound_binary(width: usize, cell: (usize, usize)) -> Bound {
        let mut builder = BinaryCircuit::builder();
        for _ in 0..width {
            builder.input().unwrap();
        }
        Bound {
            binary: builder.build(),
            runs: vec![(cell, 0..width)],
        }
    }

    fn satisfied(relation: &Relation, values: &[Fp], instance: &[&[Fp]]) -> bool {
        let mut equations = relation
            .equations
            .iter()
            .map(|equation| equation.constant + linear_value(&equation.linear, values))
            .collect::<Vec<_>>();
        for &(equation, cell) in &relation.public {
            equations[equation] -= relation.public_cell(instance, cell);
        }
        for product in &relation.products {
            equations[product.equation] += product
                .factors
                .forms()
                .fold(product.factors.coefficient, |value, form| {
                    value * linear_value(form, values)
                });
        }
        for product in &relation.bit_products {
            equations[product.equation] += values[product.left as usize]
                * values[product.right as usize]
                - values[product.output as usize];
        }
        for selection in &relation.selections {
            selection.evaluate(&mut equations, values);
        }
        equations.iter().all(|&value| value == Fp::ZERO)
    }

    #[test]
    fn split_index_enforces_both_coordinates_and_the_disabled_row() {
        let mut cs = ConstraintSystem::default();
        for _ in 0..4 {
            cs.advice_column();
        }
        let data = Grid::new(4, &cs).finish(cs);
        let table: Vec<_> = (0..1024)
            .map(|index| {
                let index = index as u64;
                let x = index.wrapping_mul(0x90b5_2d43_d31e_b893).rotate_left(7);
                let y = index.wrapping_mul(0x4f61_ca37_2569_abb7).rotate_left(37);
                [Fp::ONE, Fp::from(index), Fp::from(x) + Fp::ONE, Fp::from(y)]
            })
            .collect();
        for (kind, rows) in [
            (
                LookupKind::Plain,
                table.iter().map(|r| [r[1], r[2], r[3], Fp::ZERO]).collect(),
            ),
            (
                LookupKind::Tagged,
                std::iter::once([Fp::ZERO; 4])
                    .chain(table.iter().copied())
                    .collect::<Vec<_>>(),
            ),
        ] {
            let mut relation = compile(&data, None).unwrap();
            relation.factored = true;
            let mut compiler = Compiler {
                sources: vec![None; relation.advice_len],
                widths: vec![Fp::NUM_BITS as u8; relation.advice_len],
                views: BTreeMap::new(),
                materialized: BTreeMap::new(),
                relation,
            };
            let inputs = std::array::from_fn(|i| {
                let cell = (i * data.rows) as Cell;
                compiler.read(Atom::Cell(cell)).unwrap()
            });
            compiler.split_lookup(kind, &rows, vec![inputs]).unwrap();
            let relation = &compiler.relation;
            let accepts = |row: [Fp; 4]| {
                relation
                    .witness_from_advice(&[], &[], |cell| row[cell / data.rows])
                    .is_ok_and(|(_, values, _)| satisfied(relation, &values, &[]))
            };
            let index = usize::from(matches!(kind, LookupKind::Tagged));
            for &row in &rows {
                assert!(accepts(row));
                for coordinate in index + 1..index + 3 {
                    let mut wrong = row;
                    wrong[coordinate] += Fp::ONE;
                    assert!(!accepts(wrong));
                }
            }
            let mut wide = rows[0];
            wide[index] = Fp::from(1024);
            assert!(!accepts(wide));
            if matches!(kind, LookupKind::Tagged) {
                assert!(!accepts([Fp::ZERO, Fp::ONE, Fp::ZERO, Fp::ZERO]));
                assert!(!accepts([Fp::from(2), Fp::ZERO, Fp::ZERO, Fp::ZERO]));
            }
        }
    }

    #[test]
    fn whole_word_overflow_is_checked() {
        const WORD_BITS: usize = u64::BITS as usize;
        let mut builder = BinaryCircuit::builder().with_word_additions(0, 1);
        let _binary_only = builder.input().unwrap();
        let inputs = [u64::MAX, u64::MAX, 2];
        let words: [[crate::plonk::hinoki::BinaryWire; WORD_BITS]; 3] =
            std::array::from_fn(|_| std::array::from_fn(|_| builder.input().unwrap()));
        builder
            .add_words(&[&words[0], &words[1], &words[2]])
            .unwrap();
        let binary = builder.build();
        let overflow = binary.additions[0].carry();
        let bits: Vec<_> = std::iter::once(true)
            .chain(
                inputs
                    .into_iter()
                    .flat_map(|word| (0..WORD_BITS).map(move |i| (word >> i) & 1 != 0)),
            )
            .collect();
        for separate_at in [None, Some(128)] {
            let relation = compile_binary(
                &binary_data(false),
                None,
                binary.clone(),
                false,
                separate_at,
            )
            .unwrap();
            let (mut packed, values, _) = relation
                .witness_from_advice(&[], &bits, |_| Fp::ZERO)
                .unwrap();

            let carry = if let Some(placement) = &relation.separated_binary {
                assert!(placement.address(0) >= placement.arithmetic_bits);
                let carry = placement.address(overflow);
                assert!(carry + 1 < placement.arithmetic_bits);
                carry
            } else {
                relation.binary_start + overflow
            };
            assert_eq!(relation.equations.len(), 1);
            assert!(!packed.bit(carry));
            assert!(packed.bit(carry + 1));
            assert!(satisfied(&relation, &values, &[]));
            packed
                .write(
                    WordShape {
                        bit: carry,
                        width: 1,
                    },
                    1,
                )
                .unwrap();
            let values: Vec<_> = relation
                .slots
                .iter()
                .map(|slot| slot.read(&packed))
                .collect();
            assert!(!satisfied(&relation, &values, &[]));
        }
    }

    #[test]
    fn rewritten_range_is_checked_with_full_width_advice() {
        let mut cs = ConstraintSystem::default();
        let left = cs.advice_column();
        let right = cs.advice_column();
        cs.create_gate("linear definition and range", |meta| {
            let left = meta.query_advice(left, Rotation::cur());
            let right = meta.query_advice(right, Rotation::cur());
            [
                left.clone() - right.clone(),
                left * (Expression::Constant(Fp::ONE) - right),
            ]
        });
        let data = Grid::new(4, &cs).finish(cs);
        let relation = compile_with_binary(&data, None, BinaryCircuit::default(), true).unwrap();
        let mut advice = vec![vec![Fp::ONE; data.rows]; 2];
        let (_, values, _) = witness_with_binary(&relation, &data, &advice, &[], &[]).unwrap();
        assert!(satisfied(&relation, &values, &[]));

        advice[0][0] = Fp::from(2);
        advice[1][0] = Fp::from(2);
        assert!(!witness_with_binary(&relation, &data, &advice, &[], &[])
            .is_ok_and(|(_, values, _)| satisfied(&relation, &values, &[])));
    }

    #[test]
    fn binary_bindings_resolve_aliases_and_require_exact_inputs() {
        let data = binary_data(true);
        let relation = compile_with_binary(&data, None, bound_binary(4, (0, 0)), false).unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let public = [Fp::from(13)];
        let instance = [&public[..]];
        let inputs = [true, false, true, true];
        let (packed, values, _) =
            witness_with_binary(&relation, &data, &advice, &instance, &inputs).unwrap();
        assert_eq!(relation.public.len(), 1);
        assert!(satisfied(&relation, &values, &instance));
        for (index, bit) in inputs.into_iter().enumerate() {
            assert_eq!(packed.bit(relation.binary_start + index), bit);
        }
        assert!(witness_with_binary(&relation, &data, &advice, &instance, &inputs[..3]).is_err());
        assert!(witness_with_binary(&relation, &data, &advice, &instance, &[false; 5]).is_err());
        let (_, values, _) =
            witness_with_binary(&relation, &data, &advice, &instance, &[false; 4]).unwrap();
        assert!(!satisfied(&relation, &values, &instance));
    }

    #[test]
    fn binary_binding_widths_propagate_to_packed_preimages() {
        let mut cs = ConstraintSystem::default();
        let columns = [cs.advice_column(), cs.advice_column(), cs.advice_column()];
        cs.create_gate("pack nibbles", |meta| {
            let [lo, hi, word] =
                columns.map(|column| meta.query_advice(column, crate::poly::Rotation::cur()));
            vec![word - lo - hi * Fp::from(16)]
        });
        let data = Grid::new(4, &cs).finish(cs);
        let mut builder = BinaryCircuit::builder();
        for _ in 0..8 {
            builder.input().unwrap();
        }
        let bound = Bound {
            binary: builder.build(),
            runs: vec![((0, 0), 0..4), ((1, 0), 4..8)],
        };
        let relation = compile_with_binary(&data, None, bound, false).unwrap();
        let word = relation
            .steps
            .iter()
            .find_map(|step| match step {
                Step::Read(var, cell) if *cell as usize == 2 * data.rows => Some(*var),
                _ => None,
            })
            .unwrap();
        assert_eq!(relation.slots[word as usize].width, 8);
        let mut advice = vec![vec![Fp::ZERO; data.rows]; 3];
        advice[0][0] = Fp::from(15);
        advice[1][0] = Fp::from(15);
        advice[2][0] = Fp::from(255);
        let (_, values, _) =
            witness_with_binary(&relation, &data, &advice, &[], &[true; 8]).unwrap();
        assert!(satisfied(&relation, &values, &[]));
        advice[2][0] = Fp::from(256);
        assert!(witness_with_binary(&relation, &data, &advice, &[], &[true; 8]).is_err());
    }

    #[test]
    fn binary_bindings_check_fixed_alias_widths() {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let fixed = cs.fixed_column();
        cs.enable_equality(advice);
        cs.enable_equality(fixed);
        let mut assembly = Grid::new(4, &cs);
        assembly
            .assign_fixed(
                || "fixed binding",
                fixed,
                0,
                || CircuitValue::known(Fp::from(16)),
            )
            .unwrap();
        assembly.copy(advice.into(), 0, fixed.into(), 0).unwrap();
        let data = assembly.finish(cs);
        assert!(compile_with_binary(&data, None, bound_binary(4, (0, 0)), false).is_err());
        let relation = compile_with_binary(&data, None, bound_binary(5, (0, 0)), false).unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let (_, values, _) = witness_with_binary(
            &relation,
            &data,
            &advice,
            &[],
            &[false, false, false, false, true],
        )
        .unwrap();
        assert!(satisfied(&relation, &values, &[]));
    }

    #[test]
    fn full_width_binary_binding_rejects_modulus_alias() {
        let data = binary_data(false);
        let relation = compile_with_binary(
            &data,
            None,
            bound_binary(Fp::NUM_BITS as usize, (0, 0)),
            false,
        )
        .unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let zero = vec![false; Fp::NUM_BITS as usize];
        let (_, values, _) = witness_with_binary(&relation, &data, &advice, &[], &zero).unwrap();
        assert!(satisfied(&relation, &values, &[]));
        let mut modulus = (-Fp::ONE).to_repr();
        modulus[0] += 1;
        let inputs = (0..Fp::NUM_BITS as usize)
            .map(|i| modulus[i / 8] >> (i % 8) & 1 != 0)
            .collect::<Vec<_>>();
        let (_, values, _) = witness_with_binary(&relation, &data, &advice, &[], &inputs).unwrap();
        assert!(!satisfied(&relation, &values, &[]));
    }

    fn table(kind: LookupKind, delta: u64) -> layout::Lookup {
        let mut table: Vec<_> = (0..1024u64)
            .rev()
            .map(|index| {
                let mut row = vec![
                    Fp::from(index),
                    Fp::from(index + delta),
                    Fp::from(index * index + delta),
                ];
                if matches!(kind, LookupKind::Tagged) {
                    row.insert(0, Fp::ONE);
                }
                row
            })
            .collect();
        if matches!(kind, LookupKind::Tagged) {
            table.push(vec![Fp::ZERO; 4]);
        }
        layout::Lookup {
            table,
            key_positions: match kind {
                LookupKind::Plain => vec![0],
                LookupKind::Tagged => vec![0, 1],
            },
            inputs: Vec::new(),
        }
    }

    #[test]
    fn recognizes_both_indexed_encodings_without_table_order() {
        for kind in [LookupKind::Plain, LookupKind::Tagged] {
            let lookup = table(kind, 17);
            let (detected, rows) = indexed_table(&lookup).unwrap();
            assert_eq!(detected.columns(), kind.columns());
            assert_eq!(rows.len(), lookup.table.len());
            for (index, row) in rows.iter().enumerate() {
                assert_eq!(detected.row_index(row), Some(index));
                assert!(lookup
                    .table
                    .iter()
                    .any(|entry| entry == &row[..kind.columns()]));
            }
        }
    }

    #[test]
    fn requires_the_exact_declared_key_positions() {
        for kind in [LookupKind::Plain, LookupKind::Tagged] {
            let lookup = table(kind, 17);
            for positions in [
                vec![],
                vec![0],
                vec![1],
                vec![2],
                vec![0, 1],
                vec![0, 2],
                vec![1, 2],
                vec![0, 1, 2],
                vec![1, 0],
                vec![0, 0],
                vec![4],
            ] {
                if positions == lookup.key_positions {
                    continue;
                }
                let mut candidate = table(kind, 17);
                candidate.key_positions = positions;
                assert!(indexed_table(&candidate).is_none());
            }
        }
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_indexed_encodings() {
        assert!(indexed_table(&layout::Lookup {
            table: Vec::new(),
            key_positions: vec![0],
            inputs: Vec::new(),
        })
        .is_none());
        for kind in [LookupKind::Plain, LookupKind::Tagged] {
            let mut lookup = table(kind, 17);
            lookup.table.pop();
            assert!(indexed_table(&lookup).is_none());
            let mut lookup = table(kind, 17);
            lookup.table.push(lookup.table[0].clone());
            assert!(indexed_table(&lookup).is_none());
            let mut lookup = table(kind, 17);
            lookup.table[1].pop();
            assert!(indexed_table(&lookup).is_none());
            let column = usize::from(matches!(kind, LookupKind::Tagged));
            for index in [Fp::ZERO, Fp::from(1024), Fp::from(65536), -Fp::ONE] {
                let mut lookup = table(kind, 17);
                lookup.table[0][column] = index;
                assert!(indexed_table(&lookup).is_none());
            }
        }
        for column in 0..4 {
            let mut lookup = table(LookupKind::Tagged, 17);
            lookup.table.last_mut().unwrap()[column] = Fp::ONE;
            assert!(indexed_table(&lookup).is_none());
        }
        let mut lookup = table(LookupKind::Tagged, 17);
        lookup.table[0][0] = Fp::from(2);
        assert!(indexed_table(&lookup).is_none());
    }
}
