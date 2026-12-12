//! Specialize Halo 2 gates on the full domain and lookups on the usable rows.
//! Resolve each copy cycle to a wire, including its fixed and instance endpoints.

use std::collections::{BTreeMap, BTreeSet};

use crate::plonk::{keygen::assembly::Assembled, Any, Expression};
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::bitz::InstanceShape;

pub type Cell = u32;
/// A fixture cell's advice column and row.
pub type CellAddress = (usize, usize);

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

/// Halo 2 verifies a query by its index. Specialization uses its column and
/// rotation, which can disagree with the index for an expression reused from
/// another constraint system. Check both representations once before folding.
fn validate_queries(data: &Assembled<Fp>) -> Result<(), &'static str> {
    let cs = &data.cs;
    let gates = cs.gates.iter().flat_map(|gate| gate.polynomials());
    let lookups = cs.lookups.iter().flat_map(|lookup| {
        lookup
            .input_expressions
            .iter()
            .chain(&lookup.table_expressions)
    });
    for expression in gates.chain(lookups) {
        let valid = expression.evaluate(
            &|_| true,
            &|_| false, // Selectors have already been compressed.
            &|q| {
                q.column_index < data.fixed.len()
                    && cs.fixed_queries.get(q.index).is_some_and(|(column, at)| {
                        column.index() == q.column_index && *at == q.rotation
                    })
            },
            &|q| {
                q.column_index < cs.num_advice_columns
                    && cs.advice_queries.get(q.index).is_some_and(|(column, at)| {
                        column.index() == q.column_index && *at == q.rotation
                    })
            },
            &|q| {
                q.column_index < cs.num_instance_columns
                    && cs
                        .instance_queries
                        .get(q.index)
                        .is_some_and(|(column, at)| {
                            column.index() == q.column_index && *at == q.rotation
                        })
            },
            &|valid| valid,
            &|a, b| a && b,
            &|a, b| a && b,
            &|valid, _| valid,
        );
        if !valid {
            return Err("inconsistent Halo 2 query metadata");
        }
    }
    Ok(())
}

