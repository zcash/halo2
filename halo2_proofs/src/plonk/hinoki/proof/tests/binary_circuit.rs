use super::{
    compile_relation,
    fp64_proof::{Fp64Key, Fp64Proof},
    Key, OpeningProfile, Proof,
};
use crate::{
    circuit::{
        binary::{BinaryWire, SegmentInput, SegmentOutput, WordAdditions},
        Layouter, SimpleFloorPlanner, Value,
    },
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Instance},
};
use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;

fn configure(meta: &mut ConstraintSystem<Fp>) -> (Column<Advice>, Column<Instance>) {
    let advice = meta.advice_column();
    let instance = meta.instance_column();
    meta.enable_equality(advice);
    meta.enable_equality(instance);
    (advice, instance)
}

/// The AND of two bit cells, which is the public input. The arithmetic circuit
/// has no gate: the binary circuit computes the output cell.
#[derive(Default)]
struct And([Value<bool>; 2]);

impl Circuit<Fp> for And {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let operands = layouter.assign_region(
            || "operands",
            |mut region| {
                (0..2)
                    .map(|offset| {
                        region.assign_advice(
                            || "bit",
                            advice,
                            offset,
                            || self.0[offset].map(|bit| Fp::from(u64::from(bit))),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let outputs = layouter.assign_segment(
            || "and",
            WordAdditions::default(),
            &[
                SegmentInput::from_cell(&|| "left".into(), &operands[0], 1),
                SegmentInput::from_cell(&|| "right".into(), &operands[1], 1),
            ],
            |mut segment, inputs| {
                let output = segment.and(&inputs[0][0], &inputs[1][0])?;
                Ok(vec![SegmentOutput::new(|| "output".into(), &[output])])
            },
        )?;
        let output = layouter.assign_region(
            || "output",
            |mut region| region.assign_advice_from_bits(|| "output", advice, 0, &outputs[0]),
        )?;
        layouter.constrain_instance(output.cell(), instance, 0)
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
    let key = Fp64Key::from_circuit_with_separated_binary(
        &And::default(),
        b"test separated binary bindings",
        None,
        word_profile("beep-mask-pallas-compact:6-8", Some(16)),
    )
    .unwrap();
    assert_eq!(key.opening_columns(), (1, 16));
    let circuit = And([Value::known(true); 2]);
    let public = [Fp::from(1)];
    let proof = key.prove_circuit(&circuit, &[&public]).unwrap();
    let proof = Fp64Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&public], &proof));

    let zero = [Fp::from(0)];
    assert!(!key.verify(&[&zero], &proof));
    // The output cell is the AND of the operands, so no witness has it equal a
    // public input of zero, and the prover stops.
    assert!(key.prove_circuit(&circuit, &[&zero]).is_err());
    // An operand cell that is not a bit does not equal the bit that the
    // binary circuit is given for it.
    let two = TwoAnd(Fp::from(2));
    assert!(key.prove_circuit(&two, &[&zero]).is_err());
}

/// [`And`] with a left operand cell of any value, and a right operand of one.
struct TwoAnd(Fp);

impl Circuit<Fp> for TwoAnd {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self(Fp::ZERO)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let operands = layouter.assign_region(
            || "operands",
            |mut region| {
                [self.0, Fp::ONE]
                    .into_iter()
                    .enumerate()
                    .map(|(offset, value)| {
                        region.assign_advice(|| "bit", advice, offset, || Value::known(value))
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let outputs = layouter.assign_segment(
            || "and",
            WordAdditions::default(),
            &[
                SegmentInput::from_cell(&|| "left".into(), &operands[0], 1),
                SegmentInput::from_cell(&|| "right".into(), &operands[1], 1),
            ],
            |mut segment, inputs| {
                let output = segment.and(&inputs[0][0], &inputs[1][0])?;
                Ok(vec![SegmentOutput::new(|| "output".into(), &[output])])
            },
        )?;
        let output = layouter.assign_region(
            || "output",
            |mut region| region.assign_advice_from_bits(|| "output", advice, 0, &outputs[0]),
        )?;
        layouter.constrain_instance(output.cell(), instance, 0)
    }
}

fn check_binary_binding(ladder: &str) {
    let key = Key::from_circuit_with_binary(
        &And::default(),
        b"test circuit",
        None,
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
    let circuit = And([Value::known(true); 2]);
    let proof = key.prove_circuit(&circuit, &[&one]).unwrap();
    let proof = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&one], &proof));
    assert!(!key.verify(&[&zero], &proof));

    // The output cell is the AND of the operands, so no witness has it equal a
    // public input of zero, and the prover stops.
    assert!(key.prove_circuit(&circuit, &[&zero]).is_err());
}

const BYTE: usize = 8;

/// Two byte operands and a full-width field element in cells, and the mixed
/// byte of the operands, which is the public input. The binary circuit takes
/// the three cells and computes the mixed byte.
#[derive(Clone, Default)]
struct Words {
    x: Value<Fp>,
    y: Value<u8>,
    w: Value<Fp>,
}

impl Circuit<Fp> for Words {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let values = [self.x, self.y.map(|y| Fp::from(u64::from(y))), self.w];
        let cells = layouter.assign_region(
            || "bound words",
            |mut region| {
                values
                    .iter()
                    .enumerate()
                    .map(|(offset, value)| {
                        region.assign_advice(|| "word", advice, offset, || *value)
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        // Eight product gates with a derived operand, a committed operand, and
        // an affine part that has a constant.
        let outputs = layouter.assign_segment(
            || "mix",
            WordAdditions::default(),
            &[
                SegmentInput::from_cell(&|| "x".into(), &cells[0], BYTE),
                SegmentInput::from_cell(&|| "y".into(), &cells[1], BYTE),
                SegmentInput::from_cell(&|| "w".into(), &cells[2], Fp::NUM_BITS as usize),
            ],
            |mut segment, inputs| {
                let (x, y) = (&inputs[0], &inputs[1]);
                let z = (0..BYTE)
                    .map(|i| {
                        let parity = x[i].clone().xor(&y[(i + 3) % BYTE])?;
                        let left = segment.derive(&parity)?;
                        let linear = x[(i + 1) % BYTE].clone().not();
                        segment.assign(&linear, [&left, &y[i]])
                    })
                    .collect::<Result<Vec<BinaryWire>, _>>()?;
                Ok(vec![SegmentOutput::new(|| "z".into(), &z)])
            },
        )?;
        let output = layouter.assign_region(
            || "mixed",
            |mut region| region.assign_advice_from_bits(|| "z", advice, 0, &outputs[0]),
        )?;
        layouter.constrain_instance(output.cell(), instance, 0)
    }
}

/// `z_i = ((x_i ^ y_{i+3}) & y_i) ^ x_{i+1} ^ 1`, with indices modulo eight.
fn mix(x: u8, y: u8) -> u8 {
    let bit = |word: u8, index: usize| (word >> (index % BYTE)) & 1;
    (0..BYTE).fold(0, |z, i| {
        z | ((((bit(x, i) ^ bit(y, i + 3)) & bit(y, i)) ^ bit(x, i + 1) ^ 1) << i)
    })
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

/// Exercise one key with several batched gates and cells of several bits.
fn check_words(
    prove: impl Fn(&Words, &[Fp]) -> Option<Vec<u8>>,
    verify: impl Fn(&[Fp], &[u8]) -> bool,
) {
    let (x, y) = (0xb5, 0x6e);
    let z = mix(x, y);
    // A full-width cell is bound to all of its bits.
    let cells = Words {
        x: Value::known(Fp::from(u64::from(x))),
        y: Value::known(y),
        w: Value::known(-Fp::from(7)),
    };
    let public = [Fp::from(u64::from(z))];
    let bytes = prove(&cells, &public).expect("consistent words");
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

    // The prover has no accepting transcript when the mixed byte is not the
    // public input, or when an operand cell is wider than the bits that the
    // binary circuit takes of it.
    assert!(prove(&cells, &[Fp::from(u64::from(z ^ 1))]).is_none());
    let wide_operand = Words {
        x: Value::known(Fp::from(u64::from(x) + 0x100)),
        ..cells.clone()
    };
    assert!(prove(&wide_operand, &public).is_none());

    let small = Words {
        w: Value::known(Fp::from(5)),
        ..cells
    };
    assert!(prove(&small, &public).is_some_and(|bytes| verify(&public, &bytes)));
}

#[test]
fn batched_binary_gates_bind_words_and_reject_tampering() {
    for ladder in ["beep:6-8", "beep-mask-gkr:6-8"] {
        let key = Key::from_circuit_with_binary(
            &Words::default(),
            b"test words",
            None,
            word_profile(ladder, None),
        )
        .unwrap();
        check_words(
            |cells, public| {
                let proof = key.prove_circuit(cells, &[public]);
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
        &Words::default(),
        b"test separated words",
        None,
        word_profile("beep-mask-pallas-compact:6-8", Some(16)),
    )
    .unwrap();
    check_words(
        |cells, public| {
            let proof = key.prove_circuit(cells, &[public]);
            proof.ok().map(|proof| proof.to_bytes())
        },
        |public, bytes| {
            Fp64Proof::from_bytes(&key, bytes).is_some_and(|proof| key.verify(&[public], &proof))
        },
    );
}

/// A public bit cell that is the last of `inputs` input bits of the binary
/// circuit. The other input bits are witness bits, which are zero.
#[derive(Clone, Copy)]
struct Padded {
    inputs: usize,
    bit: Value<bool>,
}

impl Circuit<Fp> for Padded {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            inputs: self.inputs,
            bit: Value::unknown(),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let bit = layouter.assign_region(
            || "public bit",
            |mut region| {
                region.assign_advice(
                    || "bit",
                    advice,
                    0,
                    || self.bit.map(|bit| Fp::from(u64::from(bit))),
                )
            },
        )?;
        layouter.constrain_instance(bit.cell(), instance, 0)?;
        if self.inputs == 0 {
            return Ok(());
        }
        let padding = SegmentInput::from_witness(&|| "padding".into(), self.inputs - 1, &|_| {
            Value::known(false)
        });
        let bit = SegmentInput::from_cell(&|| "bit".into(), &bit, 1);
        let inputs = if self.inputs == 1 {
            vec![bit]
        } else {
            vec![padding, bit]
        };
        layouter
            .assign_segment(
                || "padding",
                WordAdditions::default(),
                &inputs,
                |_, _| Ok(vec![]),
            )
            .map(|_| ())
    }
}

#[test]
fn fp64_reserves_bridge_pads_when_the_witness_fills_the_grid() {
    let profile = word_profile("beep-mask-pallas-compact:6-8", Some(16));
    for separated in [false, true] {
        // The one-bit public cell occupies a whole column in the separated layout.
        let prefix = if separated { 1 << 16 } else { 1 };
        let circuit = Padded {
            inputs: (1 << 20) - prefix,
            bit: Value::known(true),
        };
        let key = if separated {
            Fp64Key::from_circuit_with_separated_binary(&circuit, b"grid", None, profile).unwrap()
        } else {
            let native = Key::from_circuit_with_binary(&circuit, b"grid", None, profile).unwrap();
            assert_eq!(native.relation.bits, 1 << 20);
            Fp64Key::from_hinoki(native).unwrap()
        };
        assert_eq!(key.opening_columns(), (if separated { 1 } else { 32 }, 32));
        let public = [Fp::ONE];
        let proof = key.prove_circuit(&circuit, &[&public]).unwrap();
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
    let compile = |bits: usize| {
        // The arithmetic prefix takes one column. Only the last input is public.
        let circuit = Padded {
            inputs: bits - (1 << 16),
            bit: Value::unknown(),
        };
        Fp64Key::from_circuit_with_separated_binary(&circuit, b"grid", None, profile)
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
    let circuit = Padded {
        inputs: 0,
        bit: Value::unknown(),
    };
    let compile =
        |profile| Fp64Key::from_circuit_with_separated_binary(&circuit, b"grid", None, profile);
    let mut native = Key::from_circuit(&circuit, b"grid", profile).unwrap();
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
    let compile = || {
        compile_relation(&Words::default(), None, true, Some(1 << 16))
            .map(|(relation, _, _)| relation)
    };
    // Only the masked binary sumcheck checks the separated cell bindings.
    for ladder in ["beep:6-8", "beep-mask:6-8", "beep-mask-binary:6-8"] {
        let profile = word_profile(ladder, Some(16));
        assert!(Key::from_relation(compile().unwrap(), b"test words", profile, None).is_err());
    }
    let profile = word_profile("beep-mask-gkr:6-8", Some(16));
    assert!(Key::from_relation(compile().unwrap(), b"test words", profile, None).is_ok());
}
