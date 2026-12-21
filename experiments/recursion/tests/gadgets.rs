//! Each gadget against the native code on pseudo-random inputs, and a
//! negative test for each gadget.

mod bitz_gadgets;

use halo2_proofs::plonk::bitz::{
    gf128_mul,
    recursion_api::{
        circuit_check_work, circuit_grind, equality_table, merkle_leaf, merkle_salted_leaf,
        merkle_verify, merkle_verify_paths, novel_basis_at, quadratic_round, replay_quadratic,
        NativeExchange, NativeTranscript,
    },
    BinaryCircuit, BinaryWire, GfLinear, GfWord,
};
use recursion::{
    blake3::{self as gadget, Hasher},
    constant_bytes, field, merkle,
    native::{self, sample, sample_bytes},
    sumcheck,
    transcript::{ChainedTranscript, Transcript},
    Circuit, GadgetError,
};

/// The evaluated circuit: all bits, and whether each GF row holds.
struct Run {
    circuit: BinaryCircuit,
    bits: Vec<bool>,
    satisfied: bool,
}

fn run(circuit: Circuit) -> Run {
    let (circuit, inputs) = circuit.finish().unwrap();
    let bits = circuit.evaluate(&inputs).unwrap();
    let satisfied = circuit.gf_rows_satisfied(&bits);
    Run {
        circuit,
        bits,
        satisfied,
    }
}

fn slots(circuit: &Circuit, wires: &[BinaryWire]) -> Vec<usize> {
    native::slots(&circuit.builder, wires)
}

fn word_slots(circuit: &Circuit, word: &GfWord) -> Vec<usize> {
    slots(circuit, &circuit.builder.gf_bits(word).unwrap())
}

/// Give a form its own word, to read its value.
fn commit(circuit: &mut Circuit, form: &GfLinear) -> Vec<usize> {
    let word = circuit.builder.gf_assign(form).unwrap();
    word_slots(circuit, &word)
}

fn input_u64(circuit: &mut Circuit, value: u64) -> Vec<BinaryWire> {
    circuit.input_bytes(&value.to_le_bytes()).unwrap()
}

fn dot(a: &[u128], b: &[u128]) -> u128 {
    a.iter()
        .zip(b)
        .fold(0, |sum, (&x, &y)| sum ^ gf128_mul(x, y))
}

// ---------------------------------------------------------------- BLAKE3

#[test]
fn one_block_matches_the_gadget_of_halo2_gadgets() {
    use bitz_gadgets::derive_key_block;
    const CONTEXT: &str = "recursion experiment one block";
    let message = sample_bytes(1, 64);
    for word_additions in [false, true] {
        let mut circuit = Circuit::new(word_additions);
        let input = circuit.input_bytes(&message).unwrap();
        let digest = gadget::derive_key(&mut circuit, CONTEXT, &input, 32).unwrap();
        let digest = slots(&circuit, &digest);
        assert_eq!(circuit.compressions, 1);
        let bit_count = circuit.builder.bit_count();
        let run = run(circuit);
        assert_eq!(
            native::read_bytes(&run.bits, &digest),
            blake3::derive_key(CONTEXT, &message)
        );

        // The existing gadget gives the same circuit size.
        let mut other = Circuit::new(word_additions);
        let input = other.input_bytes(&message).unwrap();
        let block =
            std::array::from_fn(|word| std::array::from_fn(|i| input[32 * word + i].clone()));
        derive_key_block(&mut other.builder, CONTEXT, &block).unwrap();
        assert_eq!(other.builder.bit_count(), bit_count);
        assert_eq!(
            run.circuit.and_gate_count(),
            other.finish().unwrap().0.and_gate_count()
        );
    }
}

#[test]
fn the_three_modes_match_native_blake3_at_each_length() {
    const CONTEXT: &str = "recursion experiment modes";
    let key: [u8; 32] = sample_bytes(2, 32).try_into().unwrap();
    for (case, len) in [
        0, 1, 63, 64, 65, 128, 1023, 1024, 1025, 2048, 2049, 3200, 4097,
    ]
    .into_iter()
    .enumerate()
    {
        let message = sample_bytes(10 + case as u64, len);
        let mut circuit = Circuit::new(case % 2 == 1);
        let input = circuit.input_bytes(&message).unwrap();
        let key_wires = circuit.input_bytes(&key).unwrap();
        let key_cv = gadget::words_of(&key_wires).unwrap().try_into().unwrap();
        let mut outputs = Vec::new();
        for (mut hasher, mut native) in [
            (Hasher::new(), blake3::Hasher::new()),
            (Hasher::new_keyed(key_cv), blake3::Hasher::new_keyed(&key)),
            (
                Hasher::new_derive_key(CONTEXT),
                blake3::Hasher::new_derive_key(CONTEXT),
            ),
        ] {
            // Absorb in two parts: the split must not change the hash.
            let split = 8 * (len / 3);
            hasher.update(&mut circuit, &input[..split]).unwrap();
            hasher.update(&mut circuit, &input[split..]).unwrap();
            native.update(&message);
            for out_bytes in [16, 32, 64, 131] {
                let before = circuit.compressions;
                let output = hasher.finalize(&mut circuit, out_bytes).unwrap();
                let blocks = out_bytes.div_ceil(64);
                assert_eq!(
                    circuit.compressions - before,
                    hasher.finalize_cost() - 1 + blocks
                );
                let mut expected = vec![0; out_bytes];
                native.finalize_xof().fill(&mut expected);
                outputs.push((slots(&circuit, &output), expected));
            }
        }
        let run = run(circuit);
        for (slots, expected) in outputs {
            assert_eq!(
                native::read_bytes(&run.bits, &slots),
                expected,
                "length {len}"
            );
        }
    }
}

