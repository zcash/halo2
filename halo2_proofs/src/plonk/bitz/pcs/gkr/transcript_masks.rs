//! Additive masks for the GKR transcript. Product checks use a committed
//! multiplication triple and an independent sacrificial triple. Everything
//! the final PCS authenticates is linear in the committed words.
//!
//! EXPERIMENT (published proof size): the batched form. A block with `N`
//! products has one check for all of them, in place of one sacrificial
//! triple for each product. Product `i` has the committed words `a_i`,
//! `b_i` and `c_i`, for `i` from 1 to `N`. The block also commits to two
//! free words `a_0` and `b_0`, and to `N + 1` words `C(0)`, `C(N + 1)`, ...,
//! `C(2N)`. Point `j` is the field element with the bits of `j`.
//!
//! - `A` is the polynomial of degree `N` with `A(i) = a_i` for `i` from 0
//!   to `N`. `B` is the same for the words `b_i`.
//! - `C` is the polynomial of degree `2N` with `C(i) = c_i` for `i` from 1
//!   to `N`, and with the other committed values at 0 and at `N + 1` to
//!   `2N`. The honest prover sets `C = A * B`.
//! - The verifier draws a point `s` outside the points 0 to `2N`. The
//!   prover sends `A(s)` and `B(s)`. Three linear checks follow: the two
//!   sent values, and `C(s) = A(s) * B(s)`.
//!
//! If one `c_i` is not `a_i * b_i`, then `C` is not `A * B`, and the two
//! agree at `2N` points at most. The work before `s` has `log2(2N)` bits,
//! so the round keeps its 128 bits. The words `a_0` and `b_0` are in no
//! other sent value, and their weights at `s` are not zero, so `A(s)` and
//! `B(s)` are uniform. This is the multiplication check of the fully linear
//! proofs of Boneh, Boyle, Corrigan-Gibbs, Gilboa and Ishai (CRYPTO 2019,
//! section 4.2), with one random point for zero knowledge.

use crate::plonk::bitz::binary_field::dot;

use super::{Exchange, Shape, F, FOLD_LOG};

const TRIPLE_WORDS: usize = 6;
const PRODUCT_CHECKS: usize = 4;
/// EXPERIMENT (published proof size): the words of one product in the
/// batched form, and the checks of the batch.
const BATCHED_TRIPLE_WORDS: usize = 3;
const BATCH_CHECKS: usize = 3;

