//! Rendering a capture as a Lean fixture (dev/test tooling).
//!
//! [`HinokiKey::dump_hinoki_lean_fixture_honest`] emits a Lean file that defines one term,
//! `capture`, of the type `PQZcash.Hinoki.Capture` of the PQZcash formalization, and proves the
//! mode of the fixture from it. The file holds data only. What the Lean model is checked
//! against, and how, is written by hand on the Lean side, so the exporter needs to know the
//! shape of `Capture` and nothing about the model.
//!
//! Bytes are emitted as lowercase hexadecimal strings, and field elements in the encodings of
//! the proof: 32 little-endian bytes for the Pallas base field, 16 for the 128-bit field and
//! for the extension of the fp64 field.
//!
//! Two parts of a capture are left out because the fixture already determines them. The weights
//! of the packed claim are the last weights that the BEEP transcript absorbs, which the exporter
//! checks before it leaves them out. And a stream that BLAKE3 expands from a seed is a function
//! of the seed, so the fixture carries its seed, its length and its first bytes.
//!
//! Two exporters share one emission path. The honest exporter fails unless the verifier
//! accepted, and its fixture proves `capture.accepted = true`.
//! [`HinokiKey::dump_hinoki_lean_fixture_rejected`] is its sibling for a proof that decodes and
//! that the verifier rejects. Hinoki's verifier stops at the first check that fails, so such a
//! capture ends there, and its fixture proves `capture.accepted = false`. Either way the
//! fixture proves its own mode instead of asserting it in a header comment.

use std::fmt::Write;

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::{
    Claims, ExpansionCapture, KeyCapture, OpeningCapture, SumClaim, TranscriptCapture,
    TranscriptEvent, VerifierCapture,
};
use crate::plonk::hinoki::{HinokiKey, HinokiProof};

/// Which run the fixture records. The match in `render` is exhaustive, so a new mode fails to
/// compile until its check, its theorem and its header are chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FixtureMode {
    /// The verifier accepted.
    Honest,
    /// The proof decoded and the verifier rejected it.
    Rejected,
}

impl HinokiKey {
    /// Emit the Lean fixture for one accepting run of the verifier (see the module docs).
    ///
    /// `proof_bytes` is the proof as the verifier reads it and `instance` its public inputs.
    /// The exporter decodes the proof with this key, runs [`Self::capture_verifier`] on it, and
    /// renders the capture into `lean_namespace`. It fails fast unless the proof decodes, encodes
    /// back to exactly `proof_bytes`, and is accepted, and unless the capture passes
    /// [`VerifierCapture::assert_recomputes`].
    pub fn dump_hinoki_lean_fixture_honest(
        &self,
        lean_namespace: &str,
        circuit_id: &str,
        instance: &[&[Fp]],
        proof_bytes: &[u8],
    ) -> String {
        self.dump_hinoki_lean_fixture(
            FixtureMode::Honest,
            lean_namespace,
            circuit_id,
            instance,
            proof_bytes,
        )
    }

    /// Emit the Lean fixture for one rejecting run of the verifier (see the module docs).
    ///
    /// As [`Self::dump_hinoki_lean_fixture_honest`], except that the export fails fast if the
    /// verifier accepts. The proof must still decode: a proof that the decoder refuses never
    /// reaches the verifier, so there is no run to record.
    pub fn dump_hinoki_lean_fixture_rejected(
        &self,
        lean_namespace: &str,
        circuit_id: &str,
        instance: &[&[Fp]],
        proof_bytes: &[u8],
    ) -> String {
        self.dump_hinoki_lean_fixture(
            FixtureMode::Rejected,
            lean_namespace,
            circuit_id,
            instance,
            proof_bytes,
        )
    }

