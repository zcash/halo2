//! EXPERIMENT (deferred claims): the verifier core, settle and the claim
//! fold on the hash-only statement of `experiments/hashonly`.
//!
//! Run: `deferred <parts> <depth> <ladder> [folds]`. The ladder needs the
//! switch `defer`, for example `beep:6-8+noweights+gkrcoef+cap5+defer`.
//! `folds` is a list of fold sizes, for example `2,8,32,64`.
//! With `HALO2_BITZ_COUNT=1` and the feature `count`, each step runs one
//! time and prints its operation counts.
mod bitz_gadgets;

use std::time::Instant;

use ff::PrimeField;
use bitz_gadgets::derive_key_block;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            BinaryCircuit, BinaryCircuitBuilder, BinaryWire, Claims, FoldInput, FoldProof, Key, OpeningProfile, Proof,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

const CTX: &str = "experiment merge proof v1";
const LIMB_BITS: usize = 128;
const LIMBS: usize = 256 / LIMB_BITS;
type Word = [BinaryWire; 32];
type Digest = [Word; 8];
type Block = [Word; 16];

struct B {
    b: BinaryCircuitBuilder,
    vals: Vec<bool>,
}

fn bits_of(bytes: &[u8]) -> Vec<bool> {
    bytes.iter().flat_map(|byte| (0..8).map(move |i| byte >> i & 1 == 1)).collect()
}

impl B {
    fn input_word(&mut self, bytes: &[u8]) -> Word {
        let bits = bits_of(bytes);
        std::array::from_fn(|i| {
            self.vals.push(bits[i]);
            self.b.input().expect("input")
        })
    }
    fn input_digest(&mut self, bytes: &[u8; 32]) -> Digest {
        std::array::from_fn(|w| self.input_word(&bytes[4 * w..4 * w + 4]))
    }
    fn hash(&mut self, block: &Block) -> Digest {
        derive_key_block(&mut self.b, CTX, block).expect("compression")
    }
}

fn zero_word() -> Word {
    std::array::from_fn(|_| BinaryWire::constant(false))
}

fn native(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(left);
    block[32..].copy_from_slice(right);
    blake3::derive_key(CTX, &block)
}

fn block_of(left: &Digest, right: &Digest) -> Block {
    std::array::from_fn(|i| if i < 8 { left[i].clone() } else { right[i - 8].clone() })
}

