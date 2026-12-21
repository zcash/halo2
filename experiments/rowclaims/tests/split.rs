//! The split of the verifier for a key with product rows, end to end.
//!
//! `steps` checks: the verifier accepts, a wrong public value fails, the
//! core and settle accept, 64 changed proof bytes fail in the core or in
//! settle, a fold of the claims of two proofs settles, a fold proof for
//! another claim order and a changed fold proof fail, and one step of a
//! chain settles.

use halo2_proofs::plonk::{
    bitz::{Key, OpeningProfile},
    Circuit,
};
use rowclaims::{statement, steps};
use verifier::{
    inner,
    outer::{Outer, Witness},
    step,
};

const LADDER: &str = "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp";

/// The statement of `experiments/gfrows` with 1,024 product rows and
/// 3,000 AND gates on bits of its words.
#[test]
fn rows_and_gates_verify_with_core_and_settle() {
    let proofs: Vec<_> = (0..2)
        .map(|variant| statement(1 << 10, 3000, variant))
        .collect();
    let key = Key::from_circuit_with_binary(
        5,
        &proofs[0].cells.without_witnesses(),
        b"experiment row claims",
        None,
        proofs[0].binary.clone(),
        OpeningProfile {
            ladder: LADDER,
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .expect("compile");
    assert!(key.defers() && key.gf_row_count() == 1 << 10);
    let proofs: Vec<_> = proofs
        .iter()
        .map(|s| {
            let proof = key
                .prove_circuit_with_binary(&s.cells, &[&s.instance], &s.inputs)
                .expect("prove");
            (s.instance.clone(), proof.to_bytes())
        })
        .collect();
    steps(&key, "test rows and gates", &proofs, true);
}

/// The outer statement of `experiments/verifier` for the small child: a
/// circuit that verifies the core of a Hinoki proof. Its own proof now
/// has a core. The test needs about 4 GB and one minute.
#[test]
#[ignore = "slow: builds the verifier circuit and proves it"]
fn outer_statement_verifies_with_core_and_settle() {
    let statement = inner::statement(&inner::message(2), inner::RECURSION_LADDER).expect("inner");
    let layout = statement.key.recursion_layout().expect("layout");
    let proof = statement.prove().expect("inner proof");
    let v = step::build("claims", &layout, &statement, &proof).expect("build");
    let witness = Witness::new(v).expect("finish");
    assert!(witness.failures.is_empty());
    let outer = Outer::compile(&witness, LADDER).expect("compile");
    assert!(outer.key.defers() && outer.key.gf_row_count() == witness.counts.gf_rows);
    let bytes = outer.prove(&witness).expect("prove");
    steps(
        &outer.key,
        "test outer",
        &[(witness.pallas.instance(), bytes)],
        false,
    );
}