    fn dump_hinoki_lean_fixture(
        &self,
        mode: FixtureMode,
        lean_namespace: &str,
        circuit_id: &str,
        instance: &[&[Fp]],
        proof_bytes: &[u8],
    ) -> String {
        // `lean_namespace` is spliced into `namespace`/`end`, and `circuit_id` into a Lean string
        // literal. Check both here, in release builds too: this runs once for each export, and a
        // malformed name gives a fixture that does not compile.
        assert!(
            lean_namespace.split('.').all(is_lean_ident),
            "lean_namespace must be a dot-separated path of ASCII Lean identifiers: \
             {lean_namespace:?}"
        );
        assert!(
            !circuit_id.is_empty()
                && circuit_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "circuit_id must be a plain ASCII slug: {circuit_id:?}"
        );
        let proof = HinokiProof::from_bytes(self, proof_bytes)
            .expect("the proof bytes must decode with this key");
        assert_eq!(
            proof.to_bytes(),
            proof_bytes,
            "the proof must encode back to the bytes that were given"
        );
        let capture = self.capture_verifier(instance, &proof);
        match mode {
            FixtureMode::Honest => assert!(
                capture.accepted,
                "the honest exporter needs a proof that the verifier accepts"
            ),
            FixtureMode::Rejected => assert!(
                !capture.accepted,
                "the rejected exporter needs a proof that the verifier rejects"
            ),
        }
        // The hashes that the capture records must be the ones that BLAKE3 gives on the inputs
        // that it records, and its events must account for every byte of its streams.
        capture.assert_recomputes();
        // The fixture leaves the weights of the packed claim out, because they are the last
        // weights that the BEEP transcript absorbs. Check that here.
        let key = self.capture_key();
        if let Some(packed) = &capture.claims.packed {
            assert_eq!(packed.weights.len(), key.data_words);
            let beep = capture
                .transcripts
                .iter()
                .find(|transcript| transcript.domain == BEEP_DOMAIN);
            if let Some(absorbed) = beep.and_then(|beep| absorbed_weights(beep, key.packed_words)) {
                assert_eq!(
                    absorbed[key.packed_words - key.data_words..],
                    packed.weights[..],
                    "the packed claim's weights must be the last ones that BEEP absorbs"
                );
            }
        }
        render(
            mode,
            lean_namespace,
            circuit_id,
            &key,
            instance,
            proof_bytes,
            &capture,
        )
    }
}

/// A conservative ASCII subset of Lean identifiers: a letter or underscore, then letters,
/// digits and underscores.
fn is_lean_ident(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 15)] as char);
    }
    out
}

fn hex_all<const N: usize>(values: &[[u8; N]]) -> String {
    hex(values.as_flattened())
}

fn list<T: ToString>(values: &[T]) -> String {
    let values: Vec<_> = values.iter().map(T::to_string).collect();
    format!("[{}]", values.join(", "))
}

impl TranscriptCapture {
    /// The events as Lean terms. A run of messages of one length becomes one `absorbs`.
    fn lean_events(&self) -> String {
        let mut terms = Vec::new();
        let mut events = self.events.iter().peekable();
        while let Some(event) = events.next() {
            terms.push(match event {
                &TranscriptEvent::Absorb { len } => {
                    let mut count = 1;
                    while events.next_if_eq(&event).is_some() {
                        count += 1;
                    }
                    if count == 1 {
                        format!(".absorb {len}")
                    } else {
                        format!(".absorbs {len} {count}")
                    }
                }
                TranscriptEvent::Sample { len } => format!(".sample {len}"),
                TranscriptEvent::Work {
                    bits,
                    nonce,
                    input,
                    hash,
                    accepted,
                } => format!(
                    ".work {bits} {nonce} \"{}\" \"{}\" {accepted}",
                    hex(input),
                    hex(hash)
                ),
                TranscriptEvent::CircuitWork {
                    nonce,
                    input,
                    hash,
                    accepted,
                } => format!(
                    ".circuitWork {nonce} \"{}\" \"{}\" {accepted}",
                    hex(input),
                    hex(hash)
                ),
            });
        }
        format!("[{}]", terms.join(", "))
    }
}

fn lean_opening(opening: &OpeningCapture) -> String {
    let nodes: Vec<u8> = opening
        .node_hashes
        .iter()
        .flat_map(|node| [node.left, node.right, node.parent].concat())
        .collect();
    format!(
        "{{ root := \"{}\", leaves := {}, width := {}, positions := {}, rows := \"{}\", \
         salts := \"{}\", leafHashes := \"{}\", siblings := \"{}\", nodeHashes := \"{}\", \
         accepted := {} }}",
        hex(&opening.root),
        opening.leaves,
        opening.width,
        list(&opening.positions),
        hex_all(&opening.rows),
        hex_all(&opening.salts),
        hex_all(&opening.leaf_hashes),
        hex_all(&opening.siblings),
        hex(&nodes),
        opening.accepted,
    )
}

fn lean_option<T>(value: &Option<T>, render: impl FnOnce(&T) -> String) -> String {
    match value {
        Some(value) => format!("some {}", render(value)),
        None => "none".into(),
    }
}

/// The number of bytes of an expanded stream that a fixture carries.
const EXPANSION_START: usize = 256;

fn lean_expansion(expansion: &ExpansionCapture) -> String {
    let start = &expansion.output[..expansion.output.len().min(EXPANSION_START)];
    format!(
        "{{ seed := \"{}\", length := {}, start := \"{}\" }}",
        hex(&expansion.seed),
        expansion.output.len(),
        hex(start)
    )
}

