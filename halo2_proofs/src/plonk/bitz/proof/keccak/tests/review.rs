//! EXPERIMENT (review of the masked prover): the bytes of masked proofs with
//! fixed random seeds.
//!
//! This file is the same in the tree under review and in a tree of the
//! commit `d8aeed91` (the code before memory round 3) that has the test
//! hook `FIXED_SEED`. Each test prints one line for each proof. The lines
//! of the two trees must be equal. Then, for each choice of the random
//! values of the test, the two provers send the same proof.
//!
//! The statement has bit gates, a derived wire, product rows, exponent
//! rows, Keccak permutations and Pallas rows. Pallas cells are bound to
//! input bits, gate outputs, row outputs and permutation outputs.
//!
//! Run (one thread, then the default pool):
//! `RAYON_NUM_THREADS=1 cargo +1.97.1 test -p halo2_proofs --release
//! --features unstable-hinoki,multicore --lib -- review_ --nocapture
//! --test-threads=1`.

use super::*;
use crate::{
    plonk::{
        bitz::{pcs::FIXED_SEED, GfWord},
        Selector,
    },
    poly::Rotation,
};

/// The generator of the lift: the element X.
const G: u128 = 2;

/// The Pallas side: rows `a * b = c`.
#[derive(Clone, Default)]
struct Products {
    rows: Vec<[Fp; 3]>,
    public: Vec<(usize, usize)>,
}

impl Circuit<Fp> for Products {
    type Config = ([Column<Advice>; 3], Column<Instance>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            rows: vec![[Fp::from(0); 3]; self.rows.len()],
            public: self.public.clone(),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = [(); 3].map(|_| meta.advice_column());
        let instance = meta.instance_column();
        for column in advice {
            meta.enable_equality(column);
        }
        meta.enable_equality(instance);
        let selector = meta.selector();
        meta.create_gate("product", |meta| {
            let q = meta.query_selector(selector);
            let [a, b, c] = advice.map(|column| meta.query_advice(column, Rotation::cur()));
            vec![q * (a * b - c)]
        });
        (advice, instance, selector)
    }

    fn synthesize(
        &self,
        (advice, instance, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "products",
            |mut region| {
                let mut cells = Vec::with_capacity(self.rows.len());
                for (row, values) in self.rows.iter().enumerate() {
                    selector.enable(&mut region, row)?;
                    let mut assigned = Vec::with_capacity(3);
                    for (column, value) in advice.iter().zip(values) {
                        let cell = region.assign_advice(
                            || "cell",
                            *column,
                            row,
                            || Value::known(*value),
                        )?;
                        assigned.push(cell.cell());
                    }
                    cells.push(assigned);
                }
                Ok(cells)
            },
        )?;
        for (index, &(column, row)) in self.public.iter().enumerate() {
            layouter.constrain_instance(cells[row][column], instance, index)?;
        }
        Ok(())
    }
}

/// The binary side under construction.
struct Binary {
    builder: BinaryCircuitBuilder,
    inputs: Vec<bool>,
    /// The first slot and the width of the bits of the cell `(0, row)`,
    /// for the rows after the rows of input products.
    bound: Vec<(usize, usize)>,
}

impl Binary {
    fn input_bits(&mut self, values: impl Iterator<Item = bool>) -> Vec<BinaryWire> {
        values
            .map(|value| {
                self.inputs.push(value);
                self.builder.input().unwrap()
            })
            .collect()
    }

    fn input_word(&mut self, value: u128, width: usize) -> Vec<BinaryWire> {
        self.input_bits((0..width).map(|bit| (value >> bit) & 1 != 0))
    }

    fn keccak(&mut self, input: &[BinaryWire]) -> Vec<BinaryWire> {
        self.builder.keccak_f1600(input).unwrap()
    }

    fn bits(&self, word: &GfWord) -> Vec<BinaryWire> {
        self.builder.gf_bits(word).unwrap()
    }

    /// Bind the next cell `(0, row)` to contiguous slots.
    fn bind_next(&mut self, wires: &[BinaryWire]) {
        let row = INPUT_ROWS + self.bound.len();
        self.builder.bind((0, row), wires).unwrap();
        let start = self.builder.wire_index(&wires[0]).unwrap();
        self.bound.push((start, wires.len()));
    }
}

/// Rows `x * y = c` with three cells bound to input bits.
const INPUT_ROWS: usize = 4;

fn input_row(row: usize) -> (u64, u64) {
    (sample(300 + row as u64), sample(400 + row as u64))
}

