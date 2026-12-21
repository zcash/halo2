//! EXPERIMENT (second level): one step of a line of proofs.
//!
//! A step verifies one proof, the proof of the step before it, and adds
//! new data. Its public values have a fixed shape:
//!
//! 1. The flag `first`: this step has no earlier proof.
//! 2. The digest of the key of the proof that the step verified, as two
//!    words of 128 bits. The circuit absorbs it as wires. In a line of
//!    one step circuit this is the digest of the step key itself.
//! 3. The digest of the running state after this step, as two words.
//! 4. The claims of the proof that the step verified.
//!
//! With `first`, each check of the child proof is off and the earlier
//! state is the start state. Without it, the child proof must verify, its
//! public key digest must be the digest that this step absorbs, and its
//! public state digest must be the digest of the earlier state.
//!
//! The application statement of the test is a counter and a hash chain:
//! the counter grows by one and the chain absorbs a note of 32 bytes.

use ff::PrimeField;
use halo2_proofs::plonk::bitz::{recursion_api::KeyLayout, BinaryWire};
use pasta_curves::pallas::Base as Fp;
use recursion::{blake3::derive_key, merkle::HashKind, GadgetError};

use crate::{
    core,
    dual::{bit, Bytes, Condition, V},
    map, pallas,
    step::{publish_claims, publish_word},
};

/// The number of public values of a step before the claims.
pub const LINE_VALUES: usize = 5;
/// The context of the hash of a state.
pub const STATE_CONTEXT: &str = "second level line state";
/// The context of the hash chain of the test statement.
pub const CHAIN_CONTEXT: &str = "second level line chain";

/// The running state of the test statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub counter: u64,
    pub chain: [u8; 32],
}

impl State {
    /// The state before the first step.
    pub fn start() -> Self {
        Self {
            counter: 0,
            chain: [0; 32],
        }
    }

    /// The state after one more note, with BLAKE3.
    pub fn next(&self, note: &[u8; 32]) -> Self {
        self.next_with(HashKind::Blake3, note)
    }

    /// The digest of the state, with BLAKE3. A step makes it public.
    pub fn digest(&self) -> [u8; 32] {
        self.digest_with(HashKind::Blake3)
    }

    /// The state after one more note, with the hash of the step circuit.
    pub fn next_with(&self, kind: HashKind, note: &[u8; 32]) -> Self {
        let mut bytes = self.chain.to_vec();
        bytes.extend_from_slice(note);
        Self {
            counter: self.counter.wrapping_add(1),
            chain: hash_bytes(kind, CHAIN_CONTEXT, &bytes),
        }
    }

    /// The digest of the state, with the hash of the step circuit.
    pub fn digest_with(&self, kind: HashKind) -> [u8; 32] {
        let mut bytes = self.counter.to_le_bytes().to_vec();
        bytes.extend_from_slice(&self.chain);
        hash_bytes(kind, STATE_CONTEXT, &bytes)
    }
}

/// The hash of the line parts of a step: BLAKE3 in the key derivation
/// mode, or SHA3-256 of the context and the message.
pub fn hash_bytes(kind: HashKind, context: &str, message: &[u8]) -> [u8; 32] {
    match kind {
        HashKind::Blake3 => blake3::derive_key(context, message),
        HashKind::Sha3 => recursion::native::sha3_256(&[context.as_bytes(), message].concat()),
    }
}

/// The same hash over wires. The kind is the transcript hash of the
/// profile of the child: a step circuit has one hash.
pub fn hash(v: &mut V, context: &str, message: &Bytes) -> Result<Bytes, GadgetError> {
    let kind = v.hashes.transcript;
    let wires = match kind {
        HashKind::Blake3 => derive_key(&mut v.circuit, context, &message.wires, 32)?,
        HashKind::Sha3 => {
            let all = Bytes::constant(context.as_bytes()).concat(message);
            recursion::sha3::sha3_256(&mut v.circuit, &all.wires)?
        }
    };
    let value = hash_bytes(kind, context, &message.value).to_vec();
    Ok(Bytes::new(wires, value))
}

