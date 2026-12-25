//! Specialize Halo 2 gates on the full domain and lookups on the usable rows.
//! Resolve each copy cycle to a wire, including its fixed and instance endpoints.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::circuit::binary::CellAddress;
use crate::plonk::{keygen::assembly::Assembled, Any, ConstraintSystem, Expression};
use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use crate::plonk::hinoki::InstanceShape;

use super::layouter::{Collected, Endpoint};

pub type Cell = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Atom {
    Const(Fp),
    Cell(Cell),
}

#[derive(Debug)]
pub enum Expr {
    Atom(Atom),
    Neg(Box<Self>),
    Add(Box<Self>, Box<Self>),
    Mul(Box<Self>, Box<Self>),
    Scale(Fp, Box<Self>),
}

impl Expr {
    fn constant(value: Fp) -> Self {
        Self::Atom(Atom::Const(value))
    }

    fn neg(value: Self) -> Self {
        match value {
            Self::Atom(Atom::Const(value)) => Self::constant(-value),
            Self::Neg(inner) => *inner,
            value => Self::Neg(Box::new(value)),
        }
    }

    fn scale(value: Self, factor: Fp) -> Self {
        if factor == Fp::ZERO {
            return Self::constant(Fp::ZERO);
        }
        if factor == Fp::ONE {
            return value;
        }
        if factor == -Fp::ONE {
            return Self::neg(value);
        }
        match value {
            Self::Atom(Atom::Const(value)) => Self::constant(value * factor),
            Self::Scale(current, inner) => Self::scale(*inner, current * factor),
            value => Self::Scale(factor, Box::new(value)),
        }
    }

    fn add(a: Self, b: Self) -> Self {
        match (a, b) {
            (Self::Atom(Atom::Const(a)), Self::Atom(Atom::Const(b))) => Self::constant(a + b),
            (Self::Atom(Atom::Const(c)), value) | (value, Self::Atom(Atom::Const(c)))
                if c == Fp::ZERO =>
            {
                value
            }
            (a, b) => Self::Add(Box::new(a), Box::new(b)),
        }
    }

    fn mul(a: Self, b: Self) -> Self {
        match (a, b) {
            (Self::Atom(Atom::Const(c)), value) | (value, Self::Atom(Atom::Const(c))) => {
                Self::scale(value, c)
            }
            (a, b) => Self::Mul(Box::new(a), Box::new(b)),
        }
    }

