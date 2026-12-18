//! EXPERIMENT (row claims): tests of the core and settle split for a
//! circuit with product rows.

use super::*;
use crate::plonk::bitz::{BinaryWire, DeferError};

/// The ladders of the split that the tests run.
const LADDERS: [&str; 3] = [
    "beep:6-8+defer",
    "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp",
    "beep:6-8+defer+deferp+lift7",
];

/// Product rows and AND gates on the same bits. Gates read the output of
/// a row, a row reads the outputs of gates, and some gates have a constant.
pub(super) fn mixed(seed: u64) -> Statement {
    let mut s = Statement::new();
    let (x, y) = (sample(seed), sample(seed + 1));
    let a = s.input(x);
    let b = s.input(y);
    let product = s.builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
    let xy = gf128_mul(x, y);
    let product_bits = s.builder.gf_bits(&product).unwrap();
    let a_bits = s.builder.gf_bits(&a).unwrap();
    // Each gate is `(product bit + 1) AND (bit of a)`.
    let masked: Vec<_> = product_bits
        .iter()
        .zip(&a_bits)
        .map(|(left, right)| {
            let not = left.clone().xor(&BinaryWire::constant(true)).unwrap();
            s.builder.and(&not, right).unwrap()
        })
        .collect();
    let masked = s.builder.gf_word(&masked).unwrap();
    let masked_value = !xy & x;
    // Rows with constants in each of the three forms.
    let form = GfLinear::word(&masked)
        .plus_word(0x1b, &b)
        .unwrap()
        .plus(&GfLinear::constant(5))
        .unwrap();
    let right = GfLinear::word(&product)
        .plus(&GfLinear::constant(3))
        .unwrap();
    let mut word = s
        .builder
        .gf_mul_add(&form, &right, &GfLinear::constant(9))
        .unwrap();
    let mut value = gf128_mul(masked_value ^ gf128_mul(0x1b, y) ^ 5, xy ^ 3) ^ 9;
    for _ in 0..9 {
        word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
        value = gf128_mul(value, y);
    }
    s.publish(&word, value);
    s
}

/// The core and settle accept an honest proof and reject each change.
fn check_split(proven: &Proven) {
    let key = &proven.key;
    assert!(key.defers() && key.has_gf_rows());
    let bytes = proven.round_trip();
    let proof = Proof::from_bytes(key, &bytes).unwrap();
    let instance = [proven.instance.as_slice()];
    let claims = key.verify_core(&instance, &proof).unwrap();
    assert!(key.settle(&claims));
    // `verify_inner` is the verifier that computes the weights of the
    // gates and of the rows itself. The split must agree with it. With
    // the switch `deferp` it does not read the same transcript.
    let reference = |proof: &Proof| {
        (!key.defers_pallas()).then(|| key.verify_inner(&instance, proof).is_some())
    };
    assert_ne!(reference(&proof), Some(false));
    // The claims as plain values: a key with rows needs the row point.
    let values = claims.values().unwrap();
    let rows = claims.row_values().unwrap();
    assert_eq!(rows.tau.len(), rows.r.len());
    assert!(key.settle(&key.claims_from_values_with_rows(&values, &rows)));
    assert!(!key.settle(&key.claims_from_values(&values)));
    let mut other = rows.clone();
    other.eta ^= 1;
    assert!(!key.settle(&key.claims_from_values_with_rows(&values, &other)));
    // The core checks the public values.
    let mut wrong = proven.instance.clone();
    wrong[0] += Fp::one();
    assert_eq!(
        key.verify_core(&[&wrong], &proof).unwrap_err(),
        DeferError::Rejected
    );
    // The claim holds the point of the rows. Each false value and each
    // changed coordinate fails in settle.
    type Edit = fn(&mut crate::plonk::bitz::proof::binary_sumcheck::deferred::GateClaim);
    let edits: [Edit; 6] = [
        |claim| claim.value += Gf::ONE,
        |claim| claim.constant += Gf::ONE,
        |claim| claim.rows.as_mut().unwrap().eta += Gf::ONE,
        |claim| claim.rows.as_mut().unwrap().tau[0] += Gf::ONE,
        |claim| claim.rows.as_mut().unwrap().r[0] += Gf::ONE,
        |claim| claim.rows = None,
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut claims = key.verify_core(&instance, &proof).unwrap();
        edit(claims.gate_claim_mut());
        assert!(!key.settle(&claims), "edit {index}");
    }
    // A false constant in the proof bytes fails in the core or in settle.
    let split = |proof: &Proof| {
        key.verify_core(&instance, proof)
            .is_ok_and(|claims| key.settle(&claims))
    };
    let mut changed = Proof::from_bytes(key, &bytes).unwrap();
    let binary = changed.binary.as_mut().unwrap();
    binary.set_constant(binary.constant() + Gf::ONE);
    assert!(!key.verify(&instance, &changed));
    assert!(!split(&changed));
    // A changed message of the product proof fails.
    let edits: [fn(&mut GfRowsProof); 5] = [
        |proof| proof.linear += Gf::ONE,
        |proof| proof.values[0] += Gf::ONE,
        |proof| proof.values[1] += Gf::ONE,
        |proof| proof.rounds[0].coefficients[1] += Gf::ONE,
        |proof| {
            let scale = Gf::from_bits(2);
            proof.values[0] *= scale;
            proof.values[1] *= scale.inverse();
        },
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut changed = Proof::from_bytes(key, &bytes).unwrap();
        edit(changed.gf_rows.as_mut().unwrap());
        assert!(!key.verify(&instance, &changed), "edit {index}");
        assert!(!split(&changed), "edit {index}");
        assert_ne!(reference(&changed), Some(true), "edit {index}");
    }
}

