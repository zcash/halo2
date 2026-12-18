//! Captures of the verifier: what one records, and that recording changes nothing.

use super::*;
use crate::plonk::hinoki::fingerprint::{
    capture, Claims, Stage, TranscriptCapture, TranscriptEvent, VerifierCapture, KEY_FILE_MAGIC,
};

const PROFILE: OpeningProfile<'static> = OpeningProfile {
    ladder: "beep-mask-pallas-compact:6-8",
    row_log: Some(16),
    recursive_k: 3,
    query_grinding: 4,
    final_log: 0,
};

const COLUMN: [Fp; 3] = [Fp::ZERO, Fp::ZERO, Fp::from_raw([3, 0, 0, 0])];

fn proved() -> (HinokiKey, HinokiProof) {
    let key = keygen(&StaticCircuit, b"test circuit", None, PROFILE).unwrap();
    let proof = key
        .prove_circuit_with_binary(&StaticCircuit, &[&COLUMN], &[])
        .unwrap();
    (key, proof)
}

/// The proof with one byte changed so that the verifier rejects it in `stage`. A changed nonce
/// still passes a proof of work now and then, and the run then stops later, so this tries each
/// bit of the byte in turn.
fn rejected(key: &HinokiKey, proof: &HinokiProof, position: usize, stage: Stage) -> HinokiProof {
    (0..8)
        .find_map(|bit| {
            let mut bytes = proof.to_bytes();
            bytes[position] ^= 1 << bit;
            let proof = HinokiProof::from_bytes(key, &bytes)?;
            let capture = key.capture_verifier(&[&COLUMN], &proof);
            (capture.rejected_in() == Some(stage)).then_some(proof)
        })
        .expect("a change that the verifier rejects in this stage")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn capture_records_every_hash_of_an_accepting_run() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    assert!(key.verify(instance, &proof));
    let capture = key.capture_verifier(instance, &proof);
    assert!(capture.accepted);
    capture.assert_recomputes();
    assert_eq!(capture.stages, Stage::ALL);
    assert_eq!(capture.rejected_in(), None);

    // A capture is a function of the key, the public inputs and the proof, and it leaves
    // verification as it was.
    assert!(capture == key.capture_verifier(instance, &proof));
    assert!(key.verify(instance, &proof));

    let domains: Vec<_> = capture
        .transcripts
        .iter()
        .map(|transcript| transcript.domain.as_str())
        .collect();
    assert_eq!(
        domains,
        [
            "Halo2 BitZ circuit proof v1",
            "Halo2 BitZ Akita reduction v1",
            "Halo2 BitZ ring switch v1",
            "Halo2 BEEP opening v1",
            "Halo2 BEEP witness binding v1",
        ]
    );
    // The opening checks its proofs of work, and the circuit proof its own.
    let works = |transcript: &TranscriptCapture| {
        transcript
            .events
            .iter()
            .filter(|event| matches!(event, TranscriptEvent::Work { accepted: true, .. }))
            .count()
    };
    assert!(works(&capture.transcripts[3]) > 0);
    assert!(matches!(
        capture.transcripts[0].events[..],
        [.., TranscriptEvent::Sample { len: 32 }]
    ));
    assert!(capture.transcripts[0]
        .events
        .iter()
        .any(|event| matches!(event, TranscriptEvent::CircuitWork { accepted: true, .. })));

    // Every stage handed its claim on. This circuit has no binary gates and no separated
    // bindings.
    let claims = &capture.claims;
    assert!(claims.pallas.is_some() && claims.bits.is_some());
    assert!(claims.arithmetic.is_some() && claims.batched.is_some());
    // Without a binary claim, batching leaves the arithmetic claim as it is.
    assert!(claims.batched == claims.arithmetic);
    assert!(claims.binary.is_none() && capture.binding_weights.is_none());
    assert!(capture.mixer.is_some());
    let packed = claims.packed.as_ref().unwrap();
    let key = key.capture_key();
    // Each term of a sum claim has a weight for each row and for each column of the grid.
    for claim in [&claims.arithmetic, &claims.batched].into_iter().flatten() {
        assert!(!claim.terms.is_empty());
        for term in &claim.terms {
            assert_eq!(term.rows.len(), 1 << key.log_rows);
            assert_eq!(term.columns.len(), 1 << (key.log_bits - key.log_rows));
        }
    }
    assert_eq!(packed.root[..], proof.to_bytes()[..32]);
    assert_eq!(packed.weights.len(), key.data_words);
    assert!(key.data_words <= key.packed_words && key.packed_words.is_power_of_two());
    // The two reductions absorb the tag of compact proofs of work exactly if the key has them.
    let tag = b"compact opening work v1";
    for reduction in &capture.transcripts[1..3] {
        let tagged = reduction
            .stream
            .windows(tag.len())
            .any(|bytes| bytes == tag);
        assert_eq!(tagged, key.compact_work);
    }
    assert_eq!(claims.levels[0].root, packed.root);
    // BEEP starts with the context that the ring switch sampled last.
    let ring_switch = &capture.transcripts[2];
    assert!(matches!(
        ring_switch.events[..],
        [.., TranscriptEvent::Sample { len: 32 }]
    ));
    assert_eq!(
        ring_switch.stream[ring_switch.stream.len() - 32..],
        packed.context
    );
}

