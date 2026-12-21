//! The outer statements against a real inner proof.
//!
//! Each negative test changes one byte of the inner proof or one public
//! value. It checks three things: the native values name the check that
//! fails, the witness does not satisfy the constraints of the circuit, and
//! the Hinoki prover gives no proof that verifies.
//!
//! Each test runs for one inner profile: BLAKE3 in each hash role (switch
//! `rtx`) or SHA3 in each hash role (switch `sha3`). The circuit takes the
//! hashes from the profile of the inner key.

use std::sync::OnceLock;

use halo2_proofs::plonk::bitz::recursion_api::KeyLayout;
use pasta_curves::pallas::Base as Fp;
use recursion::statement::Statement;
use verifier::{
    core::OpeningInputs,
    inner, map,
    outer::{Outer, Witness},
    step,
};

struct Inner {
    ladder: &'static str,
    statement: Statement,
    layout: KeyLayout,
    proof: Vec<u8>,
}

/// The inner statement and one proof of it, for one of the two profiles.
fn inner(sha3: bool) -> &'static Inner {
    static INNER: [OnceLock<Inner>; 2] = [OnceLock::new(), OnceLock::new()];
    INNER[usize::from(sha3)].get_or_init(|| {
        let ladder = if sha3 {
            inner::SHA3_LADDER
        } else {
            inner::RECURSION_LADDER
        };
        let statement = inner::statement(&inner::message(2), ladder).expect("inner");
        let layout = statement.key.recursion_layout().expect("layout");
        assert_eq!(layout.beep.sha3_transcript, sha3);
        assert_eq!(layout.beep.sha3_leaves, sha3);
        assert_eq!(layout.beep.sha3_nodes, sha3);
        let proof = statement.prove().expect("prove");
        assert!(statement.verify(&statement.instance, &proof));
        Inner {
            ladder,
            statement,
            layout,
            proof,
        }
    })
}

/// The hash work of a circuit is the hash of the inner profile only.
fn check_hash_counts(witness: &Witness, sha3: bool) {
    let counts = witness.counts;
    if sha3 {
        assert_eq!(counts.compressions, 0, "no BLAKE3 compression");
        assert!(counts.permutations > 0);
    } else {
        assert_eq!(counts.permutations, 0, "no Keccak permutation");
        assert!(counts.compressions > 0);
    }
}

/// The proof with one changed bit in the named part of the proof map.
fn changed(proof: &[u8], layout: &KeyLayout, name: &str, offset: usize) -> Vec<u8> {
    let segments = map::proof_map(layout).expect("map");
    let segment = segments
        .iter()
        .find(|segment| segment.name == name)
        .unwrap_or_else(|| panic!("no part {name}"));
    assert!(offset < segment.len);
    let mut proof = proof.to_vec();
    proof[segment.start + offset] ^= 0x10;
    proof
}

/// A false witness: its native values fail, the circuit is not satisfied
/// and the prover gives no proof that verifies.
fn rejects(outer: &Outer, witness: &Witness, instance: &[Fp], case: &str) -> String {
    assert!(
        !witness.failures.is_empty(),
        "{case}: the native values pass"
    );
    assert!(!witness.satisfied(), "{case}: the circuit is satisfied");
    match outer.prove(witness) {
        Err(_) => {}
        Ok(proof) => assert!(!outer.verify(instance, &proof), "{case}: a proof verifies"),
    }
    witness.failures[0].clone()
}

fn opening_inputs(sha3: bool) -> OpeningInputs {
    let inner = inner(sha3);
    let (_, core) = step::binary_side(
        &inner.layout,
        std::slice::from_ref(&inner.statement.instance),
        &inner.proof,
    )
    .expect("build");
    core.opening
}

#[test]
fn opening_part_verifies_a_real_proof() {
    opening_part(false);
}

#[test]
fn opening_part_verifies_a_real_proof_sha3() {
    opening_part(true);
}

