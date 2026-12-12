//! The split of the verifier for a key with Keccak permutations, through
//! the public interface.
//!
//! `steps` checks: the verifier accepts, a wrong public value fails, the
//! core and settle accept, 64 changed proof bytes fail in the core or in
//! settle, a fold of the claims of two proofs settles, a fold proof for
//! another claim order and a changed fold proof fail, and one step of a
//! chain settles.

use halo2_proofs::plonk::{
    bitz::{Key, OpeningProfile, Proof},
    Circuit,
};
use keccakclaims::permutations;
use rowclaims::steps;

const LADDER: &str = "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3";

/// A sponge of 20 permutations (the GKR pads them to 32), with two witnesses.
#[test]
fn permutations_verify_with_core_and_settle() {
    let statements: Vec<_> = (0..2)
        .map(|variant| permutations(20, true, variant))
        .collect();
    let key = Key::from_circuit_with_binary(
        5,
        &statements[0].cells.without_witnesses(),
        b"experiment keccak claims",
        None,
        statements[0].binary.clone(),
        OpeningProfile {
            ladder: LADDER,
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .expect("compile");
    assert!(key.defers() && key.keccak_count() == 20);
    let proofs: Vec<_> = statements
        .iter()
        .map(|s| {
            let proof = key
                .prove_circuit_with_binary(&s.cells, &[&s.instance], &s.inputs)
                .expect("prove");
            (s.instance.clone(), proof.to_bytes())
        })
        .collect();
    steps(&key, "test", &proofs, true);

    // The claims as plain values: settle needs the Keccak point, and a
    // changed value of an open equation fails.
    let (instance, bytes) = &proofs[0];
    let proof = Proof::from_bytes(&key, bytes).expect("decode");
    let claims = key.verify_core(&[instance], &proof).expect("core");
    let values = claims.values().expect("values");
    let keccak = claims.keccak_values().expect("the Keccak point");
    assert_eq!(keccak.layers.len(), 23);
    assert!(!key.settle(&key.claims_from_values(&values)));
    assert!(key.settle(&key.claims_with_keccak(key.claims_from_values(&values), &keccak)));
    let mut wrong = keccak.clone();
    wrong.layers[0].lanes[0] ^= 1;
    assert!(!key.settle(&key.claims_with_keccak(key.claims_from_values(&values), &wrong)));
    let mut wrong = keccak;
    wrong.output[1][0] ^= 1;
    assert!(!key.settle(&key.claims_with_keccak(key.claims_from_values(&values), &wrong)));
}
