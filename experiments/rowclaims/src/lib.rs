//! EXPERIMENT (row claims): measure the verifier, its core and its settle
//! step for a key with product rows over GF(2^128).
//!
//! `statement` builds the statement of `experiments/gfrows` and a chain of
//! AND gates on bits of its words. `steps` runs each step of the split on
//! proofs of one key and prints the times.

use std::time::Instant;

use ff::PrimeField;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            gf128_mul, BinaryCircuit, BinaryCircuitBuilder, BinaryWire, FoldInput, FoldProof,
            GfLinear, GfWord, Key, Proof,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

const WORD_BITS: usize = 128;

/// A deterministic word for each index and each variant of the witness.
fn sample(variant: u64, index: u64) -> u128 {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&index.to_le_bytes());
    bytes[8..].copy_from_slice(&variant.to_le_bytes());
    let digest = blake3::hash(&bytes);
    u128::from_le_bytes(digest.as_bytes()[..16].try_into().expect("16 bytes"))
}

/// The Pallas side: one advice column, each cell copied to an instance row.
#[derive(Clone, Default)]
pub struct Cells {
    pub values: Vec<Fp>,
}

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            values: vec![Fp::zero(); self.values.len()],
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        (advice, instance)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "public cells",
            |mut region| {
                (0..self.values.len())
                    .map(|row| {
                        region
                            .assign_advice(
                                || "word",
                                advice,
                                row,
                                || Value::known(self.values[row]),
                            )
                            .map(|cell| cell.cell())
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        for (row, cell) in cells.into_iter().enumerate() {
            layouter.constrain_instance(cell, instance, row)?;
        }
        Ok(())
    }
}

/// The statement of `experiments/gfrows` with `n` product rows, and then
/// `and_gates` AND gates on bits of its words.
pub struct Statement {
    pub binary: BinaryCircuit,
    pub inputs: Vec<bool>,
    pub cells: Cells,
    pub instance: Vec<Fp>,
}

/// Build the statement. `variant` selects the witness. The circuit is the
/// same for each variant.
pub fn statement(n: usize, and_gates: usize, variant: u64) -> Statement {
    assert!(n >= 8 && n.is_power_of_two());
    let mut b = BinaryCircuitBuilder::new();
    let mut inputs = Vec::new();
    let mut input = |b: &mut BinaryCircuitBuilder, value: u128| -> GfWord {
        inputs.extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        b.gf_input().expect("input word")
    };
    let terms = n / 4;
    // The combination is the last row, so the Horner part has one step less.
    let horner = n - 2 * terms - 1;

    let r_value = sample(variant, 1);
    let r = input(&mut b, r_value);
    let mut acc_value = sample(variant, 2);
    let mut acc = input(&mut b, acc_value);
    let mut words = Vec::new();
    for step in 0..horner {
        let value = sample(variant, 1_000_000 + step as u64);
        let coefficient = input(&mut b, value);
        acc = b
            .gf_mul_add(&(&acc).into(), &(&r).into(), &GfLinear::word(&coefficient))
            .expect("product row");
        acc_value = gf128_mul(acc_value, r_value) ^ value;
        words.push(acc.clone());
    }

    let c_value = sample(variant, 3);
    let c = input(&mut b, c_value);
    let mut power = c.clone();
    let mut power_value = c_value;
    // The public constants do not depend on the variant.
    let mut form = GfLinear::constant(sample(0, 4));
    let mut sum_value = sample(0, 4);
    for index in 0..terms {
        let value = sample(variant, 2_000_000 + index as u64);
        let constant = sample(0, 3_000_000 + index as u64);
        let y = input(&mut b, value);
        let term = b
            .gf_mul(&(&power).into(), &(&y).into())
            .expect("product row");
        sum_value ^= gf128_mul(constant, gf128_mul(power_value, value));
        form = form.plus_word(constant, &term).expect("linear form");
        power = b
            .gf_mul(&(&power).into(), &(&c).into())
            .expect("product row");
        power_value = gf128_mul(power_value, c_value);
    }
    let sum = b.gf_assign(&form).expect("linear row");

    // AND gates that read bits of the Horner words. The gate matrix and
    // the row matrix then share witness bits.
    if and_gates > 0 {
        let bits: Vec<BinaryWire> = words
            .iter()
            .take(64)
            .flat_map(|word| b.gf_bits(word).expect("word bits"))
            .collect();
        let mut wire = bits[0].clone();
        for gate in 0..and_gates {
            let left = b
                .xor(&wire, &bits[(7 * gate + 1) % bits.len()])
                .expect("xor");
            wire = b
                .and(&left, &bits[(11 * gate + 3) % bits.len()])
                .expect("and");
            if gate % 5 == 0 {
                wire = b.xor(&wire, &BinaryWire::constant(true)).expect("xor");
            }
        }
    }

    let mut instance = Vec::new();
    for (cell, (word, value)) in [(acc, acc_value), (sum, sum_value)].iter().enumerate() {
        let bits = b.gf_bits(word).expect("word bits");
        b.bind((0, cell), &bits).expect("bind");
        instance.push(Fp::from_u128(*value));
    }
    Statement {
        binary: b.build(),
        inputs,
        cells: Cells {
            values: instance.clone(),
        },
        instance,
    }
}

pub fn peak_rss_mb() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as f64 / 1048576.0
    }
}

