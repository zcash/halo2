//! EXPERIMENT (Keccak claims): tests of the core and settle split, and of
//! the fold, for a circuit with Keccak permutations.

use super::*;
use crate::plonk::bitz::{
    proof::{binary_sumcheck::deferred::GateClaim, keccak::deferred::KeccakPoint},
    DeferError, FoldInput, FoldProof,
};

/// The ladders of the split that the tests run.
const LADDERS: [&str; 3] = [
    "beep:6-8+defer",
    "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3",
    "beep:6-8+defer+deferp+lift7+rtx",
];

/// Three permutations, AND gates and a product row that read one another.
/// The GKR pads the three permutations to four. `seed` selects the witness.
fn mixed(seed: u64) -> Statement {
    let mut s = Statement::new();
    let state = sample_state(seed);
    let wires = s.input_state(&state);
    let mut expected = state;
    let first = s.builder.keccak_f1600(&wires).unwrap();
    keccak_f1600(&mut expected);
    // AND gates read the output. A product row reads the gates.
    let gates: Vec<_> = (0..128)
        .map(|i| s.builder.and(&first[i], &first[128 + i]).unwrap())
        .collect();
    let gate_word =
        u128::from(expected[0] & expected[2]) | (u128::from(expected[1] & expected[3]) << 64);
    let a = s.builder.gf_word(&gates).unwrap();
    let b = s.builder.gf_word(&first[256..384]).unwrap();
    let product = s
        .builder
        .gf_mul_add(&(&a).into(), &(&b).into(), &GfLinear::constant(9))
        .unwrap();
    let b_value = u128::from(expected[4]) | (u128::from(expected[5]) << 64);
    let product_value = gf128_mul(gate_word, b_value) ^ 9;
    // The next permutation reads the output, the product and constants.
    let product_bits = s.builder.gf_bits(&product).unwrap();
    let mut next = first.clone();
    for (bit, wire) in product_bits.iter().enumerate() {
        next[bit] = next[bit].clone().xor(wire).unwrap();
    }
    for wire in &mut next[64 * 20..64 * 21] {
        *wire = BinaryWire::constant(true);
    }
    let second = s.builder.keccak_f1600(&next).unwrap();
    expected[0] ^= product_value as u64;
    expected[1] ^= (product_value >> 64) as u64;
    expected[20] = u64::MAX;
    keccak_f1600(&mut expected);
    // The output of a permutation is the input of the next one.
    let third = s.builder.keccak_f1600(&second).unwrap();
    keccak_f1600(&mut expected);
    s.publish(&third[..128], low_word(&expected));
    s
}

/// Five permutations of separate inputs, with no gate and no product row.
/// The GKR pads them to eight. `seed` selects the witness.
fn plain(seed: u64) -> Statement {
    let mut s = Statement::new();
    for index in 0..5 {
        let mut state = sample_state(seed + index);
        let wires = s.input_state(&state);
        let output = s.builder.keccak_f1600(&wires).unwrap();
        keccak_f1600(&mut state);
        if index % 3 == 0 {
            s.publish(&output[..128], low_word(&state));
        }
    }
    s
}

fn split(proven: &Proven, proof: &Proof) -> bool {
    proven
        .key
        .verify_core(&[&proven.instance], proof)
        .is_ok_and(|claims| proven.key.settle(&claims))
}

