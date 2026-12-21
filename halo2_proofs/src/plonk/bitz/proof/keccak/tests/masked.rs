//! EXPERIMENT (masked last proof): tests of the masked Keccak GKR.
//!
//! No test here shows zero knowledge. The test of the pads is a sanity
//! check: it shows that each sent value of the block has a pad of its own.

use super::*;
use crate::plonk::bitz::proof::{
    gf_rows::tests::masked::{Block, PadLayout},
    keccak::masked::{self, Layout},
};

impl PadLayout for Layout {
    fn words(self) -> usize {
        Layout::words(self)
    }

    fn prepare(self, words: &mut [Gf]) {
        Layout::prepare(self, words);
    }
}

/// A chain of permutations on a small grid.
fn keccak_block(count: usize, start: usize) -> Block {
    let (circuit, inputs) = chain(count);
    let bits = circuit.evaluate(&inputs).unwrap().len();
    let shape = Shape::new(10, arity(bits + start + 1).saturating_sub(10)).unwrap();
    Block::new(circuit, &inputs, start, shape)
}

/// The sent field elements of the block for `2^log` permutations: the
/// offset of each one and its pad word. Return also the number of work
/// nonces.
fn keccak_sent(log: usize) -> (Vec<(usize, usize)>, usize) {
    let layer_words = 2 * log + 3 * DENSE_ROUNDS + SLICES;
    // The nonce of the first point, then the output claim.
    let mut sent = vec![(8, 0)];
    let mut offset = 24;
    let mut nonces = 1;
    let mut word = 1;
    for layer in 0..ROUNDS {
        for coefficients in std::iter::repeat_n(2, log).chain(std::iter::repeat_n(3, DENSE_ROUNDS))
        {
            // The coefficients of a round, then the nonce of its challenge.
            for _ in 0..coefficients {
                sent.push((offset, word));
                offset += 16;
                word += 1;
            }
            offset += 8;
            nonces += 1;
        }
        for _ in 0..SLICES {
            sent.push((offset, word));
            offset += 16;
            word += 1;
        }
        // For each product: the nonce of the triple check, then two values
        // with the pads `a` and `b` of the second triple.
        let products = 1 + ROUNDS * layer_words + layer * 4 * SLICES;
        for x in 0..SLICES {
            let second = products + SLICES + 3 * x;
            sent.extend([(offset + 8, second), (offset + 24, second + 1)]);
            offset += 40;
            nonces += 1;
        }
        // The nonce of the three coordinates of x.
        offset += 8;
        nonces += 1;
    }
    // The nonce of eta and the nonce of the batch of the checks.
    (sent, nonces + 2)
}

/// EXPERIMENT (published proof size): the sent field elements of the
/// batched block, as `keccak_sent` gives them for the other form. No
/// product sends a value. The batch sends two values at the end, with the
/// pads `a_0` and `b_0`.
fn batched_sent(log: usize) -> (Vec<(usize, usize)>, usize) {
    let layer_words = 2 * log + 3 * DENSE_ROUNDS + SLICES;
    let mut sent = vec![(8, 0)];
    let mut offset = 24;
    let mut nonces = 1;
    let mut word = 1;
    for _ in 0..ROUNDS {
        for coefficients in std::iter::repeat_n(2, log).chain(std::iter::repeat_n(3, DENSE_ROUNDS))
        {
            for _ in 0..coefficients {
                sent.push((offset, word));
                offset += 16;
                word += 1;
            }
            offset += 8;
            nonces += 1;
        }
        for _ in 0..SLICES {
            sent.push((offset, word));
            offset += 16;
            word += 1;
        }
        // The nonce of the three coordinates of x.
        offset += 8;
        nonces += 1;
    }
    // The nonce of eta and the nonce of the point of the batch. Then the
    // two values of the batch. The words of the batch follow the product
    // words.
    let batch = 1 + ROUNDS * layer_words + ROUNDS * SLICES;
    sent.extend([(offset + 16, batch), (offset + 32, batch + 1)]);
    // The nonce of the batch of the checks.
    (sent, nonces + 3)
}

