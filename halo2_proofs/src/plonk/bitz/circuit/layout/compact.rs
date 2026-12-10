//! Remove private, full-width advice defined by small polynomial equations.

use super::{Atom, Cell, Expr, Layout};
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;
use std::collections::{BTreeMap, BTreeSet};

/// Limit repeated factoring when an eliminated cell appears in other gates.
const MAX_ADDED_PRODUCTS: usize = 16;
/// Bound the size of retained symbolic expressions during substitution.
const MAX_GATE_NODES: usize = 768;
/// Allow short cubic definitions, such as a running product of two factors.
const MAX_DEFINITION_DEGREE: usize = 3;

impl Layout {
    pub(in crate::plonk::bitz::circuit) fn eliminate_polynomial_advice(
        &mut self,
        bindings: impl Iterator<Item = Cell>,
        max_degree: usize,
    ) {
        let mut protected: BTreeSet<_> = bindings.collect();
        for expression in self
            .lookups
            .iter()
            .flat_map(|lookup| lookup.inputs.iter().flatten())
        {
            expression.visit_cells(&mut |cell| {
                protected.insert(cell);
            });
        }

        let mut gates: Vec<_> = std::mem::take(&mut self.gates)
            .into_iter()
            .map(|(index, gate)| Some((index, gate)))
            .collect();
        let mut uses: BTreeMap<Cell, BTreeSet<usize>> = BTreeMap::new();
        for (i, gate) in gates.iter().enumerate() {
            update_uses(&gate.as_ref().unwrap().1, i, &mut uses, BTreeSet::insert);
        }
        let mut eliminated = 0;
        loop {
            let before = eliminated;
            for i in 0..gates.len() {
                let Some((_, expression)) = gates[i].as_ref() else {
                    continue;
                };
                let stats = Metrics::of(expression, None);
                if stats.degree > MAX_DEFINITION_DEGREE || stats.nodes > MAX_GATE_NODES / 4 {
                    continue;
                }
                let mut sum = Sum::default();
                sum.split(expression, Fp::ONE);
                if sum.linear.is_empty() {
                    continue;
                }

                let candidate = sum
                    .linear
                    .iter()
                    .filter_map(|(&cell, &coefficient)| {
                        if coefficient == Fp::ZERO
                            || cell as usize >= self.advice_len
                            || self.widths[cell as usize] != Fp::NUM_BITS as u8
                            || protected.contains(&cell)
                            || sum.nonlinear_cells.contains(&cell)
                        {
                            return None;
                        }
                        let occurrences = &uses[&cell];
                        let value = sum.solve(cell, coefficient);
                        let shape = Metrics::of(&value, None);
                        let mut cost = 0usize;
                        for &user in occurrences {
                            if user == i {
                                continue;
                            }
                            let expr = &gates[user].as_ref().unwrap().1;
                            let original = Metrics::of(expr, None);
                            let replacement = Metrics::of(expr, Some((cell, shape)));
                            if replacement.degree > max_degree || replacement.nodes > MAX_GATE_NODES
                            {
                                return None;
                            }
                            cost = cost.saturating_add(
                                replacement.products.saturating_sub(original.products),
                            );
                            if cost > MAX_ADDED_PRODUCTS {
                                return None;
                            }
                        }
                        Some(((cost, occurrences.len(), shape.nodes, cell), value))
                    })
                    .min_by_key(|(score, _)| *score);

                if let Some(((_, _, _, cell), value)) = candidate {
                    let affected = uses.remove(&cell).unwrap();
                    for user in affected {
                        let (index, expression) = gates[user].take().unwrap();
                        update_uses(&expression, user, &mut uses, |set, index| {
                            set.remove(&index)
                        });
                        if user != i {
                            let rewritten = substitute(expression, cell, &value);
                            update_uses(&rewritten, user, &mut uses, BTreeSet::insert);
                            gates[user] = Some((index, rewritten));
                        }
                    }
                    eliminated += 1;
                }
            }
            if eliminated == before {
                break;
            }
        }
        self.gates = gates.into_iter().flatten().collect();
        println!("compact advice eliminated={eliminated}");
    }
}

fn update_uses<T>(
    expression: &Expr,
    i: usize,
    uses: &mut BTreeMap<Cell, BTreeSet<usize>>,
    update: impl Fn(&mut BTreeSet<usize>, usize) -> T,
) {
    expression.visit_cells(&mut |cell| {
        update(uses.entry(cell).or_default(), i);
    });
}

#[derive(Default)]
struct Sum<'a> {
    constant: Fp,
    linear: BTreeMap<Cell, Fp>,
    nonlinear: Vec<(Fp, &'a Expr)>,
    nonlinear_cells: BTreeSet<Cell>,
}

impl<'a> Sum<'a> {
    fn split(&mut self, expression: &'a Expr, coefficient: Fp) {
        match expression {
            Expr::Atom(Atom::Const(value)) => self.constant += coefficient * value,
            Expr::Atom(Atom::Cell(cell)) => *self.linear.entry(*cell).or_default() += coefficient,
            Expr::Neg(inner) => self.split(inner, -coefficient),
            Expr::Scale(factor, inner) => self.split(inner, coefficient * factor),
            Expr::Add(a, b) => {
                self.split(a, coefficient);
                self.split(b, coefficient);
            }
            Expr::Mul(..) => {
                self.nonlinear.push((coefficient, expression));
                expression.visit_cells(&mut |cell| {
                    self.nonlinear_cells.insert(cell);
                });
            }
        }
    }

