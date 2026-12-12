//! EXPERIMENT (Keccak GKR): tests of the Keccak proof, alone and in a proof.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::*;
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            circuit::binary_circuit::keccak::{chi_iota, linear},
            gf128_mul, keccak_f1600,
            pcs::{FIXED_SEED, LAZY_CLAIMS, UNCHECKED_BIT_CLAIM},
            proof::{
                tests::{CHANGED_BIT, KEEP_ROWS},
                Key, OpeningProfile, Proof,
            },
            BinaryCircuitBuilder, BinaryWire, GfLinear,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};

/// EXPERIMENT (Keccak claims): the split for a circuit with permutations.
mod deferred;
/// EXPERIMENT (masked last proof): tests of the masked Keccak GKR.
mod masked;
/// EXPERIMENT (review of the masked prover): proofs with fixed seeds.
mod review;

thread_local! {
    /// What the next proofs of this thread do with a broken permutation.
    pub(super) static CHECK: std::cell::Cell<Check> = const { std::cell::Cell::new(Check::Refuse) };
}

/// A deterministic lane for each index.
fn sample(index: u64) -> u64 {
    let digest = blake3::hash(&index.to_le_bytes());
    u64::from_le_bytes(digest.as_bytes()[..8].try_into().unwrap())
}

fn sample_field(index: u64) -> Gf {
    Gf::from_bits(u128::from(sample(index)) | (u128::from(sample(index ^ 0xffff)) << 64))
}

fn sample_state(index: u64) -> [u64; LANES] {
    std::array::from_fn(|lane| sample(1000 * index + lane as u64))
}

fn state_bits(state: &[u64; LANES]) -> impl Iterator<Item = bool> + '_ {
    (0..STATE_BITS).map(|bit| (state[bit / 64] >> (bit % 64)) & 1 != 0)
}

#[test]
fn the_pullback_is_the_transpose_of_the_linear_part() {
    for seed in 0..4 {
        let state = sample_state(seed);
        let weights: Vec<_> = (0..STATE_BITS as u64)
            .map(|i| sample_field(77 * seed + i))
            .collect();
        assert_eq!(
            state_dot(&weights, &linear(&state)),
            state_dot(&pullback(&weights), &state)
        );
    }
    // One unit weight: the pullback has the 11 cells that the cell reads.
    let mut unit = vec![Gf::ZERO; STATE_BITS];
    unit[64 * 7 + 13] = Gf::ONE;
    let count = pullback(&unit).iter().filter(|&&w| w != Gf::ZERO).count();
    assert_eq!(count, 11);
}

/// The multilinear extension of a state at a point of the state cube.
fn evaluate_state(state: &[u64; LANES], point: &[Gf]) -> Gf {
    state_dot(&state_eq(point), state)
}

/// The layer identity that a sumcheck proves, for one permutation:
/// a claim above `w` is the weighted sum of `a + c + b * c` plus a constant.
#[test]
fn the_layer_identity_holds_on_a_state() {
    let point: Vec<_> = (0..STATE_VARIABLES as u64).map(sample_field).collect();
    let state = sample_state(5);
    for round in [0, 7, ROUNDS - 1] {
        let above = chi_iota(&state, ROUND_CONSTANTS[round]);
        let above = if round + 1 == ROUNDS {
            above
        } else {
            linear(&above)
        };
        let weights = layer_weights(round, &point);
        let mut sum = evaluate_state(&above, &point) + constant_weight(&weights, round);
        for lane in 0..LANES {
            let (x, row) = (lane % 5, lane - lane % 5);
            for z in 0..64 {
                let bit = |lane: usize| (state[lane] >> z) & 1 != 0;
                let (a, b, c) = (bit(lane), bit((x + 1) % 5 + row), bit((x + 2) % 5 + row));
                if a ^ c ^ (b & c) {
                    sum += weights[64 * lane + z];
                }
            }
        }
        assert_eq!(sum, Gf::ZERO, "round {round}");
    }
}

fn zero_claim(shape: Shape) -> SumClaimGf {
    let terms = (0..shape.columns())
        .map(|column| {
            let mut unit = vec![Gf::ZERO; shape.columns()];
            unit[column] = Gf::ONE;
            (vec![Gf::ZERO; shape.rows()], unit)
        })
        .collect();
    SumClaimGf::new(shape, terms, Gf::ZERO).unwrap()
}

