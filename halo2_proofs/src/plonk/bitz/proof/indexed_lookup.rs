//! LogUp for indexed fixed-table lookups over Pallas. The multiplicities
//! and lookup inputs live in the same packed commitment as the gate witness.
//! A Pallas GKR reduction checks the query-side sum of reciprocals. The
//! public table denominators give a linear claim in the multiplicities.
//! See <https://eprint.iacr.org/2023/1284>.

use ff::{BatchInvert, Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::{
    masked_pallas::{Affine, Exchange as MaskedExchange},
    sumcheck::{absorb, arity, eq_table, sample, SumcheckField},
    Batch,
};
use crate::plonk::bitz::{
    circuit::relation::{IndexedLookup, Value},
    transcript::Blake3Transcript,
};

/// EXPERIMENT (deferred claims): the projection as a claim.
pub(super) mod deferred;

pub(super) struct Proof(Vec<Fp>);

pub(super) struct Claim {
    compress: [Fp; 4],
    shift: Fp,
    sum: Fp,
    denominator: Fp,
    point: Vec<Fp>,
}

impl Proof {
    pub(super) fn prove(
        lookup: &IndexedLookup,
        values: &[Fp],
        transcript: &mut Blake3Transcript,
    ) -> Option<(Self, Claim)> {
        let mut exchange = Exchange {
            transcript,
            wire: Wire::Prove(Vec::with_capacity(fields(lookup))),
        };
        let claim = reduce(lookup, Some(values), &mut exchange)?;
        let Wire::Prove(proof) = exchange.wire else {
            unreachable!();
        };
        Some((Self(proof), claim))
    }

    pub(super) fn verify(
        &self,
        lookup: &IndexedLookup,
        transcript: &mut Blake3Transcript,
    ) -> Option<Claim> {
        let mut exchange = Exchange {
            transcript,
            wire: Wire::Verify(&self.0),
        };
        let claim = reduce(lookup, None, &mut exchange)?;
        matches!(exchange.wire, Wire::Verify([])).then_some(claim)
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        for value in &self.0 {
            bytes.extend_from_slice(&value.to_repr());
        }
    }

    pub(super) fn read(lookup: &IndexedLookup, bytes: &mut &[u8]) -> Option<Self> {
        (0..fields(lookup))
            .map(|_| Fp::decode(bytes))
            .collect::<Option<_>>()
            .map(Self)
    }
}

fn fields(lookup: &IndexedLookup) -> usize {
    let log = arity(lookup.inputs.len());
    // The root takes two fields. A layer of index i takes 2i round
    // coefficients and three terminal values. The last layer takes two.
    (log + 1).pow(2).max(2)
}

pub(super) fn project(
    lookups: &[IndexedLookup],
    claims: &[Claim],
    transcript: &mut Blake3Transcript,
    batch: &mut Batch,
) -> Option<Fp> {
    if claims.len() != lookups.len() {
        return None;
    }
    if claims.is_empty() {
        return Some(Fp::ZERO);
    }
    let eta = sample(transcript);
    let mut power = eta;
    let mut target = Fp::ZERO;
    for (lookup, claim) in lookups.iter().zip(claims) {
        let constant = append_projection(
            lookup,
            batch,
            power,
            eta * power,
            claim.shift,
            claim.compress,
            &claim.point,
        )?;
        target += power * claim.sum + power * eta * (constant - claim.denominator);
        // EXPERIMENT (deferred claims): the prover sends this constant.
        batch.lookups.push(constant);
        crate::plonk::bitz::counters::fp_square();
        power *= eta.square();
    }
    Some(target)
}

fn append_projection(
    lookup: &IndexedLookup,
    batch: &mut Batch,
    counts: Fp,
    queries: Fp,
    shift: Fp,
    compression: [Fp; 4],
    point: &[Fp],
) -> Option<Fp> {
    let columns = lookup.kind.columns();
    let mut weights: Vec<_> = lookup
        .table
        .iter()
        .map(|row| shift - compress(&row[..columns], compression))
        .collect();
    if weights.contains(&Fp::ZERO) {
        return None;
    }
    weights.iter_mut().batch_invert();
    for (&slot, weight) in lookup.counts.iter().zip(weights) {
        batch.words[slot as usize] += counts * weight;
    }

    let weights = eq_table(point);
    let mut active = Fp::ZERO;
    let mut constant = Fp::ZERO;
    for (row, &weight) in lookup.inputs.iter().zip(&weights) {
        active += weight;
        for (&value, coefficient) in row[..columns].iter().zip(compression) {
            let coefficient = weight * coefficient;
            match value {
                Value::Var(slot) => batch.words[slot as usize] += queries * coefficient,
                Value::Constant(value) => constant += coefficient * value,
            }
        }
    }
    // Padded leaves have denominator 1. Active denominators are
    // shift - compress(tuple), with constant tuple terms subtracted.
    Some(Fp::ONE + active * (shift - Fp::ONE) - constant)
}

pub(super) struct MaskedClaim {
    compress: [Fp; 4],
    shift: Fp,
    sum: Affine,
    denominator: Affine,
    point: Vec<Fp>,
}

pub(super) fn masked_counts(lookup: &IndexedLookup) -> (usize, usize) {
    let log = arity(lookup.inputs.len());
    // A denominator, its reciprocal and the ratio, and two masked
    // products to check the inverse and reconstruct the numerator.
    let mut fields = 3;
    let mut products = 2;
    for depth in 0..log {
        fields += 2 * depth + 2;
        products += 1;
        if depth + 1 < log {
            fields += 2;
            products += 1;
        }
    }
    (fields, products)
}

pub(super) fn project_masked(
    lookups: &[IndexedLookup],
    claims: &[MaskedClaim],
    exchange: &mut MaskedExchange<'_>,
    batch: &mut Batch,
    target: &mut Affine,
) -> Option<()> {
    if claims.is_empty() {
        return Some(());
    }
    let eta = exchange.challenge();
    let mut power = eta;
    for (lookup, claim) in lookups.iter().zip(claims) {
        let constant = append_projection(
            lookup,
            batch,
            power,
            eta * power,
            claim.shift,
            claim.compress,
            &claim.point,
        )?;
        target.add_scaled(&claim.sum, power);
        target.add_scaled(&Affine::public(constant), eta * power);
        target.add_scaled(&claim.denominator, -eta * power);
        crate::plonk::bitz::counters::fp_square();
        power *= eta.square();
    }
    Some(())
}

pub(super) fn reduce_masked(
    lookup: &IndexedLookup,
    values: Option<&[Fp]>,
    exchange: &mut MaskedExchange<'_>,
) -> Option<MaskedClaim> {
    let beta = exchange.challenge();
    crate::plonk::bitz::counters::fp_square();
    let beta2 = beta.square();
    let weights = [Fp::ONE, beta, beta2, beta2 * beta];
    let shift = exchange.challenge();
    let layers = values.map(|values| tree(lookup, values, weights, shift));
    let root = layers.as_ref().map(|layers| layers.last().unwrap()[0]);
    let inverse = root.map(|root| root.denominator.invert().unwrap_or(Fp::ZERO));
    let mut denominator = exchange.private(root.map(|root| root.denominator))?;
    let inverse_pad = exchange.private(inverse)?;
    let sum = exchange.private(
        root.zip(inverse)
            .map(|(root, inverse)| root.numerator * inverse),
    )?;
    let mut nonzero = exchange.mul(&denominator, &inverse_pad)?;
    nonzero.add_scaled(&Affine::public(Fp::ONE), -Fp::ONE);
    exchange.constrain(nonzero);
    let mut numerator = exchange.mul(&sum, &denominator)?;

    let log = arity(lookup.inputs.len());
    let mut point: Vec<Fp> = Vec::with_capacity(log);
    for depth in 0..log {
        let eta = exchange.challenge();
        let mut combined = numerator;
        combined.add_scaled(&denominator, eta);
        let mut pairs = layers.as_ref().map(|layers| {
            layers[log - depth - 1]
                .chunks_exact(2)
                .map(|pair| [pair[0], pair[1]])
                .collect::<Vec<_>>()
        });
        let mut next = Vec::with_capacity(depth + 1);
        for (i, &old) in point.iter().enumerate() {
            let coefficients = pairs
                .as_ref()
                .map(|p| round(p, &point[i + 1..], eta, old == Fp::ZERO));
            let endpoint = exchange.private(coefficients.map(|c| c[0]))?;
            let quadratic = exchange.private(coefficients.map(|c| c[1]))?;
            let at = exchange.challenge();
            // Replay (1-old) Q(0) + old Q(1) using affine expressions.
            if old == Fp::ZERO {
                combined = combined.scale(Fp::ONE - at);
                combined.add_scaled(&endpoint, at);
            } else {
                let prior_weight = at * old.invert().unwrap();
                combined = combined.scale(prior_weight);
                combined.add_scaled(&endpoint, Fp::ONE - prior_weight);
            }
            combined.add_scaled(&quadratic, at * (at - Fp::ONE));
            next.push(at);
            if let Some(pairs) = &mut pairs {
                fold(pairs, at);
            }
        }
        let q0 = exchange.private(pairs.as_ref().map(|p| p[0][0].denominator))?;
        let q1 = exchange.private(pairs.as_ref().map(|p| p[0][1].denominator))?;
        let (p0, p1, mut products) = if depth + 1 == log {
            let [p0, p1] = leaf_numerators(&next, lookup.inputs.len());
            let mut products = exchange.mul(&q0, &q1)?.scale(eta);
            products.add_scaled(&q1, p0);
            products.add_scaled(&q0, p1);
            (Affine::public(p0), Affine::public(p1), products)
        } else {
            let p0 = exchange.private(pairs.as_ref().map(|p| p[0][0].numerator))?;
            let p1 = exchange.private(pairs.as_ref().map(|p| p[0][1].numerator))?;
            // (p0 + eta * q0) * q1 + p1 * q0 needs two products.
            let mut left = p0.clone();
            left.add_scaled(&q0, eta);
            let mut products = exchange.mul(&left, &q1)?;
            products.add_scaled(&exchange.mul(&p1, &q0)?, Fp::ONE);
            (p0, p1, products)
        };
        products.add_scaled(&combined, -Fp::ONE);
        exchange.constrain(products);
        let at = exchange.challenge();
        numerator = p0.scale(Fp::ONE - at);
        numerator.add_scaled(&p1, at);
        denominator = q0.scale(Fp::ONE - at);
        denominator.add_scaled(&q1, at);
        point.clear();
        point.push(at);
        point.extend(next);
    }
    if log == 0 {
        numerator.add_scaled(&Affine::public(Fp::ONE), -Fp::ONE);
        exchange.constrain(numerator);
    }
    Some(MaskedClaim {
        compress: weights,
        shift,
        sum,
        denominator,
        point,
    })
}

fn compress(values: &[Fp], weights: [Fp; 4]) -> Fp {
    values[0]
        + values[1..]
            .iter()
            .zip(&weights[1..])
            .map(|(&value, &weight)| value * weight)
            .sum::<Fp>()
}

enum Wire<'a> {
    Prove(Vec<Fp>),
    Verify(&'a [Fp]),
}

struct Exchange<'a> {
    transcript: &'a mut Blake3Transcript,
    wire: Wire<'a>,
}

