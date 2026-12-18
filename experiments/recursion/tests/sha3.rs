//! The SHA3 gadgets against the `sha3` crate and against the native sponge,
//! with a negative test for each gadget.

use halo2_proofs::plonk::bitz::{BinaryCircuit, BinaryWire, GfLinear};
use recursion::{
    merkle::{self, HashKind},
    native::{self, sample, sample_bytes},
    sha3::{self as gadget, Sponge},
    statement::{Public, Statement},
    Circuit, GadgetError,
};
use sha3::{
    digest::{ExtendableOutput, Update, XofReader},
    Digest, Sha3_256, Shake256,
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

fn reference(message: &[u8]) -> [u8; 32] {
    Sha3_256::digest(message).into()
}

#[test]
fn sha3_256_matches_the_sha3_crate_at_each_length() {
    // The lengths cross the ends of one and of two blocks of 136 bytes.
    for len in [0, 1, 31, 64, 135, 136, 137, 256, 271, 272, 273, 1000] {
        let message = sample_bytes(40 + len as u64, len);
        let expected = reference(&message);
        assert_eq!(native::sha3_256(&message), expected, "native, {len} bytes");
        let mut circuit = Circuit::new(false);
        let wires = circuit.input_bytes(&message).unwrap();
        let digest = gadget::sha3_256(&mut circuit, &wires).unwrap();
        let digest = slots(&circuit, &digest);
        assert_eq!(
            circuit.builder.keccak_count(),
            gadget::sha3_permutations(len)
        );
        assert_eq!(circuit.builder.keccak_count(), (len + 1).div_ceil(136));
        let run = run(circuit);
        assert_eq!(
            native::read_bytes(&run.bits, &digest),
            expected,
            "{len} bytes"
        );
        // The hash has no bit gate: 1600 bits for each permutation.
        assert_eq!(run.circuit.and_gate_count(), 0);
        assert_eq!(
            run.circuit.bit_count(),
            8 * len + 1600 * gadget::sha3_permutations(len)
        );
    }
    let mut circuit = Circuit::new(false);
    let wires = circuit.input_bytes(&[1, 2]).unwrap();
    assert!(matches!(
        gadget::sha3_256(&mut circuit, &wires[..9]),
        Err(GadgetError::Keccak(_))
    ));
}

#[test]
fn a_constant_message_and_a_mixed_message_match_the_sha3_crate() {
    // Constant bytes cost no input. The digest is the same.
    let message = sample_bytes(77, 300);
    let mut circuit = Circuit::new(false);
    let head = recursion::constant_bytes(&message[..100]);
    let tail = circuit.input_bytes(&message[100..]).unwrap();
    let digest = gadget::sha3_256(&mut circuit, &[head, tail].concat()).unwrap();
    let digest = slots(&circuit, &digest);
    let run = run(circuit);
    assert_eq!(native::read_bytes(&run.bits, &digest), reference(&message));
    assert_eq!(run.circuit.bit_count(), 8 * 200 + 1600 * 3);
}

fn shake256(message: &[u8], len: usize) -> Vec<u8> {
    let mut hasher = Shake256::default();
    hasher.update(message);
    let mut output = vec![0; len];
    hasher.finalize_xof().read(&mut output);
    output
}

#[test]
fn one_absorb_and_one_squeeze_of_the_native_sponge_is_shake256() {
    for len in [0, 5, 135, 136, 137, 400] {
        let message = sample_bytes(90 + len as u64, len);
        let mut sponge = native::Sponge::new(&[]);
        sponge.absorb(&message);
        assert_eq!(sponge.squeeze(136), shake256(&message, 136), "{len} bytes");
        // The domain bytes are the first bytes of the message.
        let mut sponge = native::Sponge::new(&message[..len / 2]);
        sponge.absorb(&message[len / 2..]);
        assert_eq!(sponge.squeeze(32), shake256(&message, 32), "{len} bytes");
    }
}

/// The reference sponge of this crate against the native transcript of the
/// switch `sha3t`.
#[test]
fn the_reference_sponge_matches_the_native_sponge_transcript() {
    use halo2_proofs::plonk::bitz::recursion_api::NativeTranscript;
    const DOMAIN: &str = "recursion experiment sponge";
    let mut native = NativeTranscript::sponge(DOMAIN);
    let mut reference = native::Sponge::new(DOMAIN.as_bytes());
    let mut seed = 0x853c_49e6_748f_ea9bu64;
    for step in 0..300 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let len = [0, 1, 16, 32, 100, 127, 128, 135, 136, 300][(seed % 10) as usize];
        match (seed >> 8) % 4 {
            0 | 1 => {
                let message = sample_bytes(3000 + step, len);
                native.absorb(&message);
                reference.absorb(&message);
            }
            2 => {
                let mut bytes = vec![0; len];
                native.fill(&mut bytes);
                assert_eq!(bytes, reference.squeeze(len), "step {step}");
            }
            _ => {
                let bits = 1 + (seed >> 20) % 9;
                let nonce = native.grind(bits as u32);
                // The native search gives the first valid nonce.
                let (first, _) = reference.clone().grind(bits as usize, 0);
                assert_eq!(nonce, first, "step {step}");
                assert!(reference.check_work(nonce, bits as usize));
                assert_eq!(native.field(), reference.field());
            }
        }
    }
}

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

