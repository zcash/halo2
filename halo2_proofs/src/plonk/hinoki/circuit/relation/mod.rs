//! Lift the Halo2 layout to equations over Pallas itself.

use std::{collections::BTreeMap, sync::Arc};

use crate::plonk::ConstraintSystem;
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::hinoki::InstanceShape;

use super::{
    layout::{self, Atom, Cell, Expr, Layout},
    layouter::Collected,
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
    pub(crate) factored: bool,
    pub(in crate::plonk::hinoki) lookups: Vec<IndexedLookup>,
    pub(crate) slots: Vec<Slot>,
    pub(crate) public: Vec<(usize, Cell)>,
    pub(crate) bits: usize,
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
    ) -> Result<Self, &'static str> {
        let layout = Layout::compile_collected(cs, &collected, instance_shape.as_ref())?;
        let tables: Vec<_> = layout.lookups.iter().map(indexed_table).collect();
        let mut c = Compiler {
            sources: vec![None; layout.widths.len()],
            views: BTreeMap::new(),
            materialized: BTreeMap::new(),
            widths: layout.widths,
            relation: Self {
                equations: Vec::new(),
                products: Vec::new(),
                factored: tables.iter().any(Option::is_some),
                lookups: Vec::new(),
                slots: Vec::new(),
                public: Vec::new(),
                bits: 0,
                instance_shape,
                instance_columns: cs.num_instance_columns,
                instance_rows: layout.instance_rows,
                advice_len: layout.advice_len,
                steps: Vec::new(),
            },
        };
        for (_, gate) in layout.gates {
            let range = gate.range();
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
            c.lookup(lookup, table)?;
        }
        if c.relation.factored {
            c.relation.products.sort_by_key(|term| term.factors.len());
        }
        println!("layout materialized_fields={}", c.materialized.len());
        Ok(c.relation)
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

    pub(crate) fn witness(
        &self,
        instance: &[&[Fp]],
        advice: impl Fn(usize) -> Fp,
    ) -> Result<(Packed, Vec<Fp>), &'static str> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance columns");
        }
        let mut packed = Packed::new(self.bits);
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
        Ok((packed, values))
    }
}

impl Compiler {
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
    use super::*;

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
