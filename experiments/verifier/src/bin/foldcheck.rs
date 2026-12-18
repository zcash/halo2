//! The check of a fold of claims inside a circuit (`src/fold.rs`).
//!
//! The key is the key of the verifier circuit (level 1). Two proofs of it
//! give two claims. The first fold joins them. The second fold has the
//! shape of a step of a line: the claim of the first fold and the claim
//! of one proof. A circuit checks each fold. Its public values are the
//! inputs and the claim of the fold. `settle_folded` of the key accepts
//! the claim that the circuit made public.
//!
//! Run: `foldcheck negatives=<0|1>`.

use std::time::Instant;

use halo2_proofs::plonk::bitz::{
    recursion_api::{BeepLayout, FoldedClaimValues},
    FoldInput, Proof,
};
use pasta_curves::pallas::Base as Fp;
use verifier::{
    dual::{Bytes, Reader, V},
    fold::{self, Input, Sizes},
    inner,
    outer::{Outer, Witness},
    step,
};

/// What a fold circuit takes: a folded claim or the claim of a proof.
#[derive(Clone)]
enum Values {
    Folded(Box<FoldedClaimValues>),
    Proof(Box<step::ChildClaims>),
}

/// The circuit of one fold check. The public values are each word of
/// each input, then each word of the claim of the fold.
fn circuit(
    profile: &BeepLayout,
    sizes: &Sizes,
    digest: &[u8; 32],
    inputs: &[Values],
    proof: &[u8],
    regrind: bool,
) -> (V, usize) {
    let mut v = V::for_profile(profile);
    v.regrind = regrind;
    let key = Bytes::constant(digest);
    let mut wires = Vec::with_capacity(inputs.len());
    let mut public = 0;
    for input in inputs {
        let input = match input {
            Values::Folded(values) => {
                Input::Folded(fold::input_folded_claim(&mut v, values).expect("input"))
            }
            Values::Proof(claims) => Input::Proof(
                fold::input_proof_claim(
                    &mut v,
                    claims.values.gates.as_ref().expect("a gate claim"),
                    claims.rows.as_ref(),
                    claims.keccak.as_ref(),
                    claims.exps.as_ref(),
                )
                .expect("input"),
            ),
        };
        let words: Vec<_> = match &input {
            Input::Folded(claim) => claim.words().into_iter().cloned().collect(),
            Input::Proof(claim) => claim.words().into_iter().cloned().collect(),
        };
        for word in &words {
            step::publish_gf(&mut v, word).expect("public");
        }
        public += words.len();
        wires.push(input);
    }
    let mut reader = Reader::new(v.input_bytes(proof).expect("proof"));
    v.part("fold inputs");
    let folded = fold::check_fold(&mut v, sizes, &key, &wires, &mut reader).expect("fold");
    let words: Vec<_> = folded.words().into_iter().cloned().collect();
    for word in &words {
        step::publish_gf(&mut v, word).expect("public");
    }
    v.part("fold inputs");
    (v, public)
}

