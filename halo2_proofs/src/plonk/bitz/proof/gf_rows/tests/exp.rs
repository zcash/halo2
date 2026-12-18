//! EXPERIMENT (exponent rows): tests of the rows `c = g^e`, alone, with
//! bit gates and product rows, and with the core and settle split.

use super::*;
use crate::plonk::bitz::{
    proof::gf_exp::{GfExpError, GfExpProof, UNCHECKED_PROVER as UNCHECKED_EXP_PROVER},
    BinaryWire, DeferError, FoldInput, FoldProof, GfRowError,
};

/// EXPERIMENT (masked last proof): tests of the masked exponent rows.
mod masked;

/// The generator of the lift: the element X.
const G: u128 = 2;

fn power(base: u128, exponent: u128) -> u128 {
    Gf::from_bits(base).pow(exponent).bits()
}

/// An exponent of `width` bits for each index.
fn exponent(index: u64, width: usize) -> u128 {
    sample(1000 + index) >> (WORD_BITS - width)
}

impl Statement {
    /// An input word with the value `value`, and its low `width` wires.
    fn exponent_bits(&mut self, value: u128, width: usize) -> Vec<BinaryWire> {
        let word = self.input(value);
        self.builder.gf_bits(&word).unwrap()[..width].to_vec()
    }
}

/// `rows` exponent rows with the widths of the lift (86, 93 and 128
/// bits) and some short ones. The product of all powers is public.
fn powers(rows: usize, base: u128) -> Statement {
    let mut s = Statement::new();
    let mut all: Option<GfWord> = None;
    let mut value = 1;
    for index in 0..rows as u64 {
        let width = [86, 93, 128, 1, 7, 64][index as usize % 6];
        let e = exponent(index, width);
        let bits = s.exponent_bits(e, width);
        let word = s.builder.gf_exp(base, &bits).unwrap();
        value = gf128_mul(value, power(base, e));
        all = Some(match all {
            None => word,
            Some(all) => s.builder.gf_mul(&(&all).into(), &(&word).into()).unwrap(),
        });
    }
    s.publish(&all.unwrap(), value);
    s
}

#[test]
fn the_identity_of_the_leaves() {
    // g^e is the product of `1 + e_i (g^(2^i) + 1)` over the bits.
    for (base, e) in [
        (G, sample(7)),
        (sample(8), sample(9)),
        (G, 0),
        (G, u128::MAX),
    ] {
        let mut square = Gf::from_bits(base);
        let mut product = Gf::ONE;
        for i in 0..WORD_BITS {
            let bit = Gf::from_bits(e >> i & 1);
            product *= Gf::ONE + bit * (square + Gf::ONE);
            square = square * square;
        }
        assert_eq!(product.bits(), power(base, e));
    }
}

#[test]
fn the_builder_checks_an_exponent_row() {
    let mut builder = BinaryCircuitBuilder::new();
    let word = builder.gf_input().unwrap();
    let bits = builder.gf_bits(&word).unwrap();
    assert_eq!(
        builder.gf_exp(G, &[]).err(),
        Some(GfRowError::ExponentWidth)
    );
    let wide = [&bits[..], &bits[..1]].concat();
    assert_eq!(
        builder.gf_exp(G, &wide).err(),
        Some(GfRowError::ExponentWidth)
    );
    let form = bits[0].clone().xor(&bits[1]).unwrap();
    assert_eq!(builder.gf_exp(G, &[form]).err(), Some(GfRowError::NotASlot));
    let mut foreign = BinaryCircuitBuilder::new();
    let foreign_word = foreign.gf_input().unwrap();
    assert_eq!(
        builder.gf_exp_enforce(G, &bits[..3], &foreign_word).err(),
        Some(GfRowError::ForeignWire)
    );
    // The bits of an exponent can be in any place and in any order.
    let mixed = [bits[5].clone(), bits[2].clone(), bits[90].clone()];
    let out = builder.gf_exp(G, &mixed).unwrap();
    let start = builder
        .wire_index(&builder.gf_bits(&out).unwrap()[0])
        .unwrap();
    let circuit = builder.build();
    assert_eq!(circuit.gf_exp_count(), 1);
    let x = sample(3);
    let inputs: Vec<_> = (0..WORD_BITS).map(|i| x >> i & 1 != 0).collect();
    let evaluated = circuit.evaluate(&inputs).unwrap();
    assert!(circuit.gf_exps_satisfied(&evaluated));
    let e = (x >> 5 & 1) | (x >> 2 & 1) << 1 | (x >> 90 & 1) << 2;
    let value = (0..WORD_BITS).fold(0u128, |v, i| v | (u128::from(evaluated[start + i]) << i));
    assert_eq!(value, power(G, e));
}