    fn constant_value(&self) -> Option<Fp> {
        match *self {
            Self::Atom(Atom::Const(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn atom(&self) -> Option<Atom> {
        match *self {
            Self::Atom(atom) => Some(atom),
            _ => None,
        }
    }

    fn affine(&self, scale: Fp, constant: &mut Fp, terms: &mut BTreeMap<Cell, Fp>) -> Option<()> {
        match self {
            Self::Atom(Atom::Const(c)) => *constant += scale * c,
            Self::Atom(Atom::Cell(cell)) => *terms.entry(*cell).or_insert(Fp::ZERO) += scale,
            Self::Neg(inner) => inner.affine(-scale, constant, terms)?,
            Self::Scale(c, inner) => inner.affine(scale * c, constant, terms)?,
            Self::Add(a, b) => {
                a.affine(scale, constant, terms)?;
                b.affine(scale, constant, terms)?;
            }
            Self::Mul(..) => return None,
        }
        Some(())
    }

    fn visit_cells(&self, visit: &mut impl FnMut(Cell)) {
        match self {
            Self::Atom(Atom::Cell(cell)) => visit(*cell),
            Self::Atom(Atom::Const(_)) => {}
            Self::Neg(value) | Self::Scale(_, value) => value.visit_cells(visit),
            Self::Add(left, right) | Self::Mul(left, right) => {
                left.visit_cells(visit);
                right.visit_cells(visit);
            }
        }
    }

    fn substitute_linear(&mut self, definitions: &BTreeMap<Cell, Vec<(Cell, Fp)>>) {
        match self {
            Self::Atom(Atom::Cell(cell)) => {
                if let Some(terms) = definitions.get(cell) {
                    *self = terms
                        .iter()
                        .fold(Self::constant(Fp::ZERO), |sum, &(term, weight)| {
                            Self::add(sum, Self::scale(Self::Atom(Atom::Cell(term)), weight))
                        });
                }
            }
            Self::Atom(Atom::Const(_)) => {}
            Self::Neg(value) | Self::Scale(_, value) => value.substitute_linear(definitions),
            Self::Add(left, right) | Self::Mul(left, right) => {
                left.substitute_linear(definitions);
                right.substitute_linear(definitions);
            }
        }
    }

    fn range_factors(&self, limits: &mut Option<(Cell, u16)>) -> Option<()> {
        match self {
            Self::Mul(a, b) => {
                a.range_factors(limits)?;
                b.range_factors(limits)?;
            }
            Self::Neg(inner) | Self::Scale(_, inner) => inner.range_factors(limits)?,
            factor => {
                let mut constant = Fp::ZERO;
                let mut terms = BTreeMap::new();
                factor.affine(Fp::ONE, &mut constant, &mut terms)?;
                let (&cell, &coef) = terms.first_key_value()?;
                if terms.len() != 1 {
                    return None;
                }
                let root = if coef == Fp::ONE {
                    -constant
                } else if coef == -Fp::ONE {
                    constant
                } else {
                    return None;
                };
                let root = unsigned_64(root).filter(|root| *root <= 15)?;
                match limits {
                    Some((other, _)) if cell != *other => return None,
                    Some((_, mask)) => *mask |= 1 << root,
                    None => *limits = Some((cell, 1 << root)),
                }
            }
        }
        Some(())
    }

    pub fn range(&self) -> Option<(Cell, u16)> {
        let mut range = None;
        self.range_factors(&mut range)?;
        range
    }

    /// Recognize the running-sum check f*(1-f)=0 after specializing the
    /// selector and the fixed or copied cells.
    pub fn boolean_affine(&self) -> Option<(Fp, Vec<(Cell, Fp)>)> {
        let (a, b) = match self {
            Self::Mul(a, b) => (a, b),
            Self::Neg(expr) | Self::Scale(_, expr) => return expr.boolean_affine(),
            _ => return None,
        };
        let parse = |expr: &Self| {
            let mut constant = Fp::ZERO;
            let mut terms = BTreeMap::new();
            expr.affine(Fp::ONE, &mut constant, &mut terms)?;
            terms.retain(|_, c| *c != Fp::ZERO);
            Some((constant, terms))
        };
        let (constant, terms) = parse(a)?;
        let (other_constant, other_terms) = parse(b)?;
        if constant + other_constant != Fp::ONE
            || terms.len() != other_terms.len()
            || terms
                .iter()
                .zip(&other_terms)
                .any(|((a, c), (b, d))| a != b || *c + *d != Fp::ZERO)
        {
            return None;
        }
        Some((constant, terms.into_iter().collect()))
    }
}

pub struct Lookup {
    pub table: Vec<Vec<Fp>>,
    pub key_positions: Vec<usize>,
    pub inputs: Vec<Vec<Expr>>,
}

impl Lookup {
    pub fn column_widths(&self) -> Vec<u8> {
        (0..self.table[0].len())
            .map(|i| self.table.iter().map(|row| bits(row[i])).max().unwrap())
            .collect()
    }
}

pub struct Layout {
    pub gates: Vec<(usize, Expr)>,
    pub lookups: Vec<Lookup>,
    pub widths: Vec<u8>,
    pub rows: usize,
    pub active: usize,
    pub advice_len: usize,
}

impl Layout {
    /// Substitute homogeneous linear definitions of unrestricted private advice.
    /// A removed cell can be reconstructed from retained cells in its defining
    /// equation. Keep lookup and binary bindings in the original form.
    pub(super) fn eliminate_linear_advice(&mut self, protected: impl Iterator<Item = Cell>) {
        let mut protected: BTreeSet<_> = protected.collect();
        for lookup in &self.lookups {
            for expr in lookup.inputs.iter().flatten() {
                expr.visit_cells(&mut |cell| {
                    protected.insert(cell);
                });
            }
        }

        let mut uses = BTreeMap::<Cell, usize>::new();
        for (_, gate) in &self.gates {
            gate.visit_cells(&mut |cell| *uses.entry(cell).or_default() += 1);
        }

        let mut definitions = BTreeMap::new();
        self.gates.retain(|(_, gate)| {
            let mut constant = Fp::ZERO;
            let mut terms = BTreeMap::new();
            if gate.affine(Fp::ONE, &mut constant, &mut terms).is_none() || constant != Fp::ZERO {
                return true;
            }
            terms.retain(|_, weight| *weight != Fp::ZERO);
            // Limit expansion of the other gates and keep every definition
            // directly in terms of retained cells.
            if terms.len() > 5 || terms.keys().any(|cell| definitions.contains_key(cell)) {
                return true;
            }
            let Some(cell) = terms
                .keys()
                .copied()
                .filter(|&cell| {
                    (cell as usize) < self.advice_len
                        && self.widths[cell as usize] == Fp::NUM_BITS as u8
                        && !protected.contains(&cell)
                })
                .min_by_key(|cell| (uses[cell], *cell))
            else {
                return true;
            };
            let coefficient = -terms.remove(&cell).unwrap();
            let inverse = coefficient.invert().unwrap();
            protected.extend(terms.keys().copied());
            let definition = terms
                .into_iter()
                .map(|(cell, weight)| (cell, weight * inverse))
                .collect();
            definitions.insert(cell, definition);
            false
        });
        if !definitions.is_empty() {
            for (_, gate) in &mut self.gates {
                gate.substitute_linear(&definitions);
            }
        }
    }
}

/// A copy cycle can resolve an advice cell to another cell or to a fixed value.
/// Store the fixed values once per cycle so every advice cell only needs an index.
pub(super) struct CopyAliases {
    entries: Vec<u64>,
    constants: Vec<Fp>,
}

impl CopyAliases {
    const CONSTANT_TAG: u64 = 1 << Cell::BITS;

    fn new(advice_len: usize) -> Self {
        Self {
            entries: (0..advice_len as u64).collect(),
            constants: Vec::new(),
        }
    }

    fn set(&mut self, members: &[Cell], head: Atom) {
        if members.is_empty() {
            return;
        }
        let entry = match head {
            Atom::Cell(cell) => u64::from(cell),
            Atom::Const(value) => {
                let index = self.constants.len() as u64;
                self.constants.push(value);
                Self::CONSTANT_TAG + index
            }
        };
        for &cell in members {
            self.entries[cell as usize] = entry;
        }
    }

    fn get(&self, index: usize) -> Atom {
        let entry = self.entries[index];
        if entry < Self::CONSTANT_TAG {
            Atom::Cell(entry as Cell)
        } else {
            Atom::Const(self.constants[(entry - Self::CONSTANT_TAG) as usize])
        }
    }
}

impl Layout {
    pub(super) fn compile(
        data: &Assembled<Fp>,
        instance: Option<&InstanceShape>,
        bound: &BTreeSet<CellAddress>,
    ) -> Result<(Self, CopyAliases), &'static str> {
        let cs = &data.cs;
        let rows = data.rows;
        let active = data.usable_rows.end;
        let perm = &data.permutation.0;
        if rows == 0 || active > rows {
            return Err("invalid layout rows");
        }
        if data.fixed.len() != cs.num_fixed_columns {
            return Err("inconsistent Halo 2 query metadata");
        }
        // Synthesis records assignments, but a rotated query can also read a
        // cell that was never assigned. Each physical cell needs its own binding.
        let mut delegated = vec![false; cs.num_advice_columns];
        for column in &cs.binary_bound_advice {
            *delegated
                .get_mut(column.index())
                .ok_or("inconsistent Halo 2 query metadata")? = true;
        }
        let missing_binding =
            |column: usize, row| delegated[column] && !bound.contains(&(column, row));
        const MISSING_BINDING: &str = "a cell that requires a binary binding has none";
        if data
            .binary_bound_cells
            .iter()
            .any(|cell| !bound.contains(cell))
        {
            return Err(MISSING_BINDING);
        }
        // As in Halo 2, public inputs occupy usable rows only.
        if instance.is_some_and(|shape| !shape.fits(cs.num_instance_columns, active)) {
            return Err("unexpected instance layout");
        }
        let advice_len = cs
            .num_advice_columns
            .checked_mul(rows)
            .ok_or("layout too large")?;
        let cell_count = cs
            .num_instance_columns
            .checked_mul(rows)
            .and_then(|count| advice_len.checked_add(count))
            .filter(|&count| count <= Cell::MAX as usize)
            .ok_or("layout too large")?;
        // A zero-width instance cell is zero for every accepted instance.
        // Fold it and the zero padding before checking for blinded advice,
        // including when the cell is reached through a copy cycle.
        let mut widths = vec![Fp::NUM_BITS as u8; cell_count];
        for (column, cells) in widths[advice_len..].chunks_exact_mut(rows).enumerate() {
            if let Some(shape) = instance {
                for (row, width) in cells[..active].iter_mut().enumerate() {
                    *width = shape.width(column, row);
                }
            }
            cells[active..].fill(0);
        }
        let public_cell = |column: usize, row: usize, widths: &[u8]| {
            let index = advice_len + column * rows + row;
            if widths[index] == 0 {
                Atom::Const(Fp::ZERO)
            } else {
                Atom::Cell(index as Cell)
            }
        };
        let mut aliases = CopyAliases::new(advice_len);
        let copy_columns = cs.permutation.get_columns();
        if perm.len() != copy_columns.len()
            || perm.iter().any(|mapping| mapping.len() != rows)
            || copy_columns.iter().any(|column| {
                column.index()
                    >= match column.column_type() {
                        Any::Advice => cs.num_advice_columns,
                        Any::Instance => cs.num_instance_columns,
                        Any::Fixed => data.fixed.len(),
                    }
            })
            || data.fixed.iter().any(|column| column.len() != rows)
        {
            return Err("invalid copy layout");
        }
        let mut seen = vec![
            false;
            copy_columns
                .len()
                .checked_mul(rows)
                .ok_or("layout too large")?
        ];
        let mut gates = Vec::new();
        for (column, mapping) in perm.iter().enumerate() {
            for (row, &target) in mapping.iter().enumerate() {
                let start = (column, row);
                if target == start || seen[column * rows + row] {
                    continue;
                }
                let mut current = start;
                let mut advice = Vec::new();
                let mut public = Vec::new();
                let mut constant = None;
                loop {
                    let (column, row) = current;
                    if column >= copy_columns.len()
                        || row >= active
                        || std::mem::replace(&mut seen[column * rows + row], true)
                    {
                        return Err("invalid active copy cycle");
                    }
                    let copy_column = copy_columns[column];
                    let kind = *copy_column.column_type();
                    let index = copy_column.index();
                    let atom = match kind {
                        // A copy may replace the original address by a constant,
                        // public input or another advice cell during specialization.
                        Any::Advice if missing_binding(index, row) => return Err(MISSING_BINDING),
                        Any::Advice => Atom::Cell((index * rows + row) as Cell),
                        Any::Instance => public_cell(index, row, &widths),
                        Any::Fixed => Atom::Const(data.fixed[index][row]),
                    };
                    match atom {
                        Atom::Cell(cell) if kind == Any::Advice => advice.push(cell),
                        Atom::Cell(cell) => public.push(cell),
                        Atom::Const(value) => {
                            if constant.replace(value).is_some_and(|other| value != other) {
                                return Err("copy constants disagree");
                            }
                        }
                    }
                    current = perm[column][row];
                    if current == start {
                        break;
                    }
                }
                let head = match constant {
                    Some(value) => Atom::Const(value),
                    None => Atom::Cell(*public.first().or_else(|| advice.first()).unwrap()),
                };
                aliases.set(&advice, head);
                for cell in public {
                    let value = Atom::Cell(cell);
                    if value != head {
                        // Keep the public equality even when subsequent queries
                        // can use the zero forced by this cycle.
                        if head == Atom::Const(Fp::ZERO) {
                            widths[cell as usize] = 0;
                        }
                        gates.push((
                            usize::MAX,
                            Expr::add(Expr::Atom(value), Expr::neg(Expr::Atom(head))),
                        ));
                    }
                }
            }
        }

        let specialize = |expr: &Expression<Fp>, row| {
            let at = |rotation| (row as i64 + i64::from(rotation)).rem_euclid(rows as i64) as usize;
            specialize_with(expr, &|leaf| match leaf {
                Expression::Constant(value) => Expr::constant(*value),
                Expression::Selector(_) => unreachable!("compressed selectors"),
                Expression::Fixed(query) => {
                    Expr::constant(data.fixed[query.column_index][at(query.rotation.0)])
                }
                Expression::Advice(query) => {
                    Expr::Atom(aliases.get(query.column_index * rows + at(query.rotation.0)))
                }
                Expression::Instance(query) => Expr::Atom(public_cell(
                    query.column_index,
                    at(query.rotation.0),
                    &widths,
                )),
                _ => unreachable!("interior nodes are handled by the caller"),
            })
        };
        // Check surviving reads after disabled terms have folded away and before
        // linear elimination can remove a cell and its defining gate.
        let check_advice = |expr: &Expr, blinded| {
            let mut result = Ok(());
            expr.visit_cells(&mut |cell| {
                let cell = cell as usize;
                if cell < advice_len {
                    let row = cell % rows;
                    if row >= active {
                        result = Err(blinded);
                    } else if missing_binding(cell / rows, row) {
                        result = Err(MISSING_BINDING);
                    }
                }
            });
            result
        };
        // A custom gate on a final row can still query a usable cell by rotation.
        // Rows are independent. Each block keeps its rows in order, and the
        // blocks are joined in order, so the gates and the first error are
        // those of a single pass.
        const BLOCK: usize = 256;
        let blocks: Vec<Result<Vec<(usize, Expr)>, &'static str>> = (0..rows.div_ceil(BLOCK))
            .into_par_iter()
            .map(|block| {
                let mut kept = Vec::new();
                for row in block * BLOCK..rows.min((block + 1) * BLOCK) {
                    for (id, gate) in cs
                        .gates
                        .iter()
                        .flat_map(|gate| gate.polynomials())
                        .enumerate()
                    {
                        let expression = specialize(gate, row);
                        match expression.constant_value() {
                            Some(c) if c == Fp::ZERO => {}
                            Some(_) => return Err("constant gate fails"),
                            None => {
                                check_advice(&expression, "gate queries blinded advice")?;
                                kept.push((id, expression));
                            }
                        }
                    }
                }
                Ok(kept)
            })
            .collect();
        for block in blocks {
            gates.extend(block?);
        }
        let mut groups = BTreeMap::new();
        for lookup in &cs.lookups {
            let mut table = BTreeSet::new();
            let table_rows: Vec<_> = (0..active)
                .into_par_iter()
                .map(|row| {
                    lookup
                        .table_expressions
                        .iter()
                        .map(|expr| specialize(expr, row).constant_value().map(|c| c.to_repr()))
                        .collect::<Option<Vec<_>>>()
                })
                .collect();
            for values in table_rows {
                table.insert(values.ok_or("private table")?);
            }
            let tuples: Vec<_> = table.iter().cloned().collect();
            let inputs = groups
                .entry((tuples, lookup.key_positions.clone()))
                .or_insert_with(Vec::new);
            let input_rows: Vec<_> = (0..active)
                .into_par_iter()
                .map(|row| {
                    let values = lookup
                        .input_expressions
                        .iter()
                        .map(|expr| specialize(expr, row))
                        .collect::<Vec<_>>();
                    let constants = values
                        .iter()
                        .map(|expr| expr.constant_value().map(|value| value.to_repr()))
                        .collect::<Option<Vec<_>>>();
                    (values, constants)
                })
                .collect();
            for (values, constants) in input_rows {
                if let Some(constants) = constants {
                    if !table.contains(&constants) {
                        return Err("constant lookup fails");
                    }
                } else {
                    for value in &values {
                        check_advice(value, "lookup queries blinded advice")?;
                    }
                    inputs.push(values);
                }
            }
        }
        let lookups: Vec<_> = groups
            .into_iter()
            .filter(|(_, inputs)| !inputs.is_empty())
            .map(|((table, key_positions), inputs)| Lookup {
                key_positions,
                table: table
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|encoded| Fp::from_repr_vartime(encoded).unwrap())
                            .collect()
                    })
                    .collect(),
                inputs,
            })
            .collect();
        narrow_widths(&gates, &lookups, &mut widths);
        Ok((
            Self {
                gates,
                lookups,
                widths,
                rows,
                active,
                advice_len,
            },
            aliases,
        ))
    }

