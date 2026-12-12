//! Additive masks for the GKR transcript. Product checks use a committed
//! multiplication triple and an independent sacrificial triple. Everything
//! the final PCS authenticates is linear in the committed words.

use super::{Exchange, Shape, F, FOLD_LOG};

const TRIPLE_WORDS: usize = 6;
const PRODUCT_CHECKS: usize = 4;

#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Layout {
    round_words: usize,
    layers: usize,
    /// EXPERIMENT (masked last proof): the words and the checks of the
    /// products that a block makes with `State::multiply`, and of its
    /// checks with `State::require_zero`. They follow the triples.
    extra_words: usize,
    extra_checks: usize,
}

impl Layout {
    pub(in crate::plonk::bitz::pcs) fn new(shape: Shape) -> Self {
        let layers = shape.rows_log;
        let first_arity = shape.columns_log + FOLD_LOG;
        let round_words = (0..layers).map(|depth| 2 * (first_arity + depth)).sum();
        Self {
            round_words,
            layers,
            extra_words: 0,
            extra_checks: 0,
        }
    }

    pub(in crate::plonk::bitz::pcs) fn with_root_mask(mut self) -> Self {
        self.round_words += 1;
        self
    }

    pub(in crate::plonk::bitz::pcs) fn with_tree(
        mut self,
        lane_log: usize,
        tree_log: usize,
    ) -> Self {
        self.round_words += (0..tree_log).map(|d| 2 * (lane_log + d)).sum::<usize>();
        self.layers += tree_log;
        self
    }

    pub(in crate::plonk::bitz) fn words(self) -> usize {
        self.round_words + TRIPLE_WORDS * self.layers + self.extra_words
    }

    /// EXPERIMENT (masked last proof): a layout with round words and extra
    /// words only. The block gives the number of its checks.
    pub(in crate::plonk::bitz) fn with_parts(
        round_words: usize,
        extra_words: usize,
        extra_checks: usize,
    ) -> Self {
        Self {
            round_words,
            layers: 0,
            extra_words,
            extra_checks,
        }
    }

    /// EXPERIMENT (masked last proof): the masks of a forest of product
    /// trees of `depth` layers. Layer `d` has `log + d` rounds. The first
    /// word masks the claim on the roots.
    pub(in crate::plonk::bitz) fn for_forest(log: usize, depth: usize) -> Self {
        Self {
            round_words: 1 + (0..depth).map(|d| 2 * (log + d)).sum::<usize>(),
            layers: depth,
            extra_words: 0,
            extra_checks: 0,
        }
    }

    pub(in crate::plonk::bitz) fn for_circuit(arity: usize) -> Self {
        Self {
            round_words: 1 + 2 * arity,
            layers: 1,
            extra_words: 0,
            extra_checks: 0,
        }
    }

    pub(in crate::plonk::bitz) fn prepare(self, words: &mut [F]) {
        let end = self.round_words + TRIPLE_WORDS * self.layers;
        for triple in words[self.round_words..end].chunks_exact_mut(TRIPLE_WORDS) {
            triple[2] = triple[0] * triple[1];
            triple[5] = triple[3] * triple[4];
        }
    }

    fn product(self, depth: usize) -> usize {
        self.round_words + depth * TRIPLE_WORDS
    }
}

/// The represented value is the announced field element plus this form in
/// the mask words. The verifier builds the form without reading the words.
#[derive(Clone)]
pub(in crate::plonk::bitz) struct Affine {
    pub(super) announced: F,
    coefficients: Vec<(usize, F)>,
}

impl Affine {
    pub(in crate::plonk::bitz::pcs) fn public(value: F) -> Self {
        Self {
            announced: value,
            coefficients: Vec::new(),
        }
    }

    /// EXPERIMENT (masked last proof): add a public constant.
    pub(in crate::plonk::bitz) fn add_public(&mut self, value: F) {
        self.announced += value;
    }

    pub(in crate::plonk::bitz) fn scale(&mut self, weight: F) {
        self.announced *= weight;
        for (_, coefficient) in &mut self.coefficients {
            *coefficient *= weight;
        }
    }

    pub(in crate::plonk::bitz) fn add_scaled(&mut self, value: &Self, weight: F) {
        self.announced += weight * value.announced;
        self.coefficients
            .extend(value.coefficients.iter().map(|&(i, w)| (i, w * weight)));
    }

