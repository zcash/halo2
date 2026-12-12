//! EXPERIMENT (masked last proof): the cost of the masked blocks.
//!
//! A statement with the four constraint kinds of a step circuit: AND
//! gates, product rows over GF(2^128), exponent rows and Keccak
//! permutations. One public Pallas cell binds a word of each kind.
//!
//! Run: `maskedblocks profile=<ladder> rows=<n> exps=<n> keccak=<n>
//! gates=<n> free=<bits> runs=<n>`. `free` adds input bits that no
//! constraint reads. With it, a statement with no row, no exponent row and
//! no permutation has the witness size of a statement with them. Such a
//! statement has a public word in the free bits for each block that it
//! does not have.

use std::time::Instant;

use ff::PrimeField;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{gf128_mul, keccak_f1600, BinaryCircuitBuilder, Key, OpeningProfile, Proof},
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

const WORD_BITS: usize = 128;

/// A deterministic word for each index.
fn sample(index: u64) -> u128 {
    let digest = blake3::hash(&index.to_le_bytes());
    u128::from_le_bytes(digest.as_bytes()[..16].try_into().expect("16 bytes"))
}

fn word_bits(value: u128) -> impl Iterator<Item = bool> {
    (0..WORD_BITS).map(move |i| (value >> i) & 1 != 0)
}

/// `base^exponent` in the field of the commitment.
fn power(base: u128, exponent: u128) -> u128 {
    let mut result = 1;
    let mut square = base;
    for i in 0..WORD_BITS {
        if (exponent >> i) & 1 != 0 {
            result = gf128_mul(result, square);
        }
        square = gf128_mul(square, square);
    }
    result
}

/// The Pallas side: one advice column, each cell copied to an instance row.
#[derive(Clone, Default)]
struct Cells {
    values: Vec<Fp>,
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

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let mut profile = String::from("beep:6-8");
    let (mut rows, mut exps, mut keccak, mut gates, mut free, mut runs) = (0, 0, 0, 0, 0, 5);
    for argument in std::env::args().skip(1) {
        let number = |value: &str| value.parse::<usize>().expect("a number");
        match argument.split_once('=') {
            Some(("profile", value)) => profile = value.into(),
            Some(("rows", value)) => rows = number(value),
            Some(("exps", value)) => exps = number(value),
            Some(("keccak", value)) => keccak = number(value),
            Some(("gates", value)) => gates = number(value),
            Some(("free", value)) => free = number(value),
            Some(("runs", value)) => runs = number(value),
            _ => panic!("unknown argument {argument}"),
        }
    }

    let start = Instant::now();
    let mut builder = BinaryCircuitBuilder::new();
    let mut inputs = Vec::new();
    let mut instance = Vec::new();

    // The first public word is an input. A statement with no block has it.
    let seed_value = sample(0);
    let seed = builder.gf_input().expect("word");
    inputs.extend(word_bits(seed_value));
    let bits = builder.gf_bits(&seed).expect("bits");
    builder.bind((0, 0), &bits).expect("bind");
    instance.push(Fp::from_u128(seed_value));

    // AND gates: a chain `x = (x AND a) XOR b` on fresh input bits.
    if gates != 0 {
        let mut wire = builder.input().expect("input");
        inputs.push(true);
        for index in 0..gates {
            let a = builder.input().expect("input");
            inputs.push(index % 3 != 0);
            wire = builder.and(&wire, &a).expect("and");
            if index % 2 == 0 {
                let b = builder.input().expect("input");
                inputs.push(index % 5 == 0);
                wire = wire.xor(&b).expect("xor");
            }
        }
    }

    // Product rows: a Horner evaluation with committed coefficients.
    if rows != 0 {
        let point_value = sample(1);
        let point = builder.gf_input().expect("word");
        inputs.extend(word_bits(point_value));
        let mut value = sample(2);
        let mut acc = builder.gf_input().expect("word");
        inputs.extend(word_bits(value));
        for step in 0..rows {
            let coefficient_value = sample(1_000_000 + step as u64);
            let coefficient = builder.gf_input().expect("word");
            inputs.extend(word_bits(coefficient_value));
            acc = builder
                .gf_mul_add(&(&acc).into(), &(&point).into(), &(&coefficient).into())
                .expect("row");
            value = gf128_mul(value, point_value) ^ coefficient_value;
        }
        let bits = builder.gf_bits(&acc).expect("bits");
        builder.bind((0, instance.len()), &bits).expect("bind");
        instance.push(Fp::from_u128(value));
    }

    // Exponent rows of the base X with exponents of 86 bits, as the lift
    // of a verifier circuit has them.
    if exps != 0 {
        let mut last = None;
        for index in 0..exps {
            let exponent = sample(2_000_000 + index as u64) >> (WORD_BITS - 86);
            let word = builder.gf_input().expect("word");
            inputs.extend(word_bits(exponent));
            let bits = builder.gf_bits(&word).expect("bits");
            let result = builder.gf_exp(2, &bits[..86]).expect("exponent row");
            last = Some((result, power(2, exponent)));
        }
        let (word, value) = last.expect("a row");
        let bits = builder.gf_bits(&word).expect("bits");
        builder.bind((0, instance.len()), &bits).expect("bind");
        instance.push(Fp::from_u128(value));
    }