#[test]
fn exponent_rows_verify() {
    for (rows, base) in [(1, G), (2, G), (5, sample(77)), (100, G)] {
        let proven = powers(rows, base).key("beep:6-8").unwrap();
        assert_eq!(proven.key.gf_exp_count(), rows);
        let bytes = proven.round_trip();
        // The proof holds the GKR: 32 bytes, 40 for each layer and for
        // each round.
        let log = rows.next_power_of_two().ilog2() as usize;
        let proof = Proof::from_bytes(&proven.key, &bytes).unwrap();
        let mut gkr = Vec::new();
        proof.gf_exps.as_ref().unwrap().write(&mut gkr);
        assert_eq!(gkr.len(), 32 + 40 * (7 * log + 28));
    }
}

#[test]
fn rows_with_two_bases_verify() {
    let mut s = Statement::new();
    let other = sample(55);
    let (e, f) = (exponent(1, 128), exponent(2, 86));
    let e_bits = s.exponent_bits(e, 128);
    let f_bits = s.exponent_bits(f, 86);
    let a = s.builder.gf_exp(G, &e_bits).unwrap();
    let b = s.builder.gf_exp(other, &f_bits).unwrap();
    let c = s.builder.gf_exp(other, &e_bits).unwrap();
    s.publish(&a, power(G, e));
    s.publish(&b, power(other, f));
    s.publish(&c, power(other, e));
    s.key("beep:6-8").unwrap().round_trip();
}

/// A wrong word `c` in `c = g^e`. The honest prover refuses. A prover
/// without its check makes a proof, and the verifier rejects it.
#[test]
fn a_wrong_power_fails_in_the_verifier() {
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
    for ladder in ["beep:6-8", "beep:6-8+defer"] {
        let honest = build(0, ladder);
        honest.round_trip();
        for error in [1, 1 << 77, 1 << 127, sample(33)] {
            let wrong = build(error, ladder);
            assert_eq!(
                wrong.prove().err(),
                Some(GfExpError::Unsatisfied.to_string())
            );
            UNCHECKED_EXP_PROVER.set(true);
            let proof = wrong.prove();
            UNCHECKED_EXP_PROVER.set(false);
            let proof = proof.expect("the prover does not check the rows");
            assert!(!wrong.verify(&proof), "error {error:#x}");
            let decoded = Proof::from_bytes(&wrong.key, &proof.to_bytes()).unwrap();
            assert!(!wrong.verify(&decoded));
        }
        // The unchecked prover gives a valid proof for a correct witness.
        UNCHECKED_EXP_PROVER.set(true);
        let proof = honest.prove();
        UNCHECKED_EXP_PROVER.set(false);
        assert!(honest.verify(&proof.unwrap()));
    }
}

/// Exponent rows, AND gates and product rows on the same bits.
/// - The exponent of a row is the output of gates.
/// - A product row reads the power.
/// - The exponent of the next row is the low bits of that product.
fn mixed_powers(seed: u64) -> Statement {
    let mut s = Statement::new();
    let (x, y) = (sample(seed), sample(seed + 1));
    let a = s.input(x);
    let b = s.input(y);
    let a_bits = s.builder.gf_bits(&a).unwrap();
    let b_bits = s.builder.gf_bits(&b).unwrap();
    let masked: Vec<_> = a_bits
        .iter()
        .zip(&b_bits)
        .map(|(left, right)| s.builder.and(left, right).unwrap())
        .collect();
    let first = s.builder.gf_exp(G, &masked[..97]).unwrap();
    let first_value = power(G, (x & y) & ((1 << 97) - 1));
    let product = s.builder.gf_mul(&(&first).into(), &(&a).into()).unwrap();
    let product_value = gf128_mul(first_value, x);
    let product_bits = s.builder.gf_bits(&product).unwrap();
    let second = s.builder.gf_exp(G, &product_bits[..86]).unwrap();
    let second_value = power(G, product_value & ((1 << 86) - 1));
    // A gate after the last row reads the last power.
    let second_bits = s.builder.gf_bits(&second).unwrap();
    let gates: Vec<_> = second_bits
        .iter()
        .zip(&a_bits)
        .map(|(left, right)| s.builder.and(left, right).unwrap())
        .collect();
    let gates = s.builder.gf_word(&gates).unwrap();
    let last = s.builder.gf_mul(&(&gates).into(), &(&b).into()).unwrap();
    s.publish(&last, gf128_mul(second_value & x, y));
    s.publish(&second, second_value);
    s
}