/// The median time of `runs` calls of `work`, in milliseconds.
pub fn median_ms<T>(runs: usize, mut work: impl FnMut() -> T) -> f64 {
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    times[times.len() / 2]
}

/// Run each step of the verifier on proofs of one key: the whole
/// verifier, the core, settle, and the fold of the claims of two proofs.
/// With one proof, the fold takes its claims two times.
pub fn steps(key: &Key, label: &str, proofs: &[(Vec<Fp>, Vec<u8>)], fold: bool) {
    let counting = std::env::var_os("HALO2_BITZ_COUNT").is_some();
    let runs = if counting { 1 } else { 11 };
    let (instance, bytes) = &proofs[0];
    let proof = Proof::from_bytes(key, bytes).expect("decode");
    assert!(key.verify(&[instance], &proof), "verify");
    let mut wrong = instance.clone();
    wrong[0] += Fp::one();
    assert!(!key.verify(&[&wrong], &proof), "a wrong public value fails");
    let verify_ms = median_ms(runs, || assert!(key.verify(&[instance], &proof)));
    if !key.defers() {
        println!(
            "RESULT {label} bytes={} verify_ms={verify_ms:.2} split={:?}",
            bytes.len(),
            key.verify_core(&[instance], &proof).map(|_| ())
        );
        return;
    }
    assert!(
        key.verify_core(&[&wrong], &proof).is_err(),
        "the core checks the public values"
    );
    let core_ms = median_ms(runs, || key.verify_core(&[instance], &proof).expect("core"));
    let claims = key.verify_core(&[instance], &proof).expect("core");
    let settle_ms = median_ms(runs, || assert!(key.settle(&claims)));
    // A changed byte in each part of the proof fails in the core or in settle.
    let mut rejected = 0;
    let places = 64;
    for place in 0..places {
        let mut changed = bytes.clone();
        let at = place * (bytes.len() - 1) / (places - 1);
        changed[at] ^= 1;
        let accepted = Proof::from_bytes(key, &changed).is_some_and(|proof| {
            key.verify_core(&[instance], &proof)
                .is_ok_and(|claims| key.settle(&claims))
        });
        rejected += usize::from(!accepted);
    }
    assert_eq!(rejected, places, "each changed proof fails");
    println!(
        "RESULT {label} bytes={} verify_ms={verify_ms:.2} core_ms={core_ms:.2} settle_ms={settle_ms:.2} claim_gf={} claim_pallas={} peak_rss_mb={:.0}",
        bytes.len(),
        claims.field_elements(),
        claims.pallas_field_elements(),
        peak_rss_mb()
    );
    if !fold {
        return;
    }
    let second = proofs.get(1).map(|(instance, bytes)| {
        let proof = Proof::from_bytes(key, bytes).expect("decode");
        key.verify_core(&[instance], &proof).expect("core")
    });
    let inputs = [
        FoldInput::from(&claims),
        FoldInput::from(second.as_ref().unwrap_or(&claims)),
    ];
    let start = Instant::now();
    let (fold, folded) = key.fold(&inputs).expect("fold");
    let fold_ms = start.elapsed().as_secs_f64() * 1e3;
    let check_ms = median_ms(runs, || key.check_fold(&inputs, &fold).expect("check"));
    let checked = key.check_fold(&inputs, &fold).expect("check");
    let settle_ms = median_ms(runs.min(3), || assert!(key.settle_folded(&checked)));
    assert!(key.settle_folded(&folded));
    if second.is_some() {
        let other = [inputs[1], inputs[0]];
        assert!(!key
            .check_fold(&other, &fold)
            .is_ok_and(|claim| key.settle_folded(&claim)));
    }
    let mut changed = fold.as_bytes().to_vec();
    let middle = changed.len() / 2;
    changed[middle] ^= 1;
    let changed = FoldProof::from_bytes(changed);
    assert!(!key
        .check_fold(&inputs, &changed)
        .is_ok_and(|claim| key.settle_folded(&claim)));
    // One step of a chain: the folded claim and the claims of a proof.
    let chain = [FoldInput::from(&checked), inputs[1]];
    let start = Instant::now();
    let (next, _) = key.fold(&chain).expect("fold");
    let chain_ms = start.elapsed().as_secs_f64() * 1e3;
    let next = key.check_fold(&chain, &next).expect("check");
    assert!(key.settle_folded(&next), "the claim of the chain holds");
    println!(
        "FOLD {label} distinct={} proof_bytes={} fold_ms={fold_ms:.1} chain_fold_ms={chain_ms:.1} check_ms={check_ms:.3} settle_folded_ms={settle_ms:.2} folded_gf={} peak_rss_mb={:.0}",
        second.is_some(),
        fold.as_bytes().len(),
        checked.field_elements(),
        peak_rss_mb()
    );
}