/// The core and settle accept an honest proof and reject each change.
fn check_split(proven: &Proven) {
    let key = &proven.key;
    assert!(key.defers() && key.has_keccak());
    let bytes = proven.round_trip();
    let proof = Proof::from_bytes(key, &bytes).unwrap();
    let instance = [proven.instance.as_slice()];
    let claims = key.verify_core(&instance, &proof).unwrap();
    assert!(key.settle(&claims));
    // `verify_inner` is the verifier that computes each weight itself. The
    // split must agree with it. With the switch `deferp` it does not read
    // the same transcript.
    let reference = |proof: &Proof| {
        (!key.defers_pallas()).then(|| key.verify_inner(&instance, proof).is_some())
    };
    assert_ne!(reference(&proof), Some(false));
    // The claims as plain values: a key with permutations needs the
    // Keccak point.
    let values = claims.values().unwrap();
    let keccak = claims.keccak_values().unwrap();
    assert_eq!(keccak.layers.len(), ROUNDS - 1);
    let plain = |keccak: &_| {
        let claims = match claims.row_values() {
            Some(rows) => key.claims_from_values_with_rows(&values, &rows),
            None => key.claims_from_values(&values),
        };
        key.claims_with_keccak(claims, keccak)
    };
    assert!(key.settle(&plain(&keccak)));
    let mut other = keccak.clone();
    other.layers[11].value ^= 1;
    assert!(!key.settle(&plain(&other)));
    // The core checks the public values.
    let mut wrong = proven.instance.clone();
    wrong[0] += Fp::one();
    assert_eq!(
        key.verify_core(&[&wrong], &proof).unwrap_err(),
        DeferError::Rejected
    );
    // Each false value and each changed coordinate fails in settle.
    fn point(claim: &mut GateClaim) -> &mut KeccakPoint {
        claim.keccak.as_mut().unwrap()
    }
    let edits: [fn(&mut GateClaim); 16] = [
        |claim| claim.value += Gf::ONE,
        |claim| claim.constant += Gf::ONE,
        |claim| point(claim).eta += Gf::ONE,
        |claim| point(claim).output[0][0] += Gf::ONE,
        |claim| point(claim).output[1][3] += Gf::ONE,
        |claim| point(claim).input[0][0] += Gf::ONE,
        |claim| point(claim).input[1][11] += Gf::ONE,
        |claim| point(claim).layers[0].value += Gf::ONE,
        |claim| point(claim).layers[22].value += Gf::ONE,
        |claim| point(claim).layers[5].lanes[2] += Gf::ONE,
        |claim| point(claim).layers[7].dense[0] += Gf::ONE,
        |claim| point(claim).layers[7].point[1] += Gf::ONE,
        |claim| point(claim).layers[3].round = Some(3),
        // A claim that leaves out an equation, or the whole point.
        |claim| drop(point(claim).layers.pop()),
        |claim| drop(point(claim).layers.remove(4)),
        |claim| claim.keccak = None,
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut claims = key.verify_core(&instance, &proof).unwrap();
        edit(claims.gate_claim_mut());
        assert!(!key.settle(&claims), "edit {index}");
    }
    // A false constant in the proof bytes fails in the core or in settle.
    let mut changed = Proof::from_bytes(key, &bytes).unwrap();
    let binary = changed.binary.as_mut().unwrap();
    binary.set_constant(binary.constant() + Gf::ONE);
    assert!(!key.verify(&instance, &changed));
    assert!(!split(proven, &changed));
    // A changed message of the Keccak proof fails: the output claim, a
    // round of the last layer, a round and a value of a lower layer, a
    // nonce, the last value.
    let length = proof.keccak.as_ref().unwrap().bytes.len();
    for at in [2, 20, 40, length / 3, length / 2, length - 30, length - 3] {
        let mut changed = Proof::from_bytes(key, &bytes).unwrap();
        changed.keccak.as_mut().unwrap().bytes[at] ^= 4;
        assert!(!key.verify(&instance, &changed), "byte {at}");
        assert!(!split(proven, &changed), "byte {at}");
        assert_ne!(reference(&changed), Some(true), "byte {at}");
    }
}

#[test]
fn core_and_settle_for_keccak_permutations() {
    for ladder in LADDERS {
        // Permutations alone: no bit gate and no product row. Five
        // permutations give three pad permutations.
        let proven = plain(100).key(ladder).unwrap();
        assert!(proven.key.relation.binary.gates.is_empty());
        check_split(&proven);
        // Permutations, AND gates and a product row.
        let proven = mixed(21).key(ladder).unwrap();
        assert!(proven.key.has_gf_rows());
        check_split(&proven);
        let proof = proven.prove().unwrap();
        let claims = proven.key.verify_core(&[&proven.instance], &proof).unwrap();
        // The constants of the permutations are in the claim.
        assert_ne!(claims.gate_claim().constant, Gf::ZERO);
        assert_eq!(
            claims.field_elements()
                - claims
                    .gate_claim()
                    .keccak
                    .as_ref()
                    .unwrap()
                    .field_elements(),
            {
                let claim = claims.gate_claim();
                claim.gates.z.len()
                    + claim.gates.rho.len()
                    + claim.point.len()
                    + 4
                    + claim.rows.as_ref().map_or(0, |rows| 2 * rows.tau.len() + 1)
            }
        );
    }
}

