use super::{
    assemble,
    fp64_proof::{Fp64Key, Fp64Proof},
    Key, OpeningProfile, Proof, Relation,
};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{pcs::FIXED_SEED, BinaryCircuit, BinaryCircuitBuilder, BinaryWire},
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

// Halo2 only copies the third cell to the instance. The AND is enforced by BitZ.
#[derive(Default)]
struct Cells([bool; 3]);

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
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
        let output = layouter.assign_region(
            || "binary inputs and output",
            |mut region| {
                let assign = |region: &mut crate::circuit::Region<'_, Fp>, row: usize| {
                    region.assign_advice(
                        || "bit",
                        advice,
                        row,
                        || Value::known(Fp::from(u64::from(self.0[row]))),
                    )
                };
                assign(&mut region, 0)?;
                assign(&mut region, 1)?;
                Ok(assign(&mut region, 2)?.cell())
            },
        )?;
        layouter.constrain_instance(output, instance, 0)
    }
}

#[test]
fn binary_and_is_bound_to_halo2_cells_and_the_instance() {
    check_binary_binding("beep:6-8");
}

#[test]
fn masked_binary_and_is_bound_to_halo2_cells_and_the_instance() {
    check_binary_binding("beep-mask-gkr:6-8");
}

#[test]
fn separated_binary_claim_binds_halo2_cells() {
    let mut builder = BinaryCircuitBuilder::new();
    let left = builder.input().unwrap();
    let right = builder.input().unwrap();
    let output = builder.and(&left, &right).unwrap();
    for (row, bit) in [left, right, output].into_iter().enumerate() {
        builder.bind((0, row), &[bit]).unwrap();
    }
    let key = Fp64Key::from_circuit_with_separated_binary(
        4,
        &Cells::default(),
        b"test separated binary bindings",
        None,
        builder.build(),
        OpeningProfile {
            ladder: "beep-mask-pallas-compact:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap();
    assert_eq!(key.opening_columns(), (1, 16));
    let inputs = [true, true];
    let public = [Fp::from(1)];
    let proof = key
        .prove_circuit_with_binary(&Cells([true, true, true]), &[&public], &inputs)
        .unwrap();
    let proof = Fp64Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&public], &proof));

    let zero = [Fp::from(0)];
    assert!(!key.verify(&[&zero], &proof));
    // Both witnesses satisfy their own relations, but their bound bits differ.
    // The opening has no accepting transcript for them, so the prover stops.
    // `separated_bindings_reject_mismatched_bits` checks the claim directly.
    assert!(key
        .prove_circuit_with_binary(&Cells([true, true, false]), &[&zero], &inputs)
        .is_err());
}

fn check_binary_binding(ladder: &str) {
    let mut builder = BinaryCircuitBuilder::new();
    let a = builder.input().unwrap();
    let b = builder.input().unwrap();
    let c = builder.and(&a, &b).unwrap();
    for (row, bit) in [a, b, c].into_iter().enumerate() {
        builder.bind((0, row), &[bit]).unwrap();
    }
    let key = Key::from_circuit_with_binary(
        4,
        &Cells::default(),
        b"test circuit",
        None,
        builder.build(),
        OpeningProfile {
            ladder,
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap();
    let one = [Fp::from(1)];
    let zero = [Fp::from(0)];
    let cells = Cells([true, true, true]);
    let inputs = [true, true];
    let proof = key
        .prove_circuit_with_binary(&cells, &[&one], &inputs)
        .unwrap();
    let proof = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&one], &proof));
    assert!(!key.verify(&[&zero], &proof));

    // Both sides are internally consistent: only the cross-system binding fails.
    let wrong_output = Cells([true, true, false]);
    assert!(key
        .prove_circuit_with_binary(&wrong_output, &[&zero], &inputs)
        .is_err());
    assert!(key
        .prove_circuit_with_binary(&cells, &[&one], &[true])
        .is_err());
}

const BYTE: usize = 8;