fn opening_part(sha3: bool) {
    let inner = inner(sha3);
    let inputs = opening_inputs(sha3);
    let v = step::opening(&inner.layout, &inner.proof, &inputs).expect("build");
    let witness = Witness::new(v).expect("finish");
    assert_eq!(witness.failures, Vec::<String>::new());
    assert!(witness.satisfied());
    check_hash_counts(&witness, sha3);
    let outer = Outer::compile(&witness, step::OUTER_LADDER).expect("compile");
    let proof = outer.prove(&witness).expect("prove");
    let instance = witness.pallas.instance();
    assert!(outer.verify(&instance, &proof));
    // Another root is another statement.
    let mut wrong = instance.clone();
    wrong[0] += Fp::one();
    assert!(!outer.verify(&wrong, &proof));

    let cases = [
        ("beep level 0 rows", 5, "beep level 0 merkle"),
        ("beep level 0 rows", 9000, "beep level 0 merkle"),
        ("beep level 0 paths", 40, "beep level 0 merkle"),
        ("beep level 0 cap", 100, "beep level 0 merkle"),
        ("beep level 1 rows", 17, "beep level 1 merkle"),
        ("beep level 1 paths", 8000, "beep level 1 merkle"),
        ("beep level 1 cap", 3, "beep level 1 merkle"),
        ("beep last message", 500, "beep last message"),
        ("beep level 0 fold 2", 20, "beep fold work"),
        ("beep level 0 query nonce", 0, "beep query work"),
    ];
    for (part, offset, expected) in cases {
        let proof = changed(&inner.proof, &inner.layout, part, offset);
        let v = step::opening(&inner.layout, &proof, &inputs).expect("build");
        let witness = Witness::new(v).expect("finish");
        let case = format!("{part} byte {offset}");
        let failed = rejects(&outer, &witness, &instance, &case);
        println!("{case}: first failed check: {failed}");
        assert_eq!(failed, expected, "{case}");
    }
}

#[test]
fn binary_side_verifies_a_real_proof() {
    binary_side(false);
}

#[test]
fn binary_side_verifies_a_real_proof_sha3() {
    binary_side(true);
}

fn binary_side(sha3: bool) {
    let inner = inner(sha3);
    let public = [inner.statement.instance.clone()];
    let (v, _) = step::binary_side(&inner.layout, &public, &inner.proof).expect("build");
    let witness = Witness::new(v).expect("finish");
    assert_eq!(witness.failures, Vec::<String>::new());
    assert!(witness.satisfied());
    check_hash_counts(&witness, sha3);
    let outer = Outer::compile(&witness, step::OUTER_LADDER).expect("compile");
    let proof = outer.prove(&witness).expect("prove");
    let instance = witness.pallas.instance();
    assert_eq!(instance, inner.statement.instance);
    assert!(outer.verify(&instance, &proof));
    // The outer proof does not verify for another inner public input.
    let mut wrong = instance.clone();
    wrong[1] += Fp::one();
    assert!(!outer.verify(&wrong, &proof));
    // A prover that starts from another inner public input has no witness.
    let (v, _) = step::binary_side(&inner.layout, &[wrong.clone()], &inner.proof).expect("build");
    let witness = Witness::new(v).expect("finish");
    let failed = rejects(&outer, &witness, &wrong, "wrong inner public input");
    println!("wrong inner public input: first failed check: {failed}");

    let cases = [
        ("root", 3),
        ("binding values", 20),
        ("pallas bit rounds", 100),
        ("witness evaluation", 1),
        ("binary linear", 0),
        ("binary product rounds", 333),
        ("binary product values", 17),
        ("gate constant", 2),
        ("fold sums", 33),
        ("gkr layer 3 rounds", 50),
        ("gkr layer 6 end", 20),
        ("bit sumcheck rounds", 700),
        ("bit weight", 9),
        ("packed evaluation", 9),
        ("slices", 1000),
        ("slice batch nonce", 0),
        ("beep level 0 rows", 77),
        ("beep level 1 paths", 77),
    ];
    for (part, offset) in cases {
        let proof = changed(&inner.proof, &inner.layout, part, offset);
        let (v, _) = step::binary_side(&inner.layout, &public, &proof).expect("build");
        let witness = Witness::new(v).expect("finish");
        let case = format!("{part} byte {offset}");
        let failed = rejects(&outer, &witness, &instance, &case);
        println!("{case}: first failed check: {failed}");
    }
}

/// One recursion step: the outer proof, then the settle step of the inner
/// claims that the outer proof makes public.
#[test]
fn recursion_step_verifies_and_settles() {
    recursion_step(false, step::OUTER_LADDER);
}

