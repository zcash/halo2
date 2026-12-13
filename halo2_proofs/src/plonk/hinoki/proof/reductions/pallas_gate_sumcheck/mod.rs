//! A single Pallas sumcheck for batches of products of affine forms.
//! Grouping terms by degree avoids evaluating padded factors for the
//! quadratic terms.

mod lookup_selection;

use std::ops::Range;

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::super::{proof_encoding::take, Batch};

use super::{
    masked_pallas::{Affine, Exchange},
    sumcheck::{
        absorb, arity, check_work, dot_round, eq_table, fold, grind, sample, SumcheckField,
    },
};
use crate::plonk::hinoki::{
    circuit::relation::{linear_value, BitProduct, Relation, SELECTION_LOG},
    transcript::Blake3Transcript,
};

struct Group {
    terms: Range<usize>,
    degree: usize,
    bit_groups: usize,
}

pub(in crate::plonk::hinoki::proof) struct Layout {
    groups: Vec<Group>,
    pub(in crate::plonk::hinoki::proof) degree: usize,
    pub(in crate::plonk::hinoki::proof) rounds: usize,
    pub(in crate::plonk::hinoki::proof) terminals: usize,
    selections: usize,
}

pub(in crate::plonk::hinoki::proof) struct Proof {
    rounds: Vec<(Vec<Fp>, u64)>,
    values: Vec<Fp>,
}

fn bit_product_groups(products: &[BitProduct]) -> impl Iterator<Item = &[BitProduct]> {
    products.chunk_by(|a, b| a.right == b.right)
}

fn weighted_bit_sum<F: Field>(products: &[BitProduct], weights: &[F], values: &[F]) -> F {
    products
        .iter()
        .map(|product| {
            F::conditional_select(
                &F::ZERO,
                &weights[product.equation],
                !values[product.left as usize].is_zero(),
            )
        })
        .sum()
}

struct ProverTables {
    gates: Vec<Vec<Vec<Fp>>>,
    selections: Vec<lookup_selection::Prover>,
}

impl ProverTables {
    fn coefficients(&self, degree: usize) -> Vec<Fp> {
        let mut coefficients = vec![Fp::ZERO; degree];
        for group in &self.gates {
            add_coefficients(group, &mut coefficients);
        }
        for selection in &self.selections {
            selection.add_coefficients(&mut coefficients);
        }
        coefficients
    }

    fn fold(&mut self, at: Fp) {
        for table in self.gates.iter_mut().flatten() {
            *table = fold(std::mem::take(table), at);
        }
        for selection in &mut self.selections {
            selection.fold(at);
        }
    }

    fn values(&self) -> Vec<Fp> {
        self.gates
            .iter()
            .flatten()
            .map(|table| table[0])
            .chain(
                self.selections
                    .iter()
                    .flat_map(lookup_selection::Prover::values),
            )
            .collect()
    }
}

impl Layout {
    pub(in crate::plonk::hinoki::proof) fn new(relation: &Relation) -> Self {
        let terms = &relation.products;
        let mut groups = Vec::new();
        let mut start = 0;
        for terms in terms.chunk_by(|a, b| a.factors.len() == b.factors.len()) {
            let end = start + terms.len();
            groups.push(Group {
                terms: start..end,
                degree: terms[0].factors.len(),
                bit_groups: 0,
            });
            start = end;
        }
        let bit_groups = bit_product_groups(&relation.bit_products).count();
        if bit_groups != 0 {
            match groups.first_mut() {
                Some(group) if group.degree == 2 => group.bit_groups = bit_groups,
                _ => groups.insert(
                    0,
                    Group {
                        terms: 0..0,
                        degree: 2,
                        bit_groups,
                    },
                ),
            }
        }
        let selections = relation.selections.len();
        let degree = groups.iter().map(|g| g.degree).max().unwrap_or(2);
        let rounds = arity(
            groups
                .iter()
                .map(|g| g.terms.len() + g.bit_groups)
                .max()
                .unwrap_or(1),
        );
        let selection_rounds = relation
            .selections
            .iter()
            .map(|selection| SELECTION_LOG + arity(selection.rows.len()))
            .max();
        Self {
            degree: if selections == 0 {
                degree
            } else {
                degree.max(3)
            },
            rounds: rounds.max(selection_rounds.unwrap_or(0)),
            terminals: groups.iter().map(|g| g.degree).sum::<usize>() + 3 * selections,
            groups,
            selections,
        }
    }