#[test]
fn exponent_rows_gates_and_product_rows_verify_together() {
    for ladder in ["beep:6-8", "beep:6-8+defer"] {
        let proven = mixed_powers(11).key(ladder).unwrap();
        assert!(proven.key.has_gf_rows() && proven.key.has_gf_exps());
        assert_eq!(proven.key.relation.binary.and_gate_count(), 256);
        proven.round_trip();
    }
}

#[test]
fn a_circuit_with_no_exponent_row_has_no_exponent_proof() {
    let (statement, _) = chain(20, 10);
    let digest = {
        let (statement, _) = chain(20, 10);
        statement.key("beep:6-8").unwrap().key.circuit_digest()
    };
    let (mut with_row, _) = chain(20, 10);
    let bits = with_row.exponent_bits(5, 3);
    with_row.builder.gf_exp(G, &bits).unwrap();
    let with_row = with_row.key("beep:6-8").unwrap();
    assert_ne!(with_row.key.circuit_digest(), digest);
    let proven = statement.key("beep:6-8").unwrap();
    assert_eq!(proven.key.circuit_digest(), digest);
    assert!(!proven.key.has_gf_exps());
    assert!(proven.prove().unwrap().gf_exps.is_none());
    assert!(with_row.prove().unwrap().gf_exps.is_some());
}

#[test]
fn masked_profiles_prove_exponent_rows() {
    // Exponent rows alone: no product row.
    let powers = |rows: u64, base: u128| {
        let mut s = Statement::new();
        for index in 0..rows {
            let e = exponent(index, 86);
            let bits = s.exponent_bits(e, 86);
            let word = s.builder.gf_exp(base, &bits).unwrap();
            s.publish(&word, power(base, e));
        }
        s
    };
    for ladder in ["beep-mask:6-8", "beep-mask-binary:6-8"] {
        powers(3, G).key(ladder).unwrap().round_trip();
    }
    // EXPERIMENT (masked last proof): a profile that masks the gates has
    // a masked GKR of the exponent rows. More tests are in `exp/masked.rs`.
    for ladder in super::masked::LADDERS {
        let proven = powers(3, G).key(ladder).unwrap();
        assert!(!proven.key.has_gf_exps(), "{ladder}");
        proven.round_trip();
    }
}

/// A changed message of the GKR fails.
#[test]
fn a_changed_exponent_proof_fails() {
    let proven = powers(9, G).key("beep:6-8").unwrap();
    let change = |edit: fn(&mut GfExpProof)| {
        let mut proof = proven.prove().unwrap();
        edit(proof.gf_exps.as_mut().unwrap());
        proven.verify(&proof)
    };
    assert!(change(|_| ()));
    assert!(!change(|proof| proof.root += Gf::ONE));
    assert!(!change(|proof| proof.layers[0].values[0] += Gf::ONE));
    assert!(!change(|proof| proof.layers[6].values[1] += Gf::ONE));
    assert!(!change(
        |proof| proof.layers[3].rounds[2].coefficients[1] += Gf::ONE
    ));
    assert!(!change(
        |proof| proof.layers[6].rounds[9].coefficients[0] += Gf::ONE
    ));
    assert!(!change(|proof| proof.layers.truncate(6)));
    assert!(!change(|proof| proof.layers[2].rounds.truncate(3)));
    // Scale the two values of a layer: their product does not change.
    assert!(!change(|proof| {
        let scale = Gf::from_bits(2);
        proof.layers[4].values[0] *= scale;
        proof.layers[4].values[1] *= scale.inverse();
    }));
}