    /// Specializes the gates and the lookups of `cs` on what a circuit fixes,
    /// as Hinoki's layouter collected it.
    ///
    /// A region has no rows. A gate applies at each offset of a region, from
    /// zero through the largest that the region assigned or enabled a selector
    /// at, and a query reads the region's own cell at the offset plus the
    /// rotation. A fixed cell that the region did not assign is zero, and a
    /// selector that it did not enable is disabled. An advice cell that it did
    /// not assign is a cell of the region with a free value, which gets an
    /// index after those of the assigned cells.
    ///
    /// No gate applies outside a region. The gates of a circuit that would not
    /// hold on a row that nothing was assigned on are rejected, because such a
    /// circuit states something about rows, which it does not have here.
    pub(super) fn compile_collected(
        cs: &ConstraintSystem<Fp>,
        collected: &Collected,
        instance: Option<&InstanceShape>,
    ) -> Result<(Self, CopyAliases), &'static str> {
        const BEFORE_REGION: Cell = Cell::MAX;
        fn queries_instance(expr: &Expression<Fp>) -> bool {
            match expr {
                Expression::Instance(_) => true,
                Expression::Negated(a) | Expression::Scaled(a, _) => queries_instance(a),
                Expression::Sum(a, b) | Expression::Product(a, b) => {
                    queries_instance(a) || queries_instance(b)
                }
                _ => false,
            }
        }
        let gate_polys = || cs.gates.iter().flat_map(|gate| gate.polynomials());
        if gate_polys().any(queries_instance)
            || cs.lookups.iter().any(|lookup| {
                lookup
                    .input_expressions
                    .iter()
                    .chain(&lookup.table_expressions)
                    .any(queries_instance)
            })
        {
            return Err("a gate or a lookup queries an instance column");
        }

