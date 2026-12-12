//! EXPERIMENT (masked last proof): the Keccak GKR with masks.
//!
//! This is the protocol of `keccak.rs` with the masks of the masked GKR of
//! the lift (`pcs/gkr/masking.rs`). It runs in the exchange of the
//! opening, after the masked gates, rows and exponent rows.
//!
//! The prover commits to `1 + 24 * (2 * nu + 52)` pad words beside the
//! witness, where `2^nu` is the padded number of permutations. Each sent
//! value is a clear value plus one pad:
//!
//! - The output claim `gamma` has one pad.
//! - Each coefficient of a round has one pad: two for a round of the
//!   permutation index, three for a round of `z` and `y`.
//! - Each of the five values `v_x` of a layer has one pad `p_x`.
//!
//! The end of a layer has the five products `v_(x+1) * v_(x+2)`. For each
//! one the prover commits to the product of the two pads and to a second
//! triple, which checks the first one: 20 more words for a layer. The
//! check of a triple sends two values. Each has a pad of the second triple.
//!
//! The verifier keeps each value as a sent element plus a linear form in
//! the pads. The end check of each layer and the two joined claims are
//! then linear in the pads and in the witness bits. The opening checks
//! them against the commitment.
//!
//! EXPERIMENT (published proof size): in the batched form (`padbatch`) a
//! layer commits to the five products of its pads and to nothing else. One
//! check at the end of the block covers the 120 products of the 24 layers
//! (`pcs/gkr/transcript_masks.rs`). The block then sends two values for
//! all products, in place of two values for each product.
//!
//! This file holds no proof of zero knowledge.

use std::time::Duration;

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, F128 as Gf},
    circuit::{binary_circuit::keccak::ROUNDS, relation::Packed},
    pcs::{CircuitMasks, Exchange, MaskState, MaskedCircuit, MaskedValue, Shape, SumClaimGf},
    BinaryCircuit,
};

use super::{
    arity, constant_weight, fold_weights, layer_weights, next_claim, project, prover, state_eq,
    Channel, Check, Claim, KeccakGkrError, DENSE_ROUNDS, SLICES, STATE_VARIABLES,
};

const DOMAIN: &[u8] = b"masked Keccak-f[1600] GKR v1";

/// The words of the products of one layer: for each of the five products,
/// the product of the two pads and the three words of the second triple.
const PRODUCT_WORDS: usize = 4 * SLICES;
/// The checks of one layer: three for each product, and the end check.
const LAYER_CHECKS: usize = 3 * SLICES + 1;

/// The pad words of the Keccak GKR of a circuit.
#[derive(Clone, Copy)]
pub(in crate::plonk::bitz) struct Layout {
    masks: CircuitMasks,
    /// The number of variables of the permutation index.
    log: usize,
}

impl Layout {
    pub(in crate::plonk::bitz) fn new(relation: &BinaryCircuit) -> Self {
        let log = arity(relation.keccak.len());
        let rounds = 1 + ROUNDS * Self::layer_words(log);
        Self {
            masks: CircuitMasks::with_parts(rounds, ROUNDS * PRODUCT_WORDS, ROUNDS * LAYER_CHECKS),
            log,
        }
    }

    /// The words of the sent values of one layer: the coefficients of the
    /// rounds and the five values of the layer below.
    fn layer_words(log: usize) -> usize {
        2 * log + 3 * DENSE_ROUNDS + SLICES
    }

    pub(in crate::plonk::bitz) fn words(self) -> usize {
        self.masks.words()
    }

    /// The pad word of the value `v_x` of a layer. Layer 0 is the first
    /// layer of the protocol: the last round of the permutation.
    fn slice_word(self, layer: usize, x: usize) -> usize {
        1 + layer * Self::layer_words(self.log) + 2 * self.log + 3 * DENSE_ROUNDS + x
    }

    /// EXPERIMENT (published proof size): the same layout in the batched
    /// form. A layer has the five product words of its pads.
    pub(in crate::plonk::bitz) fn batched(self) -> Self {
        let rounds = 1 + ROUNDS * Self::layer_words(self.log);
        Self {
            masks: CircuitMasks::with_products(rounds, ROUNDS * SLICES, ROUNDS * SLICES, ROUNDS),
            log: self.log,
        }
    }

    /// The three words of the product `v_(x+1) * v_(x+2)` of a layer in
    /// the batched form: the two pads and their product.
    fn batched_product_words(self, layer: usize, x: usize) -> [usize; 3] {
        let products = 1 + ROUNDS * Self::layer_words(self.log);
        [
            self.slice_word(layer, (x + 1) % SLICES),
            self.slice_word(layer, (x + 2) % SLICES),
            products + layer * SLICES + x,
        ]
    }

