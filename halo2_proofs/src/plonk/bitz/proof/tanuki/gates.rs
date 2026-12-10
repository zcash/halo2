//! Factor tables shared by the native word checks and the prime projections.

use super::{
    field::Arithmetic,
    masked::{Affine, Exchange, Layout},
};

pub(super) const MAX_DEGREE: usize = 8;

pub(super) struct Form<C> {
    pub(super) constant: C,
    pub(super) terms: Vec<(usize, C)>,
}

pub(super) struct Group {
    pub(super) degree: usize,
    pub(super) products: Vec<[u32; MAX_DEGREE]>,
}

pub(super) enum Forms<'a, E> {
    Affine(Vec<Form<E>>),
    Bits(&'a [usize]),
}

impl<E: Copy> Forms<'_, E> {
    fn len(&self) -> usize {
        match self {
            Self::Affine(forms) => forms.len(),
            Self::Bits(slots) => slots.len(),
        }
    }

    fn evaluate<P: Arithmetic<Elem = E>>(&self, q: P, values: &[E]) -> Vec<E> {
        match self {
            Self::Bits(slots) => slots.iter().map(|&slot| values[slot]).collect(),
            Self::Affine(forms) => forms
                .iter()
                .map(|form| {
                    form.terms
                        .iter()
                        .fold(form.constant, |sum, &(slot, coefficient)| {
                            q.add(sum, q.mul(coefficient, values[slot]))
                        })
                })
                .collect(),
        }
    }

    fn project<P: Arithmetic<Elem = E>>(
        self,
        q: P,
        mix: Vec<E>,
        linear: &mut [E],
        target: &mut Affine<E>,
    ) {
        match self {
            Self::Bits(slots) => {
                for (&slot, weight) in slots.iter().zip(mix) {
                    linear[slot] = q.add(linear[slot], weight);
                }
            }
            Self::Affine(forms) => {
                for (form, weight) in forms.into_iter().zip(mix) {
                    target.constant = q.sub(target.constant, q.mul(weight, form.constant));
                    for (slot, coefficient) in form.terms {
                        linear[slot] = q.add(linear[slot], q.mul(weight, coefficient));
                    }
                }
            }
        }
    }
}

pub(super) struct Tables<'a, E> {
    pub(super) forms: Forms<'a, E>,
    pub(super) weights: Vec<Vec<E>>,
    pub(super) linear: Vec<E>,
    pub(super) constant: E,
}

pub(super) fn arity(count: usize) -> usize {
    count.next_power_of_two().ilog2() as usize
}

pub(super) fn requirements(groups: &[Group]) -> Layout {
    let (rounds, degree) = group_shape(groups);
    Layout {
        messages: 1 + rounds * degree + groups.iter().map(|g| g.degree).sum::<usize>(),
        products: groups.iter().map(|g| g.degree - 1).sum(),
    }
}

fn group_shape(groups: &[Group]) -> (usize, usize) {
    let rounds = groups
        .iter()
        .map(|g| arity(g.products.len()))
        .max()
        .unwrap_or(0);
    let degree = groups.iter().map(|g| g.degree).max().unwrap_or(0);
    (rounds, degree)
}