/// Two byte operands, their mixed byte, and a full-width field element. Halo2
/// only copies the mixed byte to the instance. BitZ enforces the gates.
#[derive(Clone, Default)]
struct Words {
    x: u8,
    y: u8,
    z: u8,
    w: Fp,
}

impl Circuit<Fp> for Words {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        Cells::configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let values = [self.x, self.y, self.z]
            .map(|byte| Fp::from(u64::from(byte)))
            .into_iter()
            .chain([self.w]);
        let output = layouter.assign_region(
            || "bound words",
            |mut region| {
                let mut cells = Vec::new();
                for (row, value) in values.clone().enumerate() {
                    cells.push(region.assign_advice(
                        || "word",
                        advice,
                        row,
                        || Value::known(value),
                    )?);
                }
                Ok(cells[2].cell())
            },
        )?;
        layouter.constrain_instance(output, instance, 0)
    }
}

/// `z_i = ((x_i ^ y_{i+3}) & y_i) ^ x_{i+1} ^ 1`, with indices modulo eight.
fn mix(x: u8, y: u8) -> u8 {
    let bit = |word: u8, index: usize| (word >> (index % BYTE)) & 1;
    (0..BYTE).fold(0, |z, i| {
        z | ((((bit(x, i) ^ bit(y, i + 3)) & bit(y, i)) ^ bit(x, i + 1) ^ 1) << i)
    })
}

/// Eight product gates with a derived operand, a committed operand and an
/// affine part that has a constant. Rows 0 to 3 hold `x`, `y`, `z` and `w`.
fn word_circuit() -> BinaryCircuit {
    let mut builder = BinaryCircuitBuilder::new();
    let mut inputs = |count: usize| -> Vec<BinaryWire> {
        (0..count).map(|_| builder.input().unwrap()).collect()
    };
    let x = inputs(BYTE);
    let y = inputs(BYTE);
    let w = inputs(Fp::NUM_BITS as usize);
    let z: Vec<_> = (0..BYTE)
        .map(|i| {
            let parity = builder.xor(&x[i], &y[(i + 3) % BYTE]).unwrap();
            let left = builder.derive(parity).unwrap();
            let linear = builder
                .xor(&x[(i + 1) % BYTE], &BinaryWire::constant(true))
                .unwrap();
            builder.assign(linear, Some([left, y[i].clone()])).unwrap()
        })
        .collect();
    for (row, bits) in [&x, &y, &z, &w].into_iter().enumerate() {
        builder.bind((0, row), bits).unwrap();
    }
    builder.build()
}

/// The binary inputs in allocation order, with `w` as a 255-bit integer.
fn word_inputs(x: u8, y: u8, w: [u8; 32]) -> Vec<bool> {
    let bits = |bytes: &[u8], count: usize| {
        (0..count)
            .map(|i| (bytes[i / 8] >> (i % 8)) & 1 != 0)
            .collect::<Vec<_>>()
    };
    [
        bits(&[x], BYTE),
        bits(&[y], BYTE),
        bits(&w, Fp::NUM_BITS as usize),
    ]
    .concat()
}

/// The integer `w + p`, which fits in 255 bits and reduces to `w`.
fn modulus_alias(w: u32) -> [u8; 32] {
    let mut bytes = (-Fp::ONE).to_repr();
    let low = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let sum = low.checked_add(u64::from(w) + 1).expect("no carry");
    bytes[..8].copy_from_slice(&sum.to_le_bytes());
    bytes
}

fn word_profile(ladder: &str, row_log: Option<usize>) -> OpeningProfile<'_> {
    OpeningProfile {
        ladder,
        row_log,
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    }
}