#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Layout {
    round_words: usize,
    layers: usize,
    /// EXPERIMENT (masked last proof): the words and the checks of the
    /// products that a block makes with `State::multiply`, and of its
    /// checks with `State::require_zero`. They follow the triples.
    extra_words: usize,
    extra_checks: usize,
    /// EXPERIMENT (published proof size): the block checks its products
    /// in one batch.
    batched: bool,
    /// The products that a block makes with `State::multiply_in_batch`.
    extra_products: usize,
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
            batched: false,
            extra_products: 0,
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
        if self.batched {
            // Each product has its triple. The batch has `a_0`, `b_0` and
            // the `N + 1` other values of `C`.
            let batch = match self.batch_products() {
                0 => 0,
                count => count + 3,
            };
            return self.batch_start() + batch;
        }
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
            batched: false,
            extra_products: 0,
        }
    }

    /// EXPERIMENT (published proof size): the same layout in the batched
    /// form. Only a layout without extra words takes this function. A
    /// block with products of its own uses `with_products`.
    pub(in crate::plonk::bitz) fn batched(self) -> Self {
        Self {
            batched: true,
            ..self
        }
    }

    /// EXPERIMENT (published proof size): a batched layout with round
    /// words and with `products` products of the block. `extra_words`
    /// holds the product word of each one. `extra_checks` is the number of
    /// checks of the block with `State::require_zero`.
    pub(in crate::plonk::bitz) fn with_products(
        round_words: usize,
        extra_words: usize,
        products: usize,
        extra_checks: usize,
    ) -> Self {
        Self {
            round_words,
            layers: 0,
            extra_words,
            extra_checks,
            batched: true,
            extra_products: products,
        }
    }

    pub(in crate::plonk::bitz) fn is_batched(self) -> bool {
        self.batched
    }

    /// The products of the batch.
    fn batch_products(self) -> usize {
        self.layers + self.extra_products
    }

    /// The first word of the batch: `a_0`, `b_0`, `C(0)`, then `C(N + 1)`
    /// to `C(2N)`.
    fn batch_start(self) -> usize {
        self.round_words + BATCHED_TRIPLE_WORDS * self.layers + self.extra_words
    }

    /// The words of the product of layer `depth` in the batched form.
    fn batched_triple(self, depth: usize) -> [usize; BATCHED_TRIPLE_WORDS] {
        let start = self.product(depth);
        [start, start + 1, start + 2]
    }

    /// EXPERIMENT (published proof size): set the product word of each
    /// product and the values of `C` of a batched layout. `extra` gives the
    /// words of the products of the block, in the order of their numbers.
    pub(in crate::plonk::bitz) fn prepare_batch(
        self,
        words: &mut [F],
        extra: impl IntoIterator<Item = [usize; BATCHED_TRIPLE_WORDS]>,
    ) {
        let triples: Vec<_> = (0..self.layers)
            .map(|depth| self.batched_triple(depth))
            .chain(extra)
            .collect();
        let count = triples.len();
        debug_assert_eq!(count, self.batch_products());
        if count == 0 {
            return;
        }
        let start = self.batch_start();
        let mut left = vec![words[start]];
        let mut right = vec![words[start + 1]];
        for &[a, b, c] in &triples {
            words[c] = words[a] * words[b];
            left.push(words[a]);
            right.push(words[b]);
        }
        words[start + 2] = left[0] * right[0];
        let points = Points::new(2 * count + 1);
        let denominators = points.denominators(count + 1);
        for (offset, at) in (count + 1..=2 * count).enumerate() {
            let weights = points.lagrange(&denominators, F::from_bits(at as u128));
            words[start + 3 + offset] = dot(&left, &weights) * dot(&right, &weights);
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
            batched: false,
            extra_products: 0,
        }
    }

    pub(in crate::plonk::bitz) fn for_circuit(arity: usize) -> Self {
        Self {
            round_words: 1 + 2 * arity,
            layers: 1,
            extra_words: 0,
            extra_checks: 0,
            batched: false,
            extra_products: 0,
        }
    }

    pub(in crate::plonk::bitz) fn prepare(self, words: &mut [F]) {
        if self.batched {
            return self.prepare_batch(words, []);
        }
        let end = self.round_words + TRIPLE_WORDS * self.layers;
        for triple in words[self.round_words..end].chunks_exact_mut(TRIPLE_WORDS) {
            triple[2] = triple[0] * triple[1];
            triple[5] = triple[3] * triple[4];
        }
    }

    fn product(self, depth: usize) -> usize {
        let words = if self.batched {
            BATCHED_TRIPLE_WORDS
        } else {
            TRIPLE_WORDS
        };
        self.round_words + depth * words
    }
}

/// EXPERIMENT (published proof size): the points 0 to `count - 1` of the
/// batched product check. Point `j` is the field element with the bits of
/// `j`, so the difference of two points is the element of `i ^ j`.
struct Points {
    count: usize,
    /// `inverses[u]` is the inverse of the element with the bits of `u`.
    inverses: Vec<F>,
}

impl Points {
    fn new(count: usize) -> Self {
        let inverses = (0..count.next_power_of_two())
            .map(|u| match u {
                0 => F::ZERO,
                u => F::from_bits(u as u128).inverse(),
            })
            .collect();
        Self { count, inverses }
    }

    /// For each of the first `count` points, the inverse of the product of
    /// its differences with the other ones.
    fn denominators(&self, count: usize) -> Vec<F> {
        debug_assert!(count <= self.count);
        (0..count)
            .map(|i| {
                (0..count)
                    .filter(|&j| j != i)
                    .fold(F::ONE, |product, j| product * self.inverses[i ^ j])
            })
            .collect()
    }