/// The binary circuit, its inputs and the bound slots. `filler` free input
/// bits come first, and the same number lies between the parts.
fn binary(filler: usize) -> Binary {
    let mut s = Binary {
        builder: BinaryCircuitBuilder::new(),
        inputs: Vec::new(),
        bound: Vec::new(),
    };
    s.input_bits((0..filler).map(|bit| bit % 3 == 0));

    // The rows of input products: two factors of 64 bits and their
    // integer product of 128 bits.
    let mut products = Vec::new();
    for row in 0..INPUT_ROWS {
        let (x, y) = input_row(row);
        let x_bits = s.input_word(x.into(), 64);
        let y_bits = s.input_word(y.into(), 64);
        let c_bits = s.input_word(u128::from(x) * u128::from(y), 128);
        s.builder.bind((0, row), &x_bits).unwrap();
        s.builder.bind((1, row), &y_bits).unwrap();
        s.builder.bind((2, row), &c_bits).unwrap();
        products.push(c_bits);
    }
    s.input_bits((0..filler).map(|bit| bit % 5 == 1));

    // A permutation of plain inputs.
    let state = sample_state(21);
    let wires = s.input_bits(state_bits(&state));
    let first = s.keccak(&wires);

    // AND gates read the output and a Pallas product.
    let gates: Vec<_> = (0..128)
        .map(|i| s.builder.and(&first[i], &products[0][i]).unwrap())
        .collect();

    // A product row reads the gate outputs and 128 output bits.
    let a = s.builder.gf_word(&gates).unwrap();
    let b = s.builder.gf_word(&first[256..384]).unwrap();
    let product = s
        .builder
        .gf_mul_add(&(&a).into(), &(&b).into(), &GfLinear::constant(9))
        .unwrap();
    let product_bits = s.bits(&product);

    // Exponent rows. The exponents are gate outputs, bits of a product
    // row, bits of a Pallas product and output bits of a permutation.
    let e1 = s.builder.gf_exp(G, &gates[..97]).unwrap();
    let e2 = s.builder.gf_exp(G, &product_bits[..86]).unwrap();
    let other = u128::from(sample(5)) | (u128::from(sample(6)) << 64);
    let e3 = s.builder.gf_exp(other, &products[1]).unwrap();
    let e4 = s.builder.gf_exp(G, &first[512..595]).unwrap();

    // Product rows read the powers.
    let p2 = s.builder.gf_mul(&(&e1).into(), &(&e2).into()).unwrap();
    let p3 = s
        .builder
        .gf_mul_add(&(&e3).into(), &(&e4).into(), &(&p2).into())
        .unwrap();
    let p3_bits = s.bits(&p3);
    let e2_bits = s.bits(&e2);
    s.input_bits((0..filler).map(|bit| bit % 7 == 2));

    // The next permutation reads the first output, with a product and a
    // power on four lanes, a derived wire on one bit and constants on a
    // lane.
    let mut next = first.clone();
    for (bit, wire) in p3_bits.iter().enumerate() {
        next[bit] = next[bit].clone().xor(wire).unwrap();
    }
    for (bit, wire) in e2_bits.iter().enumerate() {
        next[128 + bit] = next[128 + bit].clone().xor(wire).unwrap();
    }
    let derived = s
        .builder
        .derive(gates[0].clone().xor(&gates[1]).unwrap())
        .unwrap();
    next[700] = next[700].clone().xor(&derived).unwrap();
    for wire in &mut next[64 * 20..64 * 21] {
        *wire = BinaryWire::constant(true);
    }
    let second = s.keccak(&next);

    // Two permutations in a chain. The last one also reads a Pallas
    // product.
    let third = s.keccak(&second);
    let mut next = third.clone();
    for (bit, wire) in products[2].iter().enumerate() {
        next[900 + bit] = next[900 + bit].clone().xor(wire).unwrap();
    }
    let fourth = s.keccak(&next);
    // A permutation of plain inputs after the chain.
    let state = sample_state(22);
    let wires = s.input_bits(state_bits(&state));
    let fifth = s.keccak(&wires);

    // Gates, a product row and an exponent row follow the permutations.
    let last: Vec<_> = (0..128)
        .map(|i| s.builder.and(&fourth[i], &fifth[1000 + i]).unwrap())
        .collect();
    let last_word = s.builder.gf_word(&last).unwrap();
    let square = s
        .builder
        .gf_mul(&(&last_word).into(), &(&last_word).into())
        .unwrap();
    let e5 = s.builder.gf_exp(G, &last[..86]).unwrap();
    s.input_bits((0..filler).map(|bit| bit % 11 == 3));

    // Pallas cells read a row output, permutation outputs, a power, gate
    // outputs and a product.
    let square_bits = s.bits(&square);
    let e5_bits = s.bits(&e5);
    s.bind_next(&square_bits);
    s.bind_next(&fourth[1472..1600]);
    s.bind_next(&e5_bits);
    s.bind_next(&gates);
    s.bind_next(&product_bits);
    s.bind_next(&second[100..300]);

    assert_eq!(s.builder.keccak_count(), 5);
    assert_eq!(s.builder.gf_row_count(), 4);
    assert_eq!(s.builder.gf_exp_count(), 5);
    s
}