#[test]
fn a_wrong_digest_fails() {
    let message = sample_bytes(3, 100);
    let digest = blake3::derive_key("recursion experiment digest", &message);
    for error in [None, Some(0), Some(255)] {
        let mut circuit = Circuit::new(false);
        let input = circuit.input_bytes(&message).unwrap();
        let output =
            gadget::derive_key(&mut circuit, "recursion experiment digest", &input, 32).unwrap();
        let mut expected = digest;
        if let Some(bit) = error {
            expected[bit / 8] ^= 1 << (bit % 8);
        }
        circuit
            .assert_equal(&output, &constant_bytes(&expected))
            .unwrap();
        assert_eq!(run(circuit).satisfied, error.is_none());
    }
    let mut circuit = Circuit::new(false);
    let input = circuit.input_bytes(&message).unwrap();
    assert_eq!(
        Hasher::new().update(&mut circuit, &input[..7]),
        Err(GadgetError::Length)
    );
}

// ------------------------------------------------------------ transcript

/// A small generator for the shapes of the test.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Run the same random operations on the native transcript and on the
/// gadget. With `bad_nonce`, the nonce of that work check is wrong: the
/// run stops there, because the two transcripts differ from that point.
fn transcript_run(word_additions: bool, bad_nonce: Option<usize>) -> (bool, usize) {
    const DOMAIN: &str = "recursion experiment transcript";
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut native = NativeTranscript::with_domain(DOMAIN);
    // A second native transcript in the same state. A rejected nonce of the
    // opening work leaves it as it was, so it can test wrong nonces.
    let mut shadow = NativeTranscript::with_domain(DOMAIN);
    let mut circuit = Circuit::new(word_additions);
    let mut transcript = Transcript::with_domain(DOMAIN);
    let mut expected: Vec<(Vec<usize>, Vec<u8>)> = Vec::new();
    let mut work_checks = 0;
    let mut stopped = false;
    for step in 0..60 {
        match rng.next() % 7 {
            0 | 1 => {
                // The lengths cross block and chunk ends.
                let len = [0, 1, 16, 32, 55, 64, 200, 700][(rng.next() % 8) as usize];
                let message = sample_bytes(1000 + step, len);
                native.absorb(&message);
                shadow.absorb(&message);
                let wires = circuit.input_bytes(&message).unwrap();
                transcript.absorb(&mut circuit, &wires).unwrap();
            }
            2 => {
                let value = native.field();
                assert_eq!(shadow.field(), value);
                let word = transcript.field(&mut circuit).unwrap();
                expected.push((word_slots(&circuit, &word), value.to_le_bytes().to_vec()));
            }
            3 => {
                let len = [32, 64][(rng.next() % 2) as usize];
                let mut bytes = vec![0; len];
                native.fill(&mut bytes);
                shadow.fill(&mut vec![0; len]);
                let wires = transcript.sample(&mut circuit, len).unwrap();
                expected.push((slots(&circuit, &wires), bytes));
            }
            4 => {
                let work_bits = 1 + (rng.next() % 8) as u32;
                let nonce = native.grind(work_bits);
                let bad = bad_nonce == Some(work_checks);
                let used = if bad {
                    (1..)
                        .map(|i| nonce ^ i)
                        .find(|&wrong| !shadow.check_work(wrong, work_bits))
                        .unwrap()
                } else {
                    nonce
                };
                assert!(shadow.check_work(nonce, work_bits));
                work_checks += 1;
                let wires = input_u64(&mut circuit, used);
                transcript
                    .check_work(&mut circuit, &wires, work_bits as usize)
                    .unwrap();
                if bad {
                    stopped = true;
                    break;
                }
            }
            5 => {
                let nonce = circuit_grind(&mut native);
                assert!(circuit_check_work(&mut shadow, nonce));
                let bad = bad_nonce == Some(work_checks);
                work_checks += 1;
                // A changed nonce passes 10 work bits with probability 2^-10.
                let wires = input_u64(&mut circuit, nonce ^ u64::from(bad));
                transcript.circuit_check_work(&mut circuit, &wires).unwrap();
                if bad {
                    stopped = true;
                    break;
                }
            }
            _ => {
                let log = 1 + (rng.next() % 20) as usize;
                let value = native.field();
                assert_eq!(shadow.field(), value);
                let index = transcript.index(&mut circuit, log).unwrap();
                let masked = (value as u64) & ((1u64 << log) - 1);
                let mut bytes = masked.to_le_bytes().to_vec();
                bytes.truncate(log.div_ceil(8));
                expected.push((slots(&circuit, &index), bytes));
            }
        }
    }
    assert_eq!(stopped, bad_nonce.is_some(), "the run has this work check");
    let compressions = circuit.compressions;
    let run = run(circuit);
    for (slots, bytes) in &expected {
        assert_eq!(&native::read_bytes(&run.bits, slots), bytes);
    }
    (run.satisfied, compressions)
}

#[test]
fn the_transcript_matches_the_native_transcript() {
    for word_additions in [false, true] {
        let (satisfied, compressions) = transcript_run(word_additions, None);
        assert!(satisfied);
        assert!(compressions > 100);
    }
}

#[test]
fn a_wrong_work_nonce_fails() {
    // Change the nonce of the first, of a middle and of a late work check.
    for bad in [0, 3, 7] {
        let (satisfied, _) = transcript_run(false, Some(bad));
        assert!(!satisfied, "work check {bad}");
    }
}

