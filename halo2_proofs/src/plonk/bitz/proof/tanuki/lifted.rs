//! Lift factored Pasta equations and compute one bounded quotient for their batch.

use std::collections::BTreeMap;

use ff::{Field, PrimeField};
use num_bigint::{BigInt, BigUint, Sign};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::bitz::{circuit::relation::Relation, transcript::Blake3Transcript};

use super::{
    field::Arithmetic,
    gates::{Form, Forms, Group, Tables, MAX_DEGREE},
    prime::Prime,
};

pub(super) struct Lifted {
    pub(super) modulus: BigInt,
    pub(super) groups: Vec<Group>,
    pub(super) quotient_bits: usize,
    forms: Vec<Form<usize>>,
    coefficients: Vec<BigInt>,
    products: Vec<Vec<(usize, usize)>>,
    linear: Vec<Form<usize>>,
    pub(super) slot_count: usize,
}

pub(super) struct Batch {
    constant: BigInt,
    words: Vec<BigInt>,
    weights: Vec<Vec<BigInt>>,
}

fn unsigned(value: Fp) -> BigInt {
    BigInt::from_bytes_le(Sign::Plus, value.to_repr().as_ref())
}

impl Lifted {
    pub(super) fn compile(relation: &Relation, native: &[bool]) -> Result<Self, &'static str> {
        let modulus = unsigned(-Fp::ONE) + 1u8;
        let half = &modulus >> 1;
        let mut ids = BTreeMap::new();
        let mut coefficients = Vec::new();
        let mut intern = |value: Fp| {
            *ids.entry(value.to_repr()).or_insert_with(|| {
                let id = coefficients.len();
                let raw = unsigned(value);
                coefficients.push(if raw > half { raw - &modulus } else { raw });
                id
            })
        };
        let zero = intern(Fp::ZERO);
        let mut form_ids = BTreeMap::new();
        let mut forms = Vec::new();
        let mut by_degree = BTreeMap::<usize, (Group, Vec<(usize, usize)>)>::new();
        for product in &relation.products {
            let degree = product.factors.len();
            if !(2..=MAX_DEGREE).contains(&degree) {
                return Err("unsupported Tanuki factored degree");
            }
            let mut refs = [0; MAX_DEGREE];
            for (dest, terms) in refs.iter_mut().zip(product.factors.forms()) {
                let terms: Vec<_> = terms
                    .iter()
                    .map(|&(slot, c)| (slot as usize, intern(c)))
                    .collect();
                *dest = *form_ids.entry(terms.clone()).or_insert_with(|| {
                    let id = forms.len() as u32;
                    forms.push(Form {
                        constant: zero,
                        terms,
                    });
                    id
                });
            }
            let (group, weights) = by_degree.entry(degree).or_insert_with(|| {
                (
                    Group {
                        degree,
                        products: Vec::new(),
                    },
                    Vec::new(),
                )
            });
            group.products.push(refs);
            weights.push((product.equation, intern(product.factors.coefficient)));
        }
        let (groups, products): (Vec<_>, Vec<_>) = by_degree.into_values().unzip();
        let linear: Vec<_> = relation
            .equations
            .iter()
            .zip(native)
            .map(|(eq, &native)| {
                if native {
                    Form {
                        constant: zero,
                        terms: Vec::new(),
                    }
                } else {
                    Form {
                        constant: intern(eq.constant),
                        terms: eq
                            .linear
                            .iter()
                            .map(|&(slot, c)| (slot as usize, intern(c)))
                            .collect(),
                    }
                }
            })
            .collect();
        let maxima: Vec<_> = relation
            .slots
            .iter()
            .map(|slot| (BigUint::from(1u8) << slot.width) - 1u8)
            .collect();
        let bound = |form: &Form<usize>| -> BigUint {
            coefficients[form.constant].magnitude()
                + &form
                    .terms
                    .iter()
                    .map(|&(slot, c)| &maxima[slot] * coefficients[c].magnitude())
                    .sum::<BigUint>()
        };
        let form_maxima: Vec<_> = forms.iter().map(bound).collect();
        let mut total: BigUint = linear.iter().map(bound).sum();
        total += BigUint::from(relation.public.len()) * modulus.magnitude();
        for (group, weights) in groups.iter().zip(&products) {
            for (forms, &(_, coefficient)) in group.products.iter().zip(weights) {
                let product: BigUint = forms[..group.degree]
                    .iter()
                    .map(|&form| &form_maxima[form as usize])
                    .product();
                total += product * coefficients[coefficient].magnitude();
            }
        }
        // The transcript supplies independent 128-bit integer weights.
        let quotient_bits = (((total << 128usize) / modulus.magnitude()).bits() as usize).max(1);
        Ok(Self {
            modulus,
            groups,
            quotient_bits,
            forms,
            coefficients,
            products,
            linear,
            slot_count: relation.slots.len(),
        })
    }

    pub(super) fn batch(
        &self,
        relation: &Relation,
        instance: &[&[Fp]],
        transcript: &mut Blake3Transcript,
    ) -> Batch {
        let weights: Vec<_> = self
            .linear
            .iter()
            .map(|_| {
                let mut bytes = [0; 16];
                transcript.fill_sampling_bytes(&mut bytes);
                BigInt::from(u128::from_le_bytes(bytes))
            })
            .collect();
        let mut constant = BigInt::default();
        let mut words = vec![BigInt::default(); self.slot_count];
        for (eq, w) in self.linear.iter().zip(&weights) {
            constant += w * &self.coefficients[eq.constant];
            for &(slot, coefficient) in &eq.terms {
                words[slot] += w * &self.coefficients[coefficient];
            }
        }
        for &(equation, cell) in &relation.public {
            constant -= &weights[equation] * unsigned(relation.public_cell(instance, cell));
        }
        let weights = self
            .products
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|&(equation, coefficient)| {
                        &weights[equation] * &self.coefficients[coefficient]
                    })
                    .collect()
            })
            .collect();
        Batch {
            constant,
            words,
            weights,
        }
    }

    pub(super) fn quotient(&self, batch: &Batch, words: &[BigInt]) -> Option<BigInt> {
        let mut residual = batch.constant.clone();
        for (weight, word) in batch.words.iter().zip(words) {
            residual += weight * word;
        }
        let values: Vec<_> = self
            .forms
            .iter()
            .map(|form| {
                form.terms
                    .iter()
                    .map(|&(slot, coeff)| &words[slot] * &self.coefficients[coeff])
                    .sum::<BigInt>()
            })
            .collect();
        for (group, weights) in self.groups.iter().zip(&batch.weights) {
            for (forms, weight) in group.products.iter().zip(weights) {
                let product: BigInt = forms[..group.degree]
                    .iter()
                    .map(|&form| &values[form as usize])
                    .product();
                residual += weight * product;
            }
        }
        let quotient = &residual / &self.modulus;
        (quotient.bits() as usize <= self.quotient_bits
            && quotient.clone() * &self.modulus == residual)
            .then_some(quotient)
    }

    pub(super) fn project<P: Arithmetic>(
        &self,
        q: P,
        project: impl Fn(&BigInt) -> P::Elem,
        batch: &Batch,
        announced: &BigInt,
    ) -> Tables<'static, P::Elem> {
        let coefficients: Vec<_> = self.coefficients.iter().map(&project).collect();
        Tables {
            forms: Forms::Affine(
                self.forms
                    .iter()
                    .map(|form| Form {
                        constant: P::ZERO,
                        terms: form
                            .terms
                            .iter()
                            .map(|&(slot, coeff)| (slot, coefficients[coeff]))
                            .collect(),
                    })
                    .collect(),
            ),
            linear: batch.words.iter().map(&project).collect(),
            weights: batch
                .weights
                .iter()
                .map(|group| group.iter().map(&project).collect())
                .collect(),
            constant: q.sub(
                project(&batch.constant),
                q.mul(project(&self.modulus), project(announced)),
            ),
        }
    }
}

pub(super) fn residue(q: Prime, value: &BigInt) -> u64 {
    let mut reduced = 0;
    for limb in value.iter_u64_digits().rev() {
        reduced = q.add(q.mul(reduced, q.radix()), q.word(limb));
    }
    if value.sign() == Sign::Minus {
        Arithmetic::neg(q, reduced)
    } else {
        reduced
    }
}