    // Keccak permutations in a chain: each reads the output of the one
    // before with fresh bits on the first nine lanes.
    if keccak != 0 {
        let mut state = [0u64; 25];
        let mut wires = Vec::new();
        for (lane, value) in state.iter_mut().enumerate() {
            *value = sample(3_000_000 + lane as u64) as u64;
            for bit in 0..64 {
                wires.push(builder.input().expect("input"));
                inputs.push((*value >> bit) & 1 != 0);
            }
        }
        for index in 0..keccak {
            if index != 0 {
                for lane in 0..9 {
                    let fresh = sample(4_000_000 + (25 * index + lane) as u64) as u64;
                    state[lane] ^= fresh;
                    for bit in 0..64 {
                        let wire = builder.input().expect("input");
                        inputs.push((fresh >> bit) & 1 != 0);
                        wires[64 * lane + bit] =
                            wires[64 * lane + bit].clone().xor(&wire).expect("xor");
                    }
                }
            }
            wires = builder.keccak_f1600(&wires).expect("permutation");
            keccak_f1600(&mut state);
        }
        builder
            .bind((0, instance.len()), &wires[..128])
            .expect("bind");
        let low = u128::from(state[0]) | (u128::from(state[1]) << 64);
        instance.push(Fp::from_u128(low));
    }

    // The free bits. A statement without a block has one public word in
    // the free bits for each block that it does not have. So each
    // statement has four public words in four places, and the lift of each
    // statement has blocks in four places.
    let missing = [rows, exps, keccak].iter().filter(|&&n| n == 0).count();
    let mut placed = 0;
    let mut bit = 0;
    while bit < free {
        let place = (placed + 1) * free / (missing + 1);
        if placed < missing && bit + WORD_BITS <= free && bit + WORD_BITS >= place {
            let word = builder.gf_input().expect("word");
            inputs.extend(word_bits(0));
            let bits = builder.gf_bits(&word).expect("bits");
            builder.bind((0, instance.len()), &bits).expect("bind");
            instance.push(Fp::from_u128(0));
            placed += 1;
            bit += WORD_BITS;
        } else {
            builder.input().expect("input");
            inputs.push(false);
            bit += 1;
        }
    }

    let cells = Cells {
        values: instance.clone(),
    };
    let bit_count = builder.bit_count();
    let binary = builder.build();
    println!(
        "statement gf_rows={} gf_exps={} keccak={} and_gates={} binary_bits={bit_count} inputs={} build_ms={:.0}",
        binary.gf_row_count(),
        binary.gf_exp_count(),
        binary.keccak_count(),
        binary.and_gate_count(),
        inputs.len(),
        start.elapsed().as_secs_f64() * 1e3
    );

    let start = Instant::now();
    let key = Key::from_circuit_with_binary(
        5,
        &cells.without_witnesses(),
        b"experiment masked blocks",
        None,
        binary,
        OpeningProfile {
            ladder: &profile,
            row_log: None,
            recursive_k: 3,
            query_grinding: 18,
            final_log: 0,
        },
    )
    .expect("key");
    println!("key_ms={:.0}", start.elapsed().as_secs_f64() * 1e3);

    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut sizes = Vec::new();
    for run in 0..=runs {
        let (start, cpu) = (Instant::now(), cpu_ms());
        let proof = key
            .prove_circuit_with_binary(&cells, &[&instance], &inputs)
            .expect("prove")
            .to_bytes();
        let prove_wall_ms = start.elapsed().as_secs_f64() * 1e3;
        let prove_ms = cpu_ms() - cpu;
        let cpu = cpu_ms();
        let decoded = Proof::from_bytes(&key, &proof).expect("decode");
        assert!(key.verify(&[&instance], &decoded), "verify");
        let verify_ms = cpu_ms() - cpu;
        if run == 0 {
            // The first run warms the tables. It also checks each public word.
            for cell in 0..instance.len() {
                let mut wrong = instance.clone();
                wrong[cell] += Fp::one();
                assert!(!key.verify(&[&wrong], &decoded), "a wrong public word");
            }
        } else {
            prove.push(prove_ms);
            verify.push(verify_ms);
            sizes.push(proof.len());
        }
        println!(
            "run={run} bytes={} prove_cpu_ms={prove_ms:.1} verify_cpu_ms={verify_ms:.1} prove_wall_ms={prove_wall_ms:.1}",
            proof.len()
        );
    }
    prove.sort_by(|a, b| a.partial_cmp(b).expect("a time"));
    verify.sort_by(|a, b| a.partial_cmp(b).expect("a time"));
    sizes.sort();
    println!(
        "RESULT profile={profile} rows={rows} exps={exps} keccak={keccak} gates={gates} free={free} binary_bits={bit_count} bytes_median={} prove_cpu_ms_median={:.1} verify_cpu_ms_median={:.1} prove_cpu_ms_min={:.1} verify_cpu_ms_min={:.1} peak_rss_mb={:.0}",
        sizes[sizes.len() / 2],
        prove[prove.len() / 2],
        verify[verify.len() / 2],
        prove[0],
        verify[0],
        peak_rss_mb()
    );
}
