//! M0: the inner statement, its proof, the map of the proof bytes and the
//! counts of `verify_core`.
//!
//! Run: `m0 [blocks] [ladder]`. With the feature `count` and the variable
//! `HALO2_BITZ_COUNT=1`, the core prints its counts.

use std::time::Instant;

use halo2_proofs::plonk::bitz::Proof;
use verifier::{inner, map};

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let args: Vec<String> = std::env::args().collect();
    let blocks: usize = args.get(1).map_or(2, |text| text.parse().expect("blocks"));
    let ladder = args.get(2).map_or(inner::RECURSION_LADDER, String::as_str);
    let message = inner::message(blocks);
    let start = Instant::now();
    let statement = inner::statement(&message, ladder).expect("the inner statement");
    println!(
        "inner blocks={blocks} ladder={ladder} bits={} and_gates={} key_ms={:.1}",
        statement.counts.bits,
        statement.counts.and_gates,
        start.elapsed().as_secs_f64() * 1e3
    );
    let layout = statement.key.recursion_layout().expect("a clear profile");
    println!("{layout:#?}");
    let start = Instant::now();
    let bytes = statement.prove().expect("prove");
    let prove_ms = start.elapsed().as_secs_f64() * 1e3;
    let proof = Proof::from_bytes(&statement.key, &bytes).expect("decode");
    let start = Instant::now();
    let claims = statement
        .key
        .verify_core(&[&statement.instance], &proof)
        .expect("the core accepts");
    let core_ms = start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    assert!(statement.key.settle(&claims), "settle accepts");
    let settle_ms = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "proof bytes={} prove_ms={prove_ms:.1} core_ms={core_ms:.3} settle_ms={settle_ms:.1} claim_gf={} claim_pallas={}",
        bytes.len(),
        claims.field_elements(),
        claims.pallas_field_elements()
    );
    let map = map::proof_map(&layout).expect("a covered key");
    let mut by_part = std::collections::BTreeMap::new();
    for segment in &map {
        println!(
            "map {:6} {:6} {:?} {}",
            segment.start, segment.len, segment.part, segment.name
        );
        *by_part.entry(segment.part).or_insert(0usize) += segment.len;
    }
    let end = map.last().map_or(0, |segment| segment.start + segment.len);
    assert_eq!(end, bytes.len(), "the map covers the proof");
    for (part, len) in by_part {
        println!("part {part:?} bytes={len}");
    }
    println!("stream lengths {:?}", map::stream_lengths(&layout));
}
