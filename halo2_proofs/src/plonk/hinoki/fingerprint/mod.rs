//! Capture-only tooling for exporting one run of the Hinoki verifier.
//!
//! [`HinokiKey::capture_verifier`] runs [`HinokiKey::verify`] and records what the verifier did:
//! every byte that each transcript hashed and every challenge it read back, the proof-of-work
//! and Merkle checks, the streams that BLAKE3 expanded for it, and the claims that each stage
//! handed to the next. The last of those claims is the packed claim that BEEP opens. It plays
//! the part that the assembled MSM plays for the IPA verifier: one linear claim about the
//! commitment that the whole proof reduces to.
//!
//! [`HinokiKey::dump_hinoki_lean_fixture_honest`] and
//! [`HinokiKey::dump_hinoki_lean_fixture_rejected`] render a capture as a Lean file, so that a
//! Lean model of the verifier can be checked against this run.
//!
//! [`VerifierCapture::assert_recomputes`] checks a capture against the `blake3` crate: it
//! hashes the recorded inputs again and compares. The exporters run it first, so a fixture
//! exists only for a capture whose hashes BLAKE3 reproduces.
//!
//! A capture does not decide anything. It runs the deployed verifier and reports the result in
//! [`VerifierCapture::accepted`]. Verification callers must keep using [`HinokiKey::verify`].

use pasta_curves::pallas::Base as Fp;

use super::{HinokiKey, HinokiProof};

pub(super) mod capture;
mod check;
mod lean;

/// One run of the Hinoki verifier.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VerifierCapture {
    /// Whether the verifier accepted the proof.
    pub accepted: bool,
    /// The transcripts, in the order in which the verifier created them.
    pub transcripts: Vec<TranscriptCapture>,
    /// The Merkle checks, in order. A rejecting run ends with the check that failed, if one did.
    pub openings: Vec<OpeningCapture>,
    /// The keyed stream that gives the weights of the separated cell bindings, for a circuit
    /// that has them.
    pub binding_weights: Option<ExpansionCapture>,
    /// The stream that gives the mixer of the compact mask.
    pub mixer: Option<ExpansionCapture>,
    /// The claims that the stages handed on. A stage that the run did not reach left none.
    pub claims: Claims,
}

/// One transcript: the bytes it hashed, and the calls that produced them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptCapture {
    /// The domain string, which is the context of the BLAKE3 key derivation.
    pub domain: String,
    /// Every byte fed to the hasher, in order. Sampled bytes are fed back, so they are here too.
    pub stream: Vec<u8>,
    /// The calls on the transcript's interface, in order. They carry lengths only: the bytes
    /// of each are the next ones in `stream`.
    pub events: Vec<TranscriptEvent>,
}

/// One call on a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptEvent {
    /// A message was absorbed.
    Absorb {
        /// The length of the message in bytes.
        len: usize,
    },
    /// Bytes were sampled.
    Sample {
        /// The number of bytes.
        len: usize,
    },
    /// A proof of work of the reduction, the ring switch or the opening was checked. An
    /// accepted check then absorbed the nonce as 8 bytes.
    Work {
        /// The number of leading zero bits that the check asks for.
        bits: u32,
        /// The nonce from the proof.
        nonce: u64,
        /// What the work hash took: the 32-byte digest of the transcript when the check ran,
        /// the bits as 4 bytes, and the nonce as 8 bytes.
        input: Vec<u8>,
        /// What the work hash gave.
        hash: [u8; 32],
        /// Whether the hash had enough leading zeros.
        accepted: bool,
    },
    /// A proof of work of the circuit proof was checked. It sampled a 32-byte seed first, and
    /// an accepted check then absorbed the nonce as 8 bytes.
    CircuitWork {
        /// The nonce from the proof.
        nonce: u64,
        /// What the work hash took: the seed, and the nonce as 8 bytes.
        input: Vec<u8>,
        /// What the work hash gave.
        hash: [u8; 32],
        /// Whether the hash had enough leading zeros.
        accepted: bool,
    },
}

/// One hash of two children in a Merkle check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeHash {
    /// The digest of the left child.
    pub left: [u8; 32],
    /// The digest of the right child.
    pub right: [u8; 32],
    /// The hash of the two.
    pub parent: [u8; 32],
}

/// One Merkle check of opened rows against a root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningCapture {
    /// The root that the rows were checked against.
    pub root: [u8; 32],
    /// The number of leaves of the tree, a power of two.
    pub leaves: usize,
    /// The positions of the opened rows, in increasing order.
    pub positions: Vec<usize>,
    /// The number of field elements in a row.
    pub width: usize,
    /// The opened rows, one after another, each element as its 16 bytes.
    pub rows: Vec<[u8; 16]>,
    /// The salt of each opened row.
    pub salts: Vec<[u8; 32]>,
    /// The hash of each opened row with its salt.
    pub leaf_hashes: Vec<[u8; 32]>,
    /// The digests that the proof adds, in the order in which the check uses them.
    pub siblings: Vec<[u8; 32]>,
    /// The hashes of inner nodes that the check computed, in order.
    pub node_hashes: Vec<NodeHash>,
    /// Whether the check accepted.
    pub accepted: bool,
}

