//! Akita constraints for whole-word hashing and indexed fixed-table lookups.

use ff::{Field, PrimeField};
use num_bigint::{BigInt, Sign};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::bitz::{
    akita::field::{Fq2, MODULUS},
    circuit::relation::{
        IndexedLookup, Packed, Relation as PastaRelation, Slot as PastaSlot, Value, WordShape,
    },
    tanuki::relation::Relation,
};

use super::{
    field::{Akita, Arithmetic},
    gates::{self, Form, Forms, Group, Tables, MAX_DEGREE},
    masked::{Affine, Exchange, Layout},
};

pub(super) struct Native {
    pub(super) slots: Vec<WordShape>,
    groups: Vec<Group>,
    linear: Vec<Form<Fq2>>,
    products: Vec<(usize, usize)>,
    // Each slot used by a product comes from an assigned hash bit.
    forms: Vec<usize>,
    product_coefficients: Vec<Fq2>,
    lookup: Vec<Lookup>,
}

impl Native {
    pub(super) fn compile(hash: Relation, pasta: &PastaRelation) -> (Self, Vec<bool>) {
        let slots = &pasta.slots;
        let mut words = hash.slots;
        let mut linear = Vec::new();
        let mut products = Vec::new();
        let mut forms = Vec::new();
        let mut product_coefficients = Vec::new();
        let mut group = Group {
            degree: 2,
            products: Vec::new(),
        };
        let mut slot_forms = vec![None; words.len()];
        let mut product_index = std::collections::HashMap::new();
        for (eq, equation) in hash.equations.into_iter().enumerate() {
            linear.push(Form {
                constant: equation.linear.constant.into(),
                terms: equation
                    .linear
                    .terms
                    .into_iter()
                    .map(|(slot, c)| (slot.0, c.into()))
                    .collect(),
            });
            for pair in equation.products {
                let mut term = [0; MAX_DEGREE];
                let mut coefficient = Fq2::ONE;
                for (i, form) in pair.into_iter().enumerate() {
                    let constant = Fq2::from(form.constant);
                    let terms = form.terms;
                    if let [(slot, c)] = terms.as_slice() {
                        assert_eq!(constant, Fq2::ZERO);
                        coefficient = coefficient * Fq2::from(*c);
                        term[i] = *slot_forms[slot.0].get_or_insert_with(|| {
                            let id = forms.len() as u32;
                            forms.push(slot.0);
                            id
                        });
                    } else {
                        assert!(terms.is_empty());
                        coefficient = coefficient * constant;
                        // If one operand is constant, the whole product is affine.
                        term[i] = u32::MAX;
                    }
                }
                if term[..2].contains(&u32::MAX) {
                    if let Some(id) = term[..2].iter().copied().find(|&id| id != u32::MAX) {
                        linear[eq].terms.push((forms[id as usize], coefficient));
                    } else {
                        linear[eq].constant = linear[eq].constant + coefficient;
                    }
                } else {
                    term[..2].sort_unstable();
                    let key = (term[0], term[1]);
                    let product = *product_index.entry(key).or_insert_with(|| {
                        let index = group.products.len();
                        group.products.push(term);
                        index
                    });
                    products.push((eq, product));
                    product_coefficients.push(coefficient);
                }
            }
        }
        let groups = (!group.products.is_empty())
            .then_some(group)
            .into_iter()
            .collect();
        let mut views = std::collections::BTreeMap::new();
        let mut word_views = |slot: usize| {
            *views.entry(slot).or_insert_with(|| {
                std::array::from_fn(|i| {
                    (32 * i < slots[slot].width).then(|| {
                        let shape = WordShape {
                            bit: slots[slot].bit + 32 * i,
                            width: (slots[slot].width - 32 * i).min(32) as u8,
                        };
                        let index = words.len();
                        words.push(shape);
                        index
                    })
                })
            })
        };
        let lookup = pasta
            .lookups
            .iter()
            .map(|lookup| Lookup::compile(lookup, slots, &mut word_views))
            .collect();

        let mut excluded = vec![false; pasta.equations.len()];
        for eq in pasta
            .products
            .iter()
            .map(|p| p.equation)
            .chain(pasta.public.iter().map(|p| p.0))
        {
            excluded[eq] = true;
        }
        let modulus = BigInt::from_bytes_le(Sign::Plus, (-Fp::ONE).to_repr().as_ref()) + 1u8;
        let half = &modulus >> 1;
        let centered = |coefficient: Fp| -> Option<i128> {
            let value = BigInt::from_bytes_le(Sign::Plus, coefficient.to_repr().as_ref());
            (if value > half {
                value - &modulus
            } else {
                value
            })
            .try_into()
            .ok()
        };
        let encode = |value: i128| {
            let x = Fq2::from_coordinates([value.unsigned_abs(), 0]);
            if value < 0 {
                Fq2::ZERO - x
            } else {
                x
            }
        };
        let mut exact = vec![false; pasta.equations.len()];
        for (i, equation) in pasta.equations.iter().enumerate() {
            if excluded[i] {
                continue;
            }
            let small = || {
                let constant = centered(equation.constant)?;
                let mut bound = constant.unsigned_abs();
                let mut values = Vec::with_capacity(equation.linear.len());
                for &(slot, c) in &equation.linear {
                    let slot = slot as usize;
                    let width = slots[slot].width;
                    if width >= 64 {
                        return None;
                    }
                    let c = centered(c)?;
                    bound = bound.checked_add(c.unsigned_abs().checked_mul((1 << width) - 1)?)?;
                    if bound >= MODULUS.into() {
                        return None;
                    }
                    values.push((slot, c));
                }
                (bound < MODULUS.into()).then_some((constant, values))
            };
            if let Some((constant, values)) = small() {
                exact[i] = true;
                let terms = values
                    .into_iter()
                    .flat_map(|(slot, c)| {
                        let coefficient = encode(c);
                        word_views(slot)
                            .into_iter()
                            .enumerate()
                            .filter_map(move |(i, word)| {
                                word.map(|at| (at, coefficient.scale(1 << (32 * i))))
                            })
                    })
                    .collect();
                linear.push(Form {
                    constant: encode(constant),
                    terms,
                });
            }
        }
        (
            Self {
                slots: words,
                groups,
                linear,
                products,
                forms,
                product_coefficients,
                lookup,
            },
            exact,
        )
    }

