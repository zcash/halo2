//! Mask sumcheck messages and terminal products with committed field pads.

use crate::plonk::bitz::{
    proof::sumcheck::{check_work, grind},
    transcript::Blake3Transcript,
};

use super::field::Arithmetic;

#[derive(Clone)]
pub(super) struct Affine<E> {
    pub(super) constant: E,
    pub(super) terms: Vec<(usize, E)>,
}

impl<E: Copy> Affine<E> {
    pub(super) fn public(constant: E) -> Self {
        Self {
            constant,
            terms: Vec::new(),
        }
    }

    pub(super) fn add<P: Arithmetic<Elem = E>>(&mut self, q: P, other: &Self, weight: E) {
        self.constant = q.add(self.constant, q.mul(weight, other.constant));
        self.terms
            .extend(other.terms.iter().map(|&(i, c)| (i, q.mul(weight, c))));
    }

    fn scale<P: Arithmetic<Elem = E>>(&mut self, q: P, weight: E) {
        self.constant = q.mul(weight, self.constant);
        for (_, coefficient) in &mut self.terms {
            *coefficient = q.mul(weight, *coefficient);
        }
    }

    fn evaluate<P: Arithmetic<Elem = E>>(&self, q: P, pads: &[E]) -> E {
        self.terms
            .iter()
            .fold(self.constant, |value, &(i, weight)| {
                q.add(value, q.mul(weight, pads[i]))
            })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) messages: usize,
    pub(super) products: usize,
}

impl Layout {
    fn batched(self) -> bool {
        self.products >= 4
    }

    fn rounds(self) -> usize {
        super::gates::arity(self.products)
    }

    fn start(self, product: usize) -> usize {
        self.messages + if self.batched() { 3 } else { 6 } * product
    }

    pub(super) fn words(self) -> usize {
        self.start(self.products)
            + if self.batched() {
                2 * self.rounds() + 6
            } else {
                0
            }
    }

    pub(super) fn triples(self) -> impl Iterator<Item = [usize; 3]> {
        let end = self.start(self.products);
        let tail = if self.batched() {
            self.words() - 6
        } else {
            self.words()
        };
        (self.messages..end)
            .step_by(3)
            .chain((tail..self.words()).step_by(3))
            .map(|i| [i, i + 1, i + 2])
    }

    pub(super) fn prepare<P: Arithmetic>(self, q: P, pads: &mut [P::Elem]) {
        for [a, b, c] in self.triples() {
            pads[c] = q.mul(pads[a], pads[b]);
        }
    }
}

pub(super) enum Wire<'a, 'b> {
    Prove(&'a mut Vec<u8>),
    Verify(&'a mut &'b [u8]),
}

pub(super) struct Exchange<'a, 'b, P: Arithmetic> {
    pub(super) q: P,
    pub(super) transcript: &'a mut Blake3Transcript,
    wire: Wire<'a, 'b>,
    layout: Layout,
    pads: Option<&'a [P::Elem]>,
    messages: usize,
    products: usize,
    checks: Vec<Affine<P::Elem>>,
}

impl<'a, 'b, P: Arithmetic> Exchange<'a, 'b, P> {
    pub(super) fn new(
        q: P,
        transcript: &'a mut Blake3Transcript,
        wire: Wire<'a, 'b>,
        layout: Layout,
        pads: Option<&'a [P::Elem]>,
    ) -> Self {
        Self {
            q,
            transcript,
            wire,
            layout,
            pads,
            messages: 0,
            products: 0,
            checks: Vec::new(),
        }
    }

    fn send(&mut self, evaluate: impl FnOnce(&[P::Elem]) -> P::Elem) -> Option<P::Elem> {
        let value = match &mut self.wire {
            Wire::Prove(bytes) => {
                let value = evaluate(self.pads?);
                let before = bytes.len();
                self.q.encode(value, bytes);
                self.transcript.absorb_slice(&bytes[before..]);
                value
            }
            Wire::Verify(bytes) => {
                let before = **bytes;
                let value = self.q.decode(bytes)?;
                self.transcript
                    .absorb_slice(&before[..before.len() - bytes.len()]);
                value
            }
        };
        Some(value)
    }