/// The domain of the BEEP transcript.
const BEEP_DOMAIN: &str = "Halo2 BEEP opening v1";

/// The weights that the BEEP transcript absorbs after its header: one for each word of the
/// committed message. `None` if the transcript did not get that far.
fn absorbed_weights(transcript: &TranscriptCapture, words: usize) -> Option<Vec<[u8; 16]>> {
    // The header is the root, the frame, the number of data words, the mixer seed, the binding
    // values and the context. Each message is framed by a tag byte and an 8-byte length.
    let header: usize = [32, 6, 8, 32, 32, 32].iter().map(|len| len + 9).sum();
    let weights = transcript.stream.get(header..header + 25 * words)?;
    Some(
        weights
            .chunks_exact(25)
            .map(|message| message[9..].try_into().unwrap())
            .collect(),
    )
}

fn lean_sum_claim(claim: &SumClaim) -> String {
    format!(
        "{{ target := \"{}\", terms := {}, maskWeights := \"{}\" }}",
        hex(&claim.target),
        claim.terms,
        hex_all(&claim.mask_weights)
    )
}

fn lean_claims(claims: &Claims) -> String {
    let levels: Vec<_> = claims
        .levels
        .iter()
        .map(|level| {
            format!(
                "{{ root := \"{}\", foldPoint := \"{}\", claim := \"{}\", positions := {} }}",
                hex(&level.root),
                hex_all(&level.fold_point),
                hex(&level.claim),
                list(&level.positions)
            )
        })
        .collect();
    format!(
        "{{\n    pallas := {}\n    bits := {}\n    arithmetic := {}\n    binary := {}\n    \
         batched := {}\n    packed := {}\n    levels := [{}] }}",
        lean_option(&claims.pallas, |claim| format!(
            "{{ announced := \"{}\", weights := \"{}\" }}",
            hex(&claim.announced),
            hex_all(&claim.weights)
        )),
        lean_option(&claims.bits, |claim| format!(
            "{{ point := \"{}\", weight := \"{}\", value := \"{}\", roundWeights := \"{}\", \
             bridgeWeights := \"{}\" }}",
            hex_all(&claim.point),
            hex(&claim.weight),
            hex(&claim.value),
            hex_all(&claim.round_weights),
            hex_all(&claim.bridge_weights)
        )),
        lean_option(&claims.arithmetic, lean_sum_claim),
        lean_option(&claims.binary, lean_sum_claim),
        lean_option(&claims.batched, lean_sum_claim),
        lean_option(&claims.packed, |claim| format!(
            "{{ root := \"{}\", context := \"{}\", weights := {}, target := \"{}\" }}",
            hex(&claim.root),
            hex(&claim.context),
            claim.weights.len(),
            hex(&claim.target)
        )),
        levels.join(", "),
    )
}

