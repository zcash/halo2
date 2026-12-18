//! The recording session behind [`HinokiKey::capture_verifier`], and the hooks that the
//! verifier calls into it.
//!
//! A session lives in a thread-local for the duration of one verifier run. Every hook returns
//! at once when no session is recording, and a hook whose record costs a hash or an allocation
//! takes it as a closure that only a session calls. So proving and ordinary verification do no
//! work for a capture even with the feature enabled. The verifier drives its transcripts and
//! Merkle checks on the calling thread, so a thread-local sees all of them.
//!
//! [`HinokiKey::capture_verifier`]: crate::plonk::hinoki::HinokiKey::capture_verifier

use std::cell::RefCell;

use super::{
    Claims, ExpansionCapture, NodeHash, OpeningCapture, Stage, TranscriptCapture, TranscriptEvent,
    VerifierCapture,
};

#[derive(Default)]
struct Session {
    capture: VerifierCapture,
    /// Interface events are not recorded while this is positive. The bytes still are.
    quiet: usize,
    /// The node hashes of the Merkle check in progress.
    nodes: Option<Vec<NodeHash>>,
    /// The seed of the circuit proof of work in progress.
    seed: Option<[u8; 32]>,
    /// Whether the binding weights have been read once, so that a later expansion of the same
    /// stream is not recorded again.
    weights_read: bool,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Run `record` on the session, if one is recording.
///
/// Making a record can run code of the verifier, which calls hooks while the session is in use:
/// the evaluation of a sum claim reads the binding weights again. Those calls belong to the
/// record and not to the run, so they find no session and record nothing.
fn with<R>(record: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.with(|session| session.try_borrow_mut().ok()?.as_mut().map(record))
}

/// Ends the session on drop, so a panic in the verifier cannot leave one recording.
struct Recording;

impl Drop for Recording {
    fn drop(&mut self) {
        SESSION.with(|session| session.borrow_mut().take());
    }
}

/// Run the verifier under a new session and return what it recorded.
///
/// Sessions do not nest: a capture started while another is recording on this thread panics.
pub(in crate::plonk::hinoki) fn record(verify: impl FnOnce() -> bool) -> VerifierCapture {
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        assert!(session.is_none(), "a Hinoki capture is already recording");
        *session = Some(Session::default());
    });
    let recording = Recording;
    let accepted = verify();
    let mut capture = SESSION
        .with(|session| session.borrow_mut().take())
        .expect("the session outlives the verifier run")
        .capture;
    drop(recording);
    capture.accepted = accepted;
    capture
}

/// The verifier enters a stage.
pub(in crate::plonk::hinoki) fn stage(stage: Stage) {
    with(|session| session.capture.stages.push(stage));
}

/// Register a transcript, and return the handle that its later hooks pass back.
pub(in crate::plonk::hinoki) fn transcript(domain: &str) -> Option<usize> {
    with(|session| {
        session.capture.transcripts.push(TranscriptCapture {
            domain: domain.into(),
            stream: Vec::new(),
            events: Vec::new(),
        });
        session.capture.transcripts.len() - 1
    })
}

/// Bytes that a transcript feeds to its hasher.
pub(in crate::plonk::hinoki) fn feed(transcript: Option<usize>, bytes: &[u8]) {
    let Some(id) = transcript else { return };
    with(|session| {
        session.capture.transcripts[id]
            .stream
            .extend_from_slice(bytes)
    });
}

/// Record an event of a transcript, unless a compound operation is keeping its events out.
fn event(transcript: Option<usize>, event: impl FnOnce() -> TranscriptEvent) {
    let Some(id) = transcript else { return };
    with(|session| {
        if session.quiet == 0 {
            session.capture.transcripts[id].events.push(event());
        }
    });
}

/// A message of `len` bytes is about to be absorbed.
pub(in crate::plonk::hinoki) fn absorb(transcript: Option<usize>, len: usize) {
    event(transcript, || TranscriptEvent::Absorb { len });
}

/// `len` bytes are about to be sampled.
pub(in crate::plonk::hinoki) fn sample(transcript: Option<usize>, len: usize) {
    event(transcript, || TranscriptEvent::Sample { len });
}

/// Keeps the interface events of a compound operation out of the record while it is alive.
/// The operation records one event of its own instead.
pub(in crate::plonk::hinoki) struct Quiet(());

impl Drop for Quiet {
    fn drop(&mut self) {
        with(|session| session.quiet -= 1);
    }
}

fn quiet() -> Quiet {
    with(|session| session.quiet += 1);
    Quiet(())
}