/// The prover commits to a witness with one changed bit of an exponent or
/// of a power. The GKR uses the correct witness, so only the linear claim
/// on the committed bits can catch the change.
#[test]
fn a_changed_bit_of_an_exponent_row_fails_in_the_verifier() {
    let mut s = Statement::new();
    let small = s.input(9);
    s.publish(&small, 9);
    // The words after this padding are outside the blocks of the lift.
    for index in 0..200 {
        s.input(sample(index));
    }
    let mut slots = Vec::new();
    let mut unused = 0;
    for index in 0..6u64 {
        let e = exponent(index, 128);
        let word = s.input(e);
        let bits = s.builder.gf_bits(&word).unwrap();
        let power = s.builder.gf_exp(G, &bits[..86]).unwrap();
        slots.push(s.slot(&word) + [0, 85, 41][index as usize % 3]);
        slots.push(s.slot(&power) + [0, 127, 64][index as usize % 3]);
        // Bit 100 of the input word is not a bit of the exponent.
        unused = s.slot(&word) + 100;
    }
    // The slot of the public cell is after the last binary bit.
    for index in 0..200 {
        s.input(sample(index));
    }
    let proven = s.key("beep:6-8").unwrap();
    let start = proven.key.relation.binary_start;
    // The Pallas lift does not read these bits. Only the bit claim covers them.
    let lift = proven
        .key
        .sparse
        .as_ref()
        .expect("the sparse lift is active");
    for &bit in slots.iter().chain([&unused]) {
        assert!(lift.compact_bit(start + bit).is_none(), "bit {bit}");
    }
    let prove = |bit: usize, unchecked: bool| {
        CHANGED_BIT.set(Some(start + bit));
        UNCHECKED_BIT_CLAIM.set(unchecked);
        let proof = proven.prove();
        UNCHECKED_BIT_CLAIM.set(false);
        CHANGED_BIT.set(None);
        proof
    };
    for bit in slots {
        assert!(prove(bit, false).is_err());
        let proof = prove(bit, true).expect("the prover does not check the claim");
        assert!(!proven.verify(&proof), "bit {bit}");
    }
    let proof = prove(unused, false).unwrap();
    assert!(proven.verify(&proof));
}