        // The free cells of each region: those that a query can read at an
        // offset of the region and that the region did not assign.
        let mut advice_len = collected.advice_cells;
        let mut free = Vec::with_capacity(collected.regions.len());
        for region in &collected.regions {
            let mut cells = HashMap::new();
            for offset in 0..region.height {
                for (column, rotation) in &cs.advice_queries {
                    let Some(target) = rotated(offset, rotation.0) else {
                        continue;
                    };
                    let key = (column.index(), target);
                    if !region.advice.contains_key(&key) {
                        cells.entry(key).or_insert_with(|| {
                            advice_len += 1;
                            advice_len - 1
                        });
                    }
                }
            }
            free.push(cells);
        }

        // An instance column has rows, which are the positions of the public
        // inputs. It is as long as the circuit or the declared shape reaches.
        let referenced = collected
            .equalities
            .iter()
            .flat_map(|&(a, b)| [a, b])
            .filter_map(|end| match end {
                Endpoint::Instance(column, row) => Some((column, row)),
                _ => None,
            });
        let mut rows = 1;
        for (column, row) in referenced {
            if column >= cs.num_instance_columns {
                return Err("invalid copy layout");
            }
            rows = rows.max(row.checked_add(1).ok_or("layout too large")?);
        }
        if let Some(shape) = instance {
            if !shape.fits(cs.num_instance_columns, usize::MAX) {
                return Err("unexpected instance layout");
            }
            rows = rows.max(shape.rows());
        }
        let cell_count = cs
            .num_instance_columns
            .checked_mul(rows)
            .and_then(|count| advice_len.checked_add(count))
            .filter(|&count| count < BEFORE_REGION as usize)
            .ok_or("layout too large")?;
        let mut widths = vec![Fp::NUM_BITS as u8; cell_count];
        if let Some(shape) = instance {
            for (column, cells) in widths[advice_len..].chunks_exact_mut(rows).enumerate() {
                for (row, width) in cells.iter_mut().enumerate() {
                    *width = shape.width(column, row);
                }
            }
        }
        let public_cell = |column: usize, row: usize, widths: &[u8]| {
            let index = advice_len + column * rows + row;
            if widths[index] == 0 {
                Atom::Const(Fp::ZERO)
            } else {
                Atom::Cell(index as Cell)
            }
        };

