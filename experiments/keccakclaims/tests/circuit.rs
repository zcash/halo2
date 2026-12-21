//! The Keccak part of the verifier core as a circuit part, against the
//! native core, on the messages of a real Keccak GKR proof.
//!
//! The Keccak GKR runs on a transcript of its own here
//! (`keccak_gkr_prove`, `keccak_gkr_core`). In a Hinoki proof it runs in
//! the main transcript after the bit gates and the product rows. The
//! messages and the checks are the same.

use ff::PrimeField;
use halo2_proofs::plonk::bitz::recursion_api::{
    keccak_gkr_core, keccak_gkr_prove, KeccakCore, NativeTranscript,
};
use keccakclaims::{
    circuit::{keccak_core, KeccakOut},
    permutations,
};
use pasta_curves::pallas::Base as Fp;
use recursion::merkle::HashKind;
use verifier::{
    dual::{Hashes, Reader, Tx, V},
    outer::{Outer, Witness},
    step::publish_gf,
};

const DOMAIN: &str = "keccak core circuit test";
const COUNT: usize = 20;
const LOG: usize = 5;

/// The circuit: the proof bytes are private inputs, and each value of
/// the claim and the target are public values.
fn build(proof: &[u8]) -> (V, KeccakOut) {
    let mut v = V::with_hashes(Hashes {
        leaves: HashKind::Sha3,
        nodes: HashKind::Sha3,
        transcript: HashKind::Sha3,
    });
    let bytes = v.input_bytes(proof).expect("inputs");
    v.part("inputs");
    let mut tx = Tx::new(&mut v, DOMAIN).expect("transcript");
    let mut reader = Reader::new(bytes);
    let out = keccak_core(&mut v, &mut tx, &mut reader, LOG).expect("the circuit part");
    assert_eq!(reader.remaining(), 0);
    v.part("keccak core");
    for value in out.claim() {
        publish_gf(&mut v, value).expect("public value");
    }
    publish_gf(&mut v, &out.target).expect("public value");
    v.part("public");
    (v, out)
}

/// The values of the native core in the order of `KeccakOut::claim`,
/// then the target.
fn native_values(core: &KeccakCore) -> Vec<u128> {
    let claim = &core.claim;
    let mut values: Vec<u128> = claim
        .output
        .iter()
        .chain(&claim.input)
        .flatten()
        .copied()
        .collect();
    values.push(claim.eta);
    for layer in &claim.layers {
        values.extend(&layer.point);
        values.extend(&layer.dense);
        values.extend(layer.lanes);
        values.push(layer.value);
    }
    values.push(core.target);
    values
}

#[test]
fn the_circuit_part_gives_the_claims_of_the_native_core() {
    let statement = permutations(COUNT, true, 0);
    let proof = keccak_gkr_prove(
        &statement.binary,
        &statement.inputs,
        &mut NativeTranscript::sponge(DOMAIN),
    )
    .expect("the Keccak proof");
    assert_eq!(proof.len(), 816 * LOG + 12_788);
    let native = keccak_gkr_core(COUNT, &proof, &mut NativeTranscript::sponge(DOMAIN))
        .expect("the native core accepts");
    assert_eq!(native.claim.layers.len(), 23);
    let expected = native_values(&native);

    let (v, out) = build(&proof);
    for (name, counts) in &v.parts {
        println!(
            "part {name:12} bits={} gf_rows={} permutations={}",
            counts.bits, counts.rows, counts.permutations
        );
    }
    // Each value of the claim and the target are the native values.
    let values: Vec<u128> = out
        .claim()
        .into_iter()
        .chain([&out.target])
        .map(|value| value.value)
        .collect();
    assert_eq!(values, expected);
    assert_eq!(
        out.layers
            .iter()
            .map(|layer| layer.round)
            .collect::<Vec<_>>(),
        native
            .claim
            .layers
            .iter()
            .map(|layer| layer.round)
            .collect::<Vec<_>>()
    );
    let witness = Witness::new(v).expect("finish");
    assert!(
        witness.failures.is_empty(),
        "failed: {:?}",
        witness.failures
    );
    assert!(witness.satisfied());
    println!(
        "circuit bits={} gf_rows={} and_gates={} permutations={} public={}",
        witness.counts.bits,
        witness.counts.gf_rows,
        witness.counts.and_gates,
        witness.counts.permutations,
        expected.len()
    );

    // A Hinoki proof of the circuit part. Its public values are the claim.
    let outer = Outer::compile(&witness, "beep:6-8").expect("compile");
    let bytes = outer.prove(&witness).expect("prove");
    let instance: Vec<Fp> = expected.iter().map(|&value| Fp::from_u128(value)).collect();
    assert_eq!(witness.pallas.instance(), instance);
    assert!(outer.verify(&instance, &bytes));
    let mut wrong = instance.clone();
    wrong[40] += Fp::one();
    assert!(!outer.verify(&wrong, &bytes));

    // Negative cases: one changed bit of a message of the Keccak proof.
    // The native core rejects, a check of the circuit part fails on the
    // native values, the witness does not satisfy the circuit, and the
    // prover gives no proof that verifies.
    let places = [
        // The output claim.
        (2 + 3, "keccak work"),
        // The first coefficient of the first round of the layer of round 23.
        (2 + 16 + 7, "keccak last layer"),
        // A value at the end of a lower layer.
        (proof.len() / 2, "keccak work"),
        // The last nonce.
        (proof.len() - 2, "keccak work"),
    ];
    for (at, label) in places {
        let mut changed = proof.clone();
        changed[at] ^= 2;
        assert!(
            keccak_gkr_core(COUNT, &changed, &mut NativeTranscript::sponge(DOMAIN)).is_none(),
            "byte {at}"
        );
        let (v, _) = build(&changed);
        let witness = Witness::new(v).expect("finish");
        assert!(
            witness.failures.iter().any(|failure| failure == label),
            "byte {at}: {:?}",
            witness.failures
        );
        assert!(!witness.satisfied(), "byte {at}");
        if at == 2 + 16 + 7 {
            let proved = outer.prove(&witness);
            assert!(
                !proved.is_ok_and(|bytes| outer.verify(&witness.pallas.instance(), &bytes)),
                "byte {at}"
            );
        }
    }
}
