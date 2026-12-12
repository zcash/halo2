//! Run: `keccakclaims <log2 permutations> <ladder> <chained: 0 or 1> <fold: 0 or 1>`.
//!
//! A statement of 2^k Keccak permutations. With `HALO2_BITZ_COUNT=1` (and
//! the cargo feature `count` or `count-pallas`) each step runs one time
//! and prints its counts.

use std::time::Instant;

use halo2_proofs::plonk::{
    bitz::{Key, OpeningProfile},
    Circuit,
};
use keccakclaims::permutations;
use rowclaims::steps;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args.get(1).map_or(1 << 10, |s| match s.strip_prefix("n=") {
        Some(count) => count.parse().expect("count"),
        None => 1 << s.parse::<usize>().expect("log2 permutations"),
    });
    let ladder: &str = args.get(2).map_or("beep:6-8", |s| s.as_str());
    let chained = args.get(3).is_some_and(|s| s == "1");
    let fold = args.get(4).is_some_and(|s| s == "1");
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let first = permutations(count, chained, 0);
    println!(
        "statement permutations={} binary_bits={}",
        first.binary.keccak_count(),
        first.binary.bit_count()
    );
    let key = Key::from_circuit_with_binary(
        5,
        &first.cells.without_witnesses(),
        b"experiment keccak claims",
        None,
        first.binary.clone(),
        OpeningProfile {
            ladder,
            row_log: None,
            recursive_k: 3,
            query_grinding: 18,
            final_log: 0,
        },
    )
    .expect("compile");
    let [bits, ..] = key.gate_matrix_sizes();
    println!("key log_bits={bits} defers={}", key.defers());
    let mut proofs = Vec::new();
    for variant in 0..if fold { 2 } else { 1 } {
        let s = if variant == 0 {
            None
        } else {
            Some(permutations(count, chained, variant))
        };
        let s = s.as_ref().unwrap_or(&first);
        let mut times = Vec::new();
        let mut bytes = Vec::new();
        for _ in 0..if variant == 0 { 5 } else { 1 } {
            let start = Instant::now();
            bytes = key
                .prove_circuit_with_binary(&s.cells, &[&s.instance], &s.inputs)
                .expect("prove")
                .to_bytes();
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
        println!(
            "proof variant={variant} bytes={} digest={} prove_ms_median={:.1} prove_ms_min={:.1}",
            bytes.len(),
            &blake3::hash(&bytes).to_hex()[..16],
            times[times.len() / 2],
            times[0]
        );
        proofs.push((s.instance.clone(), bytes));
    }
    let label = format!("permutations={count} chained={chained} ladder={ladder}");
    steps(&key, &label, &proofs, fold);
}
