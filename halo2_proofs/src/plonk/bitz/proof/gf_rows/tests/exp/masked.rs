//! EXPERIMENT (masked last proof): tests of the masked GKR of the
//! exponent rows.
//!
//! No test here shows zero knowledge. The test of the pads is a sanity
//! check: it shows that each sent value of the block has a pad of its own.

use super::{super::masked::Block, *};
use crate::plonk::bitz::{pcs::UNCHECKED_BIT_CLAIM, proof::gf_exp::masked};

/// `rows` exponent rows of some widths on a small grid.
fn exps_block(rows: u64, start: usize) -> Block {
    let mut builder = BinaryCircuitBuilder::new();
    let mut inputs = Vec::new();
    for index in 0..rows {
        let width = [86, 128, 7, 1, 93][index as usize % 5];
        let value = exponent(index, width);
        inputs.extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        let word = builder.gf_input().unwrap();
        let bits = builder.gf_bits(&word).unwrap();
        builder
            .gf_exp([G, sample(5)][index as usize % 2], &bits[..width])
            .unwrap();
    }
    let circuit = builder.build();
    assert_eq!(circuit.gf_exp_count(), rows as usize);
    Block::new(circuit, &inputs, start, Shape::new(8, 3).unwrap())
}

/// The sent field elements of the block for `2^log` rows: the offset of
/// each one and its pad word. Return also the number of work nonces.
fn exps_sent(log: usize) -> (Vec<(usize, usize)>, usize) {
    let rounds: usize = (0..7).map(|depth| 2 * (log + depth)).sum();
    // The nonce of tau, then the root.
    let mut offset = if log == 0 { 0 } else { 8 };
    let mut nonces = usize::from(log != 0);
    let mut sent = vec![(offset, 0)];
    offset += 16;
    let mut word = 1;
    for depth in 0..7 {
        for _ in 0..log + depth {
            // Two coefficients, then the nonce of the challenge.
            sent.extend([(offset, word), (offset + 16, word + 1)]);
            offset += 40;
            word += 2;
            nonces += 1;
        }
        // The two values of the layer below have the pads `a` and `b`.
        // After the nonce of the triple check, `d` and `e` have the pads
        // of the second triple. Then the nonce of the new coordinate.
        let triple = 1 + rounds + 6 * depth;
        sent.extend([
            (offset, triple),
            (offset + 16, triple + 1),
            (offset + 40, triple + 3),
            (offset + 56, triple + 4),
        ]);
        offset += 80;
        nonces += 2;
    }
    // The nonce of eta and the nonce of the batch of the checks.
    (sent, nonces + 2)
}

#[test]
fn the_masked_exponent_claim_holds_on_the_bits_and_the_pads() {
    for (rows, start) in [(1, 0), (2, 3), (5, 100)] {
        let block = exps_block(rows, start);
        let layout = masked::layout(&block.circuit);
        let log = (rows as usize).next_power_of_two().ilog2() as usize;
        assert_eq!(layout.words(), 85 + 14 * log);
        // Bits of an exponent and bits of a power.
        block.check_honest(masked::reduce, layout, &[0, 5, 85, 128, 130, 255]);
    }
}

/// EXPERIMENT (published proof size): the batched form of the seven products.
#[test]
fn the_batched_exponent_claim_holds_on_the_bits_and_the_pads() {
    for (rows, start) in [(1, 0), (5, 100)] {
        let block = exps_block(rows, start);
        let layout = masked::layout(&block.circuit).batched();
        let log = (rows as usize).next_power_of_two().ilog2() as usize;
        // The round words, seven triples, and the batch: two free words
        // and eight values of `C`.
        assert_eq!(layout.words(), 43 + 14 * log + 21 + 10);
        block.check_honest(masked::reduce, layout, &[0, 5, 85, 128, 130, 255]);
    }
}

#[test]
fn a_wrong_power_breaks_the_masked_exponent_claim() {
    let block = exps_block(5, 3);
    let layout = masked::layout(&block.circuit);
    let pads = Block::pads(layout, 3);
    // Bit 130 is a bit of the first power. Bit 5 is a bit of its
    // exponent. Bit 300 is a bit of the second exponent.
    for bit in [130, 5, 300] {
        let mut wrong = Packed {
            words: block.witness.words.clone(),
        };
        wrong.words[(3 + bit) / 64] ^= 1 << ((3 + bit) % 64);
        let proved = block
            .run(masked::reduce, layout, Some((&wrong, &pads)), None)
            .unwrap();
        let mut verified = block
            .run(masked::reduce, layout, None, Some(&proved.bytes))
            .unwrap();
        assert!(!block.holds(&mut verified, &wrong, &pads), "bit {bit}");
        // The prover reads the exponent bits only. A wrong power gives the
        // transcript of the correct witness, and the commitment to the
        // wrong power breaks the claim. A wrong exponent bit gives a
        // transcript that no witness satisfies here.
        let correct = block.holds(&mut verified, &block.witness, &pads);
        assert_eq!(correct, bit == 130, "bit {bit}");
    }
}

#[test]
fn each_sent_value_of_the_masked_exponent_rows_has_a_pad_of_its_own() {
    for rows in [1, 5] {
        let block = exps_block(rows, 0);
        let layout = masked::layout(&block.circuit);
        let log = (rows as usize).next_power_of_two().ilog2() as usize;
        let (sent, nonces) = exps_sent(log);
        // Each pad word but the two products of each layer masks a value.
        assert_eq!(sent.len(), layout.words() - 2 * 7);
        block.check_pads(masked::reduce, layout, &sent, nonces);
    }
}