/// The integer of `width` bits from `start`, as a field element. The
/// widths of this file are below 254.
fn integer(bits: &[bool], start: usize, width: usize) -> Fp {
    let mut repr = [0u8; 32];
    for (i, &bit) in bits[start..start + width].iter().enumerate() {
        repr[i / 8] |= u8::from(bit) << (i % 8);
    }
    Option::<Fp>::from(Fp::from_repr(repr)).unwrap()
}

/// The Pallas side for the bits of the binary side.
fn pallas(binary: &Binary, bits: &[bool]) -> (Products, Vec<Fp>) {
    let mut rows = Vec::new();
    for row in 0..INPUT_ROWS {
        let (x, y) = input_row(row);
        rows.push([
            Fp::from(x),
            Fp::from(y),
            Fp::from_u128(u128::from(x) * u128::from(y)),
        ]);
    }
    for (index, &(start, width)) in binary.bound.iter().enumerate() {
        let a = integer(bits, start, width);
        let b = Fp::from(3 + index as u64);
        rows.push([a, b, a * b]);
    }
    let mut public = vec![(2, 0), (1, 3)];
    public.extend((INPUT_ROWS..rows.len()).map(|row| (2, row)));
    let instance = public
        .iter()
        .map(|&(column, row)| rows[row][column])
        .collect();
    (Products { rows, public }, instance)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Print one line for each proof of each ladder and seed.
fn digests(name: &str, filler: usize, ladders: &[&str]) {
    for ladder in ladders {
        let built = binary(filler);
        let slots = built.builder.bit_count();
        let circuit = built.builder.build();
        let bits = circuit.evaluate(&built.inputs).unwrap();
        let side = Binary {
            builder: BinaryCircuitBuilder::new(),
            inputs: built.inputs,
            bound: built.bound,
        };
        let (cells, instance) = pallas(&side, &bits);
        let key = Key::from_circuit_with_binary(
            5,
            &cells.without_witnesses(),
            b"review of the masked prover",
            None,
            circuit,
            OpeningProfile {
                ladder,
                row_log: None,
                recursive_k: 3,
                query_grinding: 18,
                final_log: 0,
            },
        );
        let key = match key {
            Ok(key) => key,
            Err(error) => {
                println!("REVIEW {name} ladder={ladder} no key: {error}");
                continue;
            }
        };
        println!(
            "REVIEW {name} ladder={ladder} slots={slots} circuit={}",
            hex(&key.circuit_digest())
        );
        for seed in [1u8, 2] {
            let prove = || {
                FIXED_SEED.set(Some(([seed; 32], 0)));
                let proof = key.prove_circuit_with_binary(&cells, &[&instance], &side.inputs);
                let drawn = FIXED_SEED.take().map(|(_, drawn)| drawn);
                (proof.unwrap().to_bytes(), drawn)
            };
            let (bytes, drawn) = prove();
            // The fixed seed fixes the proof.
            assert!(prove().0 == bytes, "{ladder}: two proofs of one seed");
            let proof = Proof::from_bytes(&key, &bytes).unwrap();
            assert!(key.verify(&[&instance], &proof), "{ladder}");
            let mut wrong = instance.clone();
            wrong[2] += Fp::from(1);
            assert!(!key.verify(&[&wrong], &proof), "{ladder}");
            println!(
                "REVIEW {name} ladder={ladder} seed={seed} bytes={} drawn={drawn:?} digest={}",
                bytes.len(),
                blake3::hash(&bytes).to_hex()
            );
            if let Some(folder) = std::env::var_os("REVIEW_DUMP_DIR") {
                let file = format!("{name}-{}-{seed}.bin", ladder.replace('/', "_"));
                std::fs::write(std::path::Path::new(&folder).join(file), &bytes).unwrap();
            }
        }
    }
}

/// The masked profiles of the fork on a small grid, and one clear profile.
#[test]
fn review_small_statement_digests() {
    digests(
        "small",
        0,
        &[
            "beep:6-8",
            "beep-mask:6-8",
            "beep-mask-binary:6-8",
            "beep-mask-gkr:6-8",
            "beep-mask-folds:6-8",
            "beep-mask-pallas-bits:6-8",
            "beep-mask-pallas:6-8",
            "beep-mask-pallas-compact:6-8",
            "beep-mask-pallas-compact:6-8~14-10",
        ],
    );
}

/// A grid of about two million bits: the opening has room for three
/// levels, and the Pallas side reads separate blocks of the witness.
#[test]
fn review_large_statement_digests() {
    digests(
        "large",
        400_000,
        &[
            "beep:6-8+third=4/8",
            "beep-mask:6-8",
            "beep-mask:6-8+third=4/8",
            "beep-mask-gkr:6-8",
            "beep-mask-pallas-compact:6-8",
            "beep-mask-pallas-compact:6-8+third=4/8",
            "beep-mask-pallas-compact:6-8~14-14+third=3/8~14",
        ],
    );
}