/// The step for an inner proof with SHA3 in each hash role.
#[test]
fn recursion_step_verifies_and_settles_sha3() {
    recursion_step(true, step::OUTER_LADDER);
}

/// The same step, and the outer proof also has the SHA3 profile, as a
/// proof that a next level verifies.
#[test]
fn recursion_step_verifies_and_settles_sha3_outer_sha3() {
    recursion_step(true, step::OUTER_SHA3_LADDER);
}

fn recursion_step(sha3: bool, outer_ladder: &str) {
    let inner = inner(sha3);
    let key = &inner.statement.key;
    let public = [inner.statement.instance.clone()];
    let v = step::claims(&inner.layout, &public, &inner.proof).expect("build");
    let mut witness = Witness::new(v).expect("finish");
    assert_eq!(witness.failures, Vec::<String>::new());
    assert!(witness.satisfied());
    check_hash_counts(&witness, sha3);
    let outer = Outer::compile(&witness, outer_ladder).expect("compile");
    let proof = outer.prove(&witness).expect("prove");
    let instance = witness.pallas.instance();

    // The end-to-end check: the outer proof, then the settle step.
    assert!(outer.verify(&instance, &proof));
    let (inner_public, values) =
        step::claim_values(&inner.layout, public[0].len(), &instance).expect("public values");
    assert_eq!(inner_public, public[0]);
    assert!(key.settle(&key.claims_from_values(&values)));
    // The public claims are the claims of the native core.
    let decoded = halo2_proofs::plonk::bitz::Proof::from_bytes(key, &inner.proof).expect("decode");
    let native = key
        .verify_core(&[&public[0]], &decoded)
        .expect("the native core accepts");
    assert_eq!(native.values().expect("no lookups"), values);

    // A wrong inner public input. The outer proof does not verify for it,
    // and a prover that starts from it has no witness.
    let mut wrong = instance.clone();
    wrong[0] += Fp::one();
    assert!(!outer.verify(&wrong, &proof));
    let mut wrong_public = public[0].clone();
    wrong_public[0] += Fp::one();
    let v = step::claims_reground(&inner.layout, &[wrong_public], &inner.proof).expect("build");
    let cheat = Witness::new(v).expect("finish");
    let failed = rejects(
        &outer,
        &cheat,
        &cheat.pallas.instance(),
        "wrong inner public input",
    );
    println!("wrong inner public input, new nonces: first failed check: {failed}");
    // The Pallas check of the public inputs is among the failed checks.
    assert!(cheat
        .failures
        .iter()
        .any(|label| label == "pallas product end"));

    // A wrong claim value. The outer proof does not verify for it, and
    // the settle step rejects it.
    let gates = values.gates.clone().expect("a gate claim");
    let first_claim = public[0].len();
    let value_at = first_claim + gates.z.len() + gates.rho.len() + 1 + gates.point.len() + 1;
    for index in [first_claim, value_at, value_at + 1, instance.len() - 1] {
        let mut wrong = instance.clone();
        wrong[index] += Fp::one();
        assert!(!outer.verify(&wrong, &proof), "public value {index}");
        let (_, changed) =
            step::claim_values(&inner.layout, public[0].len(), &wrong).expect("public values");
        assert!(
            !key.settle(&key.claims_from_values(&changed)),
            "claim {index}"
        );
    }

    // A proof of another key with the same sizes.
    let other =
        inner::statement_with_context("another inner statement", &inner::message(2), inner.ladder)
            .expect("inner");
    let other_proof = other.prove().expect("prove");
    assert!(other.verify(&other.instance, &other_proof));
    assert_eq!(other_proof.len(), inner.proof.len());
    // The claims of this key are not true for the other key.
    assert!(!other.key.settle(&other.key.claims_from_values(&values)));
    // The circuit of this key has no witness for a proof of the other key.
    for reground in [false, true] {
        let other_public = [other.instance.clone()];
        let v = if reground {
            step::claims_reground(&inner.layout, &other_public, &other_proof)
        } else {
            step::claims(&inner.layout, &other_public, &other_proof)
        }
        .expect("build");
        let cheat = Witness::new(v).expect("finish");
        let failed = rejects(
            &outer,
            &cheat,
            &cheat.pallas.instance(),
            "proof of another key",
        );
        println!("proof of another key, new nonces={reground}: first failed check: {failed}");
    }

    // A prover that changes one proof value and finds each work nonce
    // again. Then no work check fails, and an algebraic check or a Merkle
    // check must reject.
    let honest = step::claims_reground(&inner.layout, &public, &inner.proof).expect("build");
    assert_eq!(honest.failures, Vec::<String>::new());
    drop(honest);
    let cases = [
        ("pallas linear", 0),
        ("pallas product values", 32),
        ("pallas bit rounds", 100),
        ("pallas claimed values", 0),
        ("pallas claimed values", 32),
        ("witness evaluation", 1),
        ("binary linear", 0),
        ("binary product rounds", 333),
        ("gate constant", 2),
        ("fold sums", 33),
        ("fold sums", 12),
        ("gkr layer 3 rounds", 50),
        ("bit sumcheck rounds", 700),
        ("bit weight", 9),
        ("slices", 1000),
        ("binding values", 20),
        ("beep level 0 fold 2", 20),
        ("beep level 1 pin claims", 5),
        ("beep last message", 500),
        ("beep level 0 rows", 77),
    ];
    for (part, offset) in cases {
        let changed = changed(&inner.proof, &inner.layout, part, offset);
        // The native core rejects the changed proof too.
        let native = halo2_proofs::plonk::bitz::Proof::from_bytes(key, &changed)
            .and_then(|proof| key.verify_core(&[&public[0]], &proof).ok());
        assert!(native.is_none(), "{part}: the native core accepts");
        let v = step::claims_reground(&inner.layout, &public, &changed).expect("build");
        let cheat = Witness::new(v).expect("finish");
        let case = format!("{part} byte {offset}, new nonces");
        let failed = rejects(&outer, &cheat, &cheat.pallas.instance(), &case);
        println!("{case}: failed checks: {:?}", {
            let mut labels = cheat.failures.clone();
            labels.dedup();
            labels
        });
        assert!(!failed.ends_with("work"), "{case}: a work check fails");
    }

    // The private inputs that no proof byte holds are fixed by constraints:
    // one changed bit of each kind breaks the circuit.
    let mut kinds: Vec<(String, usize, usize)> = Vec::new();
    for entry in &witness.auxiliary {
        if !kinds.iter().any(|(name, _, _)| *name == entry.0) {
            kinds.push(entry.clone());
        }
    }
    assert_eq!(kinds.len(), 2);
    for (name, start, bits) in kinds {
        for index in [start, start + bits - 2] {
            witness.inputs[index] ^= true;
            assert!(!witness.satisfied(), "{name}: bit {index}");
            match outer.prove(&witness) {
                Err(_) => {}
                Ok(proof) => assert!(!outer.verify(&instance, &proof), "{name}: bit {index}"),
            }
            witness.inputs[index] ^= true;
        }
        println!("auxiliary input `{name}`: a changed bit breaks the circuit");
    }
    assert!(witness.satisfied());
}

