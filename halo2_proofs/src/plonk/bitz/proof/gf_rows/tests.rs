//! EXPERIMENT (GF rows): tests of the product rows, alone and in a proof.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::*;
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            gf128_mul,
            pcs::UNCHECKED_BIT_CLAIM,
            proof::{
                sumcheck::{dot_round, eval_round, fold, prove_round, Sumcheck},
                tests::CHANGED_BIT,
                Key, OpeningProfile, Proof,
            },
            BinaryCircuitBuilder, GfLinear, GfWord,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};

/// EXPERIMENT (row claims): the split for a circuit with product rows.
mod deferred;
/// EXPERIMENT (exponent rows): tests of the exponent rows.
mod exp;

thread_local! {
    /// The next proofs of this thread do not check the product rows.
    pub(super) static UNCHECKED_PROVER: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// The sumcheck prover without its last check. A test uses it to make a
/// proof for a wrong product. The verifier must reject this proof.
pub(super) fn prove_dot_unchecked(
    mut left: Vec<Gf>,
    mut right: Vec<Gf>,
    mut claim: Gf,
    transcript: &mut Blake3Transcript,
) -> Sumcheck<Gf> {
    let mut rounds = Vec::new();
    let mut point = Vec::new();
    while left.len() > 1 {
        let coefficients = dot_round(&left, &right);
        let (round, at) = prove_round(coefficients, transcript);
        claim = eval_round(claim, coefficients, at);
        left = fold(left, at);
        right = fold(right, at);
        rounds.push(round);
        point.push(at);
    }
    let _ = claim;
    (rounds, point, [left[0], right[0]])
}

#[test]
fn a_word_is_read_at_each_bit_offset() {
    let mut witness = Packed::new(512);
    for (i, word) in witness.words.iter_mut().enumerate() {
        *word = (i as u64 + 1).wrapping_mul(0xc32b_ad02_da66_7dcd);
    }
    for bit in [0, 1, 63, 64, 65, 127, 200, 384] {
        let expected = (0..WORD_BITS).fold(0u128, |value, i| {
            value | (u128::from(witness.bit(bit + i)) << i)
        });
        assert_eq!(read_word(&witness, bit), Gf::from_bits(expected), "{bit}");
    }
    assert_eq!(times_x(Gf::from_bits(1 << 127)), Gf::from_bits(0x87));
    assert_eq!(
        times_x(Gf::from_bits(0x1234)),
        Gf::from_bits(0x1234) * Gf::from_bits(2)
    );
}

/// The product proof alone, on a small grid. With a start that is not a
/// multiple of 128, each word crosses the end of a column of the grid.
#[test]
fn the_claim_holds_on_the_bits_of_words_that_cross_columns() {
    let mut builder = BinaryCircuitBuilder::new();
    let a = builder.gf_input().unwrap();
    let b = builder.gf_input().unwrap();
    let form = GfLinear::word(&a).plus_word(0x1b, &b).unwrap();
    let c = builder
        .gf_mul_add(&form, &(&b).into(), &GfLinear::constant(5))
        .unwrap();
    let d = builder.gf_mul(&(&c).into(), &(&c).into()).unwrap();
    builder
        .gf_mul_add(&(&d).into(), &GfLinear::constant(3), &(&a).into())
        .unwrap();
    let circuit = builder.build();
    let inputs: Vec<_> = [sample(41), sample(42)]
        .into_iter()
        .flat_map(|word| (0..WORD_BITS).map(move |i| (word >> i) & 1 != 0))
        .collect();
    let bits = circuit.evaluate(&inputs).unwrap();
    let shape = Shape::new(7, 3).unwrap();
    let zero_claim = || {
        let terms = (0..shape.columns())
            .map(|column| {
                let mut unit = vec![Gf::ZERO; shape.columns()];
                unit[column] = Gf::ONE;
                (vec![Gf::ZERO; shape.rows()], unit)
            })
            .collect();
        SumClaimGf::new(shape, terms, Gf::ZERO).unwrap()
    };
    for start in [0, 3, 64, 127] {
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, _) in bits.iter().enumerate().filter(|(_, &bit)| bit) {
            witness.words[(start + i) / 64] |= 1 << ((start + i) % 64);
        }
        let mut claim = zero_claim();
        let mut transcript = Blake3Transcript::new();
        let proof = GfRowsProof::prove(
            &circuit,
            start,
            &witness,
            &shape,
            &mut claim,
            &mut transcript,
        )
        .unwrap();
        let mut verified = zero_claim();
        proof
            .verify(
                &circuit,
                start,
                &shape,
                &mut verified,
                &mut Blake3Transcript::new(),
            )
            .unwrap();
        // The weighted sum of the bits of a witness, and the target.
        let value = |claim: &mut SumClaimGf, witness: &Packed| {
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
        };
        let (sum, target) = value(&mut claim, &witness);
        assert_eq!(sum, target, "start {start}");
        assert_eq!(value(&mut verified, &witness), (sum, target));
        assert_ne!(target, Gf::ZERO);
        // Each bit of each word has a weight: a changed bit breaks the claim.
        for bit in (0..bits.len())
            .step_by(37)
            .chain([127, 128, bits.len() - 1])
        {
            let mut changed = Packed {
                words: witness.words.clone(),
            };
            changed.words[(start + bit) / 64] ^= 1 << ((start + bit) % 64);
            let (sum, target) = value(&mut claim, &changed);
            assert_ne!(sum, target, "start {start} bit {bit}");
        }
        // A grid that is too small for the words fails with a typed error.
        let small = Shape::new(7, 2).unwrap();
        let error = GfRowsProof::prove(
            &circuit,
            start,
            &witness,
            &small,
            &mut SumClaimGf::new(
                small,
                vec![(
                    vec![Gf::ZERO; 128],
                    vec![Gf::ONE, Gf::ZERO, Gf::ZERO, Gf::ZERO],
                )],
                Gf::ZERO,
            )
            .unwrap(),
            &mut Blake3Transcript::new(),
        );
        assert_eq!(error.err(), Some(GfRowsError::Shape));
    }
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

fn profile(ladder: &str) -> OpeningProfile<'_> {
    OpeningProfile {
        ladder,
        row_log: None,
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    }
}