impl Exchange<'_> {
    fn field(&mut self, compute: impl FnOnce() -> Fp) -> Option<Fp> {
        let field = match &mut self.wire {
            Wire::Prove(fields) => {
                let field = compute();
                fields.push(field);
                field
            }
            Wire::Verify(fields) => {
                let (&field, rest) = fields.split_first()?;
                *fields = rest;
                field
            }
        };
        absorb(self.transcript, field);
        Some(field)
    }

    fn challenge(&mut self) -> Fp {
        sample(self.transcript)
    }
}

#[derive(Clone, Copy)]
struct Fraction {
    numerator: Fp,
    denominator: Fp,
}

impl Fraction {
    fn add(self, other: Self) -> Self {
        Self {
            numerator: self.numerator * other.denominator + other.numerator * self.denominator,
            denominator: self.denominator * other.denominator,
        }
    }

    fn fold(self, other: Self, at: Fp) -> Self {
        Self {
            numerator: self.numerator + at * (other.numerator - self.numerator),
            denominator: self.denominator + at * (other.denominator - self.denominator),
        }
    }

    fn combine(self, eta: Fp) -> Fp {
        self.numerator + eta * self.denominator
    }
}

fn tree(lookup: &IndexedLookup, values: &[Fp], weights: [Fp; 4], shift: Fp) -> Vec<Vec<Fraction>> {
    let mut leaves: Vec<_> = lookup
        .inputs
        .iter()
        .map(|row| Fraction {
            numerator: Fp::ONE,
            denominator: {
                let row = row.map(|v| v.evaluate(values));
                shift - compress(&row[..lookup.kind.columns()], weights)
            },
        })
        .collect();
    leaves.resize(
        leaves.len().next_power_of_two(),
        Fraction {
            numerator: Fp::ZERO,
            denominator: Fp::ONE,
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
}

// Reduce the fraction at the root to one evaluation of the committed
// query denominators. The table side of LogUp is a public linear form
// in the multiplicities and is checked along with this final claim.
fn reduce(
    lookup: &IndexedLookup,
    values: Option<&[Fp]>,
    exchange: &mut Exchange<'_>,
) -> Option<Claim> {
    exchange.transcript.absorb_slice(b"Pallas indexed LogUp v1");
    let beta = exchange.challenge();
    crate::plonk::bitz::counters::fp_square();
    let beta2 = beta.square();
    let weights = [Fp::ONE, beta, beta2, beta2 * beta];
    let shift = exchange.challenge();
    let layers = values.map(|values| tree(lookup, values, weights, shift));
    let root = layers.as_ref().map(|layers| layers.last().unwrap()[0]);
    let denominator = exchange.field(|| root.unwrap().denominator)?;
    let inverse = Option::<Fp>::from(denominator.invert())?;
    let sum = exchange.field(|| root.unwrap().numerator * inverse)?;
    let mut fraction = Fraction {
        numerator: sum * denominator,
        denominator,
    };

    let log = arity(lookup.inputs.len());
    let mut point = Vec::with_capacity(log);
    for depth in 0..log {
        let eta = exchange.challenge();
        let mut combined = fraction.combine(eta);
        let mut pairs = layers.as_ref().map(|layers| {
            layers[log - depth - 1]
                .chunks_exact(2)
                .map(|pair| [pair[0], pair[1]])
                .collect::<Vec<_>>()
        });
        let mut next = Vec::with_capacity(depth + 1);
        for (i, &old) in point.iter().enumerate() {
            let send_one = old == Fp::ZERO;
            let coefficients = pairs
                .as_ref()
                .map(|pairs| round(pairs, &point[i + 1..], eta, send_one));
            let endpoint = exchange.field(|| coefficients.unwrap()[0])?;
            let quadratic = exchange.field(|| coefficients.unwrap()[1])?;
            // The equality weight on this coordinate gives
            // (1-old) Q(0) + old Q(1) = combined.
            let (constant, linear) = if send_one {
                (combined, endpoint - combined - quadratic)
            } else {
                (
                    endpoint,
                    (combined - endpoint) * old.invert().unwrap() - quadratic,
                )
            };
            let at = exchange.challenge();
            combined = constant + at * (linear + at * quadratic);
            next.push(at);
            if let Some(pairs) = &mut pairs {
                fold(pairs, at);
            }
        }

        let q0 = exchange.field(|| pairs.as_ref().unwrap()[0][0].denominator)?;
        let q1 = exchange.field(|| pairs.as_ref().unwrap()[0][1].denominator)?;
        let (p0, p1) = if depth + 1 == log {
            let [p0, p1] = leaf_numerators(&next, lookup.inputs.len());
            if p0 * q1 + q0 * p1 + eta * q0 * q1 != combined {
                return None;
            }
            (p0, p1)
        } else if q0 != Fp::ZERO {
            let p0 = exchange.field(|| pairs.as_ref().unwrap()[0][0].numerator)?;
            let p1 = (combined - (p0 + eta * q0) * q1) * q0.invert().unwrap();
            (p0, p1)
        } else {
            let inverse = Option::<Fp>::from(q1.invert())?;
            let p1 = exchange.field(|| pairs.as_ref().unwrap()[0][1].numerator)?;
            (combined * inverse, p1)
        };

        let at = exchange.challenge();
        fraction = Fraction {
            numerator: p0,
            denominator: q0,
        }
        .fold(
            Fraction {
                numerator: p1,
                denominator: q1,
            },
            at,
        );
        point.clear();
        point.push(at);
        point.extend(next);
    }
    if log == 0 && fraction.numerator != Fp::ONE {
        return None;
    }
    Some(Claim {
        compress: weights,
        shift,
        sum,
        denominator: fraction.denominator,
        point,
    })
}

fn leaf_numerators(point: &[Fp], len: usize) -> [Fp; 2] {
    let mut sums = [Fp::ZERO; 2];
    for (i, weight) in eq_table(point).into_iter().enumerate() {
        if 2 * i < len {
            sums[0] += weight;
        }
        if 2 * i + 1 < len {
            sums[1] += weight;
        }
    }
    sums
}

fn round(pairs: &[[Fraction; 2]], tail: &[Fp], eta: Fp, send_one: bool) -> [Fp; 2] {
    let mut sums = [Fp::ZERO; 2];
    for (pair, weight) in pairs.chunks_exact(2).zip(eq_table(tail)) {
        let [lo, hi] = [pair[0], pair[1]];
        let difference = |i: usize| Fraction {
            numerator: hi[i].numerator - lo[i].numerator,
            denominator: hi[i].denominator - lo[i].denominator,
        };
        let [c, d] = if send_one { hi } else { lo };
        sums[0] += weight * c.add(d).combine(eta);
        sums[1] += weight * difference(0).add(difference(1)).combine(eta);
    }
    sums
}

fn fold(pairs: &mut Vec<[Fraction; 2]>, at: Fp) {
    let len = pairs.len() / 2;
    for i in 0..len {
        let [a, b] = pairs[2 * i];
        let [c, d] = pairs[2 * i + 1];
        pairs[i] = [a.fold(c, at), b.fold(d, at)];
    }
    pairs.truncate(len);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::circuit::relation::LookupKind;

    fn matches_witness(lookup: &IndexedLookup, values: &[Fp]) -> bool {
        let make_transcript = || Blake3Transcript::with_domain("indexed lookup projection test");
        let (proof, _) = Proof::prove(lookup, values, &mut make_transcript()).unwrap();
        let mut bytes = Vec::new();
        proof.write(&mut bytes);
        let mut bytes = bytes.as_slice();
        let proof = Proof::read(lookup, &mut bytes).unwrap();
        assert!(bytes.is_empty());

        let mut transcript = make_transcript();
        let claim = proof.verify(lookup, &mut transcript).unwrap();
        let mut batch = Batch {
            coordinate_mix: Fp::ZERO,
            words: vec![Fp::ZERO; values.len()],
            equations: Vec::new(),
            constant: Fp::ZERO,
            lookups: Vec::new(),
        };
        let expected = project(
            std::slice::from_ref(lookup),
            &[claim],
            &mut transcript,
            &mut batch,
        )
        .unwrap();
        let computed: Fp = batch.words.iter().zip(values).map(|(w, v)| w * v).sum();
        computed == expected
    }

    #[test]
    fn indexed_lookup_checks_tuples_and_counts() {
        let lookup = IndexedLookup {
            kind: LookupKind::Plain,
            table: [
                [0u64, 17, 11, 0],
                [1, 27, 31, 0],
                [2, 15, 31, 0],
                [3, 5, 9, 0],
            ]
            .map(|row| row.map(Fp::from))
            .to_vec(),
            inputs: vec![
                [
                    Value::Var(0),
                    Value::Var(1),
                    Value::Var(2),
                    Value::Constant(Fp::ZERO),
                ],
                [
                    Value::Constant(Fp::ONE),
                    Value::Var(3),
                    Value::Var(4),
                    Value::Constant(Fp::ZERO),
                ],
                [
                    Value::Var(0),
                    Value::Var(1),
                    Value::Var(2),
                    Value::Constant(Fp::ZERO),
                ],
            ],
            counts: vec![5, 6, 7, 8],
        };
        let input = [0u64, 17, 11, 27, 31, 2, 1, 0, 0].map(Fp::from);

        assert!(matches_witness(&lookup, &input));
        let mut wrong_tuple = input;
        wrong_tuple[2] += Fp::ONE;
        assert!(!matches_witness(&lookup, &wrong_tuple));
        let mut wrong_count = input;
        wrong_count[5] -= Fp::ONE;
        wrong_count[6] += Fp::ONE;
        assert!(!matches_witness(&lookup, &wrong_count));
    }

    #[test]
    fn tagged_lookup_checks_the_enable_flag_and_disabled_row() {
        let enabled = [Value::Var(0), Value::Var(1), Value::Var(2), Value::Var(3)];
        let disabled = [Value::Constant(Fp::ZERO); 4];
        let lookup = IndexedLookup {
            kind: LookupKind::Tagged,
            table: [[0u64, 0, 0, 0], [1, 0, 17, 11], [1, 1, 27, 31]]
                .map(|row| row.map(Fp::from))
                .to_vec(),
            inputs: vec![enabled, disabled, enabled],
            counts: vec![4, 5, 6],
        };
        let mut values = [1u64, 0, 17, 11, 1, 2, 0].map(Fp::from);
        assert!(matches_witness(&lookup, &values));
        values[0] = Fp::ZERO;
        assert!(!matches_witness(&lookup, &values));
    }
}
