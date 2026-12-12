//! Measure one outer statement: build the circuit, compile the key, make
//! proofs and verify them.
//!
//! Run: `step scope=<opening|binary|core|claims> runs=<n> ladder=<outer ladder>
//! inner=<inner ladder> blocks=<n> inner_runs=<n> child=<leaf|rows> rows=<n>
//! negatives=<n> off=<choices>`. `inner=sha3` and `inner=blake3` name the
//! two recursion profiles of `inner.rs`.
//! With `HALO2_FULL_BITZ_TRACE=1` the prover prints its stages.

use std::time::Instant;

use halo2_proofs::plonk::bitz::{Key, Proof};
use pasta_curves::pallas::Base as Fp;
use verifier::{
    inner,
    outer::{Outer, Witness},
    step,
};

fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    }
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut scope = "core".to_string();
    let mut runs = 3usize;
    let mut ladder = step::OUTER_LADDER.to_string();
    let mut inner_ladder = inner::RECURSION_LADDER.to_string();
    let mut blocks = 2usize;
    let mut inner_runs = 1usize;
    let mut options = verifier::dual::Options::default();
    let mut negatives = 0usize;
    let mut child = "leaf".to_string();
    let mut child_rows = 300usize;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("scope", value)) => scope = value.into(),
            Some(("runs", value)) => runs = value.parse().expect("runs"),
            Some(("ladder", value)) => ladder = value.into(),
            Some(("inner", "sha3")) => inner_ladder = inner::SHA3_LADDER.into(),
            Some(("inner", "blake3")) => inner_ladder = inner::RECURSION_LADDER.into(),
            Some(("inner", value)) => inner_ladder = value.into(),
            Some(("inner_runs", value)) => inner_runs = value.parse().expect("inner_runs"),
            Some(("blocks", value)) => blocks = value.parse().expect("blocks"),
            Some(("negatives", value)) => negatives = value.parse().expect("negatives"),
            Some(("child", value)) => child = value.into(),
            Some(("rows", value)) => child_rows = value.parse().expect("rows"),
            // Turn off choices of the circuit: `off=region,roots,windows`.
            Some(("off", value)) => {
                for name in value.split(',') {
                    match name {
                        "region" => options.one_region = false,
                        "roots" => options.short_roots = false,
                        "windows" => options.gate_windows = false,
                        _ => panic!("unknown choice {name}"),
                    }
                }
            }
            // Turn on choices that are off by default: `on=exp,inplace`.
            Some(("on", value)) => {
                for name in value.split(',') {
                    match name {
                        "exp" => options.exp_rows = true,
                        "inplace" => options.in_place = true,
                        _ => panic!("unknown choice {name}"),
                    }
                }
            }
            _ => panic!("unknown argument {argument}"),
        }
    }
    // The child: the leaf statement, or the statement with product rows
    // and Pallas products.
    let leaf;
    let rows;
    let mut inner_ms = Vec::new();
    let (key, child_instance, proof, child_bits): (&Key, Vec<Fp>, Vec<u8>, usize) =
        match child.as_str() {
            "leaf" => {
                leaf = inner::statement(&inner::message(blocks), &inner_ladder).expect("inner");
                // The inner proof is deterministic: each run gives the same bytes.
                let mut proof = Vec::new();
                for _ in 0..inner_runs.max(1) {
                    let start = Instant::now();
                    proof = leaf.prove().expect("inner proof");
                    inner_ms.push(start.elapsed().as_secs_f64() * 1e3);
                }
                (&leaf.key, leaf.instance.clone(), proof, leaf.counts.bits)
            }
            "rows" => {
                let witness = verifier::child::rows_statement(child_rows, 24).expect("child");
                assert!(witness.satisfied(), "the child witness");
                let outer = Outer::compile(&witness, &inner_ladder).expect("child key");
                let proof = outer.prove(&witness).expect("child proof");
                let instance = witness.pallas.instance();
                let bits = witness.counts.bits;
                rows = outer;
                (&rows.key, instance, proof, bits)
            }
            _ => panic!("unknown child {child}"),
        };
    let layout = key.recursion_layout().expect("layout");
    let decoded = Proof::from_bytes(key, &proof).expect("decode");
    let start = Instant::now();
    let claims = key
        .verify_core(&[&child_instance], &decoded)
        .expect("the native core accepts");
    let core_ms = start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    assert!(key.settle(&claims), "settle accepts");
    let settle_ms = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "inner child={child} ladder={inner_ladder} bits={child_bits} proof_bytes={} claim_gf={} claim_pallas={} gf_rows={} pallas_products={} lift={:?} beep_levels={} core_ms={core_ms:.3} settle_ms={settle_ms:.1} prove_ms={}",
        proof.len(),
        claims.field_elements(),
        claims.pallas_field_elements(),
        layout.gf_row_count,
        layout.products,
        layout.sparse.as_ref().map(|lift| (lift.rows_log, lift.columns_log, lift.blocks.len())),
        layout.beep.levels.len(),
        inner_ms
            .iter()
            .map(|ms| format!("{ms:.1}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    if scope == "inner" {
        return;
    }

    let start = Instant::now();
    let v = step::build_from(
        verifier::dual::V::for_profile_with(&layout.beep, options),
        &scope,
        &layout,
        &child_instance,
        &proof,
    )
    .expect("build");
    let parts = v.parts.clone();
    let witness = Witness::new(v).expect("finish");
    let build_ms = start.elapsed().as_secs_f64() * 1e3;
    assert!(
        witness.failures.is_empty(),
        "failed: {:?}",
        witness.failures
    );
    for (name, counts) in &parts {
        println!(
            "part {name:14} bits={:9} gf_rows={:6} compressions={} permutations={}",
            counts.bits, counts.rows, counts.compressions, counts.permutations
        );
    }
    let counts = witness.counts;
    println!(
        "outer scope={scope} bits={} gf_rows={} and_gates={} pallas_rows={} compressions={} permutations={} build_ms={build_ms:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.compressions,
        counts.permutations
    );
    let start = Instant::now();
    assert!(witness.satisfied(), "the witness satisfies the circuit");
    println!("evaluate_ms={:.0}", start.elapsed().as_secs_f64() * 1e3);
    if runs == 0 {
        return;
    }
    let start = Instant::now();
    let outer = Outer::compile(&witness, &ladder).expect("compile");
    println!("key_ms={:.0}", start.elapsed().as_secs_f64() * 1e3);
    let instance = witness.pallas.instance();
    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut size = 0;
    for run in 0..runs {
        let start = Instant::now();
        let bytes = outer.prove(&witness).expect("prove");
        let prove_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        assert!(outer.verify(&instance, &bytes), "the outer proof verifies");
        let verify_ms = start.elapsed().as_secs_f64() * 1e3;
        println!(
            "run={run} bytes={} prove_ms={prove_ms:.1} verify_ms={verify_ms:.1}",
            bytes.len()
        );
        prove.push(prove_ms);
        verify.push(verify_ms);
        size = bytes.len();
        if run + 1 == runs {
            let decoded = Proof::from_bytes(&outer.key, &bytes).expect("decode");
            let core = outer.key.verify_core(&[&instance], &decoded);
            println!(
                "outer verify_core: {:?}",
                core.map(|claims| (claims.field_elements(), claims.pallas_field_elements()))
            );
        }
    }
    if scope == "claims" {
        // The end-to-end check: the outer proof verified above. Now the
        // settle step of the inner claims that it makes public.
        let (inner_public, values, row_values) =
            step::claim_values_with_rows(&layout, child_instance.len(), &instance).expect("claims");
        assert_eq!(inner_public, child_instance);
        assert_eq!(
            claims.values().as_ref(),
            Some(&values),
            "the claims of the native core"
        );
        assert_eq!(
            claims.row_values(),
            row_values,
            "the row point of the native core"
        );
        let start = Instant::now();
        let settled = key.settle(&step::claims_of(key, &values, row_values.as_ref()));
        println!(
            "end to end: outer verify accepted, public claims equal the native core, inner settle accepted={settled} settle_ms={:.1}",
            start.elapsed().as_secs_f64() * 1e3
        );
        assert!(settled, "settle accepts the public claims");
        // A changed claim value does not settle.
        let mut wrong = instance.clone();
        wrong[child_instance.len()] += Fp::from(1);
        let (_, values, row_values) =
            step::claim_values_with_rows(&layout, child_instance.len(), &wrong).expect("claims");
        assert!(
            !key.settle(&step::claims_of(key, &values, row_values.as_ref())),
            "a changed claim settles"
        );
        if let Some(mut rows) = row_values.clone() {
            // A changed coordinate of the row point does not settle.
            rows.r[0] ^= 1;
            let (_, values, _) =
                step::claim_values_with_rows(&layout, child_instance.len(), &instance)
                    .expect("claims");
            assert!(
                !key.settle(&step::claims_of(key, &values, Some(&rows))),
                "a changed row point settles"
            );
            println!("a changed row point does not settle");
        }
    }
    // Negative cases: a prover changes one bit of the inner proof and
    // finds each work nonce again. The native values must fail at a check
    // that is not a work check, the circuit must not be satisfied, and no
    // proof may verify.
    let cases: [(&str, usize, u8); 16] = [
        // Bit 254 of the claimed weight: the value is not canonical.
        ("pallas claimed values", 63, 0x40),
        ("fold sums", 12, 0x10),
        ("beep level 0 rows", 77, 0x10),
        ("rows rounds", 45, 0x10),
        ("rows product values", 3, 0x10),
        ("rows linear", 3, 0x10),
        ("pallas product rounds", 100, 0x10),
        ("pallas product values", 40, 0x10),
        ("beep level 2 rows", 17, 0x10),
        ("beep level 2 pin claims", 5, 0x10),
        ("beep level 1 rows", 40, 0x10),
        ("pallas linear", 0, 0x10),
        ("witness evaluation", 1, 0x10),
        ("fold sums", 33, 0x10),
        ("bit weight", 9, 0x10),
        ("beep last message", 500, 0x10),
    ];
    let segments = verifier::map::proof_map(&layout).expect("map");
    let present = cases.iter().filter(|(part, offset, _)| {
        segments
            .iter()
            .any(|segment| segment.name == *part && *offset < segment.len)
    });
    for &(part, offset, mask) in present.take(negatives) {
        let segment = segments
            .iter()
            .find(|segment| segment.name == part)
            .expect("the part is present");
        let mut changed = proof.clone();
        changed[segment.start + offset] ^= mask;
        let mut v = verifier::dual::V::for_profile_with(&layout.beep, options);
        v.regrind = true;
        let v = step::build_from(v, &scope, &layout, &child_instance, &changed).expect("build");
        let cheat = Witness::new(v).expect("finish");
        let mut labels = cheat.failures.clone();
        labels.dedup();
        assert!(!labels.is_empty(), "{part}: the native values pass");
        assert!(!labels[0].ends_with("work"), "{part}: a work check fails");
        assert!(!cheat.satisfied(), "{part}: the circuit is satisfied");
        let proved = match outer.prove(&cheat) {
            Err(_) => false,
            Ok(bytes) => outer.verify(&cheat.pallas.instance(), &bytes),
        };
        assert!(!proved, "{part}: a proof verifies");
        println!("negative {part} byte {offset} mask {mask:#x}, new nonces: rejected, failed checks {labels:?}");
    }
    if negatives > 0 {
        // One changed bit of each kind of private input that no proof byte holds.
        let mut kinds: Vec<(String, usize, usize)> = Vec::new();
        for entry in &witness.auxiliary {
            if !kinds.iter().any(|(name, _, _)| *name == entry.0) {
                kinds.push(entry.clone());
            }
        }
        let mut witness = witness;
        for (name, start, bits) in kinds {
            let index = start + bits - 2;
            witness.inputs[index] ^= true;
            assert!(!witness.satisfied(), "{name}: bit {index}");
            let proved = match outer.prove(&witness) {
                Err(_) => false,
                Ok(bytes) => outer.verify(&instance, &bytes),
            };
            assert!(!proved, "{name}: a proof verifies");
            witness.inputs[index] ^= true;
            println!("negative auxiliary input `{name}`: a changed bit is rejected");
        }
    }
    // The split of the outer key itself: the next level needs it.
    println!(
        "outer key layout available={} defers={} factored={:?}",
        outer.key.recursion_layout().is_some(),
        outer.key.defers(),
        outer.key.recursion_layout().map(|layout| (
            layout.factored,
            layout.lookups,
            layout.public.len()
        ))
    );
    if let Some(layout) = outer.key.recursion_layout() {
        println!(
            "outer key grid=2^{}x2^{} lift={:?} bit_log={} gates={} gate_products={} equations={} products={} gf_rows={} beep={:?}",
            layout.rows_log,
            layout.columns_log,
            layout.sparse.as_ref().map(|lift| (lift.rows_log, lift.columns_log, lift.blocks.len())),
            layout.bit_log,
            layout.gates,
            layout.gate_products,
            layout.equations,
            layout.products,
            layout.gf_rows,
            layout.beep
        );
    }
    prove.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    verify.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    println!(
        "RESULT scope={scope} ladder={ladder} bits={} gf_rows={} and_gates={} pallas_rows={} compressions={} permutations={} public={} bytes={size} prove_ms_median={:.1} prove_ms_min={:.1} verify_ms_median={:.1} peak_rss_mb={:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.compressions,
        counts.permutations,
        instance.len(),
        prove[prove.len() / 2],
        prove[0],
        verify[verify.len() / 2],
        peak_rss() as f64 / 1048576.0
    );
}