/// Exercise one key with several batched gates and multi-bit bindings.
fn check_words(
    prove: impl Fn(&Words, &[Fp], &[bool]) -> Option<Vec<u8>>,
    verify: impl Fn(&[Fp], &[u8]) -> bool,
) {
    let (x, y) = (0xb5, 0x6e);
    let z = mix(x, y);
    let cells = Words {
        x,
        y,
        z,
        w: -Fp::from(7),
    };
    let public = [Fp::from(u64::from(z))];
    let inputs = word_inputs(x, y, cells.w.to_repr());
    let bytes = prove(&cells, &public, &inputs).expect("consistent words");
    assert!(verify(&public, &bytes));

    // A different public output and every changed proof byte are rejected.
    assert!(!verify(&[public[0] + Fp::ONE], &bytes));
    assert!(!verify(&public, &bytes[..bytes.len() - 1]));
    let last = bytes.len() - 1;
    for position in (0..=8).map(|i| i * last / 8).chain([40, 80]) {
        let mut tampered = bytes.clone();
        tampered[position] ^= 1;
        assert!(!verify(&public, &tampered), "byte {position}");
    }

    // The prover has no accepting transcript when a Halo2 cell disagrees
    // with a gate output or with the operand bits bound to it.
    let wrong_output = Words {
        z: z ^ 1,
        ..cells.clone()
    };
    let wrong_public = [Fp::from(u64::from(z ^ 1))];
    assert!(prove(&wrong_output, &wrong_public, &inputs).is_none());
    let wrong_operand = Words {
        x: x ^ 0x10,
        ..cells.clone()
    };
    assert!(prove(&wrong_operand, &public, &inputs).is_none());

    // A full-width binding accepts only the canonical 255-bit encoding.
    let small = Words {
        w: Fp::from(5),
        ..cells
    };
    let canonical = word_inputs(x, y, small.w.to_repr());
    assert!(prove(&small, &public, &canonical).is_some_and(|bytes| verify(&public, &bytes)));
    let alias = word_inputs(x, y, modulus_alias(5));
    assert!(prove(&small, &public, &alias).is_none());
}

#[test]
fn batched_binary_gates_bind_words_and_reject_tampering() {
    for ladder in ["beep:6-8", "beep-mask-gkr:6-8"] {
        let key = Key::from_circuit_with_binary(
            4,
            &Words::default(),
            b"test words",
            None,
            word_circuit(),
            word_profile(ladder, None),
        )
        .unwrap();
        check_words(
            |cells, public, inputs| {
                let proof = key.prove_circuit_with_binary(cells, &[public], inputs);
                proof.ok().map(|proof| proof.to_bytes())
            },
            |public, bytes| {
                Proof::from_bytes(&key, bytes).is_some_and(|proof| key.verify(&[public], &proof))
            },
        );
    }
}

#[test]
fn separated_binary_gates_bind_words_and_reject_tampering() {
    let key = Fp64Key::from_circuit_with_separated_binary(
        4,
        &Words::default(),
        b"test separated words",
        None,
        word_circuit(),
        word_profile("beep-mask-pallas-compact:6-8", Some(16)),
    )
    .unwrap();
    check_words(
        |cells, public, inputs| {
            let proof = key.prove_circuit_with_binary(cells, &[public], inputs);
            proof.ok().map(|proof| proof.to_bytes())
        },
        |public, bytes| {
            Fp64Proof::from_bytes(&key, bytes).is_some_and(|proof| key.verify(&[public], &proof))
        },
    );
}

#[test]
fn fp64_reserves_bridge_pads_when_the_witness_fills_the_grid() {
    let profile = word_profile("beep-mask-pallas-compact:6-8", Some(16));
    let cells = Cells([false, false, true]);
    for separated in [false, true] {
        // The one-bit public cell occupies a whole column in the separated layout.
        let prefix = if separated { 1 << 16 } else { 1 };
        let count = (1 << 20) - prefix;
        let mut builder = BinaryCircuitBuilder::new();
        for _ in 1..count {
            builder.input().unwrap();
        }
        let last = builder.input().unwrap();
        builder.bind((0, 2), &[last]).unwrap();
        let binary = builder.build();
        let key = if separated {
            Fp64Key::from_circuit_with_separated_binary(4, &cells, b"grid", None, binary, profile)
                .unwrap()
        } else {
            let native =
                Key::from_circuit_with_binary(4, &cells, b"grid", None, binary, profile).unwrap();
            assert_eq!(native.relation.bits, 1 << 20);
            Fp64Key::from_hinoki(native).unwrap()
        };
        assert_eq!(key.opening_columns(), (if separated { 1 } else { 32 }, 32));
        let mut inputs = vec![false; count];
        inputs[count - 1] = true;
        let public = [Fp::ONE];
        let proof = key
            .prove_circuit_with_binary(&cells, &[&public], &inputs)
            .unwrap();
        let proof = Fp64Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
        assert!(key.verify(&[&public], &proof));
        assert!(!key.verify(&[&[Fp::ZERO]], &proof));
    }
}