/// Run the same random operations on the native sponge and on the gadget.
/// With `bad_nonce`, the nonce of that challenge block is wrong.
fn sponge_run(bad_nonce: Option<usize>) -> (bool, usize, usize) {
    const DOMAIN: &[u8] = b"recursion experiment sponge";
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut native = native::Sponge::new(DOMAIN);
    let mut circuit = Circuit::new(false);
    let mut sponge = Sponge::new(&mut circuit, DOMAIN).unwrap();
    let mut expected: Vec<(Vec<usize>, Vec<u8>)> = Vec::new();
    let mut blocks = 0;
    for step in 0..80 {
        match rng.next() % 6 {
            0 | 1 => {
                let len = [0, 1, 16, 32, 100, 135, 136, 300][(rng.next() % 8) as usize];
                let message = sample_bytes(2000 + step, len);
                native.absorb(&message);
                let wires = circuit.input_bytes(&message).unwrap();
                sponge.absorb(&mut circuit, &wires).unwrap();
            }
            2 => {
                let value = native.field();
                let word = sponge.field(&mut circuit).unwrap();
                let bits = circuit.builder.gf_bits(&word).unwrap();
                expected.push((slots(&circuit, &bits), value.to_le_bytes().to_vec()));
            }
            3 => {
                let len = [1, 32, 64, 136, 200][(rng.next() % 5) as usize];
                let bytes = native.squeeze(len);
                let wires = sponge.squeeze(&mut circuit, len).unwrap();
                expected.push((slots(&circuit, &wires), bytes));
            }
            _ => {
                let work_bits = 1 + (rng.next() % 9) as usize;
                let coordinates = 1 + (rng.next() % 8) as usize;
                let before = native.clone();
                let (nonce, challenges) = native.grind(work_bits, coordinates);
                let bad = bad_nonce == Some(blocks);
                let used = if bad {
                    (1..)
                        .map(|i| nonce ^ i)
                        .find(|&wrong| before.clone().challenge(wrong, work_bits, 1).is_none())
                        .unwrap()
                } else {
                    nonce
                };
                blocks += 1;
                let wires = circuit.input_bytes(&used.to_le_bytes()).unwrap();
                let words = sponge
                    .challenge(&mut circuit, &wires, work_bits, coordinates)
                    .unwrap();
                if bad {
                    break;
                }
                for (word, value) in words.iter().zip(challenges) {
                    let bits = circuit.builder.gf_bits(word).unwrap();
                    expected.push((slots(&circuit, &bits), value.to_le_bytes().to_vec()));
                }
            }
        }
    }
    let permutations = circuit.builder.keccak_count();
    let run = run(circuit);
    if bad_nonce.is_none() {
        for (slots, bytes) in &expected {
            assert_eq!(&native::read_bytes(&run.bits, slots), bytes);
        }
    }
    (run.satisfied, permutations, blocks)
}

#[test]
fn the_sponge_matches_the_native_sponge() {
    let (satisfied, permutations, blocks) = sponge_run(None);
    assert!(satisfied);
    assert!(permutations > 40 && blocks > 10);
}

#[test]
fn a_wrong_nonce_of_a_challenge_block_fails() {
    for bad in [0, 4, 9] {
        let (satisfied, _, blocks) = sponge_run(Some(bad));
        assert_eq!(blocks, bad + 1, "the run has this challenge block");
        assert!(!satisfied, "work check {bad}");
    }
}

#[test]
fn a_challenge_block_after_a_short_absorb_is_one_permutation() {
    let mut native = native::Sponge::new(b"round");
    let mut circuit = Circuit::new(false);
    let mut sponge = Sponge::new(&mut circuit, b"round").unwrap();
    for round in 0..5 {
        let before = circuit.builder.keccak_count();
        // Two field elements, the nonce and the bit count: 41 bytes in one block.
        for i in 0..2 {
            let value = sample(300 + 2 * round + i);
            native.absorb(&value.to_le_bytes());
            let word = circuit.input_word(value).unwrap();
            sponge.absorb_word(&mut circuit, &word).unwrap();
        }
        let (nonce, _) = native.grind(10, 8);
        let wires = circuit.input_bytes(&nonce.to_le_bytes()).unwrap();
        sponge.challenge(&mut circuit, &wires, 10, 8).unwrap();
        assert_eq!(circuit.builder.keccak_count(), before + 1);
    }
    assert!(run(circuit).satisfied);
}