#[test]
fn core_and_settle_for_product_rows() {
    for ladder in LADDERS {
        // Rows alone: the circuit has no bit gate.
        let (statement, _) = chain(40, 20);
        let proven = statement.key(ladder).unwrap();
        assert!(proven.key.relation.binary.gates.is_empty());
        check_split(&proven);
        // Rows and AND gates on the same bits.
        let proven = mixed(11).key(ladder).unwrap();
        assert_eq!(proven.key.relation.binary.products.len(), WORD_BITS);
        check_split(&proven);
        let proof = proven.prove().unwrap();
        let claims = proven.key.verify_core(&[&proven.instance], &proof).unwrap();
        // The constants of the gates and of the rows are in the claim.
        assert_ne!(claims.gate_claim().constant, Gf::ZERO);
    }
}

/// A proof for a wrong product passes the prover without its check. The
/// core or settle rejects it.
#[test]
fn a_wrong_product_fails_with_the_split() {
    for ladder in LADDERS {
        let mut s = Statement::new();
        let (x, y) = (sample(31), sample(32));
        let a = s.input(x);
        let b = s.input(y);
        let mut word = s.builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
        let mut value = gf128_mul(x, y);
        let c = s.input(gf128_mul(x, y) ^ 1 << 77);
        s.builder
            .gf_enforce(&(&a).into(), &(&b).into(), &(&c).into())
            .unwrap();
        for _ in 0..5 {
            word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
            value = gf128_mul(value, y);
        }
        s.publish(&word, value);
        let wrong = s.key(ladder).unwrap();
        UNCHECKED_PROVER.set(true);
        let proof = wrong.prove();
        UNCHECKED_PROVER.set(false);
        let proof = proof.expect("the prover does not check the rows");
        assert!(!wrong.verify(&proof));
        assert!(!wrong
            .key
            .verify_core(&[&wrong.instance], &proof)
            .is_ok_and(|claims| wrong.key.settle(&claims)));
        assert!(
            wrong.key.defers_pallas()
                || wrong.key.verify_inner(&[&wrong.instance], &proof).is_none()
        );
    }
}

/// The fold of the claims of proofs of one key with product rows, and a
/// chain with the folded claim.
#[test]
fn fold_of_the_claims_of_proofs_with_product_rows() {
    use crate::plonk::bitz::FoldInput;
    for ladder in [LADDERS[0], LADDERS[1]] {
        // The same circuit with two witnesses.
        let first = mixed(11).key(ladder).unwrap();
        let second = mixed(41);
        let second = Proven {
            key: mixed(41).key(ladder).unwrap().key,
            cells: Cells(
                second
                    .public
                    .iter()
                    .map(|&word| Fp::from_u128(word))
                    .collect(),
            ),
            instance: second
                .public
                .iter()
                .map(|&word| Fp::from_u128(word))
                .collect(),
            inputs: second.inputs,
        };
        let key = &first.key;
        assert_eq!(key.circuit_digest(), second.key.circuit_digest());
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
        // The proof of a fold fits one list of claims, in one order.
        let other = [inputs[1], inputs[0]];
        assert!(!key
            .check_fold(&other, &proof)
            .is_ok_and(|claim| key.settle_folded(&claim)));
        // A false claim of a proof gives a false folded claim.
        let mut wrong = key
            .verify_core(&[&first.instance], &first.prove().unwrap())
            .unwrap();
        wrong.gate_claim_mut().rows.as_mut().unwrap().eta += Gf::ONE;
        let wrong = [FoldInput::from(&wrong), inputs[1]];
        assert!(!key
            .check_fold(&wrong, &proof)
            .is_ok_and(|claim| key.settle_folded(&claim)));
        if let Ok((proof, _)) = key.fold(&wrong) {
            assert!(!key
                .check_fold(&wrong, &proof)
                .is_ok_and(|claim| key.settle_folded(&claim)));
        }
        // A claim without its row point has its own error.
        let values = claims[0].values().unwrap();
        let bare = key.claims_from_values(&values);
        let bare = [FoldInput::from(&bare), inputs[1]];
        assert_eq!(key.fold(&bare).unwrap_err(), DeferError::RowPoint);
        assert_eq!(
            key.check_fold(&bare, &proof).unwrap_err(),
            DeferError::RowPoint
        );
        // One step of a chain.
        let chain = [FoldInput::from(&checked), inputs[0]];
        let (next, _) = key.fold(&chain).unwrap();
        let next = key.check_fold(&chain, &next).unwrap();
        assert!(key.settle_folded(&next));
    }
}