    fn solve(&self, cell: Cell, coefficient: Fp) -> Expr {
        let inverse = (-coefficient).invert().unwrap();
        let mut result = Expr::constant(self.constant * inverse);
        for (&other, &weight) in &self.linear {
            if other != cell {
                result = Expr::add(
                    result,
                    Expr::scale(Expr::Atom(Atom::Cell(other)), weight * inverse),
                );
            }
        }
        for &(weight, term) in &self.nonlinear {
            result = Expr::add(result, Expr::scale(term.clone(), weight * inverse));
        }
        result
    }
}

fn substitute(expression: Expr, cell: Cell, value: &Expr) -> Expr {
    match expression {
        Expr::Atom(Atom::Cell(found)) if found == cell => value.clone(),
        Expr::Atom(_) => expression,
        Expr::Neg(inner) => Expr::neg(substitute(*inner, cell, value)),
        Expr::Scale(weight, inner) => Expr::scale(substitute(*inner, cell, value), weight),
        Expr::Add(a, b) => Expr::add(substitute(*a, cell, value), substitute(*b, cell, value)),
        Expr::Mul(a, b) => Expr::mul(substitute(*a, cell, value), substitute(*b, cell, value)),
    }
}

/// Conservative degree and factored product count. As in the relation
/// compiler, a linear combination contributes one factor to a product.
#[derive(Clone, Copy)]
struct Metrics {
    nodes: usize,
    degree: usize,
    products: usize,
    linear: bool,
    constant: bool,
}

impl Metrics {
    fn of(expr: &Expr, substituted: Option<(Cell, Self)>) -> Self {
        match expr {
            Expr::Atom(Atom::Const(value)) => Self {
                nodes: 1,
                degree: 0,
                products: 0,
                linear: false,
                constant: *value != Fp::ZERO,
            },
            Expr::Atom(Atom::Cell(cell)) => {
                if let Some((substitute, statistics)) = substituted {
                    if *cell == substitute {
                        return statistics;
                    }
                }
                Self {
                    nodes: 1,
                    degree: 1,
                    products: 0,
                    linear: true,
                    constant: false,
                }
            }
            Expr::Neg(inner) | Expr::Scale(_, inner) => {
                let mut child = Self::of(inner, substituted);
                child.nodes += 1;
                child
            }
            Expr::Add(a, b) => {
                let a = Self::of(a, substituted);
                let b = Self::of(b, substituted);
                Self {
                    nodes: 1 + a.nodes + b.nodes,
                    degree: a.degree.max(b.degree),
                    products: a.products.saturating_add(b.products),
                    linear: a.linear || b.linear,
                    constant: a.constant || b.constant,
                }
            }
            Expr::Mul(a, b) => {
                let a = Self::of(a, substituted);
                let b = Self::of(b, substituted);
                Self {
                    nodes: 1 + a.nodes + b.nodes,
                    degree: a.degree + b.degree,
                    products: a
                        .products
                        .saturating_mul(b.products)
                        .saturating_add(
                            a.products
                                .saturating_mul(usize::from(b.constant) + usize::from(b.linear)),
                        )
                        .saturating_add(
                            b.products
                                .saturating_mul(usize::from(a.constant) + usize::from(a.linear)),
                        )
                        .saturating_add(usize::from(a.linear && b.linear)),
                    linear: (a.linear && b.constant) || (b.linear && a.constant),
                    constant: a.constant && b.constant,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluate(expression: &Expr, witness: &[Fp]) -> Fp {
        match expression {
            Expr::Atom(Atom::Const(value)) => *value,
            Expr::Atom(Atom::Cell(cell)) => witness[*cell as usize],
            Expr::Neg(inner) => -evaluate(inner, witness),
            Expr::Scale(scale, inner) => *scale * evaluate(inner, witness),
            Expr::Add(a, b) => evaluate(a, witness) + evaluate(b, witness),
            Expr::Mul(a, b) => evaluate(a, witness) * evaluate(b, witness),
        }
    }

    #[test]
    fn substitutes_only_unrestricted_private_values_within_degree_budget() {
        let cell = |index| Expr::Atom(Atom::Cell(index));
        let definition = Expr::add(
            cell(2),
            Expr::neg(Expr::add(
                Expr::mul(cell(0), cell(1)),
                Expr::constant(Fp::from(5)),
            )),
        );
        let output_relation = Expr::add(cell(3), Expr::neg(Expr::mul(cell(2), cell(2))));
        let layout = |width| Layout {
            gates: vec![(0, definition.clone()), (1, output_relation.clone())],
            lookups: Vec::new(),
            widths: vec![
                Fp::NUM_BITS as u8,
                Fp::NUM_BITS as u8,
                width,
                Fp::NUM_BITS as u8,
            ],
            rows: 1,
            active: 1,
            advice_len: 3,
        };
        let mut restricted = layout(1);
        restricted.eliminate_polynomial_advice([0, 1].into_iter(), 4);
        assert_eq!(restricted.gates.len(), 2);

        let mut low_degree = layout(Fp::NUM_BITS as u8);
        low_degree.eliminate_polynomial_advice([0, 1].into_iter(), 3);
        assert_eq!(low_degree.gates.len(), 2);

        let mut compact = layout(Fp::NUM_BITS as u8);
        compact.eliminate_polynomial_advice([0, 1].into_iter(), 4);
        assert_eq!(compact.gates.len(), 1);
        let retained = &compact.gates[0].1;
        retained.visit_cells(&mut |cell| assert_ne!(cell, 2));
        let mut witness = [2u64, 3, 0, 121].map(Fp::from);
        assert_eq!(evaluate(retained, &witness), Fp::ZERO);
        witness[3] += Fp::ONE;
        assert_ne!(evaluate(retained, &witness), Fp::ZERO);
    }
}