        // The cells that the equalities join are one wire: a constant if one of
        // them is, else a public input if one of them is, else the first of the
        // advice cells.
        let mut ends = Vec::<Atom>::new();
        let mut end_index = HashMap::<([u8; 32], bool), usize>::new();
        let mut parent = Vec::<usize>::new();
        let mut node = |end: Endpoint| -> Result<usize, &'static str> {
            let atom = match end {
                Endpoint::Advice(cell) => Atom::Cell(cell),
                Endpoint::Constant(value) => Atom::Const(value),
                Endpoint::Fixed(region, column, offset) => Atom::Const(
                    *collected
                        .regions
                        .get(region)
                        .and_then(|region| region.fixed.get(&(column, offset)))
                        .ok_or("an equality names a fixed cell that is not assigned")?,
                ),
                Endpoint::Instance(column, row) => public_cell(column, row, &widths),
            };
            let key = match atom {
                Atom::Cell(cell) => {
                    let mut repr = [0; 32];
                    repr[..4].copy_from_slice(&cell.to_le_bytes());
                    (repr, false)
                }
                Atom::Const(value) => (value.to_repr(), true),
            };
            Ok(*end_index.entry(key).or_insert_with(|| {
                ends.push(atom);
                parent.push(parent.len());
                parent.len() - 1
            }))
        };
        let mut pairs = Vec::with_capacity(collected.equalities.len());
        for &(a, b) in &collected.equalities {
            pairs.push((node(a)?, node(b)?));
        }
        fn find(parent: &mut [usize], mut node: usize) -> usize {
            while parent[node] != node {
                parent[node] = parent[parent[node]];
                node = parent[node];
            }
            node
        }
        for (a, b) in pairs {
            let (a, b) = (find(&mut parent, a), find(&mut parent, b));
            // The earlier node is the root, so that a class is found in the
            // order in which the circuit first named one of its cells.
            parent[a.max(b)] = a.min(b);
        }
        let mut classes = BTreeMap::<usize, Vec<Atom>>::new();
        for node in 0..ends.len() {
            classes
                .entry(find(&mut parent, node))
                .or_default()
                .push(ends[node]);
        }
        let mut aliases = CopyAliases::new(advice_len);
        let mut gates = Vec::new();
        for members in classes.into_values() {
            let mut constant = None;
            let mut advice = Vec::new();
            let mut public = Vec::new();
            for atom in members {
                match atom {
                    Atom::Const(value) => {
                        if constant.replace(value).is_some_and(|other| value != other) {
                            return Err("copy constants disagree");
                        }
                    }
                    Atom::Cell(cell) if (cell as usize) < advice_len => advice.push(cell),
                    Atom::Cell(cell) => public.push(cell),
                }
            }
            let head = match constant {
                Some(value) => Atom::Const(value),
                None => Atom::Cell(*public.first().or_else(|| advice.first()).unwrap()),
            };
            aliases.set(&advice, head);
            for cell in public {
                let value = Atom::Cell(cell);
                if value != head {
                    // Keep the public equality even when subsequent queries
                    // can use the zero forced by this class.
                    if head == Atom::Const(Fp::ZERO) {
                        widths[cell as usize] = 0;
                    }
                    gates.push((
                        usize::MAX,
                        Expr::add(Expr::Atom(value), Expr::neg(Expr::Atom(head))),
                    ));
                }
            }
        }

        // The cells of a region at an offset, or those of a row that nothing was
        // assigned on.
        let specialize = |expr: &Expression<Fp>, at: Option<(usize, usize)>| {
            specialize_with(expr, &|leaf| match leaf {
                Expression::Constant(value) => Expr::constant(*value),
                Expression::Selector(selector) => Expr::constant(
                    if at.is_some_and(|(region, offset)| {
                        collected.regions[region]
                            .selectors
                            .contains(&(selector.0, offset))
                    }) {
                        Fp::ONE
                    } else {
                        Fp::ZERO
                    },
                ),
                Expression::Fixed(query) => Expr::constant(
                    at.and_then(|(region, offset)| {
                        let offset = rotated(offset, query.rotation.0)?;
                        collected.regions[region]
                            .fixed
                            .get(&(query.column_index, offset))
                            .copied()
                    })
                    .unwrap_or(Fp::ZERO),
                ),
                Expression::Advice(query) => Expr::Atom(
                    at.and_then(|(region, offset)| {
                        let key = (query.column_index, rotated(offset, query.rotation.0)?);
                        Some(match collected.regions[region].advice.get(&key) {
                            Some(&cell) => aliases.get(cell as usize),
                            None => Atom::Cell(free[region][&key] as Cell),
                        })
                    })
                    .unwrap_or(Atom::Cell(BEFORE_REGION)),
                ),
                _ => unreachable!("instance queries are rejected, and the caller handles the rest"),
            })
        };
        let check_advice = |expr: &Expr| {
            let mut result = Ok(());
            expr.visit_cells(&mut |cell| {
                if cell == BEFORE_REGION {
                    result = Err("a gate or a lookup reads a cell before the start of its region");
                }
            });
            result
        };
        if gate_polys().any(|gate| {
            specialize(gate, None)
                .constant_value()
                .is_some_and(|value| value != Fp::ZERO)
        }) {
            return Err("constant gate fails");
        }

        let offsets: Vec<(usize, usize)> = collected
            .regions
            .iter()
            .enumerate()
            .flat_map(|(index, region)| (0..region.height).map(move |offset| (index, offset)))
            .collect();
        // Offsets are independent. Each block keeps its offsets in order, and
        // the blocks are joined in order, so the gates and the first error are
        // those of a single pass.
        const BLOCK: usize = 256;
        let blocks: Vec<Result<Vec<(usize, Expr)>, &'static str>> =
            (0..offsets.len().div_ceil(BLOCK))
                .into_par_iter()
                .map(|block| {
                    let mut kept = Vec::new();
                    let end = offsets.len().min((block + 1) * BLOCK);
                    for &at in &offsets[block * BLOCK..end] {
                        for (id, gate) in gate_polys().enumerate() {
                            let expression = specialize(gate, Some(at));
                            match expression.constant_value() {
                                Some(c) if c == Fp::ZERO => {}
                                Some(_) => return Err("constant gate fails"),
                                None => {
                                    check_advice(&expression)?;
                                    kept.push((id, expression));
                                }
                            }
                        }
                    }
                    Ok(kept)
                })
                .collect();
        for block in blocks {
            gates.extend(block?);
        }

        let mut groups = BTreeMap::new();
        for lookup in &cs.lookups {
            // A table is the cells of its columns, which one `assign_table` call
            // assigned, so the columns of a lookup have one length.
            let column_of = |expr: &Expression<Fp>| match expr {
                Expression::Fixed(query) if query.rotation.0 == 0 => {
                    collected.tables.get(&query.column_index)
                }
                _ => None,
            };
            let columns = lookup
                .table_expressions
                .iter()
                .map(column_of)
                .collect::<Option<Vec<_>>>()
                .ok_or("private table")?;
            let length = columns.first().map_or(0, |column| column.len());
            if columns.iter().any(|column| column.len() != length) {
                return Err("the columns of a lookup table differ in length");
            }
            let table: BTreeSet<Vec<_>> = (0..length)
                .map(|row| columns.iter().map(|column| column[row].to_repr()).collect())
                .collect();
            let tuples: Vec<_> = table.iter().cloned().collect();
            let inputs = groups
                .entry((tuples, lookup.key_positions.clone()))
                .or_insert_with(Vec::new);
            let input_at = |at| {
                let values = lookup
                    .input_expressions
                    .iter()
                    .map(|expr| specialize(expr, at))
                    .collect::<Vec<_>>();
                let constants = values
                    .iter()
                    .map(|expr| expr.constant_value().map(|value| value.to_repr()))
                    .collect::<Option<Vec<_>>>();
                (values, constants)
            };
            if input_at(None).1.is_some_and(|row| !table.contains(&row)) {
                return Err("constant lookup fails");
            }
            let input_rows: Vec<_> = (0..offsets.len())
                .into_par_iter()
                .map(|index| input_at(Some(offsets[index])))
                .collect();
            for (values, constants) in input_rows {
                if let Some(constants) = constants {
                    if !table.contains(&constants) {
                        return Err("constant lookup fails");
                    }
                } else {
                    for value in &values {
                        check_advice(value)?;
                    }
                    inputs.push(values);
                }
            }
        }
        let lookups: Vec<_> = groups
            .into_iter()
            .filter(|(_, inputs)| !inputs.is_empty())
            .map(|((table, key_positions), inputs)| Lookup {
                key_positions,
                table: table
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|encoded| Fp::from_repr_vartime(encoded).unwrap())
                            .collect()
                    })
                    .collect(),
                inputs,
            })
            .collect();
        narrow_widths(&gates, &lookups, &mut widths);
        Ok((
            Self {
                gates,
                lookups,
                widths,
                rows,
                active: rows,
                advice_len,
            },
            aliases,
        ))
    }

    /// The wire of an advice cell that the circuit assigned.
    pub(super) fn resolve_cell(&self, aliases: &CopyAliases, cell: Cell) -> Atom {
        aliases.get(cell as usize)
    }

    /// Resolve an active advice address through the same aliases as gate queries.
    pub(super) fn resolve(
        &self,
        aliases: &CopyAliases,
        (column, row): CellAddress,
    ) -> Result<Atom, &'static str> {
        if column >= self.advice_len / self.rows || row >= self.active {
            return Err("binary binding outside active advice");
        }
        Ok(aliases.get(column * self.rows + row))
    }

    pub(crate) fn bound(&mut self, atom: Atom, width: usize) -> Result<(), &'static str> {
        if width == 0 || width > Fp::NUM_BITS as usize {
            return Err("invalid binary binding width");
        }
        match atom {
            Atom::Cell(cell) => {
                self.widths[cell as usize] = self.widths[cell as usize].min(width as u8)
            }
            Atom::Const(value) if usize::from(bits(value)) > width => {
                return Err("binary binding constant exceeds its width");
            }
            Atom::Const(_) => {}
        }
        Ok(())
    }

    pub(crate) fn propagate_widths(&mut self) {
        propagate_narrow_words(&self.gates, &mut self.widths);
    }
}