/// A deterministic word for each index.
fn sample(index: u64) -> u128 {
    let digest = blake3::hash(&index.to_le_bytes());
    u128::from_le_bytes(digest.as_bytes()[..16].try_into().unwrap())
}

fn inverse(value: u128) -> u128 {
    Gf::from_bits(value).inverse().bits()
}

/// A statement under construction: the builder, the input bits, the public
/// words and the slot of some words.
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

    fn input(&mut self, value: u128) -> GfWord {
        self.inputs
            .extend((0..WORD_BITS).map(|i| (value >> i) & 1 != 0));
        self.builder.gf_input().unwrap()
    }

    /// Bind a word to the next public cell with the expected value.
    fn publish(&mut self, word: &GfWord, value: u128) {
        let bits = self.builder.gf_bits(word).unwrap();
        self.builder.bind((0, self.public.len()), &bits).unwrap();
        self.public.push(value);
    }

    fn slot(&self, word: &GfWord) -> usize {
        let bits = self.builder.gf_bits(word).unwrap();
        self.builder.wire_index(&bits[0]).unwrap()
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
            b"GF rows test",
            None,
            self.builder.build(),
            profile(ladder),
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

/// The words of the chain statement that the tests change.
struct ChainWords {
    point: GfWord,
    coefficient: GfWord,
    accumulator: GfWord,
    term: GfWord,
    unused: GfWord,
}

/// A statement of the kind that a verifier circuit holds:
/// - a Horner evaluation `acc = acc * point + coefficient` of `horner` steps,
/// - the powers of a challenge and a combination `sum_i k_i * power_i * y_i`
///   of `terms` terms, with public constants `k_i`,
/// - one inverse, as a row on existing words.
///
/// The rows are `horner + 2 * terms + 2` products.
fn chain(horner: usize, terms: usize) -> (Statement, ChainWords) {
    let mut s = Statement::new();
    let point_value = sample(1);
    let point = s.input(point_value);
    let unused = s.input(sample(4));
    let mut acc_value = sample(2);
    let mut acc = s.input(acc_value);
    let mut kept = None;
    for step in 0..horner {
        let value = sample(100 + step as u64);
        let coefficient = s.input(value);
        acc = s
            .builder
            .gf_mul_add(&(&acc).into(), &(&point).into(), &(&coefficient).into())
            .unwrap();
        acc_value = gf128_mul(acc_value, point_value) ^ value;
        if step == horner / 2 {
            kept = Some((coefficient, acc.clone()));
        }
    }
    s.publish(&acc, acc_value);

    let challenge_value = sample(3);
    let challenge = s.input(challenge_value);
    let mut power_value = challenge_value;
    let mut power = challenge.clone();
    let mut sum = GfLinear::constant(0x55);
    let mut sum_value = 0x55;
    let mut term_word = None;
    for index in 0..terms {
        let value = sample(10_000 + index as u64);
        let constant = sample(20_000 + index as u64);
        let word = s.input(value);
        let term = s.builder.gf_mul(&(&power).into(), &(&word).into()).unwrap();
        sum = sum.plus_word(constant, &term).unwrap();
        sum_value ^= gf128_mul(constant, gf128_mul(power_value, value));
        power = s
            .builder
            .gf_mul(&(&power).into(), &(&challenge).into())
            .unwrap();
        power_value = gf128_mul(power_value, challenge_value);
        term_word.get_or_insert(term);
    }
    let sum = s.builder.gf_assign(&sum).unwrap();
    s.publish(&sum, sum_value);

    // The inverse of the point is an input. A row on existing words checks it.
    let inverse_word = s.input(inverse(point_value));
    s.builder
        .gf_enforce(
            &(&point).into(),
            &(&inverse_word).into(),
            &GfLinear::constant(1),
        )
        .unwrap();
    let (coefficient, accumulator) = kept.expect("a Horner step");
    let words = ChainWords {
        point,
        coefficient,
        accumulator,
        term: term_word.expect("a term"),
        unused,
    };
    (s, words)
}

#[test]
fn some_hundred_products_verify() {
    let (statement, _) = chain(150, 75);
    let proven = statement.key("beep:6-8").unwrap();
    assert_eq!(proven.key.relation.binary.gf_row_count(), 302);
    proven.round_trip();
}

#[test]
fn one_product_and_a_power_of_two_of_products_verify() {
    for products in [1, 2, 64] {
        let mut s = Statement::new();
        let (x, y) = (sample(7), sample(8));
        let a = s.input(x);
        let b = s.input(y);
        let mut value = x;
        let mut word = a;
        for _ in 0..products {
            word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
            value = gf128_mul(value, y);
        }
        s.publish(&word, value);
        let proven = s.key("beep:6-8").unwrap();
        assert_eq!(proven.key.relation.binary.gf_row_count(), products);
        proven.round_trip();
    }
}

#[test]
fn products_verify_with_the_profiles_that_keep_the_gates_clear() {
    for ladder in ["beep-mask:6-8", "beep-mask-binary:6-8"] {
        let (statement, _) = chain(20, 10);
        statement.key(ladder).unwrap().round_trip();
    }
}

#[test]
fn a_profile_that_masks_the_gates_refuses_product_rows() {
    for ladder in [
        "beep-mask-gkr:6-8",
        "beep-mask-folds:6-8",
        "beep-mask-pallas-compact:6-8",
    ] {
        let (statement, _) = chain(20, 10);
        let error = statement.key(ladder).err().expect("no masked product rows");
        assert_eq!(error, GfRowsError::MaskedProfile.to_string());
    }
    let (statement, _) = chain(20, 10);
    let mut proven = statement.key("beep:6-8").unwrap();
    let error = proven
        .key
        .select_opening_profile(profile("beep-mask-gkr:6-8"));
    assert_eq!(error, Err(GfRowsError::MaskedProfile.to_string()));

    // A row on constants alone has no committed bit to join.
    let mut builder = BinaryCircuitBuilder::new();
    builder.gf_enforce_zero(&GfLinear::default()).unwrap();
    let error = Key::from_circuit_with_binary(
        4,
        &Cells::default(),
        b"GF rows test",
        None,
        builder.build(),
        profile("beep:6-8"),
    );
    assert_eq!(error.err(), Some(GfRowsError::NoWords.to_string()));
}

#[test]
fn and_gates_and_products_verify_together() {
    let mut s = Statement::new();
    let (x, y) = (sample(11), sample(12));
    let a = s.input(x);
    let b = s.input(y);
    let product = s.builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
    let xy = gf128_mul(x, y);
    // Bit gates read the product: each bit AND the bit of `a`.
    let product_bits = s.builder.gf_bits(&product).unwrap();
    let a_bits = s.builder.gf_bits(&a).unwrap();
    let masked: Vec<_> = product_bits
        .iter()
        .zip(&a_bits)
        .map(|(left, right)| s.builder.and(left, right).unwrap())
        .collect();
    // A product row reads the outputs of the gates.
    let masked = s.builder.gf_word(&masked).unwrap();
    let form = GfLinear::word(&masked).plus_word(0x1b, &b).unwrap();
    let last = s
        .builder
        .gf_mul_add(&form, &(&product).into(), &GfLinear::constant(9))
        .unwrap();
    let masked_value = xy & x;
    let last_value = gf128_mul(masked_value ^ gf128_mul(0x1b, y), xy) ^ 9;
    s.publish(&last, last_value);
    // More gates after the last row.
    let last_bits = s.builder.gf_bits(&last).unwrap();
    let parity = last_bits[1..]
        .iter()
        .fold(last_bits[0].clone(), |sum, bit| sum.xor(bit).unwrap());
    let gate = s.builder.and(&parity, &last_bits[0]).unwrap();
    let padding: Vec<_> = (1..WORD_BITS)
        .map(|_| {
            s.builder
                .assign(crate::plonk::bitz::BinaryWire::constant(false), None)
                .unwrap()
        })
        .collect();
    let mut gate_word = vec![gate];
    gate_word.extend(padding);
    let gate_word = s.builder.gf_word(&gate_word).unwrap();
    let gate_value = u128::from(last_value.count_ones() % 2 == 1 && last_value & 1 == 1);
    s.publish(&gate_word, gate_value);

    let proven = s.key("beep:6-8").unwrap();
    assert_eq!(proven.key.relation.binary.gf_row_count(), 2);
    assert_eq!(proven.key.relation.binary.products.len(), WORD_BITS + 1);
    proven.round_trip();
    // The second public word is also checked.
    let proof = proven.prove().unwrap();
    let mut wrong = proven.instance.clone();
    wrong[1] += Fp::one();
    assert!(!proven.key.verify(&[&wrong], &proof));
}

#[test]
fn a_circuit_with_no_product_has_no_product_proof() {
    let build = |rows: bool| {
        let mut s = Statement::new();
        let a = s.input(sample(21));
        let b = s.input(sample(22));
        let a_bits = s.builder.gf_bits(&a).unwrap();
        let b_bits = s.builder.gf_bits(&b).unwrap();
        let gates: Vec<_> = a_bits
            .iter()
            .zip(&b_bits)
            .map(|(left, right)| s.builder.and(left, right).unwrap())
            .collect();
        let word = s.builder.gf_word(&gates).unwrap();
        if rows {
            s.builder.gf_enforce_zero(&GfLinear::default()).unwrap();
        }
        s.publish(&word, sample(21) & sample(22));
        s.key("beep:6-8").unwrap()
    };
    let plain = build(false);
    assert!(!plain.key.has_gf_rows());
    let proof = plain.prove().unwrap();
    assert!(proof.gf_rows.is_none());
    let plain_bytes = plain.round_trip();
    // The clear profile has no random value: the bytes do not change.
    assert_eq!(plain_bytes, proof.to_bytes());

    // One empty row changes the key and adds a product proof.
    let with_row = build(true);
    assert_ne!(plain.key.circuit_digest(), with_row.key.circuit_digest());
    assert!(with_row.prove().unwrap().gf_rows.is_some());
    let row_bytes = with_row.round_trip();
    // A proof with a product proof does not decode for the plain key.
    assert!(Proof::from_bytes(&plain.key, &row_bytes).is_none());
    assert!(Proof::from_bytes(&with_row.key, &plain_bytes).is_none());
}

/// The prover knows a wrong product `c` for the row `a * b = c`.
#[test]
fn a_wrong_product_fails_in_the_verifier() {
    let build = |error: u128| {
        let mut s = Statement::new();
        let (x, y) = (sample(31), sample(32));
        let a = s.input(x);
        let b = s.input(y);
        // Other correct rows are around the wrong row.
        let mut word = a.clone();
        let mut value = x;
        for _ in 0..5 {
            word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
            value = gf128_mul(value, y);
        }
        let c = s.input(gf128_mul(x, y) ^ error);
        s.builder
            .gf_enforce(&(&a).into(), &(&b).into(), &(&c).into())
            .unwrap();
        for _ in 0..5 {
            word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
            value = gf128_mul(value, y);
        }
        s.publish(&word, value);
        s.key("beep:6-8").unwrap()
    };
    let honest = build(0);
    honest.round_trip();
    for error in [1, 1 << 77, 1 << 127, sample(33)] {
        let wrong = build(error);
        // The honest prover code refuses the witness.
        assert_eq!(
            wrong.prove().err(),
            Some(GfRowsError::Unsatisfied.to_string())
        );
        // A prover without this check makes a proof. The verifier rejects it.
        UNCHECKED_PROVER.set(true);
        let proof = wrong.prove();
        UNCHECKED_PROVER.set(false);
        let proof = proof.expect("the prover does not check the rows");
        assert!(!wrong.verify(&proof), "error {error:#x}");
        let decoded = Proof::from_bytes(&wrong.key, &proof.to_bytes()).unwrap();
        assert!(!wrong.verify(&decoded));
    }
    // The unchecked prover gives a valid proof for a correct witness.
    UNCHECKED_PROVER.set(true);
    let proof = honest.prove();
    UNCHECKED_PROVER.set(false);
    assert!(honest.verify(&proof.unwrap()));
}

/// The prover commits to a witness with one changed bit of a word. The
/// sumcheck uses the correct witness, so only the linear claim on the
/// committed bits can catch the change.
#[test]
fn a_changed_bit_of_a_committed_word_fails_in_the_verifier() {
    let (statement, words) = chain(40, 20);
    let slots = [
        (statement.slot(&words.point), 5),
        (statement.slot(&words.coefficient), 77),
        (statement.slot(&words.accumulator), 0),
        (statement.slot(&words.accumulator), 127),
        (statement.slot(&words.term), 64),
    ];
    let unused = statement.slot(&words.unused) + 3;
    let proven = statement.key("beep:6-8").unwrap();
    let start = proven.key.relation.binary_start;
    // The Pallas lift does not read the blocks of the first three words
    // or of the unused word. Only the bit claim covers these bits.
    let lift = proven
        .key
        .sparse
        .as_ref()
        .expect("the sparse lift is active");
    for bit in slots[..4]
        .iter()
        .map(|(slot, bit)| slot + bit)
        .chain([unused])
    {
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
    for (slot, bit) in slots {
        // The honest opening code refuses the false claim.
        assert!(prove(slot + bit, false).is_err());
        // An opening without this check makes a proof. The verifier rejects it.
        let proof = prove(slot + bit, true).expect("the prover does not check the claim");
        assert!(!proven.verify(&proof), "slot {slot} bit {bit}");
    }
    // No row and no gate reads this word. Its bits are free.
    let proof = prove(unused, false).unwrap();
    assert!(proven.verify(&proof));
    // The hook alone does not break a correct proof.
    UNCHECKED_BIT_CLAIM.set(true);
    let proof = proven.prove();
    UNCHECKED_BIT_CLAIM.set(false);
    assert!(proven.verify(&proof.unwrap()));
}

/// A changed message of the product proof fails.
#[test]
fn a_changed_product_proof_fails() {
    let (statement, _) = chain(20, 10);
    let proven = statement.key("beep:6-8").unwrap();
    let change = |edit: fn(&mut GfRowsProof)| {
        let mut proof = proven.prove().unwrap();
        edit(proof.gf_rows.as_mut().unwrap());
        proven.verify(&proof)
    };
    assert!(change(|_| ()));
    assert!(!change(|proof| proof.linear += Gf::ONE));
    assert!(!change(|proof| proof.values[0] += Gf::ONE));
    assert!(!change(|proof| proof.values[1] += Gf::ONE));
    assert!(!change(|proof| proof.rounds[2].coefficients[1] += Gf::ONE));
    assert!(!change(|proof| proof.rounds.truncate(3)));
    // Scale the two last values: their product does not change.
    assert!(!change(|proof| {
        let scale = Gf::from_bits(2);
        proof.values[0] *= scale;
        proof.values[1] *= scale.inverse();
    }));
}