/// The core runs the rounds of the GKR. Settle computes the weights.
#[test]
fn core_and_settle_for_exponent_rows() {
    for ladder in [
        "beep:6-8+defer",
        "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp",
    ] {
        for proven in [powers(20, G), mixed_powers(5)] {
            let proven = proven.key(ladder).unwrap();
            let key = &proven.key;
            assert!(key.defers() && key.has_gf_exps());
            let bytes = proven.round_trip();
            let proof = Proof::from_bytes(key, &bytes).unwrap();
            let instance = [proven.instance.as_slice()];
            let claims = key.verify_core(&instance, &proof).unwrap();
            assert!(key.settle(&claims));
            if !key.defers_pallas() {
                assert!(key.verify_inner(&instance, &proof).is_some());
            }
            // The claims as plain values need the point of the exponent rows.
            let values = claims.values().unwrap();
            let exps = claims.exp_values().unwrap();
            let log = key.gf_exp_count().next_power_of_two().ilog2() as usize;
            assert_eq!((exps.tau.len(), exps.leaf.len()), (log, log + 7));
            let plain = || match claims.row_values() {
                Some(rows) => key.claims_from_values_with_rows(&values, &rows),
                None => key.claims_from_values(&values),
            };
            assert!(key.settle(&plain().with_exp_values(&exps)));
            assert!(!key.settle(&plain()));
            for change in 0..3 {
                let mut other = exps.clone();
                match change {
                    0 => other.tau[0] ^= 1,
                    1 => *other.leaf.last_mut().unwrap() ^= 1 << 100,
                    _ => other.eta ^= 2,
                }
                assert!(!key.settle(&plain().with_exp_values(&other)), "{change}");
            }
            // A changed message of the GKR fails in the core.
            let mut changed = Proof::from_bytes(key, &bytes).unwrap();
            changed.gf_exps.as_mut().unwrap().layers[5].values[0] += Gf::ONE;
            assert_eq!(
                key.verify_core(&instance, &changed).err(),
                Some(DeferError::Rejected)
            );
            // EXPERIMENT (SHA3 line): the fold takes the claim of the
            // exponent rows. The claim of the fold settles, and the check
            // of the fold gives the same claim.
            let inputs = [(&claims).into(), (&claims).into()];
            let (fold_proof, folded) = key.fold(&inputs).unwrap();
            assert!(key.settle_folded(&folded));
            let checked = key.check_fold(&inputs, &fold_proof).unwrap();
            assert_eq!(checked.values(), folded.values());
            assert!(checked.values().exps.is_some());
            // A changed point of the exponent rows does not settle.
            let mut wrong = folded.values();
            wrong.exps.as_mut().unwrap().leaf[0] ^= 1;
            assert!(!key.settle_folded(&key.folded_claim_from_values(&wrong)));
            let mut wrong = folded.values();
            wrong.exps.as_mut().unwrap().eta ^= 1;
            assert!(!key.settle_folded(&key.folded_claim_from_values(&wrong)));
            // A fold of a folded claim and a claim of a proof.
            let chain = [FoldInput::Folded(&folded), (&claims).into()];
            let (chain_proof, chained) = key.fold(&chain).unwrap();
            assert!(key.settle_folded(&chained));
            assert_eq!(
                key.check_fold(&chain, &chain_proof).unwrap().values(),
                chained.values()
            );
            // Each seventh byte of the fold proof changed: the check
            // rejects it or gives a claim that does not settle. The last
            // two bytes are a work nonce.
            let bytes_of_fold = fold_proof.as_bytes().to_vec();
            for at in (0..bytes_of_fold.len() - 2).step_by(7) {
                let mut changed = bytes_of_fold.clone();
                changed[at] ^= 1;
                let accepted = key
                    .check_fold(&inputs, &FoldProof::from_bytes(changed))
                    .is_ok_and(|claim| key.settle_folded(&claim));
                assert!(!accepted, "byte {at} of the fold proof");
            }
            // EXPERIMENT (random start claim): a true claim at a random point.
            crate::plonk::bitz::proof::deferred::start_claim::check_start_claim(key, &claims);
            // A claim without the point of the exponent rows is refused.
            let without = plain();
            assert_eq!(
                key.fold(&[(&without).into()]).err(),
                Some(DeferError::ExponentRows)
            );
        }
    }
}

/// EXPERIMENT (in-place cells): a key where each bound cell reads its
/// bound bits in place. The proof verifies, a wrong public word fails, and
/// the witness has no second copy of the bound words.
#[test]
fn a_key_with_cells_in_place_proves_and_verifies() {
    let build = |in_place: bool| {
        let s = mixed_powers(21);
        let instance: Vec<_> = s.public.iter().map(|&word| Fp::from_u128(word)).collect();
        let cells = Cells(instance.clone());
        let binary = s.builder.build();
        let circuit = cells.without_witnesses();
        let key = if in_place {
            Key::from_circuit_with_cells_in_place(
                4,
                &circuit,
                b"GF rows test",
                None,
                binary,
                false,
                profile("beep:6-8"),
            )
        } else {
            Key::from_circuit_with_binary(
                4,
                &circuit,
                b"GF rows test",
                None,
                binary,
                profile("beep:6-8"),
            )
        }
        .unwrap();
        Proven {
            key,
            cells,
            instance,
            inputs: s.inputs,
        }
    };
    let copy = build(false);
    let in_place = build(true);
    assert_eq!(copy.key.cells_in_place(), None);
    assert_eq!(in_place.key.cells_in_place(), Some(2));
    assert_ne!(copy.key.circuit_digest(), in_place.key.circuit_digest());
    // Two public words of 128 bits have no slot in the Pallas region.
    assert_eq!(
        copy.key.relation.bits,
        in_place.key.relation.bits + 2 * WORD_BITS
    );
    assert_eq!(in_place.key.relation.binary_start, 0);
    copy.round_trip();
    in_place.round_trip();
    // A proof of one mode does not verify with the key of the other mode.
    let proof = in_place.prove().unwrap().to_bytes();
    assert!(Proof::from_bytes(&copy.key, &proof).is_none_or(|proof| !copy.verify(&proof)));
}