struct Opening {
    row: Vec<u8>,
    salt: Option<[u8; 32]>,
    position: usize,
    siblings: Vec<[u8; 32]>,
    root: [u8; 32],
}

fn opening(seed: u64, leaf_bytes: usize, depth: usize, salted: bool) -> Opening {
    let row = sample_bytes(seed, leaf_bytes);
    let salt: Option<[u8; 32]> =
        salted.then(|| sample_bytes(seed ^ 0xffff, 32).try_into().unwrap());
    let position = (sample(seed) as usize) & ((1 << depth) - 1);
    let siblings: Vec<[u8; 32]> = (0..depth as u64)
        .map(|level| {
            sample_bytes(seed ^ ((level + 1) << 40), 32)
                .try_into()
                .unwrap()
        })
        .collect();
    // The reference: the `sha3` crate with the tag bytes of the gadget.
    let tagged = |tag: u8, parts: &[&[u8]]| -> [u8; 32] {
        let mut hasher = Sha3_256::new();
        Digest::update(&mut hasher, [tag]);
        parts
            .iter()
            .for_each(|part| Digest::update(&mut hasher, part));
        hasher.finalize().into()
    };
    let leaf = match &salt {
        Some(salt) => tagged(gadget::SALTED_LEAF_TAG, &[salt, &row]),
        None => tagged(gadget::LEAF_TAG, &[&row]),
    };
    let root = siblings
        .iter()
        .enumerate()
        .fold(leaf, |hash, (level, sibling)| {
            if (position >> level) & 1 == 0 {
                tagged(gadget::NODE_TAG, &[&hash, sibling])
            } else {
                tagged(gadget::NODE_TAG, &[sibling, &hash])
            }
        });
    assert_eq!(
        native::path_root_with(HashKind::Sha3, leaf, position, &siblings),
        root
    );
    Opening {
        row,
        salt,
        position,
        siblings,
        root,
    }
}

fn merkle_run(mut opening: Opening, change: impl Fn(&mut Opening)) -> (bool, usize) {
    change(&mut opening);
    let mut circuit = Circuit::new(false);
    let row = circuit.input_bytes(&opening.row).unwrap();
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
    merkle::open_row_with(
        HashKind::Sha3,
        &mut circuit,
        &row,
        salt.as_deref(),
        &position,
        &siblings,
        &root,
    )
    .unwrap();
    let permutations = circuit.builder.keccak_count();
    (run(circuit).satisfied, permutations)
}

#[test]
fn a_sha3_merkle_opening_matches_the_sha3_crate() {
    // The two shapes of the default profile, a salted leaf and a small tree.
    for (seed, leaf_bytes, depth, salted) in [
        (1, 256, 17, false),
        (2, 128, 16, false),
        (3, 256, 17, true),
        (4, 64, 3, false),
    ] {
        let (satisfied, permutations) =
            merkle_run(opening(seed, leaf_bytes, depth, salted), |_| ());
        assert!(satisfied);
        let hashed = 1 + leaf_bytes + if salted { 32 } else { 0 };
        assert_eq!(permutations, gadget::sha3_permutations(hashed) + depth);
    }
}

#[test]
fn a_wrong_sha3_merkle_opening_fails() {
    let make = || opening(5, 256, 17, false);
    assert!(merkle_run(make(), |_| ()).0);
    assert!(!merkle_run(make(), |o| o.row[3] ^= 0x10).0);
    assert!(!merkle_run(make(), |o| o.siblings[0][0] ^= 1).0);
    assert!(!merkle_run(make(), |o| o.siblings[16][31] ^= 0x80).0);
    assert!(!merkle_run(make(), |o| o.position ^= 1).0);
    assert!(!merkle_run(make(), |o| o.position ^= 1 << 16).0);
    assert!(!merkle_run(make(), |o| o.root[5] ^= 4).0);
    let salted = || opening(6, 256, 17, true);
    assert!(!merkle_run(salted(), |o| o.salt.as_mut().unwrap()[9] ^= 1).0);
}

