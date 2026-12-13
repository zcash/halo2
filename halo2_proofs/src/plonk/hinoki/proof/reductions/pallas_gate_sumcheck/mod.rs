//! A single Pallas sumcheck for batches of products of affine forms.
//! Grouping terms by degree avoids evaluating padded factors for the
//! quadratic terms.

use std::ops::Range;

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::super::{proof_encoding::take, Batch};

use super::sumcheck::{
    absorb, arity, check_work, dot_round, eq_table, fold, grind, sample, SumcheckField,
};
use crate::plonk::hinoki::{
    circuit::relation::{linear_value, Product},
    transcript::Blake3Transcript,
};

struct Group {
    terms: Range<usize>,
    degree: usize,
}

pub(in crate::plonk::hinoki::proof) struct Layout {
    groups: Vec<Group>,
    pub(in crate::plonk::hinoki::proof) degree: usize,
    pub(in crate::plonk::hinoki::proof) rounds: usize,
    pub(in crate::plonk::hinoki::proof) terminals: usize,
}

pub(in crate::plonk::hinoki::proof) struct Proof {
    rounds: Vec<(Vec<Fp>, u64)>,
    values: Vec<Fp>,
}

impl Layout {
    pub(in crate::plonk::hinoki::proof) fn new(terms: &[Product]) -> Self {
        let mut groups = Vec::new();
        let mut start = 0;
        for terms in terms.chunk_by(|a, b| a.factors.len() == b.factors.len()) {
            let end = start + terms.len();
            groups.push(Group {
                terms: start..end,
                degree: terms[0].factors.len(),
            });
            start = end;
        }
        Self {
            degree: groups.iter().map(|g| g.degree).max().unwrap_or(2),
            rounds: arity(groups.iter().map(|g| g.terms.len()).max().unwrap_or(1)),
            terminals: groups.iter().map(|g| g.degree).sum(),
            groups,
        }
    }

    pub(in crate::plonk::hinoki::proof) fn prove(
        &self,
        terms: &[Product],
        equations: &[Fp],
        witness: &[Fp],
        mut claim: Fp,
        transcript: &mut Blake3Transcript,
    ) -> Result<(Proof, Vec<Fp>), &'static str> {
        let mut groups: Vec<Vec<Vec<Fp>>> = self
            .groups
            .iter()
            .map(|group| {
                let mut factors: Vec<_> = (0..group.degree)
                    .map(|_| Vec::with_capacity(group.terms.len()))
                    .collect();
                for term in &terms[group.terms.clone()] {
                    let weight = equations[term.equation] * term.factors.coefficient;
                    for (i, (form, table)) in term.factors.forms().zip(&mut factors).enumerate() {
                        let value = linear_value(form, witness);
                        table.push(if i + 1 == group.degree {
                            value * weight
                        } else {
                            value
                        });
                    }
                }
                factors
            })
            .collect();

        let mut rounds = Vec::with_capacity(self.rounds);
        let mut point = Vec::with_capacity(self.rounds);
        for _ in 0..self.rounds {
            let mut coefficients = vec![Fp::ZERO; self.degree];
            for factors in &groups {
                add_coefficients(factors, &mut coefficients);
            }
            coefficients.iter().for_each(|&c| absorb(transcript, c));
            let nonce = grind(transcript);
            let at = sample(transcript);
            claim = eval_round(claim, &coefficients, at);
            rounds.push((coefficients, nonce));
            point.push(at);
            for table in groups.iter_mut().flatten() {
                *table = fold(std::mem::take(table), at);
            }
        }

        let values = groups.iter().flatten().map(|table| table[0]).collect();
        let proof = Proof { rounds, values };
        if self.terminal(&proof, transcript) != claim {
            return Err("batched Pallas gate constraints fail");
        }
        Ok((proof, point))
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
        for group in &self.groups {
            let (factors, rest) = values.split_at(group.degree);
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
        terms: &[Product],
        point: &[Fp],
        eta: Fp,
        batch: &mut Batch,
    ) -> Fp {
        let eq = eq_table(point);
        let mut available = proof.values.as_slice();
        let mut power = Fp::ONE;
        let mut claim = Fp::ZERO;
        for group in &self.groups {
            let (values, rest) = available.split_at(group.degree);
            let mut weights = Vec::with_capacity(group.degree);
            for &value in values {
                power *= eta;
                weights.push(power);
                claim += value * power;
            }
            for (term, &w) in terms[group.terms.clone()].iter().zip(&eq) {
                let last = w * batch.equations[term.equation] * term.factors.coefficient;
                for (i, (form, &weight)) in term.factors.forms().zip(&weights).enumerate() {
                    let coefficient = weight * if i + 1 == group.degree { last } else { w };
                    for &(slot, factor) in form {
                        batch.words[slot as usize] += coefficient * factor;
                    }
                }
            }
            available = rest;
        }
        claim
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
