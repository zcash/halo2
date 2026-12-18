//! The second level: a circuit that verifies a proof of the verifier
//! circuit.
//!
//! 1. The leaf statement and its proof.
//! 2. Level 1: the verifier circuit for the leaf proof, proved with the
//!    recursion profile.
//! 3. Level 2: the verifier circuit for the proof of level 1. The binary
//!    prints its bits by part. With `prove=1` it proves and verifies the
//!    statement and settles the claims of level 1 and of the leaf.
//!
//! Run: `level2 leaf=<ladder of the leaf> middle=<ladder of level 1>
//! ladder=<ladder of level 2> prove=<0|1> runs=<n> negatives=<n>`.
//! `leaf=sha3` selects SHA3 in each hash role of the leaf and of level 1.
//! A negative case changes one byte of the proof of level 1, finds each
//! work nonce again and builds the circuit of level 2 for it.

use std::time::Instant;

use halo2_proofs::plonk::bitz::{memprobe, Proof};
use verifier::{
    dual::{Options, V},
    inner,
    outer::{Outer, Witness},
    step,
};

// EXPERIMENT (prover memory): the allocator that counts the heap bytes.
#[cfg(feature = "memprobe")]
#[global_allocator]
static PROBE: memprobe::Probe = memprobe::Probe;

fn peak_rss_mb() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    let bytes = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    };
    bytes as f64 / 1048576.0
}

/// The number of words of a Keccak point of a proof.
fn keccak_words(keccak: &halo2_proofs::plonk::bitz::recursion_api::KeccakClaimValues) -> usize {
    let points = keccak.output.iter().chain(&keccak.input);
    points.map(Vec::len).sum::<usize>() + 1 + 27 * keccak.layers.len()
}