/// The prover knows a wrong output for an enforced permutation. The hook
/// `ClaimCommitted` sends the claim of the committed output: the core
/// rejects at the end of the last layer of the GKR, which it checks
/// itself. The hook `ClaimComputed` sends the claim of the correct output:
/// each layer passes, and the claim on the committed bits is false.
#[test]
fn a_wrong_output_bit_fails_with_the_split() {
    for ladder in LADDERS {
        let build = |wrong: Option<usize>| {
            let mut s = Statement::new();
            let mut state = sample_state(7);
            let wires = s.input_state(&state);
            let mut chained = s.builder.keccak_f1600(&wires).unwrap();
            keccak_f1600(&mut state);
            let mut claimed = state;
            keccak_f1600(&mut claimed);
            if let Some(bit) = wrong {
                claimed[bit / 64] ^= 1 << (bit % 64);
            }
            let output = s.input_state(&claimed);
            s.builder.keccak_f1600_enforce(&chained, &output).unwrap();
            for _ in 0..2 {
                chained = s.builder.keccak_f1600(&chained).unwrap();
                keccak_f1600(&mut state);
            }
            s.publish(&chained[..128], low_word(&state));
            s.key(ladder).unwrap()
        };
        let honest = build(None);
        assert!(honest.key.defers());
        let proof = honest.prove().unwrap();
        assert!(split(&honest, &proof));
        for bit in [0, 777, STATE_BITS - 1] {
            let wrong = build(Some(bit));
            assert_eq!(
                wrong.prove().err(),
                Some(KeccakGkrError::Unsatisfied.to_string())
            );
            let proof = wrong
                .prove_with(Check::ClaimCommitted, false)
                .expect("the prover does not check the permutations");
            assert!(!wrong.verify(&proof), "bit {bit}");
            // The core alone rejects this proof.
            assert_eq!(
                wrong
                    .key
                    .verify_core(&[&wrong.instance], &proof)
                    .unwrap_err(),
                DeferError::Rejected,
                "bit {bit}"
            );
            let proof = wrong
                .prove_with(Check::ClaimComputed, true)
                .expect("the prover checks nothing");
            assert!(!wrong.verify(&proof), "bit {bit}");
            assert!(!split(&wrong, &proof), "bit {bit}");
            // The core rejects this proof too: the prover sent the true
            // value of the weights, so the end of the bit sumcheck of the
            // opening fails. With a false value of the weights the core
            // can pass, and settle then rejects the claim (the first edit
            // of `check_split`).
            assert_eq!(
                wrong
                    .key
                    .verify_core(&[&wrong.instance], &proof)
                    .unwrap_err(),
                DeferError::Rejected,
                "bit {bit}"
            );
        }
        // The hooks alone do not break a correct proof.
        for check in [Check::ClaimCommitted, Check::ClaimComputed] {
            let proof = honest.prove_with(check, true).unwrap();
            assert!(split(&honest, &proof));
        }
    }
}

/// The same circuit as `first` with the witness of another statement.
fn same_key(first: &Proven, second: Statement, ladder: &str) -> Proven {
    let instance: Vec<_> = second
        .public
        .iter()
        .map(|&word| Fp::from_u128(word))
        .collect();
    let inputs = second.inputs.clone();
    let proven = Proven {
        key: second.key(ladder).unwrap().key,
        cells: Cells(instance.clone()),
        instance,
        inputs,
    };
    assert_eq!(first.key.circuit_digest(), proven.key.circuit_digest());
    proven
}