impl Layout {
    pub(super) fn compile(
        data: &Assembled<Fp>,
        instance: Option<&InstanceShape>,
    ) -> Result<(Self, CopyAliases), &'static str> {
        let cs = &data.cs;
        let rows = data.rows;
        let active = data.usable_rows.end;
        let perm = &data.permutation.0;
        if rows == 0 || active > rows {
            return Err("invalid layout rows");
        }
        validate_queries(data)?;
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
            expr.evaluate(
                &Expr::constant,
                &|_| unreachable!("compressed selectors"),
                &|query| Expr::constant(data.fixed[query.column_index][at(query.rotation.0)]),
                &|query| Expr::Atom(aliases.get(query.column_index * rows + at(query.rotation.0))),
                &|query| {
                    Expr::Atom(public_cell(
                        query.column_index,
                        at(query.rotation.0),
                        &widths,
                    ))
                },
                &Expr::neg,
                &Expr::add,
                &Expr::mul,
                &Expr::scale,
            )
        };
        // Halo 2 randomizes unusable advice rows. Check the specialized
        // expression so disabled gates and lookup inputs have folded away.
        let queries_blinded_advice = |expr: &Expr| {
            let mut blinded = false;
            expr.visit_cells(&mut |cell| {
                let cell = cell as usize;
                blinded |= cell < advice_len && cell % rows >= active;
            });
            blinded
        };
        // A custom gate on a final row can still query a usable cell by rotation.
        for row in 0..rows {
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
                    None if queries_blinded_advice(&expression) => {
                        return Err("gate queries blinded advice");
                    }
                    None => gates.push((id, expression)),
                }
            }
        }
        let mut groups = BTreeMap::new();
        for lookup in &cs.lookups {
            let mut table = BTreeSet::new();
            for row in 0..active {
                let values = lookup
                    .table_expressions
                    .iter()
                    .map(|expr| specialize(expr, row).constant_value().map(|c| c.to_repr()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("private table")?;
                table.insert(values);
            }
            let tuples: Vec<_> = table.iter().cloned().collect();
            let inputs = groups
                .entry((tuples, lookup.key_positions.clone()))
                .or_insert_with(Vec::new);
            for row in 0..active {
                let values = lookup
                    .input_expressions
                    .iter()
                    .map(|expr| specialize(expr, row))
                    .collect::<Vec<_>>();
                let constants = values
                    .iter()
                    .map(|expr| expr.constant_value().map(|value| value.to_repr()))
                    .collect::<Option<Vec<_>>>();
                if let Some(constants) = constants {
                    if !table.contains(&constants) {
                        return Err("constant lookup fails");
                    }
                } else if values.iter().any(queries_blinded_advice) {
                    return Err("lookup queries blinded advice");
                } else {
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
        for lookup in &lookups {
            let widths_by_column = lookup.column_widths();
            for input in &lookup.inputs {
                for (expr, &width) in input.iter().zip(&widths_by_column) {
                    if let Some(Atom::Cell(cell)) = expr.atom() {
                        widths[cell as usize] = widths[cell as usize].min(width);
                    }
                }
            }
        }
        for (_, gate) in &gates {
            if let Some((cell, mask)) = gate.range() {
                let high = u16::BITS - mask.leading_zeros() - 1;
                widths[cell as usize] = widths[cell as usize].min(high_bits(u64::from(high)));
            }
        }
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
mod query_tests {
    use super::*;
    use crate::{
        plonk::{keygen::assembly::Assembly, ConstraintSystem},
        poly::Rotation,
    };

    fn compile(cs: ConstraintSystem<Fp>) -> Result<(), &'static str> {
        let data = Assembly::new(4, &cs).unwrap().finish(cs);
        Layout::compile(&data, None).map(drop)
    }

    #[test]
    fn cached_queries_must_match_the_final_registry() {
        let mut cs = ConstraintSystem::default();
        let a = cs.advice_column();
        let p = cs.instance_column();
        let fixed = [cs.fixed_column(), cs.fixed_column()];
        let table = cs.lookup_table_column();
        let off = cs.complex_selector();

        // Each cached expression refers to query 0 in the draft. In the
        // final system that index names a different column or rotation.
        let mut draft = cs.clone();
        draft.create_gate("draft", |m| {
            [
                m.query_fixed(fixed[1]),
                m.query_advice(a, Rotation::next()),
                m.query_instance(p, Rotation::next()),
            ]
        });
        cs.create_gate("final", |m| {
            let q = m.query_selector(off);
            [
                m.query_fixed(fixed[0]),
                m.query_fixed(fixed[1]),
                m.query_advice(a, Rotation::cur()),
                m.query_advice(a, Rotation::next()),
                m.query_instance(p, Rotation::cur()),
                m.query_instance(p, Rotation::next()),
            ]
            .map(|v| q.clone() * v)
        });
        assert!(compile(cs.clone()).is_ok());
        for cached in draft.gates[0].polynomials() {
            let mut gate = cs.clone();
            gate.create_gate("cached", |m| [m.query_selector(off) * cached.clone()]);
            let mut lookup = cs.clone();
            lookup.lookup(|_| vec![(cached.clone(), table)]);
            for source in [gate, lookup] {
                assert_eq!(compile(source), Err("inconsistent Halo 2 query metadata"));
            }
        }
    }

    #[test]
    fn lookup_table_column_must_exist_even_if_its_query_is_registered() {
        let mut cs = ConstraintSystem::default();
        let foreign = cs.clone().lookup_table_column();
        cs.lookup(|_| vec![(Expression::Constant(Fp::ZERO), foreign)]);
        assert_eq!(compile(cs), Err("inconsistent Halo 2 query metadata"));
    }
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