#[test]
fn masked_profiles_prove_exponent_rows_with_gates_and_product_rows() {
    for ladder in [
        "beep-mask-gkr:6-8",
        "beep-mask-pallas-compact:6-8",
        // EXPERIMENT (published proof size): the two switches.
        "beep-mask-pallas-compact:6-8+shortwork+padbatch",
    ] {
        let proven = mixed_powers(50).key(ladder).unwrap();
        assert!(!proven.key.has_gf_exps() && !proven.key.has_gf_rows());
        let bytes = proven.round_trip();
        let proof = Proof::from_bytes(&proven.key, &bytes).unwrap();
        assert!(proof.gf_exps.is_none() && proof.gf_rows.is_none());
        powers(100, G).key(ladder).unwrap().round_trip();
    }
}

/// The prover knows a wrong power `c` for the row `c = g^e`.
#[test]
fn a_wrong_power_fails_in_the_verifier_of_a_masked_profile() {
    let build = |error: u128, ladder: &str| {
        let mut s = Statement::new();
        let mut last = None;
        for index in 0..5u64 {
            let e = exponent(index, 86);
            let bits = s.exponent_bits(e, 86);
            let wrong = if index == 3 { error } else { 0 };
            let c = s.input(power(G, e) ^ wrong);
            s.builder.gf_exp_enforce(G, &bits, &c).unwrap();
            last = Some((c, power(G, e) ^ wrong));
        }
        let (word, value) = last.unwrap();
        s.publish(&word, value);
        s.key(ladder).unwrap()
    };
    for ladder in ["beep-mask-gkr:6-8", "beep-mask-pallas:6-8"] {
        build(0, ladder).round_trip();
        for error in [1, 1 << 127, sample(33)] {
            let wrong = build(error, ladder);
            assert_eq!(
                wrong.prove().err(),
                Some(GfExpError::Unsatisfied.to_string())
            );
            UNCHECKED_EXP_PROVER.set(true);
            // The opening of the honest prover refuses the false claim on
            // the bits. A second hook turns this check off.
            assert!(wrong.prove().is_err());
            UNCHECKED_BIT_CLAIM.set(true);
            let proof = wrong.prove();
            UNCHECKED_BIT_CLAIM.set(false);
            UNCHECKED_EXP_PROVER.set(false);
            let proof = proof.expect("the prover does not check the rows");
            assert!(!wrong.verify(&proof), "{ladder} error {error:#x}");
        }
    }
}

/// EXPERIMENT (review of the published proof size): the sent field
/// elements of the batched block of the exponent rows, as `exps_sent`
/// gives them for the other form. A layer sends its two values and no
/// value for its product. The batch sends two values at the end, with the
/// pads `a_0` and `b_0`.
fn review_batched_exps_sent(log: usize) -> (Vec<(usize, usize)>, usize) {
    let rounds: usize = (0..7).map(|depth| 2 * (log + depth)).sum();
    let mut offset = if log == 0 { 0 } else { 8 };
    let mut nonces = usize::from(log != 0);
    let mut sent = vec![(offset, 0)];
    offset += 16;
    let mut word = 1;
    for depth in 0..7 {
        for _ in 0..log + depth {
            sent.extend([(offset, word), (offset + 16, word + 1)]);
            offset += 40;
            word += 2;
            nonces += 1;
        }
        // The two values of the layer below, then the nonce of the new
        // coordinate.
        let triple = 1 + rounds + 3 * depth;
        sent.extend([(offset, triple), (offset + 16, triple + 1)]);
        offset += 40;
        nonces += 1;
    }
    // The nonce of eta and the nonce of the point of the batch. Then the
    // two values of the batch, and the nonce of the batch of the checks.
    let batch = 1 + rounds + 3 * 7;
    sent.extend([(offset + 16, batch), (offset + 32, batch + 1)]);
    (sent, nonces + 3)
}

/// EXPERIMENT (review of the published proof size): the batched block of
/// the exponent rows had no test of its pads. Each sent value has a pad
/// word that enters it first.
#[test]
fn review_each_sent_value_of_the_batched_exponent_rows_has_a_pad_of_its_own() {
    let block = exps_block(5, 0);
    let layout = masked::layout(&block.circuit).batched();
    let (sent, nonces) = review_batched_exps_sent(3);
    // Each pad word masks a value, but the 7 product words and the 8
    // values of `C`.
    assert_eq!(sent.len(), layout.words() - 15);
    block.check_pads(masked::reduce, layout, &sent, nonces);
}

/// EXPERIMENT (review of the published proof size): the bytes of the
/// batched block of the exponent rows for one witness fit another witness
/// with other pad words. The seven products of this block are the products
/// of its layers (`State::product`).
#[test]
fn review_the_bytes_of_the_batched_exponent_block_fit_another_witness() {
    let block = exps_block(5, 100);
    // The same circuit with other exponents.
    let inputs: Vec<_> = (0..5u64)
        .flat_map(|index| {
            let width = [86, 128, 7, 1, 93][index as usize % 5];
            let value = exponent(index + 500, width);
            (0..WORD_BITS).map(move |i| (value >> i) & 1 != 0)
        })
        .collect();
    let other = Block::new(block.circuit.clone(), &inputs, 100, block.shape);
    let layout = masked::layout(&block.circuit).batched();
    let (sent, _) = review_batched_exps_sent(3);
    block.check_bytes_fit_another_witness(&other, masked::reduce, layout, &sent);
}