    pub(in crate::plonk::hinoki::proof) fn terminal_products(&self) -> usize {
        self.terminals - self.groups.len() - self.selections
    }

    fn tables(&self, relation: &Relation, batch: &Batch, witness: &[Fp]) -> ProverTables {
        let gates = self
            .groups
            .iter()
            .map(|group| {
                let mut factors: Vec<_> = (0..group.degree)
                    .map(|_| Vec::with_capacity(group.terms.len() + group.bit_groups))
                    .collect();
                for term in &relation.products[group.terms.clone()] {
                    let weight = batch.equations[term.equation] * term.factors.coefficient;
                    for (i, (form, table)) in term.factors.forms().zip(&mut factors).enumerate() {
                        let value = linear_value(form, witness);
                        table.push(if i + 1 == group.degree {
                            value * weight
                        } else {
                            value
                        });
                    }
                }
                if group.bit_groups != 0 {
                    for bits in bit_product_groups(&relation.bit_products) {
                        factors[0].push(witness[bits[0].right as usize]);
                        factors[1].push(weighted_bit_sum(bits, &batch.equations, witness));
                    }
                }
                factors
            })
            .collect();
        let selections = relation
            .selections
            .iter()
            .map(|selected| lookup_selection::Prover::new(selected, batch, witness))
            .collect();
        ProverTables { gates, selections }
    }

    pub(in crate::plonk::hinoki::proof) fn prove(
        &self,
        relation: &Relation,
        batch: &Batch,
        witness: &[Fp],
        mut claim: Fp,
        transcript: &mut Blake3Transcript,
    ) -> Result<(Proof, Vec<Fp>), &'static str> {
        let mut groups = self.tables(relation, batch, witness);

        let mut rounds = Vec::with_capacity(self.rounds);
        let mut point = Vec::with_capacity(self.rounds);
        for _ in 0..self.rounds {
            let coefficients = groups.coefficients(self.degree);
            coefficients.iter().for_each(|&c| absorb(transcript, c));
            let nonce = grind(transcript);
            let at = sample(transcript);
            claim = eval_round(claim, &coefficients, at);
            rounds.push((coefficients, nonce));
            point.push(at);
            groups.fold(at);
        }