    /// The six words of the product `v_(x+1) * v_(x+2)` of a layer: the two
    /// pads, their product, and the second triple.
    fn product_words(self, layer: usize, x: usize) -> [usize; 6] {
        let products = 1 + ROUNDS * Self::layer_words(self.log) + layer * PRODUCT_WORDS;
        let second = products + SLICES + 3 * x;
        [
            self.slice_word(layer, (x + 1) % SLICES),
            self.slice_word(layer, (x + 2) % SLICES),
            products + x,
            second,
            second + 1,
            second + 2,
        ]
    }

    /// Set the product word of each triple.
    pub(in crate::plonk::bitz) fn prepare(self, words: &mut [Gf]) {
        if self.masks.is_batched() {
            let triples = (0..ROUNDS * SLICES)
                .map(|number| self.batched_product_words(number / SLICES, number % SLICES));
            return self.masks.prepare_batch(words, triples);
        }
        for layer in 0..ROUNDS {
            for x in 0..SLICES {
                let [a, b, c, a_alt, b_alt, c_alt] = self.product_words(layer, x);
                words[c] = words[a] * words[b];
                words[c_alt] = words[a_alt] * words[b_alt];
            }
        }
    }
}

#[cfg(test)]
fn check_mode() -> Check {
    super::tests::CHECK.get()
}

#[cfg(not(test))]
fn check_mode() -> Check {
    Check::Refuse
}

/// Tell if the witness satisfies each permutation. The opening has no
/// typed error, so the masked prover calls this before the opening.
pub(in crate::plonk::bitz::proof) fn check(
    relation: &BinaryCircuit,
    start: usize,
    witness: &Packed,
) -> Result<(), KeccakGkrError> {
    prover::States::new(&relation.keccak, start, witness, check_mode()).map(|_| ())
}

/// The prover side of the rounds of a layer: each value goes out with the
/// next pad word.
struct MaskedSink<'a, 'e, 'm> {
    exchange: &'a mut Exchange<'e>,
    masks: &'a mut MaskState<'m>,
    sent: Vec<MaskedValue>,
}

impl Channel for MaskedSink<'_, '_, '_> {
    fn send(&mut self, value: Gf) {
        // The exchange of a prover always takes a value. A value that is
        // missing here makes `reduce` fail on the number of sent values.
        if let Some(sent) = self.masks.round_field(self.exchange, || value) {
            self.sent.push(sent);
        }
    }

    fn challenge(&mut self) -> Result<Gf, KeccakGkrError> {
        self.exchange.scalar().ok_or(KeccakGkrError::Work)
    }

    fn grind(&self) -> Duration {
        Duration::ZERO
    }
}

/// The verifier side of the rounds of a layer. Return the sent values, the
/// point of the permutation index and the point of `z` and `y`.
fn read_rounds(
    exchange: &mut Exchange<'_>,
    masks: &mut MaskState<'_>,
    log: usize,
) -> Option<(Vec<MaskedValue>, Vec<Gf>, Vec<Gf>)> {
    let mut sent = Vec::with_capacity(2 * log + 3 * DENSE_ROUNDS);
    let mut read = |exchange: &mut Exchange<'_>, count: usize| {
        for _ in 0..count {
            sent.push(masks.round_field(exchange, || unreachable!("the verifier reads"))?);
        }
        exchange.scalar()
    };
    let instance = (0..log)
        .map(|_| read(exchange, 2))
        .collect::<Option<Vec<_>>>()?;
    let dense = (0..DENSE_ROUNDS)
        .map(|_| read(exchange, 3))
        .collect::<Option<Vec<_>>>()?;
    Some((sent, instance, dense))
}