fn print_parts(name: &str, v: &V) {
    for (part, counts) in &v.parts {
        println!(
            "{name} part {part:17} bits={:9} gf_rows={:6} compressions={} permutations={}",
            counts.bits, counts.rows, counts.compressions, counts.permutations
        );
    }
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let recursion = "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp";
    let mut leaf_ladder = inner::RECURSION_LADDER.to_string();
    let mut middle = format!("{recursion}+third=3/8+lift10");
    let mut ladder = "beep:6-8+third=3/8".to_string();
    let mut prove = false;
    let mut runs = 1usize;
    // EXPERIMENT (exponent rows): the choices of the two circuits.
    // `exp1`, `exp2`: a power is an exponent row at level 1, at level 2.
    // `inplace1`, `inplace2`: the key reads bound cells in place.
    // The level 2 circuit does not replay the GKR of exponent rows of the
    // level 1 proof. So `exp1=1` stops at the map of the level 1 proof.
    let mut options1 = Options::default();
    let mut options2 = Options::default();
    // `key=1` with `prove=0`: compile the key of level 2 and stop. The key
    // prints its relation and, with the trace, the live blocks of its lift.
    let mut key_only = false;
    let mut negatives = 0usize;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("key", value)) => key_only = value == "1",
            Some(("exp1", value)) => options1.exp_rows = value == "1",
            Some(("exp2", value)) => options2.exp_rows = value == "1",
            Some(("inplace1", value)) => options1.in_place = value == "1",
            Some(("inplace2", value)) => options2.in_place = value == "1",
            Some(("leaf", "sha3")) => {
                leaf_ladder = inner::SHA3_LADDER.into();
                middle = format!("{}+third=3/8+lift9", step::OUTER_SHA3_LADDER);
                ladder = step::OUTER_LADDER.into();
            }
            Some(("leaf", value)) => leaf_ladder = value.into(),
            Some(("negatives", value)) => negatives = value.parse().expect("negatives"),
            Some(("middle", value)) => middle = value.into(),
            Some(("ladder", value)) => ladder = value.into(),
            Some(("prove", value)) => prove = value == "1",
            Some(("runs", value)) => runs = value.parse().expect("runs"),
            _ => panic!("unknown argument {argument}"),
        }
    }

    // The leaf.
    let leaf = inner::statement(&inner::message(2), &leaf_ladder).expect("leaf");
    let leaf_layout = leaf.key.recursion_layout().expect("layout");
    let leaf_proof = leaf.prove().expect("leaf proof");
    memprobe::mark("leaf: key and proof");
    println!(
        "leaf bits={} proof_bytes={}",
        leaf.counts.bits,
        leaf_proof.len()
    );

    // Level 1.
    let start = Instant::now();
    let v = step::build_from(
        V::for_profile_with(&leaf_layout.beep, options1),
        "claims",
        &leaf_layout,
        &leaf.instance,
        &leaf_proof,
    )
    .expect("level 1");
    print_parts("level1", &v);
    memprobe::mark("level 1: circuit build");
    let witness = Witness::new(v).expect("finish");
    memprobe::mark("level 1: witness finish");
    assert!(witness.failures.is_empty(), "{:?}", witness.failures);
    println!("level1 bound bits by source: {:?}", witness.bound_bits);
    let counts = witness.counts;
    println!(
        "level1 bits={} gf_rows={} and_gates={} pallas_rows={} compressions={} permutations={} build_ms={:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.compressions,
        counts.permutations,
        start.elapsed().as_secs_f64() * 1e3
    );
    let start = Instant::now();
    let level1 = Outer::compile(&witness, &middle).expect("level 1 key");
    memprobe::mark("level 1: key compilation");
    println!("level1 key_ms={:.0}", start.elapsed().as_secs_f64() * 1e3);
    let instance1 = witness.pallas.instance();
    let start = Instant::now();
    let proof1 = level1.prove(&witness).expect("level 1 proof");
    memprobe::mark("level 1: prove end");
    let prove_ms = start.elapsed().as_secs_f64() * 1e3;
    drop(witness);
    memprobe::mark("level 1: witness dropped");
    let layout1 = level1.key.recursion_layout().expect("layout");
    let decoded = Proof::from_bytes(&level1.key, &proof1).expect("decode");
    let start = Instant::now();
    let claims1 = level1
        .key
        .verify_core(&[&instance1], &decoded)
        .expect("the native core of level 1 accepts");
    let core_ms = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "level1 ladder={middle} proof_bytes={} prove_ms={prove_ms:.0} core_ms={core_ms:.2} public={} claim_gf={} claim_pallas={} equations={} products={} gf_rows={} keccak={} gates={} lift={:?} bit_log={} beep_levels={} final_log={}",
        proof1.len(),
        instance1.len(),
        claims1.field_elements(),
        claims1.pallas_field_elements(),
        layout1.equations,
        layout1.products,
        layout1.gf_row_count,
        layout1.keccak_count,
        layout1.gates,
        layout1
            .sparse
            .as_ref()
            .map(|lift| (lift.rows_log, lift.columns_log, lift.blocks.len())),
        layout1.bit_log,
        layout1.beep.levels.len(),
        layout1.beep.final_log,
    );

    // Level 2.
    let start = Instant::now();
    let v = step::build_from(
        V::for_profile_with(&layout1.beep, options2),
        "claims",
        &layout1,
        &instance1,
        &proof1,
    )
    .expect("level 2");
    print_parts("level2", &v);
    memprobe::mark("level 2: core of level 1 and circuit build");
    let failures = v.failures.clone();
    let witness = Witness::new(v).expect("finish");
    memprobe::mark("level 2: witness finish");
    assert!(failures.is_empty(), "level 2 failed: {failures:?}");
    println!("level2 bound bits by source: {:?}", witness.bound_bits);
    let counts = witness.counts;
    println!(
        "level2 bits={} gf_rows={} and_gates={} pallas_rows={} compressions={} permutations={} public={} build_ms={:.0} of_2^25={:.2} peak_rss_mb={:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.compressions,
        counts.permutations,
        witness.pallas.instance().len(),
        start.elapsed().as_secs_f64() * 1e3,
        counts.bits as f64 / (1u64 << 25) as f64,
        peak_rss_mb()
    );
    if !prove {
        if key_only {
            let start = Instant::now();
            let level2 = Outer::compile(&witness, &ladder).expect("level 2 key");
            println!(
                "level2 key_ms={:.0} cells_in_place={:?} peak_rss_mb={:.0}",
                start.elapsed().as_secs_f64() * 1e3,
                level2.key.cells_in_place(),
                peak_rss_mb()
            );
        }
        return;
    }
    let start = Instant::now();
    assert!(witness.satisfied(), "the witness of level 2");
    memprobe::mark("level 2: witness check");
    println!(
        "level2 evaluate_ms={:.0}",
        start.elapsed().as_secs_f64() * 1e3
    );
    let start = Instant::now();
    let level2 = Outer::compile(&witness, &ladder).expect("level 2 key");
    memprobe::mark("level 2: key compilation");
    println!(
        "level2 key_ms={:.0} peak_rss_mb={:.0}",
        start.elapsed().as_secs_f64() * 1e3,
        peak_rss_mb()
    );
    let instance2 = witness.pallas.instance();
    let mut proof2 = Vec::new();
    for run in 0..runs {
        let start = Instant::now();
        proof2 = level2.prove(&witness).expect("level 2 proof");
        memprobe::mark("level 2: prove end");
        let prove_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        assert!(
            level2.verify(&instance2, &proof2),
            "the proof of level 2 verifies"
        );
        memprobe::mark("level 2: verify");
        println!(
            "level2 run={run} ladder={ladder} proof_bytes={} prove_ms={prove_ms:.0} verify_ms={:.0} peak_rss_mb={:.0}",
            proof2.len(),
            start.elapsed().as_secs_f64() * 1e3,
            peak_rss_mb()
        );
    }
    drop(witness);
    // A changed public value is another statement.
    let mut wrong = instance2.clone();
    wrong[0] += pasta_curves::pallas::Base::from(1);
    assert!(!level2.verify(&wrong, &proof2), "a changed public value");

    // The chain of settle steps. The public values of level 2 are the
    // public values of level 1 and the claims of the proof of level 1.
    let (public1, split1) =
        step::split_claims(&layout1, instance1.len(), &instance2).expect("claims");
    assert_eq!(public1, instance1, "the public values of level 1");
    assert_eq!(
        step::ChildClaims::of(&claims1).as_ref(),
        Some(&split1),
        "the claims of the native core of level 1"
    );
    let start = Instant::now();
    let settled1 = level1.key.settle(&split1.claims(&level1.key));
    println!(
        "settle of the claims of level 1: accepted={settled1} ms={:.0} claim words: gates and rows {} keccak {}",
        start.elapsed().as_secs_f64() * 1e3,
        claims1.field_elements() - split1.keccak.as_ref().map_or(0, keccak_words),
        split1.keccak.as_ref().map_or(0, keccak_words),
    );
    assert!(settled1);
    // The public values of level 1 are the public inputs of the leaf and
    // the claims of the leaf proof.
    let (leaf_public, leaf_split) =
        step::split_claims(&leaf_layout, leaf.instance.len(), &public1).expect("claims");
    assert_eq!(leaf_public, leaf.instance, "the public inputs of the leaf");
    let start = Instant::now();
    let settled0 = leaf.key.settle(&leaf_split.claims(&leaf.key));
    println!(
        "settle of the claims of the leaf: accepted={settled0} ms={:.1}",
        start.elapsed().as_secs_f64() * 1e3
    );
    assert!(settled0);
    // A changed claim of level 1 does not settle.
    let mut wrong = instance2.clone();
    wrong[instance1.len()] += pasta_curves::pallas::Base::from(1);
    let (_, split) = step::split_claims(&layout1, instance1.len(), &wrong).expect("claims");
    assert!(!level1.key.settle(&split.claims(&level1.key)));
    if let Some(keccak) = &split1.keccak {
        // A changed value of the Keccak point does not settle: the output
        // point, the challenge, and one open equation.
        let mut wrong = split1.clone();
        wrong.keccak.as_mut().expect("keccak").output[1][3] ^= 1;
        assert!(!level1.key.settle(&wrong.claims(&level1.key)));
        let mut wrong = split1.clone();
        wrong.keccak.as_mut().expect("keccak").eta ^= 1;
        assert!(!level1.key.settle(&wrong.claims(&level1.key)));
        let mut wrong = split1.clone();
        wrong.keccak.as_mut().expect("keccak").layers[7].value ^= 1;
        assert!(!level1.key.settle(&wrong.claims(&level1.key)));
        println!(
            "three changed values of the Keccak point ({} words) do not settle",
            keccak_words(keccak)
        );
    }

    // Negative cases: a prover changes one byte of the proof of level 1
    // and finds each work nonce again. The native values must fail at a
    // check that is not a work check, the circuit must not be satisfied,
    // and no proof may verify.
    let cases: [(&str, usize, u8); 8] = [
        ("exps layer 6", 40, 0x10),
        ("exps root", 3, 0x10),
        ("keccak layer 23", 5, 0x10),
        ("keccak layer 9", 300, 0x10),
        ("keccak output claim", 3, 0x10),
        ("rows rounds", 45, 0x10),
        ("beep level 2 rows", 17, 0x10),
        ("fold sums", 12, 0x10),
    ];
    let segments = verifier::map::proof_map(&layout1).expect("map");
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
        let mut changed = proof1.clone();
        changed[segment.start + offset] ^= mask;
        let mut v = V::for_profile_with(&layout1.beep, options2);
        v.regrind = true;
        let v = step::build_from(v, "claims", &layout1, &instance1, &changed).expect("build");
        let cheat = Witness::new(v).expect("finish");
        let mut labels = cheat.failures.clone();
        labels.dedup();
        assert!(!labels.is_empty(), "{part}: the native values pass");
        assert!(!labels[0].ends_with("work"), "{part}: a work check fails");
        assert!(!cheat.satisfied(), "{part}: the circuit is satisfied");
        let proved = match level2.prove(&cheat) {
            Err(_) => false,
            Ok(bytes) => level2.verify(&cheat.pallas.instance(), &bytes),
        };
        assert!(!proved, "{part}: a proof verifies");
        println!("negative {part} byte {offset} mask {mask:#x}, new nonces: rejected, failed checks {labels:?}");
    }
    println!(
        "RESULT level2 bits={} proof_bytes={} public={} second level: verify accepted, settle of level 1 accepted, settle of the leaf accepted peak_rss_mb={:.0}",
        counts.bits,
        proof2.len(),
        instance2.len(),
        peak_rss_mb()
    );
}
