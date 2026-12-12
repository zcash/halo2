//! Run: `keccak_outer runs=<n> blocks=<b> inner=<sha3|blake3|ladder> ladder=<outer ladder> fold=<0|1>`.
//!
//! The outer statement of `experiments/verifier` (scope `claims`): a
//! circuit that verifies the core of a Hinoki proof. With `inner=sha3` it
//! has AND gates, product rows and Keccak permutations. This binary runs
//! the split of the outer key.

use std::time::Instant;

use rowclaims::steps;
use verifier::{
    inner,
    outer::{Outer, Witness},
    step,
};

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut runs = 1usize;
    let mut blocks = 2usize;
    let mut inner_ladder = inner::SHA3_LADDER.to_string();
    let mut ladder = step::OUTER_SHA3_LADDER.to_string();
    let mut fold = false;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("runs", value)) => runs = value.parse().expect("runs"),
            Some(("blocks", value)) => blocks = value.parse().expect("blocks"),
            Some(("inner", "sha3")) => inner_ladder = inner::SHA3_LADDER.into(),
            Some(("inner", "blake3")) => inner_ladder = inner::RECURSION_LADDER.into(),
            Some(("inner", value)) => inner_ladder = value.into(),
            Some(("ladder", value)) => ladder = value.into(),
            Some(("fold", value)) => fold = value == "1",
            _ => panic!("unknown argument {argument}"),
        }
    }
    // The second witness is for another secret message of the child.
    let witness = |variant: u8| -> Witness {
        let mut message = inner::message(blocks);
        message[0] ^= variant;
        let statement = inner::statement(&message, &inner_ladder).expect("inner");
        let layout = statement.key.recursion_layout().expect("layout");
        let proof = statement.prove().expect("inner proof");
        let v = step::build("claims", &layout, &statement, &proof).expect("build");
        let witness = Witness::new(v).expect("finish");
        assert!(
            witness.failures.is_empty(),
            "failed: {:?}",
            witness.failures
        );
        witness
    };
    let start = Instant::now();
    let first = witness(0);
    let build_ms = start.elapsed().as_secs_f64() * 1e3;
    let counts = first.counts;
    println!(
        "outer bits={} gf_rows={} and_gates={} pallas_rows={} compressions={} permutations={} build_ms={build_ms:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.compressions,
        counts.permutations
    );
    let start = Instant::now();
    let outer = Outer::compile(&first, &ladder).expect("compile");
    println!("key_ms={:.0}", start.elapsed().as_secs_f64() * 1e3);
    let [bits, gates_log, products_log, gates, products] = outer.key.gate_matrix_sizes();
    println!(
        "gate_matrix log_bits={bits} log_gates={gates_log} log_products={products_log} gates={gates} products={products} defers={}",
        outer.key.defers()
    );
    let mut proofs = Vec::new();
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        bytes = outer.prove(&first).expect("prove");
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    println!(
        "proof variant=0 bytes={} digest={} prove_ms_median={:.1} prove_ms_min={:.1}",
        bytes.len(),
        &blake3::hash(&bytes).to_hex()[..16],
        times[times.len() / 2],
        times[0]
    );
    proofs.push((first.pallas.instance(), bytes));
    drop(first);
    if fold {
        let second = witness(1);
        let bytes = outer.prove(&second).expect("prove");
        println!("proof variant=1 bytes={}", bytes.len());
        proofs.push((second.pallas.instance(), bytes));
    }
    let label = format!("outer blocks={blocks} inner={inner_ladder} ladder={ladder}");
    steps(&outer.key, &label, &proofs, fold);
}