fn render(
    mode: FixtureMode,
    lean_namespace: &str,
    circuit_id: &str,
    key: &KeyCapture,
    instance: &[&[Fp]],
    proof_bytes: &[u8],
    capture: &VerifierCapture,
) -> String {
    let mut out = String::new();
    // The first line is the header that marks a generated fixture. Consumers match it exactly.
    out.push_str(match mode {
        FixtureMode::Honest => {
            "-- Auto-generated by halo2 `dump_hinoki_lean_fixture_honest`. Do not edit by hand.\n"
        }
        FixtureMode::Rejected => {
            "-- Auto-generated by halo2 `dump_hinoki_lean_fixture_rejected`. Do not edit by hand.\n"
        }
    });
    out.push_str("import PQZcash.Hinoki.Capture\n\n");
    writeln!(out, "namespace {lean_namespace}\n").unwrap();
    out.push_str("open PQZcash.Hinoki\n\n");
    out.push_str(match mode {
        FixtureMode::Honest => "/-- One run of the Rust verifier on a proof that it accepts. -/\n",
        FixtureMode::Rejected => {
            "/-- One run of the Rust verifier on a proof that it rejects. The run ends at the \
             check that failed. -/\n"
        }
    });
    out.push_str("def capture : Capture where\n");
    writeln!(out, "  circuitId := \"{circuit_id}\"").unwrap();
    writeln!(out, "  accepted := {}", capture.accepted).unwrap();
    writeln!(
        out,
        "  key := {{ domain := \"{}\", circuitDigest := \"{}\", keyDigest := \"{}\", \
         logRows := {}, logBits := {}, beepFrame := \"{}\", packedWords := {}, dataWords := {} }}",
        hex(&key.domain),
        hex(&key.circuit_digest),
        hex(&key.key_digest),
        key.log_rows,
        key.log_bits,
        hex(&key.beep_frame),
        key.packed_words,
        key.data_words
    )
    .unwrap();
    let columns: Vec<_> = instance
        .iter()
        .map(|column| {
            let bytes: Vec<u8> = column.iter().flat_map(|value| value.to_repr()).collect();
            format!("\"{}\"", hex(&bytes))
        })
        .collect();
    writeln!(out, "  publicInputs := [{}]", columns.join(", ")).unwrap();
    writeln!(out, "  proof := \"{}\"", hex(proof_bytes)).unwrap();
    out.push_str("  transcripts := [");
    for (i, transcript) in capture.transcripts.iter().enumerate() {
        assert!(
            transcript
                .domain
                .bytes()
                .all(|b| b == b' ' || b.is_ascii_graphic() && b != b'"' && b != b'\\'),
            "a transcript domain must be plain ASCII: {:?}",
            transcript.domain
        );
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        write!(
            out,
            "    {{ domain := \"{}\"\n      stream := \"{}\"\n      events := {} }}",
            transcript.domain,
            hex(&transcript.stream),
            transcript.lean_events()
        )
        .unwrap();
    }
    out.push_str("]\n  openings := [");
    for (i, opening) in capture.openings.iter().enumerate() {
        out.push_str(if i == 0 { "\n    " } else { ",\n    " });
        out.push_str(&lean_opening(opening));
    }
    out.push_str("]\n");
    writeln!(
        out,
        "  bindingWeights := {}",
        lean_option(&capture.binding_weights, lean_expansion)
    )
    .unwrap();
    writeln!(
        out,
        "  mixer := {}",
        lean_option(&capture.mixer, lean_expansion)
    )
    .unwrap();
    writeln!(out, "  claims := {}", lean_claims(&capture.claims)).unwrap();
    out.push('\n');
    out.push_str(match mode {
        FixtureMode::Honest => {
            "/-- The Rust verifier accepted this run. -/\n\
             theorem capture_accepted : capture.accepted = true := rfl\n"
        }
        FixtureMode::Rejected => {
            "/-- The Rust verifier rejected this run. -/\n\
             theorem capture_rejected : capture.accepted = false := rfl\n"
        }
    });
    writeln!(out, "\nend {lean_namespace}").unwrap();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(accepted: bool) -> TranscriptEvent {
        TranscriptEvent::Work {
            bits: 3,
            nonce: 7,
            input: vec![0xab; 2],
            hash: [0x0f; 32],
            accepted,
        }
    }

    #[test]
    fn events_are_run_length_encoded() {
        let absorb = |len| TranscriptEvent::Absorb { len };
        let transcript = TranscriptCapture {
            domain: "test".into(),
            stream: Vec::new(),
            events: vec![
                absorb(4),
                absorb(4),
                absorb(2),
                TranscriptEvent::Sample { len: 8 },
                absorb(4),
                work(true),
                TranscriptEvent::CircuitWork {
                    nonce: 9,
                    input: vec![1],
                    hash: [2; 32],
                    accepted: false,
                },
            ],
        };
        assert_eq!(
            transcript.lean_events(),
            format!(
                "[.absorbs 4 2, .absorb 2, .sample 8, .absorb 4, .work 3 7 \"abab\" \"{}\" true, \
                 .circuitWork 9 \"01\" \"{}\" false]",
                "0f".repeat(32),
                "02".repeat(32)
            )
        );
    }

    #[test]
    fn absorbed_weights_follow_the_header() {
        let mut stream = vec![0; 196];
        for weight in 0..3u8 {
            stream.push(0);
            stream.extend_from_slice(&16u64.to_le_bytes());
            stream.extend_from_slice(&[weight; 16]);
        }
        let transcript = TranscriptCapture {
            domain: BEEP_DOMAIN.into(),
            stream,
            events: Vec::new(),
        };
        assert_eq!(
            absorbed_weights(&transcript, 3),
            Some(vec![[0; 16], [1; 16], [2; 16]])
        );
        // A run that stopped before the last weight has none to compare.
        assert_eq!(absorbed_weights(&transcript, 4), None);
    }

    #[test]
    fn names_are_checked() {
        assert!("PQZcash.Hinoki.Fixtures.Test".split('.').all(is_lean_ident));
        for bad in ["", "A..B", "A.1B", "A.B c", "A.B\nend"] {
            assert!(!bad.split('.').all(is_lean_ident), "{bad:?}");
        }
    }
}