    /// The Lagrange weights at `at` of the points of `denominators`.
    fn lagrange(&self, denominators: &[F], at: F) -> Vec<F> {
        let count = denominators.len();
        let terms: Vec<_> = (0..count).map(|j| at + F::from_bits(j as u128)).collect();
        // `before[i]` is the product of the terms below `i`.
        let mut before = Vec::with_capacity(count);
        let mut product = F::ONE;
        for &term in &terms {
            before.push(product);
            product *= term;
        }
        let mut after = F::ONE;
        let mut weights = vec![F::ZERO; count];
        for i in (0..count).rev() {
            weights[i] = before[i] * after * denominators[i];
            after *= terms[i];
        }
        weights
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
    /// EXPERIMENT (published proof size): the number and the words of each
    /// product of the batched form.
    products: Vec<(usize, [usize; BATCHED_TRIPLE_WORDS])>,
}

impl<'a> State<'a> {
    pub(in crate::plonk::bitz) fn new(mask: Option<(Layout, Option<&'a [F]>)>) -> Self {
        let (layout, pads) = mask.map_or((None, None), |(layout, pads)| (Some(layout), pads));
        Self {
            layout,
            pads,
            next_word: 0,
            checks: Vec::new(),
            products: Vec::new(),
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
        // EXPERIMENT (published proof size): the batch at the end of the
        // block checks the word `c`.
        if layout.batched {
            self.products.push((depth, [a, b, c]));
            return Some(());
        }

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

    /// EXPERIMENT (published proof size): the product of two values that
    /// `round_field` read, in a batched layout. `words` holds the mask word
    /// of the left value, the mask word of the right value and the word
    /// with their product. `number` is the number of the product among the
    /// products of the block. Return the product as a form in the mask
    /// words. The batch at the end of the block checks the product word.
    pub(in crate::plonk::bitz) fn multiply_in_batch(
        &mut self,
        left: &Affine,
        right: &Affine,
        number: usize,
        words: [usize; BATCHED_TRIPLE_WORDS],
    ) -> Option<Affine> {
        let [a, b, c] = words;
        let layout = self.layout.filter(|layout| layout.batched)?;
        // Each value must be a sent element plus its one mask word.
        if left.coefficients != [(a, F::ONE)] || right.coefficients != [(b, F::ONE)] {
            return None;
        }
        self.products.push((layout.layers + number, words));
        Some(Affine::check(
            left.announced * right.announced,
            [(a, right.announced), (b, left.announced), (c, F::ONE)],
        ))
    }

    /// EXPERIMENT (published proof size): the batched check of the product
    /// words. See the head of this file.
    fn check_batch(&mut self, exchange: &mut Exchange<'_>, layout: Layout) -> Option<()> {
        let count = layout.batch_products();
        // Each product of the layout is in the batch one time.
        self.products.sort_unstable_by_key(|&(number, _)| number);
        if self.products.len() != count
            || self
                .products
                .iter()
                .enumerate()
                .any(|(i, &(number, _))| number != i)
        {
            return None;
        }
        if count == 0 {
            return Some(());
        }
        let at = exchange.point_for_degree(2 * count)?;
        // At a point of `A` the sent value would be a pad word.
        if at.bits() <= 2 * count as u128 {
            return None;
        }
        let start = layout.batch_start();
        let points = Points::new(2 * count + 1);
        let low = points.lagrange(&points.denominators(count + 1), at);
        let all = points.lagrange(&points.denominators(2 * count + 1), at);
        let word = |side: usize, i: usize| match i {
            0 => start + side,
            i => self.products[i - 1].1[side],
        };
        let mut sent = [F::ZERO; 2];
        for (side, sent) in sent.iter_mut().enumerate() {
            *sent = exchange.field(|| {
                let pads = self.pads.unwrap();
                (0..=count).fold(F::ZERO, |sum, i| sum + low[i] * pads[word(side, i)])
            })?;
            self.checks.push(Affine::check(
                *sent,
                (0..=count).map(|i| (word(side, i), low[i])),
            ));
        }
        // The values of `C`: the word at 0, the product words, then the
        // words at `N + 1` to `2N`.
        let product = |i: usize| match i {
            0 => start + 2,
            i if i <= count => self.products[i - 1].1[2],
            i => start + 2 + i - count,
        };
        self.checks.push(Affine::check(
            sent[0] * sent[1],
            (0..=2 * count).map(|i| (product(i), all[i])),
        ));
        Some(())
    }

    /// EXPERIMENT (masked last proof): add the check that a form in the
    /// mask words has the value zero.
    pub(in crate::plonk::bitz) fn require_zero(&mut self, check: Affine) {
        self.checks.push(check);
    }

    pub(in crate::plonk::bitz) fn finish(
        mut self,
        exchange: &mut Exchange<'_>,
        mut claim: Affine,
    ) -> Option<(F, Vec<F>)> {
        let Some(layout) = self.layout else {
            return Some((claim.announced, Vec::new()));
        };
        let checks = if layout.batched {
            layout.layers + layout.extra_checks
        } else {
            PRODUCT_CHECKS * layout.layers + layout.extra_checks
        };
        if self.next_word != layout.round_words || self.checks.len() != checks {
            return None;
        }
        if layout.batched {
            self.check_batch(exchange, layout)?;
            debug_assert!(self.checks.len() <= checks + BATCH_CHECKS);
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
            batched: false,
            extra_products: 0,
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
                silent_work: false,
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

    /// EXPERIMENT (published proof size): a block in the batched form with
    /// two layer products and one product of the block. Tell if the claim
    /// of the verifier holds on `pads`. With `error`, the prover claims
    /// this error on the product of the block.
    fn batch_accepts(pads: &[F], error: F) -> bool {
        let layout = Layout {
            round_words: 2,
            layers: 2,
            extra_words: 1,
            extra_checks: 1,
            batched: true,
            extra_products: 1,
        };
        assert_eq!(layout.words(), pads.len());
        let values = [3, 5, 19, 37, 41, 43].map(F::from_bits);
        let run = |wire, secrets| {
            let mut exchange = Exchange {
                transcript: Blake3Transcript::with_domain("GKR mask batch test"),
                wire,
                compact_work: false,
                gkr_coefficients: false,
                silent_work: false,
            };
            let mut state = State::new(Some((layout, secrets)));
            let first = state.round_field(&mut exchange, || values[0]).unwrap();
            let second = state.round_field(&mut exchange, || values[1]).unwrap();
            for depth in 0..2 {
                let clear = [values[2 + 2 * depth], values[3 + 2 * depth]];
                let [left, right] = state.children(&mut exchange, depth, Some(clear)).unwrap();
                let product = Affine::public(clear[0] * clear[1]);
                state
                    .product(&mut exchange, depth, &left, &right, &product)
                    .unwrap();
            }
            let mut product = state
                .multiply_in_batch(&first, &second, 0, [0, 1, 8])
                .unwrap();
            product.add_public(values[0] * values[1] + error);
            state.require_zero(product);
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
    fn the_batch_checks_each_product_word_and_each_value_of_the_product_polynomial() {
        let layout = Layout {
            round_words: 2,
            layers: 2,
            extra_words: 1,
            extra_checks: 1,
            batched: true,
            extra_products: 1,
        };
        // Two round words, two triples, the product word of the block,
        // then `a_0`, `b_0` and four values of `C`.
        assert_eq!(layout.words(), 2 + 6 + 1 + 6);
        let mut pads: Vec<_> = (0..15).map(|i| F::from_bits(1000 + 77 * i)).collect();
        layout.prepare_batch(&mut pads, [[0, 1, 8]]);
        assert!(pads[4] == pads[2] * pads[3] && pads[7] == pads[5] * pads[6]);
        assert!(pads[8] == pads[0] * pads[1] && pads[11] == pads[9] * pads[10]);
        assert!(batch_accepts(&pads, F::ZERO));
        assert!(!batch_accepts(&pads, F::ONE));
        // A wrong product word, with and without the error that it hides.
        for word in [4, 7, 8] {
            let mut wrong = pads.clone();
            wrong[word] += F::ONE;
            assert!(!batch_accepts(&wrong, F::ZERO), "word {word}");
            assert!(!batch_accepts(&wrong, F::ONE), "word {word}");
        }
        // A wrong value of `C` away from the products.
        for word in 11..15 {
            let mut wrong = pads.clone();
            wrong[word] += F::ONE;
            assert!(!batch_accepts(&wrong, F::ZERO), "word {word}");
        }
    }

    #[test]
    fn the_lagrange_weights_interpolate_a_polynomial() {
        // f(x) = 7 + 5 x + 3 x^2 at the points 0, 1, 2 and at another point.
        let f = |x: F| F::from_bits(7) + F::from_bits(5) * x + F::from_bits(3) * x * x;
        let points = Points::new(5);
        let values: Vec<_> = (0..3).map(|i| f(F::from_bits(i))).collect();
        for at in [F::from_bits(4), F::from_bits(0x1234_5678_9abc_def0)] {
            let weights = points.lagrange(&points.denominators(3), at);
            assert!(dot(&values, &weights) == f(at));
        }
    }

    /// EXPERIMENT (review of the published proof size): the layout of
    /// `batch_accepts`.
    fn review_layout() -> Layout {
        Layout {
            round_words: 2,
            layers: 2,
            extra_words: 1,
            extra_checks: 1,
            batched: true,
            extra_products: 1,
        }
    }

    /// EXPERIMENT (review of the published proof size): the block of
    /// `batch_accepts` up to its last message. `finish` draws the point of
    /// the batch next.
    fn review_block<'a>(
        exchange: &mut Exchange<'_>,
        secrets: Option<&'a [F]>,
        error: F,
    ) -> State<'a> {
        let values = [3, 5, 19, 37, 41, 43].map(F::from_bits);
        let mut state = State::new(Some((review_layout(), secrets)));
        let first = state.round_field(exchange, || values[0]).unwrap();
        let second = state.round_field(exchange, || values[1]).unwrap();
        for depth in 0..2 {
            let clear = [values[2 + 2 * depth], values[3 + 2 * depth]];
            let [left, right] = state.children(exchange, depth, Some(clear)).unwrap();
            let product = Affine::public(clear[0] * clear[1]);
            state
                .product(exchange, depth, &left, &right, &product)
                .unwrap();
        }
        let mut product = state
            .multiply_in_batch(&first, &second, 0, [0, 1, 8])
            .unwrap();
        product.add_public(values[0] * values[1] + error);
        state.require_zero(product);
        state
    }

    /// EXPERIMENT (review of the published proof size): run the block of
    /// `batch_accepts` in the transcript `domain`. Tell if the claim of the
    /// verifier holds on `pads`, and give the point of the batch.
    fn review_batch(domain: &str, pads: &[F], error: F) -> (bool, F) {
        let exchange = |wire| Exchange {
            transcript: Blake3Transcript::with_domain(domain),
            wire,
            compact_work: false,
            gkr_coefficients: false,
            silent_work: false,
        };
        let mut prover = exchange(Wire::new());
        review_block(&mut prover, Some(pads), error)
            .finish(&mut prover, Affine::public(F::ZERO))
            .unwrap();
        let bytes = prover.into_bytes();
        let mut verifier = exchange(Wire::Verify(&bytes));
        let (target, weights) = review_block(&mut verifier, None, error)
            .finish(&mut verifier, Affine::public(F::ZERO))
            .unwrap();
        assert!(verifier.remaining().is_empty());
        // The point: the same reads, then the draw of `check_batch`.
        let mut reader = exchange(Wire::Verify(&bytes));
        let state = review_block(&mut reader, None, error);
        let count = review_layout().batch_products();
        let point = reader.point_for_degree(2 * count).unwrap();
        drop(state);
        (target == dot(pads, &weights), point)
    }

    /// EXPERIMENT (review of the published proof size): an attack on the
    /// batched check, and its limit.
    ///
    /// The exchange of this test does not absorb a commitment to the pad
    /// words. The product words and the values of `C` are in no sent value.
    /// So the point `s` does not depend on them, and a prover can choose
    /// them after it knows `s`. This prover adds to `C` a polynomial
    /// `delta` of degree 3 with `delta(3) = error`, `delta(1) = delta(2) =
    /// 0` and `delta(s) = 0`. The verifier then accepts a false product.
    ///
    /// The same words fail at another point. So the check holds only when
    /// the transcript binds each word of the batch before it gives `s`.
    /// `Opening::exchange` absorbs the root of the commitment first.
    #[test]
    fn review_a_prover_that_knows_the_point_hides_a_false_product() {
        let layout = review_layout();
        let mut pads: Vec<_> = (0..15).map(|i| F::from_bits(1000 + 77 * i)).collect();
        layout.prepare_batch(&mut pads, [[0, 1, 8]]);
        let error = F::from_bits(0x1234_5678);
        let (accepted, s) = review_batch("review batch A", &pads, F::ZERO);
        assert!(accepted);
        // The honest words do not hide a false product of the block.
        assert!(!review_batch("review batch A", &pads, error).0);

        let point = F::from_bits;
        let scale = ((point(3) + point(1)) * (point(3) + point(2)) * (point(3) + s)).inverse();
        let delta = |x: F| error * (x + point(1)) * (x + point(2)) * (x + s) * scale;
        assert!(delta(point(3)) == error && delta(s) == F::ZERO);
        let mut forged = pads.clone();
        // The product word of the block is `C(3)`. Then `C(0)`, and `C(4)`
        // to `C(6)`.
        forged[8] += delta(point(3));
        forged[11] += delta(point(0));
        for (word, at) in (12..15).zip(4..) {
            forged[word] += delta(point(at));
        }
        let (accepted, same) = review_batch("review batch A", &forged, error);
        assert!(same == s, "the point does not depend on the forged words");
        assert!(accepted, "the forgery for a known point passes");
        // The forged words do not pass for the true product.
        assert!(!review_batch("review batch A", &forged, F::ZERO).0);
        // Another transcript gives another point. The same words fail.
        let (accepted, other) = review_batch("review batch B", &forged, error);
        assert!(other != s);
        assert!(!accepted, "the forgery fails at a fresh point");
        // The honest words pass in each transcript.
        assert!(review_batch("review batch B", &pads, F::ZERO).0);
    }

    #[test]
    fn sacrifice_checks_the_product_and_binds_the_pad_triples() {
        let layout = Layout {
            round_words: 0,
            layers: 1,
            extra_words: 0,
            extra_checks: 0,
            batched: false,
            extra_products: 0,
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