    fn check(value: F, coefficients: impl IntoIterator<Item = (usize, F)>) -> Self {
        Self {
            announced: value,
            coefficients: coefficients.into_iter().collect(),
        }
    }
}

pub(in crate::plonk::bitz) struct State<'a> {
    layout: Option<Layout>,
    pads: Option<&'a [F]>,
    next_word: usize,
    checks: Vec<Affine>,
}

impl<'a> State<'a> {
    pub(in crate::plonk::bitz) fn new(mask: Option<(Layout, Option<&'a [F]>)>) -> Self {
        let (layout, pads) = mask.map_or((None, None), |(layout, pads)| (Some(layout), pads));
        Self {
            layout,
            pads,
            next_word: 0,
            checks: Vec::new(),
        }
    }

    fn read(
        &self,
        exchange: &mut Exchange<'_>,
        mask: Option<usize>,
        clear: impl FnOnce() -> F,
    ) -> Option<Affine> {
        let announced =
            exchange.field(|| clear() + mask.map_or(F::ZERO, |i| self.pads.unwrap()[i]))?;
        Some(Affine::check(announced, mask.map(|i| (i, F::ONE))))
    }

    /// EXPERIMENT (verifier prep, A2): the value that `claim` represents.
    /// Only the prover can call this, because it reads the pads.
    pub(in crate::plonk::bitz::pcs) fn clear(&self, claim: &Affine) -> F {
        claim
            .coefficients
            .iter()
            .fold(claim.announced, |sum, &(i, weight)| {
                sum + weight * self.pads.expect("prover pads")[i]
            })
    }

    pub(in crate::plonk::bitz) fn round_field(
        &mut self,
        exchange: &mut Exchange<'_>,
        clear: impl FnOnce() -> F,
    ) -> Option<Affine> {
        let i = self.next_word;
        self.next_word += 1;
        self.read(exchange, self.layout.map(|_| i), clear)
    }

    pub(in crate::plonk::bitz) fn children(
        &self,
        exchange: &mut Exchange<'_>,
        depth: usize,
        clear: Option<[F; 2]>,
    ) -> Option<[Affine; 2]> {
        let start = self.layout.map(|layout| layout.product(depth));
        let left = self.read(exchange, start, || clear.unwrap()[0])?;
        let right = self.read(exchange, start.map(|i| i + 1), || clear.unwrap()[1])?;
        Some([left, right])
    }

    pub(in crate::plonk::bitz) fn product(
        &mut self,
        exchange: &mut Exchange<'_>,
        depth: usize,
        left: &Affine,
        right: &Affine,
        required: &Affine,
    ) -> Option<()> {
        let Some(layout) = self.layout else {
            return (left.announced * right.announced == required.announced).then_some(());
        };
        let start = layout.product(depth);
        let [a, b, c, a_alt, b_alt, c_alt] = std::array::from_fn(|i| start + i);
        let mut product_check = Affine::check(
            left.announced * right.announced,
            [(a, right.announced), (b, left.announced), (c, F::ONE)],
        );
        product_check.add_scaled(required, F::ONE);
        self.checks.push(product_check);

        // If the two triples have errors e and e_alt, the comparison
        // holds only when e = tau * e_alt.
        let tau = exchange.scalar()?;
        if tau == F::ZERO {
            return None;
        }
        let d = exchange.field(|| {
            let pads = self.pads.unwrap();
            pads[a] + tau * pads[a_alt]
        })?;
        let e = exchange.field(|| {
            let pads = self.pads.unwrap();
            pads[b] + pads[b_alt]
        })?;
        self.checks.extend([
            Affine::check(d, [(a, F::ONE), (a_alt, tau)]),
            Affine::check(e, [(b, F::ONE), (b_alt, F::ONE)]),
            Affine::check(
                d * e,
                [(c, F::ONE), (c_alt, tau), (a_alt, tau * e), (b_alt, d)],
            ),
        ]);
        Some(())
    }

    /// EXPERIMENT (masked last proof): the product of two values that
    /// `round_field` read. `words` holds the mask word of the left value,
    /// the mask word of the right value, the word with the product of these
    /// two words, and a second triple. Return the product as a form in the
    /// mask words. The check of the first triple by the second one is the
    /// check of `product`.
    pub(in crate::plonk::bitz) fn multiply(
        &mut self,
        exchange: &mut Exchange<'_>,
        left: &Affine,
        right: &Affine,
        words: [usize; TRIPLE_WORDS],
    ) -> Option<Affine> {
        let [a, b, c, a_alt, b_alt, c_alt] = words;
        if self.layout.is_none() {
            return Some(Affine::public(left.announced * right.announced));
        }
        // Each value must be a sent element plus its one mask word.
        if left.coefficients != [(a, F::ONE)] || right.coefficients != [(b, F::ONE)] {
            return None;
        }
        let product = Affine::check(
            left.announced * right.announced,
            [(a, right.announced), (b, left.announced), (c, F::ONE)],
        );
        let tau = exchange.scalar()?;
        if tau == F::ZERO {
            return None;
        }
        let d = exchange.field(|| {
            let pads = self.pads.unwrap();
            pads[a] + tau * pads[a_alt]
        })?;
        let e = exchange.field(|| {
            let pads = self.pads.unwrap();
            pads[b] + pads[b_alt]
        })?;
        self.checks.extend([
            Affine::check(d, [(a, F::ONE), (a_alt, tau)]),
            Affine::check(e, [(b, F::ONE), (b_alt, F::ONE)]),
            Affine::check(
                d * e,
                [(c, F::ONE), (c_alt, tau), (a_alt, tau * e), (b_alt, d)],
            ),
        ]);
        Some(product)
    }

    /// EXPERIMENT (masked last proof): add the check that a form in the
    /// mask words has the value zero.
    pub(in crate::plonk::bitz) fn require_zero(&mut self, check: Affine) {
        self.checks.push(check);
    }

    pub(in crate::plonk::bitz) fn finish(
        self,
        exchange: &mut Exchange<'_>,
        mut claim: Affine,
    ) -> Option<(F, Vec<F>)> {
        let Some(layout) = self.layout else {
            return Some((claim.announced, Vec::new()));
        };
        if self.next_word != layout.round_words
            || self.checks.len() != PRODUCT_CHECKS * layout.layers + layout.extra_checks
        {
            return None;
        }
        let batch = exchange.challenge(self.checks.len())?;
        for (check, weight) in self.checks.iter().zip(batch) {
            claim.add_scaled(check, weight);
        }
        let mut weights = vec![F::ZERO; layout.words()];
        for (i, w) in claim.coefficients {
            weights[i] += w;
        }
        Some((claim.announced, weights))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::{binary_field::dot, pcs::Wire, transcript::Blake3Transcript};

    fn accepts(pads: &[F], incorrect_product: bool) -> bool {
        let layout = Layout {
            round_words: 0,
            layers: 1,
            extra_words: 0,
            extra_checks: 0,
        };
        let left = F::from_bits(19);
        let right = F::from_bits(37);
        let product = left * right + F::from_bits(u128::from(incorrect_product));
        let run = |wire, secrets| {
            let mut exchange = Exchange {
                transcript: Blake3Transcript::with_domain("GKR mask checks test"),
                wire,
                compact_work: false,
                gkr_coefficients: false,
            };
            let mut state = State::new(Some((layout, secrets)));
            let [left, right] = state
                .children(&mut exchange, 0, Some([left, right]))
                .unwrap();
            state
                .product(&mut exchange, 0, &left, &right, &Affine::public(product))
                .unwrap();
            let (target, weights) = state
                .finish(&mut exchange, Affine::public(F::ZERO))
                .unwrap();
            (exchange, target, weights)
        };
        let (prover, _, _) = run(Wire::new(), Some(pads));
        let bytes = prover.into_bytes();
        let (verifier, target, weights) = run(Wire::Verify(&bytes), None);
        assert!(verifier.remaining().is_empty());
        target == dot(pads, &weights)
    }

    #[test]
    fn sacrifice_checks_the_product_and_binds_the_pad_triples() {
        let layout = Layout {
            round_words: 0,
            layers: 1,
            extra_words: 0,
            extra_checks: 0,
        };
        let mut pads = [7, 13, 0, 23, 31, 0].map(F::from_bits);
        layout.prepare(&mut pads);
        assert!(accepts(&pads, false));
        assert!(!accepts(&pads, true));
        pads[2] += F::ONE;
        assert!(!accepts(&pads, false));
        pads[5] += F::ONE;
        assert!(!accepts(&pads, true));
    }
}
