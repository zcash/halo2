//! A line of steps of one step circuit on SHA3 (`src/closed.rs`).
//!
//! 1. The search for the fixed point of the sizes: the step circuit for a
//!    child of a layout gives a key, and the layout of that key is the
//!    next child. The search stops when the two layouts are equal. Then
//!    the step circuit verifies proofs of its own key.
//! 2. The start claims of a line: a true claim at a random point on the
//!    gate matrix (`Key::random_start_claim`) and on the Pallas matrices
//!    (`Key::random_pallas_start_claim`). The key evaluates its matrices
//!    there. No proof is necessary.
//! 3. The line: a first step, then steps that verify the proof before.
//! 4. The last verifier: the core of the last proof, the checks of its
//!    public values, one fold check and one settle for the gate side, and
//!    one fold check and one settle for the Pallas side. Its inputs and
//!    its work do not depend on the number of steps.
//! 5. Negative cases.
//!
//! Run: `selfline profile=<ladder of a step> steps=<n> prove=<0|1>
//! negatives=<n> rounds=<most rounds of the search> falsestart=<0|1>
//! twin=<0|1>`. `twin=1` runs a second line with the same statements and
//! new start claims, and compares the two lines at each step.
//! `extra=<n>` adds cells of one more statement that read n bits.
//! `build=full` builds each step of a line with the full bit builder and
//! runs the witness check. The default (`build=light`) is the build of a
//! prover that holds the key: the builder stores no circuit, and the
//! program compares the sizes of the build with the sizes of the key.
//! `release=0` keeps the copy of the binary circuit in the witness while
//! the prover runs (the default drops it before the proof).
//!
//! EXPERIMENT (trim checks): a line has no comparison of the fold sums
//! and a row weight of 254 bits. `on=sumcmp` and `off=w254` select the
//! older forms. The first negative case of a step moves a carry between
//! two fold sums.

use std::time::Instant;

use ff::PrimeField;
use halo2_proofs::plonk::bitz::{
    memprobe,
    recursion_api::{ClaimValues, FoldedClaimValues, KeyLayout},
    FoldInput, FoldProof, FoldedPallasValues, PallasFoldInput, PallasFoldProof, Proof,
};
use pasta_curves::pallas::Base as Fp;
use recursion::merkle::HashKind;
use verifier::{
    closed::{self, Built, Step, VALUES},
    dual::{Options, RowWeight},
    fold::Sizes,
    inner,
    line::{proof_len, State},
    outer::{Outer, Witness},
    pfold, step,
};

/// Why the last verifier refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// The proof bytes do not decode.
    Decode,
    /// The core rejects the proof for the public values.
    Core,
    /// The number of public values is not the number of a step.
    PublicCount,
    /// The flag `first` is not the flag of a line of this length.
    Flag,
    /// The public key digest is not the digest of the step key.
    KeyDigest,
    /// The public state digest is not the digest of the expected state.
    State,
    /// The accumulated claim on the gate matrix is not the claim of the
    /// public digest.
    ClaimDigest,
    /// The accumulated Pallas claim is not the claim of the public digest.
    PallasClaimDigest,
    /// The words of the accumulated claim have a wrong shape.
    ClaimShape,
    /// The check of the fold of the gate claims rejects.
    FoldCheck,
    /// The folded claim on the gate matrix does not settle.
    Settle,
    /// The check of the fold of the Pallas claims rejects.
    PallasFoldCheck,
    /// The folded Pallas claim does not settle.
    PallasSettle,
}

// EXPERIMENT (prover memory): the allocator that counts the heap bytes.
#[cfg(feature = "memprobe")]
#[global_allocator]
static PROBE: memprobe::Probe = memprobe::Probe;

// EXPERIMENT (engineering pass): another global allocator. The probe
// counts the bytes of the system allocator, so it takes none of these.
#[cfg(all(feature = "mimalloc", feature = "jemalloc"))]
compile_error!("choose one allocator: mimalloc or jemalloc");
#[cfg(all(feature = "mimalloc", not(feature = "memprobe")))]
#[global_allocator]
static MIMALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(all(feature = "jemalloc", not(feature = "memprobe")))]
#[global_allocator]
static JEMALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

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

/// Two public words from 32 bytes.
fn words(bytes: &[u8; 32]) -> [Fp; 2] {
    [0, 16].map(|at| {
        Fp::from_u128(u128::from_le_bytes(
            bytes[at..at + 16].try_into().expect("16 bytes"),
        ))
    })
}

/// The public values that a step must have.
fn expected_public(
    first: bool,
    key: &[u8; 32],
    state: &State,
    pallas: &FoldedPallasValues,
    claim: &[u128],
) -> Vec<Fp> {
    let mut public = vec![Fp::from(u64::from(first))];
    public.extend(words(key));
    public.extend(words(&state.digest_with(HashKind::Sha3)));
    public.extend(words(&closed::pallas_claim_digest(pallas)));
    public.extend(words(&closed::claim_digest(claim)));
    public
}

/// The sizes of a layout that the search compares, as text.
fn describe(layout: &KeyLayout) -> String {
    format!(
        "grid=2^{}x2^{} lift={:?} bit_log={} equations={} products={} gates={} gate_products={} gf_rows={} gf_exps={} keccak={} public={} beep_levels={} final_log={} proof_bytes={}",
        layout.rows_log,
        layout.columns_log,
        layout
            .sparse
            .as_ref()
            .map(|lift| (lift.rows_log, lift.columns_log, lift.blocks.len())),
        layout.bit_log,
        layout.equations,
        layout.products,
        layout.gates,
        layout.gate_products,
        layout.gf_row_count,
        layout.gf_exp_count,
        layout.keccak_count,
        layout.public.len(),
        layout.beep.levels.len(),
        layout.beep.final_log,
        proof_len(layout).map_or(0, |len| len),
    )
}

/// Two layouts are equal but for the digest of the relation. The digest
/// is a wire of the step circuit, not a constant.
fn same_sizes(a: &KeyLayout, b: &KeyLayout) -> bool {
    let mut a = a.clone();
    a.digest = b.digest;
    a == *b
}

fn print_parts(name: &str, built: &Built) {
    for (part, counts) in &built.v.parts {
        println!(
            "{name} part {part:17} bits={:9} gf_rows={:6} permutations={}",
            counts.bits, counts.rows, counts.permutations
        );
    }
}

