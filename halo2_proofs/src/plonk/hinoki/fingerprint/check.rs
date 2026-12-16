//! Recomputing a capture with the `blake3` crate.
//!
//! [`VerifierCapture::assert_recomputes`] hashes the inputs that a capture records and compares
//! the results with the outputs that it records. It follows the capture and not the verifier's
//! code: the frames, the domains and the proof-of-work rules are written out again here. So a
//! capture that passes records hashes that BLAKE3 gives on the recorded inputs, whatever the
//! hooks in the verifier did.

use super::{OpeningCapture, TranscriptCapture, TranscriptEvent, VerifierCapture};

fn take<'a>(rest: &mut &'a [u8], len: usize) -> &'a [u8] {
    let (head, tail) = rest
        .split_at_checked(len)
        .expect("the events account for the whole stream");
    *rest = tail;
    head
}

/// Hash the frame of a message of `len` bytes or of a sample of `len` bytes: a tag, and the
/// length in 8 bytes.
fn frame(hasher: &mut blake3::Hasher, rest: &mut &[u8], tag: u8, len: usize) {
    let frame = take(rest, 9);
    assert_eq!(frame[0], tag, "the tag of a frame");
    assert_eq!(
        frame[1..],
        (len as u64).to_le_bytes(),
        "the length of a frame"
    );
    hasher.update(frame);
}

/// Sample `len` bytes: the hasher gives the next bytes of the stream, and takes them back.
fn sample<'a>(hasher: &mut blake3::Hasher, rest: &mut &'a [u8], len: usize) -> &'a [u8] {
    frame(hasher, rest, 1, len);
    let mut expected = vec![0; len];
    hasher.finalize_xof().fill(&mut expected);
    let sampled = take(rest, len);
    assert_eq!(sampled, expected, "sampled bytes");
    hasher.update(sampled);
    sampled
}

fn absorb(hasher: &mut blake3::Hasher, rest: &mut &[u8], len: usize) {
    frame(hasher, rest, 0, len);
    hasher.update(take(rest, len));
}

impl TranscriptCapture {
    /// Recompute the transcript from its stream and its events: every sample, every
    /// proof-of-work hash and every decision.
    fn assert_recomputes(&self) {
        let mut hasher = blake3::Hasher::new_derive_key(&self.domain);
        let mut rest = &self.stream[..];
        let mut events = self.events.iter().peekable();
        while let Some(event) = events.next() {
            let accepted = match event {
                &TranscriptEvent::Absorb { len } => {
                    absorb(&mut hasher, &mut rest, len);
                    continue;
                }
                &TranscriptEvent::Sample { len } => {
                    sample(&mut hasher, &mut rest, len);
                    continue;
                }
                TranscriptEvent::Work {
                    bits,
                    nonce,
                    input,
                    hash,
                    accepted,
                } => {
                    let digest = hasher.finalize();
                    let expected = [
                        &digest.as_bytes()[..],
                        &bits.to_le_bytes(),
                        &nonce.to_le_bytes(),
                    ]
                    .concat();
                    assert_eq!(input, &expected, "the input of a proof of work");
                    let work = blake3::derive_key("Halo2 BitZ opening proof of work v1", input);
                    assert_eq!(hash, &work, "the hash of a proof of work");
                    let zeros = u64::from_le_bytes(hash[..8].try_into().unwrap()).leading_zeros();
                    assert_eq!(*accepted, zeros >= *bits, "the decision of a proof of work");
                    *accepted
                }
                TranscriptEvent::CircuitWork {
                    nonce,
                    input,
                    hash,
                    accepted,
                } => {
                    let seed = sample(&mut hasher, &mut rest, 32);
                    let expected = [seed, &nonce.to_le_bytes()].concat();
                    assert_eq!(input, &expected, "the input of a proof of work");
                    let work = blake3::derive_key("zcash/halo2-blake3-bitz/work/v1", input);
                    assert_eq!(hash, &work, "the hash of a proof of work");
                    let zeros = u32::from_le_bytes(hash[..4].try_into().unwrap()).leading_zeros();
                    assert_eq!(*accepted, zeros >= 10, "the decision of a proof of work");
                    *accepted
                }
            };
            if accepted {
                // An accepted check absorbs its nonce.
                absorb(&mut hasher, &mut rest, 8);
            } else {
                assert!(
                    events.peek().is_none(),
                    "a rejected proof of work ends its transcript"
                );
            }
        }
        assert!(rest.is_empty(), "the events account for the whole stream");
    }
}

impl OpeningCapture {
    /// Recompute the hashes of the Merkle check from the rows, salts and nodes that it recorded.
    fn assert_recomputes(&self) {
        assert_eq!(self.rows.len(), self.width * self.positions.len());
        assert_eq!(self.salts.len(), self.positions.len());
        assert_eq!(self.leaf_hashes.len(), self.positions.len());
        let rows = self.rows.chunks_exact(self.width.max(1));
        for ((row, salt), leaf) in rows.zip(&self.salts).zip(&self.leaf_hashes) {
            let mut hasher =
                blake3::Hasher::new_derive_key("Halo2 BitZ salted codeword Merkle leaf v1");
            hasher.update(salt);
            hasher.update(row.as_flattened());
            assert_eq!(hasher.finalize().as_bytes(), leaf, "the hash of a leaf");
        }
        for node in &self.node_hashes {
            let children = [node.left, node.right].concat();
            let parent = blake3::derive_key("Halo2 BitZ codeword Merkle node v1", &children);
            assert_eq!(node.parent, parent, "the hash of a node");
        }
        // Every hash but the last goes into a later node, and the check compares the last one
        // with the root.
        let root = self.node_hashes.last().map(|node| node.parent);
        assert_eq!(
            self.accepted,
            root == Some(self.root),
            "the decision of a Merkle check"
        );
    }
}

impl VerifierCapture {
    /// Recompute every hash that this capture records with the `blake3` crate, from the inputs
    /// that the capture records for it, and check that the parts of the capture agree with each
    /// other. Panics at the first difference.
    ///
    /// The exporters call this before they render a capture, so a fixture exists only for a
    /// capture that passes.
    pub fn assert_recomputes(&self) {
        for transcript in &self.transcripts {
            transcript.assert_recomputes();
        }
        for opening in &self.openings {
            opening.assert_recomputes();
        }
        if let Some(weights) = &self.binding_weights {
            let mut expected = vec![0; weights.output.len()];
            blake3::Hasher::new_keyed(&weights.seed)
                .finalize_xof()
                .fill(&mut expected);
            assert_eq!(
                weights.output, expected,
                "the stream of the binding weights"
            );
        }
        if let Some(mixer) = &self.mixer {
            let mut expected = vec![0; mixer.output.len()];
            blake3::Hasher::new_derive_key("Halo2 BEEP compact mixer v1")
                .update(&mixer.seed)
                .finalize_xof()
                .fill(&mut expected);
            assert_eq!(mixer.output, expected, "the stream of the mask mixer");
        }
        // A level's claim comes before its Merkle check, which is against the level's root and
        // at its positions. Only the last check of a run can have failed.
        let levels = &self.claims.levels;
        assert!(self.openings.len() <= levels.len());
        for (level, opening) in levels.iter().zip(&self.openings) {
            assert_eq!(level.root, opening.root);
            assert_eq!(level.positions, opening.positions);
        }
        let failed = self.openings.iter().position(|opening| !opening.accepted);
        assert!(failed.is_none_or(|failed| failed + 1 == self.openings.len()));
        if self.accepted {
            assert!(failed.is_none() && self.openings.len() == levels.len());
        }
    }
}