/// The inputs of one step.
pub struct Step<'a> {
    /// The sizes of the key of the child proof.
    pub layout: &'a KeyLayout,
    /// The child proof is a proof of a step: its public values start with
    /// the values of a line. A circuit for another child is a first step
    /// only.
    pub child_is_step: bool,
    /// This step has no earlier proof.
    pub first: bool,
    /// The value of the digest wires: the digest of the key of the child.
    pub key_digest: [u8; 32],
    /// The public values of the child proof. A first step takes any values.
    pub child_public: &'a [Fp],
    /// The bytes of the child proof. A first step takes any bytes.
    pub proof: &'a [u8],
    /// The state before this step.
    pub previous: State,
    /// The new data of this step.
    pub note: [u8; 32],
}

/// The length of a proof of a key.
pub fn proof_len(layout: &KeyLayout) -> Result<usize, GadgetError> {
    let segments = map::proof_map(layout).map_err(|_| GadgetError::Shape)?;
    Ok(segments
        .last()
        .map_or(0, |segment| segment.start + segment.len))
}

/// `value + 1` for an integer of bit wires, the lowest bit first. The
/// result has the same number of bits: the highest carry is dropped.
pub(crate) fn increment(v: &mut V, value: &Bytes) -> Result<Bytes, GadgetError> {
    let mut carry = BinaryWire::constant(true);
    let mut wires = Vec::with_capacity(value.wires.len());
    for (i, wire) in value.wires.iter().enumerate() {
        wires.push(bit(v.circuit.builder.xor(wire, &carry))?);
        carry = if i == 0 {
            wire.clone()
        } else {
            bit(v.circuit.builder.and(wire, &carry))?
        };
    }
    let mut integer = [0u8; 8];
    integer.copy_from_slice(&value.value);
    let next = u64::from_le_bytes(integer).wrapping_add(1);
    Ok(Bytes::new(wires, next.to_le_bytes().to_vec()))
}

/// The application statement of the test: the counter grows by one and
/// the chain absorbs the note. Another statement takes this place: it
/// reads the earlier state and its own witness, and gives the next state.
pub(crate) fn application(
    v: &mut V,
    counter: &Bytes,
    chain: &Bytes,
    note: &Bytes,
) -> Result<(Bytes, Bytes), GadgetError> {
    let next_counter = increment(v, counter)?;
    let next_chain = hash(v, CHAIN_CONTEXT, &chain.concat(note))?;
    Ok((next_counter, next_chain))
}

/// EXPERIMENT (statement in step): a statement that takes the place of the test
/// statement in a step (`closed::step_with`).
///
/// The state of the line is a byte string of a fixed length. The step
/// makes the SHA3-256 digest of the state after the step public, and it
/// compares the digest of the state before the step with the public
/// digest of its child.
pub trait Statement {
    /// Add the statement to the circuit. `first` is the flag of the step
    /// and `first_value` its value. Each check of the statement holds in
    /// each step: the caller adds the rows of the zero checks with no
    /// condition. The statement checks the start state of a first step.
    ///
    /// Returns the bytes of the state before the step and of the state
    /// after the step.
    fn apply(
        &self,
        v: &mut V,
        first: &BinaryWire,
        first_value: bool,
    ) -> Result<(Bytes, Bytes), GadgetError>;
}

/// EXPERIMENT (closing circuit): the statement of the circuit that closes
/// a line (`closed::closing`). The closing circuit verifies the proof of
/// the last step and compares the public state digest of that proof with
/// the digest of the state that this statement opens.
pub trait Closing {
    /// Add the statement to the circuit. The statement makes its own
    /// public values public: they are the first public cells of the
    /// closing circuit. Each check of the statement holds with no
    /// condition.
    ///
    /// Returns the bytes of the last state of the line.
    fn apply(&self, v: &mut V) -> Result<Bytes, GadgetError>;
}

/// The digest of the state of a [`Statement`] over wires.
pub fn statement_digest(v: &mut V, state: &Bytes) -> Result<Bytes, GadgetError> {
    hash(v, STATE_CONTEXT, state)
}

/// The digest of a state over wires.
pub(crate) fn state_digest(
    v: &mut V,
    counter: &Bytes,
    chain: &Bytes,
) -> Result<Bytes, GadgetError> {
    hash(v, STATE_CONTEXT, &counter.concat(chain))
}

/// Require a public value of the child (32 bytes) to be a word of 16 bytes.
pub(crate) fn check_word(
    v: &mut V,
    label: &str,
    value: &Bytes,
    word: &Bytes,
) -> Result<(), GadgetError> {
    v.check_bytes(label, value, &word.concat(&Bytes::constant(&[0; 16])))
}