#[test]
fn capture_of_a_rejected_run_ends_at_the_failed_check() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    let honest = key.capture_verifier(instance, &proof);

    // The nonce of the circuit proof follows the root, the mixer seed and the binding values.
    let tampered = rejected(&key, &proof, 96, Stage::CircuitWork);
    let capture = key.capture_verifier(instance, &tampered);
    assert!(!capture.accepted);
    capture.assert_recomputes();
    assert_eq!(capture.rejected_in(), Some(Stage::CircuitWork));
    assert_eq!(capture.transcripts.len(), 1);
    assert!(matches!(
        capture.transcripts[0].events[..],
        [
            ..,
            TranscriptEvent::CircuitWork {
                accepted: false,
                ..
            }
        ]
    ));
    assert!(capture.openings.is_empty() && capture.mixer.is_none());
    assert_eq!(capture.claims, Claims::default());

    // The proof ends with the salts of the rows opened at the last level.
    let last = proof.to_bytes().len() - 1;
    let tampered = rejected(&key, &proof, last, Stage::Opening);
    let capture = key.capture_verifier(instance, &tampered);
    assert!(!capture.accepted);
    capture.assert_recomputes();
    assert_eq!(capture.rejected_in(), Some(Stage::Opening));
    assert_eq!(capture.openings.len(), honest.openings.len());
    assert!(!capture.openings.last().unwrap().accepted);
    // The run is the honest one up to that check. The salts are the last bytes that the
    // opening absorbs, so its transcript is the honest one but for the changed byte.
    assert!(capture.transcripts[..3] == honest.transcripts[..3]);
    assert!(capture.claims == honest.claims);
    let (changed, original) = (&capture.transcripts[3], &honest.transcripts[3]);
    assert!(changed.events == original.events);
    let last = changed.stream.len() - 1;
    assert!(changed.stream[..last] == original.stream[..last]);
    assert_ne!(changed.stream[last], original.stream[last]);

    // Public inputs of a shape that the key does not take are refused before any hashing.
    assert!(!key.accepts_instance(&[]));
    let refused = key.capture_verifier(&[], &proof);
    refused.assert_recomputes();
    assert_eq!(refused.rejected_in(), Some(Stage::Instance));
    assert!(refused.transcripts.is_empty() && refused.claims == Claims::default());
}

/// Each stage starts reading its part of the proof at its offset, so a change there stops the
/// run in that stage: the stages before it see the bytes that they accepted, and the stage
/// that reads the change rejects it, at once or at a later check of its own.
#[test]
fn a_change_at_the_offset_of_a_stage_stops_the_run_there() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    let honest = key.capture_verifier(instance, &proof);
    assert_eq!(proof.stage_offset(&key, Stage::Instance), None);
    assert_eq!(proof.stage_offset(&key, Stage::CircuitWork), Some(96));
    let offsets: Vec<_> = Stage::ALL[1..]
        .iter()
        .map(|&stage| proof.stage_offset(&key, stage).unwrap())
        .collect();
    assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(offsets
        .iter()
        .all(|&offset| offset < proof.to_bytes().len()));
    for (&stage, offset) in Stage::ALL[1..].iter().zip(offsets) {
        let capture = key.capture_verifier(instance, &rejected(&key, &proof, offset, stage));
        capture.assert_recomputes();
        // The run is the honest one before the stage: the claims that the stages before it
        // handed on are the honest ones, and the stage itself hands none on.
        let entered = capture.stages.len();
        assert_eq!(capture.stages, Stage::ALL[..entered]);
        let (claims, expected) = (&capture.claims, &honest.claims);
        assert!(
            claims.pallas
                == expected
                    .pallas
                    .clone()
                    .filter(|_| stage > Stage::PallasReduction)
        );
        assert!(claims.bits == expected.bits.clone().filter(|_| stage > Stage::BitSumcheck));
        assert!(
            claims.arithmetic
                == expected
                    .arithmetic
                    .clone()
                    .filter(|_| stage > Stage::Fp64Reduction)
        );
        assert!(
            claims.packed
                == expected
                    .packed
                    .clone()
                    .filter(|_| stage > Stage::RingSwitch)
        );
    }
}