#[test]
fn exchange_challenges_match_the_native_exchange() {
    for compact_work in [false, true] {
        let domain = "recursion experiment exchange";
        let mut prover =
            NativeExchange::prover(NativeTranscript::with_domain(domain), compact_work);
        let sent = [sample(50), sample(51)];
        for value in sent {
            prover.field(Some(value)).unwrap();
        }
        let first = prover.challenge(5).unwrap();
        let second = prover.scalar().unwrap();
        let proof = prover.into_bytes();
        // The proof holds the two fields, then a nonce for each challenge block.
        let nonce_bytes = if compact_work { 2 } else { 8 };
        assert_eq!(proof.len(), 32 + 2 * nonce_bytes);
        let nonce = |i: usize| {
            let mut bytes = [0u8; 8];
            bytes[..nonce_bytes].copy_from_slice(&proof[32 + i * nonce_bytes..][..nonce_bytes]);
            u64::from_le_bytes(bytes)
        };
        let mut verifier =
            NativeExchange::verifier(NativeTranscript::with_domain(domain), &proof, compact_work);
        assert_eq!(verifier.field(None), Some(sent[0]));
        assert_eq!(verifier.field(None), Some(sent[1]));
        assert_eq!(verifier.challenge(5), Some(first.clone()));
        assert_eq!(verifier.scalar(), Some(second));

        let mut circuit = Circuit::new(false);
        let mut transcript = Transcript::with_domain(domain);
        for value in sent {
            let word = circuit.input_word(value).unwrap();
            transcript.absorb_word(&mut circuit, &word).unwrap();
        }
        let wires = input_u64(&mut circuit, nonce(0));
        let words = transcript
            .exchange_challenge(&mut circuit, &wires, 5)
            .unwrap();
        let wires = input_u64(&mut circuit, nonce(1));
        let last = transcript
            .exchange_challenge(&mut circuit, &wires, 1)
            .unwrap();
        let slots: Vec<_> = words
            .iter()
            .chain(&last)
            .map(|word| word_slots(&circuit, word))
            .collect();
        let run = run(circuit);
        assert!(run.satisfied);
        for (slots, value) in slots.iter().zip(first.iter().chain([&second])) {
            assert_eq!(native::read_word(&run.bits, slots), *value);
        }
    }
}

// ------------------------------------------------- chained transcript

/// EXPERIMENT (recursion transcript): run the same random operations on
/// the native chained transcript and on its gadget. With `bad_nonce`, the
/// nonce of that work check is wrong and the run stops there.
fn chained_run(word_additions: bool, bad_nonce: Option<usize>) -> (bool, usize, usize) {
    const DOMAIN: &str = "recursion experiment chained transcript";
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut native = NativeTranscript::chained(DOMAIN);
    let mut circuit = Circuit::new(word_additions);
    let mut transcript = ChainedTranscript::with_domain(DOMAIN);
    let mut expected: Vec<(Vec<usize>, Vec<u8>)> = Vec::new();
    let mut work_checks = 0;
    let mut stopped = false;
    for step in 0..80 {
        match rng.next() % 7 {
            0 | 1 => {
                // The lengths cross the ends of the blocks.
                let len = [0, 1, 16, 32, 55, 56, 64, 200, 700][(rng.next() % 9) as usize];
                let message = sample_bytes(1000 + step, len);
                native.absorb(&message);
                let wires = circuit.input_bytes(&message).unwrap();
                transcript.absorb(&mut circuit, &wires).unwrap();
            }
            2 => {
                let value = native.field();
                let word = transcript.field(&mut circuit).unwrap();
                expected.push((word_slots(&circuit, &word), value.to_le_bytes().to_vec()));
            }
            3 => {
                let len = [8, 32, 64, 100][(rng.next() % 4) as usize];
                let mut bytes = vec![0; len];
                native.fill(&mut bytes);
                let wires = transcript.sample(&mut circuit, len).unwrap();
                expected.push((slots(&circuit, &wires), bytes));
            }
            4 => {
                // A changed nonce passes 16 work bits with probability 2^-16.
                let bad = bad_nonce == Some(work_checks);
                let work_bits = if bad { 16 } else { 1 + (rng.next() % 8) as u32 };
                let nonce = native.grind(work_bits);
                work_checks += 1;
                let wires = input_u64(&mut circuit, nonce ^ u64::from(bad));
                transcript
                    .check_work(&mut circuit, &wires, work_bits as usize)
                    .unwrap();
                if bad {
                    stopped = true;
                    break;
                }
            }
            5 => {
                // The work of the circuit transcript has 10 bits.
                let nonce = circuit_grind(&mut native);
                let bad = bad_nonce == Some(work_checks);
                work_checks += 1;
                let wires = input_u64(&mut circuit, nonce ^ u64::from(bad));
                transcript.circuit_check_work(&mut circuit, &wires).unwrap();
                if bad {
                    stopped = true;
                    break;
                }
            }
            _ => {
                let log = 1 + (rng.next() % 24) as usize;
                let value = native.position() & ((1 << log) - 1);
                let index = transcript.index(&mut circuit, log).unwrap();
                let mut bytes = (value as u64).to_le_bytes().to_vec();
                bytes.truncate(log.div_ceil(8));
                expected.push((slots(&circuit, &index), bytes));
            }
        }
    }
    assert_eq!(stopped, bad_nonce.is_some(), "the run has this work check");
    let compressions = circuit.compressions;
    let run = run(circuit);
    for (slots, bytes) in &expected {
        assert_eq!(&native::read_bytes(&run.bits, slots), bytes);
    }
    (run.satisfied, compressions, work_checks)
}

#[test]
fn the_chained_transcript_matches_the_native_transcript() {
    for word_additions in [false, true] {
        let (satisfied, compressions, work_checks) = chained_run(word_additions, None);
        assert!(satisfied);
        assert!(compressions > 60 && work_checks > 10);
    }
}

#[test]
fn a_wrong_work_nonce_of_the_chained_transcript_fails() {
    // Change the nonce of the first, of a middle and of a late work check.
    for bad in [0, 4, 9] {
        let (satisfied, _, _) = chained_run(false, Some(bad));
        assert!(!satisfied, "work check {bad}");
    }
}