/// The Pallas side: one advice column, each cell copied to an instance row.
#[derive(Clone, Default)]
struct Cells {
    values: Vec<Fp>,
    rows: Vec<usize>,
}

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;
    fn without_witnesses(&self) -> Self {
        Self { values: vec![Fp::zero(); self.values.len()], rows: self.rows.clone() }
    }
    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        (advice, instance)
    }
    fn synthesize(&self, (advice, instance): Self::Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "public cells",
            |mut region| {
                (0..self.values.len())
                    .map(|row| {
                        region
                            .assign_advice(|| "limb", advice, row, || Value::known(self.values[row]))
                            .map(|c| c.cell())
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        for (cell, &row) in cells.into_iter().zip(&self.rows) {
            layouter.constrain_instance(cell, instance, row)?;
        }
        Ok(())
    }
}

fn limb(bytes: &[u8]) -> Fp {
    let mut v = 0u128;
    for (i, b) in bytes.iter().enumerate() {
        v |= u128::from(*b) << (8 * i);
    }
    Fp::from_u128(v)
}

/// One instance of the statement of `experiments/hashonly`. The circuit is
/// the same for each `variant`. The witness and the public values differ.
struct Statement {
    binary: BinaryCircuit,
    cells: Cells,
    instance: Vec<Fp>,
    inputs: Vec<bool>,
}

fn statement(m: usize, depth: usize, variant: usize) -> Statement {
    let mut c = B { b: BinaryCircuitBuilder::new(), vals: Vec::new() };
    let mut public: Vec<(Digest, [u8; 32], usize)> = Vec::new();
    let mut sum_bits: Vec<BinaryWire> = (0..64).map(|_| BinaryWire::constant(false)).collect();
    let mut sum_value: u64 = 0;
    for part in 0..m {
        let value: u64 = 1_000 + part as u64 + 17 * variant as u64;
        let mut leaf = [0u8; 64];
        leaf[..8].copy_from_slice(&value.to_le_bytes());
        for (i, b) in leaf[8..].iter_mut().enumerate() {
            *b = (part * 31 + i * 7 + 3 + variant * 5) as u8;
        }
        let leaf_wires: Block = std::array::from_fn(|w| c.input_word(&leaf[4 * w..4 * w + 4]));
        let mut cur_bytes = blake3::derive_key(CTX, &leaf);
        let mut cur = c.hash(&leaf_wires);
        for level in 0..depth {
            let sib_bytes: [u8; 32] = std::array::from_fn(|i| (part * 13 + level * 5 + i + variant) as u8);
            let right_side = ((part + variant) >> (level % 8)) & 1 == 1;
            let sib = c.input_digest(&sib_bytes);
            c.vals.push(right_side);
            let s = c.b.input().unwrap();
            let mut left: Digest = cur.clone();
            let mut right: Digest = sib.clone();
            for w in 0..8 {
                for i in 0..32 {
                    let diff = c.b.xor(&cur[w][i], &sib[w][i]).unwrap();
                    let d = c.b.and(&s, &diff).unwrap();
                    left[w][i] = c.b.xor(&cur[w][i], &d).unwrap();
                    right[w][i] = c.b.xor(&sib[w][i], &d).unwrap();
                }
            }
            cur = c.hash(&block_of(&left, &right));
            cur_bytes = if right_side { native(&sib_bytes, &cur_bytes) } else { native(&cur_bytes, &sib_bytes) };
        }
        public.push((cur, cur_bytes, LIMBS * (2 + m + part)));
        let round: [u8; 32] = [0x5a; 32];
        let round_wires: Digest =
            std::array::from_fn(|_| std::array::from_fn(|i| BinaryWire::constant(0x5a5a5a5au32 >> i & 1 == 1)));
        let key: Digest = std::array::from_fn(|w| leaf_wires[8 + w].clone());
        let key_bytes: [u8; 32] = leaf[32..].try_into().unwrap();
        let nf = c.hash(&block_of(&key, &round_wires));
        public.push((nf, native(&key_bytes, &round), LIMBS * (2 + part)));
        let mut carry = BinaryWire::constant(false);
        let mut next = Vec::with_capacity(64);
        for i in 0..64 {
            let a = &sum_bits[i];
            let b = &leaf_wires[i / 32][i % 32];
            let ab = c.b.xor(a, b).unwrap();
            next.push(c.b.xor(&ab, &carry).unwrap());
            let ac = c.b.xor(a, &carry).unwrap();
            let bc = c.b.xor(b, &carry).unwrap();
            let t = c.b.and(&ac, &bc).unwrap();
            carry = c.b.xor(&carry, &t).unwrap();
        }
        sum_bits = next;
        sum_value += value;
    }
    let secret: [u8; 32] = [0x77; 32];
    let secret_wires = c.input_digest(&secret);
    let mut left: Digest = std::array::from_fn(|_| zero_word());
    for i in 0..64 {
        left[i / 32][i % 32] = sum_bits[i].clone();
    }
    let mut left_bytes = [0u8; 32];
    left_bytes[..8].copy_from_slice(&sum_value.to_le_bytes());
    let cred = c.hash(&block_of(&left, &secret_wires));
    public.push((cred, native(&left_bytes, &secret), LIMBS));

    let mut values = Vec::new();
    let mut rows = Vec::new();
    let mut instance = vec![Fp::zero(); LIMBS * (2 + 2 * m)];
    for (digest, bytes, base) in &public {
        let flat: Vec<BinaryWire> = digest.iter().flatten().cloned().collect();
        for l in 0..LIMBS {
            let cell = values.len();
            c.b.bind((0, cell), &flat[l * LIMB_BITS..(l + 1) * LIMB_BITS]).expect("bind");
            let v = limb(&bytes[l * LIMB_BITS / 8..(l + 1) * LIMB_BITS / 8]);
            values.push(v);
            rows.push(base + l);
            instance[base + l] = v;
        }
    }
    Statement { binary: c.b.build(), cells: Cells { values, rows }, instance, inputs: c.vals }
}

fn peak_rss_mb() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as f64 / 1048576.0
    }
}

