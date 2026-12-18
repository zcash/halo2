//! EXPERIMENT: products in GF(2^128) of the kind that a hash-based verifier
//! computes, in Hinoki. The statement has N products:
//! - a Horner evaluation `acc = acc * r + x_i` with committed coefficients,
//! - the powers of a committed challenge `c` and the terms `c^i * y_i`,
//! - one combination `sum_i k_i * term_i + k` with public constants `k_i`.
//! The Pallas side holds two public cells: the Horner value and the sum.
//!
//! Mode `rows` uses the product rows of the fork. Mode `gates` builds each
//! product from AND gates (Karatsuba) for the comparison.
use std::time::Instant;

use ff::PrimeField;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            gf128_mul, BinaryCircuitBuilder, BinaryWire, GfLinear, GfWord, Key, OpeningProfile,
            Proof,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

const WORD_BITS: usize = 128;

/// A deterministic word for each index.
fn sample(index: u64) -> u128 {
    let digest = blake3::hash(&index.to_le_bytes());
    u128::from_le_bytes(digest.as_bytes()[..16].try_into().unwrap())
}

/// The arithmetic of the statement, in one of the two forms.
trait Arith {
    type Word: Clone;
    fn builder(&mut self) -> &mut BinaryCircuitBuilder;
    /// A committed input word with the given value.
    fn input(&mut self, value: u128) -> Self::Word;
    /// The committed word `a * b + d`.
    fn mul_add(&mut self, a: &Self::Word, b: &Self::Word, d: Option<&Self::Word>) -> Self::Word;
    /// The committed word `constant + sum(k * word)` with public constants.
    fn combine(&mut self, constant: u128, terms: &[(u128, Self::Word)]) -> Self::Word;
    /// The 128 contiguous slots of a word.
    fn bits(&mut self, word: &Self::Word) -> Vec<BinaryWire>;
}

/// The product rows of the fork: one row and 128 witness bits for a product.
struct Rows {
    b: BinaryCircuitBuilder,
    vals: Vec<bool>,
}

impl Arith for Rows {
    type Word = GfWord;
    fn builder(&mut self) -> &mut BinaryCircuitBuilder {
        &mut self.b
    }
    fn input(&mut self, value: u128) -> GfWord {
        self.vals.extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        self.b.gf_input().expect("input word")
    }
    fn mul_add(&mut self, a: &GfWord, b: &GfWord, d: Option<&GfWord>) -> GfWord {
        let d = d.map_or_else(GfLinear::default, GfLinear::word);
        self.b.gf_mul_add(&a.into(), &b.into(), &d).expect("product row")
    }
    fn combine(&mut self, constant: u128, terms: &[(u128, GfWord)]) -> GfWord {
        let mut form = GfLinear::constant(constant);
        for (k, word) in terms {
            form = form.plus_word(*k, word).expect("linear form");
        }
        self.b.gf_assign(&form).expect("linear row")
    }
    fn bits(&mut self, word: &GfWord) -> Vec<BinaryWire> {
        self.b.gf_bits(word).expect("word bits")
    }
}

/// The same arithmetic from AND gates: a Karatsuba product of 3^7 = 2,187
/// gates, then 128 output slots.
struct Gates {
    b: BinaryCircuitBuilder,
    vals: Vec<bool>,
}

impl Gates {
    /// The product of two binary polynomials of `n` coefficients.
    /// Each level keeps its result as derived wires: these cost no slot.
    fn karatsuba(&mut self, x: &[BinaryWire], y: &[BinaryWire]) -> Vec<BinaryWire> {
        let n = x.len();
        if n == 1 {
            return vec![self.b.and(&x[0], &y[0]).expect("and")];
        }
        let h = n / 2;
        let lo = self.karatsuba(&x[..h], &y[..h]);
        let hi = self.karatsuba(&x[h..], &y[h..]);
        let xs: Vec<_> = (0..h).map(|i| self.b.xor(&x[i], &x[h + i]).unwrap()).collect();
        let ys: Vec<_> = (0..h).map(|i| self.b.xor(&y[i], &y[h + i]).unwrap()).collect();
        let mid = self.karatsuba(&xs, &ys);
        let mut out = vec![BinaryWire::constant(false); 2 * n - 1];
        for i in 0..2 * h - 1 {
            out[i] = out[i].clone().xor(&lo[i]).unwrap();
            out[i + 2 * h] = out[i + 2 * h].clone().xor(&hi[i]).unwrap();
            let cross = mid[i].clone().xor(&lo[i]).unwrap().xor(&hi[i]).unwrap();
            out[i + h] = out[i + h].clone().xor(&cross).unwrap();
        }
        out.into_iter().map(|wire| self.b.derive(wire).expect("derive")).collect()
    }