    pub(super) fn private(&mut self, clear: Option<P::Elem>) -> Option<Affine<P::Elem>> {
        let index = self.messages;
        (index < self.layout.messages).then_some(())?;
        self.messages += 1;
        self.private_at(index, clear)
    }

    fn private_at(&mut self, index: usize, clear: Option<P::Elem>) -> Option<Affine<P::Elem>> {
        let q = self.q;
        Some(Affine {
            constant: self.send(|pads| q.add(clear.unwrap(), pads[index]))?,
            terms: vec![(index, q.neg(q.one()))],
        })
    }

    pub(super) fn constrain(&mut self, affine: Affine<P::Elem>) {
        self.checks.push(affine);
    }

    pub(super) fn challenge(&mut self) -> P::Elem {
        self.q.sample(self.transcript)
    }

    pub(super) fn work_challenge(&mut self) -> Option<P::Elem> {
        match &mut self.wire {
            Wire::Prove(bytes) => bytes.extend_from_slice(&grind(self.transcript).to_le_bytes()),
            Wire::Verify(bytes) => {
                let (nonce, rest) = bytes.split_first_chunk()?;
                **bytes = rest;
                check_work(self.transcript, u64::from_le_bytes(*nonce))?;
            }
        }
        Some(self.challenge())
    }

    pub(super) fn round(
        &mut self,
        claim: &mut Affine<P::Elem>,
        coefficients: Option<&[P::Elem]>,
        degree: usize,
    ) -> Option<P::Elem> {
        let q = self.q;
        let coefficients: Vec<_> = (0..degree)
            .map(|i| self.private(coefficients.map(|c| c[i])))
            .collect::<Option<_>>()?;
        let at = self.work_challenge()?;
        claim.scale(q, at);
        claim.add(q, &coefficients[0], q.sub(q.one(), q.add(at, at)));
        let mut power = at;
        for coefficient in &coefficients[1..] {
            power = q.mul(power, at);
            claim.add(q, coefficient, q.sub(power, at));
        }
        Some(at)
    }

    pub(super) fn mul(
        &mut self,
        left: &Affine<P::Elem>,
        right: &Affine<P::Elem>,
    ) -> Option<Affine<P::Elem>> {
        (self.products < self.layout.products).then_some(())?;
        let start = self.layout.start(self.products);
        self.products += 1;
        let product = self.product(left, right, start)?;
        if !self.layout.batched() {
            self.sacrifice(start)?;
        }
        Some(product)
    }

    fn product(
        &mut self,
        left: &Affine<P::Elem>,
        right: &Affine<P::Elem>,
        start: usize,
    ) -> Option<Affine<P::Elem>> {
        let [a, b, c] = [start, start + 1, start + 2];
        let q = self.q;
        let one = q.one();
        let minus_one = q.neg(one);
        let x = self.send(|pads| q.add(left.evaluate(q, pads), pads[a]))?;
        let y = self.send(|pads| q.add(right.evaluate(q, pads), pads[b]))?;
        let mut x_check = Affine {
            constant: x,
            terms: vec![(a, minus_one)],
        };
        let mut y_check = Affine {
            constant: y,
            terms: vec![(b, minus_one)],
        };
        x_check.add(q, left, minus_one);
        y_check.add(q, right, minus_one);
        self.checks.extend([x_check, y_check]);
        Some(Affine {
            constant: q.mul(x, y),
            terms: vec![(a, q.neg(y)), (b, q.neg(x)), (c, one)],
        })
    }