/// One round of the opening exchange with the chained transcript: two sent
/// fields, the work nonce and the challenge. It costs one compression.
#[test]
fn chained_exchange_rounds_match_the_native_exchange() {
    for compact_work in [false, true] {
        let domain = "recursion experiment chained exchange";
        let mut prover = NativeExchange::prover(NativeTranscript::chained(domain), compact_work);
        let rounds = 6;
        let mut sent = Vec::new();
        let mut challenges = Vec::new();
        for round in 0..rounds {
            let values = [sample(70 + 2 * round), sample(71 + 2 * round)];
            for value in values {
                prover.field(Some(value)).unwrap();
            }
            sent.push(values);
            challenges.push(prover.scalar().unwrap());
        }
        let block = prover.challenge(5).unwrap();
        let proof = prover.into_bytes();
        let nonce_bytes = if compact_work { 2 } else { 8 };
        assert_eq!(
            proof.len(),
            rounds as usize * (32 + nonce_bytes) + nonce_bytes
        );
        let nonce = |at: usize| {
            let mut bytes = [0u8; 8];
            bytes[..nonce_bytes].copy_from_slice(&proof[at..at + nonce_bytes]);
            u64::from_le_bytes(bytes)
        };
        let mut verifier =
            NativeExchange::verifier(NativeTranscript::chained(domain), &proof, compact_work);
        for (values, challenge) in sent.iter().zip(&challenges) {
            assert_eq!(verifier.field(None), Some(values[0]));
            assert_eq!(verifier.field(None), Some(values[1]));
            assert_eq!(verifier.scalar(), Some(*challenge));
        }
        assert_eq!(verifier.challenge(5), Some(block.clone()));

        let mut circuit = Circuit::new(false);
        let mut transcript = ChainedTranscript::with_domain(domain);
        let mut claim = GfLinear::constant(sample(69));
        let mut claim_value = sample(69);
        let mut slots = Vec::new();
        for (round, values) in sent.iter().enumerate() {
            let words = [
                circuit.input_word(values[0]).unwrap(),
                circuit.input_word(values[1]).unwrap(),
            ];
            let wires = input_u64(&mut circuit, nonce(round * (32 + nonce_bytes) + 32));
            let before = circuit.compressions;
            let (next, x) =
                sumcheck::exchange_round(&mut circuit, &mut transcript, &claim, &words, &wires)
                    .unwrap();
            assert_eq!(
                circuit.compressions - before,
                1,
                "one compression for a round"
            );
            claim = next;
            let x_value = challenges[round];
            claim_value =
                values[0] ^ gf128_mul(x_value, claim_value ^ gf128_mul(x_value ^ 1, values[1]));
            slots.push((word_slots(&circuit, &x), x_value));
        }
        // A block of five challenges: 8 + 80 challenge bytes, two compressions.
        let wires = input_u64(&mut circuit, nonce(rounds as usize * (32 + nonce_bytes)));
        let before = circuit.compressions;
        let words = transcript
            .exchange_challenge(&mut circuit, &wires, 5)
            .unwrap();
        assert_eq!(circuit.compressions - before, 2);
        for (word, value) in words.iter().zip(&block) {
            slots.push((word_slots(&circuit, word), *value));
        }
        let claim_slots = commit(&mut circuit, &claim);
        let run = run(circuit);
        assert!(run.satisfied);
        for (slots, value) in &slots {
            assert_eq!(native::read_word(&run.bits, slots), *value);
        }
        assert_eq!(native::read_word(&run.bits, &claim_slots), claim_value);
    }
}

// ---------------------------------------------------------------- Merkle

struct Opening {
    row: Vec<u128>,
    salt: Option<[u8; 32]>,
    position: usize,
    siblings: Vec<[u8; 32]>,
    root: [u8; 32],
}

fn opening(seed: u64, lanes: usize, depth: usize, salted: bool) -> Opening {
    let row: Vec<_> = (0..lanes as u64).map(|i| sample(seed * 1000 + i)).collect();
    let salt: Option<[u8; 32]> = salted.then(|| sample_bytes(seed, 32).try_into().unwrap());
    let position = (sample(seed + 7) as usize) & ((1 << depth) - 1);
    let siblings: Vec<[u8; 32]> = (0..depth as u64)
        .map(|level| sample_bytes(seed * 100 + level, 32).try_into().unwrap())
        .collect();
    let leaf = match &salt {
        Some(salt) => merkle_salted_leaf(&row, salt),
        None => merkle_leaf(&row),
    };
    let root = native::path_root(leaf, position, &siblings);
    // The native multiproof check accepts the path: the node hash is right.
    assert!(merkle_verify(
        root,
        1 << depth,
        &[position],
        &[leaf],
        &siblings
    ));
    Opening {
        row,
        salt,
        position,
        siblings,
        root,
    }
}

/// Build the opening gadget. `change` edits the witness before.
fn merkle_run(
    mut opening: Opening,
    word_additions: bool,
    change: impl Fn(&mut Opening),
) -> (bool, usize) {
    change(&mut opening);
    let mut circuit = Circuit::new(word_additions);
    let row_bytes: Vec<u8> = opening
        .row
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let row = circuit.input_bytes(&row_bytes).unwrap();
    let salt = opening.salt.map(|salt| circuit.input_bytes(&salt).unwrap());
    let position: Vec<_> = (0..opening.siblings.len())
        .map(|level| {
            circuit
                .input_bit((opening.position >> level) & 1 != 0)
                .unwrap()
        })
        .collect();
    let siblings: Vec<_> = opening
        .siblings
        .iter()
        .map(|sibling| circuit.input_bytes(sibling).unwrap())
        .collect();
    let root = circuit.input_bytes(&opening.root).unwrap();
    merkle::open_row(
        &mut circuit,
        &row,
        salt.as_deref(),
        &position,
        &siblings,
        &root,
    )
    .unwrap();
    let compressions = circuit.compressions;
    (run(circuit).satisfied, compressions)
}