/// The weighted sum of the bits of a witness, and the target.
fn claim_value(claim: &mut SumClaimGf, shape: Shape, witness: &Packed) -> (Gf, Gf) {
    let (columns, target) = claim.unit_columns();
    let mut sum = Gf::ZERO;
    for (column, weights) in columns.iter().enumerate() {
        for (row, &weight) in weights.as_ref().unwrap().iter().enumerate() {
            if witness.bit(column * shape.rows() + row) {
                sum += weight;
            }
        }
    }
    (sum, *target)
}

/// A chain of permutations: each reads the output of the one before, with
/// fresh input bits on the first lanes and constants on one lane.
fn chain(count: usize) -> (BinaryCircuit, Vec<bool>) {
    let mut builder = BinaryCircuitBuilder::new();
    let mut inputs = Vec::new();
    let mut state: Vec<_> = (0..STATE_BITS)
        .map(|_| BinaryWire::constant(false))
        .collect();
    for index in 0..count {
        for (bit, wire) in state.iter_mut().enumerate().take(64 * 9) {
            let fresh = builder.input().unwrap();
            inputs.push((sample(31 * index as u64 + bit as u64 / 64) >> (bit % 64)) & 1 != 0);
            *wire = wire.clone().xor(&fresh).unwrap();
        }
        for (bit, wire) in state[64 * 24..].iter_mut().enumerate() {
            if (0x1f >> (bit % 8)) & 1 != 0 {
                *wire = wire.clone().xor(&BinaryWire::constant(true)).unwrap();
            }
        }
        state = builder.keccak_f1600(&state).unwrap();
    }
    (builder.build(), inputs)
}

/// The Keccak proof alone, on a small grid, for some counts of permutations.
#[test]
fn n_permutations_verify_alone() {
    for (count, start) in [(1, 0), (2, 5), (3, 64), (5, 1), (8, 127), (9, 3), (17, 0)] {
        let (circuit, inputs) = chain(count);
        assert_eq!(circuit.keccak_count(), count);
        let bits = circuit.evaluate(&inputs).unwrap();
        let shape = Shape::new(10, arity(bits.len() + start + 1).saturating_sub(10)).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, _) in bits.iter().enumerate().filter(|(_, &bit)| bit) {
            witness.words[(start + i) / 64] |= 1 << ((start + i) % 64);
        }
        let mut claim = zero_claim(shape);
        let proof = KeccakProof::prove(
            &circuit,
            start,
            &witness,
            &shape,
            &mut claim,
            &mut Blake3Transcript::new(),
        )
        .unwrap();
        assert_eq!(proof.bytes.len(), proof_bytes(count));
        let mut verified = zero_claim(shape);
        proof
            .verify(
                &circuit,
                start,
                &shape,
                &mut verified,
                &mut Blake3Transcript::new(),
            )
            .unwrap_or_else(|| panic!("count {count}"));
        let (sum, target) = claim_value(&mut claim, shape, &witness);
        assert_eq!(sum, target, "count {count}");
        assert_eq!(claim_value(&mut verified, shape, &witness), (sum, target));
        // Each input bit and each output bit has a weight: a changed bit
        // breaks the claim.
        for bit in (0..bits.len()).step_by(211).chain([0, bits.len() - 1]) {
            let mut changed = Packed {
                words: witness.words.clone(),
            };
            changed.words[(start + bit) / 64] ^= 1 << ((start + bit) % 64);
            let (sum, target) = claim_value(&mut claim, shape, &changed);
            assert_ne!(sum, target, "count {count} bit {bit}");
        }
        // A changed message fails: a field element, a work nonce, the length.
        for at in [0, 5, 18, 40, proof.bytes.len() / 2, proof.bytes.len() - 3] {
            let mut changed = KeccakProof {
                bytes: proof.bytes.clone(),
                constant: Gf::ZERO,
            };
            changed.bytes[at] ^= 4;
            assert!(
                changed
                    .verify(
                        &circuit,
                        start,
                        &shape,
                        &mut zero_claim(shape),
                        &mut Blake3Transcript::new(),
                    )
                    .is_none(),
                "count {count} byte {at}"
            );
        }
        let mut short = KeccakProof {
            bytes: proof.bytes.clone(),
            constant: Gf::ZERO,
        };
        short.bytes.pop();
        assert!(short
            .verify(
                &circuit,
                start,
                &shape,
                &mut zero_claim(shape),
                &mut Blake3Transcript::new(),
            )
            .is_none());
    }
}