struct Line {
    outer: Outer,
    layout: KeyLayout,
    options: Options,
    /// The bits that the cells of one more statement read (`extra=`).
    extra: usize,
    /// The region of the bound bits starts at a block boundary (`on=align`).
    align: bool,
}

impl Line {
    /// The circuit of a first step. With `slots_only`, the bit builder
    /// stores no circuit.
    fn first(
        &self,
        key_digest: [u8; 32],
        claim: &FoldedClaimValues,
        pallas_claim: &FoldedPallasValues,
        note: [u8; 32],
        slots_only: bool,
    ) -> Built {
        let layout = &self.layout;
        let options = Options {
            slots_only,
            ..self.options
        };
        let sizes = Sizes::of(layout);
        closed::step(&Step {
            options,
            layout,
            first: true,
            key_digest,
            child_public: &vec![Fp::from(0); layout.public.len()],
            proof: &vec![0; proof_len(layout).expect("map")],
            previous: State::start(),
            note,
            claim,
            fold_proof: &vec![0; closed::fold_proof_len(&sizes)],
            pallas_claim,
            pallas_fold_proof: &vec![0; closed::pallas_fold_proof_len(layout)],
            regrind: false,
            extra_bound_bits: self.extra,
            align_bound_region: self.align,
        })
        .expect("a first step")
    }
}