    /// Reduce modulo X^128 + X^7 + X^2 + X + 1, from the top coefficient down.
    fn reduce(mut wires: Vec<BinaryWire>) -> Vec<BinaryWire> {
        for i in (WORD_BITS..wires.len()).rev() {
            let high = wires.pop().unwrap();
            for offset in [0, 1, 2, 7] {
                let at = i - WORD_BITS + offset;
                wires[at] = wires[at].clone().xor(&high).unwrap();
            }
        }
        wires
    }

    /// Give each wire its own committed slot. The slots are contiguous.
    fn commit(&mut self, wires: Vec<BinaryWire>) -> Vec<BinaryWire> {
        wires.into_iter().map(|wire| self.b.assign(wire, None).expect("assign")).collect()
    }
}

impl Arith for Gates {
    type Word = Vec<BinaryWire>;
    fn builder(&mut self) -> &mut BinaryCircuitBuilder {
        &mut self.b
    }
    fn input(&mut self, value: u128) -> Vec<BinaryWire> {
        self.vals.extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        (0..WORD_BITS).map(|_| self.b.input().expect("input")).collect()
    }
    fn mul_add(&mut self, a: &Self::Word, b: &Self::Word, d: Option<&Self::Word>) -> Self::Word {
        let product = self.karatsuba(a, b);
        let mut wires = Self::reduce(product);
        if let Some(d) = d {
            for (wire, add) in wires.iter_mut().zip(d) {
                *wire = wire.clone().xor(add).unwrap();
            }
        }
        self.commit(wires)
    }
    fn combine(&mut self, constant: u128, terms: &[(u128, Self::Word)]) -> Self::Word {
        // A product by a public constant is linear in the bits: bit `i` of
        // `k * w` is the XOR of the bits `m` of `w` with bit `i` of `k * X^m` set.
        let mut wires: Vec<_> =
            (0..WORD_BITS).map(|i| BinaryWire::constant((constant >> i) & 1 != 0)).collect();
        for (k, word) in terms {
            let images: Vec<u128> = (0..WORD_BITS).map(|m| gf128_mul(*k, 1 << m)).collect();
            for (i, wire) in wires.iter_mut().enumerate() {
                let mut bit = BinaryWire::constant(false);
                for (m, image) in images.iter().enumerate() {
                    if (image >> i) & 1 != 0 {
                        bit = bit.xor(&word[m]).unwrap();
                    }
                }
                let bit = self.b.derive(bit).expect("derive");
                *wire = wire.clone().xor(&bit).unwrap();
            }
        }
        self.commit(wires)
    }
    fn bits(&mut self, word: &Self::Word) -> Vec<BinaryWire> {
        word.clone()
    }
}

/// Build the statement with `n` products. Return the two public words.
fn statement<A: Arith>(a: &mut A, n: usize) -> [(A::Word, u128); 2] {
    assert!(n >= 8 && n.is_power_of_two());
    let terms = n / 4;
    // The combination is the last row, so the Horner part has one step less.
    let horner = n - 2 * terms - 1;

    let r_value = sample(1);
    let r = a.input(r_value);
    let mut acc_value = sample(2);
    let mut acc = a.input(acc_value);
    for step in 0..horner {
        let value = sample(1_000_000 + step as u64);
        let coefficient = a.input(value);
        acc = a.mul_add(&acc, &r, Some(&coefficient));
        acc_value = gf128_mul(acc_value, r_value) ^ value;
    }

    let c_value = sample(3);
    let c = a.input(c_value);
    let mut power = c.clone();
    let mut power_value = c_value;
    let mut sum_terms = Vec::with_capacity(terms);
    let mut sum_value = sample(4);
    for index in 0..terms {
        let value = sample(2_000_000 + index as u64);
        let constant = sample(3_000_000 + index as u64);
        let y = a.input(value);
        let term = a.mul_add(&power, &y, None);
        sum_value ^= gf128_mul(constant, gf128_mul(power_value, value));
        sum_terms.push((constant, term));
        power = a.mul_add(&power, &c, None);
        power_value = gf128_mul(power_value, c_value);
    }
    let sum = a.combine(sample(4), &sum_terms);
    [(acc, acc_value), (sum, sum_value)]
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
        Self { values: vec![Fp::zero(); self.values.len()] }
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
                            .assign_advice(|| "word", advice, row, || Value::known(self.values[row]))
                            .map(|c| c.cell())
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

fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    }
}