/// A child with product rows, bit gates and Pallas products: the row
/// sumcheck and the Pallas product rounds of the circuit (second level).
#[test]
fn child_with_product_rows_verifies_and_settles() {
    let child = verifier::child::rows_statement(300, 24).expect("child");
    assert!(child.satisfied());
    let child_key = Outer::compile(&child, inner::RECURSION_LADDER).expect("child key");
    let child_proof = child_key.prove(&child).expect("child proof");
    let child_public = child.pallas.instance();
    let key = &child_key.key;
    let layout = key.recursion_layout().expect("layout");
    assert!(layout.gf_rows && layout.products > 0);

    let public = [child_public.clone()];
    let v = step::claims(&layout, &public, &child_proof).expect("build");
    let witness = Witness::new(v).expect("finish");
    assert_eq!(witness.failures, Vec::<String>::new());
    assert!(witness.satisfied());
    let outer = Outer::compile(&witness, step::OUTER_LADDER).expect("compile");
    let proof = outer.prove(&witness).expect("prove");
    let instance = witness.pallas.instance();
    assert!(outer.verify(&instance, &proof));
    // The public claims with the row point are the claims of the native
    // core, and they settle.
    let (inner_public, values, rows) =
        step::claim_values_with_rows(&layout, child_public.len(), &instance).expect("claims");
    assert_eq!(inner_public, child_public);
    let decoded = halo2_proofs::plonk::bitz::Proof::from_bytes(key, &child_proof).expect("decode");
    let native = key
        .verify_core(&[&child_public], &decoded)
        .expect("the native core accepts");
    assert_eq!(native.values().as_ref(), Some(&values));
    assert_eq!(native.row_values(), rows);
    assert!(rows.is_some());
    assert!(key.settle(&step::claims_of(key, &values, rows.as_ref())));
    // A changed row point does not settle. A claim without it does not.
    let mut wrong = rows.clone().expect("a row point");
    wrong.tau[0] ^= 1;
    assert!(!key.settle(&step::claims_of(key, &values, Some(&wrong))));
    assert!(!key.settle(&step::claims_of(key, &values, None)));

    // A prover that changes one value and finds each work nonce again.
    let cases = [
        ("rows rounds", 45, "rows product end"),
        ("rows product values", 3, "rows product end"),
        ("pallas product rounds", 100, "pallas product end"),
    ];
    for (part, offset, expected) in cases {
        let changed = changed(&child_proof, &layout, part, offset);
        let v = step::claims_reground(&layout, &public, &changed).expect("build");
        let cheat = Witness::new(v).expect("finish");
        let case = format!("{part} byte {offset}, new nonces");
        let failed = rejects(&outer, &cheat, &cheat.pallas.instance(), &case);
        assert!(!failed.ends_with("work"), "{case}: a work check fails");
        assert!(
            cheat.failures.iter().any(|label| label == expected),
            "{case}: {:?}",
            cheat.failures
        );
    }
}

