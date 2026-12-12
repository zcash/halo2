//! EXPERIMENT (exponent rows): measure N powers of the generator of
//! GF(2^128) with an exponent of private bits, as exponent rows or as
//! windows of AND gates and product rows (`lift::power`).
//!
//! Run: `exprows log=<log2 N> bits=<exponent bits> mode=<rows|windows>
//! runs=<n> ladder=<ladder>`. With a ladder that has the switch `defer`,
//! the binary also runs the core and settle. Build with `--features count`
//! and set `HALO2_BITZ_COUNT=1` to see the counts of the core.

use std::time::Instant;

use halo2_proofs::plonk::bitz::Proof;
use pasta_curves::pallas::Base as Fp;
use verifier::{
    dual::{Options, V},
    lift,
    outer::{Outer, Witness},
};

/// A deterministic exponent for each index.
fn sample(index: u64, bits: usize) -> u128 {
    let digest = blake3::hash(&index.to_le_bytes());
    let word = u128::from_le_bytes(digest.as_bytes()[..16].try_into().expect("16 bytes"));
    word >> (128 - bits)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let (mut log, mut bits, mut runs) = (10usize, 86usize, 3usize);
    let mut mode = "rows".to_string();
    let mut ladder = "beep:6-8".to_string();
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("log", value)) => log = value.parse().expect("log"),
            Some(("bits", value)) => bits = value.parse().expect("bits"),
            Some(("runs", value)) => runs = value.parse().expect("runs"),
            Some(("mode", value)) => mode = value.into(),
            Some(("ladder", value)) => ladder = value.into(),
            _ => panic!("unknown argument {argument}"),
        }
    }
    assert!((1..=128).contains(&bits), "an exponent has 1 to 128 bits");
    let options = Options {
        exp_rows: match mode.as_str() {
            "rows" => true,
            "windows" => false,
            _ => panic!("unknown mode {mode}"),
        },
        ..Options::default()
    };
    let count = 1u64 << log;
    let started = Instant::now();
    let mut v = V::with_options(options);
    let mut first = None;
    for index in 0..count {
        let exponent = sample(index, bits);
        let bytes = exponent.to_le_bytes();
        let input = v.input_bytes(&bytes).expect("input bits");
        let power = lift::power(&mut v, &input.wires[..bits], exponent).expect("power");
        first.get_or_insert(power);
    }
    // One public cell: the low 64 bits of the first power.
    let first = first.expect("one power");
    let word = v.committed(&first).expect("word");
    let bytes = v.bytes(&word).expect("bytes");
    let cell = v
        .bound(&bytes.wires[..64], Fp::from(first.value as u64))
        .expect("cell");
    v.pallas.publish(cell);
    let witness = Witness::new(v).expect("witness");
    assert!(witness.satisfied(), "the witness satisfies the circuit");
    let build_ms = started.elapsed().as_secs_f64() * 1e3;
    let counts = witness.counts;
    let inputs = 128 * count as usize;
    println!(
        "circuit mode={mode} log={log} bits={bits} witness_bits={} input_bits={inputs} bits_per_power={:.1} gf_rows={} exp_rows={} and_gates={} build_ms={build_ms:.0}",
        counts.bits,
        (counts.bits - inputs) as f64 / count as f64,
        counts.gf_rows,
        witness.binary.gf_exp_count(),
        counts.and_gates,
    );
    let started = Instant::now();
    let outer = Outer::compile(&witness, &ladder).expect("key");
    let key_ms = started.elapsed().as_secs_f64() * 1e3;
    let instance = witness.pallas.instance();
    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut proof = Vec::new();
    for _ in 0..runs {
        let started = Instant::now();
        proof = outer.prove(&witness).expect("proof");
        prove.push(started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        assert!(outer.verify(&instance, &proof), "the proof verifies");
        verify.push(started.elapsed().as_secs_f64() * 1e3);
    }
    let mut wrong = instance.clone();
    wrong[0] += Fp::from(1);
    assert!(!outer.verify(&wrong, &proof), "a wrong public value fails");
    let digest = blake3::hash(&proof);
    let core = ladder.contains("defer").then(|| {
        let decoded = Proof::from_bytes(&outer.key, &proof).expect("decode");
        let started = Instant::now();
        let claims = outer.key.verify_core(&[&instance], &decoded).expect("core");
        let core_ms = started.elapsed().as_secs_f64() * 1e3;
        let started = Instant::now();
        assert!(outer.key.settle(&claims), "settle accepts");
        (core_ms, started.elapsed().as_secs_f64() * 1e3)
    });
    let all = prove.clone();
    println!(
        "RESULT mode={mode} log={log} bits={bits} ladder={ladder} witness_bits={} bits_per_power={:.1} proof_bytes={} digest={} key_ms={key_ms:.0} prove_ms_median={:.1} prove_ms={all:.1?} verify_ms_median={:.2} core_settle_ms={core:.2?}",
        counts.bits,
        (counts.bits - inputs) as f64 / count as f64,
        proof.len(),
        &digest.to_hex()[..16],
        median(&mut prove),
        median(&mut verify),
    );
}