/// A fixed factor disables most gates on most rows. A product whose
/// left factor is zero is zero without specializing the right one.
fn specialize_with(expr: &Expression<Fp>, leaf: &impl Fn(&Expression<Fp>) -> Expr) -> Expr {
    match expr {
        Expression::Negated(a) => Expr::neg(specialize_with(a, leaf)),
        Expression::Sum(a, b) => Expr::add(specialize_with(a, leaf), specialize_with(b, leaf)),
        Expression::Product(a, b) => {
            let a = specialize_with(a, leaf);
            if a.constant_value() == Some(Fp::ZERO) {
                return a;
            }
            Expr::mul(a, specialize_with(b, leaf))
        }
        Expression::Scaled(a, factor) => Expr::scale(specialize_with(a, leaf), *factor),
        leaf_expression => leaf(leaf_expression),
    }
}

/// The offset that a query with `rotation` reads from `offset`, if it is not
/// before the start of the region.
fn rotated(offset: usize, rotation: i32) -> Option<usize> {
    usize::try_from(i64::try_from(offset).ok()? + i64::from(rotation)).ok()
}

/// Narrows each cell to the width that a lookup column or a range gate gives it.
fn narrow_widths(gates: &[(usize, Expr)], lookups: &[Lookup], widths: &mut [u8]) {
    for lookup in lookups {
        let widths_by_column = lookup.column_widths();
        for input in &lookup.inputs {
            for (expr, &width) in input.iter().zip(&widths_by_column) {
                if let Some(Atom::Cell(cell)) = expr.atom() {
                    widths[cell as usize] = widths[cell as usize].min(width);
                }
            }
        }
    }
    for (_, gate) in gates {
        if let Some((cell, mask)) = gate.range() {
            let high = u16::BITS - mask.leading_zeros() - 1;
            widths[cell as usize] = widths[cell as usize].min(high_bits(u64::from(high)));
        }
    }
}