/// A first step of a line: a public flag turns the checks of the child
/// proof off and fixes the start state (second level).
#[test]
fn first_step_of_a_line_needs_no_child_proof() {
    use verifier::line::{self, State, Step};
    let inner = inner(false);
    let zeros = vec![0u8; line::proof_len(&inner.layout).expect("map")];
    let nothing = vec![Fp::zero(); inner.layout.public.len()];
    let build = |first: bool, previous: State| {
        let v = line::step(&Step {
            layout: &inner.layout,
            child_is_step: false,
            first,
            key_digest: [9; 32],
            child_public: &nothing,
            proof: &zeros,
            previous,
            note: [3; 32],
        })
        .expect("build");
        Witness::new(v).expect("finish")
    };
    let witness = build(true, State::start());
    assert!(witness.satisfied());
    let outer = Outer::compile(&witness, step::OUTER_LADDER).expect("compile");
    let proof = outer.prove(&witness).expect("prove");
    let instance = witness.pallas.instance();
    assert!(outer.verify(&instance, &proof));
    assert_eq!(instance[0], Fp::one());
    // Without the flag the zero bytes are not a proof.
    let cheat = build(false, State::start());
    assert!(!cheat.satisfied());
    match outer.prove(&cheat) {
        Err(_) => {}
        Ok(proof) => assert!(!outer.verify(&cheat.pallas.instance(), &proof)),
    }
    // A first step from another state has no witness.
    let cheat = build(true, State::start().next(&[1; 32]));
    assert!(!cheat.satisfied());
}