#[test]
fn a_merkle_opening_matches_the_native_check() {
    // The first code of the default profile for 2^22 witness bits, the
    // second code, a salted leaf, and a small tree.
    for (seed, lanes, depth, salted) in [
        (1, 16, 17, false),
        (2, 8, 16, false),
        (3, 16, 17, true),
        (4, 4, 3, false),
    ] {
        for word_additions in [false, true] {
            let (satisfied, compressions) =
                merkle_run(opening(seed, lanes, depth, salted), word_additions, |_| ());
            assert!(satisfied);
            let leaf_bytes = 16 * lanes + if salted { 32 } else { 0 };
            assert_eq!(compressions, leaf_bytes.div_ceil(64) + depth);
        }
    }
}

#[test]
fn a_wrong_merkle_opening_fails() {
    let make = || opening(5, 16, 17, false);
    assert!(merkle_run(make(), false, |_| ()).0);
    assert!(!merkle_run(make(), false, |o| o.row[3] ^= 1 << 100).0);
    assert!(!merkle_run(make(), false, |o| o.siblings[0][0] ^= 1).0);
    assert!(!merkle_run(make(), false, |o| o.siblings[16][31] ^= 0x80).0);
    assert!(!merkle_run(make(), false, |o| o.position ^= 1).0);
    assert!(!merkle_run(make(), false, |o| o.position ^= 1 << 16).0);
    assert!(!merkle_run(make(), false, |o| o.root[5] ^= 4).0);
    let salted = || opening(6, 16, 17, true);
    assert!(!merkle_run(salted(), false, |o| o.salt.as_mut().unwrap()[9] ^= 1).0);
}

/// A change of the row, the siblings, the cap or the position of an opening.
type Change<'a> = &'a dyn Fn(&mut Vec<u8>, &mut Vec<[u8; 32]>, &mut Vec<[u8; 32]>, &mut usize);

/// EXPERIMENT (recursion transcript): openings in one tree with full paths
/// below a cap, against the native check of the proof with a fixed shape.
/// `change` edits the witness of the first opening or the cap.
fn capped_run(
    lanes: usize,
    depth: usize,
    cap_log: usize,
    queries: usize,
    change: impl Fn(&mut Vec<u8>, &mut Vec<[u8; 32]>, &mut Vec<[u8; 32]>, &mut usize),
) -> (bool, usize, bool) {
    let row = |position: usize| -> Vec<u128> {
        (0..lanes as u64)
            .map(|lane| sample(((depth as u64) << 40) + ((position as u64) << 8) + lane))
            .collect()
    };
    let tree = native::Tree::new(depth, |position| merkle_leaf(&row(position)));
    let mut cap = tree.cap(cap_log).to_vec();
    let length = depth - cap_log;
    // The second position repeats the first one.
    let positions: Vec<_> = (0..queries)
        .map(|i| (sample(900 + (i.max(1) as u64)) as usize) & ((1 << depth) - 1))
        .collect();
    let mut circuit = Circuit::new(false);
    let mut native_ok = true;
    let mut openings = Vec::new();
    for (i, &position) in positions.iter().enumerate() {
        let mut bytes: Vec<u8> = row(position)
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let mut siblings = tree.path(position, length);
        let mut used = position;
        if i == 0 {
            change(&mut bytes, &mut siblings, &mut cap, &mut used);
        }
        openings.push((bytes, siblings, used));
    }
    let cap_wires: Vec<_> = cap
        .iter()
        .map(|node| circuit.input_bytes(node).unwrap())
        .collect();
    let root = circuit.input_bytes(&tree.root()).unwrap();
    let computed = merkle::cap_root(&mut circuit, &cap_wires).unwrap();
    circuit.assert_equal(&computed, &root).unwrap();
    let (mut hashes, mut all_siblings, mut used_positions) = (Vec::new(), Vec::new(), Vec::new());
    for (bytes, siblings, position) in &openings {
        let words: Vec<u128> = bytes
            .chunks_exact(16)
            .map(|chunk| u128::from_le_bytes(chunk.try_into().unwrap()))
            .collect();
        hashes.push(merkle_leaf(&words));
        all_siblings.extend_from_slice(siblings);
        used_positions.push(*position);
        let row = circuit.input_bytes(bytes).unwrap();
        let position_bits: Vec<_> = (0..depth)
            .map(|level| circuit.input_bit((position >> level) & 1 != 0).unwrap())
            .collect();
        let siblings: Vec<_> = siblings
            .iter()
            .map(|sibling| circuit.input_bytes(sibling).unwrap())
            .collect();
        merkle::open_row_below_cap(
            &mut circuit,
            &row,
            None,
            &position_bits,
            &siblings,
            &cap_wires,
        )
        .unwrap();
    }
    native_ok &= merkle_verify_paths(
        tree.root(),
        1 << depth,
        &cap,
        &used_positions,
        &hashes,
        &all_siblings,
    );
    let compressions = circuit.compressions;
    (run(circuit).satisfied, compressions, native_ok)
}

#[test]
fn openings_below_a_cap_match_the_native_check() {
    // Small trees with the leaf sizes of the two codes of the default profile.
    for (lanes, depth, cap_log, queries) in
        [(16, 9, 5, 4), (8, 8, 5, 3), (4, 6, 0, 2), (4, 5, 5, 2)]
    {
        let (satisfied, compressions, native_ok) =
            capped_run(lanes, depth, cap_log, queries, |_, _, _, _| ());
        assert!(satisfied && native_ok);
        // The count of the native check: the leaves, the paths, the cap.
        assert_eq!(
            compressions,
            queries * ((16 * lanes).div_ceil(64) + depth - cap_log) + (1 << cap_log) - 1
        );
    }
    // The shape of statement (a): 39 paths of 12 and 30 paths of 11 below
    // two caps of 32 nodes have 216 leaf and 860 node compressions.
    assert_eq!(39 * 4 + 30 * 2, 216);
    assert_eq!(39 * 12 + 30 * 11 + 2 * 31, 860);
}