    fn sacrifice(&mut self, start: usize) -> Option<()> {
        let [a, b, c, a_alt, b_alt, c_alt] = std::array::from_fn(|i| start + i);
        let q = self.q;
        let one = q.one();
        let minus_one = q.neg(one);
        let tau = self.challenge();
        (tau != P::ZERO).then_some(())?;
        let d = self.send(|pads| q.sub(pads[a], q.mul(tau, pads[a_alt])))?;
        let e = self.send(|pads| q.sub(pads[b], pads[b_alt]))?;
        self.checks.extend([
            Affine {
                constant: d,
                terms: vec![(a, minus_one), (a_alt, tau)],
            },
            Affine {
                constant: e,
                terms: vec![(b, minus_one), (b_alt, one)],
            },
            Affine {
                constant: q.mul(d, e),
                terms: vec![
                    (c, minus_one),
                    (c_alt, tau),
                    (a_alt, q.mul(tau, e)),
                    (b_alt, d),
                ],
            },
        ]);
        Some(())
    }

    fn check_triples(&mut self) -> Option<()> {
        let q = self.q;
        let rounds = self.layout.rounds();
        let mix: Vec<_> = (0..rounds).map(|_| self.challenge()).collect();
        let weights = q.eq_table(&mix);
        let starts: Vec<_> = (0..self.layout.products)
            .map(|i| self.layout.start(i))
            .collect();
        let mut claim = Affine {
            constant: P::ZERO,
            terms: starts
                .iter()
                .zip(&weights)
                .map(|(&start, &w)| (start + 2, w))
                .collect(),
        };
        let mut tables = self.pads.map(|pads| {
            let mut left = vec![P::ZERO; weights.len()];
            let mut right = left.clone();
            for (i, &start) in starts.iter().enumerate() {
                left[i] = pads[start];
                right[i] = q.mul(pads[start + 1], weights[i]);
            }
            [left, right]
        });
        let base = self.layout.start(self.layout.products);
        let mut point = Vec::with_capacity(rounds);
        for round in 0..rounds {
            let coefficients = tables.as_ref().map(|[a, b]| {
                a.chunks_exact(2)
                    .zip(b.chunks_exact(2))
                    .fold([P::ZERO; 2], |[c0, c2], (a, b)| {
                        [
                            q.add(c0, q.mul(a[0], b[0])),
                            q.add(c2, q.mul(q.sub(a[1], a[0]), q.sub(b[1], b[0]))),
                        ]
                    })
            });
            let lo = self.private_at(base + 2 * round, coefficients.map(|c| c[0]))?;
            let quad = self.private_at(base + 2 * round + 1, coefficients.map(|c| c[1]))?;
            let at = self.challenge();
            claim.scale(q, at);
            claim.add(q, &lo, q.sub(q.one(), q.add(at, at)));
            claim.add(q, &quad, q.mul(at, q.sub(at, q.one())));
            point.push(at);
            if let Some(tables) = &mut tables {
                for table in tables {
                    super::gates::fold(q, table, at);
                }
            }
        }
        let basis = q.eq_table(&point);
        let left = Affine {
            constant: P::ZERO,
            terms: starts
                .iter()
                .zip(&basis)
                .map(|(&start, &w)| (start, w))
                .collect(),
        };
        let right = Affine {
            constant: P::ZERO,
            terms: starts
                .iter()
                .zip(&basis)
                .zip(&weights)
                .map(|((&start, &w), &mix)| (start + 1, q.mul(w, mix)))
                .collect(),
        };
        let start = base + 2 * rounds;
        let mut product = self.product(&left, &right, start)?;
        self.sacrifice(start)?;
        product.add(q, &claim, q.neg(q.one()));
        self.constrain(product);
        Some(())
    }

    pub(super) fn finish(mut self, mut target: Affine<P::Elem>) -> Option<Affine<P::Elem>> {
        if self.messages != self.layout.messages || self.products != self.layout.products {
            return None;
        }
        if self.layout.batched() {
            self.check_triples()?;
        }
        let eta = self.work_challenge()?;
        let mut power = eta;
        for check in self.checks {
            target.add(self.q, &check, power);
            power = self.q.mul(power, eta);
        }
        Some(target)
    }
}
