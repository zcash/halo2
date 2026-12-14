//! Proofs of a circuit that Hinoki synthesizes with its own layouters.

use pasta_curves::pallas::Base as Fp;

use super::super::{HinokiKey, HinokiProof, OpeningProfile};
use crate::plonk::hinoki::circuit::layouter::tests::Sum;

fn key() -> HinokiKey {
    HinokiKey::from_circuit(
        &Sum::default(),
        b"test segments",
        None,
        OpeningProfile {
            ladder: "beep-mask-pallas-compact:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap()
}

#[test]
fn a_circuit_with_a_segment_is_proved_without_a_floor_planner() {
    let key = key();
    for (a, w) in [(5, 9), (u32::MAX, 9)] {
        let public = [Sum::public(a, w)];
        let proof = key.prove_circuit(&Sum::of(a, w), &[&public]).unwrap();
        let proof = HinokiProof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(&[&public], &proof));

        // The proof is of this sum and of no other.
        let other = [public[0] + Fp::from(Sum::SCALE)];
        assert!(!key.verify(&[&other], &proof));
        assert!(key.prove_circuit(&Sum::of(a, w), &[&other]).is_err());
    }
}

#[test]
fn the_key_does_not_depend_on_the_witness() {
    let with_witness = HinokiKey::from_circuit(
        &Sum::of(5, 9),
        b"test segments",
        None,
        OpeningProfile {
            ladder: "beep-mask-pallas-compact:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap();
    assert_eq!(key().key_digest(), with_witness.key_digest());
}