    pub(super) fn product_count(&self) -> usize {
        self.groups.iter().map(|group| group.products.len()).sum()
    }

    pub(super) fn requirements(&self) -> Layout {
        let mut layout = gates::requirements(&self.groups);
        for lookup in &self.lookup {
            let log = gates::arity(lookup.inputs.len());
            layout.messages += 3 + log * (log + 1) + 2 * log.saturating_sub(1);
            layout.products += 2 + log + log.saturating_sub(1);
        }
        layout
    }

    pub(super) fn reduce(
        &self,
        witness: Option<&Packed>,
        mut exchange: Exchange<'_, '_, Akita>,
    ) -> Option<(Vec<Fq2>, Affine<Fq2>)> {
        let point: Vec<_> = (0..gates::arity(self.linear.len()))
            .map(|_| exchange.challenge())
            .collect();
        let mix = Akita.eq_table(&point);
        let mut linear = vec![Fq2::ZERO; self.slots.len()];
        let mut constant = Fq2::ZERO;
        for (form, &weight) in self.linear.iter().zip(&mix) {
            constant = constant + form.constant * weight;
            for &(slot, c) in &form.terms {
                linear[slot] = linear[slot] + c * weight;
            }
        }
        let forms = Forms::Bits(&self.forms);
        let weights = self
            .groups
            .iter()
            .map(|group| {
                let mut weights = vec![Fq2::ZERO; group.products.len()];
                for (&(eq, product), &coefficient) in
                    self.products.iter().zip(&self.product_coefficients)
                {
                    weights[product] = weights[product] + mix[eq] * coefficient;
                }
                weights
            })
            .collect();
        let values = witness.map(|w| {
            self.slots
                .iter()
                .map(|&slot| w.read(slot))
                .collect::<Vec<_>>()
        });
        let field_values = values
            .as_ref()
            .map(|values| values.iter().map(|&v| Akita.integer(v)).collect::<Vec<_>>());
        let (mut words, mut target) = gates::reduce(
            &mut exchange,
            &self.groups,
            Tables {
                forms,
                weights,
                linear,
                constant,
            },
            field_values.as_deref(),
        )?;
        for lookup in &self.lookup {
            lookup.reduce(values.as_deref(), &mut exchange, &mut words, &mut target)?;
        }
        Some((words, exchange.finish(target)?))
    }
}