#[test]
fn a_wrong_opening_below_a_cap_fails() {
    let run = |change: Change<'_>| {
        let (satisfied, _, native_ok) = capped_run(16, 9, 5, 3, change);
        assert_eq!(
            satisfied, native_ok,
            "the gadget and the native check agree"
        );
        satisfied
    };
    assert!(run(&|_, _, _, _| ()));
    assert!(!run(&|row, _, _, _| row[40] ^= 1));
    assert!(!run(&|_, siblings, _, _| siblings[0][0] ^= 1));
    assert!(!run(&|_, siblings, _, _| siblings[3][31] ^= 0x80));
    // A changed low bit, and a changed bit that selects the cap node.
    assert!(!run(&|_, _, _, position| *position ^= 1));
    assert!(!run(&|_, _, _, position| *position ^= 1 << 8));
    // A changed cap node fails the hash to the root, also when no path uses it.
    for node in 0..32 {
        assert!(!run(&|_, _, cap, _| cap[node][7] ^= 2));
    }
}

#[test]
fn the_merkle_shape_of_the_default_profile() {
    // `beep:6-8`, 2^22 witness bits (2^15 packed elements), query work 18,
    // second fold 3 (`recursive_k`): the values of the experiments.
    let (levels, final_log) = native::beep_levels(15, [6, 8], 18, 3).unwrap();
    assert_eq!(
        (
            levels[0].lanes,
            levels[0].leaf_bytes,
            levels[0].depth,
            levels[0].queries
        ),
        (16, 256, 17, 39)
    );
    assert_eq!(
        (
            levels[1].lanes,
            levels[1].leaf_bytes,
            levels[1].depth,
            levels[1].queries
        ),
        (8, 128, 16, 30)
    );
    assert_eq!(final_log, 8);
    // The numbers of the native test `compact_recovery_geometry_matches_the_size_model`.
    let (levels, final_log) = native::beep_levels(16, [6, 7], 18, 4).unwrap();
    assert_eq!(
        (levels[0].queries, levels[1].queries, final_log),
        (39, 34, 8)
    );
}

// -------------------------------------------------------------- sumcheck

#[test]
fn replay_rounds_match_the_native_replay() {
    const ROUNDS: usize = 5;
    let start = |transcript: &mut NativeTranscript| transcript.absorb(b"a statement");
    let claim = sample(60);
    let mut prover = NativeTranscript::new();
    start(&mut prover);
    let mut rounds = Vec::new();
    let mut point = Vec::new();
    for i in 0..ROUNDS as u64 {
        let coefficients = [sample(61 + 2 * i), sample(62 + 2 * i)];
        let (nonce, x) = quadratic_round(coefficients, &mut prover);
        rounds.push((coefficients, nonce));
        point.push(x);
    }
    let mut verifier = NativeTranscript::new();
    start(&mut verifier);
    let (last, replayed) = replay_quadratic(&rounds, claim, &mut verifier).unwrap();
    assert_eq!(replayed, point);

    for bad_round in [None, Some(2)] {
        let mut circuit = Circuit::new(false);
        let mut transcript = Transcript::new();
        transcript
            .absorb(&mut circuit, &constant_bytes(b"a statement"))
            .unwrap();
        let mut form = GfLinear::word(&circuit.input_word(claim).unwrap());
        let mut challenges = Vec::new();
        for (i, (coefficients, nonce)) in rounds.iter().enumerate() {
            let words = [
                circuit.input_word(coefficients[0]).unwrap(),
                circuit.input_word(coefficients[1]).unwrap(),
            ];
            let nonce = if bad_round == Some(i) {
                nonce ^ 1
            } else {
                *nonce
            };
            let wires = input_u64(&mut circuit, nonce);
            let (next, x) =
                sumcheck::replay_round(&mut circuit, &mut transcript, &form, &words, &wires)
                    .unwrap();
            form = next;
            challenges.push(word_slots(&circuit, &x));
        }
        let claim_slots = commit(&mut circuit, &form);
        let run = run(circuit);
        assert_eq!(run.satisfied, bad_round.is_none());
        if bad_round.is_none() {
            assert_eq!(native::read_word(&run.bits, &claim_slots), last);
            for (slots, x) in challenges.iter().zip(&point) {
                assert_eq!(native::read_word(&run.bits, slots), *x);
            }
        }
    }
}