/// A proof-of-work check of the reduction, the ring switch or the opening. The nonce that an
/// accepted check absorbs is part of this event. `hash` gives the work hash, which the check
/// itself does not keep.
pub(in crate::plonk::hinoki) fn work(
    transcript: Option<usize>,
    bits: u32,
    nonce: u64,
    digest: &[u8; 32],
    hash: impl FnOnce() -> [u8; 32],
    accepted: bool,
) -> Quiet {
    event(transcript, || TranscriptEvent::Work {
        bits,
        nonce,
        input: [&digest[..], &bits.to_le_bytes(), &nonce.to_le_bytes()].concat(),
        hash: hash(),
        accepted,
    });
    quiet()
}

/// The start of a proof-of-work check of the circuit proof. Its sample and the nonce that an
/// accepted check absorbs are part of the event that [`circuit_work`] records.
pub(in crate::plonk::hinoki) fn circuit_work_begin() -> Quiet {
    quiet()
}

/// The seed that a proof-of-work check of the circuit proof sampled.
pub(in crate::plonk::hinoki) fn circuit_work_seed(seed: &[u8; 32]) {
    with(|session| session.seed = Some(*seed));
}

/// The outcome of the proof-of-work check that [`circuit_work_begin`] opened. `hash` gives the
/// work hash, which the check itself does not keep.
pub(in crate::plonk::hinoki) fn circuit_work(
    transcript: Option<usize>,
    nonce: u64,
    hash: impl FnOnce() -> [u8; 32],
    accepted: bool,
) {
    let Some(id) = transcript else { return };
    with(|session| {
        let seed = session.seed.take().unwrap_or_default();
        session.capture.transcripts[id]
            .events
            .push(TranscriptEvent::CircuitWork {
                nonce,
                input: [&seed[..], &nonce.to_le_bytes()].concat(),
                hash: hash(),
                accepted,
            });
    });
}

/// The start of a Merkle check. Node hashes are recorded until [`opening`] closes it.
pub(in crate::plonk::hinoki) fn opening_begin() {
    with(|session| session.nodes = Some(Vec::new()));
}

/// One hash of two children during a Merkle check.
pub(in crate::plonk::hinoki) fn node_hash(left: &[u8; 32], right: &[u8; 32], parent: &[u8; 32]) {
    with(|session| {
        if let Some(nodes) = &mut session.nodes {
            nodes.push(NodeHash {
                left: *left,
                right: *right,
                parent: *parent,
            });
        }
    });
}

/// The Merkle check that [`opening_begin`] opened. `read` gives everything that the check
/// read, and the node hashes recorded since then complete it.
pub(in crate::plonk::hinoki) fn opening(read: impl FnOnce() -> OpeningCapture) {
    with(|session| {
        let mut opening = read();
        opening.node_hashes = session.nodes.take().unwrap_or_default();
        session.capture.openings.push(opening);
    });
}

/// The seed of the keyed stream that gives the binding weights.
pub(in crate::plonk::hinoki) fn binding_seed(seed: &[u8; 32]) {
    with(|session| {
        session.capture.binding_weights = Some(ExpansionCapture {
            seed: *seed,
            output: Vec::new(),
        });
    });
}

/// The bytes of one binding weight, as read from the keyed stream. The verifier expands the
/// stream for the target of the binary claim and again when it evaluates the weights, and only
/// the first expansion is recorded: [`binding_weights_end`] closes it.
pub(in crate::plonk::hinoki) fn binding_weight(bytes: &[u8]) {
    with(|session| {
        if session.weights_read {
            return;
        }
        if let Some(weights) = &mut session.capture.binding_weights {
            weights.output.extend_from_slice(bytes);
        }
    });
}

/// The end of one expansion of the binding weights.
pub(in crate::plonk::hinoki) fn binding_weights_end() {
    with(|session| session.weights_read = true);
}

/// The seed of the stream that gives the mask mixer.
pub(in crate::plonk::hinoki) fn mixer_seed(seed: &[u8; 32]) {
    with(|session| {
        session.capture.mixer = Some(ExpansionCapture {
            seed: *seed,
            output: Vec::new(),
        });
    });
}

/// Bytes read from the mixer's stream.
pub(in crate::plonk::hinoki) fn mixer_bytes(bytes: &[u8]) {
    with(|session| {
        if let Some(mixer) = &mut session.capture.mixer {
            mixer.output.extend_from_slice(bytes);
        }
    });
}

/// Record a claim that one stage hands to the next.
pub(in crate::plonk::hinoki) fn claim(record: impl FnOnce(&mut Claims)) {
    with(|session| record(&mut session.capture.claims));
}