/// What the prover of a line keeps after one step.
struct Link {
    public: Vec<Fp>,
    proof: Vec<u8>,
    state: State,
    /// The accumulated claim after the step.
    claim: FoldedClaimValues,
    /// The accumulated Pallas claim after the step.
    pallas: FoldedPallasValues,
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut profile = format!("{}+third=4/8+lift11", step::OUTER_SHA3_LADDER);
    let mut steps = 3usize;
    let mut prove = true;
    let mut negatives = 0usize;
    let mut rounds = 8usize;
    // `falsestart=1`: one more line, with a false start claim on the
    // Pallas matrices. Each step proves. The last settle must refuse.
    let mut false_start = false;
    let mut twin = false;
    // `extra=<n>`: Pallas cells of one more statement read n more bits.
    // This measures the margin of the lift grid of the step.
    let mut extra = 0usize;
    // `on=align`: the region of the bits that Pallas cells read starts at
    // a block boundary of the lift grid.
    let mut align = false;
    // `on=exp,inplace`: a power is one exponent row, and the step key
    // reads its bound cells in place.
    // A line uses the short forms of the two lift checks (report
    // `experiment-trim-step-checks.md`): no comparison of a fold sum with
    // the sum of its digits, and a row weight of 254 bits. `on=sumcmp` and
    // `off=w254` select the older forms.
    let mut options = Options {
        sum_bounds: false,
        row_weight: RowWeight::Short,
        ..Options::default()
    };
    // EXPERIMENT (prover memory): `release=0` keeps the copy of the binary
    // circuit in the witness while the prover runs.
    let mut release = true;
    // EXPERIMENT (prover memory): `build=full` keeps the full bit builder
    // and the witness check for the steps of a line.
    let mut light = true;
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("profile", value)) => profile = value.into(),
            Some(("steps", value)) => steps = value.parse().expect("steps"),
            Some(("prove", value)) => prove = value == "1",
            Some(("release", value)) => release = value == "1",
            Some(("build", "light")) => light = true,
            Some(("build", "full")) => light = false,
            Some(("negatives", value)) => negatives = value.parse().expect("negatives"),
            Some(("rounds", value)) => rounds = value.parse().expect("rounds"),
            Some(("falsestart", value)) => false_start = value == "1",
            Some(("twin", value)) => twin = value == "1",
            Some(("extra", value)) => extra = value.parse().expect("extra"),
            Some(("on", value)) => {
                for name in value.split(',') {
                    match name {
                        "exp" => options.exp_rows = true,
                        "inplace" => options.in_place = true,
                        "align" => align = true,
                        "w254" => options.row_weight = RowWeight::Short,
                        "sumcmp" => options.sum_bounds = true,
                        _ => panic!("unknown choice {name}"),
                    }
                }
            }
            Some(("off", value)) => {
                for name in value.split(',') {
                    match name {
                        "sumcmp" => options.sum_bounds = false,
                        "w254" => options.row_weight = RowWeight::Canonical,
                        _ => panic!("unknown choice {name}"),
                    }
                }
            }
            _ => panic!("unknown argument {argument}"),
        }
    }
    let note = |step: usize| [0x11 * step as u8; 32];

    // 1. The fixed point of the sizes. The first child is the leaf: its
    // proof is not a proof of a step, so the first circuits of the
    // search are first steps only. No circuit of the search needs a
    // proof: a first step takes zero bytes.
    let leaf = inner::statement(&inner::message(2), inner::SHA3_LADDER).expect("leaf");
    let mut layout = leaf.key.recursion_layout().expect("layout");
    drop(leaf);
    println!("search profile={profile} options={options:?}");
    println!("search round=0 child: {}", describe(&layout));
    let mut found = None;
    memprobe::mark("search: leaf key");
    for round in 1..=rounds {
        let start = Instant::now();
        let line = Line {
            outer: Outer::compile(
                &Witness::new(
                    closed::step(&Step {
                        options,
                        layout: &layout,
                        first: true,
                        key_digest: [0; 32],
                        child_public: &vec![Fp::from(0); layout.public.len()],
                        proof: &vec![0; proof_len(&layout).expect("map")],
                        previous: State::start(),
                        note: note(1),
                        claim: &closed::zero_claim(&layout),
                        fold_proof: &vec![0; closed::fold_proof_len(&Sizes::of(&layout))],
                        pallas_claim: &closed::zero_pallas_claim(&layout),
                        pallas_fold_proof: &vec![0; closed::pallas_fold_proof_len(&layout)],
                        regrind: false,
                        extra_bound_bits: extra,
                        align_bound_region: align,
                    })
                    .expect("a step")
                    .v,
                )
                .expect("finish"),
                &profile,
            )
            .expect("key"),
            layout: layout.clone(),
            options,
            extra,
            align,
        };
        let next = line.outer.key.recursion_layout().expect("layout");
        let counts = line.outer.counts;
        let stable = same_sizes(&next, &layout);
        println!(
            "search round={round} step circuit: bits={} gf_rows={} and_gates={} pallas_rows={} permutations={} build_and_key_ms={:.0} peak_rss_mb={:.0}",
            counts.bits,
            counts.gf_rows,
            counts.and_gates,
            counts.pallas_rows,
            counts.permutations,
            ms(start),
            peak_rss_mb()
        );
        println!(
            "search round={round} its key: {} stable={stable}",
            describe(&next)
        );
        if stable {
            found = Some(Line {
                outer: line.outer,
                layout: next,
                options,
                extra,
                align,
            });
            break;
        }
        drop(line);
        layout = next;
    }
    let Some(line) = found else {
        println!("RESULT no fixed point in {rounds} rounds");
        return;
    };
    let layout = &line.layout;
    let key = &line.outer.key;
    let digest = layout.digest;
    assert!(closed::child_is_step(layout), "the child is a step");
    let sizes = Sizes::of(layout);
    let pallas_sizes = pfold::Sizes::of(layout);
    println!(
        "fixed point: the layout of the step key is the layout of its child. sizes {sizes:?} claim_words={} fold_proof_bytes={} pallas {pallas_sizes:?} pallas_claim_elements={} pallas_fold_proof_bytes={} lookups={} factored={}",
        verifier::fold::folded_len(&sizes),
        closed::fold_proof_len(&sizes),
        pallas_sizes.folded_len(),
        closed::pallas_fold_proof_len(layout),
        layout.lookups,
        layout.factored,
    );

    // The circuit at the fixed point, by part. The key of this circuit
    // is the step key: the build is the build of the search.
    memprobe::mark("search: rounds (circuit build and key of each round)");
    let start = Instant::now();
    let zero = closed::zero_claim(layout);
    let zero_pallas = closed::zero_pallas_claim(layout);
    let built = line.first(digest, &zero, &zero_pallas, note(1), false);
    memprobe::mark("fixed point: circuit build (closed::step)");
    print_parts("step", &built);
    println!(
        "step pallas fold check: pallas_rows={} bound_bits={}",
        built.pallas_fold_rows, built.pallas_fold_bound_bits
    );
    let witness = Witness::new(built.v).expect("finish");
    memprobe::mark("fixed point: witness finish (Witness::new)");
    let build_ms = ms(start);
    let counts = witness.counts;
    println!("step bound bits by source: {:?}", witness.bound_bits);
    println!(
        "step bits={} gf_rows={} and_gates={} pallas_rows={} permutations={} compressions={} public={} build_ms={build_ms:.0} of_2^25={:.3} of_2^26={:.3}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.pallas_rows,
        counts.permutations,
        counts.compressions,
        witness.pallas.instance().len(),
        counts.bits as f64 / (1u64 << 25) as f64,
        counts.bits as f64 / (1u64 << 26) as f64,
    );
    let start = Instant::now();
    let again = Outer::compile(&witness, &profile).expect("key");
    memprobe::mark("fixed point: key compilation (Outer::compile)");
    println!("step key_ms={:.0}", ms(start));
    assert_eq!(
        again.key.recursion_layout().expect("layout").digest,
        digest,
        "the key of the step circuit for the layout of the step key is the step key"
    );
    drop(again);
    println!(
        "the step circuit for a child of the step key has the step key: digest {:02x?}",
        &digest[..8]
    );
    // EXPERIMENT (prover memory): the build with a builder that stores no
    // circuit gives the input values, the Pallas rows and the sizes of
    // the full build. So it gives the same proof.
    {
        let start = Instant::now();
        let built = line.first(digest, &zero, &zero_pallas, note(1), true);
        let slots_only = Witness::new(built.v).expect("finish");
        assert!(slots_only.released, "the light build has no circuit");
        assert!(slots_only.inputs == witness.inputs, "the input values");
        assert!(slots_only.pallas == witness.pallas, "the Pallas rows");
        assert_eq!(slots_only.circuit_counts, witness.circuit_counts);
        assert_eq!(slots_only.bound_bits, witness.bound_bits);
        assert_eq!(slots_only.auxiliary, witness.auxiliary);
        slots_only.check_key(key).expect("the sizes of the key");
        witness.check_key(key).expect("the sizes of the key");
        println!(
            "the build with slots only gives the inputs ({} bits), the Pallas rows ({}) and the sizes of the full build: {:?} build_ms={:.0}",
            slots_only.inputs.len(),
            slots_only.pallas.rows(),
            slots_only.circuit_counts,
            ms(start)
        );
    }
    if !prove {
        return;
    }

    // 2. The start claims of a line: a true claim at a random point on
    // the gate matrix and on the Pallas matrices of the step key. The key
    // evaluates its matrices at the point. Each line draws new points, so
    // its accumulated claims are not a function of its proofs alone.
    assert!(witness.satisfied(), "the witness of a first step");
    drop(witness);
    let random_start = |name: &str| {
        let start = Instant::now();
        let gate = key
            .random_start_claim()
            .expect("the start claim on the gate matrix");
        let gate_ms = ms(start);
        let start = Instant::now();
        let pallas = key
            .random_pallas_start_claim()
            .expect("the start claim on the Pallas matrices");
        let pallas_ms = ms(start);
        let start = Instant::now();
        assert!(key.settle_folded(&gate), "the start claim settles");
        let settle_ms = ms(start);
        let start = Instant::now();
        assert!(
            key.settle_folded_pallas(&pallas),
            "the start claim on the Pallas matrices settles"
        );
        println!(
            "start ({name}): a true claim at a random point. gate matrix: evaluate_ms={gate_ms:.1} settle_folded_ms={settle_ms:.1}. Pallas matrices: evaluate_ms={pallas_ms:.1} settle_folded_pallas_ms={:.1}",
            ms(start)
        );
        (gate.values(), pallas.values())
    };
    memprobe::mark("before the line: second key and witness dropped");
    let (start_claim, start_pallas) = random_start("line");
    memprobe::mark("start claims");

    // 3. The line.
    // With `forced`, the prover of each fold makes the checks of the
    // fold pass for a false claim before the step.
    let run_line = |name: &str,
                    steps: usize,
                    start_claim: &FoldedClaimValues,
                    start_pallas: &FoldedPallasValues,
                    forced: bool| {
        let mut links: Vec<Link> = Vec::new();
        for index in 1..=steps {
            let start = Instant::now();
            let (built, state, fold_ms, pallas_fold_ms) = match links.last() {
                None => (
                    line.first(digest, start_claim, start_pallas, note(1), light),
                    State::start().next_with(HashKind::Sha3, &note(1)),
                    0.0,
                    0.0,
                ),
                Some(child) => {
                    // The prover folds the two claims of the child proof
                    // into the two accumulated claims.
                    memprobe::mark("line: between steps");
                    let decoded = Proof::from_bytes(key, &child.proof).expect("decode");
                    let claims = key.verify_core(&[&child.public], &decoded).expect("core");
                    memprobe::mark("line: core of the child proof");
                    let fold_start = Instant::now();
                    let before = key.folded_claim_from_values(&child.claim);
                    let inputs = [FoldInput::Folded(&before), FoldInput::Proof(&claims)];
                    let (fold_proof, folded) = if forced {
                        key.fold_forced(&inputs)
                    } else {
                        key.fold(&inputs)
                    }
                    .expect("fold");
                    memprobe::mark("line: native fold prover (gate claims)");
                    let fold_ms = ms(fold_start);
                    let fold_start = Instant::now();
                    let pallas_before = key.folded_pallas_from_values(&child.pallas);
                    let inputs = [
                        PallasFoldInput::Folded(&pallas_before),
                        PallasFoldInput::Proof(&claims),
                    ];
                    let (pallas_fold_proof, pallas_folded) = if forced {
                        key.fold_pallas_forced(&inputs)
                    } else {
                        key.fold_pallas(&inputs)
                    }
                    .expect("the fold of the Pallas claims");
                    memprobe::mark("line: native fold prover (Pallas claims)");
                    let pallas_fold_ms = ms(fold_start);
                    let built = closed::step(&Step {
                        options: Options {
                            slots_only: light,
                            ..options
                        },
                        layout,
                        first: false,
                        key_digest: digest,
                        child_public: &child.public,
                        proof: &child.proof,
                        previous: child.state,
                        note: note(index),
                        claim: &child.claim,
                        fold_proof: fold_proof.as_bytes(),
                        pallas_claim: &child.pallas,
                        pallas_fold_proof: pallas_fold_proof.as_bytes(),
                        regrind: false,
                        extra_bound_bits: extra,
                        align_bound_region: align,
                    })
                    .expect("a step");
                    assert!(
                        built.v.failures.is_empty(),
                        "{name} step {index}: {:?}",
                        built.v.failures
                    );
                    assert_eq!(
                        built.claim,
                        closed::claim_words(&folded.values()),
                        "{name} step {index}: the claim of the circuit is the claim of the native fold"
                    );
                    assert_eq!(
                        built.pallas_claim,
                        pallas_folded.values(),
                        "{name} step {index}: the Pallas claim of the circuit is the claim of the native fold"
                    );
                    (
                        built,
                        child.state.next_with(HashKind::Sha3, &note(index)),
                        fold_ms,
                        pallas_fold_ms,
                    )
                }
            };
            memprobe::mark("line: circuit build (closed::step)");
            let claim = closed::claim_values(layout, &built.claim).expect("claim");
            let pallas = built.pallas_claim.clone();
            let mut witness = Witness::new(built.v).expect("finish");
            memprobe::mark("line: witness finish (Witness::new)");
            let build_ms = ms(start) - fold_ms - pallas_fold_ms;
            let start = Instant::now();
            witness
                .check_key(key)
                .expect("the sizes of the circuit of the key");
            if !light {
                assert!(witness.satisfied(), "{name} step {index}: the witness");
            }
            memprobe::mark("line: witness check (satisfied, full build only)");
            let evaluate_ms = ms(start);
            let public = witness.pallas.instance();
            assert_eq!(
                public,
                expected_public(index == 1, &digest, &state, &pallas, &built.claim),
                "{name} step {index}: the public values"
            );
            // EXPERIMENT (prover memory): the key holds the circuit. The
            // prover does not read the copy of the witness.
            if release && !witness.released {
                witness.release_circuit();
            }
            let start = Instant::now();
            let proof = line.outer.prove(&witness).expect("proof");
            memprobe::mark("line: prove end (proof to bytes)");
            let prove_ms = ms(start);
            drop(witness);
            memprobe::mark("line: witness dropped");
            println!(
                "{name} step {index}: first={} proof_bytes={} public={} native_fold_ms={fold_ms:.0} native_pallas_fold_ms={pallas_fold_ms:.0} build_ms={build_ms:.0} evaluate_ms={evaluate_ms:.0} prove_ms={prove_ms:.0} peak_rss_mb={:.0}",
                u8::from(index == 1),
                proof.len(),
                public.len(),
                peak_rss_mb()
            );
            links.push(Link {
                public,
                proof,
                state,
                claim,
                pallas,
            });
        }
        links
    };
    let links = run_line("line", steps, &start_claim, &start_pallas, false);

    // 4. The last verifier. It has the step key, the last proof with its
    // nine public values, the state that it expects, and data beside the
    // proof: the two accumulated claims and the proofs of the two last
    // folds. No part of this depends on the number of steps.
    //
    // The prover of the two last folds.
    let last_folds = |last: &Link, forced: bool| {
        let decoded = Proof::from_bytes(key, &last.proof).expect("decode");
        let claims = key.verify_core(&[&last.public], &decoded).expect("core");
        let start = Instant::now();
        let before = key.folded_claim_from_values(&last.claim);
        let inputs = [FoldInput::Folded(&before), FoldInput::Proof(&claims)];
        let (fold, _) = if forced {
            key.fold_forced(&inputs)
        } else {
            key.fold(&inputs)
        }
        .expect("fold");
        let fold_ms = ms(start);
        let start = Instant::now();
        let pallas_before = key.folded_pallas_from_values(&last.pallas);
        let inputs = [
            PallasFoldInput::Folded(&pallas_before),
            PallasFoldInput::Proof(&claims),
        ];
        let (pallas_fold, _) = if forced {
            key.fold_pallas_forced(&inputs)
        } else {
            key.fold_pallas(&inputs)
        }
        .expect("the fold of the Pallas claims");
        let pallas_fold_ms = ms(start);
        (
            fold.as_bytes().to_vec(),
            pallas_fold.as_bytes().to_vec(),
            fold_ms,
            pallas_fold_ms,
        )
    };
    /// What the last verifier receives.
    #[derive(Clone, Copy)]
    struct Received<'a> {
        public: &'a [Fp],
        proof: &'a [u8],
        claim_words: &'a [u128],
        pallas: &'a FoldedPallasValues,
        fold_proof: &'a [u8],
        pallas_fold_proof: &'a [u8],
    }
    impl Received<'_> {
        /// The bytes of each part: the proof, the public values, the two
        /// claims and the two fold proofs.
        fn bytes(&self) -> [usize; 6] {
            [
                self.proof.len(),
                32 * self.public.len(),
                16 * self.claim_words.len(),
                32 * self.pallas.fields().count(),
                self.fold_proof.len(),
                self.pallas_fold_proof.len(),
            ]
        }
    }
    let verify = |received: &Received<'_>, steps: usize, quiet: bool| -> Result<f64, Refusal> {
        let all = Instant::now();
        let expected_state = (1..=steps).fold(State::start(), |state, index| {
            state.next_with(HashKind::Sha3, &note(index))
        });
        let public = received.public;
        // The core of the last proof.
        let start = Instant::now();
        let decoded = Proof::from_bytes(key, received.proof).ok_or(Refusal::Decode)?;
        let claims = key
            .verify_core(&[public], &decoded)
            .map_err(|_| Refusal::Core)?;
        let core_ms = ms(start);
        // The public values.
        let start = Instant::now();
        if public.len() != VALUES {
            return Err(Refusal::PublicCount);
        }
        if public[0] != Fp::from(u64::from(steps == 1)) {
            return Err(Refusal::Flag);
        }
        if public[1..3] != words(&digest) {
            return Err(Refusal::KeyDigest);
        }
        if public[3..5] != words(&expected_state.digest_with(HashKind::Sha3)) {
            return Err(Refusal::State);
        }
        if public[5..7] != words(&closed::pallas_claim_digest(received.pallas)) {
            return Err(Refusal::PallasClaimDigest);
        }
        if public[7..9] != words(&closed::claim_digest(received.claim_words)) {
            return Err(Refusal::ClaimDigest);
        }
        let public_ms = ms(start);
        // The gate side: one fold check of the accumulated claim and the
        // claim of the last proof, and one settle.
        let start = Instant::now();
        let before =
            closed::claim_values(layout, received.claim_words).ok_or(Refusal::ClaimShape)?;
        let folded = key
            .check_fold(
                &[
                    FoldInput::Folded(&key.folded_claim_from_values(&before)),
                    FoldInput::Proof(&claims),
                ],
                &FoldProof::from_bytes(received.fold_proof.to_vec()),
            )
            .map_err(|_| Refusal::FoldCheck)?;
        let fold_ms = ms(start);
        let start = Instant::now();
        if !key.settle_folded(&folded) {
            return Err(Refusal::Settle);
        }
        let settle_ms = ms(start);
        // The Pallas side: one fold check and one settle.
        let start = Instant::now();
        let pallas_folded = key
            .check_fold_pallas(
                &[
                    PallasFoldInput::Folded(&key.folded_pallas_from_values(received.pallas)),
                    PallasFoldInput::Proof(&claims),
                ],
                &PallasFoldProof::from_bytes(received.pallas_fold_proof.to_vec()),
            )
            .map_err(|_| Refusal::PallasFoldCheck)?;
        let pallas_fold_ms = ms(start);
        let start = Instant::now();
        if !key.settle_folded_pallas(&pallas_folded) {
            return Err(Refusal::PallasSettle);
        }
        let pallas_settle_ms = ms(start);
        let all_ms = ms(all);
        if !quiet {
            println!(
                "last verifier ({steps} steps): core_ms={core_ms:.2} public_checks_ms={public_ms:.2} fold_check_ms={fold_ms:.2} settle_folded_ms={settle_ms:.1} pallas_fold_check_ms={pallas_fold_ms:.2} pallas_settle_ms={pallas_settle_ms:.1} all_ms={all_ms:.1}"
            );
        }
        Ok(all_ms)
    };
    let last = links.last().expect("a step");
    let data_claim = closed::claim_words(&last.claim);
    let (last_fold, last_pallas_fold, last_fold_ms, last_pallas_fold_ms) = last_folds(last, false);
    let received = Received {
        public: &last.public,
        proof: &last.proof,
        claim_words: &data_claim,
        pallas: &last.pallas,
        fold_proof: &last_fold,
        pallas_fold_proof: &last_pallas_fold,
    };
    for _ in 0..3 {
        verify(&received, steps, false).expect("the last verifier accepts");
    }
    let bytes = received.bytes();
    println!(
        "RESULT line of {steps} steps: accepted. The last verifier receives {} bytes: proof_bytes={} public_bytes={} claim_bytes={} pallas_claim_bytes={} fold_proof_bytes={} pallas_fold_proof_bytes={}. Bytes for each earlier proof: 0. last_fold_prover_ms={last_fold_ms:.0} last_pallas_fold_prover_ms={last_pallas_fold_ms:.0} peak_rss_mb={:.0}",
        bytes.iter().sum::<usize>(),
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        peak_rss_mb()
    );
    // The Pallas claim of the last proof alone: the settle of one proof.
    {
        let decoded = Proof::from_bytes(key, &last.proof).expect("decode");
        let claims = key.verify_core(&[&last.public], &decoded).expect("core");
        let only = ClaimValues {
            gates: None,
            pallas: claims.values().and_then(|values| values.pallas),
        };
        let start = Instant::now();
        assert!(key.settle(&key.claims_from_values(&only)));
        println!(
            "for comparison: the settle of the Pallas claim of one proof: {:.1} ms",
            ms(start)
        );
    }

    // A second line with the same statements and new start claims. The
    // two lines have the same flag, key digest and state digest. Each
    // other published value differs at each step. A third line with the
    // start claims of the first line gives the claims of the first line
    // again: without new start claims a line is a function of its
    // statements.
    if twin {
        let (twin_claim, twin_pallas) = random_start("twin");
        let twins = run_line("twin", steps, &twin_claim, &twin_pallas, false);
        for (index, (a, b)) in links.iter().zip(&twins).enumerate() {
            assert_eq!(a.public[..5], b.public[..5], "the statement values");
            assert_ne!(a.public[5..7], b.public[5..7], "the Pallas claim digest");
            assert_ne!(a.public[7..9], b.public[7..9], "the claim digest");
            let (words_a, words_b) = (closed::claim_words(&a.claim), closed::claim_words(&b.claim));
            let equal_words = words_a.iter().zip(&words_b).filter(|(x, y)| x == y).count();
            let equal_elements = a
                .pallas
                .fields()
                .zip(b.pallas.fields())
                .filter(|(x, y)| x == y)
                .count();
            let equal_bytes = a.proof.iter().zip(&b.proof).filter(|(x, y)| x == y).count();
            // An equal byte that is zero in both proofs is a byte of a
            // short value: a work nonce, a bounded sum, zero padding.
            let equal_zero = a
                .proof
                .iter()
                .zip(&b.proof)
                .filter(|(x, y)| x == y && **x == 0)
                .count();
            // The parts of the proof with the most equal bytes that are not zero.
            let mut parts: Vec<(usize, usize, String)> = verifier::map::proof_map(layout)
                .expect("map")
                .iter()
                .map(|segment| {
                    let range = segment.start..segment.start + segment.len;
                    let equal = a.proof[range.clone()]
                        .iter()
                        .zip(&b.proof[range])
                        .filter(|(x, y)| x == y && **x != 0)
                        .count();
                    (equal, segment.len, segment.name.clone())
                })
                .filter(|part| part.0 > 0)
                .collect();
            parts.sort_by(|x, y| (y.0 * x.1).cmp(&(x.0 * y.1)));
            parts.truncate(6);
            assert_eq!(equal_words, 0, "a word of the two gate claims is equal");
            assert_eq!(
                equal_elements, 0,
                "an element of the two Pallas claims is equal"
            );
            println!(
                "twin step {}: the flag, the key digest and the state digest are equal. Equal words of the two gate claims: {equal_words} of {}. Equal elements of the two Pallas claims: {equal_elements} of {}. The two claim digests differ. Equal proof bytes: {equal_bytes} of {}, of these zero in both: {equal_zero}. Parts with the largest share of equal bytes that are not zero (equal, length, name): {parts:?}",
                index + 1,
                words_a.len(),
                a.pallas.fields().count(),
                a.proof.len(),
            );
        }
        let last = twins.last().expect("a step");
        let claim_words = closed::claim_words(&last.claim);
        let (fold_proof, pallas_fold_proof, _, _) = last_folds(last, false);
        verify(
            &Received {
                public: &last.public,
                proof: &last.proof,
                claim_words: &claim_words,
                pallas: &last.pallas,
                fold_proof: &fold_proof,
                pallas_fold_proof: &pallas_fold_proof,
            },
            steps,
            false,
        )
        .expect("the last verifier accepts the twin line");
        let count = steps.min(2);
        let replay = run_line("replay", count, &start_claim, &start_pallas, false);
        for (index, (a, c)) in links.iter().zip(&replay).enumerate() {
            assert_eq!(a.public, c.public, "the public values of the replay");
            assert_eq!(a.claim, c.claim, "the gate claim of the replay");
            assert_eq!(a.pallas, c.pallas, "the Pallas claim of the replay");
            println!(
                "replay step {}: the start claims of the first line again: the public values and both accumulated claims are equal. The proof bytes are equal: {}",
                index + 1,
                a.proof == c.proof
            );
        }
        println!("RESULT twin: two lines of {steps} steps with the same statements and new start claims have no equal word in their accumulated claims at any step. The replay with the same start claims gives the same claims.");
    }

    // Lines with a false start claim: the true point with the value plus
    // one. The start claim is free, and the prover of each fold makes the
    // checks of the fold pass. So each step proves, and the last verifier
    // accepts the core and both fold checks. The last settle must refuse.
    if false_start {
        let count = steps.min(3);
        let mut wrong_gate = start_claim.clone();
        wrong_gate.value ^= 1;
        assert!(!key.settle_folded(&key.folded_claim_from_values(&wrong_gate)));
        let mut wrong_pallas = start_pallas.clone();
        wrong_pallas.value += Fp::from(1);
        assert!(!key.settle_folded_pallas(&key.folded_pallas_from_values(&wrong_pallas)));
        let cases = [
            (
                "the gate matrix",
                &wrong_gate,
                &start_pallas,
                Refusal::Settle,
            ),
            (
                "the Pallas matrices",
                &start_claim,
                &wrong_pallas,
                Refusal::PallasSettle,
            ),
        ];
        for (name, gate, pallas, expected) in cases {
            let links = run_line("false start", count, gate, pallas, true);
            let last = links.last().expect("a step");
            let claim_words = closed::claim_words(&last.claim);
            let (fold_proof, pallas_fold_proof, _, _) = last_folds(last, true);
            let refused = verify(
                &Received {
                    public: &last.public,
                    proof: &last.proof,
                    claim_words: &claim_words,
                    pallas: &last.pallas,
                    fold_proof: &fold_proof,
                    pallas_fold_proof: &pallas_fold_proof,
                },
                count,
                true,
            );
            println!(
                "negative line of {count} steps with a false start claim on {name}: each step proves, the last verifier: {refused:?}"
            );
            assert_eq!(refused, Err(expected));
        }
    }
    if negatives == 0 {
        return;
    }

    // 5. Negative cases of the last verifier. They are native checks.
    let refuse = |name: &str, received: &Received<'_>, expected: Refusal| {
        let refused = verify(received, steps, true);
        println!("negative last verifier, {name}: {refused:?}");
        assert_eq!(refused, Err(expected), "{name}");
    };
    let mut wrong = last.public.clone();
    wrong[3] += Fp::from(1);
    refuse(
        "a changed public state digest",
        &Received {
            public: &wrong,
            ..received
        },
        Refusal::Core,
    );
    let mut wrong = data_claim.clone();
    wrong[3] ^= 1;
    refuse(
        "a changed word of the accumulated claim",
        &Received {
            claim_words: &wrong,
            ..received
        },
        Refusal::ClaimDigest,
    );
    let mut wrong = last.pallas.clone();
    wrong.point[3] += Fp::from(1);
    refuse(
        "a changed element of the accumulated Pallas claim",
        &Received {
            pallas: &wrong,
            ..received
        },
        Refusal::PallasClaimDigest,
    );
    let mut wrong = last_fold.clone();
    wrong[40] ^= 1;
    refuse(
        "a changed byte of the last fold proof",
        &Received {
            fold_proof: &wrong,
            ..received
        },
        Refusal::FoldCheck,
    );
    let mut wrong = last_pallas_fold.clone();
    wrong[40] ^= 1;
    refuse(
        "a changed byte of the last Pallas fold proof",
        &Received {
            pallas_fold_proof: &wrong,
            ..received
        },
        Refusal::PallasFoldCheck,
    );
    let mut wrong = last.proof.clone();
    wrong[last.proof.len() / 2] ^= 1;
    refuse(
        "a changed byte of the last proof",
        &Received {
            proof: &wrong,
            ..received
        },
        Refusal::Core,
    );
    let other_key = [7u8; 32];
    let mut wrong = last.public.clone();
    wrong[1..3].copy_from_slice(&words(&other_key));
    refuse(
        "another public key digest",
        &Received {
            public: &wrong,
            ..received
        },
        Refusal::Core,
    );

    // Negative cases of a step. The prover of the last step changes one
    // input and finds each work nonce again. A check that is not a work
    // check must fail on the native values, the witness must not satisfy
    // the circuit, and no proof may verify.
    if steps < 2 {
        return;
    }
    let child = &links[steps - 2];
    let decoded = Proof::from_bytes(key, &child.proof).expect("decode");
    let claims = key.verify_core(&[&child.public], &decoded).expect("core");
    let (fold_proof, _) = key
        .fold(&[
            FoldInput::Folded(&key.folded_claim_from_values(&child.claim)),
            FoldInput::Proof(&claims),
        ])
        .expect("fold");
    let pallas_before = key.folded_pallas_from_values(&child.pallas);
    let (pallas_fold_proof, _) = key
        .fold_pallas(&[
            PallasFoldInput::Folded(&pallas_before),
            PallasFoldInput::Proof(&claims),
        ])
        .expect("the fold of the Pallas claims");
    // A false Pallas claim of the child proof: the claimed weight with
    // one changed bit, as the changed proof byte below gives it. The prover makes the
    // checks of the fold pass for the false claim.
    let false_weight_fold = {
        let mut values = claims
            .values()
            .and_then(|values| values.pallas)
            .expect("a Pallas claim");
        // The changed proof byte has bit 4 of the lowest byte of the
        // weight changed: the weight plus 16, or minus 16 when the bit is set.
        if values.weight.to_repr().as_ref()[0] & 0x10 == 0 {
            values.weight += Fp::from(16);
        } else {
            values.weight -= Fp::from(16);
        }
        let only = key.claims_from_values(&ClaimValues {
            gates: None,
            pallas: Some(values),
        });
        assert!(!key.settle(&only), "the changed Pallas claim is false");
        let (proof, folded) = key
            .fold_pallas_forced(&[
                PallasFoldInput::Folded(&pallas_before),
                PallasFoldInput::Proof(&only),
            ])
            .expect("the fold of the Pallas claims");
        assert!(
            !key.settle_folded_pallas(&folded),
            "the fold of a false Pallas claim does not settle"
        );
        proof.as_bytes().to_vec()
    };
    drop((decoded, claims));
    let fold_proof = fold_proof.as_bytes().to_vec();
    let pallas_fold_proof = pallas_fold_proof.as_bytes().to_vec();
    let segments = verifier::map::proof_map(layout).expect("map");
    let at = |name: &str, offset: usize| {
        segments
            .iter()
            .find(|segment| segment.name == name)
            .expect("the part is present")
            .start
            + offset
    };
    // Another first proof of the step key that names another key, and
    // the honest folds of its claims.
    let other = {
        let built = line.first(other_key, &start_claim, &start_pallas, note(1), false);
        let witness = Witness::new(built.v).expect("finish");
        let public = witness.pallas.instance();
        let proof = line.outer.prove(&witness).expect("proof");
        let decoded = Proof::from_bytes(key, &proof).expect("decode");
        let claims = key.verify_core(&[&public], &decoded).expect("core");
        let (fold_proof, _) = key
            .fold(&[
                FoldInput::Folded(&key.folded_claim_from_values(&start_claim)),
                FoldInput::Proof(&claims),
            ])
            .expect("fold");
        let (pallas_fold_proof, _) = key
            .fold_pallas(&[
                PallasFoldInput::Folded(&key.folded_pallas_from_values(&start_pallas)),
                PallasFoldInput::Proof(&claims),
            ])
            .expect("the fold of the Pallas claims");
        (
            public,
            proof,
            fold_proof.as_bytes().to_vec(),
            pallas_fold_proof.as_bytes().to_vec(),
        )
    };
    struct Case<'a> {
        name: &'static str,
        expected: &'static str,
        /// No failed check may have a label that starts with one of these.
        passes: &'static [&'static str],
        public: &'a [Fp],
        proof: Vec<u8>,
        previous: State,
        key_digest: [u8; 32],
        claim: FoldedClaimValues,
        fold_proof: Vec<u8>,
        pallas: FoldedPallasValues,
        pallas_fold_proof: Vec<u8>,
    }
    let honest = |name, expected| Case {
        name,
        expected,
        passes: &[],
        public: &child.public,
        proof: child.proof.clone(),
        previous: child.state,
        key_digest: digest,
        claim: child.claim.clone(),
        fold_proof: fold_proof.clone(),
        pallas: child.pallas.clone(),
        pallas_fold_proof: pallas_fold_proof.clone(),
    };
    let mut cases = Vec::new();
    // EXPERIMENT (trim checks): a carry moved between two fold sums of
    // one column. Sum 0 gains `k * 2^86` and sum 1 loses `k`. The
    // recomposition `sum_0 + 2^86 sum_1` does not change, so the Pallas
    // side accepts. `k` is the largest value that keeps sum 0 below
    // `2^sum_bits`. Sum 0 is then above the sum of the digits of all
    // rows: the comparison of the native verifier refuses it. A step
    // without the comparison must refuse it in the GKR: the root
    // `g^sum` is not the product of the leaves.
    {
        let sum_bits = verifier::map::fold_sum_bits(layout);
        let columns = 1usize << verifier::map::lift_grid(layout).1;
        let sum_at = |fold: usize, column: usize| at("fold sums", 16 * (fold * columns + column));
        let read = |proof: &[u8], at: usize| {
            u128::from_le_bytes(proof[at..at + 16].try_into().expect("16 bytes"))
        };
        let limit = 1u128 << (sum_bits - 86);
        let column = (0..columns)
            .find(|&column| read(&child.proof, sum_at(1, column)) >= limit)
            .expect("a column with a large second sum");
        let (low, high) = (
            read(&child.proof, sum_at(0, column)),
            read(&child.proof, sum_at(1, column)),
        );
        let carry = limit - 1 - (low >> 86);
        assert!(carry > 0, "sum 0 has room for a carry");
        let mut changed = child.proof.clone();
        changed[sum_at(0, column)..][..16].copy_from_slice(&(low + (carry << 86)).to_le_bytes());
        changed[sum_at(1, column)..][..16].copy_from_slice(&(high - carry).to_le_bytes());
        let (expected, passes): (_, &'static [&'static str]) = if options.sum_bounds {
            (
                "fold sum bound",
                &["fold sum high bits", "lift recomposition"],
            )
        } else {
            ("gkr layer end", &["fold sum", "lift recomposition"])
        };
        cases.push(Case {
            proof: changed,
            passes,
            ..honest(
                "a carry moved between two fold sums: the recomposition holds, sum 0 is above its bound and below 2^sum_bits",
                expected,
            )
        });
    }
    // The cases of the Pallas fold are next.
    let mut changed = child.proof.clone();
    // Byte 32 of the claimed values is the lowest byte of the weight.
    changed[at("pallas claimed values", 32)] ^= 0x10;
    cases.push(Case {
        proof: changed.clone(),
        ..honest(
            "a changed Pallas claim of the step before (the claimed weight in its proof)",
            "pallas bit sumcheck end",
        )
    });
    cases.push(Case {
        proof: changed,
        pallas_fold_proof: false_weight_fold,
        passes: &["pallas fold"],
        ..honest(
            "the same changed Pallas claim, with a fold proof that passes the fold check",
            "pallas bit sumcheck end",
        )
    });
    let mut changed = pallas_fold_proof.clone();
    changed[7] ^= 0x10;
    cases.push(Case {
        pallas_fold_proof: changed,
        ..honest(
            "a changed byte of the Pallas fold proof",
            "pallas fold bit sumcheck end",
        )
    });
    let mut pallas = child.pallas.clone();
    pallas.value += Fp::from(1);
    cases.push(Case {
        pallas,
        ..honest(
            "a changed accumulated Pallas claim",
            "child pallas claim digest",
        )
    });
    cases.push(Case {
        previous: links[0].state.next_with(HashKind::Sha3, &[0x99; 32]),
        ..honest("a changed earlier state", "child state digest")
    });
    cases.push(Case {
        public: &other.0,
        proof: other.1.clone(),
        previous: links[0].state,
        claim: start_claim.clone(),
        fold_proof: other.2.clone(),
        pallas: start_pallas.clone(),
        pallas_fold_proof: other.3.clone(),
        ..honest(
            "a child that names another key in its public values",
            "child key digest",
        )
    });
    cases.push(Case {
        key_digest: other_key,
        ..honest(
            "the proof of the step key under the digest of another key",
            "binary product end",
        )
    });
    let mut claim = child.claim.clone();
    claim.value ^= 1;
    cases.push(Case {
        claim,
        ..honest("a changed accumulated claim", "child claim digest")
    });
    let mut changed = child.proof.clone();
    changed[at("fold sums", 12)] ^= 0x10;
    cases.push(Case {
        proof: changed,
        ..honest(
            "a changed byte of the child proof (a fold sum)",
            "fold sum high bits",
        )
    });
    let mut changed = child.proof.clone();
    changed[at("keccak layer 23", 5)] ^= 0x10;
    cases.push(Case {
        proof: changed,
        ..honest(
            "a changed byte of the child proof (the Keccak proof)",
            "keccak last layer",
        )
    });
    let mut changed = fold_proof.clone();
    changed[7] ^= 0x10;
    cases.push(Case {
        fold_proof: changed,
        ..honest("a changed byte of the fold proof", "fold bit sumcheck end")
    });
    for case in cases.into_iter().take(negatives) {
        let start = Instant::now();
        let built = closed::step(&Step {
            options,
            layout,
            first: false,
            key_digest: case.key_digest,
            child_public: case.public,
            proof: &case.proof,
            previous: case.previous,
            note: note(steps),
            claim: &case.claim,
            fold_proof: &case.fold_proof,
            pallas_claim: &case.pallas,
            pallas_fold_proof: &case.pallas_fold_proof,
            regrind: true,
            extra_bound_bits: extra,
            align_bound_region: align,
        })
        .expect("a step");
        let mut labels = built.v.failures.clone();
        labels.dedup();
        let cheat = Witness::new(built.v).expect("finish");
        assert!(!labels.is_empty(), "{}: the native values pass", case.name);
        assert!(
            !labels[0].ends_with("work"),
            "{}: a work check fails first: {labels:?}",
            case.name
        );
        assert!(
            labels.iter().any(|label| label == case.expected),
            "{}: {labels:?}",
            case.name
        );
        for passes in case.passes {
            assert!(
                !labels.iter().any(|label| label.starts_with(passes)),
                "{}: {labels:?}",
                case.name
            );
        }
        if [
            "child key digest",
            "child state digest",
            "child pallas claim digest",
        ]
        .contains(&case.expected)
            && case.name != "a changed accumulated Pallas claim"
        {
            // Each other check passes: the child proof is a valid proof.
            assert_eq!(labels, vec![case.expected.to_string()], "{}", case.name);
        }
        assert!(
            !cheat.satisfied(),
            "{}: the circuit is satisfied",
            case.name
        );
        let proved = match line.outer.prove(&cheat) {
            Err(_) => false,
            Ok(bytes) => line.outer.verify(&cheat.pallas.instance(), &bytes),
        };
        assert!(!proved, "{}: a proof verifies", case.name);
        println!(
            "negative step, {}: new nonces, no witness, no proof verifies ({:.0} s). failed checks {labels:?}",
            case.name,
            ms(start) / 1e3
        );
    }
    println!(
        "RESULT negatives: each case is rejected peak_rss_mb={:.0}",
        peak_rss_mb()
    );
}