#[test]
fn separated_fp64_sizes_only_the_actual_bridge() {
    let profile = OpeningProfile {
        recursive_k: 4,
        ..word_profile("beep-mask-pallas-compact:4-5", Some(16))
    };
    let cells = Cells([false, false, true]);
    let compile = |bits| {
        // The arithmetic prefix takes one column. Only the last input is public.
        let mut builder = BinaryCircuitBuilder::new();
        for _ in 1..bits - (1 << 16) {
            builder.input().unwrap();
        }
        let last = builder.input().unwrap();
        builder.bind((0, 2), &[last]).unwrap();
        Fp64Key::from_circuit_with_separated_binary(
            4,
            &cells,
            b"grid",
            None,
            builder.build(),
            profile,
        )
    };
    // Sizing all columns as Pallas folds rejected even the first of these.
    for bits in [1_710_337, 1_725_824] {
        let key = compile(bits).unwrap();
        assert_eq!(key.opening_columns(), (1, 32));
        assert_eq!(key.packed_words(), 1 << 14);
    }
    // The next bit exceeds the compact policy's actual mask budget.
    assert_eq!(compile(1_725_825).unwrap_err(), "invalid BEEP parameters");
}

#[test]
fn fp64_checks_the_final_message_length_after_sizing() {
    // A four-column witness needs eight columns to hold the bridge lanes.
    let mut profile = word_profile("beep-mask-pallas-compact:6-8", Some(18));
    let cells = Cells::default();
    let compile = |profile| {
        Fp64Key::from_circuit_with_separated_binary(
            4,
            &cells,
            b"grid",
            None,
            BinaryCircuit::default(),
            profile,
        )
    };
    let mut native = Key::from_circuit(4, &cells, b"grid", profile).unwrap();
    profile.final_log = native.beep.final_log();
    native.select_opening_profile(profile).unwrap();
    let error = "invalid BEEP final message length";
    assert_eq!(Fp64Key::from_hinoki(native).unwrap_err(), error);
    assert_eq!(compile(profile).unwrap_err(), error);
    profile.final_log += 1;
    assert_eq!(compile(profile).unwrap().opening_columns(), (8, 8));
}

#[test]
fn separated_layout_requires_the_masked_binary_sumcheck() {
    let mut cs = ConstraintSystem::default();
    let config = Words::configure(&mut cs);
    let data = assemble(4, cs, config, &Words::default()).unwrap();
    let compile = || Relation::compile_binary(&data, None, word_circuit(), true, Some(1 << 16));
    // Only the masked binary sumcheck checks the separated cell bindings.
    for ladder in ["beep:6-8", "beep-mask:6-8", "beep-mask-binary:6-8"] {
        let profile = word_profile(ladder, Some(16));
        assert!(Key::from_relation(compile().unwrap(), b"test words", profile, None).is_err());
    }
    let profile = word_profile("beep-mask-gkr:6-8", Some(16));
    assert!(Key::from_relation(compile().unwrap(), b"test words", profile, None).is_ok());
}

/// Run `prove` with fixed random seeds on this thread, so that two runs give
/// the same proof bytes. A seed drawn on another thread still comes from the
/// system, so the test also fails when a seed moves to a worker thread.
fn with_fixed_seeds<T>(key: [u8; 32], prove: impl FnOnce() -> T) -> T {
    let previous = FIXED_SEED.replace(Some((key, 0)));
    let result = prove();
    FIXED_SEED.set(previous);
    result
}