fn words_of(public: &[Fp]) -> Vec<u128> {
    use ff::PrimeField;
    public
        .iter()
        .map(|value| {
            let repr = value.to_repr();
            assert!(repr.as_ref()[16..].iter().all(|&byte| byte == 0));
            u128::from_le_bytes(repr.as_ref()[..16].try_into().expect("16 bytes"))
        })
        .collect()
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut negatives = false;
    let mut sha3 = false;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("negatives", value)) => negatives = value == "1",
            Some(("hash", value)) => sha3 = value == "sha3",
            _ => panic!("unknown argument {argument}"),
        }
    }
    // With `hash=sha3` the key has Keccak permutations, and the fold
    // transcript is a Keccak sponge.
    let (leaf_ladder, middle) = if sha3 {
        (
            inner::SHA3_LADDER,
            format!("{}+third=3/8+lift9", step::OUTER_SHA3_LADDER),
        )
    } else {
        let recursion = "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp";
        (
            inner::RECURSION_LADDER,
            format!("{recursion}+third=3/8+lift10"),
        )
    };

    // Two proofs of the verifier circuit, for two leaf proofs.
    let mut level1: Option<Outer> = None;
    let mut claims = Vec::new();
    for seed in 0..2u8 {
        let mut message = inner::message(2);
        message[0] ^= seed;
        let leaf = inner::statement(&message, leaf_ladder).expect("leaf");
        let leaf_layout = leaf.key.recursion_layout().expect("layout");
        let leaf_proof = leaf.prove().expect("leaf proof");
        let v = step::claims(
            &leaf_layout,
            std::slice::from_ref(&leaf.instance),
            &leaf_proof,
        )
        .expect("level 1");
        let witness = Witness::new(v).expect("finish");
        let outer = match level1.take() {
            Some(outer) => outer,
            None => Outer::compile(&witness, &middle).expect("key"),
        };
        let instance = witness.pallas.instance();
        let proof = outer.prove(&witness).expect("proof");
        let decoded = Proof::from_bytes(&outer.key, &proof).expect("decode");
        claims.push(
            outer
                .key
                .verify_core(&[&instance], &decoded)
                .expect("the native core"),
        );
        level1 = Some(outer);
    }
    let level1 = level1.expect("a key");
    let key = &level1.key;
    let layout = key.recursion_layout().expect("layout");
    let [bits, gates, products, _, _] = key.gate_matrix_sizes();
    let sizes = Sizes::of(&layout);
    assert_eq!(
        (sizes.bits, sizes.gates, sizes.products),
        (bits, gates, products)
    );
    println!("key of level 1: sizes {sizes:?}");
    // The settle step of one proof, in a process without a large circuit.
    for _ in 0..3 {
        let start = Instant::now();
        assert!(key.settle(&claims[0]), "settle of the claims of a proof");
        println!(
            "native settle of the claims of one proof of level 1: {:.0} ms",
            start.elapsed().as_secs_f64() * 1e3
        );
    }
    let proof_values = |index: usize| {
        let claims: &halo2_proofs::plonk::bitz::Claims = &claims[index];
        Values::Proof(Box::new(step::ChildClaims::of(claims).expect("values")))
    };

    // The first fold: two proofs. The second fold: a folded claim and a proof.
    let start = Instant::now();
    let (first_proof, first) = key
        .fold(&[FoldInput::Proof(&claims[0]), FoldInput::Proof(&claims[1])])
        .expect("fold");
    let fold_ms = start.elapsed().as_secs_f64() * 1e3;
    let (second_proof, second) = key
        .fold(&[FoldInput::Folded(&first), FoldInput::Proof(&claims[0])])
        .expect("fold");
    let cases = [
        (
            "two proofs",
            vec![proof_values(0), proof_values(1)],
            first_proof.as_bytes().to_vec(),
            first.values(),
        ),
        (
            "a folded claim and a proof",
            vec![Values::Folded(Box::new(first.values())), proof_values(0)],
            second_proof.as_bytes().to_vec(),
            second.values(),
        ),
    ];
    println!("native fold of two proofs: {fold_ms:.0} ms");
    for (name, inputs, proof, expected) in &cases {
        let start = Instant::now();
        let (v, input_words) = circuit(&layout.beep, &sizes, &layout.digest, inputs, proof, false);
        for (part, counts) in &v.parts {
            println!(
                "fold check ({name}) part {part:16} bits={:8} gf_rows={:5} compressions={} permutations={}",
                counts.bits, counts.rows, counts.compressions, counts.permutations
            );
        }
        let failures = v.failures.clone();
        let witness = Witness::new(v).expect("finish");
        assert!(failures.is_empty(), "{name}: {failures:?}");
        assert!(witness.satisfied(), "{name}: the witness");
        let build_ms = start.elapsed().as_secs_f64() * 1e3;
        let outer = Outer::compile(&witness, "beep:6-8").expect("key");
        let public = witness.pallas.instance();
        let start = Instant::now();
        let bytes = outer.prove(&witness).expect("prove");
        let prove_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        assert!(outer.verify(&public, &bytes), "{name}: the proof");
        let verify_ms = start.elapsed().as_secs_f64() * 1e3;
        // The claim that the circuit made public is the native claim, and
        // it settles.
        let folded = fold::folded_values(&sizes, &words_of(&public[input_words..]))
            .expect("the public claim");
        assert_eq!(&folded, expected, "{name}: the claim of the native check");
        let start = Instant::now();
        let settled = key.settle_folded(&key.folded_claim_from_values(&folded));
        let settle_ms = start.elapsed().as_secs_f64() * 1e3;
        assert!(settled, "{name}: settle of the folded claim");
        let mut wrong = folded.clone();
        wrong.value ^= 1;
        assert!(!key.settle_folded(&key.folded_claim_from_values(&wrong)));
        println!(
            "RESULT fold check ({name}): fold_proof_bytes={} bits={} gf_rows={} compressions={} permutations={} public={} build_ms={build_ms:.0} prove_ms={prove_ms:.0} verify_ms={verify_ms:.0} outer_proof_bytes={}; the public claim is the native claim, settle_folded accepted ({settle_ms:.0} ms), a changed claim does not settle",
            proof.len(),
            witness.counts.bits,
            witness.counts.gf_rows,
            witness.counts.compressions,
            witness.counts.permutations,
            public.len(),
            bytes.len(),
        );
        if negatives {
            // A changed byte of the fold proof, with new nonces.
            for offset in [5, proof.len() / 2, proof.len() - 5] {
                // A changed byte of a work nonce changes nothing: the
                // prover finds each nonce again. A nonce has 2 bytes, so
                // one of two places 2 bytes apart is in a field element.
                let build = |offset: usize| {
                    let mut changed = proof.clone();
                    changed[offset] ^= 0x10;
                    circuit(&layout.beep, &sizes, &layout.digest, inputs, &changed, true).0
                };
                let (offset, v) = match build(offset) {
                    v if v.failures.is_empty() => (offset + 2, build(offset + 2)),
                    v => (offset, v),
                };
                let mut labels = v.failures.clone();
                labels.dedup();
                let cheat = Witness::new(v).expect("finish");
                assert!(
                    !labels.is_empty() && !labels[0].ends_with("work"),
                    "{labels:?}"
                );
                assert!(!cheat.satisfied(), "{name}: a changed fold proof");
                let proved = match outer.prove(&cheat) {
                    Err(_) => false,
                    Ok(bytes) => outer.verify(&cheat.pallas.instance(), &bytes),
                };
                assert!(!proved, "{name}: a proof verifies");
                println!("negative ({name}) fold proof byte {offset}, new nonces: rejected, failed checks {labels:?}");
            }
            // The proof of this fold for other inputs: the two inputs in
            // the other order.
            let swapped: Vec<Values> = inputs.iter().rev().cloned().collect();
            let (v, _) = circuit(&layout.beep, &sizes, &layout.digest, &swapped, proof, true);
            let mut labels = v.failures.clone();
            labels.dedup();
            let cheat = Witness::new(v).expect("finish");
            assert!(
                !labels.is_empty() && !labels[0].ends_with("work"),
                "{labels:?}"
            );
            assert!(!cheat.satisfied(), "{name}: the inputs in another order");
            println!("negative ({name}) the inputs in another order, new nonces: no witness, failed checks {labels:?}");
        }
    }
}
