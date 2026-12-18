use super::super::{HinokiKey, HinokiProof, OpeningProfile, Relation};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        hinoki::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire},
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
fn separated_binary_claim_binds_halo2_cells() {
    let mut builder = BinaryCircuitBuilder::new();
    let left = builder.input().unwrap();
    let right = builder.input().unwrap();
    let output = builder.and(&left, &right).unwrap();
    for (row, bit) in [left, right, output].into_iter().enumerate() {
        builder.bind((0, row), &[bit]).unwrap();
    }
    let key = HinokiKey::from_circuit_with_separated_binary(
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
    let proof = HinokiProof::from_bytes(&key, &proof.to_bytes()).unwrap();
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
fn separated_binary_gates_bind_words_and_reject_tampering() {
    let key = HinokiKey::from_circuit_with_separated_binary(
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
            HinokiProof::from_bytes(&key, bytes).is_some_and(|proof| key.verify(&[public], &proof))
        },
    );
}

/// A circuit with separated bindings draws their weights from a keyed stream. A capture of
/// the verifier records that stream, and the claim of the binary circuit.
#[cfg(feature = "unstable-hinoki-fingerprint")]
#[test]
fn capture_records_the_binding_weights_and_the_binary_claim() {
    let key = HinokiKey::from_circuit_with_separated_binary(
        4,
        &Words::default(),
        b"test separated words",
        None,
        word_circuit(),
        word_profile("beep-mask-pallas-compact:6-8", Some(16)),
    )
    .unwrap();
    let (x, y) = (0xb5, 0x6e);
    let cells = Words {
        x,
        y,
        z: mix(x, y),
        w: -Fp::from(7),
    };
    let public = [Fp::from(u64::from(cells.z))];
    let inputs = word_inputs(x, y, cells.w.to_repr());
    let proof = key
        .prove_circuit_with_binary(&cells, &[&public], &inputs)
        .unwrap();
    let capture = key.capture_verifier(&[&public], &proof);
    assert!(capture.accepted);
    capture.assert_recomputes();
    let weights = capture
        .binding_weights
        .as_ref()
        .expect("separated bindings");
    assert!(!weights.output.is_empty() && weights.output.len().is_multiple_of(16));
    assert!(capture.claims.binary.is_some());
    // The verifier does not hold the weights of the binary circuit as tables, so the evaluations
    // are what records them. Batching adds the binary claim to the arithmetic one, scaled by
    // the challenge that the ring switch samples after it absorbs their two targets.
    {
        use crate::plonk::hinoki::{binary_field::F128, fingerprint::TranscriptEvent};
        let claims = &capture.claims;
        let (arithmetic, binary, batched) = (
            claims.arithmetic.as_ref().unwrap(),
            claims.binary.as_ref().unwrap(),
            claims.batched.as_ref().unwrap(),
        );
        let ring_switch = &capture.transcripts[2];
        let (mut offset, mut absorbed, mut beta) = (0, Vec::new(), None);
        for event in &ring_switch.events {
            match *event {
                TranscriptEvent::Absorb { len } => {
                    absorbed.push(&ring_switch.stream[offset + 9..offset + 9 + len]);
                    offset += 9 + len;
                }
                TranscriptEvent::Sample { len } => {
                    if absorbed.ends_with(&[&arithmetic.target[..], &binary.target[..]]) {
                        beta = Some(&ring_switch.stream[offset + 9..offset + 9 + len]);
                    }
                    absorbed.clear();
                    offset += 9 + len;
                }
                TranscriptEvent::Work { accepted, .. } => {
                    absorbed.clear();
                    offset += if accepted { 17 } else { 0 };
                }
                TranscriptEvent::CircuitWork { .. } => unreachable!("not the circuit transcript"),
            }
        }
        let field = |bytes: &[u8]| F128::from_bytes(bytes.try_into().unwrap());
        let beta = field(beta.expect("the challenge that batches the two claims"));
        for (arithmetic, binary, batched) in [
            (&arithmetic.target, &binary.target, &batched.target),
            (
                &arithmetic.evaluation,
                &binary.evaluation,
                &batched.evaluation,
            ),
        ] {
            assert!(field(arithmetic) + beta * field(binary) == field(batched));
        }
        assert_ne!(binary.evaluation, [0; 16]);
        assert!(batched.terms == arithmetic.terms);
    }
    // The two reductions absorb the tag of compact proofs of work exactly if the key has them.
    let tag = b"compact opening work v1";
    for reduction in &capture.transcripts[1..3] {
        let tagged = reduction
            .stream
            .windows(tag.len())
            .any(|bytes| bytes == tag);
        assert_eq!(tagged, key.capture_key().compact_work);
    }

    // The exporter takes such a run, and its fixture carries the seed of the stream.
    let fixture = key.dump_hinoki_lean_fixture_honest(
        "PQZcash.Hinoki.Fixtures.Test",
        "words",
        &[&public],
        &proof.to_bytes(),
    );
    assert!(fixture.contains(&format!(
        "  bindingWeights := some {{ seed := \"{}\", length := {}, ",
        weights
            .seed
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
        weights.output.len()
    )));

    // With a binary circuit the ring switch reads more of the proof before BEEP does. A change
    // at the offset of either stage still stops the run in that stage.
    use crate::plonk::hinoki::fingerprint::Stage;
    for stage in [Stage::RingSwitch, Stage::Opening] {
        let offset = proof.stage_offset(&key, stage).unwrap();
        let stops_there = (0..8).any(|bit| {
            let mut bytes = proof.to_bytes();
            bytes[offset] ^= 1 << bit;
            HinokiProof::from_bytes(&key, &bytes).is_some_and(|tampered| {
                key.capture_verifier(&[&public], &tampered).rejected_in() == Some(stage)
            })
        });
        assert!(stops_there, "a change at the offset of {stage:?}");
    }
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
            HinokiKey::from_circuit_with_separated_binary(4, &cells, b"grid", None, binary, profile)
                .unwrap()
        } else {
            let mut cs = ConstraintSystem::default();
            let config = Cells::configure(&mut cs);
            let data = crate::plonk::keygen::assembly::assemble(4, cs, config, &cells).unwrap();
            let relation = Relation::compile_with_binary(&data, None, binary, false).unwrap();
            assert_eq!(relation.bits, 1 << 20);
            HinokiKey::from_relation(relation, b"grid", profile).unwrap()
        };
        assert_eq!(key.opening_columns(), (if separated { 1 } else { 32 }, 32));
        let mut inputs = vec![false; count];
        inputs[count - 1] = true;
        let public = [Fp::ONE];
        let proof = key
            .prove_circuit_with_binary(&cells, &[&public], &inputs)
            .unwrap();
        let proof = HinokiProof::from_bytes(&key, &proof.to_bytes()).unwrap();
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
        HinokiKey::from_circuit_with_separated_binary(
            4,
            &cells,
            b"grid",
            None,
            builder.build(),
            profile,
        )
    };
    // Sizing every column for the arithmetic opening rejected even the first of these.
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
        HinokiKey::from_circuit_with_separated_binary(
            4,
            &cells,
            b"grid",
            None,
            BinaryCircuit::default(),
            profile,
        )
    };
    // Use the final length for the grid before widening.
    let expected = compile(profile).unwrap();
    profile.final_log = expected.beep.final_log() - 1;
    assert_eq!(
        compile(profile).unwrap_err(),
        "invalid BEEP final message length"
    );
    profile.final_log += 1;
    assert_eq!(compile(profile).unwrap().opening_columns(), (8, 8));
}

#[test]
fn fp64_rejects_retired_opening_schedules() {
    for ladder in [
        "beep:6-8",
        "beep-mask:6-8",
        "beep-mask-binary:6-8",
        "beep-mask-gkr:6-8",
    ] {
        let profile = word_profile(ladder, Some(16));
        assert_eq!(
            HinokiKey::from_circuit_with_separated_binary(
                4,
                &Words::default(),
                b"test words",
                None,
                word_circuit(),
                profile,
            )
            .unwrap_err(),
            "fp64 requires the compact masked BEEP schedule",
        );
    }
}