type WordViews = [Option<usize>; 8];
type Tuple = [[Item; 8]; 4];

#[derive(Clone, Copy)]
enum Item {
    Constant(u64),
    Word(usize),
}

struct Lookup {
    table: Vec<[[u64; 8]; 4]>,
    inputs: Vec<Tuple>,
    counts: Vec<usize>,
    columns: usize,
}

fn repr(value: impl PrimeField<Repr = [u8; 32]>) -> [u64; 8] {
    let repr = value.to_repr();
    let (words, []) = repr.as_chunks::<4>() else {
        unreachable!()
    };
    std::array::from_fn(|i| u64::from(u32::from_le_bytes(words[i])))
}

impl Lookup {
    fn compile(
        lookup: &IndexedLookup,
        slots: &[PastaSlot],
        view: &mut impl FnMut(usize) -> WordViews,
    ) -> Self {
        Self {
            table: lookup.table.iter().map(|row| row.map(repr)).collect(),
            inputs: lookup
                .inputs
                .iter()
                .map(|row| {
                    row.map(|value| match value {
                        Value::Constant(x) => repr(x).map(Item::Constant),
                        Value::Var(slot) => view(slot as usize)
                            .map(|word| word.map_or(Item::Constant(0), Item::Word)),
                    })
                })
                .collect(),
            counts: lookup
                .counts
                .iter()
                .map(|&slot| {
                    assert!(slots[slot as usize].width <= u32::BITS as usize);
                    view(slot as usize)[0].unwrap()
                })
                .collect(),
            columns: lookup.kind.columns(),
        }
    }