/// The offset just past BEEP's final message in a proof whose run reached it. After the final
/// message, the proof holds the last level's query nonce, its opened rows without the lane that
/// the final message determines, their siblings and their salts.
fn final_message_end(capture: &VerifierCapture, proof: &[u8]) -> usize {
    let last = capture.openings.last().expect("a Merkle check");
    let rows = last.positions.len();
    proof.len() - 8 - rows * (last.width - 1) * 16 - last.siblings.len() * 32 - rows * 32
}

/// A run can also fail at an equation. At its last level BEEP checks that the inner product of
/// its weights with the final message is its running claim, before any later hash check, so a
/// changed final message fails that equation.
#[test]
fn capture_of_a_run_rejected_by_an_equation() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    let honest = key.capture_verifier(instance, &proof);
    let mut bytes = proof.to_bytes();
    let end = final_message_end(&honest, &bytes);
    bytes[end - 16] ^= 1;
    let tampered = HinokiProof::from_bytes(&key, &bytes).unwrap();
    let capture = key.capture_verifier(instance, &tampered);
    capture.assert_recomputes();
    assert_eq!(capture.rejected_in(), Some(Stage::Opening));
    // Every hash check passed: every proof of work, and the Merkle checks of the levels
    // before the last.
    assert!(capture.transcripts.iter().all(|transcript| !matches!(
        transcript.events.last(),
        Some(TranscriptEvent::Work {
            accepted: false,
            ..
        }) | Some(TranscriptEvent::CircuitWork {
            accepted: false,
            ..
        })
    )));
    assert!(capture.openings.iter().all(|opening| opening.accepted));
    assert_eq!(capture.openings.len() + 1, honest.openings.len());
    assert!(capture.claims.levels.len() + 1 == honest.claims.levels.len());
}

/// The recomputation is what lets an exporter trust a capture, so it must notice a capture
/// that records anything other than what BLAKE3 gives.
#[test]
fn recomputation_notices_a_changed_capture() {
    let (key, proof) = proved();
    let honest = key.capture_verifier(&[&COLUMN], &proof);
    honest.assert_recomputes();
    let refuses = |change: &dyn Fn(&mut VerifierCapture)| {
        let mut capture = honest.clone();
        change(&mut capture);
        std::panic::catch_unwind(|| capture.assert_recomputes()).is_err()
    };
    // An absorbed byte, a sampled byte, and a byte of a frame.
    assert!(refuses(&|capture| capture.transcripts[0].stream[9] ^= 1));
    assert!(refuses(&|capture| *capture.transcripts[0]
        .stream
        .last_mut()
        .unwrap() ^= 1));
    assert!(refuses(&|capture| capture.transcripts[0].stream[0] ^= 1));
    // A missing event, and a missing tail of the stream.
    assert!(refuses(&|capture| capture.transcripts[1]
        .events
        .truncate(3)));
    assert!(refuses(&|capture| capture.transcripts[1]
        .stream
        .truncate(100)));
    // The hash, the input and the decision of a proof of work.
    let work = |capture: &mut VerifierCapture, change: &dyn Fn(&mut TranscriptEvent)| {
        let events = capture.transcripts.iter_mut().flat_map(|t| &mut t.events);
        let mut works = events.filter(|event| matches!(event, TranscriptEvent::Work { .. }));
        change(works.next().expect("a proof of work"));
    };
    assert!(refuses(&|capture| work(capture, &|event| {
        if let TranscriptEvent::Work { hash, .. } = event {
            hash[31] ^= 1;
        }
    })));
    assert!(refuses(&|capture| work(capture, &|event| {
        if let TranscriptEvent::Work { nonce, .. } = event {
            *nonce ^= 1;
        }
    })));
    assert!(refuses(&|capture| work(capture, &|event| {
        if let TranscriptEvent::Work { accepted, .. } = event {
            *accepted = false;
        }
    })));
    // A row, a salt, a node and the decision of a Merkle check.
    assert!(refuses(&|capture| capture.openings[0].rows[0][0] ^= 1));
    assert!(refuses(&|capture| capture.openings[0].salts[0][0] ^= 1));
    assert!(refuses(
        &|capture| capture.openings[0].node_hashes[0].left[0] ^= 1
    ));
    assert!(refuses(&|capture| capture.openings[0].accepted = false));
    // A Merkle check whose hashes each recompute, but which is not the walk from the rows at
    // their positions: two rows exchanged, two nodes out of order, a digest of the proof
    // missing, and a position moved.
    assert!(refuses(&|capture| {
        let opening = &mut capture.openings[0];
        for i in 0..opening.width {
            opening.rows.swap(i, opening.width + i);
        }
        opening.salts.swap(0, 1);
        opening.leaf_hashes.swap(0, 1);
    }));
    assert!(refuses(&|capture| capture.openings[0]
        .node_hashes
        .swap(0, 1)));
    assert!(refuses(&|capture| {
        capture.openings[0].siblings.pop();
    }));
    assert!(refuses(&|capture| {
        let opening = &mut capture.openings[0];
        let last = opening.positions.len() - 1;
        opening.positions[last] ^= 1;
        capture.claims.levels[0].positions[last] ^= 1;
    }));
    // The expanded streams, and a level that does not match its Merkle check.
    assert!(refuses(&|capture| capture
        .mixer
        .as_mut()
        .unwrap()
        .output[0] ^= 1));
    assert!(refuses(&|capture| capture.claims.levels[0].root[0] ^= 1));
    assert!(refuses(
        &|capture| capture.claims.levels[0].positions[0] ^= 1
    ));
    // Stages out of order, a stage missing from an accepted run, and a claim of a stage that
    // the run went on from.
    assert!(refuses(&|capture| capture.stages.swap(1, 2)));
    assert!(refuses(&|capture| {
        capture.stages.pop();
    }));
    assert!(refuses(&|capture| capture.claims.pallas = None));
    // An evaluation of the arithmetic claim that is not the evaluation of its tables.
    assert!(refuses(&|capture| {
        capture.claims.arithmetic.as_mut().unwrap().evaluation[0] ^= 1
    }));
    // A transcript that the verifier already has, and one that it does not have.
    assert!(refuses(&|capture| {
        let again = capture.transcripts[1].clone();
        capture.transcripts.push(again);
    }));
    assert!(refuses(&|capture| capture.transcripts.push(
        TranscriptCapture {
            domain: "Halo2 BitZ some other transcript v1".into(),
            stream: Vec::new(),
            events: Vec::new(),
        }
    )));
}

