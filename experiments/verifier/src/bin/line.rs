//! A line of two steps (`src/line.rs`).
//!
//! Step 1 is a first step: it has no earlier proof. Step 2 verifies the
//! proof of step 1. The two step circuits have different sizes, so they
//! have different keys: the sizes of a step circuit are not at a fixed
//! point yet.
//!
//! Run: `line second=<0|1> negatives=<0|1> ladder=<ladder of step 2>`.
//! With `second=0` the binary stops after step 1.

use std::time::Instant;

use halo2_proofs::plonk::bitz::Proof;
use pasta_curves::pallas::Base as Fp;
use verifier::{
    inner,
    line::{self, State, Step, LINE_VALUES},
    outer::{Outer, Witness},
    step,
};

fn word(value: Fp) -> Option<[u8; 16]> {
    use ff::PrimeField;
    let repr = value.to_repr();
    let (low, high) = repr.as_ref().split_at(16);
    high.iter()
        .all(|&byte| byte == 0)
        .then(|| low.try_into().expect("16 bytes"))
}

/// The 32 bytes of two public words.
fn bytes_of(public: &[Fp]) -> Option<[u8; 32]> {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(&word(public[0])?);
    bytes[16..].copy_from_slice(&word(public[1])?);
    Some(bytes)
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let recursion = "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp";
    let middle = format!("{recursion}+third=3/8+lift10");
    let mut ladder = "beep:6-8+third=3/8".to_string();
    let mut second = true;
    let mut negatives = false;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("ladder", value)) => ladder = value.into(),
            Some(("second", value)) => second = value == "1",
            Some(("negatives", value)) => negatives = value == "1",
            _ => panic!("unknown argument {argument}"),
        }
    }
    let notes = [[0x11u8; 32], [0x22u8; 32]];

    // Step 1: a first step. Its child has the sizes of the leaf key. No
    // check reads the child, so its public values and its proof are zero.
    let leaf = inner::statement(&inner::message(2), inner::RECURSION_LADDER).expect("leaf");
    let leaf_layout = leaf.key.recursion_layout().expect("layout");
    let zeros = vec![0u8; line::proof_len(&leaf_layout).expect("map")];
    let nothing = vec![Fp::from(0); leaf_layout.public.len()];
    let first = |key_digest: [u8; 32], first: bool, previous: State| {
        line::step(&Step {
            layout: &leaf_layout,
            child_is_step: false,
            first,
            key_digest,
            child_public: &nothing,
            proof: &zeros,
            previous,
            note: notes[0],
        })
        .expect("step 1")
    };
    // The digest wires of step 1 hold the digest of the key of step 1.
    // The key does not depend on the values of the wires: build it first.
    let start = Instant::now();
    let v = first([0; 32], true, State::start());
    for (part, counts) in &v.parts {
        println!(
            "step1 part {part:14} bits={:9} gf_rows={:6} compressions={}",
            counts.bits, counts.rows, counts.compressions
        );
    }
    let witness = Witness::new(v).expect("finish");
    let key1 = Outer::compile(&witness, &middle).expect("key of step 1");
    let layout1 = key1.key.recursion_layout().expect("layout");
    let witness = Witness::new(first(layout1.digest, true, State::start())).expect("finish");
    println!(
        "step1 bits={} gf_rows={} and_gates={} pallas_rows={} build_and_key_ms={:.0}",
        witness.counts.bits,
        witness.counts.gf_rows,
        witness.counts.and_gates,
        witness.counts.pallas_rows,
        start.elapsed().as_secs_f64() * 1e3
    );
    assert!(witness.satisfied(), "the witness of the first step");
    let public1 = witness.pallas.instance();
    let start = Instant::now();
    let proof1 = key1.prove(&witness).expect("proof of step 1");
    let prove_ms = start.elapsed().as_secs_f64() * 1e3;
    assert!(key1.verify(&public1, &proof1), "the proof of step 1");
    let state1 = State::start().next(&notes[0]);
    assert_eq!(public1[0], Fp::from(1), "the flag of a first step");
    assert_eq!(bytes_of(&public1[1..3]), Some(layout1.digest));
    assert_eq!(bytes_of(&public1[3..5]), Some(state1.digest()));
    println!(
        "step1 first=1 proof_bytes={} prove_ms={prove_ms:.0} public={} verify accepted, key digest and state digest as expected",
        proof1.len(),
        public1.len()
    );
    // A first step that does not start from the start state has no witness.
    let cheat = Witness::new(first(layout1.digest, true, state1)).expect("finish");
    assert!(!cheat.satisfied(), "a first step from another state");
    // This circuit is a first step only: without the flag it has no witness.
    let cheat = Witness::new(first(layout1.digest, false, State::start())).expect("finish");
    assert!(!cheat.satisfied(), "a step without a child proof");
    drop(cheat);
    println!("step1 negative: another start state and a cleared flag have no witness");
    drop(witness);
    if !second {
        return;
    }

    // Step 2: it verifies the proof of step 1.
    let second_step = |child_public: &[Fp], proof: &[u8], previous: State| {
        line::step(&Step {
            layout: &layout1,
            child_is_step: true,
            first: false,
            key_digest: layout1.digest,
            child_public,
            proof,
            previous,
            note: notes[1],
        })
        .expect("step 2")
    };
    let start = Instant::now();
    let v = second_step(&public1, &proof1, state1);
    for (part, counts) in &v.parts {
        println!(
            "step2 part {part:14} bits={:9} gf_rows={:6} compressions={}",
            counts.bits, counts.rows, counts.compressions
        );
    }
    let failures = v.failures.clone();
    let witness = Witness::new(v).expect("finish");
    assert!(failures.is_empty(), "step 2 failed: {failures:?}");
    println!(
        "step2 bits={} gf_rows={} and_gates={} pallas_rows={} build_ms={:.0}",
        witness.counts.bits,
        witness.counts.gf_rows,
        witness.counts.and_gates,
        witness.counts.pallas_rows,
        start.elapsed().as_secs_f64() * 1e3
    );
    assert!(witness.satisfied(), "the witness of step 2");
    let key2 = Outer::compile(&witness, &ladder).expect("key of step 2");
    let public2 = witness.pallas.instance();
    let start = Instant::now();
    let proof2 = key2.prove(&witness).expect("proof of step 2");
    let prove_ms = start.elapsed().as_secs_f64() * 1e3;
    drop(witness);

    // The last verifier. It has the key of step 2, the key of step 1 (in
    // a line of one step circuit: the same key) and the expected state.
    let start = Instant::now();
    assert!(key2.verify(&public2, &proof2), "the proof of step 2");
    let verify_ms = start.elapsed().as_secs_f64() * 1e3;
    let state2 = state1.next(&notes[1]);
    assert_eq!(public2[0], Fp::from(0), "step 2 is not a first step");
    assert_eq!(bytes_of(&public2[1..3]), Some(layout1.digest), "key digest");
    assert_eq!(bytes_of(&public2[3..5]), Some(state2.digest()), "state");
    let (rest, values, rows) =
        step::claim_values_with_rows(&layout1, 0, &public2[LINE_VALUES..]).expect("claims");
    assert!(rest.is_empty());
    let decoded = Proof::from_bytes(&key1.key, &proof1).expect("decode");
    let native = key1
        .key
        .verify_core(&[&public1], &decoded)
        .expect("the native core");
    assert_eq!(native.values().as_ref(), Some(&values));
    assert_eq!(native.row_values(), rows);
    let settled = key1
        .key
        .settle(&step::claims_of(&key1.key, &values, rows.as_ref()));
    assert!(settled, "settle of the claims of step 1");
    println!(
        "step2 first=0 proof_bytes={} prove_ms={prove_ms:.0} verify_ms={verify_ms:.0} public={}: verify accepted, the key digest is the digest of the key of step 1, the state is the state after two notes (counter {}), settle accepted",
        proof2.len(),
        public2.len(),
        state2.counter
    );
    if negatives {
        // Another earlier state: the public state digest of the child is
        // not its digest.
        let v = second_step(&public1, &proof1, State::start());
        let labels = v.failures.clone();
        let cheat = Witness::new(v).expect("finish");
        assert!(labels.iter().any(|label| label == "child state digest"));
        assert!(!cheat.satisfied(), "another earlier state");
        println!("step2 negative: another earlier state has no witness, failed checks {labels:?}");
        drop(cheat);
        // A child that names another key in its public values.
        let other = Witness::new(first([7; 32], true, State::start())).expect("finish");
        let other_public = other.pallas.instance();
        let other_proof = key1.prove(&other).expect("proof");
        assert!(key1.verify(&other_public, &other_proof));
        drop(other);
        let v = second_step(&other_public, &other_proof, state1);
        let mut labels = v.failures.clone();
        labels.dedup();
        let cheat = Witness::new(v).expect("finish");
        assert_eq!(labels, vec!["child key digest".to_string()]);
        assert!(!cheat.satisfied(), "a child with another key digest");
        println!("step2 negative: a child with another public key digest has no witness, failed checks {labels:?}");
    }
    println!("RESULT line of two steps: accepted");
}
