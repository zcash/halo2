//! Lift the Halo2 layout to equations over Pallas itself.

mod separated_binary;
mod split_lookup;

pub(in crate::plonk::bitz) use separated_binary::{BoundBits, SeparatedBinary};

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::plonk::keygen::assembly::Assembled;
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::bitz::{BinaryCircuit, InstanceShape};

use super::layout::{self, Atom, Cell, Expr, Layout};
#[cfg(test)]
pub(in crate::plonk::bitz) use split_lookup::SelectionRow;

pub(in crate::plonk::bitz) use split_lookup::{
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
pub(in crate::plonk::bitz) enum Value {
    Constant(Fp),
    Var(Var),
}

impl Value {
    pub(in crate::plonk::bitz) fn evaluate(self, values: &[Fp]) -> Fp {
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

    // Distribution treats the entire linear form as one factor.
    fn term_count(&self) -> usize {
        self.products.len()
            + usize::from(!self.linear.is_empty())
            + usize::from(self.constant != Fp::ZERO)
    }

    fn degree(&self) -> usize {
        self.products
            .iter()
            .map(FactoredProduct::len)
            .max()
            .unwrap_or_else(|| usize::from(!self.linear.is_empty()))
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
            // Materialized expressions can contain products of different
            // degrees. Frame each product so its factors have a unique parse.
            key.extend_from_slice(&term.len().to_le_bytes());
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
pub(in crate::plonk::bitz) struct BitProduct {
    pub(in crate::plonk::bitz) equation: usize,
    pub(in crate::plonk::bitz) output: Var,
    pub(in crate::plonk::bitz) left: Var,
    pub(in crate::plonk::bitz) right: Var,
}

/// The plain table contains (index, x, y). The tagged table contains
/// (enabled, index, x, y) and has one all-zero disabled row.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) enum LookupKind {
    Plain,
    Tagged,
}

impl LookupKind {
    pub(in crate::plonk::bitz) fn columns(self) -> usize {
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

pub(in crate::plonk::bitz) struct IndexedLookup {
    pub(in crate::plonk::bitz) kind: LookupKind,
    pub(in crate::plonk::bitz) table: Vec<[Fp; 4]>,
    pub(in crate::plonk::bitz) inputs: Vec<[Value; 4]>,
    pub(in crate::plonk::bitz) counts: Vec<Var>,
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
    pub(in crate::plonk::bitz) bit_products: Vec<BitProduct>,
    pub(crate) factored: bool,
    pub(in crate::plonk::bitz) lookups: Vec<IndexedLookup>,
    pub(in crate::plonk::bitz) selections: Vec<SplitSelection>,
    pub(crate) slots: Vec<Slot>,
    pub(crate) public: Vec<(usize, Cell)>,
    pub(crate) bits: usize,
    pub(crate) binary_start: usize,
    pub(crate) binary: BinaryCircuit,
    pub(in crate::plonk::bitz) separated_binary: Option<SeparatedBinary>,
    pub(crate) instance_shape: Option<InstanceShape>,
    pub(crate) instance_columns: usize,
    pub(crate) rows: usize,
    pub(crate) usable_rows_end: usize,
    pub(crate) advice_len: usize,
    /// EXPERIMENT (in-place cells): the compile mode where a bound cell
    /// reads its bound bits, and the number of such cells.
    pub(crate) in_place: Option<usize>,
    steps: Vec<Step>,
}

/// EXPERIMENT (in-place cells): the bit of a view on the binary witness
/// before the start of the binary witness is known. `bind_binary` moves
/// each such slot to its place.
const IN_PLACE_BASE: usize = 1 << 60;

/// How a bound Halo2 cell meets its bits of the binary witness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BindingMode {
    /// A view of the bound bits equals the cell (the default).
    Copy,
    /// EXPERIMENT (in-place cells): the cell reads its bound bits.
    InPlace,
    /// The arithmetic witness is a prefix, for a grid with this number of
    /// rows. The binary sumcheck checks each binding as bit equalities.
    Separated(usize),
}

struct Compiler {
    relation: Relation,
    widths: Vec<u8>,
    sources: Vec<Option<Var>>,
    views: BTreeMap<usize, Var>,
    materialized: BTreeMap<Vec<u8>, Var>,
    // Public cells whose range checks are discharged by their slot widths.
    packed_public: Vec<Cell>,
}

impl Relation {
    pub(crate) fn compile(
        data: &Assembled<Fp>,
        instance_shape: Option<InstanceShape>,
    ) -> Result<Self, &'static str> {
        if !data.cs.binary_bound_advice.is_empty() {
            return Err("the circuit requires a binary circuit to bind some of its cells");
        }
        Self::compile_with_binary(data, instance_shape, BinaryCircuit::default(), false)
    }

    pub(crate) fn compile_with_binary(
        data: &Assembled<Fp>,
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
    ) -> Result<Self, &'static str> {
        Self::compile_mode(
            data,
            instance_shape,
            binary,
            eliminate_linear_advice,
            BindingMode::Copy,
        )
    }

    /// EXPERIMENT (in-place cells): with `in_place`, a bound cell takes
    /// its bound bits as its only source. See `Compiler::bind_in_place`.
    pub(crate) fn compile_with_bindings(
        data: &Assembled<Fp>,
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
        in_place: bool,
    ) -> Result<Self, &'static str> {
        let mode = if in_place {
            BindingMode::InPlace
        } else {
            BindingMode::Copy
        };
        Self::compile_mode(data, instance_shape, binary, eliminate_linear_advice, mode)
    }

    /// With `separate_at`, the arithmetic witness is a prefix of the packed
    /// witness. The value is the number of rows of the opening grid.
    pub(in crate::plonk::bitz) fn compile_binary(
        data: &Assembled<Fp>,
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Self, &'static str> {
        let mode = separate_at.map_or(BindingMode::Copy, BindingMode::Separated);
        Self::compile_mode(data, instance_shape, binary, eliminate_linear_advice, mode)
    }

    /// One relation has one binding mode. The in-place cells and the
    /// separated layout both move the bound cells, so they exclude each other.
    fn compile_mode(
        data: &Assembled<Fp>,
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        eliminate_linear_advice: bool,
        mode: BindingMode,
    ) -> Result<Self, &'static str> {
        // Check physical addresses before copy aliases can merge them. Layout
        // compilation checks the other direction, including any missing cells.
        let mut bound = BTreeSet::new();
        for binding in &binary.bindings {
            let first = bound.insert(binding.cell);
            let requirement = data.cs.binary_bound_advice.get(&binding.cell.0);
            let context = requirement.map(|r| r.context.as_ref()).unwrap_or_default();
            if binding.context.as_ref() != context {
                return Err("binary binding context differs from the configured advice column");
            }
            if let Some(width) = requirement.and_then(|r| r.exact_width) {
                if binding.bits != width {
                    return Err("binary binding width differs from the configured advice column");
                }
                if !first
                    || data
                        .binary_bound_cells
                        .binary_search(&binding.cell)
                        .is_err()
                {
                    return Err("unexpected binary binding for an advice column");
                }
            }
        }
        let (mut layout, aliases) = Layout::compile(data, instance_shape.as_ref(), &bound)?;
        let bindings = binary
            .bindings
            .iter()
            .map(|binding| {
                let atom = layout.resolve(&aliases, binding.cell)?;
                layout.bound(atom, binding.bits)?;
                Ok((binding.start, binding.bits, atom))
            })
            .collect::<Result<Vec<_>, &'static str>>()?;
        drop(aliases);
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
            packed_public: Vec::new(),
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
                instance_columns: data.cs.num_instance_columns,
                rows: layout.rows,
                usable_rows_end: layout.active,
                advice_len: layout.advice_len,
                in_place: None,
                steps: Vec::new(),
            },
        };
        let bindings = if mode == BindingMode::InPlace {
            c.bind_in_place(bindings)?
        } else {
            bindings
        };
        for (_, gate) in layout.gates {
            // A rewritten gate may expose a range that was absent when the
            // slot widths were inferred. Use the packed range checks only when
            // the stored width is already small enough. Keep public checks
            // explicit in the reduced layout so they bind to their instances.
            // A packed range on a public cell still needs its bound slot.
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
            } else if let Some((cell, _)) = range {
                c.pack_public(cell);
            }
        }
        for (lookup, table) in layout.lookups.into_iter().zip(tables) {
            c.lookup(lookup, table, matches!(mode, BindingMode::Separated(_)))?;
        }
        c.bind_packed_public()?;
        match mode {
            BindingMode::Separated(rows) if c.relation.binary.bits != 0 => {
                c.bind_separated_binary(bindings, rows)?
            }
            _ => c.bind_binary(bindings)?,
        }
        if c.relation.factored {
            c.relation.products.sort_by_key(|term| term.factors.len());
        }
        c.relation
            .bit_products
            .sort_unstable_by_key(|p| (p.right, p.equation));
        if std::env::var_os("HALO2_FULL_BITZ_CENSUS").is_some() {
            println!(
                "layout active_rows={} materialized_fields={}",
                layout.active,
                c.materialized.len(),
            );
        }
        Ok(c.relation)
    }

    pub(in crate::plonk::bitz) fn compact_opening_work(&self) -> bool {
        !self.lookups.is_empty() || !self.selections.is_empty()
    }

    /// Check public-input dimensions and any declared lengths and value bounds.
    /// As in Halo 2, public inputs occupy usable rows only.
    pub(crate) fn accepts_instance(&self, instance: &[&[Fp]]) -> bool {
        instance.len() == self.instance_columns
            && instance
                .iter()
                .all(|column| column.len() <= self.usable_rows_end)
            && self
                .instance_shape
                .as_ref()
                .is_none_or(|shape| shape.accepts(instance))
    }

    pub(crate) fn public_cell(&self, instance: &[&[Fp]], cell: Cell) -> Fp {
        let index = cell as usize - self.advice_len;
        instance[index / self.rows]
            .get(index % self.rows)
            .copied()
            .unwrap_or(Fp::ZERO)
    }

    /// Physical advice cells read by the compiled witness program.
    pub(crate) fn advice_cells(&self) -> impl Iterator<Item = usize> + '_ {
        self.steps.iter().filter_map(|step| match step {
            Step::Read(_, cell) if (*cell as usize) < self.advice_len => Some(*cell as usize),
            _ => None,
        })
    }

    #[cfg(test)]
    fn witness_with_binary(
        &self,
        advice: &[Vec<Fp>],
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<(Packed, Vec<Fp>, Vec<[bool; 2]>), &'static str> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance columns");
        }
        if advice.len() != self.advice_len / self.rows
            || advice.iter().any(|column| column.len() != self.rows)
        {
            return Err("wrong advice columns");
        }
        self.witness_from_advice(instance, inputs, |index| {
            advice[index / self.rows][index % self.rows]
        })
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
    /// EXPERIMENT (in-place cells): give each bound cell a view on its
    /// bound bits as its only slot. The cell then has no slot in the
    /// Pallas region and no equation with a second slot.
    ///
    /// A cell qualifies when its width is the width of its binding and it
    /// has no slot yet. Then the view has the range of the slot that the
    /// cell had before: the integers below `2^width`, and below the
    /// modulus for a binding of full width (`canonical`). The other
    /// bindings are returned. `bind_binary` gives them the equation with a
    /// second slot, as before.
    ///
    /// This runs before the gates are compiled, so the start of the binary
    /// witness is not known. A view has its bit above `IN_PLACE_BASE`
    /// until `bind_binary` moves it.
    fn bind_in_place(
        &mut self,
        bindings: Vec<(usize, usize, Atom)>,
    ) -> Result<Vec<(usize, usize, Atom)>, &'static str> {
        let mut rest = Vec::new();
        let mut cells = 0;
        for (start, width, atom) in bindings {
            let cell = match atom {
                Atom::Cell(cell)
                    if self.sources[cell as usize].is_none()
                        && self.widths[cell as usize] as usize == width =>
                {
                    cell
                }
                _ => {
                    rest.push((start, width, atom));
                    continue;
                }
            };
            if start
                .checked_add(width)
                .is_none_or(|end| end > self.relation.binary.bits)
            {
                return Err("invalid binary binding interval");
            }
            let view = self.view(IN_PLACE_BASE + start, width);
            self.relation.steps.push(Step::Packed(view));
            self.sources[cell as usize] = Some(view);
            if cell as usize >= self.relation.advice_len {
                // A public cell keeps its equation with the instance.
                self.relation
                    .public
                    .push((self.relation.equations.len(), cell));
                self.emit(Poly::value(Value::Var(view)))?;
            }
            if width == Fp::NUM_BITS as usize {
                self.canonical(Value::Var(view))?;
            }
            cells += 1;
        }
        self.relation.in_place = Some(cells);
        Ok(rest)
    }

    fn bind_binary(&mut self, bindings: Vec<(usize, usize, Atom)>) -> Result<(), &'static str> {
        let offset = self.relation.bits;
        self.relation.binary_start = offset;
        self.relation.bits = offset
            .checked_add(self.relation.binary.bits)
            .ok_or("binary witness too large")?;
        // EXPERIMENT (in-place cells): move the views of the bound cells
        // and of their bits to the binary witness.
        if self.relation.in_place.is_some() {
            for slot in &mut self.relation.slots {
                if slot.bit >= IN_PLACE_BASE {
                    slot.bit = slot.bit - IN_PLACE_BASE + offset;
                }
            }
        }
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
        add: &super::binary_circuit::word_additions::Addition,
        words: &mut BTreeMap<(usize, usize), Var>,
    ) -> Result<(), &'static str> {
        use super::binary_circuit::word_additions::Bit;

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

    /// A range check discharged by a slot's width emits no equation. Remember a
    /// public cell, so that the check binds its instance value even when no
    /// other constraint reads the cell.
    fn pack_public(&mut self, cell: Cell) {
        if cell as usize >= self.relation.advice_len {
            self.packed_public.push(cell);
        }
    }

    /// Give each remembered public cell its slot and instance equation. Doing
    /// this after the gates and lookups keeps every slot they read in place.
    fn bind_packed_public(&mut self) -> Result<(), &'static str> {
        for cell in std::mem::take(&mut self.packed_public) {
            self.read(Atom::Cell(cell))?;
        }
        Ok(())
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
        a.normalize();
        b.normalize();
        if a.products.is_empty() && a.linear.is_empty() {
            return Ok(b.scale(a.constant));
        }
        if b.products.is_empty() && b.linear.is_empty() {
            return Ok(a.scale(b.constant));
        }
        // An indexed lookup enables factored gates throughout the circuit.
        // Bound both the expansion of products of sums and the degree of
        // single-term products. Each distinct degree d needs d terminal
        // values in the factored sumcheck, all of which need masking.
        // Splitting at degree eight bounds that cost to 2 + ... + 8 = 35.
        const MAX_EXPANDED_TERMS: usize = 64;
        const MAX_DEGREE: usize = 8;
        if !self.relation.factored
            || a.term_count().saturating_mul(b.term_count()) > MAX_EXPANDED_TERMS
            || a.degree().saturating_add(b.degree()) > MAX_DEGREE
        {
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
                    match atom {
                        Atom::Const(x) => {
                            if u32::from(layout::bits(x)) > length.ilog2() {
                                return Err("constant outside range table");
                            }
                        }
                        Atom::Cell(cell) => self.pack_public(cell),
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
    use super::*;
    use crate::{
        plonk::{keygen::assembly::Assembly, Assignment, Column, ConstraintSystem, Fixed},
        poly::Rotation,
    };

    fn assemble_on_usable_rows(cs: ConstraintSystem<Fp>, enabled: Column<Fixed>) -> Assembled<Fp> {
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .fill_from_row(enabled, 0, crate::circuit::Value::known(Fp::ONE.into()))
            .unwrap();
        assembly.finish(cs)
    }

    fn binary_data(public: bool) -> Assembled<Fp> {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        cs.enable_equality(advice);
        let instance = public.then(|| {
            let column = cs.instance_column();
            cs.enable_equality(column);
            column
        });
        let mut assembly = Assembly::new(4, &cs).unwrap();
        if let Some(instance) = instance {
            assembly.copy(advice.into(), 0, instance.into(), 0).unwrap();
        }
        assembly.finish(cs)
    }

    fn bound_binary(width: usize, cell: layout::CellAddress) -> BinaryCircuit {
        let mut builder = BinaryCircuit::builder();
        let wires = (0..width)
            .map(|_| builder.input().unwrap())
            .collect::<Vec<_>>();
        builder.bind(cell, &wires).unwrap();
        builder.build()
    }

    fn satisfied(relation: &Relation, values: &[Fp], instance: &[&[Fp]]) -> bool {
        failing(relation, values, instance).is_empty()
    }

    /// The equations that the values do not satisfy.
    fn failing(relation: &Relation, values: &[Fp], instance: &[&[Fp]]) -> Vec<usize> {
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
        (0..equations.len())
            .filter(|&equation| equations[equation] != Fp::ZERO)
            .collect()
    }

    #[test]
    fn split_index_enforces_both_coordinates_and_the_disabled_row() {
        let mut cs = ConstraintSystem::default();
        for _ in 0..4 {
            cs.advice_column();
        }
        let data = Assembly::new(4, &cs).unwrap().finish(cs);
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
            let mut relation = Relation::compile(&data, None).unwrap();
            relation.factored = true;
            let mut compiler = Compiler {
                sources: vec![None; relation.advice_len],
                widths: vec![Fp::NUM_BITS as u8; relation.advice_len],
                views: BTreeMap::new(),
                materialized: BTreeMap::new(),
                packed_public: Vec::new(),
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
    fn separated_remap_rejects_a_slot_that_alternates_between_regions() {
        let mut builder = BinaryCircuit::builder();
        for _ in 0..2 {
            builder.input().unwrap();
        }
        let mut relation = Relation::compile(&binary_data(false), None).unwrap();
        relation.binary = builder.build();
        let mut compiler = Compiler {
            sources: vec![None; relation.advice_len],
            widths: vec![1; relation.advice_len],
            views: BTreeMap::new(),
            materialized: BTreeMap::new(),
            packed_public: Vec::new(),
            relation,
        };
        // Four one-bit cells occupy consecutive bits. Binding the second and
        // fourth moves them behind the other two.
        for cell in 0..4 {
            compiler.read(Atom::Cell(cell)).unwrap();
        }
        // This view starts on the first cell and ends on the last. Its
        // endpoints stay three addresses apart while the middle bits swap.
        compiler.view(0, 4);
        let bindings = vec![(0, 1, Atom::Cell(1)), (1, 1, Atom::Cell(3))];
        assert_eq!(
            compiler.bind_separated_binary(bindings, 128),
            Err("binary split would break a packed slot")
        );
    }

    #[test]
    fn separated_binding_moves_cached_bit_views_with_their_cells() {
        let width = Fp::NUM_BITS as usize;
        let mut builder = BinaryCircuit::builder();
        for _ in 0..2 * width {
            builder.input().unwrap();
        }
        let mut relation = Relation::compile(&binary_data(false), None).unwrap();
        relation.binary = builder.build();
        let mut compiler = Compiler {
            sources: vec![None; relation.advice_len],
            widths: vec![Fp::NUM_BITS as u8; relation.advice_len],
            views: BTreeMap::new(),
            materialized: BTreeMap::new(),
            packed_public: Vec::new(),
            relation,
        };
        // The canonical check of each full-width cell caches a view of each of its
        // bits. Both cells then move behind the arithmetic bits of those checks,
        // which puts the first where the second was.
        let bindings = vec![(0, width, Atom::Cell(0)), (width, width, Atom::Cell(1))];
        compiler.bind_separated_binary(bindings, 128).unwrap();
        let first = compiler.sources[0].unwrap();
        let start = compiler.relation.slots[first as usize].bit;
        for i in 0..width {
            let Value::Var(view) = compiler.bit(Value::Var(first), i) else {
                unreachable!("a cell bit is a variable");
            };
            assert_eq!(
                compiler.relation.slots[view as usize].bit,
                start + i,
                "bit {i}"
            );
        }
    }

    #[test]
    fn whole_word_overflow_is_checked() {
        const WORD_BITS: usize = u64::BITS as usize;
        let mut builder = BinaryCircuit::builder();
        let _binary_only = builder.input().unwrap();
        let inputs = [u64::MAX, u64::MAX, 2];
        let words: [[crate::plonk::bitz::BinaryWire; WORD_BITS]; 3] =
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
            let relation = Relation::compile_binary(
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
    fn final_row_rotation_constrains_the_first_public_input() {
        let mut cs = ConstraintSystem::default();
        let public = cs.instance_column();
        let advice = cs.advice_column();
        cs.create_gate("next input is zero", |meta| {
            [meta.query_instance(public, Rotation::next())]
        });
        // The zero-padded instance disables this gate on blinded advice rows.
        cs.create_gate("input times advice", |meta| {
            [meta.query_instance(public, Rotation::cur())
                * meta.query_advice(advice, Rotation::cur())]
        });
        let data = Assembly::new(4, &cs).unwrap().finish(cs);
        let relation = Relation::compile(&data, None).unwrap();

        // With zero advice, the only violation for input 1 is at row 15.
        for value in [Fp::ZERO, Fp::ONE] {
            let column = [value];
            let instance = [&column[..]];
            let accepts = relation
                .witness_from_advice(&instance, &[], |_| Fp::ZERO)
                .is_ok_and(|(_, values, _)| satisfied(&relation, &values, &instance));
            assert_eq!(accepts, value == Fp::ZERO);
        }
    }

    #[test]
    fn rejects_a_gate_that_rotates_into_blinded_advice() {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let selector = cs.selector();
        cs.create_gate("previous advice is zero", |meta| {
            [meta.query_selector(selector) * meta.query_advice(advice, Rotation::prev())]
        });
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .enable_selector(|| "first row", &selector, 0)
            .unwrap();
        let data = assembly.finish(cs);
        assert!(matches!(
            Relation::compile(&data, None),
            Err("gate queries blinded advice")
        ));
    }

    #[test]
    fn lookup_rotations_only_read_usable_advice() {
        const K: u32 = 4;
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let public = cs.instance_column();
        let selector = cs.complex_selector();
        let left = cs.lookup_table_column();
        let right = cs.lookup_table_column();
        cs.lookup(|meta| {
            let q = meta.query_selector(selector);
            let p = meta.query_instance(public, Rotation::cur());
            let prev = meta.query_advice(advice, Rotation::prev());
            let next = meta.query_advice(advice, Rotation::next());
            vec![(q.clone() * p * prev, left), (q * next, right)]
        });

        // At row 0 the first coordinate wraps into blinding. At the last
        // usable row the second coordinate advances into blinding. Selecting
        // row 1 leaves both boundary queries disabled.
        let last = (1 << K) - cs.blinding_factors() - 2;
        let blinded = Some("lookup queries blinded advice");
        for (row, expected) in [(0, blinded), (last, blinded), (1, None)] {
            let mut assembly = Assembly::new(K, &cs).unwrap();
            assembly
                .enable_selector(|| "lookup", &selector, row)
                .unwrap();
            let data = assembly.finish(cs.clone());
            assert_eq!(Relation::compile(&data, None).err(), expected, "row {row}");
        }
    }

    #[test]
    fn public_zeros_disable_blinded_gate_and_lookup_queries() {
        use crate::plonk::{
            bitz::InstanceValue::{Signed, Unsigned},
            VirtualCells,
        };

        for lookup in [false, true] {
            let mut cs = ConstraintSystem::default();
            let a = cs.advice_column();
            let p = cs.instance_column();
            let q = cs.complex_selector();
            let input = |m: &mut VirtualCells<'_, Fp>| {
                m.query_selector(q)
                    * m.query_instance(p, Rotation::cur())
                    * m.query_advice(a, Rotation::prev())
            };
            let error = if lookup {
                let table = cs.lookup_table_column();
                cs.lookup(|m| vec![(input(m), table)]);
                "lookup queries blinded advice"
            } else {
                cs.create_gate("public switch", |m| [input(m)]);
                "gate queries blinded advice"
            };
            let mut assembly = Assembly::new(4, &cs).unwrap();
            assembly.enable_selector(|| "first row", &q, 0).unwrap();
            let data = assembly.finish(cs);
            for column in [vec![], vec![Unsigned(0)], vec![Signed(0)]] {
                let shape = InstanceShape::new([column]);
                assert!(Relation::compile(&data, Some(shape)).is_ok());
            }
            for shape in [None, Some(InstanceShape::new([[Unsigned(1)]]))] {
                assert_eq!(Relation::compile(&data, shape).err(), Some(error));
            }
        }
    }

    #[test]
    fn copied_public_zero_still_constrains_the_other_public_cell() {
        use crate::plonk::bitz::InstanceValue::Unsigned;

        let mut cs = ConstraintSystem::default();
        let a = cs.advice_column();
        let p = cs.instance_column();
        cs.enable_equality(a);
        cs.enable_equality(p);
        let q = cs.selector();
        cs.create_gate("copied switch", |m| {
            let switch = m.query_instance(p, Rotation::cur()) + m.query_advice(a, Rotation::cur());
            [m.query_selector(q) * switch * m.query_advice(a, Rotation::prev())]
        });
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly.enable_selector(|| "first row", &q, 0).unwrap();
        assembly.copy(a.into(), 0, p.into(), 0).unwrap();
        assembly.copy(a.into(), 0, p.into(), 1).unwrap();
        let shape = InstanceShape::new([[Unsigned(1), Unsigned(0)]]);
        let relation = Relation::compile(&assembly.finish(cs), Some(shape)).unwrap();
        let valid = [Fp::ZERO, Fp::ZERO];
        let invalid = [Fp::ONE, Fp::ZERO];
        let (_, values, _) = relation
            .witness_from_advice(&[&valid], &[], |_| Fp::ZERO)
            .unwrap();
        assert!(satisfied(&relation, &values, &[&valid]));
        assert!(relation.accepts_instance(&[&invalid]));
        assert!(!satisfied(&relation, &values, &[&invalid]));
    }

    #[test]
    fn indexed_lookup_bounds_expansion_of_unrelated_gates() {
        use crate::{circuit::Value, plonk::Expression};

        let mut cs = ConstraintSystem::default();
        let x = cs.advice_column();
        let index = cs.advice_column();
        let q = cs.complex_selector();
        let table = cs.lookup_table_column();
        cs.create_gate("power", |m| {
            let base = m.query_advice(x, Rotation::cur()) + Expression::Constant(Fp::ONE);
            [m.query_selector(q) * (1..16).fold(base.clone(), |acc, _| acc * base.clone())]
        });
        cs.create_gate("sum of powers", |m| {
            // Each power has only one term, so the expansion budget alone
            // would allow every degree from 2 through 16 into the opening.
            let base = m.query_advice(x, Rotation::cur()) + m.query_advice(index, Rotation::cur());
            let mut power = base.clone();
            let mut sum = Expression::Constant(Fp::ZERO);
            for _ in 2..=16 {
                power = power * base.clone();
                sum = sum + power.clone();
            }
            [m.query_selector(q) * sum]
        });
        cs.lookup_with_key(|m| {
            let i = m.query_selector(q) * m.query_advice(index, Rotation::cur());
            vec![
                (i.clone(), table, true),
                (i.clone(), table, false),
                (i, table, false),
            ]
        });
        let mut assembly = Assembly::new(11, &cs).unwrap();
        assembly.enable_selector(|| "one row", &q, 0).unwrap();
        for row in 0..1024 {
            assembly
                .assign_table_cell(
                    &|| "index".to_owned(),
                    crate::plonk::TableCell { column: table, row },
                    &mut || Value::known(Fp::from(row as u64).into()),
                )
                .unwrap();
        }
        let data = assembly.finish(cs);
        let relation =
            Relation::compile_binary(&data, None, BinaryCircuit::default(), true, Some(1 << 16))
                .unwrap();
        assert!(relation.factored);
        // Unbounded distribution emitted 32,767 products for the first gate.
        assert!(relation.products.len() < 256);
        assert!(relation.products.iter().all(|term| term.factors.len() <= 8));
        let witness = |value, index| {
            relation
                .witness_from_advice(
                    &[],
                    &[],
                    |cell| {
                        if cell < data.rows {
                            value
                        } else {
                            index
                        }
                    },
                )
                .unwrap()
                .1
        };
        let mut valid = witness(-Fp::ONE, Fp::ONE);
        assert!(satisfied(&relation, &valid, &[]));
        // In each case exactly one gate fails and the index remains in range.
        assert!(!satisfied(&relation, &witness(Fp::ZERO, Fp::ZERO), &[]));
        assert!(!satisfied(&relation, &witness(-Fp::ONE, Fp::from(2)), &[]));

        // Check the equation defining a materialized intermediate directly.
        let intermediate = relation
            .steps
            .iter()
            .find_map(|step| match step {
                Step::Evaluate(var, _)
                    if relation.slots[*var as usize].width == Fp::NUM_BITS as usize =>
                {
                    Some(*var as usize)
                }
                _ => None,
            })
            .unwrap();
        valid[intermediate] += Fp::ONE;
        assert!(!satisfied(&relation, &valid, &[]));
    }

    #[test]
    fn rewritten_range_is_checked_with_full_width_advice() {
        use crate::plonk::Expression;

        let mut cs = ConstraintSystem::default();
        let enabled = cs.fixed_column();
        let left = cs.advice_column();
        let right = cs.advice_column();
        cs.create_gate("linear definition and range", |meta| {
            let q = meta.query_fixed(enabled);
            let left = meta.query_advice(left, Rotation::cur());
            let right = meta.query_advice(right, Rotation::cur());
            [
                q.clone() * (left.clone() - right.clone()),
                q * left * (Expression::Constant(Fp::ONE) - right),
            ]
        });
        let data = assemble_on_usable_rows(cs, enabled);
        let relation =
            Relation::compile_with_binary(&data, None, BinaryCircuit::default(), true).unwrap();
        let mut advice = vec![vec![Fp::ONE; data.rows]; 2];
        let (_, values, _) = relation.witness_with_binary(&advice, &[], &[]).unwrap();
        assert!(satisfied(&relation, &values, &[]));

        advice[0][0] = Fp::from(2);
        advice[1][0] = Fp::from(2);
        assert!(!relation
            .witness_with_binary(&advice, &[], &[])
            .is_ok_and(|(_, values, _)| satisfied(&relation, &values, &[])));
    }

    #[test]
    fn binary_bindings_resolve_aliases_and_require_exact_inputs() {
        let data = binary_data(true);
        let relation =
            Relation::compile_with_binary(&data, None, bound_binary(4, (0, 0)), false).unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let public = [Fp::from(13)];
        let instance = [&public[..]];
        let inputs = [true, false, true, true];
        let (packed, values, _) = relation
            .witness_with_binary(&advice, &instance, &inputs)
            .unwrap();
        assert_eq!(relation.public.len(), 1);
        assert!(satisfied(&relation, &values, &instance));
        for (index, bit) in inputs.into_iter().enumerate() {
            assert_eq!(packed.bit(relation.binary_start + index), bit);
        }
        assert!(relation
            .witness_with_binary(&advice, &instance, &inputs[..3])
            .is_err());
        assert!(relation
            .witness_with_binary(&advice, &instance, &[false; 5])
            .is_err());
        let (_, values, _) = relation
            .witness_with_binary(&advice, &instance, &[false; 4])
            .unwrap();
        assert!(!satisfied(&relation, &values, &instance));
    }

    #[test]
    fn binary_binding_addresses_are_checked() {
        let data = binary_data(false);
        for cell in [
            (1, 0),
            (usize::MAX, 0),
            (0, data.usable_rows.end),
            (0, usize::MAX),
        ] {
            assert!(
                Relation::compile_with_binary(&data, None, bound_binary(1, cell), false).is_err()
            );
        }
    }

    /// One advice column that requires binary bindings, with `rows` assigned.
    fn delegated_data(rows: &[usize]) -> Assembled<Fp> {
        use crate::circuit::Value;

        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        cs.enable_equality(advice);
        cs.require_binary_binding(advice);
        let mut assembly = Assembly::new(4, &cs).unwrap();
        for &row in rows {
            assembly
                .assign_advice(|| "delegated", advice, row, Value::<Fp>::unknown)
                .unwrap();
        }
        assembly.finish(cs)
    }

    /// Bind one input bit to each of `rows` in the first advice column.
    fn bind_rows(rows: &[usize]) -> BinaryCircuit {
        let mut builder = BinaryCircuit::builder();
        for &row in rows {
            let wire = builder.input().unwrap();
            builder.bind((0, row), &[wire]).unwrap();
        }
        builder.build()
    }

    #[test]
    fn delegated_cells_require_binary_bindings() {
        let data = delegated_data(&[0, 2, 2]);
        assert_eq!(data.binary_bound_cells, [(0, 0), (0, 2)]);
        // Without a binary circuit, nothing constrains these cells.
        assert!(Relation::compile(&data, None).is_err());
        // With one, every assigned cell needs a binding of its own.
        for rows in [&[][..], &[0], &[2], &[0, 1]] {
            let binary = bind_rows(rows);
            let compiled = Relation::compile_with_binary(&data, None, binary, false);
            assert!(compiled.is_err(), "bound rows {rows:?}");
        }
        assert!(Relation::compile_with_binary(&data, None, bind_rows(&[0, 2]), false).is_ok());

        // A column without assignments needs no binding, but still a binary circuit.
        let unassigned = delegated_data(&[]);
        assert!(Relation::compile(&unassigned, None).is_err());
        assert!(
            Relation::compile_with_binary(&unassigned, None, BinaryCircuit::default(), false)
                .is_ok()
        );
    }

    #[test]
    fn exact_binary_bindings_check_addresses_multiplicity_and_width() {
        use crate::circuit::Value;

        let mut cs = ConstraintSystem::default();
        let column = cs.advice_column();
        cs.require_exact_binary_bindings(column, 1, &[]);
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .assign_advice(|| "delegated", column, 0, Value::<Fp>::unknown)
            .unwrap();
        let data = assembly.finish(cs);
        let compile = |binary| Relation::compile_with_binary(&data, None, binary, false);
        assert!(compile(bind_rows(&[0])).is_ok());
        assert!(compile(bind_rows(&[])).is_err());
        assert!(compile(bind_rows(&[0, 0])).is_err());
        assert!(compile(bind_rows(&[0, 1])).is_err());
        assert!(compile(bound_binary(2, (0, 0))).is_err());
    }

    #[test]
    fn binary_binding_contexts_must_match_each_configured_cell() {
        use crate::circuit::Value;

        let mut cs = ConstraintSystem::default();
        let column = cs.advice_column();
        cs.require_binary_binding_with_context(column, b"first");
        let mut assembly = Assembly::new(4, &cs).unwrap();
        for row in 0..2 {
            assembly
                .assign_advice(|| "delegated", column, row, Value::<Fp>::unknown)
                .unwrap();
        }
        let data = assembly.finish(cs);
        let compile = |context: &[u8]| {
            let mut builder = BinaryCircuit::builder();
            for (row, tag) in [b"first".as_slice(), context].into_iter().enumerate() {
                let bit = builder.input().unwrap();
                builder.bind_with_context((0, row), &[bit], tag).unwrap();
            }
            Relation::compile_with_binary(&data, None, builder.build(), false)
        };
        assert!(compile(b"first").is_ok());
        assert!(compile(b"second").is_err());
        assert!(compile(&[]).is_err());
    }

    #[test]
    fn delegated_reads_need_bindings_before_linear_elimination() {
        use crate::circuit::Value;

        for lookup in [false, true] {
            let mut cs = ConstraintSystem::default();
            let advice = cs.advice_column();
            let public = cs.instance_column();
            let q = cs.complex_selector();
            cs.require_binary_binding(advice);
            if lookup {
                let table = cs.lookup_table_column();
                cs.lookup(|m| {
                    vec![(
                        m.query_selector(q) * m.query_advice(advice, Rotation::next()),
                        table,
                    )]
                });
            } else {
                cs.create_gate("public equals delegated cell", |m| {
                    [m.query_selector(q)
                        * (m.query_advice(advice, Rotation::next())
                            - m.query_instance(public, Rotation::cur()))]
                });
            }
            let mut assembly = Assembly::new(4, &cs).unwrap();
            assembly.enable_selector(|| "", &q, 0).unwrap();
            // The enabled expression reads row 1. Disabled rows read other
            // addresses, including blinded ones, and need no extra bindings.
            for row in [0, 2] {
                assembly
                    .assign_advice(|| "", advice, row, Value::<Fp>::unknown)
                    .unwrap();
            }
            let data = assembly.finish(cs);
            for (eliminate, split) in [(false, None), (true, None), (true, Some(1 << 16))] {
                let compile =
                    |rows| Relation::compile_binary(&data, None, bind_rows(rows), eliminate, split);
                assert_eq!(
                    compile(&[0, 2]).err(),
                    Some("a cell that requires a binary binding has none")
                );
                assert!(compile(&[0, 1, 2]).is_ok());
            }
        }
    }

    #[test]
    fn delegated_copy_endpoints_need_their_own_bindings() {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let fixed = cs.fixed_column();
        cs.require_binary_binding(advice);
        cs.enable_equality(advice);
        cs.enable_equality(fixed);
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly.copy(advice.into(), 1, fixed.into(), 0).unwrap();
        let data = assembly.finish(cs);
        assert_eq!(
            Relation::compile_with_binary(&data, None, bind_rows(&[]), true).err(),
            Some("a cell that requires a binary binding has none")
        );
        assert!(Relation::compile_with_binary(&data, None, bind_rows(&[1]), true).is_ok());
    }

    #[test]
    fn binary_binding_widths_propagate_to_packed_preimages() {
        let mut cs = ConstraintSystem::default();
        let enabled = cs.fixed_column();
        let columns = [cs.advice_column(), cs.advice_column(), cs.advice_column()];
        cs.create_gate("pack nibbles", |meta| {
            let [lo, hi, word] = columns.map(|column| meta.query_advice(column, Rotation::cur()));
            vec![meta.query_fixed(enabled) * (word - lo - hi * Fp::from(16))]
        });
        let data = assemble_on_usable_rows(cs, enabled);
        let mut builder = BinaryCircuit::builder();
        for column in 0..2 {
            let wires = (0..4).map(|_| builder.input().unwrap()).collect::<Vec<_>>();
            builder.bind((column, 0), &wires).unwrap();
        }
        let relation = Relation::compile_with_binary(&data, None, builder.build(), false).unwrap();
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
        let (_, values, _) = relation
            .witness_with_binary(&advice, &[], &[true; 8])
            .unwrap();
        assert!(satisfied(&relation, &values, &[]));
        advice[2][0] = Fp::from(256);
        assert!(relation
            .witness_with_binary(&advice, &[], &[true; 8])
            .is_err());
    }

    #[test]
    fn binary_bindings_check_fixed_alias_widths() {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        let fixed = cs.fixed_column();
        cs.enable_equality(advice);
        cs.enable_equality(fixed);
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly
            .assign_fixed(
                || "fixed binding",
                fixed,
                0,
                || crate::circuit::Value::known(Fp::from(16)),
            )
            .unwrap();
        assembly.copy(advice.into(), 0, fixed.into(), 0).unwrap();
        let data = assembly.finish(cs);
        assert!(
            Relation::compile_with_binary(&data, None, bound_binary(4, (0, 0)), false).is_err()
        );
        let relation =
            Relation::compile_with_binary(&data, None, bound_binary(5, (0, 0)), false).unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let (_, values, _) = relation
            .witness_with_binary(&advice, &[], &[false, false, false, false, true])
            .unwrap();
        assert!(satisfied(&relation, &values, &[]));
    }

    #[test]
    fn full_width_binary_binding_rejects_modulus_alias() {
        let data = binary_data(false);
        let relation = Relation::compile_with_binary(
            &data,
            None,
            bound_binary(Fp::NUM_BITS as usize, (0, 0)),
            false,
        )
        .unwrap();
        let advice = vec![vec![Fp::ZERO; data.rows]];
        let zero = vec![false; Fp::NUM_BITS as usize];
        let (_, values, _) = relation.witness_with_binary(&advice, &[], &zero).unwrap();
        assert!(satisfied(&relation, &values, &[]));
        let mut modulus = (-Fp::ONE).to_repr();
        modulus[0] += 1;
        let inputs = (0..Fp::NUM_BITS as usize)
            .map(|i| modulus[i / 8] >> (i % 8) & 1 != 0)
            .collect::<Vec<_>>();
        let (_, values, _) = relation.witness_with_binary(&advice, &[], &inputs).unwrap();
        assert!(!satisfied(&relation, &values, &[]));
    }

    /// The separated layout compares the wires with the bits of the cell's own slot.
    /// A prover can spell both as the value plus the modulus, so that every bit agrees
    /// and only the canonical check on the cell rejects them.
    #[test]
    fn separated_full_width_binding_rejects_modulus_alias() {
        let width = Fp::NUM_BITS as usize;
        let data = binary_data(false);
        let relation =
            Relation::compile_binary(&data, None, bound_binary(width, (0, 0)), false, Some(128))
                .unwrap();
        let placement = relation.separated_binary.as_ref().unwrap();
        let [binding] = placement.bindings.as_slice() else {
            panic!("one binding");
        };
        let BoundBits::Cell(cell) = binding.bits else {
            panic!("a binding to a cell");
        };
        let cell_var = relation
            .steps
            .iter()
            .find_map(|step| match step {
                Step::Read(var, 0) => Some(*var),
                _ => None,
            })
            .unwrap();
        let limbs = |bytes: [u8; 32]| -> [u64; 4] {
            std::array::from_fn(|i| u64::from_le_bytes(bytes[8 * i..][..8].try_into().unwrap()))
        };
        let mut modulus = (-Fp::ONE).to_repr();
        modulus[0] += 1;
        let modulus = limbs(modulus);

        // The alias is a second 255-bit spelling for values below 2^255 - p, the
        // largest of which spells as 255 ones.
        let largest = Fp::from(2).pow([Fp::NUM_BITS.into()]) - Fp::ONE;
        for value in [Fp::ZERO, Fp::from(5), largest] {
            let mut alias = [0; 4];
            let mut carry = 0;
            for ((sum, value), modulus) in alias.iter_mut().zip(limbs(value.to_repr())).zip(modulus)
            {
                let total = u128::from(value) + u128::from(modulus) + carry;
                *sum = total as u64;
                carry = total >> 64;
            }
            assert!(carry == 0 && alias[3] >> 63 == 0);
            let bits_of = |limbs: [u64; 4]| -> Vec<bool> {
                (0..width)
                    .map(|i| limbs[i / 64] >> (i % 64) & 1 != 0)
                    .collect()
            };
            let mut advice = vec![vec![Fp::ZERO; data.rows]];
            advice[0][0] = value;

            let (_, values, _) = relation
                .witness_with_binary(&advice, &[], &bits_of(limbs(value.to_repr())))
                .unwrap();
            assert!(satisfied(&relation, &values, &[]));

            // Give the wires the alias, write the cell's slot as the alias too, and
            // recompute every value that reads those bits.
            let (mut packed, mut values, _) = relation
                .witness_with_binary(&advice, &[], &bits_of(alias))
                .unwrap();
            for (word, limb) in cell.words().zip(alias) {
                packed.write(word, limb).unwrap();
            }
            for step in &relation.steps {
                match step {
                    Step::Packed(var) => {
                        values[*var as usize] = relation.slots[*var as usize].read(&packed);
                    }
                    Step::Evaluate(var, poly) => {
                        let value = poly.evaluate(&values);
                        values[*var as usize] = value;
                        relation.slots[*var as usize]
                            .write(&mut packed, value)
                            .unwrap();
                    }
                    _ => {}
                }
            }
            // The values are what the committed bits spell, the cell still holds
            // its value, and every wire equals its bit of the cell.
            assert!(relation
                .slots
                .iter()
                .zip(&values)
                .all(|(slot, &value)| slot.read(&packed) == value));
            assert_eq!(values[cell_var as usize], value);
            assert!((0..width).all(|i| {
                packed.bit(placement.address(binding.start + i)) == packed.bit(cell.bit + i)
            }));
            // Only the last equation, the canonical check's final comparison, fails.
            assert_eq!(
                failing(&relation, &values, &[]),
                [relation.equations.len() - 1]
            );
        }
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

    /// EXPERIMENT (in-place cells): compile a relation in the two modes.
    fn both_modes(data: &Assembled<Fp>, binary: &BinaryCircuit) -> [Relation; 2] {
        [false, true].map(|in_place| {
            Relation::compile_with_bindings(data, None, binary.clone(), false, in_place).unwrap()
        })
    }

    #[test]
    fn a_bound_cell_reads_its_bits_in_place() {
        let data = binary_data(true);
        let [copy, in_place] = both_modes(&data, &bound_binary(4, (0, 0)));
        // Two slots before: the cell and the view. One slot now: the view.
        assert_eq!((copy.slots.len(), copy.bits), (2, 8));
        assert_eq!((in_place.slots.len(), in_place.bits), (1, 4));
        assert_eq!((copy.in_place, in_place.in_place), (None, Some(1)));
        assert_eq!(in_place.binary_start, 0);
        assert_eq!((in_place.slots[0].bit, in_place.slots[0].width), (0, 4));
        assert_eq!(in_place.public.len(), 1);
        assert_eq!(in_place.advice_cells().count(), 0);
        let advice = vec![vec![Fp::ZERO; data.rows]];
        // The two modes accept the same pairs of bits and public value.
        for bits in 0..16u64 {
            let inputs: Vec<_> = (0..4).map(|i| bits >> i & 1 != 0).collect();
            for public in [0, 1, 7, 13, 15, 16, 31] {
                let public = [Fp::from(public)];
                let instance = [&public[..]];
                let accepted = [&copy, &in_place].map(|relation| {
                    relation
                        .witness_with_binary(&advice, &instance, &inputs)
                        .is_ok_and(|(_, values, _)| satisfied(relation, &values, &instance))
                });
                assert_eq!(accepted[0], accepted[1]);
                assert_eq!(accepted[1], public[0] == Fp::from(bits));
            }
        }
    }

    #[test]
    fn a_full_width_cell_in_place_rejects_the_modulus_alias() {
        let data = binary_data(false);
        let width = Fp::NUM_BITS as usize;
        let [copy, in_place] = both_modes(&data, &bound_binary(width, (0, 0)));
        // The canonical check is the same: one slot and one product for a bit.
        assert_eq!(copy.products.len(), in_place.products.len());
        assert_eq!(copy.bits, in_place.bits + width);
        assert_eq!(copy.equations.len(), in_place.equations.len() + 1);
        let mut advice = vec![vec![Fp::ZERO; data.rows]];
        let mut modulus = (-Fp::ONE).to_repr();
        modulus[0] += 1;
        let bits = |repr: [u8; 32]| -> Vec<bool> {
            (0..width)
                .map(|i| repr[i / 8] >> (i % 8) & 1 != 0)
                .collect()
        };
        let mut above = modulus;
        above[0] += 5;
        for (inputs, expected) in [
            (vec![false; width], true),
            (bits((-Fp::ONE).to_repr()), true),
            (bits(Fp::from(77).to_repr()), true),
            (bits(modulus), false),
            (bits(above), false),
            (vec![true; width], false),
        ] {
            // The prover gives the cell that agrees with the bits.
            let mut limbs = [0u64; 4];
            for (i, _) in inputs.iter().enumerate().filter(|(_, &bit)| bit) {
                limbs[i / 64] |= 1 << (i % 64);
            }
            advice[0][0] = Fp::from_raw(limbs);
            for relation in [&copy, &in_place] {
                let accepted = relation
                    .witness_with_binary(&advice, &[], &inputs)
                    .is_ok_and(|(_, values, _)| satisfied(relation, &values, &[]));
                assert_eq!(accepted, expected);
            }
        }
    }

    #[test]
    fn gates_read_cells_in_place() {
        let mut cs = ConstraintSystem::default();
        let columns = [cs.advice_column(), cs.advice_column(), cs.advice_column()];
        // The selector keeps the gate out of the blinded rows.
        let selector = cs.selector();
        cs.create_gate("pack nibbles", |meta| {
            let q = meta.query_selector(selector);
            let [lo, hi, word] =
                columns.map(|column| meta.query_advice(column, crate::poly::Rotation::cur()));
            vec![q * (word - lo - hi * Fp::from(16))]
        });
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly.enable_selector(|| "row 0", &selector, 0).unwrap();
        let data = assembly.finish(cs);
        let mut builder = BinaryCircuit::builder();
        for column in 0..2 {
            let wires = (0..4).map(|_| builder.input().unwrap()).collect::<Vec<_>>();
            builder.bind((column, 0), &wires).unwrap();
        }
        let [copy, in_place] = both_modes(&data, &builder.build());
        // The word keeps its slot of 8 bits. The two nibbles have no slot
        // in the Pallas region.
        assert_eq!(copy.binary_start, in_place.binary_start + 8);
        assert_eq!(copy.bits, in_place.bits + 8);
        assert_eq!(in_place.in_place, Some(2));
        assert_eq!(copy.equations.len(), in_place.equations.len() + 2);
        for bits in 0..256u64 {
            let inputs: Vec<_> = (0..8).map(|i| bits >> i & 1 != 0).collect();
            for word in [bits, bits ^ 1, 0, 255] {
                // The prover gives the cells that agree with the bits.
                let mut advice = vec![vec![Fp::ZERO; data.rows]; 3];
                advice[0][0] = Fp::from(bits & 15);
                advice[1][0] = Fp::from(bits >> 4);
                advice[2][0] = Fp::from(word);
                let accepted = [&copy, &in_place].map(|relation| {
                    relation
                        .witness_with_binary(&advice, &[], &inputs)
                        .is_ok_and(|(_, values, _)| satisfied(relation, &values, &[]))
                });
                assert_eq!(accepted[0], accepted[1]);
                assert_eq!(accepted[1], word == bits);
            }
        }
    }

    #[test]
    fn a_cell_that_is_narrower_than_its_binding_keeps_its_slot() {
        let mut cs = ConstraintSystem::default();
        let advice = cs.advice_column();
        // The selector keeps the gate out of the blinded rows.
        let selector = cs.selector();
        cs.create_gate("bit", |meta| {
            let q = meta.query_selector(selector);
            let x = meta.query_advice(advice, crate::poly::Rotation::cur());
            vec![q * x.clone() * (crate::plonk::Expression::Constant(Fp::ONE) - x)]
        });
        let mut assembly = Assembly::new(4, &cs).unwrap();
        assembly.enable_selector(|| "row 0", &selector, 0).unwrap();
        let data = assembly.finish(cs);
        let [copy, in_place] = both_modes(&data, &bound_binary(4, (0, 0)));
        // The cell has one bit and the binding has four. The cell keeps
        // its slot of one bit, so the three high bits must be zero.
        assert_eq!(in_place.in_place, Some(0));
        assert_eq!(copy.bits, in_place.bits);
        assert_eq!(copy.slots.len(), in_place.slots.len());
        for bits in 0..16u64 {
            let inputs: Vec<_> = (0..4).map(|i| bits >> i & 1 != 0).collect();
            let mut values = vec![vec![Fp::ZERO; data.rows]];
            values[0][0] = Fp::from(bits & 1);
            for relation in [&copy, &in_place] {
                let accepted = relation
                    .witness_with_binary(&values, &[], &inputs)
                    .is_ok_and(|(_, values, _)| satisfied(relation, &values, &[]));
                assert_eq!(accepted, bits < 2, "bits {bits}");
            }
        }
    }
}