pub(super) fn reduce<P: Arithmetic>(
    exchange: &mut Exchange<'_, '_, P>,
    groups: &[Group],
    mut batch: Tables<'_, P::Elem>,
    values: Option<&[P::Elem]>,
) -> Option<(Vec<P::Elem>, Affine<P::Elem>)> {
    let q = exchange.q;
    let neg = q.neg(q.one());
    let linear = exchange.private(values.map(|values| q.dot(&batch.linear, values)))?;
    let mut initial = Affine::public(q.neg(batch.constant));
    initial.add(q, &linear, neg);

    let (rounds, degree) = group_shape(groups);
    let mut tables = values.map(|values| {
        let evaluated = batch.forms.evaluate(q, values);
        groups
            .iter()
            .zip(&batch.weights)
            .map(|(group, weights)| {
                let count = group.products.len().next_power_of_two();
                (0..group.degree)
                    .map(|i| {
                        let mut table = vec![P::ZERO; count];
                        for ((slot, forms), &weight) in
                            table.iter_mut().zip(&group.products).zip(weights)
                        {
                            let value = evaluated[forms[i] as usize];
                            *slot = if i + 1 == group.degree {
                                q.mul(value, weight)
                            } else {
                                value
                            };
                        }
                        table
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    });
    let mut point = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let coefficients = tables.as_ref().map(|tables| {
            let mut sum = [P::ZERO; MAX_DEGREE];
            for factors in tables {
                add_coefficients(q, factors, &mut sum);
            }
            sum
        });
        let at = exchange.round(
            &mut initial,
            coefficients.as_ref().map(|c| &c[..degree]),
            degree,
        )?;
        point.push(at);
        if let Some(tables) = &mut tables {
            for column in tables.iter_mut().flatten() {
                fold(q, column, at);
            }
        }
    }

    let mut final_product = Affine::public(P::ZERO);
    let mut terminal = Vec::new();
    for (j, group) in groups.iter().enumerate() {
        let factors: Vec<_> = (0..group.degree)
            .map(|i| exchange.private(tables.as_ref().map(|values| values[j][i][0])))
            .collect::<Option<_>>()?;
        let mut product = factors[0].clone();
        for factor in &factors[1..] {
            product = exchange.mul(&product, factor)?;
        }
        final_product.add(q, &product, q.one());
        terminal.extend(factors);
    }
    final_product.add(q, &initial, neg);
    exchange.constrain(final_product);

    let combine = exchange.work_challenge()?;
    let mut power = combine;
    let basis = q.eq_table(&point);
    let mut target = linear;
    let mut terminal = terminal.into_iter();
    let mut form_weights = vec![P::ZERO; batch.forms.len()];
    for (group, weights) in groups.iter().zip(batch.weights) {
        for i in 0..group.degree {
            target.add(q, &terminal.next()?, power);
            for ((forms, weight), &basis) in group.products.iter().zip(&weights).zip(&basis) {
                let mut c = q.mul(power, basis);
                if i + 1 == group.degree {
                    c = q.mul(c, *weight);
                }
                let slot = &mut form_weights[forms[i] as usize];
                *slot = q.add(*slot, c);
            }
            power = q.mul(power, combine);
        }
    }
    batch
        .forms
        .project(q, form_weights, &mut batch.linear, &mut target);
    Some((batch.linear, target))
}

pub(super) fn fold<P: Arithmetic>(q: P, table: &mut Vec<P::Elem>, at: P::Elem) {
    if table.len() == 1 {
        table[0] = q.mul(table[0], q.sub(q.one(), at));
        return;
    }
    for i in 0..table.len() / 2 {
        let [left, right] = [table[2 * i], table[2 * i + 1]];
        table[i] = q.add(left, q.mul(at, q.sub(right, left)));
    }
    table.truncate(table.len() / 2);
}

fn add_coefficients<P: Arithmetic>(
    q: P,
    factors: &[Vec<P::Elem>],
    sum: &mut [P::Elem; MAX_DEGREE],
) {
    let len = factors[0].len();
    if let [a, b] = factors {
        for i in (0..len).step_by(2) {
            let da = q.sub(a.get(i + 1).copied().unwrap_or(P::ZERO), a[i]);
            let db = q.sub(b.get(i + 1).copied().unwrap_or(P::ZERO), b[i]);
            sum[0] = q.add(sum[0], q.mul(a[i], b[i]));
            sum[1] = q.add(sum[1], q.mul(da, db));
        }
        return;
    }
    for i in (0..len).step_by(2) {
        let mut polynomial = [P::ZERO; MAX_DEGREE + 1];
        polynomial[0] = q.one();
        for (j, factor) in factors.iter().enumerate() {
            let lo = factor[i];
            let delta = q.sub(factor.get(i + 1).copied().unwrap_or(P::ZERO), lo);
            for k in (1..=j + 1).rev() {
                polynomial[k] = q.add(q.mul(lo, polynomial[k]), q.mul(delta, polynomial[k - 1]));
            }
            polynomial[0] = q.mul(lo, polynomial[0]);
        }
        sum[0] = q.add(sum[0], polynomial[0]);
        for j in 2..=factors.len() {
            sum[j - 1] = q.add(sum[j - 1], polynomial[j]);
        }
    }
}