/// The median time of `runs` calls of `work`, in milliseconds.
fn median_ms<T>(runs: usize, mut work: impl FnMut() -> T) -> f64 {
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    times[times.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let m: usize = args.get(1).map_or(8, |s| s.parse().unwrap());
    let depth: usize = args.get(2).map_or(30, |s| s.parse().unwrap());
    let ladder: &str = args.get(3).map_or("beep:6-8+noweights+gkrcoef+cap5+defer", |s| s.as_str());
    let folds: Vec<usize> = args
        .get(4)
        .map_or(vec![2], |s| s.split(',').filter(|k| !k.is_empty()).map(|k| k.parse().unwrap()).collect());
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let counting = std::env::var_os("HALO2_BITZ_COUNT").is_some();
    let runs = if counting { 1 } else { 11 };

    let first = statement(m, depth, 0);
    let mut k = 4;
    while (1usize << k) < first.cells.values.len() + 16 {
        k += 1;
    }
    let key = Key::from_circuit_with_binary(
        k,
        &first.cells.without_witnesses(),
        b"experiment merge proof",
        None,
        first.binary.clone(),
        OpeningProfile { ladder, row_log: None, recursive_k: 3, query_grinding: 18, final_log: 0 },
    )
    .expect("compile");
    let [bits, gates_log, products_log, gates, products] = key.gate_matrix_sizes();
    println!(
        "gate_matrix log_bits={bits} log_gates={gates_log} log_products={products_log} gates={gates} products={products} defers={}",
        key.defers()
    );

    let prove = |variant: usize| -> (Vec<Fp>, Proof, usize, f64) {
        let s = if variant == 0 { None } else { Some(statement(m, depth, variant)) };
        let s = s.as_ref().unwrap_or(&first);
        let start = Instant::now();
        let bytes = key.prove_circuit_with_binary(&s.cells, &[&s.instance], &s.inputs).expect("prove").to_bytes();
        let ms = start.elapsed().as_secs_f64() * 1e3;
        (s.instance.clone(), Proof::from_bytes(&key, &bytes).expect("decode"), bytes.len(), ms)
    };

    // One proof: the whole verifier, the core and settle.
    let (instance, proof, bytes, prove_ms) = prove(0);
    println!("proof bytes={bytes} prove_ms={prove_ms:.1}");
    assert!(key.verify(&[&instance], &proof), "verify");
    let mut wrong = instance.clone();
    wrong[LIMBS] += Fp::one();
    assert!(!key.verify(&[&wrong], &proof), "a wrong credential must fail");
    let verify_ms = median_ms(runs, || assert!(key.verify(&[&instance], &proof)));
    if !key.defers() {
        println!("RESULT ladder={ladder} verify_ms={verify_ms:.2} (no split)");
        return;
    }
    assert!(key.verify_core(&[&wrong], &proof).is_err(), "the core checks the public values");
    let core_ms = median_ms(runs, || key.verify_core(&[&instance], &proof).expect("core"));
    let claims = key.verify_core(&[&instance], &proof).expect("core");
    let settle_ms = median_ms(runs, || assert!(key.settle(&claims)));
    println!(
        "RESULT ladder={ladder} bytes={bytes} verify_ms={verify_ms:.2} core_ms={core_ms:.2} settle_ms={settle_ms:.2} claim_fields={}",
        claims.field_elements()
    );

    // The folds. Each proof has its own witness and public values.
    let most = folds.iter().copied().max().unwrap_or(0);
    let mut all: Vec<Claims> = vec![claims];
    for variant in 1..most {
        let (instance, proof, _, _) = prove(variant);
        all.push(key.verify_core(&[&instance], &proof).expect("core"));
    }
    for &count in &folds {
        let claims: Vec<FoldInput<'_>> = all[..count].iter().map(FoldInput::from).collect();
        let start = Instant::now();
        let (fold, folded) = key.fold(&claims).expect("fold");
        let fold_ms = start.elapsed().as_secs_f64() * 1e3;
        let check_ms = median_ms(runs, || key.check_fold(&claims, &fold).expect("check"));
        let checked = key.check_fold(&claims, &fold).expect("check");
        let start = Instant::now();
        assert!(key.settle_folded(&checked), "the folded claim holds");
        let settle_ms = start.elapsed().as_secs_f64() * 1e3;
        assert!(key.settle_folded(&folded));
        // A fold proof for other claims must not give a true claim.
        if count > 1 {
            let mut other = claims.clone();
            other.swap(0, 1);
            assert!(!key.check_fold(&other, &fold).is_ok_and(|claim| key.settle_folded(&claim)));
        }
        let mut changed = fold.as_bytes().to_vec();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        let changed = FoldProof::from_bytes(changed);
        assert!(!key.check_fold(&claims, &changed).is_ok_and(|claim| key.settle_folded(&claim)));
        println!(
            "FOLD k={count} proof_bytes={} fold_ms={fold_ms:.1} check_ms={check_ms:.3} settle_folded_ms={settle_ms:.2} folded_fields={} peak_rss_mb={:.0}",
            fold.as_bytes().len(),
            checked.field_elements(),
            peak_rss_mb()
        );
    }

    // A chain of folds of two inputs: the running claim and the claims of
    // one more proof. This is the fold of one recursion step.
    let steps: usize = args.get(5).map_or(0, |s| s.parse().unwrap());
    if steps > 0 && all.len() > 1 {
        let first = [FoldInput::from(&all[0]), FoldInput::from(&all[1])];
        let start = Instant::now();
        let (proof, _) = key.fold(&first).expect("fold");
        let first_ms = start.elapsed().as_secs_f64() * 1e3;
        let mut running = key.check_fold(&first, &proof).expect("check");
        println!("CHAIN first proof_bytes={} fold_ms={first_ms:.1}", proof.as_bytes().len());
        let mut fold_times = Vec::new();
        let mut check_times = Vec::new();
        let mut bytes = 0;
        for step in 0..steps {
            let next = &all[(2 + step) % all.len()];
            let inputs = [FoldInput::from(&running), FoldInput::from(next)];
            let start = Instant::now();
            let (proof, _) = key.fold(&inputs).expect("fold");
            fold_times.push(start.elapsed().as_secs_f64() * 1e3);
            check_times.push(median_ms(runs, || key.check_fold(&inputs, &proof).expect("check")));
            bytes = proof.as_bytes().len();
            running = key.check_fold(&inputs, &proof).expect("check");
        }
        assert!(key.settle_folded(&running), "the claim of the chain holds");
        fold_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        check_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "CHAIN steps={steps} proof_bytes={bytes} fold_ms_median={:.1} fold_ms_min={:.1} check_ms_median={:.3} folded_fields={}",
            fold_times[fold_times.len() / 2],
            fold_times[0],
            check_times[check_times.len() / 2],
            running.field_elements()
        );
    }
}