/// The fold of the claims of proofs of one key with permutations, and a
/// chain with the folded claim.
#[test]
fn fold_of_the_claims_of_proofs_with_keccak_permutations() {
    for (ladder, rows) in [(LADDERS[0], true), (LADDERS[1], true), (LADDERS[0], false)] {
        // The same circuit with two witnesses.
        let (first, second) = if rows {
            let first = mixed(21).key(ladder).unwrap();
            let second = same_key(&first, mixed(51), ladder);
            (first, second)
        } else {
            let first = plain(100).key(ladder).unwrap();
            let second = same_key(&first, plain(200), ladder);
            (first, second)
        };
        let key = &first.key;
        let claims: Vec<_> = [&first, &second]
            .into_iter()
            .map(|proven| {
                let proof = proven.prove().unwrap();
                key.verify_core(&[&proven.instance], &proof).unwrap()
            })
            .collect();
        assert!(claims.iter().all(|claims| key.settle(claims)));
        let inputs: Vec<FoldInput<'_>> = claims.iter().map(FoldInput::from).collect();
        let (proof, folded) = key.fold(&inputs).unwrap();
        assert!(key.settle_folded(&folded));
        let checked = key.check_fold(&inputs, &proof).unwrap();
        assert!(key.settle_folded(&checked));
        // EXPERIMENT (random start claim): a true claim at a random point.
        crate::plonk::bitz::proof::deferred::start_claim::check_start_claim(key, &claims[0]);
        // The proof of a fold fits one list of claims, in one order.
        let other = [inputs[1], inputs[0]];
        assert!(!key
            .check_fold(&other, &proof)
            .is_ok_and(|claim| key.settle_folded(&claim)));
        // A false claim of a proof gives a false folded claim, or the
        // check of the fold fails. This holds for the honest fold proof
        // and for a prover that runs the fold on the false claims.
        let edits: [fn(&mut KeccakPoint); 7] = [
            |point| point.eta += Gf::ONE,
            |point| point.output[0][0] += Gf::ONE,
            |point| point.output[1][7] += Gf::ONE,
            |point| point.input[1][2] += Gf::ONE,
            |point| point.layers[0].value += Gf::ONE,
            |point| point.layers[9].lanes[1] += Gf::ONE,
            |point| point.layers[22].dense[4] += Gf::ONE,
        ];
        for (index, edit) in edits.into_iter().enumerate() {
            let mut wrong = key
                .verify_core(&[&first.instance], &first.prove().unwrap())
                .unwrap();
            edit(wrong.gate_claim_mut().keccak.as_mut().unwrap());
            assert!(!key.settle(&wrong), "edit {index}");
            let wrong = [FoldInput::from(&wrong), inputs[1]];
            assert!(
                !key.check_fold(&wrong, &proof)
                    .is_ok_and(|claim| key.settle_folded(&claim)),
                "edit {index}"
            );
            if let Ok((proof, _)) = key.fold(&wrong) {
                assert!(
                    !key.check_fold(&wrong, &proof)
                        .is_ok_and(|claim| key.settle_folded(&claim)),
                    "edit {index}"
                );
            }
        }
        // A changed byte of the fold proof fails, or gives a false claim.
        // The last nonce is the one exception: another nonce with enough
        // work gives another true claim.
        let bytes = proof.as_bytes();
        for at in (0..bytes.len() - 2).step_by(7) {
            let mut changed = bytes.to_vec();
            changed[at] ^= 1;
            let changed = FoldProof::from_bytes(changed);
            assert!(
                !key.check_fold(&inputs, &changed)
                    .is_ok_and(|claim| key.settle_folded(&claim)),
                "byte {at}"
            );
        }
        // A claim without its Keccak point has its own error.
        if !rows {
            let values = claims[0].values().unwrap();
            let bare = key.claims_from_values(&values);
            let bare = [FoldInput::from(&bare), inputs[1]];
            assert_eq!(key.fold(&bare).unwrap_err(), DeferError::KeccakPoint);
            assert_eq!(
                key.check_fold(&bare, &proof).unwrap_err(),
                DeferError::KeccakPoint
            );
        }
        // Two steps of a chain: a folded claim is an input of a fold.
        let chain = [FoldInput::from(&checked), inputs[0]];
        let (next, _) = key.fold(&chain).unwrap();
        let next = key.check_fold(&chain, &next).unwrap();
        assert!(key.settle_folded(&next));
        let chain = [inputs[1], FoldInput::from(&next)];
        let (last, _) = key.fold(&chain).unwrap();
        let last = key.check_fold(&chain, &last).unwrap();
        assert!(key.settle_folded(&last));
        // A fold of one claim, and of two folded claims.
        let (one, _) = key.fold(&inputs[..1]).unwrap();
        let one = key.check_fold(&inputs[..1], &one).unwrap();
        assert!(key.settle_folded(&one));
        let pair = [FoldInput::from(&one), FoldInput::from(&last)];
        let (both, _) = key.fold(&pair).unwrap();
        let both = key.check_fold(&pair, &both).unwrap();
        assert!(key.settle_folded(&both));
    }
}