#[test]
fn exchange_and_gkr_rounds_match_the_native_formulas() {
    let domain = "recursion experiment rounds";
    let mut prover = NativeExchange::prover(NativeTranscript::with_domain(domain), false);
    let sent: Vec<u128> = (70..74).map(sample).collect();
    prover.field(Some(sent[0])).unwrap();
    prover.field(Some(sent[1])).unwrap();
    let x0 = prover.scalar().unwrap();
    prover.field(Some(sent[2])).unwrap();
    prover.field(Some(sent[3])).unwrap();
    let x1 = prover.scalar().unwrap();
    let proof = prover.into_bytes();
    let nonce = |at: usize| u64::from_le_bytes(proof[at..at + 8].try_into().unwrap());
    let nonces = [nonce(32), nonce(72)];

    let (claim, y) = (sample(75), sample(76));
    // `message_round` of the ring switch.
    let after_quadratic = sent[0] ^ gf128_mul(x0, claim ^ gf128_mul(x0 ^ 1, sent[1]));
    // `reduce_round` of the GKR reduction, with the inversion of the native code.
    let prior_weight = gf128_mul(x1, native::inverse(y));
    let endpoint_weight = 1 ^ x1 ^ gf128_mul(1 ^ y, prior_weight);
    let after_gkr = gf128_mul(prior_weight, after_quadratic)
        ^ gf128_mul(endpoint_weight, sent[2])
        ^ gf128_mul(gf128_mul(x1, 1 ^ x1), sent[3]);
    // `finish_layer`: the product of the children is the claim.
    let left = sample(77);
    let right = gf128_mul(after_gkr, native::inverse(left));
    let next = sample(78);
    let joined = gf128_mul(1 ^ next, left) ^ gf128_mul(next, right);

    for (case, satisfied) in [("honest", true), ("inverse", false), ("children", false)] {
        let mut circuit = Circuit::new(false);
        let mut transcript = Transcript::with_domain(domain);
        let words: Vec<_> = sent
            .iter()
            .map(|&value| circuit.input_word(value).unwrap())
            .collect();
        let claim_word = circuit.input_word(claim).unwrap();
        let wires = input_u64(&mut circuit, nonces[0]);
        let (form, _) = sumcheck::exchange_round(
            &mut circuit,
            &mut transcript,
            &GfLinear::word(&claim_word),
            &[words[0].clone(), words[1].clone()],
            &wires,
        )
        .unwrap();
        let quadratic_slots = commit(&mut circuit, &form);
        let y_word = circuit.input_word(y).unwrap();
        let inverse = native::inverse(y) ^ u128::from(case == "inverse");
        let inverse_word = circuit.input_word(inverse).unwrap();
        let wires = input_u64(&mut circuit, nonces[1]);
        let (form, _) = sumcheck::gkr_exchange_round(
            &mut circuit,
            &mut transcript,
            &form,
            &[words[2].clone(), words[3].clone()],
            &wires,
            &GfLinear::word(&y_word),
            &GfLinear::word(&inverse_word),
        )
        .unwrap();
        let gkr_slots = commit(&mut circuit, &form);
        let left_word = circuit
            .input_word(left ^ u128::from(case == "children"))
            .unwrap();
        let right_word = circuit.input_word(right).unwrap();
        let next_word = circuit.input_word(next).unwrap();
        let form = sumcheck::gkr_layer_end(
            &mut circuit,
            &form,
            &GfLinear::word(&left_word),
            &GfLinear::word(&right_word),
            &GfLinear::word(&next_word),
        )
        .unwrap();
        let joined_slots = commit(&mut circuit, &form);
        let run = run(circuit);
        assert_eq!(run.satisfied, satisfied, "{case}");
        assert_eq!(
            native::read_word(&run.bits, &quadratic_slots),
            after_quadratic
        );
        if case == "honest" {
            assert_eq!(native::read_word(&run.bits, &gkr_slots), after_gkr);
            assert_eq!(native::read_word(&run.bits, &joined_slots), joined);
        }
    }
}

// --------------------------------------------------------------- helpers

#[test]
fn the_equality_polynomial_matches_the_native_table() {
    const LOG: usize = 5;
    let point: Vec<u128> = (80..80 + LOG as u64).map(sample).collect();
    let other: Vec<u128> = (90..90 + LOG as u64).map(sample).collect();
    let table = equality_table(&point);
    let index = 0b10110;
    // eq(point, other) from the table of `point` and the table of `other`:
    // sum_j eq(point, j) eq(other, j).
    let at_other = dot(&table, &equality_table(&other));

    let mut circuit = Circuit::new(false);
    let words: Vec<_> = point
        .iter()
        .map(|&value| GfLinear::word(&circuit.input_word(value).unwrap()))
        .collect();
    let others: Vec<_> = other
        .iter()
        .map(|&value| GfLinear::word(&circuit.input_word(value).unwrap()))
        .collect();
    let rows = circuit.builder.gf_row_count();
    let forms = field::eq_table(&mut circuit, &words).unwrap();
    assert_eq!(circuit.builder.gf_row_count() - rows, (1 << LOG) - 2);
    let table_slots: Vec<_> = forms
        .iter()
        .map(|form| commit(&mut circuit, form))
        .collect();
    // A public point: the bits of an index.
    let public: Vec<_> = (0..LOG)
        .map(|k| GfLinear::constant(((index >> k) & 1) as u128))
        .collect();
    let rows = circuit.builder.gf_row_count();
    let at_index = field::eq_point(&mut circuit, &words, &public).unwrap();
    assert_eq!(circuit.builder.gf_row_count() - rows, LOG - 1);
    let at_index = commit(&mut circuit, &at_index);
    let at_wires = field::eq_point(&mut circuit, &words, &others).unwrap();
    let at_wires = commit(&mut circuit, &at_wires);
    // A dot product with public constants costs no row.
    let constants: Vec<u128> = (0..1u64 << LOG).map(|i| sample(200 + i)).collect();
    let rows = circuit.builder.gf_row_count();
    let public_dot = field::dot_public(&constants, &forms).unwrap();
    assert_eq!(circuit.builder.gf_row_count(), rows);
    let public_dot = commit(&mut circuit, &public_dot);
    let run = run(circuit);
    assert!(run.satisfied);
    for (slots, value) in table_slots.iter().zip(&table) {
        assert_eq!(native::read_word(&run.bits, slots), *value);
    }
    assert_eq!(native::read_word(&run.bits, &at_index), table[index]);
    assert_eq!(native::read_word(&run.bits, &at_wires), at_other);
    assert_eq!(
        native::read_word(&run.bits, &public_dot),
        dot(&constants, &table)
    );
}