/// Build one form of the statement. Bind the public words to the cells.
fn build<A: Arith>(mut a: A, n: usize, vals: fn(A) -> (BinaryCircuitBuilder, Vec<bool>)) -> (BinaryCircuitBuilder, Vec<bool>, Vec<Fp>) {
    let public = statement(&mut a, n);
    let mut instance = Vec::new();
    for (cell, (word, value)) in public.iter().enumerate() {
        let bits = a.bits(word);
        a.builder().bind((0, cell), &bits).expect("bind");
        instance.push(Fp::from_u128(*value));
    }
    let (builder, inputs) = vals(a);
    (builder, inputs, instance)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log_n: usize = args.get(1).map_or(12, |s| s.parse().unwrap());
    let ladder: &str = args.get(2).map_or("beep:6-8", |s| s.as_str());
    let mode: &str = args.get(3).map_or("rows", |s| s.as_str());
    let row_log: Option<usize> = args.get(4).and_then(|s| s.parse().ok());
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let n = 1usize << log_n;

    let start = Instant::now();
    let (builder, inputs, instance) = match mode {
        "rows" => build(Rows { b: BinaryCircuitBuilder::new(), vals: Vec::new() }, n, |a| (a.b, a.vals)),
        "gates" => build(Gates { b: BinaryCircuitBuilder::new(), vals: Vec::new() }, n, |a| (a.b, a.vals)),
        _ => panic!("the mode is `rows` or `gates`"),
    };
    let cells = Cells { values: instance.clone() };
    let bit_count = builder.bit_count();
    let binary = builder.build();
    println!(
        "mode={mode} products={n} gf_rows={} binary_bits={bit_count} bits_per_product={:.1} inputs={} build_ms={:.1}",
        binary.gf_row_count(),
        bit_count as f64 / n as f64,
        inputs.len(),
        start.elapsed().as_secs_f64() * 1e3
    );

    let start = Instant::now();
    let key = Key::from_circuit_with_binary(
        5,
        &cells.without_witnesses(),
        b"experiment GF rows",
        None,
        binary,
        OpeningProfile { ladder, row_log, recursive_k: 3, query_grinding: 18, final_log: 0 },
    )
    .expect("compile");
    println!("key_ms={:.1}", start.elapsed().as_secs_f64() * 1e3);

    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut size = 0;
    for run in 0..6 {
        let start = Instant::now();
        let proof = key.prove_circuit_with_binary(&cells, &[&instance], &inputs).expect("prove").to_bytes();
        let p = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let decoded = Proof::from_bytes(&key, &proof).expect("decode");
        assert!(key.verify(&[&instance], &decoded), "verify");
        let v = start.elapsed().as_secs_f64() * 1e3;
        if run == 0 {
            for cell in 0..instance.len() {
                let mut wrong = instance.clone();
                wrong[cell] += Fp::one();
                assert!(!key.verify(&[&wrong], &decoded), "a wrong public word must fail");
            }
        } else {
            prove.push(p);
            verify.push(v);
        }
        size = proof.len();
        println!("run={run} bytes={} prove_ms={p:.1} verify_ms={v:.1}", proof.len());
    }
    prove.sort_by(|a, b| a.partial_cmp(b).unwrap());
    verify.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "RESULT mode={mode} products={n} ladder={ladder} binary_bits={bit_count} bytes={size} prove_ms_median={:.1} verify_ms_median={:.1} peak_rss_mb={:.0}",
        prove[prove.len() / 2],
        verify[verify.len() / 2],
        peak_rss() as f64 / 1048576.0
    );
}