    fn reduce(
        &self,
        values: Option<&[u64]>,
        exchange: &mut Exchange<'_, '_, Akita>,
        words: &mut [Fq2],
        target: &mut Affine<Fq2>,
    ) -> Option<()> {
        let beta = exchange.challenge();
        let mut power = Fq2::ONE;
        let compression: Vec<_> = (0..8 * self.columns)
            .map(|_| {
                let coefficient = power;
                power = power * beta;
                coefficient
            })
            .collect();
        let shift = exchange.challenge();
        let log = gates::arity(self.inputs.len());
        let layers = values.map(|values| {
            let mut leaves: Vec<_> = self
                .inputs
                .iter()
                .map(|row| {
                    let compressed = row.iter().flatten().zip(&compression).fold(
                        Fq2::ZERO,
                        |acc, (&item, &weight)| {
                            let word = match item {
                                Item::Constant(word) => word,
                                Item::Word(slot) => values[slot],
                            };
                            acc + weight.scale(word.into())
                        },
                    );
                    Fraction {
                        numerator: Fq2::ONE,
                        denominator: shift - compressed,
                    }
                })
                .collect();
            leaves.resize(
                1 << log,
                Fraction {
                    numerator: Fq2::ZERO,
                    denominator: Fq2::ONE,
                },
            );
            let mut layers = vec![leaves];
            while layers.last().unwrap().len() > 1 {
                let parents = layers
                    .last()
                    .unwrap()
                    .chunks_exact(2)
                    .map(|pair| pair[0].add(pair[1]))
                    .collect();
                layers.push(parents);
            }
            layers
        });
        let root = layers.as_ref().map(|all| all[log][0]);
        let inverse = root.map(|root| root.denominator.invert().unwrap_or(Fq2::ZERO));
        let mut denominator = exchange.private(root.map(|root| root.denominator))?;
        let inverse_pad = exchange.private(inverse)?;
        let sum = exchange.private(root.zip(inverse).map(|(root, inv)| root.numerator * inv))?;
        let minus_one = Fq2::ZERO - Fq2::ONE;
        let mut nonzero = exchange.mul(&denominator, &inverse_pad)?;
        nonzero.add(Akita, &Affine::public(Fq2::ONE), minus_one);
        exchange.constrain(nonzero);
        let mut numerator = exchange.mul(&sum, &denominator)?;
        let mut point: Vec<Fq2> = Vec::with_capacity(log);
        for depth in 0..log {
            let eta = exchange.challenge();
            let mut claim = numerator;
            claim.add(Akita, &denominator, eta);
            let mut pairs = layers.as_ref().map(|layers| {
                layers[log - depth - 1]
                    .chunks_exact(2)
                    .map(|pair| [pair[0], pair[1]])
                    .collect::<Vec<_>>()
            });
            let mut next = Vec::with_capacity(depth + 1);
            for (i, &old) in point.iter().enumerate() {
                let inverse = old.invert()?;
                let coefficients = pairs.as_ref().map(|p| round(p, &point[i + 1..], eta));
                let lo = exchange.private(coefficients.map(|c| c[0]))?;
                let quadratic = exchange.private(coefficients.map(|c| c[1]))?;
                let at = exchange.challenge();
                let prior_weight = at * inverse;
                let mut folded = Affine::public(Fq2::ZERO);
                folded.add(Akita, &claim, prior_weight);
                folded.add(Akita, &lo, Fq2::ONE - prior_weight);
                folded.add(Akita, &quadratic, at * (at - Fq2::ONE));
                claim = folded;
                next.push(at);
                if let Some(pairs) = &mut pairs {
                    fold(pairs, at);
                }
            }
            let d0 = exchange.private(pairs.as_ref().map(|p| p[0][0].denominator))?;
            let d1 = exchange.private(pairs.as_ref().map(|p| p[0][1].denominator))?;
            let (n0, n1, mut product) = if depth + 1 == log {
                let mut numerators = [Fq2::ZERO; 2];
                for (i, w) in Akita.eq_table(&next).into_iter().enumerate() {
                    for (bit, acc) in numerators.iter_mut().enumerate() {
                        if 2 * i + bit < self.inputs.len() {
                            *acc = *acc + w;
                        }
                    }
                }
                let [n0, n1] = numerators;
                let d = exchange.mul(&d0, &d1)?;
                let mut product = Affine::public(Fq2::ZERO);
                product.add(Akita, &d, eta);
                product.add(Akita, &d1, n0);
                product.add(Akita, &d0, n1);
                (Affine::public(n0), Affine::public(n1), product)
            } else {
                let n0 = exchange.private(pairs.as_ref().map(|p| p[0][0].numerator))?;
                let n1 = exchange.private(pairs.as_ref().map(|p| p[0][1].numerator))?;
                let mut left = n0.clone();
                left.add(Akita, &d0, eta);
                let mut product = exchange.mul(&left, &d1)?;
                product.add(Akita, &exchange.mul(&n1, &d0)?, Fq2::ONE);
                (n0, n1, product)
            };
            product.add(Akita, &claim, minus_one);
            exchange.constrain(product);
            let at = exchange.challenge();
            numerator = Affine::public(Fq2::ZERO);
            numerator.add(Akita, &n0, Fq2::ONE - at);
            numerator.add(Akita, &n1, at);
            denominator = Affine::public(Fq2::ZERO);
            denominator.add(Akita, &d0, Fq2::ONE - at);
            denominator.add(Akita, &d1, at);
            point.clear();
            point.push(at);
            point.extend(next);
        }
        if log == 0 {
            numerator.add(Akita, &Affine::public(Fq2::ONE), minus_one);
            exchange.constrain(numerator);
        }
        let eta = exchange.work_challenge()?;
        let counts_weight = eta;
        let query_weight = eta * eta;
        let public: Vec<_> = self
            .table
            .iter()
            .map(|row| {
                row.iter()
                    .flatten()
                    .zip(&compression)
                    .fold(shift, |acc, (&word, &weight)| {
                        acc - weight.scale(word.into())
                    })
            })
            .collect();
        for (&slot, denominator) in self.counts.iter().zip(invert_all(&public)?) {
            words[slot] = words[slot] + counts_weight * denominator;
        }
        target.add(Akita, &sum, counts_weight);
        let mut constant = Fq2::ONE;
        for (row, weight) in self.inputs.iter().zip(Akita.eq_table(&point)) {
            constant = constant + weight * (shift - Fq2::ONE);
            for (&item, &coefficient) in row.iter().flatten().zip(&compression) {
                let weight = weight * coefficient;
                match item {
                    Item::Constant(w) => constant = constant - weight.scale(w.into()),
                    Item::Word(slot) => words[slot] = words[slot] + query_weight * weight,
                }
            }
        }
        target.add(Akita, &Affine::public(constant), query_weight);
        target.add(Akita, &denominator, Fq2::ZERO - query_weight);
        Some(())
    }
}