/// A child with exponent rows, product rows and Keccak permutations: the
/// verifier circuit of the SHA3 leaf with one exponent row for a power
/// and a key with cells in place. The circuit of the next level runs the
/// GKR of the exponent rows (`src/exps.rs`), and its public claims are
/// the claims of the native core, with the point of the exponent rows.
#[test]
fn child_with_exponent_rows_verifies_and_settles() {
    use verifier::dual::{Options, V};
    let inner = inner(true);
    let options = Options {
        exp_rows: true,
        in_place: true,
        ..Options::default()
    };
    let build = |layout: &KeyLayout, public: &[Fp], proof: &[u8], regrind: bool| {
        let mut v = V::for_profile_with(&layout.beep, options);
        v.regrind = regrind;
        let v = step::build_from(v, "claims", layout, public, proof).expect("build");
        Witness::new(v).expect("finish")
    };
    // Level 1: its proof holds a GKR of exponent rows.
    let witness = build(
        &inner.layout,
        &inner.statement.instance,
        &inner.proof,
        false,
    );
    assert!(witness.failures.is_empty(), "{:?}", witness.failures);
    assert!(witness.satisfied());
    let ladder = format!("{}+third=3/8+lift9", step::OUTER_SHA3_LADDER);
    let level1 = Outer::compile(&witness, &ladder).expect("compile");
    let layout = level1.key.recursion_layout().expect("layout");
    assert!(layout.gf_exp_count > 0 && layout.keccak_count > 0 && layout.gf_rows);
    let public = witness.pallas.instance();
    let proof = level1.prove(&witness).expect("prove");
    drop(witness);
    let decoded =
        halo2_proofs::plonk::bitz::Proof::from_bytes(&level1.key, &proof).expect("decode");
    let native = level1
        .key
        .verify_core(&[&public], &decoded)
        .expect("the native core");

    // Level 2 verifies the core of that proof.
    let witness = build(&layout, &public, &proof, false);
    assert!(witness.failures.is_empty(), "{:?}", witness.failures);
    assert!(witness.satisfied());
    let level2 = Outer::compile(&witness, step::OUTER_LADDER).expect("compile");
    let instance = witness.pallas.instance();
    let bytes = level2.prove(&witness).expect("prove");
    assert!(level2.verify(&instance, &bytes));
    let (rest, claims) = step::split_claims(&layout, public.len(), &instance).expect("claims");
    assert_eq!(rest, public);
    assert!(claims.exps.is_some() && claims.keccak.is_some());
    assert_eq!(step::ChildClaims::of(&native).as_ref(), Some(&claims));
    assert!(level1.key.settle(&claims.claims(&level1.key)));
    // A changed point of the exponent rows does not settle.
    let mut wrong = claims.clone();
    wrong.exps.as_mut().expect("exps").leaf[2] ^= 1;
    assert!(!level1.key.settle(&wrong.claims(&level1.key)));

    // A prover that changes one value of the GKR of the exponent rows
    // and finds each work nonce again.
    for (part, offset) in [("exps layer 6", 40), ("exps root", 3)] {
        let changed = changed(&proof, &layout, part, offset);
        let cheat = build(&layout, &public, &changed, true);
        let case = format!("{part} byte {offset}, new nonces");
        let failed = rejects(&level2, &cheat, &cheat.pallas.instance(), &case);
        assert!(!failed.ends_with("work"), "{case}: a work check fails");
        assert!(
            cheat.failures.iter().any(|label| label == "exps layer end"),
            "{case}: {:?}",
            cheat.failures
        );
    }
}

/// EXPERIMENT (trim checks): a row weight of the lift with 254 bits
/// (`RowWeight::Short`). The circuit has one integer for each weight:
/// the canonical form. It refuses a weight of `2^254` or more. The
/// canonical form of the native verifier accepts such a weight.
#[test]
fn short_row_weight_has_one_form_and_refuses_254_set_bits() {
    use ff::Field;
    use verifier::dual::{Options, RowWeight, V};
    let build = |form: RowWeight, weight: Fp| {
        let mut v = V::with_options(Options {
            row_weight: form,
            ..Options::default()
        });
        let left = v.pallas.constant(weight);
        let right = v.pallas.constant(Fp::ONE);
        let bits = v.product_bits(left, right).expect("bits");
        let width = bits.wires.len();
        let failures = v.failures.clone();
        let satisfied = Witness::new(v).expect("finish").satisfied();
        (width, failures, satisfied)
    };
    // The modulus is 2^254 plus a number of 126 bits.
    let limit = Fp::from(2).pow([254]);
    for weight in [Fp::ZERO, Fp::ONE, Fp::from(0x1234_5678), limit - Fp::ONE] {
        assert_eq!(build(RowWeight::Canonical, weight), (255, vec![], true));
        assert_eq!(build(RowWeight::Short, weight), (254, vec![], true));
    }
    for weight in [limit, limit + Fp::ONE, -Fp::ONE] {
        assert_eq!(build(RowWeight::Canonical, weight), (255, vec![], true));
        let (width, failures, satisfied) = build(RowWeight::Short, weight);
        assert_eq!(width, 254);
        assert_eq!(failures, vec!["row weight is below 2^254".to_string()]);
        assert!(!satisfied, "a weight of 2^254 or more has a witness");
    }
}