/// The key file holds what the key's two digests hash, so a model can check a key that it loads
/// against the digests in a fixture.
#[test]
fn key_file_holds_the_inputs_of_both_digests() {
    let (key, _) = proved();
    let file = key.export_key();
    assert!(file == key.export_key());
    let mut rest = file.strip_prefix(KEY_FILE_MAGIC).expect("the magic");
    let mut section = || {
        let (len, tail) = rest.split_at(8);
        let (bytes, tail) = tail.split_at(u64::from_le_bytes(len.try_into().unwrap()) as usize);
        rest = tail;
        bytes
    };
    let (key_input, circuit_input) = (section(), section());
    assert!(rest.is_empty(), "nothing follows the two inputs");
    assert_eq!(
        blake3::derive_key("zcash/halo2-hinoki/key/v1", key_input),
        key.key_digest()
    );
    assert_eq!(
        blake3::derive_key("zcash/halo2-bitz/native-pallas-key/v1", circuit_input),
        key.circuit_digest()
    );
    // The key's input: the domain behind its length, the circuit digest, the grid and the frame.
    let domain = b"test circuit";
    let params = key.capture_key();
    assert_eq!(
        key_input,
        [
            &(domain.len() as u64).to_le_bytes()[..],
            domain,
            &key.circuit_digest(),
            &[params.log_rows as u8, params.log_bits as u8],
            &params.beep_frame,
        ]
        .concat()
    );
}

#[test]
fn a_panic_in_the_verifier_ends_the_session() {
    let panicked = std::panic::catch_unwind(|| capture::record(|| panic!("in the verifier")));
    assert!(panicked.is_err());
    // A new session starts, so the one that panicked is gone.
    assert!(capture::record(|| true).accepted);
}

#[test]
#[should_panic(expected = "already recording")]
fn captures_do_not_nest() {
    capture::record(|| capture::record(|| true).accepted);
}