        let values = groups.values();
        let proof = Proof { rounds, values };
        if self.terminal(&proof, transcript) != claim {
            return Err("batched Pallas gate constraints fail");
        }
        Ok((proof, point))
    }

    pub(in crate::plonk::hinoki::proof) fn reduce_masked(
        &self,
        relation: &Relation,
        batch: &Batch,
        witness: Option<&[Fp]>,
        mut claim: Affine,
        exchange: &mut Exchange<'_>,
    ) -> Option<(Vec<Fp>, Vec<Affine>)> {
        let mut tables = witness.map(|witness| self.tables(relation, batch, witness));
        let mut point = Vec::with_capacity(self.rounds);
        for _ in 0..self.rounds {
            let coefficients = tables
                .as_ref()
                .map(|groups| groups.coefficients(self.degree));
            let masked = (0..self.degree)
                .map(|i| exchange.private(coefficients.as_ref().map(|c| c[i])))
                .collect::<Option<Vec<_>>>()?;
            let at = exchange.grind()?;
            claim = claim.scale(at);
            claim.add_scaled(&masked[0], Fp::ONE - at.double());
            let mut power = at.square();
            for coefficient in &masked[1..] {
                claim.add_scaled(coefficient, power - at);
                power *= at;
            }
            point.push(at);
            if let Some(tables) = &mut tables {
                tables.fold(at);
            }
        }

        let values = tables.as_ref().map(ProverTables::values);
        let mut next = 0;
        let mut factors = Vec::with_capacity(self.terminals);
        let mut terminal = Affine::public(Fp::ZERO);
        for degree in self.degrees() {
            let mut product = exchange.private(values.as_ref().map(|values| values[next]))?;
            factors.push(product.clone());
            next += 1;
            for _ in 1..degree {
                let factor = exchange.private(values.as_ref().map(|values| values[next]))?;
                next += 1;
                product = exchange.mul(&product, &factor)?;
                factors.push(factor);
            }
            terminal.add_scaled(&product, Fp::ONE);
        }
        terminal.add_scaled(&claim, -Fp::ONE);
        exchange.constrain(terminal);
        Some((point, factors))
    }

    pub(in crate::plonk::hinoki::proof) fn verify(
        &self,
        proof: &Proof,
        mut claim: Fp,
        transcript: &mut Blake3Transcript,
    ) -> Option<Vec<Fp>> {
        if proof.rounds.len() != self.rounds || proof.values.len() != self.terminals {
            return None;
        }
        let mut point = Vec::with_capacity(self.rounds);
        for (coefficients, nonce) in &proof.rounds {
            if coefficients.len() != self.degree {
                return None;
            }
            coefficients.iter().for_each(|&c| absorb(transcript, c));
            check_work(transcript, *nonce)?;
            let at = sample(transcript);
            claim = eval_round(claim, coefficients, at);
            point.push(at);
        }
        (self.terminal(proof, transcript) == claim).then_some(point)
    }

    fn terminal(&self, proof: &Proof, transcript: &mut Blake3Transcript) -> Fp {
        let mut claim = Fp::ZERO;
        let mut values = proof.values.as_slice();
        for degree in self.degrees() {
            let (factors, rest) = values.split_at(degree);
            let mut product = Fp::ONE;
            for &factor in factors {
                absorb(transcript, factor);
                product *= factor;
            }
            claim += product;
            values = rest;
        }
        claim
    }

    /// Each group's factors are linear in the same committed witness.
    /// Batch their terminal evaluations into the existing bit sumcheck.
    pub(in crate::plonk::hinoki::proof) fn project(
        &self,
        proof: &Proof,
        relation: &Relation,
        point: &[Fp],
        eta: Fp,
        batch: &mut Batch,
    ) -> Fp {
        let mut claim = Fp::ZERO;
        self.project_factors(relation, point, eta, batch, |i, weight| {
            claim += proof.values[i] * weight
        });
        claim
    }

    pub(in crate::plonk::hinoki::proof) fn project_factors(
        &self,
        relation: &Relation,
        point: &[Fp],
        eta: Fp,
        batch: &mut Batch,
        mut project: impl FnMut(usize, Fp),
    ) {
        let eq = eq_table(point);
        let mut next = 0;
        let mut power = Fp::ONE;
        for group in &self.groups {
            let mut weights = Vec::with_capacity(group.degree);
            for _ in 0..group.degree {
                power *= eta;
                weights.push(power);
                project(next, power);
                next += 1;
            }
            for (term, &w) in relation.products[group.terms.clone()].iter().zip(&eq) {
                let last = w * batch.equations[term.equation] * term.factors.coefficient;
                for (i, (form, &weight)) in term.factors.forms().zip(&weights).enumerate() {
                    let coefficient = weight * if i + 1 == group.degree { last } else { w };
                    for &(slot, factor) in form {
                        batch.words[slot as usize] += coefficient * factor;
                    }
                }
            }
            if group.bit_groups != 0 {
                let remaining_weights = eq.iter().skip(group.terms.len());
                for (bits, &w) in bit_product_groups(&relation.bit_products).zip(remaining_weights)
                {
                    batch.words[bits[0].right as usize] += weights[0] * w;
                    let w = weights[1] * w;
                    for product in bits {
                        batch.words[product.left as usize] += w * batch.equations[product.equation];
                    }
                }
            }
        }
        for selected in &relation.selections {
            let weights = std::array::from_fn(|_| {
                power *= eta;
                project(next, power);
                next += 1;
                power
            });
            lookup_selection::project(selected, point, weights, batch);
        }
        debug_assert_eq!(next, self.terminals);
    }

    fn degrees(&self) -> impl Iterator<Item = usize> + '_ {
        self.groups
            .iter()
            .map(|group| group.degree)
            .chain(std::iter::repeat_n(3, self.selections))
    }

    pub(in crate::plonk::hinoki::proof) fn read(&self, bytes: &mut &[u8]) -> Option<Proof> {
        let rounds = (0..self.rounds)
            .map(|_| {
                let coefficients = (0..self.degree)
                    .map(|_| Fp::decode(bytes))
                    .collect::<Option<_>>()?;
                Some((coefficients, u64::from_le_bytes(take(bytes)?)))
            })
            .collect::<Option<_>>()?;
        let values = (0..self.terminals)
            .map(|_| Fp::decode(bytes))
            .collect::<Option<_>>()?;
        Some(Proof { rounds, values })
    }
}