/// A grid that is too small for the slots fails with a typed error.
#[test]
fn a_small_grid_fails_with_a_typed_error() {
    let (circuit, inputs) = chain(2);
    let bits = circuit.evaluate(&inputs).unwrap();
    let mut witness = Packed::new(8192);
    for (i, _) in bits.iter().enumerate().filter(|(_, &bit)| bit) {
        witness.words[i / 64] |= 1 << (i % 64);
    }
    let small = Shape::new(10, 1).unwrap();
    let error = KeccakProof::prove(
        &circuit,
        0,
        &witness,
        &small,
        &mut zero_claim(small),
        &mut Blake3Transcript::new(),
    );
    assert_eq!(error.err(), Some(KeccakGkrError::Shape));
}

/// The Pallas side: one advice column. Each cell is copied to the instance.
#[derive(Clone, Default)]
struct Cells(Vec<Fp>);

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self(vec![Fp::zero(); self.0.len()])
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
                (0..self.0.len())
                    .map(|row| {
                        region
                            .assign_advice(|| "word", advice, row, || Value::known(self.0[row]))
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

/// A statement under construction: the builder, the input bits and the
/// public words.
struct Statement {
    builder: BinaryCircuitBuilder,
    inputs: Vec<bool>,
    public: Vec<u128>,
}

impl Statement {
    fn new() -> Self {
        Self {
            builder: BinaryCircuitBuilder::new(),
            inputs: Vec::new(),
            public: Vec::new(),
        }
    }

    fn input_bits(&mut self, values: impl Iterator<Item = bool>) -> Vec<BinaryWire> {
        values
            .map(|value| {
                self.inputs.push(value);
                self.builder.input().unwrap()
            })
            .collect()
    }

    fn input_state(&mut self, state: &[u64; LANES]) -> Vec<BinaryWire> {
        self.input_bits(state_bits(state))
    }

    /// Bind 128 contiguous slots to the next public cell.
    fn publish(&mut self, bits: &[BinaryWire], value: u128) {
        self.builder.bind((0, self.public.len()), bits).unwrap();
        self.public.push(value);
    }

    fn key(self, ladder: &str) -> Result<Proven, String> {
        let instance: Vec<_> = self
            .public
            .iter()
            .map(|&word| Fp::from_u128(word))
            .collect();
        let cells = Cells(instance.clone());
        let key = Key::from_circuit_with_binary(
            4,
            &cells.without_witnesses(),
            b"Keccak GKR test",
            None,
            self.builder.build(),
            OpeningProfile {
                ladder,
                row_log: None,
                recursive_k: 3,
                query_grinding: 0,
                final_log: 0,
            },
        )?;
        Ok(Proven {
            key,
            cells,
            instance,
            inputs: self.inputs,
        })
    }
}

struct Proven {
    key: Key,
    cells: Cells,
    instance: Vec<Fp>,
    inputs: Vec<bool>,
}

impl Proven {
    fn prove(&self) -> Result<Proof, String> {
        self.key
            .prove_circuit_with_binary(&self.cells, &[&self.instance], &self.inputs)
    }

    fn prove_with(&self, check: Check, unchecked_opening: bool) -> Result<Proof, String> {
        CHECK.set(check);
        UNCHECKED_BIT_CLAIM.set(unchecked_opening);
        let proof = self.prove();
        UNCHECKED_BIT_CLAIM.set(false);
        CHECK.set(Check::Refuse);
        proof
    }

    fn verify(&self, proof: &Proof) -> bool {
        self.key.verify(&[&self.instance], proof)
    }

    /// Prove, decode the proof bytes, verify, and reject a wrong public word.
    fn round_trip(&self) -> Vec<u8> {
        let bytes = self.prove().unwrap().to_bytes();
        let proof = Proof::from_bytes(&self.key, &bytes).unwrap();
        assert_eq!(proof.to_bytes(), bytes);
        assert!(self.verify(&proof));
        let mut wrong = self.instance.clone();
        wrong[0] += Fp::one();
        assert!(!self.key.verify(&[&wrong], &proof));
        bytes
    }
}

/// The low 128 bits of a state as one word.
fn low_word(state: &[u64; LANES]) -> u128 {
    u128::from(state[0]) | (u128::from(state[1]) << 64)
}

/// `count` permutations of separate inputs. The low bits of each output are
/// public.
fn separate(count: usize) -> Statement {
    let mut s = Statement::new();
    for index in 0..count {
        let mut state = sample_state(index as u64);
        let wires = s.input_state(&state);
        let output = s.builder.keccak_f1600(&wires).unwrap();
        keccak_f1600(&mut state);
        if index % 3 == 0 {
            s.publish(&output[..128], low_word(&state));
        }
    }
    s
}

#[test]
fn n_permutations_verify_in_a_proof() {
    for count in [1, 6, 16] {
        let proven = separate(count).key("beep:6-8").unwrap();
        assert!(proven.key.has_keccak());
        let bytes = proven.round_trip();
        // The clear profile has no random value.
        assert_eq!(bytes, proven.prove().unwrap().to_bytes());
    }
}

/// The digest of a message of two blocks is public. The message bytes are
/// private. The digest is the known answer of SHA3-256.
#[test]
fn a_sha3_digest_is_public() {
    let mut s = Statement::new();
    let message = s.input_bits((0..8 * 200).map(|bit| (0xa3u8 >> (bit % 8)) & 1 != 0));
    let digest = s.builder.sha3_256(&message).unwrap();
    assert_eq!(s.builder.keccak_count(), 2);
    let expected: [u8; 32] = [
        0x79, 0xf3, 0x8a, 0xde, 0xc5, 0xc2, 0x03, 0x07, 0xa9, 0x8e, 0xf7, 0x6e, 0x83, 0x24, 0xaf,
        0xbf, 0xd4, 0x6c, 0xfd, 0x81, 0xb2, 0x2e, 0x39, 0x73, 0xc6, 0x5f, 0xa1, 0xbd, 0x9d, 0xe3,
        0x17, 0x87,
    ];
    for (half, bits) in digest.chunks(128).enumerate() {
        let value = u128::from_le_bytes(expected[16 * half..][..16].try_into().unwrap());
        s.publish(bits, value);
    }
    let proven = s.key("beep:6-8").unwrap();
    proven.round_trip();
    // The second half of the digest is bound too.
    let proof = proven.prove().unwrap();
    let mut wrong = proven.instance.clone();
    wrong[1] += Fp::one();
    assert!(!proven.key.verify(&[&wrong], &proof));
}

/// The prover knows a wrong output for an enforced permutation.
#[test]
fn a_wrong_output_bit_fails_in_the_verifier() {
    let build = |wrong: Option<usize>| {
        let mut s = Statement::new();
        // Other correct permutations are around the wrong one.
        let mut state = sample_state(7);
        let wires = s.input_state(&state);
        let mut chained = s.builder.keccak_f1600(&wires).unwrap();
        keccak_f1600(&mut state);
        let mut claimed = state;
        keccak_f1600(&mut claimed);
        if let Some(bit) = wrong {
            claimed[bit / 64] ^= 1 << (bit % 64);
        }
        let output = s.input_state(&claimed);
        s.builder.keccak_f1600_enforce(&chained, &output).unwrap();
        for _ in 0..3 {
            chained = s.builder.keccak_f1600(&chained).unwrap();
            keccak_f1600(&mut state);
        }
        s.publish(&chained[..128], low_word(&state));
        s.key("beep:6-8").unwrap()
    };
    let honest = build(None);
    honest.round_trip();
    for bit in [0, 63, 64, 777, STATE_BITS - 1] {
        let wrong = build(Some(bit));
        // The honest prover code refuses the witness.
        assert_eq!(
            wrong.prove().err(),
            Some(KeccakGkrError::Unsatisfied.to_string())
        );
        // A prover that sends the claim of the committed output makes a
        // proof. The verifier rejects it at the end of the first layer.
        let proof = wrong
            .prove_with(Check::ClaimCommitted, false)
            .expect("the prover does not check the permutations");
        assert!(!wrong.verify(&proof), "bit {bit}");
        let decoded = Proof::from_bytes(&wrong.key, &proof.to_bytes()).unwrap();
        assert!(!wrong.verify(&decoded));
        // A prover that sends the claim of the correct output passes each
        // layer. Its claim on the committed output bits is false: the
        // honest opening code refuses it.
        assert!(wrong.prove_with(Check::ClaimComputed, false).is_err());
        // An opening without this check makes a proof. The verifier
        // rejects it.
        let proof = wrong
            .prove_with(Check::ClaimComputed, true)
            .expect("the prover checks nothing");
        assert!(!wrong.verify(&proof), "bit {bit}");
    }
    // The hooks alone do not break a correct proof.
    for check in [Check::ClaimCommitted, Check::ClaimComputed] {
        let proof = honest.prove_with(check, true).unwrap();
        assert!(honest.verify(&proof));
    }
}

/// The prover commits to a witness with one changed bit of an input or of
/// an output. The GKR uses the correct witness, so only the linear claims
/// on the committed bits can catch the change.
#[test]
fn a_changed_committed_bit_fails_in_the_verifier() {
    let mut s = Statement::new();
    let state = sample_state(11);
    let wires = s.input_state(&state);
    let unused = s.input_bits([true, false, true].into_iter());
    let first = s.builder.keccak_f1600(&wires).unwrap();
    let second = s.builder.keccak_f1600(&first).unwrap();
    let third = s.builder.keccak_f1600(&second).unwrap();
    let slot = |s: &Statement, wire: &BinaryWire| s.builder.wire_index(wire).unwrap();
    let bits = [
        slot(&s, &wires[3]),
        slot(&s, &wires[STATE_BITS - 1]),
        slot(&s, &first[0]),
        slot(&s, &first[900]),
        slot(&s, &second[100]),
        slot(&s, &second[640]),
    ];
    let free = slot(&s, &unused[1]);
    let mut expected = state;
    (0..3).for_each(|_| keccak_f1600(&mut expected));
    s.publish(&third[..128], low_word(&expected));
    let proven = s.key("beep:6-8").unwrap();
    let start = proven.key.relation.binary_start;
    // The Pallas lift reads the block of the public word only. The other
    // bits are covered by the claims of the permutations alone.
    let lift = proven
        .key
        .sparse
        .as_ref()
        .expect("the sparse lift is active");
    for bit in bits.into_iter().chain([free]) {
        assert!(lift.compact_bit(start + bit).is_none(), "bit {bit}");
    }
    let prove = |bit: usize, unchecked: bool| {
        CHANGED_BIT.set(Some(start + bit));
        UNCHECKED_BIT_CLAIM.set(unchecked);
        let proof = proven.prove();
        UNCHECKED_BIT_CLAIM.set(false);
        CHANGED_BIT.set(None);
        proof
    };
    for bit in bits {
        // The honest opening code refuses the false claim.
        assert!(prove(bit, false).is_err());
        // An opening without this check makes a proof. The verifier rejects it.
        let proof = prove(bit, true).expect("the prover does not check the claim");
        assert!(!proven.verify(&proof), "bit {bit}");
    }
    // No permutation and no gate reads this bit. It is free.
    let proof = prove(free, false).unwrap();
    assert!(proven.verify(&proof));
}

/// Permutations, AND gates and product rows read one another.
/// Two permutations, AND gates and two product rows that read each other.
fn mixed() -> Statement {
    mixed_with(true)
}

/// The statement of `mixed`. Without `derived` the circuit has no derived
/// form: the gate projection of a claim with lazy rows then takes its
/// short path (`gate_sums_shared`).
fn mixed_with(derived: bool) -> Statement {
    let has_derived = derived;
    let mut s = Statement::new();
    let state = sample_state(21);
    let wires = s.input_state(&state);
    let mut expected = state;

    // A permutation of plain inputs.
    let first = s.builder.keccak_f1600(&wires).unwrap();
    keccak_f1600(&mut expected);
    let after_first = expected;

    // AND gates read the output. Their outputs are 128 contiguous slots.
    let gates: Vec<_> = (0..128)
        .map(|i| s.builder.and(&first[i], &first[128 + i]).unwrap())
        .collect();
    let gate_word = u128::from(after_first[0] & after_first[2])
        | (u128::from(after_first[1] & after_first[3]) << 64);

    // A product row reads the gate outputs and 128 output bits.
    let a = s.builder.gf_word(&gates).unwrap();
    let b = s.builder.gf_word(&first[256..384]).unwrap();
    let product = s
        .builder
        .gf_mul_add(&(&a).into(), &(&b).into(), &GfLinear::constant(9))
        .unwrap();
    let b_value = u128::from(after_first[4]) | (u128::from(after_first[5]) << 64);
    let product_value = gf128_mul(gate_word, b_value) ^ 9;

    // The next permutation reads the first output, with the product on the
    // two first lanes, a derived wire on one bit and constants on a lane.
    let product_bits = s.builder.gf_bits(&product).unwrap();
    let mut next = first.clone();
    for (bit, wire) in product_bits.iter().enumerate() {
        next[bit] = next[bit].clone().xor(wire).unwrap();
    }
    if has_derived {
        let derived = s
            .builder
            .derive(gates[0].clone().xor(&gates[1]).unwrap())
            .unwrap();
        next[700] = next[700].clone().xor(&derived).unwrap();
    }
    for wire in &mut next[64 * 20..64 * 21] {
        *wire = BinaryWire::constant(true);
    }
    let second = s.builder.keccak_f1600(&next).unwrap();
    expected[0] ^= product_value as u64;
    expected[1] ^= (product_value >> 64) as u64;
    if has_derived {
        expected[10] ^= u64::from((gate_word & 1 != 0) ^ (gate_word & 2 != 0)) << (700 - 640);
    }
    expected[20] = u64::MAX;
    keccak_f1600(&mut expected);

    // Gates and a row follow the last permutation.
    let last: Vec<_> = (0..128)
        .map(|i| s.builder.and(&second[i], &second[1000 + i]).unwrap())
        .collect();
    let bit = |state: &[u64; LANES], i: usize| (state[i / 64] >> (i % 64)) & 1 != 0;
    let last_value = (0..128).fold(0u128, |value, i| {
        value | (u128::from(bit(&expected, i) & bit(&expected, 1000 + i)) << i)
    });
    let last_word = s.builder.gf_word(&last).unwrap();
    let square = s
        .builder
        .gf_mul(&(&last_word).into(), &(&last_word).into())
        .unwrap();
    let square_bits = s.builder.gf_bits(&square).unwrap();
    s.publish(&square_bits, gf128_mul(last_value, last_value));
    s.publish(&second[1472..1600], {
        u128::from(expected[23]) | (u128::from(expected[24]) << 64)
    });

    assert_eq!(s.builder.keccak_count(), 2);
    assert_eq!(s.builder.gf_row_count(), 2);
    s
}

#[test]
fn keccak_and_gates_and_gf_rows_verify_together() {
    let proven = mixed().key("beep:6-8").unwrap();
    assert!(proven.key.has_gf_rows() && proven.key.has_keccak());
    let proof = proven.prove().unwrap();
    assert!(proof.binary.is_some() && proof.gf_rows.is_some() && proof.keccak.is_some());
    let bytes = proven.round_trip();
    // The second public word is bound too.
    let mut wrong = proven.instance.clone();
    wrong[1] += Fp::one();
    assert!(!proven.key.verify(&[&wrong], &proof));
    // EXPERIMENT (prover memory): the claim with lazy rows (the default)
    // gives the proof bytes of the claim with rows.
    let with_rows = |proven: &Proven| {
        KEEP_ROWS.set(true);
        let before = LAZY_CLAIMS.get();
        let proof = proven.prove().map(|proof| proof.to_bytes());
        KEEP_ROWS.set(false);
        assert_eq!(LAZY_CLAIMS.get(), before, "the prover kept the rows");
        proof.unwrap()
    };
    assert_eq!(with_rows(&proven), bytes);
    // The same for the circuit with no derived form.
    let proven = mixed_with(false).key("beep:6-8").unwrap();
    assert!(proven.key.relation.binary.derived.is_empty());
    let before = LAZY_CLAIMS.get();
    let bytes = proven.round_trip();
    assert_eq!(LAZY_CLAIMS.get(), before + 1, "the prover had lazy rows");
    assert_eq!(with_rows(&proven), bytes);
}

/// EXPERIMENT (prover memory): a masked proof with lazy rows is the masked
/// proof with rows. The test fixes the random seeds of the prover, so the
/// two proofs draw the same pads, masks and salts. Then each byte is equal.
/// So for each choice of the random values the prover sends the same
/// proof, and the distribution of the proof does not change.
#[test]
fn a_masked_proof_with_lazy_rows_has_the_bytes_of_the_proof_with_rows() {
    let ladders = ["beep-mask:6-8", "beep-mask-binary:6-8"]
        .into_iter()
        .chain(crate::plonk::bitz::proof::gf_rows::tests::masked::LADDERS);
    // Each profile with a derived form in the circuit and without one.
    let cases = ladders.flat_map(|ladder| [(ladder, true), (ladder, false)]);
    for (index, (ladder, derived)) in cases.enumerate() {
        let proven = mixed_with(derived).key(ladder).unwrap();
        assert_eq!(proven.key.relation.binary.derived.is_empty(), !derived);
        let prove = |seed: u8, lazy: bool| {
            FIXED_SEED.set(Some(([seed; 32], 0)));
            KEEP_ROWS.set(!lazy);
            let proof = proven.prove();
            KEEP_ROWS.set(false);
            let drawn = FIXED_SEED.take().map(|(_, drawn)| drawn);
            (proof.unwrap().to_bytes(), drawn)
        };
        let seed = 40 + index as u8;
        let before = LAZY_CLAIMS.get();
        let (rows, drawn_rows) = prove(seed, false);
        // The first prover kept the rows.
        assert_eq!(LAZY_CLAIMS.get(), before, "{ladder}");
        let (lazy, drawn_lazy) = prove(seed, true);
        // The second prover took the path with lazy rows.
        assert_eq!(LAZY_CLAIMS.get(), before + 1, "{ladder}");
        assert_eq!(rows, lazy, "{ladder}");
        // The two provers draw the same number of seeds.
        assert_eq!(drawn_rows, drawn_lazy, "{ladder}");
        assert!(drawn_rows.is_some_and(|drawn| drawn > 0), "{ladder}");
        let proof = Proof::from_bytes(&proven.key, &lazy).unwrap();
        assert!(proven.verify(&proof), "{ladder}");
        // The fixed seed has an effect: another seed gives another proof.
        assert_ne!(prove(seed + 100, true).0, lazy, "{ladder}");
        // Without a fixed seed, two proofs differ.
        let free = proven.prove().unwrap().to_bytes();
        assert_ne!(free, lazy, "{ladder}");
    }
}

/// A circuit with no permutation has no Keccak proof. Its key and its proof
/// bytes do not depend on this experiment.
#[test]
fn a_circuit_with_no_permutation_has_no_keccak_proof() {
    let build = |permutation: bool| {
        let mut s = Statement::new();
        let state = sample_state(3);
        let wires = s.input_state(&state);
        let gates: Vec<_> = (0..128)
            .map(|i| s.builder.and(&wires[i], &wires[200 + i]).unwrap())
            .collect();
        let bit = |i: usize| (state[i / 64] >> (i % 64)) & 1 != 0;
        let value = (0..128).fold(0u128, |value, i| {
            value | (u128::from(bit(i) & bit(200 + i)) << i)
        });
        s.publish(&gates, value);
        if permutation {
            s.builder.keccak_f1600(&wires).unwrap();
        }
        s.key("beep:6-8").unwrap()
    };
    let plain = build(false);
    assert!(!plain.key.has_keccak());
    let proof = plain.prove().unwrap();
    assert!(proof.keccak.is_none());
    let plain_bytes = plain.round_trip();
    assert_eq!(plain_bytes, proof.to_bytes());

    let with = build(true);
    assert_ne!(plain.key.circuit_digest(), with.key.circuit_digest());
    let bytes = with.round_trip();
    let proof = with.prove().unwrap();
    assert_eq!(proof.keccak.unwrap().bytes.len(), proof_bytes(1));
    assert_eq!(proof_bytes(1), 12_788);
    assert_eq!(proof_bytes(4096), 22_580);
    // A proof with a Keccak proof does not decode for the plain key.
    assert!(Proof::from_bytes(&plain.key, &bytes).is_none());
    assert!(Proof::from_bytes(&with.key, &plain_bytes).is_none());
}

/// The profiles that keep the gate proof in the clear accept permutations.
/// EXPERIMENT (masked last proof): the profiles that mask the gate proof
/// have a masked Keccak GKR. More tests are in `tests/masked.rs`.
#[test]
fn masked_profiles_prove_permutations() {
    for ladder in ["beep-mask:6-8", "beep-mask-binary:6-8"] {
        let proven = separate(3).key(ladder).unwrap();
        let proof = proven.prove().unwrap();
        assert!(proven.verify(&proof), "{ladder}");
    }
    for ladder in crate::plonk::bitz::proof::gf_rows::tests::masked::LADDERS {
        let proven = separate(3).key(ladder).unwrap();
        assert!(!proven.key.has_keccak(), "{ladder}");
        let proof = proven.prove().unwrap();
        assert!(proof.keccak.is_none());
        assert!(proven.verify(&proof), "{ladder}");
    }
}

/// A changed byte of the Keccak proof fails in a full proof.
#[test]
fn a_changed_keccak_proof_fails() {
    let proven = separate(4).key("beep:6-8").unwrap();
    let length = proof_bytes(4);
    for at in [0, 1, 2, 17, 100, length / 2, length - 20, length - 1] {
        let mut proof = proven.prove().unwrap();
        proof.keccak.as_mut().unwrap().bytes[at] ^= 1;
        assert!(!proven.verify(&proof), "byte {at}");
    }
    assert!(proven.verify(&proven.prove().unwrap()));
}

/// EXPERIMENT (hash roles): a profile selects SHA3 for the leaves, for the
/// nodes and for the transcript. A proof verifies only with its own hashes.
#[test]
fn each_hash_role_gives_a_proof_that_only_its_profile_verifies() {
    let ladders = [
        "beep:6-8",
        "beep:6-8+sha3t",
        "beep:6-8+sha3n",
        "beep:6-8+sha3l",
        "beep:6-8+sha3n+sha3t",
        "beep:6-8+sha3",
        "beep:6-8+rtx",
    ];
    // A ladder with no suffix takes the switches of `HALO2_BITZ_PREP`. With
    // the variable set, the plain ladder is one of the other profiles.
    let forced = std::env::var_os("HALO2_BITZ_PREP").is_some();
    let ladders = &ladders[usize::from(forced)..];
    let proofs: Vec<_> = ladders
        .iter()
        .map(|ladder| {
            let proven = separate(3).key(ladder).unwrap();
            let bytes = proven.round_trip();
            // The clear profile has no random value, with each hash.
            assert_eq!(bytes, proven.prove().unwrap().to_bytes(), "{ladder}");
            (proven, bytes)
        })
        .collect();
    for (i, (proven, _)) in proofs.iter().enumerate() {
        for (j, (_, bytes)) in proofs.iter().enumerate() {
            let accepted =
                Proof::from_bytes(&proven.key, bytes).is_some_and(|proof| proven.verify(&proof));
            assert_eq!(accepted, i == j, "{} with {}", ladders[i], ladders[j]);
        }
    }
    // The switches work with the masked gate-free profiles and with the
    // switches of the fixed proof shape.
    for ladder in [
        "beep-mask:6-8+sha3",
        "beep-mask-binary:6-8+sha3",
        "beep:6-8+sha3+noweights+gkrcoef+cap5+hints",
    ] {
        let proven = separate(3).key(ladder).unwrap();
        assert!(proven.verify(&proven.prove().unwrap()), "{ladder}");
    }
}

/// EXPERIMENT (engineering pass): the proof bytes do not depend on the
/// number of threads. The test fixes the random seeds of the prover (the
/// masked profile draws pads, masks and salts), proves the same statement
/// in pools of 1, 2, 4 and 7 threads and compares each byte. The profiles
/// cover the BLAKE3 transcript and the SHA3 sponge transcript, so each nonce
/// search runs on the threads too.
#[test]
fn the_proof_bytes_do_not_depend_on_the_number_of_threads() {
    for ladder in [
        "beep:6-8",
        "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3+lift7",
        "beep-mask:6-8",
        "beep-mask-pallas-compact:6-8",
    ] {
        let proven = mixed().key(ladder).unwrap();
        let prove = |threads: usize| {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                FIXED_SEED.set(Some(([9; 32], 0)));
                let proof = proven.prove().unwrap();
                FIXED_SEED.take();
                assert!(proven.key.verify(&[&proven.instance], &proof), "{ladder}");
                proof.to_bytes()
            })
        };
        let one = prove(1);
        for threads in [2, 4, 7] {
            assert!(prove(threads) == one, "{ladder}: {threads} threads");
        }
    }
}