/// A stream that BLAKE3 expanded from a seed, as far as the verifier read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpansionCapture {
    /// The 32-byte seed.
    pub seed: [u8; 32],
    /// The bytes that the verifier read, from the start of the stream.
    pub output: Vec<u8>,
}

/// The claims that the stages of the verifier hand on, as bytes in the proof's own encodings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Claims {
    /// The claim of the Pallas reduction about the private column sums.
    pub pallas: Option<PallasClaim>,
    /// The terminal claim of the fp64 bit sumcheck.
    pub bits: Option<BitsClaim>,
    /// The claim on the packed witness that the BitZ reduction leaves.
    pub arithmetic: Option<SumClaim>,
    /// The claim of the binary circuit, for a circuit that has binary gates.
    pub binary: Option<SumClaim>,
    /// The claim that goes into the ring switch: the arithmetic claim, batched with the binary
    /// one if there is one.
    pub batched: Option<SumClaim>,
    /// The packed claim that the ring switch leaves for BEEP to open.
    pub packed: Option<PackedClaim>,
    /// What BEEP derived at each level that it reached.
    pub levels: Vec<LevelClaim>,
}

/// The claim of the Pallas reduction: a weighted sum of masked values equals `announced`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PallasClaim {
    /// The announced sum, as a Pallas base field element.
    pub announced: [u8; 32],
    /// The weights of the sum.
    pub weights: Vec<[u8; 32]>,
}

/// The terminal claim of the fp64 bit sumcheck, in the extension of the fp64 field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitsClaim {
    /// The point at which the packed witness is claimed, one coordinate for each round.
    pub point: Vec<[u8; 16]>,
    /// The weight of the claimed evaluation.
    pub weight: [u8; 16],
    /// The claimed value.
    pub value: [u8; 16],
    /// The weights of the rounds' masks.
    pub round_weights: Vec<[u8; 16]>,
    /// The weights of the bridge columns.
    pub bridge_weights: Vec<[u8; 16]>,
}

/// A claim that a sum over the packed witness bits equals `target`, in the 128-bit field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SumClaim {
    /// The claimed sum.
    pub target: [u8; 16],
    /// The number of terms. Each is a table of row weights times a table of column weights.
    pub terms: usize,
    /// The weights of the committed masks.
    pub mask_weights: Vec<[u8; 16]>,
}

/// The packed claim: the inner product of `weights` with the committed message is `target`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedClaim {
    /// The root of the commitment.
    pub root: [u8; 32],
    /// The context that ties the BEEP transcript to the ring switch.
    pub context: [u8; 32],
    /// The weight of each message word, before the mask mixer extends them.
    pub weights: Vec<[u8; 16]>,
    /// The claimed inner product.
    pub target: [u8; 16],
}

/// What BEEP derived at one level, when it reached that level's queries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelClaim {
    /// The root that this level's rows are opened against.
    pub root: [u8; 32],
    /// The challenges of this level's folds, in order.
    pub fold_point: Vec<[u8; 16]>,
    /// The running claim after the folds.
    pub claim: [u8; 16],
    /// The positions of the queried rows, in increasing order.
    pub positions: Vec<usize>,
}

/// What verification takes from a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyCapture {
    /// The transcript domain of the circuit.
    pub domain: Vec<u8>,
    /// The digest of the compiled relation.
    pub circuit_digest: [u8; 32],
    /// The digest of the complete key.
    pub key_digest: [u8; 32],
    /// The base-two logarithm of the number of rows of the witness grid.
    pub log_rows: usize,
    /// The base-two logarithm of the number of bits of the witness grid.
    pub log_bits: usize,
    /// The frame of the opening parameters.
    pub beep_frame: [u8; 6],
    /// The number of words of the committed message, a power of two.
    pub packed_words: usize,
    /// The number of those words that hold the witness and its masks.
    pub data_words: usize,
}

impl HinokiKey {
    /// Runs [`Self::verify`] on this proof and records what the verifier did.
    ///
    /// The result is a record, not a verdict: use [`Self::verify`] to verify. Captures do not
    /// nest, so this panics if another capture is recording on the same thread.
    pub fn capture_verifier(&self, instance: &[&[Fp]], proof: &HinokiProof) -> VerifierCapture {
        capture::record(|| self.verify(instance, proof))
    }
}