#[test]
fn the_fold_of_a_row_and_the_final_evaluation_match_the_native_code() {
    // The last level of the default profile: 8 lanes, a final message of
    // 2^8 elements, a query index of 16 bits.
    const LANES_LOG: usize = 3;
    const FINAL_LOG: usize = 8;
    const DEPTH: usize = 16;
    let fold_point: Vec<u128> = (300..300 + LANES_LOG as u64).map(sample).collect();
    let row: Vec<u128> = (310..310 + (1u64 << LANES_LOG)).map(sample).collect();
    let message: Vec<u128> = (400..400 + (1u64 << FINAL_LOG)).map(sample).collect();
    let index = (sample(500) as usize) & ((1 << DEPTH) - 1);
    // `beep.rs`: `dot(row, fold_basis)` and `dot(message, basis.at(log, index))`.
    let folded = dot(&row, &equality_table(&fold_point));
    let expected = dot(&message, &novel_basis_at(FINAL_LOG, index as u128));
    assert_eq!(
        field::novel_basis_eval_native(&message, index as u128, FINAL_LOG),
        expected
    );

    for wrong in [false, true] {
        let mut circuit = Circuit::new(false);
        let input = |circuit: &mut Circuit, values: &[u128]| -> Vec<GfLinear> {
            values
                .iter()
                .map(|&value| GfLinear::word(&circuit.input_word(value).unwrap()))
                .collect()
        };
        let point = input(&mut circuit, &fold_point);
        let row = input(&mut circuit, &row);
        let message = input(&mut circuit, &message);
        let index_bits: Vec<_> = (0..DEPTH)
            .map(|k| circuit.input_bit((index >> k) & 1 != 0).unwrap())
            .collect();
        let rows = circuit.builder.gf_row_count();
        let basis = field::eq_table(&mut circuit, &point).unwrap();
        let folded_form = field::fold_row(&mut circuit, &row, &basis).unwrap();
        assert_eq!(
            circuit.builder.gf_row_count() - rows,
            (1 << LANES_LOG) - 2 + (1 << LANES_LOG)
        );
        let index_word = field::word_from_bits(&mut circuit, &index_bits).unwrap();
        let rows = circuit.builder.gf_row_count();
        let value = field::novel_basis_eval(
            &mut circuit,
            &message,
            &GfLinear::word(&index_word),
            FINAL_LOG,
        )
        .unwrap();
        assert_eq!(
            circuit.builder.gf_row_count() - rows,
            (1 << FINAL_LOG) - 1 + FINAL_LOG - 1
        );
        // The check of the verifier for a query of the last level, with a
        // claimed value as an input.
        let claimed = circuit.input_word(expected ^ u128::from(wrong)).unwrap();
        circuit
            .assert_equal_words(&value, &GfLinear::word(&claimed))
            .unwrap();
        let folded_slots = commit(&mut circuit, &folded_form);
        let value_slots = commit(&mut circuit, &value);
        let index_slots = word_slots(&circuit, &index_word);
        let run = run(circuit);
        assert_eq!(run.satisfied, !wrong);
        assert_eq!(native::read_word(&run.bits, &folded_slots), folded);
        assert_eq!(native::read_word(&run.bits, &value_slots), expected);
        assert_eq!(native::read_word(&run.bits, &index_slots), index as u128);
    }
}

// ------------------------------------------------------------- one proof

/// A small statement with each gadget, proved and verified by Hinoki.
#[test]
fn a_statement_of_all_gadgets_proves_and_a_wrong_witness_does_not() {
    use recursion::statement::{Public, Statement};
    for (wrong, word_additions) in [(false, false), (false, true), (true, false)] {
        let domain = "recursion experiment proof";
        let mut native = NativeTranscript::with_domain(domain);
        let message = sample_bytes(600, 100);
        native.absorb(&message);
        let coefficients = [sample(601), sample(602)];
        let claim = sample(603);
        let (nonce, x) = {
            native.absorb(&coefficients[0].to_le_bytes());
            native.absorb(&coefficients[1].to_le_bytes());
            let nonce = circuit_grind(&mut native);
            (nonce, native.field())
        };
        let next = coefficients[0] ^ gf128_mul(x, claim ^ gf128_mul(x ^ 1, coefficients[1]));
        let index_value = native.field();
        let position = (index_value as usize) & 0x7;
        let opened = {
            let mut o = opening(9, 4, 3, false);
            // Use the position that the transcript gives.
            o.position = position;
            o.root = native::path_root(merkle_leaf(&o.row), position, &o.siblings);
            o
        };

        let mut circuit = Circuit::new(word_additions);
        let mut public = Public::default();
        let mut transcript = Transcript::with_domain(domain);
        let wires = circuit.input_bytes(&message).unwrap();
        transcript.absorb(&mut circuit, &wires).unwrap();
        let words = [
            circuit.input_word(coefficients[0]).unwrap(),
            circuit.input_word(coefficients[1]).unwrap(),
        ];
        let claim_word = circuit.input_word(claim).unwrap();
        let wires = input_u64(&mut circuit, nonce);
        let (form, _) = sumcheck::replay_round(
            &mut circuit,
            &mut transcript,
            &GfLinear::word(&claim_word),
            &words,
            &wires,
        )
        .unwrap();
        let claim_out = circuit.builder.gf_assign(&form).unwrap();
        let bits = circuit.builder.gf_bits(&claim_out).unwrap();
        public.publish(&mut circuit, &bits, next).unwrap();
        let index = transcript.index(&mut circuit, 3).unwrap();
        let row_bytes: Vec<u8> = opened
            .row
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let row = circuit.input_bytes(&row_bytes).unwrap();
        let mut sibling_bytes = opened.siblings.clone();
        if wrong {
            sibling_bytes[1][0] ^= 1;
        }
        let siblings: Vec<_> = sibling_bytes
            .iter()
            .map(|sibling| circuit.input_bytes(sibling).unwrap())
            .collect();
        let root = circuit.input_bytes(&opened.root).unwrap();
        merkle::open_row(&mut circuit, &row, None, &index, &siblings, &root).unwrap();
        public
            .publish(
                &mut circuit,
                &root[..128],
                u128::from_le_bytes(opened.root[..16].try_into().unwrap()),
            )
            .unwrap();

        let statement = Statement::compile(circuit, &public, "beep:6-8", 0).unwrap();
        let proof = statement.prove();
        if wrong {
            // The prover of the product rows refuses the witness.
            assert!(proof.is_err());
            continue;
        }
        let proof = proof.unwrap();
        assert!(statement.verify(&statement.instance, &proof));
        for cell in 0..statement.instance.len() {
            let mut instance = statement.instance.clone();
            instance[cell] += pasta_curves::pallas::Base::from(1);
            assert!(!statement.verify(&instance, &proof));
        }
    }
}