#[test]
fn lean_fixture_is_deterministic_and_proves_its_mode() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    let bytes = proof.to_bytes();
    let namespace = "PQZcash.Hinoki.Fixtures.Test";
    let fixture = key.dump_hinoki_lean_fixture_honest(namespace, "static", instance, &bytes);
    assert!(fixture == key.dump_hinoki_lean_fixture_honest(namespace, "static", instance, &bytes));
    assert!(fixture.starts_with(
        "-- Auto-generated by halo2 `dump_hinoki_lean_fixture_honest`. Do not edit by hand.\n\
         import PQZcash.Hinoki.Capture\n\nnamespace PQZcash.Hinoki.Fixtures.Test\n"
    ));
    assert!(fixture.ends_with(
        "theorem capture_accepted : capture.accepted = true := rfl\n\n\
         end PQZcash.Hinoki.Fixtures.Test\n"
    ));
    // The fixture names the stages, and the point at which it evaluates the claims' tables.
    assert!(fixture.contains(
        "  stages := [.publicInputs, .circuitWork, .pallasReduction, .bitSumcheck, \
         .fp64Reduction, .ringSwitch, .opening]\n"
    ));
    // The point has a coordinate for each bit of an address in the witness grid, and each sum
    // claim carries the evaluation of its weights there.
    let coordinates = key.capture_key().log_bits;
    let point: Vec<u8> = crate::plonk::hinoki::fingerprint::fixture_point(coordinates)
        .iter()
        .flat_map(|x| x.to_bytes())
        .collect();
    assert!(fixture.contains(&format!("  tablePoint := \"{}\"\n", hex(&point))));
    let arithmetic = key.capture_verifier(instance, &proof).claims.arithmetic;
    assert!(fixture.contains(&format!(
        "      evaluation := \"{}\"\n",
        hex(&arithmetic.unwrap().evaluation)
    )));
    assert!(fixture.contains(&format!(
        ", compactWork := {} }}\n",
        key.capture_key().compact_work
    )));
    // The fixture carries the proof, the public inputs and every byte that was hashed.
    assert!(fixture.contains(&format!("  proof := \"{}\"\n", hex(&bytes))));
    let column: Vec<u8> = COLUMN.iter().flat_map(|value| value.to_repr()).collect();
    assert!(fixture.contains(&format!("  publicInputs := [\"{}\"]\n", hex(&column))));
    let capture = key.capture_verifier(instance, &proof);
    for transcript in &capture.transcripts {
        assert!(fixture.contains(&format!("stream := \"{}\"", hex(&transcript.stream))));
    }
    assert!(fixture.is_ascii());

    let tampered = rejected(&key, &proof, 96, Stage::CircuitWork).to_bytes();
    let fixture = key.dump_hinoki_lean_fixture_rejected(namespace, "static", instance, &tampered);
    assert!(fixture.starts_with(
        "-- Auto-generated by halo2 `dump_hinoki_lean_fixture_rejected`. Do not edit by hand.\n"
    ));
    assert!(fixture.contains("theorem capture_rejected : capture.accepted = false := rfl\n"));
    assert!(fixture.contains("  accepted := false\n"));
}

/// Run an export that must fail fast, and return its panic message.
fn refusal(export: impl FnOnce() -> String) -> String {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(export))
        .expect_err("the export must be refused");
    match panic.downcast::<String>() {
        Ok(message) => *message,
        Err(panic) => panic.downcast::<&str>().unwrap().to_string(),
    }
}

#[test]
fn lean_exporters_fail_fast() {
    let (key, proof) = proved();
    let instance: &[&[Fp]] = &[&COLUMN];
    let bytes = proof.to_bytes();
    let tampered = rejected(&key, &proof, 96, Stage::CircuitWork).to_bytes();
    let namespace = "PQZcash.Hinoki.Fixtures.Test";

    // Each exporter refuses a run of the other kind, so a fixture cannot claim the wrong mode.
    let message =
        refusal(|| key.dump_hinoki_lean_fixture_honest(namespace, "static", instance, &tampered));
    assert!(message.contains("needs a proof that the verifier accepts"));
    let message =
        refusal(|| key.dump_hinoki_lean_fixture_rejected(namespace, "static", instance, &bytes));
    assert!(message.contains("needs a proof that the verifier rejects"));

    // A proof that does not decode never reaches the verifier.
    let message = refusal(|| {
        key.dump_hinoki_lean_fixture_rejected(namespace, "static", instance, &bytes[1..])
    });
    assert!(message.contains("must decode"));

    // Names that would not give a Lean file that compiles.
    for bad in ["", "PQZcash..Test", "PQZcash.1", "A\nend A"] {
        let message =
            refusal(|| key.dump_hinoki_lean_fixture_honest(bad, "static", instance, &bytes));
        assert!(message.contains("lean_namespace"), "{bad:?}");
    }
    for bad in ["", "a b", "a\"b"] {
        let message =
            refusal(|| key.dump_hinoki_lean_fixture_honest(namespace, bad, instance, &bytes));
        assert!(message.contains("circuit_id"), "{bad:?}");
    }

    // A refused export leaves no session behind.
    assert!(key.capture_verifier(instance, &proof).accepted);
}
