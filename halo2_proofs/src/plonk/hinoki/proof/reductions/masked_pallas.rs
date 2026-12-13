//! Mask the arithmetic messages with precommitted Pallas pads. The verifier
//! carries affine expressions in the pads and reduces their checks to the
//! same private integer opening as the witness.

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

use super::super::{proof_encoding::take, Batch};

use super::{
    indexed_lookup, pallas_gate_sumcheck,
    sumcheck::{
        absorb, arity, check_work, dot_round, eq_table, fold_dot_round, grind, sample,
        SumcheckField,
    },
};
use crate::plonk::hinoki::{circuit::relation::Relation, transcript::Blake3Transcript};

const TRIPLE_WORDS: usize = 3;
const SACRIFICE_WORDS: usize = 2 * TRIPLE_WORDS;

#[derive(Clone, Copy)]
pub(in crate::plonk::hinoki) struct Layout {
    messages: usize,
    products: usize,
    gate_rounds: usize,
}

impl Layout {
    pub(in crate::plonk::hinoki::proof) fn new(relation: &Relation) -> Self {
        let gates = pallas_gate_sumcheck::Layout::new(relation);
        let mut messages = 1 + gates.degree * gates.rounds + gates.terminals;
        let mut products = gates.terminal_products();
        for lookup in &relation.lookups {
            let (fields, checks) = super::indexed_lookup::masked_counts(lookup);
            messages += fields;
            products += checks;
        }
        Self {
            messages,
            products,
            gate_rounds: gates.rounds,
        }
    }

    fn batch_products(self) -> bool {
        // Below four products, the sumcheck has more messages than the
        // individual sacrifices and also needs more committed pads.
        self.products >= 4
    }

    fn product_stride(self) -> usize {
        if self.batch_products() {
            TRIPLE_WORDS
        } else {
            SACRIFICE_WORDS
        }
    }

    fn product_start(self, index: usize) -> usize {
        self.messages + self.product_stride() * index
    }

    pub(in crate::plonk::hinoki::proof) fn proof_len(self) -> usize {
        // Each product sends two masked operands. Individual sacrifices
        // send two differences each. Batching sends two fields per round
        // and ends with one masked product and its sacrifice.
        let checks = if self.batch_products() {
            2 * arity(self.products) + 4
        } else {
            2 * self.products
        };
        let fields = self.messages + 2 * self.products + checks;
        // The gate rounds, projection and final batch each grind once.
        fields * size_of::<<Fp as PrimeField>::Repr>() + (self.gate_rounds + 2) * size_of::<u64>()
    }

    pub(in crate::plonk::hinoki) fn words(self) -> usize {
        let end = self.product_start(self.products);
        if self.batch_products() {
            end + 2 * arity(self.products) + SACRIFICE_WORDS
        } else {
            end
        }
    }