/// Build the circuit of one step.
pub fn step(input: &Step<'_>) -> Result<V, GadgetError> {
    let layout = input.layout;
    if input.child_public.len() != layout.public.len()
        || layout.instance_columns != 1
        || input.proof.len() != proof_len(layout)?
        || (input.child_is_step && input.child_public.len() < LINE_VALUES)
    {
        return Err(GadgetError::Shape);
    }
    let mut v = V::for_profile(&layout.beep);
    let one = BinaryWire::constant(true);

    // The flag, public. `on` is one when the child proof must verify.
    let first = v.circuit.input_bit(input.first)?;
    let flag = v.bound(
        std::slice::from_ref(&first),
        Fp::from(u64::from(input.first)),
    )?;
    v.pallas.publish(flag);
    let on = bit(v.circuit.builder.xor(&first, &one))?;
    let on_value = u64::from(!input.first);
    let condition = Condition {
        word: v.word_of_wires(std::slice::from_ref(&on), u128::from(on_value))?,
        cell: v.bound(std::slice::from_ref(&on), Fp::from(on_value))?,
    };
    if !input.child_is_step {
        // The child has no values of a line. This circuit is a first step only.
        v.check_zero(
            "a step for a child that is not a step is a first step",
            std::slice::from_ref(&on),
            input.first,
        );
    }

    // The digest of the child key: wires, public.
    let digest = v.input_bytes(&input.key_digest)?;
    publish_word(&mut v, &digest.slice(0, 16))?;
    publish_word(&mut v, &digest.slice(16, 16))?;

    // The earlier state. A first step starts from the start state.
    let counter = v.input_bytes(&input.previous.counter.to_le_bytes())?;
    let chain = v.input_bytes(&input.previous.chain)?;
    let mut start = Vec::with_capacity(counter.wires.len() + chain.wires.len());
    for wire in counter.wires.iter().chain(&chain.wires) {
        start.push(bit(v.circuit.builder.and(&first, wire))?);
    }
    v.check_zero(
        "a first step starts from the start state",
        &start,
        !input.first || input.previous == State::start(),
    );

    // The application statement and the public digest of the next state.
    let note = v.input_bytes(&input.note)?;
    let (next_counter, next_chain) = application(&mut v, &counter, &chain, &note)?;
    let next_digest = state_digest(&mut v, &next_counter, &next_chain)?;
    publish_word(&mut v, &next_digest.slice(0, 16))?;
    publish_word(&mut v, &next_digest.slice(16, 16))?;
    let previous_digest = state_digest(&mut v, &counter, &chain)?;
    // The checks so far hold in each step.
    v.circuit.flush_zeros()?;
    v.part("line");

    // The child proof. Each check from here holds when `on` is one.
    v.condition = Some(condition.clone());
    v.key_digest = Some(digest.clone());
    let mut values = Vec::with_capacity(input.child_public.len());
    let mut cells = Vec::with_capacity(input.child_public.len());
    for value in input.child_public {
        let bytes = v.input_bytes(value.to_repr().as_ref())?;
        cells.push(v.field(&bytes, "child public value")?);
        values.push(bytes);
    }
    let proof = v.input_bytes(input.proof)?;
    v.part("public");
    let core = core::verify(&mut v, layout, std::slice::from_ref(&values), &proof)?;
    let outcome = pallas::verify(&mut v, layout, &core, std::slice::from_ref(&cells))?;
    if input.child_is_step {
        // The child is a proof of the key with this digest, and it says
        // the same of its own child. Its state is the earlier state.
        check_word(&mut v, "child key digest", &values[1], &digest.slice(0, 16))?;
        check_word(
            &mut v,
            "child key digest",
            &values[2],
            &digest.slice(16, 16),
        )?;
        let low = previous_digest.slice(0, 16);
        let high = previous_digest.slice(16, 16);
        check_word(&mut v, "child state digest", &values[3], &low)?;
        check_word(&mut v, "child state digest", &values[4], &high)?;
    }
    v.circuit.flush_zeros_when(&condition.word.form)?;
    v.condition = None;
    v.key_digest = None;
    v.part("line");

    // The claims of the child proof. A first step has no claim: its
    // values here mean nothing.
    publish_claims(&mut v, &core, &outcome)?;
    v.part("public claims");
    Ok(v)
}