impl Proof {
    pub(in crate::plonk::hinoki::proof) fn write(&self, bytes: &mut Vec<u8>) {
        for (coefficients, nonce) in &self.rounds {
            for coefficient in coefficients {
                bytes.extend_from_slice(&coefficient.to_repr());
            }
            bytes.extend_from_slice(&nonce.to_le_bytes());
        }
        for value in &self.values {
            bytes.extend_from_slice(&value.to_repr());
        }
    }
}

/// Add the coefficients of sum_i product_j (a_ji + (b_ji-a_ji) X).
/// Each factor is zero padded on the same Boolean cube.
fn add_coefficients(tables: &[Vec<Fp>], coefficients: &mut [Fp]) {
    if let [a, b] = tables {
        let [c0, c2] = dot_round(a, b);
        coefficients[0] += c0;
        coefficients[1] += c2;
        return;
    }
    let mut poly = vec![Fp::ZERO; tables.len() + 1];
    for i in (0..tables[0].len()).step_by(2) {
        let a = tables[0][i];
        poly[0] = a;
        poly[1] = tables[0].get(i + 1).copied().unwrap_or(Fp::ZERO) - a;
        for (degree, table) in tables.iter().enumerate().skip(1) {
            let a = table[i];
            let delta = table.get(i + 1).copied().unwrap_or(Fp::ZERO) - a;
            poly[degree + 1] = poly[degree] * delta;
            for k in (1..=degree).rev() {
                poly[k] = poly[k] * a + poly[k - 1] * delta;
            }
            poly[0] *= a;
        }
        coefficients[0] += poly[0];
        for (sum, c) in coefficients[1..].iter_mut().zip(&poly[2..]) {
            *sum += c;
        }
    }
}

/// Recover the linear coefficient from h(0) + h(1) = claim.
fn eval_round(claim: Fp, coefficients: &[Fp], at: Fp) -> Fp {
    let (constant, higher) = coefficients.split_first().unwrap();
    let linear = claim - *constant - constant - higher.iter().sum::<Fp>();
    let tail = higher.iter().rev().fold(Fp::ZERO, |acc, c| acc * at + c);
    *constant + at * (linear + at * tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factored_round_matches_evaluation_on_the_padded_cube() {
        let a = vec![Fp::from(3), Fp::from(8), Fp::from(13)];
        let b = vec![Fp::from(5), Fp::from(2), Fp::from(21)];
        let c = vec![Fp::from(34), Fp::from(1), Fp::from(55)];
        let claim = (0..3).map(|i| a[i] * b[i] * c[i]).sum();
        let tables = [a, b, c];
        let mut coefficients = vec![Fp::ZERO; 4];
        add_coefficients(&tables, &mut coefficients);
        let x = Fp::from(9);
        let folded = tables.map(|table| fold(table, x));
        let expected = (0..2)
            .map(|i| folded[0][i] * folded[1][i] * folded[2][i])
            .sum();
        assert_eq!(eval_round(claim, &coefficients, x), expected);
    }
}