    pub(in crate::plonk::hinoki) fn prepare(self, words: &mut [Fp]) {
        for i in 0..self.products {
            let start = self.product_start(i);
            for triple in words[start..start + self.product_stride()].chunks_exact_mut(TRIPLE_WORDS)
            {
                triple[2] = triple[0] * triple[1];
            }
        }
        if self.batch_products() {
            let start = self.words() - SACRIFICE_WORDS;
            for triple in words[start..].chunks_exact_mut(TRIPLE_WORDS) {
                triple[2] = triple[0] * triple[1];
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Affine {
    announced: Fp,
    terms: Vec<(usize, Fp)>,
}

impl Affine {
    pub(super) fn public(announced: Fp) -> Self {
        Self {
            announced,
            terms: Vec::new(),
        }
    }

    fn masked(announced: Fp, index: usize) -> Self {
        Self {
            announced,
            terms: vec![(index, -Fp::ONE)],
        }
    }

    pub(super) fn scale(&self, weight: Fp) -> Self {
        Self {
            announced: self.announced * weight,
            terms: self.terms.iter().map(|&(i, a)| (i, a * weight)).collect(),
        }
    }

    pub(super) fn add_scaled(&mut self, value: &Self, weight: Fp) {
        self.announced += value.announced * weight;
        self.terms
            .extend(value.terms.iter().map(|&(i, a)| (i, a * weight)));
    }
}

pub(in crate::plonk::hinoki::proof) struct Claim {
    pub(in crate::plonk::hinoki::proof) announced: Fp,
    pub(in crate::plonk::hinoki::proof) weights: Vec<Fp>,
}

#[cfg(test)]
impl Claim {
    pub(super) fn evaluate(&self, pads: &[Fp]) -> Fp {
        assert_eq!(self.weights.len(), pads.len());
        self.announced
            + self
                .weights
                .iter()
                .zip(pads)
                .map(|(&w, &p)| w * p)
                .sum::<Fp>()
    }
}

enum Wire<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

pub(super) struct Exchange<'a> {
    transcript: &'a mut Blake3Transcript,
    wire: Wire<'a>,
    layout: Layout,
    pads: Option<&'a [Fp]>,
    messages: usize,
    products: usize,
    checks: Vec<Affine>,
}

impl<'a> Exchange<'a> {
    fn new(
        transcript: &'a mut Blake3Transcript,
        layout: Layout,
        wire: Wire<'a>,
        pads: Option<&'a [Fp]>,
    ) -> Self {
        transcript.absorb_slice(b"masked Pallas circuit reduction v2");
        Self {
            transcript,
            wire,
            layout,
            pads,
            messages: 0,
            products: 0,
            checks: Vec::new(),
        }
    }

    fn read(&mut self, value: impl FnOnce(&[Fp]) -> Fp) -> Option<Fp> {
        let field = match &mut self.wire {
            Wire::Prove(bytes) => {
                let value = value(self.pads.expect("prover pads"));
                bytes.extend_from_slice(&value.to_repr());
                value
            }
            Wire::Verify(bytes) => Fp::decode(bytes)?,
        };
        absorb(self.transcript, field);
        Some(field)
    }

    pub(super) fn private(&mut self, clear: Option<Fp>) -> Option<Affine> {
        let index = self.messages;
        if index == self.layout.messages {
            return None;
        }
        self.messages += 1;
        self.mask_at(index, clear)
    }

    fn mask_at(&mut self, index: usize, clear: Option<Fp>) -> Option<Affine> {
        Some(Affine::masked(
            self.read(|pads| clear.unwrap() + pads[index])?,
            index,
        ))
    }

    pub(super) fn challenge(&mut self) -> Fp {
        sample(self.transcript)
    }

    pub(super) fn grind(&mut self) -> Option<Fp> {
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let nonce = grind(self.transcript);
                bytes.extend_from_slice(&nonce.to_le_bytes());
            }
            Wire::Verify(bytes) => {
                check_work(self.transcript, u64::from_le_bytes(take(bytes)?))?;
            }
        };
        Some(self.challenge())
    }

    pub(super) fn constrain(&mut self, value: Affine) {
        self.checks.push(value);
    }

    pub(super) fn mul(&mut self, left: &Affine, right: &Affine) -> Option<Affine> {
        if self.products == self.layout.products {
            return None;
        }
        let start = self.layout.product_start(self.products);
        self.products += 1;
        let product = self.masked_product(left, right, start)?;
        if !self.layout.batch_products() {
            self.sacrifice(start)?;
        }
        Some(product)
    }

    fn masked_product(&mut self, left: &Affine, right: &Affine, start: usize) -> Option<Affine> {
        let [a, b, c] = std::array::from_fn(|i| start + i);
        let evaluate = |value: &Affine, pads: &[Fp]| {
            value.announced + value.terms.iter().map(|&(i, w)| w * pads[i]).sum::<Fp>()
        };

        let x = self.read(|pads| evaluate(left, pads) + pads[a])?;
        let y = self.read(|pads| evaluate(right, pads) + pads[b])?;
        let mut masked_x = Affine::masked(x, a);
        masked_x.add_scaled(left, -Fp::ONE);
        self.constrain(masked_x);
        let mut masked_y = Affine::masked(y, b);
        masked_y.add_scaled(right, -Fp::ONE);
        self.constrain(masked_y);

        Some(Affine {
            announced: x * y,
            terms: vec![(a, -y), (b, -x), (c, Fp::ONE)],
        })
    }

    fn sacrifice(&mut self, start: usize) -> Option<()> {
        let [a, b, c, a_alt, b_alt, c_alt] = std::array::from_fn(|i| start + i);
        // The two errors must satisfy e = tau * e_alt, with tau sampled
        // after both triples have been committed.
        let tau = self.challenge();
        if tau == Fp::ZERO {
            return None;
        }
        let d = self.read(|pads| pads[a] - tau * pads[a_alt])?;
        let e = self.read(|pads| pads[b] - pads[b_alt])?;
        self.checks.extend([
            Affine {
                announced: d,
                terms: vec![(a, -Fp::ONE), (a_alt, tau)],
            },
            Affine {
                announced: e,
                terms: vec![(b, -Fp::ONE), (b_alt, Fp::ONE)],
            },
            Affine {
                announced: d * e,
                terms: vec![(c, -Fp::ONE), (c_alt, tau), (a_alt, tau * e), (b_alt, d)],
            },
        ]);
        Some(())
    }

    /// Check the committed products as a batch. Only the terminal product
    /// needs a sacrificed triple. Both its operands and all round messages
    /// have fresh committed pads.
    fn check_batched_products(&mut self) -> Option<()> {
        let rounds = arity(self.layout.products);
        let mix: Vec<_> = (0..rounds).map(|_| self.challenge()).collect();
        let weights = eq_table(&mix);
        let starts = (0..self.layout.products)
            .map(|i| self.layout.product_start(i))
            .collect::<Vec<_>>();
        let mut claim = Affine {
            announced: Fp::ZERO,
            terms: starts
                .iter()
                .zip(&weights)
                .map(|(&start, &weight)| (start + 2, weight))
                .collect(),
        };
        let mut tables = self.pads.map(|pads| {
            let mut a = vec![Fp::ZERO; weights.len()];
            let mut b = a.clone();
            for (i, &start) in starts.iter().enumerate() {
                a[i] = pads[start];
                b[i] = pads[start + 1] * weights[i];
            }
            (a, b)
        });
        let batch_start = self.layout.product_start(self.layout.products);
        let mut point = Vec::with_capacity(rounds);
        let mut coefficients = tables.as_ref().map(|(a, b)| dot_round(a, b));
        for round in 0..rounds {
            let constant = self.mask_at(batch_start + 2 * round, coefficients.map(|c| c[0]))?;
            let quadratic =
                self.mask_at(batch_start + 2 * round + 1, coefficients.map(|c| c[1]))?;
            let at = self.challenge();
            claim = claim.scale(at);
            claim.add_scaled(&constant, Fp::ONE - at.double());
            claim.add_scaled(&quadratic, at * (at - Fp::ONE));
            coefficients = tables.as_mut().map(|(a, b)| fold_dot_round(a, b, at));
            point.push(at);
        }
        let terminal_weights = eq_table(&point);
        let left = Affine {
            announced: Fp::ZERO,
            terms: starts
                .iter()
                .zip(&terminal_weights)
                .map(|(&start, &weight)| (start, weight))
                .collect(),
        };
        let right = Affine {
            announced: Fp::ZERO,
            terms: starts
                .iter()
                .zip(&terminal_weights)
                .zip(&weights)
                .map(|((&start, &weight), &mix)| (start + 1, weight * mix))
                .collect(),
        };
        let start = batch_start + 2 * rounds;
        let mut product = self.masked_product(&left, &right, start)?;
        self.sacrifice(start)?;
        product.add_scaled(&claim, -Fp::ONE);
        self.constrain(product);
        Some(())
    }

    fn finish(&mut self, mut value: Affine) -> Option<Claim> {
        if self.messages != self.layout.messages || self.products != self.layout.products {
            return None;
        }
        if self.layout.batch_products() {
            self.check_batched_products()?;
        }
        let eta = self.grind()?;
        let mut power = eta;
        for check in &self.checks {
            value.add_scaled(check, power);
            power *= eta;
        }
        let mut weights = vec![Fp::ZERO; self.layout.words()];
        for (i, coefficient) in value.terms {
            weights[i] += coefficient;
        }
        Some(Claim {
            announced: value.announced,
            weights,
        })
    }
}

fn reduce(
    relation: &Relation,
    values: Option<&[Fp]>,
    batch: &mut Batch,
    exchange: &mut Exchange<'_>,
) -> Option<Claim> {
    let linear = exchange.private(values.map(|values| {
        batch
            .words
            .iter()
            .zip(values)
            .map(|(&weight, &value)| weight * value)
            .sum()
    }))?;
    let mut initial = Affine::public(-batch.constant);
    initial.add_scaled(&linear, -Fp::ONE);
    let gates = pallas_gate_sumcheck::Layout::new(relation);
    let (point, factors) = gates.reduce_masked(relation, batch, values, initial, exchange)?;
    let mut lookups = Vec::with_capacity(relation.lookups.len());
    for lookup in &relation.lookups {
        lookups.push(indexed_lookup::reduce_masked(lookup, values, exchange)?);
    }
    let eta = exchange.grind()?;
    let mut claim = linear;
    gates.project_factors(relation, &point, eta, batch, |i, weight| {
        claim.add_scaled(&factors[i], weight)
    });
    indexed_lookup::project_masked(&relation.lookups, &lookups, exchange, batch, &mut claim)?;
    exchange.finish(claim)
}

pub(in crate::plonk::hinoki::proof) fn prove(
    layout: Layout,
    relation: &Relation,
    values: &[Fp],
    batch: &mut Batch,
    pads: &[Fp],
    transcript: &mut Blake3Transcript,
) -> Option<(Vec<u8>, Claim)> {
    if pads.len() != layout.words() {
        return None;
    }
    let mut exchange = Exchange::new(transcript, layout, Wire::Prove(Vec::new()), Some(pads));
    let claim = reduce(relation, Some(values), batch, &mut exchange)?;
    let Wire::Prove(bytes) = exchange.wire else {
        unreachable!()
    };
    Some((bytes, claim))
}

pub(in crate::plonk::hinoki::proof) fn verify(
    layout: Layout,
    relation: &Relation,
    batch: &mut Batch,
    bytes: &[u8],
    transcript: &mut Blake3Transcript,
) -> Option<Claim> {
    let mut exchange = Exchange::new(transcript, layout, Wire::Verify(bytes), None);
    let claim = reduce(relation, None, batch, &mut exchange)?;
    matches!(exchange.wire, Wire::Verify([])).then_some(claim)
}

#[cfg(test)]
pub(super) fn lookup_matches_witness(
    lookup: &crate::plonk::hinoki::circuit::relation::IndexedLookup,
    values: &[Fp],
) -> bool {
    let (messages, products) = indexed_lookup::masked_counts(lookup);
    let layout = Layout {
        messages,
        products,
        gate_rounds: 0,
    };
    let mut pads = (0..layout.words())
        .map(|i| Fp::from(i as u64 + 1))
        .collect::<Vec<_>>();
    layout.prepare(&mut pads);
    let reduce = |exchange: &mut Exchange<'_>, values_for_prover| {
        let mut batch = Batch {
            coordinate_mix: Fp::ZERO,
            words: vec![Fp::ZERO; values.len()],
            equations: Vec::new(),
            constant: Fp::ZERO,
        };
        let lookup_claim = indexed_lookup::reduce_masked(lookup, values_for_prover, exchange)?;
        let mut claim = Affine::public(Fp::ZERO);
        indexed_lookup::project_masked(
            std::slice::from_ref(lookup),
            &[lookup_claim],
            exchange,
            &mut batch,
            &mut claim,
        )?;
        Some((batch.words, exchange.finish(claim)?))
    };
    let transcript = || Blake3Transcript::with_domain("indexed lookup projection test");
    let mut prover_transcript = transcript();
    let mut prover = Exchange::new(
        &mut prover_transcript,
        layout,
        Wire::Prove(Vec::new()),
        Some(&pads),
    );
    let (prover_weights, prover_claim) = reduce(&mut prover, Some(values)).unwrap();
    let Wire::Prove(bytes) = prover.wire else {
        unreachable!();
    };
    let mut verifier_transcript = transcript();
    let mut verifier = Exchange::new(&mut verifier_transcript, layout, Wire::Verify(&bytes), None);
    let (weights, claim) = reduce(&mut verifier, None).unwrap();
    assert!(matches!(verifier.wire, Wire::Verify([])));
    assert_eq!(prover_weights, weights);
    assert_eq!(prover_claim.announced, claim.announced);
    assert_eq!(prover_claim.weights, claim.weights);
    let computed: Fp = weights.iter().zip(values).map(|(w, v)| w * v).sum();
    computed == claim.evaluate(&pads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batched_products_check_each_committed_product() {
        let layout = Layout {
            messages: 0,
            products: 7,
            gate_rounds: 0,
        };
        let mut pads: Vec<_> = (1..=layout.words())
            .map(|i| Fp::from((i * 43) as u64))
            .collect();
        layout.prepare(&mut pads);

        let check = |pads: &[Fp]| {
            let mut prover_transcript = Blake3Transcript::with_domain("Pallas product batch test");
            let mut prover = Exchange::new(
                &mut prover_transcript,
                layout,
                Wire::Prove(Vec::new()),
                Some(pads),
            );
            let mut claim = Affine::public(Fp::ZERO);
            for i in 1..=layout.products {
                let a = Affine::public(Fp::from(i as u64));
                let b = Affine::public(Fp::from(2 * i as u64));
                claim.add_scaled(&prover.mul(&a, &b).unwrap(), Fp::ONE);
            }
            let claim = prover.finish(claim).unwrap();
            let Wire::Prove(bytes) = prover.wire else {
                unreachable!()
            };

            let mut verifier_transcript =
                Blake3Transcript::with_domain("Pallas product batch test");
            let mut verifier =
                Exchange::new(&mut verifier_transcript, layout, Wire::Verify(&bytes), None);
            let mut verified_claim = Affine::public(Fp::ZERO);
            for i in 1..=layout.products {
                let a = Affine::public(Fp::from(i as u64));
                let b = Affine::public(Fp::from(2 * i as u64));
                verified_claim.add_scaled(&verifier.mul(&a, &b).unwrap(), Fp::ONE);
            }
            let verified = verifier.finish(verified_claim).unwrap();
            assert!(matches!(verifier.wire, Wire::Verify([])));
            assert_eq!(verified.evaluate(pads), claim.evaluate(pads));
            verified.evaluate(pads)
        };

        let expected = (1..=layout.products)
            .map(|i| Fp::from(2 * (i * i) as u64))
            .sum();
        assert_eq!(check(&pads), expected);
        for i in 0..layout.products {
            let index = layout.product_start(i) + 2;
            pads[index] += Fp::ONE;
            assert_ne!(check(&pads), expected);
            pads[index] -= Fp::ONE;
        }
    }
}