fn propagate_narrow_words(gates: &[(usize, Expr)], widths: &mut [u8]) {
    // BLAKE2b's packing rows express a wider word as a nonnegative
    // bounded sum of earlier nibbles. Infer those widths from the equality.
    let mut rows = Vec::new();
    for (_, gate) in gates {
        let (c, terms, upper) = if let Some((c, terms)) = gate.boolean_affine() {
            (c, terms, 1)
        } else {
            let mut c = Fp::ZERO;
            let mut terms = BTreeMap::new();
            if gate.affine(Fp::ONE, &mut c, &mut terms).is_none() {
                continue;
            }
            (c, terms.into_iter().collect(), 0)
        };
        let Some(c) = small_signed(c) else { continue };
        let terms = terms
            .into_iter()
            .filter(|(_, coeff)| *coeff != Fp::ZERO)
            .map(|(cell, coeff)| small_signed(coeff).map(|c| (cell, c)))
            .collect::<Option<Vec<_>>>();
        if let Some(terms) = terms {
            if terms.len() <= 16 {
                rows.push((c, terms, upper));
            }
        }
    }
    loop {
        let mut changed = false;
        const INFER_WIDTH: u8 = 80;
        for (constant, terms, upper) in &rows {
            for &(cell, coefficient) in terms {
                if coefficient.unsigned_abs() != 1
                    || terms
                        .iter()
                        .any(|(other, _)| cell != *other && widths[*other as usize] > INFER_WIDTH)
                {
                    continue;
                }
                let (lo, hi) = terms.iter().filter(|(other, _)| cell != *other).fold(
                    (i128::from(*constant), i128::from(*constant)),
                    |(lo, hi), &(other, factor)| {
                        let bound = (1i128 << widths[other as usize]) - 1;
                        let delta = i128::from(factor) * bound;
                        (lo + delta.min(0), hi + delta.max(0))
                    },
                );
                let (lo, hi) = if coefficient == 1 {
                    (-hi, i128::from(*upper) - lo)
                } else {
                    (lo - i128::from(*upper), hi)
                };
                if lo >= 0 && hi < (1i128 << INFER_WIDTH) {
                    let inferred = (128 - hi.leading_zeros()) as u8;
                    if inferred < widths[cell as usize] {
                        widths[cell as usize] = inferred;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

pub fn bits(value: Fp) -> u8 {
    let repr = value.to_repr();
    repr.iter().rposition(|&byte| byte != 0).map_or(0, |i| {
        (8 * i + (8 - repr[i].leading_zeros() as usize)) as u8
    })
}

fn high_bits(value: u64) -> u8 {
    (64 - value.leading_zeros()) as u8
}

fn unsigned_64(value: Fp) -> Option<u64> {
    let bytes = value.to_repr();
    bytes[8..]
        .iter()
        .all(|&byte| byte == 0)
        .then(|| u64::from_le_bytes(bytes[..8].try_into().unwrap()))
}

fn small_signed(value: Fp) -> Option<i64> {
    let bound = u64::from(u32::MAX);
    unsigned_64(value)
        .filter(|c| *c <= bound)
        .map(|c| c as i64)
        .or_else(|| {
            unsigned_64(-value)
                .filter(|c| *c <= bound)
                .map(|c| -(c as i64))
        })
}

#[cfg(test)]
mod elimination_tests {
    use super::*;

    fn evaluate(expr: &Expr, values: &[Fp]) -> Fp {
        match expr {
            Expr::Atom(Atom::Const(value)) => *value,
            Expr::Atom(Atom::Cell(index)) => values[*index as usize],
            Expr::Neg(value) => -evaluate(value, values),
            Expr::Add(left, right) => evaluate(left, values) + evaluate(right, values),
            Expr::Mul(left, right) => evaluate(left, values) * evaluate(right, values),
            Expr::Scale(weight, value) => *weight * evaluate(value, values),
        }
    }

    #[test]
    fn reconstructs_private_advice_across_product_and_public_checks() {
        let cell = |index| Expr::Atom(Atom::Cell(index));
        let definition = Expr::add(cell(1), Expr::scale(cell(2), Fp::from(2)));
        let full_width = Fp::NUM_BITS as u8;
        let mut layout = Layout {
            // Cell 0 = cell 1 + 2 * cell 2. The public cell 4 is the
            // product of cells 0 and 3. The final equation ties the
            // bounded cell 3 to public cell 5.
            gates: vec![
                (0, Expr::add(cell(0), Expr::neg(definition))),
                (
                    1,
                    Expr::add(Expr::mul(cell(0), cell(3)), Expr::neg(cell(4))),
                ),
                (2, Expr::add(cell(3), Expr::neg(cell(5)))),
            ],
            lookups: Vec::new(),
            widths: vec![
                full_width, full_width, full_width, 8, full_width, full_width,
            ],
            rows: 1,
            active: 1,
            advice_len: 4,
        };
        layout.eliminate_linear_advice([1, 2].into_iter());
        assert_eq!(layout.gates.len(), 2);
        for (_, gate) in &layout.gates {
            gate.visit_cells(&mut |i| assert_ne!(i, 0));
        }
        for left in 0..4 {
            for right in 0..4 {
                let left = Fp::from(left);
                let right = Fp::from(right);
                let factor = Fp::from(7);
                let reconstructed = left + Fp::from(2) * right;
                let mut values = [
                    Fp::ZERO,
                    left,
                    right,
                    factor,
                    reconstructed * factor,
                    factor,
                ];
                assert!(layout
                    .gates
                    .iter()
                    .all(|(_, g)| evaluate(g, &values) == Fp::ZERO));
                values[4] += Fp::ONE;
                assert!(layout
                    .gates
                    .iter()
                    .any(|(_, g)| evaluate(g, &values) != Fp::ZERO));
            }
        }
    }
}