/// Run the masked GKR of the permutations. Add the two linear claims on
/// the bits to `claim`. Return the weights of the claim on the pad words.
/// The prover gives the witness and its pad words.
pub(in crate::plonk::bitz) fn reduce(
    exchange: &mut Exchange<'_>,
    circuit: &MaskedCircuit<'_>,
    shape: &Shape,
    layout: Layout,
    prover: Option<(&Packed, &[Gf])>,
    claim: &mut SumClaimGf,
) -> Option<Vec<Gf>> {
    let relation = circuit.relation;
    let keccak = &relation.keccak;
    let log = arity(keccak.len());
    // The projection reads the bits at `start + slot`.
    if circuit.separated.is_some() || layout.log != log {
        return None;
    }
    let check = check_mode();
    let states = match prover {
        Some((witness, _)) => {
            Some(prover::States::new(keccak, circuit.start, witness, check).ok()?)
        }
        None => None,
    };
    exchange.transcript.absorb_slice(DOMAIN);
    let mut point = exchange.challenge(log + STATE_VARIABLES)?;
    let mut tau = point.split_off(STATE_VARIABLES);
    let mut masks = MaskState::new(Some((layout.masks, prover.map(|(_, pads)| pads))));
    // The prover follows the clear value of the claim.
    let mut clear = states
        .as_ref()
        .map(|states| states.output_claim(&tau, &state_eq(&point), check));
    let gamma = masks.round_field(exchange, || clear.unwrap())?;
    let output = Claim {
        tau: tau.clone(),
        point: point.clone(),
        value: Gf::ZERO,
    };
    let mut value = gamma.clone();
    let mut parts = prover::Parts::default();
    for (layer, round) in (0..ROUNDS).rev().enumerate() {
        let weights = layer_weights(round, &point);
        let constant = constant_weight(&weights, round);
        let mut sum = value;
        sum.add_public(constant);
        let (sent, instance, dense, clear_slices) = match (&states, clear) {
            (Some(states), Some(clear)) => {
                let mut sink = MaskedSink {
                    exchange: &mut *exchange,
                    masks: &mut masks,
                    sent: Vec::with_capacity(2 * log + 3 * DENSE_ROUNDS),
                };
                let end = prover::layer(
                    states.layer(round),
                    &tau,
                    &weights,
                    clear + constant,
                    &mut sink,
                    &mut parts,
                    check,
                )
                .ok()?;
                (sink.sent, end.instance, end.dense, Some(end.slices))
            }
            _ => {
                let (sent, instance, dense) = read_rounds(exchange, &mut masks, log)?;
                (sent, instance, dense, None)
            }
        };
        if sent.len() != 2 * log + 3 * DENSE_ROUNDS {
            return None;
        }
        let (index_rounds, dense_rounds) = sent.split_at(2 * log);
        // A round of the permutation index: the next claim is
        // `sum + (tau + x) * linear + (tau + x^2) * square`.
        for ((pair, &tau), &at) in index_rounds.chunks_exact(2).zip(&tau).zip(&instance) {
            sum.add_scaled(&pair[0], tau + at);
            sum.add_scaled(&pair[1], tau + at * at);
        }
        // A round of z and y: the next claim is
        // `constant + x * sum + (x + x^2) * square + (x + x^3) * cube`.
        for (triple, &at) in dense_rounds.chunks_exact(3).zip(&dense) {
            sum.scale(at);
            sum.add_scaled(&triple[0], Gf::ONE);
            sum.add_scaled(&triple[1], at + at * at);
            sum.add_scaled(&triple[2], at + at * at * at);
        }
        let slices = (0..SLICES)
            .map(|x| masks.round_field(exchange, || clear_slices.unwrap()[x]))
            .collect::<Option<Vec<_>>>()?;
        // The end of the layer: `sum` is the sum over x of
        // `P~_x * (v_x + v_(x+2) + v_(x+1) * v_(x+2))`.
        let folded = fold_weights(&weights, &dense);
        let mut end = sum;
        for x in 0..SLICES {
            let (next, after) = ((x + 1) % SLICES, (x + 2) % SLICES);
            let product = if layout.masks.is_batched() {
                masks.multiply_in_batch(
                    &slices[next],
                    &slices[after],
                    layer * SLICES + x,
                    layout.batched_product_words(layer, x),
                )?
            } else {
                masks.multiply(
                    exchange,
                    &slices[next],
                    &slices[after],
                    layout.product_words(layer, x),
                )?
            };
            end.add_scaled(&slices[x], folded[x]);
            end.add_scaled(&slices[after], folded[x]);
            end.add_scaled(&product, folded[x]);
        }
        masks.require_zero(end);
        let lanes = exchange.challenge(3)?;
        // The claim on `w` at the new point: the sum of `eq(lanes, x) * v_x`.
        let at = eq_table(&lanes);
        let mut joined = slices[0].clone();
        joined.scale(at[0]);
        for (slice, &at) in slices.iter().zip(&at).skip(1) {
            joined.add_scaled(slice, at);
        }
        value = joined;
        let next = next_claim(
            instance,
            &dense,
            &lanes,
            &clear_slices.unwrap_or([Gf::ZERO; SLICES]),
        );
        clear = clear_slices.map(|_| next.value);
        (tau, point) = (next.tau, next.point);
    }
    let eta = exchange.scalar()?;
    // The joined claim `eta * (output claim) + eta^2 * (input claim)`.
    let mut joined = gamma;
    joined.scale(eta);
    joined.add_scaled(&value, eta * eta);
    let (target, mask_weights) = masks.finish(exchange, joined)?;
    *claim.unit_columns().1 += target;
    // The projection adds the public weights and the public constants. The
    // two values are in the target above.
    let input = Claim {
        tau,
        point,
        value: Gf::ZERO,
    };
    project(relation, circuit.start, shape, &output, &input, eta, claim)?;
    Some(mask_weights)
}