#[test]
fn the_batched_keccak_claim_holds_on_the_bits_and_the_pads() {
    for (count, start) in [(1, 0), (2, 5)] {
        let block = keccak_block(count, start);
        let layout = Layout::new(&block.circuit).batched();
        let log = count.next_power_of_two().ilog2() as usize;
        // The round words, 120 product words, and the batch: two free
        // words and 121 values of `C`.
        assert_eq!(layout.words(), 1 + 24 * (2 * log + 32) + 120 + 123);
        let bits = block.circuit.bits;
        block.check_honest(
            masked::reduce,
            layout,
            &[0, 211, 600, bits - 1600, bits - 1],
        );
    }
}

#[test]
fn each_sent_value_of_the_batched_keccak_gkr_has_a_pad_of_its_own() {
    let block = keccak_block(2, 0);
    let layout = Layout::new(&block.circuit).batched();
    let (sent, nonces) = batched_sent(1);
    // Each pad word masks a value, but the 120 product words and the 121
    // values of `C`.
    assert_eq!(sent.len(), layout.words() - 241);
    block.check_pads(masked::reduce, layout, &sent, nonces);
}

/// A prover that commits to a wrong product of two pads can not use it.
/// The pads are consistent but for one product word, and the prover and
/// the opening use the same pads.
#[test]
fn a_wrong_pad_product_breaks_the_batched_keccak_claim() {
    let block = keccak_block(2, 0);
    let layout = Layout::new(&block.circuit).batched();
    let honest = Block::pads(layout, 4);
    let products = 1 + 24 * (2 + 32);
    // A product word of the first layer, one of the last layer, the value
    // of `C` at 0 and its last value.
    for word in [products, products + 119, products + 122, layout.words() - 1] {
        let mut pads = honest.clone();
        pads[word] += Gf::ONE;
        let proved = block
            .run(masked::reduce, layout, Some((&block.witness, &pads)), None)
            .unwrap();
        let mut verified = block
            .run(masked::reduce, layout, None, Some(&proved.bytes))
            .unwrap();
        assert!(
            !block.holds(&mut verified, &block.witness, &pads),
            "word {word}"
        );
    }
}

#[test]
fn the_masked_keccak_claim_holds_on_the_bits_and_the_pads() {
    for (count, start) in [(1, 0), (2, 5), (5, 1)] {
        let block = keccak_block(count, start);
        let layout = Layout::new(&block.circuit);
        let log = count.next_power_of_two().ilog2() as usize;
        assert_eq!(layout.words(), 1 + 24 * (2 * log + 52));
        // Bits of an input and bits of an output.
        let bits = block.circuit.bits;
        block.check_honest(
            masked::reduce,
            layout,
            &[0, 211, 600, bits - 1600, bits - 1],
        );
    }
}

#[test]
fn a_wrong_permutation_breaks_the_masked_keccak_claim() {
    let block = keccak_block(3, 3);
    let plain = Layout::new(&block.circuit);
    // EXPERIMENT (published proof size): also in the batched form.
    for (layout, bit) in [plain, plain.batched()]
        .into_iter()
        .flat_map(|layout| [(layout, block.circuit.bits - 5), (layout, 7)])
    {
        let pads = Block::pads(layout, 3);
        let bits = block.circuit.bits;
        // A bit of the last output, and a bit of the first input.
        let mut wrong = Packed {
            words: block.witness.words.clone(),
        };
        wrong.words[(3 + bit) / 64] ^= 1 << ((3 + bit) % 64);
        // The honest prover code refuses this witness.
        assert!(block
            .run(masked::reduce, layout, Some((&wrong, &pads)), None)
            .is_none());
        for check in [Check::ClaimCommitted, Check::ClaimComputed] {
            CHECK.set(check);
            let proved = block.run(masked::reduce, layout, Some((&wrong, &pads)), None);
            CHECK.set(Check::Refuse);
            let proved = proved.expect("the prover does not check the permutations");
            let mut verified = block
                .run(masked::reduce, layout, None, Some(&proved.bytes))
                .unwrap();
            assert!(!block.holds(&mut verified, &wrong, &pads), "bit {bit}");
            // A wrong output bit with the claim of the computed output
            // gives the transcript of the correct witness. Only the
            // commitment to the wrong bit breaks the claim.
            let correct = block.holds(&mut verified, &block.witness, &pads);
            assert_eq!(
                correct,
                bit == bits - 5 && check == Check::ClaimComputed,
                "bit {bit}"
            );
        }
    }
}