const MIXED_INPUTS: usize = 512;
const MIXED_ROUNDS: usize = 8;

/// The input bits of `mixed_circuit`.
fn mixed_inputs() -> Vec<bool> {
    (0..MIXED_INPUTS)
        .map(|i| (i.wrapping_mul(0x9e37_79b9) >> 11) & 1 != 0)
        .collect()
}

/// Rounds of AND gates over 512 input bits, with XOR forms between them.
/// The first two inputs and their AND are bound to the cells of `Cells`.
fn mixed_circuit() -> BinaryCircuit {
    let mut builder = BinaryCircuitBuilder::new();
    let inputs: Vec<_> = (0..MIXED_INPUTS)
        .map(|_| builder.input().unwrap())
        .collect();
    let mut state = inputs.clone();
    for round in 0..MIXED_ROUNDS {
        let previous = state.clone();
        for (i, bit) in state.iter_mut().enumerate() {
            let left = &previous[i];
            let right = &previous[(i + 1 + round) % MIXED_INPUTS];
            let product = builder.and(left, right).unwrap();
            *bit = builder
                .xor(&product, &previous[(i + 7) % MIXED_INPUTS])
                .unwrap();
        }
    }
    let output = builder.and(&inputs[0], &inputs[1]).unwrap();
    for (row, bit) in [&inputs[0], &inputs[1], &output].into_iter().enumerate() {
        builder.bind((0, row), std::slice::from_ref(bit)).unwrap();
    }
    builder.build()
}

/// The prover splits its loops over the threads of the pool. Each split
/// must give the bytes of one thread, in the clear profile, in the masked
/// profiles, and with separated binary columns. The masked provers take
/// fixed random seeds.
#[test]
fn proof_bytes_do_not_depend_on_the_thread_count() {
    let inputs = mixed_inputs();
    let cells = Cells([inputs[0], inputs[1], inputs[0] & inputs[1]]);
    let public = [Fp::from(u64::from(inputs[0] & inputs[1]))];
    let profile = |ladder, row_log| OpeningProfile {
        ladder,
        row_log,
        recursive_k: 3,
        query_grinding: 8,
        final_log: 0,
    };
    let in_pool = |threads: usize, prove: &(dyn Fn() -> Vec<u8> + Sync)| {
        maybe_rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| with_fixed_seeds([7; 32], prove))
    };
    for ladder in [
        "beep:6-8",
        "beep-mask-gkr:6-8",
        "beep-mask-pallas-compact:6-8",
    ] {
        let key = Key::from_circuit_with_binary(
            4,
            &Cells::default(),
            b"test thread count",
            None,
            mixed_circuit(),
            profile(ladder, None),
        )
        .unwrap();
        let prove = || {
            key.prove_circuit_with_binary(&cells, &[&public], &inputs)
                .unwrap()
                .to_bytes()
        };
        let bytes = in_pool(1, &prove);
        let proof = Proof::from_bytes(&key, &bytes).unwrap();
        assert!(key.verify(&[&public], &proof), "{ladder}");
        for threads in [2, 4, 7] {
            assert!(
                in_pool(threads, &prove) == bytes,
                "{ladder}, {threads} threads"
            );
        }
    }
    let key = Fp64Key::from_circuit_with_separated_binary(
        4,
        &Cells::default(),
        b"test thread count",
        None,
        mixed_circuit(),
        profile("beep-mask-pallas-compact:6-8~14-10", Some(16)),
    )
    .unwrap();
    let prove = || {
        key.prove_circuit_with_binary(&cells, &[&public], &inputs)
            .unwrap()
            .to_bytes()
    };
    let bytes = in_pool(1, &prove);
    let proof = Fp64Proof::from_bytes(&key, &bytes).unwrap();
    assert!(key.verify(&[&public], &proof));
    for threads in [2, 4, 7] {
        assert!(
            in_pool(threads, &prove) == bytes,
            "separated, {threads} threads"
        );
    }
}
