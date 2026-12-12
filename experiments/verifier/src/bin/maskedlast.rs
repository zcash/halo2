//! EXPERIMENT (masked last proof): a proof of the step circuit in a masked
//! profile, verified natively.
//!
//! 1. The search for the fixed point of the sizes, as `selfline` does it.
//! 2. The witness of a first step. A first step is a proof of the step
//!    circuit: a later step has the same circuit and the same sizes.
//! 3. For each profile of the list: a key of the same circuit with this
//!    profile, a proof, the whole native verifier, and one wrong public
//!    value.
//!
//! Run: `maskedlast on=exp,inplace step=<ladder of a step>
//! last=<ladder>,<ladder>,... runs=<n> rounds=<n>`.

use std::time::Instant;

use ff::Field;
use halo2_proofs::plonk::bitz::recursion_api::KeyLayout;
use pasta_curves::pallas::Base as Fp;
use verifier::{
    closed::{self, Step},
    dual::Options,
    fold::Sizes,
    inner,
    line::{proof_len, State},
    outer::{Outer, Witness},
    step,
};

/// The processor time of this process, in milliseconds. Other work runs
/// on the laptop, so the time of the clock is not a stable measure. With
/// one thread, the processor time is the time of an idle laptop.
fn cpu_ms() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    let usage = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init()
    };
    let ms = |time: libc::timeval| time.tv_sec as f64 * 1e3 + time.tv_usec as f64 / 1e3;
    ms(usage.ru_utime) + ms(usage.ru_stime)
}

fn peak_rss_mb() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    let bytes = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    };
    bytes as f64 / 1048576.0
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

/// Two layouts are equal but for the digest of the relation.
fn same_sizes(a: &KeyLayout, b: &KeyLayout) -> bool {
    let mut a = a.clone();
    a.digest = b.digest;
    a == *b
}

/// The circuit of a first step for a child of the given layout.
fn first_step(options: Options, layout: &KeyLayout, key_digest: [u8; 32]) -> Witness {
    let built = closed::step(&Step {
        options,
        layout,
        first: true,
        key_digest,
        child_public: &vec![Fp::from(0); layout.public.len()],
        proof: &vec![0; proof_len(layout).expect("map")],
        previous: State::start(),
        note: [0x11; 32],
        claim: &closed::zero_claim(layout),
        fold_proof: &vec![0; closed::fold_proof_len(&Sizes::of(layout))],
        pallas_claim: &closed::zero_pallas_claim(layout),
        pallas_fold_proof: &vec![0; closed::pallas_fold_proof_len(layout)],
        regrind: false,
        extra_bound_bits: 0,
        align_bound_region: false,
    })
    .expect("a first step");
    Witness::new(built.v).expect("finish")
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut step_profile = format!("{}+third=4/8+lift11", step::OUTER_SHA3_LADDER);
    let mut last = vec![String::from("beep:6-8+lift11")];
    let mut rounds = 8usize;
    let mut runs = 3usize;
    let mut options = Options::default();
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("step", value)) => step_profile = value.into(),
            Some(("last", value)) => last = value.split(',').map(String::from).collect(),
            Some(("rounds", value)) => rounds = value.parse().expect("rounds"),
            Some(("runs", value)) => runs = value.parse().expect("runs"),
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

    // 1. The fixed point of the sizes.
    let leaf = inner::statement(&inner::message(2), inner::SHA3_LADDER).expect("leaf");
    let mut layout = leaf.key.recursion_layout().expect("layout");
    drop(leaf);
    println!("search step profile={step_profile} options={options:?}");
    let mut found = None;
    for round in 1..=rounds {
        let start = Instant::now();
        let witness = first_step(options, &layout, [0; 32]);
        let outer = Outer::compile(&witness, &step_profile).expect("key");
        let next = outer.key.recursion_layout().expect("layout");
        let stable = same_sizes(&next, &layout);
        println!(
            "search round={round} bits={} gf_rows={} permutations={} stable={stable} ms={:.0}",
            outer.counts.bits,
            outer.counts.gf_rows,
            outer.counts.permutations,
            ms(start)
        );
        layout = next;
        if stable {
            found = Some(outer);
            break;
        }
    }
    let Some(step_key) = found else {
        println!("RESULT no fixed point in {rounds} rounds");
        return;
    };
    let digest = layout.digest;

    // 2. The witness of a first step of the step key.
    let start = Instant::now();
    let witness = first_step(options, &layout, digest);
    assert!(witness.satisfied(), "the witness of a first step");
    let public = witness.pallas.instance();
    let counts = witness.counts;
    println!(
        "step bits={} gf_rows={} and_gates={} pallas_rows={} permutations={} public={} build_ms={:.0}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.permutations,
        public.len(),
        ms(start)
    );
    assert_eq!(
        Outer::compile(&witness, &step_profile)
            .expect("key")
            .key
            .circuit_digest(),
        step_key.key.circuit_digest(),
        "the circuit of the witness is the step circuit"
    );
    drop(step_key);

    // 3. The last proof in each profile.
    for profile in &last {
        let start = Instant::now();
        let outer = match Outer::compile(&witness, profile) {
            Ok(outer) => outer,
            Err(error) => {
                println!("RESULT last profile={profile} no key: {error:?}");
                continue;
            }
        };
        let key_ms = ms(start);
        // The digest of the relation does not depend on the profile.
        let same_circuit = outer.key.circuit_digest() == digest;
        println!("last profile={profile} key_ms={key_ms:.0} same_circuit_digest={same_circuit}");
        let mut prove = Vec::new();
        let mut verify = Vec::new();
        let mut sizes = Vec::new();
        for run in 0..runs {
            let (start, cpu) = (Instant::now(), cpu_ms());
            let proof = outer.prove(&witness).expect("proof");
            let prove_wall_ms = ms(start);
            let prove_ms = cpu_ms() - cpu;
            let cpu = cpu_ms();
            assert!(outer.verify(&public, &proof), "the last verifier");
            let verify_ms = cpu_ms() - cpu;
            if run == 0 {
                let mut wrong = public.clone();
                wrong[3] += Fp::ONE;
                assert!(!outer.verify(&wrong, &proof), "a wrong state digest");
            }
            println!(
                "last profile={profile} run={run} bytes={} prove_cpu_ms={prove_ms:.0} verify_cpu_ms={verify_ms:.0} prove_wall_ms={prove_wall_ms:.0}",
                proof.len()
            );
            prove.push(prove_ms);
            verify.push(verify_ms);
            sizes.push(proof.len());
        }
        prove.sort_by(|a, b| a.partial_cmp(b).expect("a time"));
        verify.sort_by(|a, b| a.partial_cmp(b).expect("a time"));
        sizes.sort();
        println!(
            "RESULT last profile={profile} bits={} bytes_median={} prove_cpu_ms_median={:.0} verify_cpu_ms_median={:.0} prove_cpu_ms_min={:.0} verify_cpu_ms_min={:.0} peak_rss_mb={:.0}",
            counts.bits,
            sizes[sizes.len() / 2],
            prove[prove.len() / 2],
            verify[verify.len() / 2],
            prove[0],
            verify[0],
            peak_rss_mb()
        );
    }
}