#[test]
fn each_sent_value_of_the_masked_keccak_gkr_has_a_pad_of_its_own() {
    let block = keccak_block(2, 0);
    let layout = Layout::new(&block.circuit);
    let (sent, nonces) = keccak_sent(1);
    // Each pad word but the two products of each triple masks a value.
    assert_eq!(sent.len(), layout.words() - 24 * 2 * SLICES);
    block.check_pads(masked::reduce, layout, &sent, nonces);
}

#[test]
fn masked_profiles_prove_permutations_with_gates_and_rows() {
    // The statement of `keccak_and_gates_and_gf_rows_verify_together` has
    // gates and product rows. Here: permutations of separate inputs.
    for ladder in [
        "beep-mask-gkr:6-8",
        "beep-mask-pallas-compact:6-8",
        // EXPERIMENT (published proof size): the two switches.
        "beep-mask-gkr:6-8+padbatch",
        "beep-mask-pallas-compact:6-8+shortwork",
        "beep-mask-pallas-compact:6-8+shortwork+padbatch",
    ] {
        for count in [1, 6] {
            let proven = separate(count).key(ladder).unwrap();
            let bytes = proven.round_trip();
            let proof = Proof::from_bytes(&proven.key, &bytes).unwrap();
            assert!(proof.keccak.is_none() && proof.binary.is_none());
        }
    }
}

/// The prover knows a wrong output for an enforced permutation.
#[test]
fn a_wrong_output_bit_fails_in_the_verifier_of_a_masked_profile() {
    let build = |wrong: Option<usize>, ladder: &str| {
        let mut s = Statement::new();
        let mut state = sample_state(7);
        let wires = s.input_state(&state);
        let chained = s.builder.keccak_f1600(&wires).unwrap();
        keccak_f1600(&mut state);
        let mut claimed = state;
        keccak_f1600(&mut claimed);
        if let Some(bit) = wrong {
            claimed[bit / 64] ^= 1 << (bit % 64);
        }
        let output = s.input_state(&claimed);
        s.builder.keccak_f1600_enforce(&chained, &output).unwrap();
        s.publish(&chained[..128], low_word(&state));
        s.key(ladder).unwrap()
    };
    for ladder in [
        "beep-mask-gkr:6-8",
        "beep-mask-pallas:6-8",
        "beep-mask-pallas-compact:6-8+shortwork+padbatch",
    ] {
        build(None, ladder).round_trip();
        for bit in [0, 777, STATE_BITS - 1] {
            let wrong = build(Some(bit), ladder);
            // The honest prover code refuses the witness.
            assert_eq!(
                wrong.prove().err(),
                Some(KeccakGkrError::Unsatisfied.to_string())
            );
            for check in [Check::ClaimCommitted, Check::ClaimComputed] {
                // The opening of the honest prover refuses the false claim
                // on the bits and on the pads.
                assert!(wrong.prove_with(check, false).is_err());
                // An opening without this check makes a proof. The
                // verifier rejects it.
                let proof = wrong
                    .prove_with(check, true)
                    .expect("the prover checks nothing");
                assert!(!wrong.verify(&proof), "{ladder} bit {bit}");
            }
        }
    }
}

/// EXPERIMENT (review of the published proof size): the bytes of the
/// batched Keccak block for one witness fit another witness with other pad
/// words. The 120 products of this block share the pads of the five values
/// of each layer, and the two values of the batch end the bytes.
#[test]
fn review_the_bytes_of_the_batched_keccak_block_fit_another_witness() {
    let block = keccak_block(2, 0);
    let (circuit, mut inputs) = chain(2);
    for bit in [0, 77, 600, 900] {
        inputs[bit] ^= true;
    }
    let other = Block::new(circuit, &inputs, 0, block.shape);
    let layout = Layout::new(&block.circuit).batched();
    let (sent, _) = batched_sent(1);
    block.check_bytes_fit_another_witness(&other, masked::reduce, layout, &sent);
}