/// A sponge round, an index from the sponge, a Merkle opening at that index
/// and a digest: Hinoki proves and verifies the statement.
#[test]
fn a_statement_of_sha3_gadgets_proves_and_a_wrong_witness_does_not() {
    for wrong in [false, true] {
        let domain = b"recursion experiment sha3 proof";
        let message = sample_bytes(600, 100);
        let coefficients = [sample(601), sample(602)];
        let mut native = native::Sponge::new(domain);
        native.absorb(&message);
        coefficients
            .iter()
            .for_each(|value| native.absorb(&value.to_le_bytes()));
        let (nonce, challenges) = native.grind(10, 2);
        let position = (challenges[1] as usize) & 0x7;
        let opened = {
            let mut o = opening(9, 64, 3, false);
            o.position = position;
            let leaf = native::sha3_tagged(gadget::LEAF_TAG, &[&o.row]);
            o.root = native::path_root_with(HashKind::Sha3, leaf, position, &o.siblings);
            o
        };

        let mut circuit = Circuit::new(false);
        let mut public = Public::default();
        let mut sponge = Sponge::new(&mut circuit, domain).unwrap();
        let wires = circuit.input_bytes(&message).unwrap();
        sponge.absorb(&mut circuit, &wires).unwrap();
        for value in coefficients {
            let word = circuit.input_word(value).unwrap();
            sponge.absorb_word(&mut circuit, &word).unwrap();
        }
        let wires = circuit.input_bytes(&nonce.to_le_bytes()).unwrap();
        let words = sponge.challenge(&mut circuit, &wires, 10, 2).unwrap();
        // The first challenge is public. A product row reads it.
        let square = circuit
            .builder
            .gf_mul(&GfLinear::word(&words[0]), &GfLinear::word(&words[0]))
            .unwrap();
        let bits = circuit.builder.gf_bits(&square).unwrap();
        let value = halo2_proofs::plonk::bitz::gf128_mul(challenges[0], challenges[0]);
        public.publish(&mut circuit, &bits, value).unwrap();
        // The low bits of the second challenge are the position.
        let index = circuit.builder.gf_bits(&words[1]).unwrap()[..3].to_vec();
        let row = circuit.input_bytes(&opened.row).unwrap();
        let mut sibling_bytes = opened.siblings.clone();
        if wrong {
            sibling_bytes[1][0] ^= 1;
        }
        let siblings: Vec<_> = sibling_bytes
            .iter()
            .map(|sibling| circuit.input_bytes(sibling).unwrap())
            .collect();
        let root = circuit.input_bytes(&opened.root).unwrap();
        merkle::open_row_with(
            HashKind::Sha3,
            &mut circuit,
            &row,
            None,
            &index,
            &siblings,
            &root,
        )
        .unwrap();
        public
            .publish(
                &mut circuit,
                &root[..128],
                u128::from_le_bytes(opened.root[..16].try_into().unwrap()),
            )
            .unwrap();
        // The SHA3-256 digest of the message is public.
        let message_wires = circuit.input_bytes(&message).unwrap();
        let digest = gadget::sha3_256(&mut circuit, &message_wires).unwrap();
        let expected = reference(&message);
        public
            .publish(
                &mut circuit,
                &digest[128..],
                u128::from_le_bytes(expected[16..].try_into().unwrap()),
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

/// The speed of the two hashes outside a circuit, one thread, for the
/// units of a Merkle tree and of a transcript. Run it with
/// `cargo test --release --test sha3 -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn native_speed_of_blake3_and_sha3() {
    use std::time::Instant;
    let time = |name: &str, len: usize, hash: &dyn Fn(&[u8]) -> u8| {
        let mut message = sample_bytes(len as u64, len.max(1));
        message.truncate(len);
        let rounds = (200_000_000 / (len + 200)).clamp(2_000, 2_000_000);
        let mut best = f64::MAX;
        for _ in 0..5 {
            let start = Instant::now();
            let mut sink = 0u8;
            for i in 0..rounds {
                if len > 0 {
                    message[0] = i as u8;
                }
                sink ^= hash(&message);
            }
            std::hint::black_box(sink);
            best = best.min(start.elapsed().as_secs_f64() * 1e9 / rounds as f64);
        }
        println!(
            "native_speed hash={name} bytes={len} ns={best:.0} ns_per_byte={:.2}",
            best / len.max(1) as f64
        );
    };
    for len in [64, 128, 256, 1024, 65536] {
        time("blake3", len, &|m| blake3::hash(m).as_bytes()[0]);
        time("blake3-derive-key", len, &|m| {
            blake3::derive_key("Halo2 BitZ codeword Merkle node v1", m)[0]
        });
        time("sha3-256 (sha3 crate)", len, &|m| Sha3_256::digest(m)[0]);
        time("sha3-256 (this fork, plain Rust)", len, &|m| {
            native::sha3_256(m)[0]
        });
    }
}