/// EXPERIMENT (engineering pass): two proofs, the fold of their gate claims
/// and the fold of their Pallas claims, on a circuit with permutations and
/// the SHA3 profile. The digest of the bytes is the digest that the base
/// `e2410bfb` gives (run there with the same test).
#[test]
fn the_proofs_and_folds_have_the_bytes_of_the_base() {
    let ladder = LADDERS[1];
    let first = mixed(21).key(ladder).unwrap();
    let second = same_key(&first, mixed(51), ladder);
    let key = &first.key;
    let mut hasher = blake3::Hasher::new();
    let mut claims = Vec::new();
    for proven in [&first, &second] {
        let proof = proven.prove().unwrap();
        hasher.update(&proof.to_bytes());
        claims.push(key.verify_core(&[&proven.instance], &proof).unwrap());
    }
    let inputs: Vec<FoldInput<'_>> = claims.iter().map(FoldInput::from).collect();
    let (fold, _) = key.fold(&inputs).unwrap();
    hasher.update(fold.as_bytes());
    let pallas: Vec<crate::plonk::bitz::PallasFoldInput<'_>> = claims
        .iter()
        .map(crate::plonk::bitz::PallasFoldInput::from)
        .collect();
    let (pallas_fold, _) = key.fold_pallas(&pallas).unwrap();
    hasher.update(pallas_fold.as_bytes());
    let digest = hasher.finalize().to_hex().to_string();
    eprintln!("PIN {digest}");
    // Updated on 2026-12-13 for the upstream base `f8f290d6`: its layout changes changed the bytes.
    assert_eq!(
        digest,
        "ba5c436fd05e5bf23a7e578b137fd248b25b56564b640015e266471428f50eac"
    );
}

/// EXPERIMENT (engineering pass): a masked proof (the profile of the last
/// proof of a note line) with fixed seeds has the bytes of the base
/// `e2410bfb` (run there with the same test).
///
/// EXPERIMENT (published proof size): the digest is the digest of
/// `933353fa`. Upstream commit `3e6f717d` changed the compact mask, so the
/// digest of `e2410bfb` (`68ea55ea...`) no longer applies. The switches
/// `shortwork` and `padbatch` are off here: the bytes of a profile without
/// them did not change.
#[test]
fn a_masked_proof_has_the_bytes_of_the_base() {
    let proven = mixed(21)
        .key("beep-mask-pallas-compact:6-8+third=4/8")
        .unwrap();
    FIXED_SEED.set(Some(([5; 32], 0)));
    let proof = proven.prove().unwrap();
    FIXED_SEED.take();
    assert!(proven.key.verify(&[&proven.instance], &proof));
    let digest = blake3::hash(&proof.to_bytes()).to_hex().to_string();
    eprintln!("PIN {digest}");
    // Updated on 2026-12-13 for the upstream base `f8f290d6`: its layout changes changed the bytes.
    assert_eq!(
        digest,
        "dd91305a5481267e81df67142b76fb745a6116f257d4585c980629e77da8e69b"
    );
}

/// EXPERIMENT (review of the published proof size): the statement of the
/// pinned proof with each of the three switches, and with the three
/// together. Each key proves and verifies (`round_trip` also refuses a
/// wrong public word). The frame of a key holds its switches, so no key
/// accepts the proof of another key.
#[test]
fn review_each_switch_has_its_own_proofs() {
    let base = "beep-mask-pallas-compact:6-8+third=4/8";
    let ladders = [
        String::from(base),
        format!("{base}+shortwork"),
        format!("{base}+padbatch"),
        format!("{base}+livesums"),
        format!("{base}+shortwork+padbatch+livesums"),
    ];
    let keys: Vec<_> = ladders
        .iter()
        .map(|ladder| mixed(21).key(ladder).unwrap())
        .collect();
    let proofs: Vec<_> = keys.iter().map(Proven::round_trip).collect();
    for (ladder, bytes) in ladders.iter().zip(&proofs) {
        eprintln!("REVIEW {ladder}: {} bytes", bytes.len());
    }
    for (i, proven) in keys.iter().enumerate() {
        for (j, bytes) in proofs.iter().enumerate() {
            let accepted = Proof::from_bytes(&proven.key, bytes)
                .map(|proof| proven.verify(&proof))
                .unwrap_or(false);
            assert_eq!(accepted, i == j, "key {i}, proof {j}");
        }
    }
}