fn invert_all(denominators: &[Fq2]) -> Option<Vec<Fq2>> {
    let mut product = Fq2::ONE;
    let mut inverses: Vec<_> = denominators
        .iter()
        .map(|&d| {
            let before = product;
            product = product * d;
            before
        })
        .collect();
    let mut inverse = product.invert()?;
    for (value, &denominator) in inverses.iter_mut().zip(denominators).rev() {
        *value = *value * inverse;
        inverse = inverse * denominator;
    }
    Some(inverses)
}

#[derive(Clone, Copy)]
struct Fraction {
    numerator: Fq2,
    denominator: Fq2,
}

impl Fraction {
    fn add(self, other: Self) -> Self {
        Self {
            numerator: self.numerator * other.denominator + other.numerator * self.denominator,
            denominator: self.denominator * other.denominator,
        }
    }
    fn subtract(self, other: Self) -> Self {
        Self {
            numerator: self.numerator - other.numerator,
            denominator: self.denominator - other.denominator,
        }
    }
    fn fold(self, other: Self, at: Fq2) -> Self {
        Self {
            numerator: self.numerator + at * (other.numerator - self.numerator),
            denominator: self.denominator + at * (other.denominator - self.denominator),
        }
    }
    fn combine(self, eta: Fq2) -> Fq2 {
        self.numerator + eta * self.denominator
    }
}

fn round(pairs: &[[Fraction; 2]], tail: &[Fq2], eta: Fq2) -> [Fq2; 2] {
    let mut sums = [Fq2::ZERO; 2];
    for (pair, weight) in pairs.chunks_exact(2).zip(Akita.eq_table(tail)) {
        let [lo, hi] = [pair[0], pair[1]];
        sums[0] = sums[0] + weight * lo[0].add(lo[1]).combine(eta);
        sums[1] = sums[1]
            + weight
                * hi[0]
                    .subtract(lo[0])
                    .add(hi[1].subtract(lo[1]))
                    .combine(eta);
    }
    sums
}

fn fold(pairs: &mut Vec<[Fraction; 2]>, at: Fq2) {
    let len = pairs.len() / 2;
    for i in 0..len {
        let [a, b] = pairs[2 * i];
        let [c, d] = pairs[2 * i + 1];
        pairs[i] = [a.fold(c, at), b.fold(d, at)];
    }
    pairs.truncate(len);
}
