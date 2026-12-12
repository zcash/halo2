//! EXPERIMENT (SHA3 line): the step of a line that verifies a proof of
//! its own circuit, and folds the claims.
//!
//! A step verifies one proof, the proof of the step before it, made by
//! the same step circuit, and adds new data. Its public values have a
//! fixed size, nine cells:
//!
//! 1. The flag `first`: this step has no earlier proof.
//! 2. The digest of the key of the proof that the step verified: two
//!    words of 128 bits. The circuit absorbs it as wires. The last
//!    verifier checks that it is the digest of the step key.
//! 3. The digest of the running state after this step: two words.
//! 4. The digest of the accumulated claim on the Pallas matrices of the
//!    step key: two words. The claim itself is data beside the proof.
//! 5. The digest of the accumulated claim on the gate matrix of the step
//!    key: two words. The claim itself is data beside the proof.
//!
//! What a step does with the claims of the proof that it verified:
//!
//! - The claim on the gate matrix (the gates, the product rows, the
//!   Keccak permutations with their open equations) is folded into the
//!   accumulated claim of the child. The circuit checks the fold
//!   (`fold::check_fold`) and makes the digest of the new claim public.
//! - EXPERIMENT (Pallas fold): the claim on the Pallas matrices is folded
//!   into the accumulated Pallas claim of the child in the same way. The
//!   circuit checks the fold (`pfold::check_fold`) in its Pallas relation
//!   and makes the digest of the new claim public. No data grows with the
//!   number of steps.
//!
//! A first step has no child proof. Each check of the child is off. Its
//! two accumulated claims are claims that the prover chooses. A false
//! claim there makes the last settle step fail, so the prover gains nothing.

use ff::{Field, PrimeField};
use halo2_proofs::plonk::bitz::{
    recursion_api::{FoldedClaimValues, KeyLayout},
    BinaryWire, FoldedPallasValues,
};
use pasta_curves::pallas::Base as Fp;
use recursion::{merkle::HashKind, GadgetError};

use crate::{
    core,
    dual::{bit, Bytes, Condition, Gf, Reader, V},
    fold::{self, Input, ProofClaim, Sizes},
    line::{self, check_word, proof_len, State},
    pallas, pfold,
    step::publish_word,
};

/// The number of public values of a step.
pub const VALUES: usize = 9;
/// The context of the hash of the accumulated claim.
pub const CLAIM_CONTEXT: &str = "sha3 line accumulated claim";
/// The context of the hash of the accumulated Pallas claim.
pub const PALLAS_CONTEXT: &str = "sha3 line accumulated pallas claim";

/// The inputs of one step.
pub struct Step<'a> {
    /// The choices of the circuit: exponent rows for the powers, and a
    /// key whose bound cells read their bits in place.
    pub options: crate::dual::Options,
    /// The sizes of the key of the child proof. At the fixed point of the
    /// sizes this is the layout of the key of this circuit.
    pub layout: &'a KeyLayout,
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
    /// The accumulated claim before this step: the claim whose digest the
    /// child made public. For a first step: the claim to start from.
    pub claim: &'a FoldedClaimValues,
    /// The proof of the fold of `claim` and of the claim of the child
    /// proof. A first step takes any bytes.
    pub fold_proof: &'a [u8],
    /// The accumulated Pallas claim before this step: the claim whose
    /// digest the child made public. For a first step: the claim to start
    /// from.
    pub pallas_claim: &'a FoldedPallasValues,
    /// The proof of the fold of `pallas_claim` and of the Pallas claim of
    /// the child proof. A first step takes any bytes of the right length
    /// with canonical field elements, for example zero bytes.
    pub pallas_fold_proof: &'a [u8],
    /// For tests of a prover that cheats: find each work nonce again.
    pub regrind: bool,
    /// EXPERIMENT (lift margin): the number of bits that Pallas cells of
    /// one more statement read. The cells stand for a new statement inside
    /// the step. They have no constraint. Zero for the step of the line.
    pub extra_bound_bits: usize,
    /// EXPERIMENT (lift margin): the region of the bits that Pallas cells
    /// read starts at a block boundary of the lift grid. Without this,
    /// the number of live blocks of the step proof depends on the number
    /// of bits of the step circuit, and this number depends on the number
    /// of live blocks of the child: the search for the fixed point of the
    /// sizes can then move between two layouts and never stop.
    pub align_bound_region: bool,
}

/// A step circuit with the values that the prover keeps beside the proof.
pub struct Built {
    pub v: V,
    /// The accumulated claim after this step, as words.
    pub claim: Vec<u128>,
    /// The accumulated Pallas claim after this step.
    pub pallas_claim: FoldedPallasValues,
    /// What the check of the Pallas fold adds: the rows of the Pallas
    /// side, and the bits that its Pallas cells read on the binary side.
    pub pallas_fold_rows: usize,
    pub pallas_fold_bound_bits: usize,
}

/// The child of this layout is a proof of a step: it has the public
/// values of a step. A circuit for another child is a first step only.
/// The search for the fixed point of the sizes starts from such a child.
pub fn child_is_step(layout: &KeyLayout) -> bool {
    layout.public.len() == VALUES
}

/// The length of the proof of a fold of one folded claim and one claim
/// of a proof (`fold` in `proof/binary/deferred.rs`).
pub fn fold_proof_len(sizes: &Sizes) -> usize {
    // A sumcheck round: two elements and a nonce of 2 bytes.
    let sum = |variables: usize| 34 * variables;
    // A side: two sumchecks, three end values and the nonce between them.
    let side = |[first, second]: [usize; 2]| sum(first) + sum(second) + 3 * 16 + 2;
    let mut len = 2 + sum(sizes.bits + 1) + 2 * 16 + 2 + 16;
    len += side([sizes.products, sizes.gates]) + 2;
    if let Some(rows) = sizes.rows {
        len += 16 + 16 + side([rows, rows]) + 2;
    }
    if let Some(cube) = sizes.keccak {
        len += 16 + 16 + side([cube, cube]) + 2;
        // The open equations: one of the folded claim and 23 of the proof.
        len += 2 + sum(12) + 24 * 16 + 2 + sum(12) + 16;
    }
    if let Some(rows) = sizes.exps {
        len += 16 + 16 + side([rows + crate::exps::TREE, rows]) + 2;
    }
    len
}

/// The digest of an accumulated claim: SHA3-256 of the context and of
/// the 16 bytes of each word.
pub fn claim_digest(words: &[u128]) -> [u8; 32] {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    line::hash_bytes(HashKind::Sha3, CLAIM_CONTEXT, &bytes)
}

/// The digest of an accumulated Pallas claim: SHA3-256 of the context
/// and of the 32 bytes of the canonical form of each element.
pub fn pallas_claim_digest(values: &FoldedPallasValues) -> [u8; 32] {
    let bytes: Vec<u8> = values
        .fields()
        .flat_map(|field| field.to_repr().as_ref().to_vec())
        .collect();
    line::hash_bytes(HashKind::Sha3, PALLAS_CONTEXT, &bytes)
}

/// A Pallas claim of a fold with each element zero, for the sizes of a
/// key. It is a false claim. The search for the sizes uses it.
pub fn zero_pallas_claim(layout: &KeyLayout) -> FoldedPallasValues {
    let sizes = pfold::Sizes::of(layout);
    FoldedPallasValues {
        tau: vec![Fp::ZERO; sizes.equations],
        products: vec![Fp::ZERO; sizes.products],
        eta: Fp::ZERO,
        point: vec![Fp::ZERO; sizes.bits + 1],
        value: Fp::ZERO,
    }
}

/// The length of the proof of the fold of one folded Pallas claim and
/// one Pallas claim of a proof.
pub fn pallas_fold_proof_len(layout: &KeyLayout) -> usize {
    pfold::Sizes::of(layout).proof_len(2)
}

/// The 16 bytes of each word of a list.
fn bytes_of(v: &mut V, words: &[&Gf]) -> Result<Bytes, GadgetError> {
    let mut bytes = Bytes::default();
    for word in words {
        bytes.append(&v.bytes(word)?);
    }
    Ok(bytes)
}

/// Build the circuit of one step with the test statement.
pub fn step(input: &Step<'_>) -> Result<Built, GadgetError> {
    step_with(input, None)
}

/// EXPERIMENT (statement in step): build the circuit of one step. With a
/// statement, it takes the place of the test statement: the fields
/// `previous` and `note` of the input are not read.
pub fn step_with(
    input: &Step<'_>,
    statement: Option<&dyn line::Statement>,
) -> Result<Built, GadgetError> {
    let layout = input.layout;
    let sizes = Sizes::of(layout);
    let pallas_sizes = pfold::Sizes::of(layout);
    let child_is_step = child_is_step(layout);
    if input.child_public.len() != layout.public.len()
        || layout.instance_columns != 1
        || input.proof.len() != proof_len(layout)?
        || input.fold_proof.len() != fold_proof_len(&sizes)
        || input.pallas_fold_proof.len() != pallas_sizes.proof_len(2)
        || !layout.beep.sha3_transcript
    {
        return Err(GadgetError::Shape);
    }
    let mut v = V::for_profile_with(&layout.beep, input.options);
    // EXPERIMENT (prover memory): the child is this circuit, so its number
    // of gates is the number of gates of the circuit under construction.
    if child_is_step {
        v.circuit.builder.reserve_gates(layout.gates);
    }
    v.regrind = input.regrind;
    // The number of Pallas rows must not depend on the places of the
    // public cells of the child: the child is this circuit.
    v.options.shared_weights = false;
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
    let first_word = v.word_of_wires(std::slice::from_ref(&first), u128::from(input.first))?;
    if !child_is_step {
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

    let previous_digest = if let Some(statement) = statement {
        // EXPERIMENT (statement in step): the statement gives the state before
        // and after the step. It checks the start state of a first step.
        let (before, after) = statement.apply(&mut v, &first, input.first)?;
        v.part("statement");
        let next_digest = line::statement_digest(&mut v, &after)?;
        publish_word(&mut v, &next_digest.slice(0, 16))?;
        publish_word(&mut v, &next_digest.slice(16, 16))?;
        line::statement_digest(&mut v, &before)?
    } else {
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
        let (next_counter, next_chain) = line::application(&mut v, &counter, &chain, &note)?;
        let next_digest = line::state_digest(&mut v, &next_counter, &next_chain)?;
        publish_word(&mut v, &next_digest.slice(0, 16))?;
        publish_word(&mut v, &next_digest.slice(16, 16))?;
        line::state_digest(&mut v, &counter, &chain)?
    };

    // EXPERIMENT (lift margin): the cells of one more statement. Each
    // cell reads 248 new input bits.
    if input.extra_bound_bits > 0 {
        let outer = std::mem::replace(&mut v.source, "one more statement");
        let mut left = input.extra_bound_bits;
        while left > 0 {
            let width = left.min(248);
            let mut wires = Vec::with_capacity(width);
            for _ in 0..width {
                wires.push(v.circuit.input_bit(false)?);
            }
            v.bound(&wires, Fp::ZERO)?;
            left -= width;
        }
        v.source = outer;
    }

    // The accumulated claim before this step, and its digest.
    let before = fold::input_folded_claim(&mut v, input.claim)?;
    if before.words().len() != fold::folded_len(&sizes) {
        return Err(GadgetError::Shape);
    }
    let before_bytes = bytes_of(&mut v, &before.words())?;
    let before_digest = line::hash(&mut v, CLAIM_CONTEXT, &before_bytes)?;
    // The accumulated Pallas claim before this step, and its digest. Each
    // element is in canonical form, in each step.
    let pallas_before = pfold::input_folded_claim(&mut v, &pallas_sizes, input.pallas_claim)?;
    let pallas_before_digest = line::hash(&mut v, PALLAS_CONTEXT, &pallas_before.bytes())?;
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
    let fold_proof = v.input_bytes(input.fold_proof)?;
    let pallas_fold_proof = v.input_bytes(input.pallas_fold_proof)?;
    v.part("public");
    let core = core::verify(&mut v, layout, std::slice::from_ref(&values), &proof)?;
    let outcome = pallas::verify(&mut v, layout, &core, std::slice::from_ref(&cells))?;
    if child_is_step {
        // The child is a proof of the key with this digest, and it says
        // the same of its own child. Its state is the earlier state. Its
        // two accumulated claims are the claims before this step.
        let checks = [
            (1, "child key digest", &digest),
            (3, "child state digest", &previous_digest),
            (5, "child pallas claim digest", &pallas_before_digest),
            (7, "child claim digest", &before_digest),
        ];
        for (at, label, expected) in checks {
            check_word(&mut v, label, &values[at], &expected.slice(0, 16))?;
            check_word(&mut v, label, &values[at + 1], &expected.slice(16, 16))?;
        }
    }
    v.part("line");

    // The fold of the claim before this step and of the claim of the
    // child proof (`Key::check_fold`).
    let gates = &core.gates;
    let child_claim = ProofClaim {
        z: gates.z.clone(),
        rho: gates.rho.clone(),
        eta: gates.eta.clone(),
        point: gates.point.clone(),
        scale: gates.scale.clone(),
        value: outcome.gate_value.clone(),
        constant: gates.constant.clone(),
        rows: gates.rows.clone(),
        keccak: gates.keccak.clone(),
        exps: gates.exps.as_ref().map(fold::ExpPoint::from),
    };
    let folded = fold::check_fold(
        &mut v,
        &sizes,
        &digest,
        &[Input::Folded(before.clone()), Input::Proof(child_claim)],
        &mut Reader::new(fold_proof),
    )?;
    v.circuit.flush_zeros_when(&condition.word.form)?;
    v.part("fold checks");

    // EXPERIMENT (Pallas fold): the fold of the Pallas claim before this
    // step and of the Pallas claim of the child proof
    // (`Key::check_fold_pallas`), in the Pallas relation of this circuit.
    let bound_bits = |v: &V| v.bound_bits.iter().map(|(_, bits)| bits).sum::<usize>();
    let (rows_mark, bound_mark) = (v.pallas.rows(), bound_bits(&v));
    let claimed = core.pallas.claimed.as_ref().ok_or(GadgetError::Shape)?;
    let child_pallas = pfold::proof_claim(&mut v, &outcome.claim, claimed)?;
    v.part("pallas fold checks");
    let pallas_folded = pfold::check_fold(
        &mut v,
        &pallas_sizes,
        &digest,
        &[
            pfold::Input::Folded(pallas_before.clone()),
            pfold::Input::Proof(child_pallas),
        ],
        &mut Reader::new(pallas_fold_proof),
    )?;
    let pallas_fold_rows = v.pallas.rows() - rows_mark;
    let pallas_fold_bound_bits = bound_bits(&v) - bound_mark;
    v.circuit.flush_zeros_when(&condition.word.form)?;
    v.condition = None;
    v.key_digest = None;
    v.part("pallas fold checks");

    // The accumulated claim after this step: the claim of the fold, or
    // for a first step the claim that the prover gave.
    let mut after = Vec::with_capacity(fold::folded_len(&sizes));
    for (given, folded) in before.words().into_iter().zip(folded.words()) {
        let difference = v.add(given, folded)?;
        after.push(v.mul_add(&first_word, &difference, folded)?);
    }
    let after_refs: Vec<&Gf> = after.iter().collect();
    let after_bytes = bytes_of(&mut v, &after_refs)?;
    let after_digest = line::hash(&mut v, CLAIM_CONTEXT, &after_bytes)?;

    // The accumulated Pallas claim after this step: the claim of the
    // fold, or for a first step the claim that the prover gave. A bit of
    // the result is `folded + first * (given + folded)`.
    let given = pallas_before.bytes();
    let folded = pallas_folded.bytes();
    let mut pallas_after = Vec::with_capacity(folded.wires.len());
    for (given, folded) in given.wires.iter().zip(&folded.wires) {
        let difference = bit(v.circuit.builder.xor(given, folded))?;
        let selected = match difference.constant_value() {
            Some(false) => difference,
            _ => bit(v.circuit.builder.and(&first, &difference))?,
        };
        pallas_after.push(bit(v.circuit.builder.xor(folded, &selected))?);
    }
    let pallas_after = Bytes::new(
        pallas_after,
        if input.first {
            given.value.clone()
        } else {
            folded.value.clone()
        },
    );
    let pallas_after_digest = line::hash(&mut v, PALLAS_CONTEXT, &pallas_after)?;
    publish_word(&mut v, &pallas_after_digest.slice(0, 16))?;
    publish_word(&mut v, &pallas_after_digest.slice(16, 16))?;
    publish_word(&mut v, &after_digest.slice(0, 16))?;
    publish_word(&mut v, &after_digest.slice(16, 16))?;
    v.part("line");

    // EXPERIMENT (lift margin): `Witness::new` gives the bits of all
    // bindings one region after the last slot. Add zero inputs until this
    // slot is a multiple of the block of the lift grid of the child. At
    // the fixed point of the sizes this is the block of this key.
    if input.align_bound_region {
        if let Some(sparse) = &layout.sparse {
            let block = 1usize << sparse.rows_log;
            while !v.circuit.builder.bit_count().is_multiple_of(block) {
                v.circuit.input_bit(false)?;
            }
        }
        v.part("alignment");
    }

    Ok(Built {
        claim: after.iter().map(|word| word.value).collect(),
        pallas_claim: if input.first {
            input.pallas_claim.clone()
        } else {
            pallas_folded.values()
        },
        pallas_fold_rows,
        pallas_fold_bound_bits,
        v,
    })
}

/// EXPERIMENT (closing circuit): the inputs of the circuit that closes a
/// line.
pub struct Last<'a> {
    /// The choices of the circuit, as in a step.
    pub options: crate::dual::Options,
    /// The sizes of the step key: the key of the proof of the last step.
    pub layout: &'a KeyLayout,
    /// The nine public values of the proof of the last step.
    pub child_public: &'a [Fp],
    /// The bytes of the proof of the last step.
    pub proof: &'a [u8],
    /// The accumulated claim that the last step made public by its digest.
    pub claim: &'a FoldedClaimValues,
    /// The proof of the fold of `claim` and of the claim of the proof of
    /// the last step.
    pub fold_proof: &'a [u8],
    /// The accumulated Pallas claim that the last step made public by its
    /// digest.
    pub pallas_claim: &'a FoldedPallasValues,
    /// The proof of the fold of `pallas_claim` and of the Pallas claim of
    /// the proof of the last step.
    pub pallas_fold_proof: &'a [u8],
}

/// The number of public cells that the closing circuit adds after the
/// cells of its statement: the digests of the two folded claims.
pub const CLOSING_CLAIM_VALUES: usize = 4;

/// EXPERIMENT (closing circuit): build the circuit that closes a line.
///
/// It verifies the proof of the last step with the verifier of a step.
/// The differences from a step:
///
/// - There is no flag `first` and no condition: each check of the child
///   holds. A closing circuit always has a child.
/// - The key of the child is the step key, not the key of this circuit.
///   Its digest is a constant of this circuit. The public key digest of
///   the child must be this constant.
/// - The statement is a [`line::Closing`]: it opens the last state and
///   makes its own values public. No state digest is public.
/// - The two folded claims are claims on the matrices of the step key.
///   Their digests are the last four public cells. The verifier of the
///   closing proof receives the two claims and settles them with the step
///   key.
pub fn closing(input: &Last<'_>, statement: &dyn line::Closing) -> Result<Built, GadgetError> {
    let layout = input.layout;
    let sizes = Sizes::of(layout);
    let pallas_sizes = pfold::Sizes::of(layout);
    if !child_is_step(layout)
        || input.child_public.len() != layout.public.len()
        || layout.instance_columns != 1
        || input.proof.len() != proof_len(layout)?
        || input.fold_proof.len() != fold_proof_len(&sizes)
        || input.pallas_fold_proof.len() != pallas_sizes.proof_len(2)
        || !layout.beep.sha3_transcript
    {
        return Err(GadgetError::Shape);
    }
    let mut v = V::for_profile_with(&layout.beep, input.options);
    v.circuit.builder.reserve_gates(layout.gates);
    // The same choice as a step: the tested form of the public weights.
    v.options.shared_weights = false;
    // The digest of the step key: a constant. `v.key_digest` stays empty,
    // so the transcript of the child absorbs the constant of the layout.
    let digest = Bytes::constant(&layout.digest);

    // The statement on the last state, and the digest of that state.
    let state = statement.apply(&mut v)?;
    v.part("statement");
    let state_digest = line::statement_digest(&mut v, &state)?;

    // The two accumulated claims of the last step, and their digests.
    let before = fold::input_folded_claim(&mut v, input.claim)?;
    if before.words().len() != fold::folded_len(&sizes) {
        return Err(GadgetError::Shape);
    }
    let before_bytes = bytes_of(&mut v, &before.words())?;
    let before_digest = line::hash(&mut v, CLAIM_CONTEXT, &before_bytes)?;
    let pallas_before = pfold::input_folded_claim(&mut v, &pallas_sizes, input.pallas_claim)?;
    let pallas_before_digest = line::hash(&mut v, PALLAS_CONTEXT, &pallas_before.bytes())?;
    v.circuit.flush_zeros()?;
    v.part("line");

    // The proof of the last step. Each check holds.
    let mut values = Vec::with_capacity(input.child_public.len());
    let mut cells = Vec::with_capacity(input.child_public.len());
    for value in input.child_public {
        let bytes = v.input_bytes(value.to_repr().as_ref())?;
        cells.push(v.field(&bytes, "child public value")?);
        values.push(bytes);
    }
    let proof = v.input_bytes(input.proof)?;
    let fold_proof = v.input_bytes(input.fold_proof)?;
    let pallas_fold_proof = v.input_bytes(input.pallas_fold_proof)?;
    v.part("public");
    let core = core::verify(&mut v, layout, std::slice::from_ref(&values), &proof)?;
    let outcome = pallas::verify(&mut v, layout, &core, std::slice::from_ref(&cells))?;
    // The last step verified its child under the step key. Its state is
    // the state that the statement opened. Its two accumulated claims are
    // the claims that this circuit reads. Its flag `first` is free.
    let checks = [
        (1, "child key digest", &digest),
        (3, "child state digest", &state_digest),
        (5, "child pallas claim digest", &pallas_before_digest),
        (7, "child claim digest", &before_digest),
    ];
    for (at, label, expected) in checks {
        check_word(&mut v, label, &values[at], &expected.slice(0, 16))?;
        check_word(&mut v, label, &values[at + 1], &expected.slice(16, 16))?;
    }
    v.part("line");

    // The fold of the accumulated claim and of the claim of the proof of
    // the last step.
    let gates = &core.gates;
    let child_claim = ProofClaim {
        z: gates.z.clone(),
        rho: gates.rho.clone(),
        eta: gates.eta.clone(),
        point: gates.point.clone(),
        scale: gates.scale.clone(),
        value: outcome.gate_value.clone(),
        constant: gates.constant.clone(),
        rows: gates.rows.clone(),
        keccak: gates.keccak.clone(),
        exps: gates.exps.as_ref().map(fold::ExpPoint::from),
    };
    let folded = fold::check_fold(
        &mut v,
        &sizes,
        &digest,
        &[Input::Folded(before), Input::Proof(child_claim)],
        &mut Reader::new(fold_proof),
    )?;
    v.circuit.flush_zeros()?;
    v.part("fold checks");

    // The fold of the two Pallas claims.
    let bound_bits = |v: &V| v.bound_bits.iter().map(|(_, bits)| bits).sum::<usize>();
    let (rows_mark, bound_mark) = (v.pallas.rows(), bound_bits(&v));
    let claimed = core.pallas.claimed.as_ref().ok_or(GadgetError::Shape)?;
    let child_pallas = pfold::proof_claim(&mut v, &outcome.claim, claimed)?;
    v.part("pallas fold checks");
    let pallas_folded = pfold::check_fold(
        &mut v,
        &pallas_sizes,
        &digest,
        &[
            pfold::Input::Folded(pallas_before),
            pfold::Input::Proof(child_pallas),
        ],
        &mut Reader::new(pallas_fold_proof),
    )?;
    let pallas_fold_rows = v.pallas.rows() - rows_mark;
    let pallas_fold_bound_bits = bound_bits(&v) - bound_mark;
    v.circuit.flush_zeros()?;
    v.part("pallas fold checks");

    // The digests of the two folded claims: public.
    let after = folded.words();
    let after_bytes = bytes_of(&mut v, &after)?;
    let after_digest = line::hash(&mut v, CLAIM_CONTEXT, &after_bytes)?;
    let pallas_after_digest = line::hash(&mut v, PALLAS_CONTEXT, &pallas_folded.bytes())?;
    publish_word(&mut v, &pallas_after_digest.slice(0, 16))?;
    publish_word(&mut v, &pallas_after_digest.slice(16, 16))?;
    publish_word(&mut v, &after_digest.slice(0, 16))?;
    publish_word(&mut v, &after_digest.slice(16, 16))?;
    v.part("line");

    Ok(Built {
        claim: after.iter().map(|word| word.value).collect(),
        pallas_claim: pallas_folded.values(),
        pallas_fold_rows,
        pallas_fold_bound_bits,
        v,
    })
}

/// The claim of a fold from the words of [`Built::claim`].
pub fn claim_values(layout: &KeyLayout, words: &[u128]) -> Option<FoldedClaimValues> {
    fold::folded_values(&Sizes::of(layout), words)
}

/// The words of a claim of a fold, in the order of the digest.
pub fn claim_words(values: &FoldedClaimValues) -> Vec<u128> {
    let mut words: Vec<u128> = values.z.iter().chain(&values.rho).copied().collect();
    words.push(values.eta);
    words.extend(&values.point);
    words.push(values.value);
    if let Some((tau, r, eta)) = &values.rows {
        words.extend(tau.iter().chain(r));
        words.push(*eta);
    }
    if let Some(keccak) = &values.keccak {
        words.extend(keccak.output.iter().chain(&keccak.input).flatten());
        words.push(keccak.eta);
        words.extend(keccak.point.iter().chain(&keccak.dense));
        words.extend(keccak.lanes);
        words.push(keccak.value);
    }
    if let Some(exps) = &values.exps {
        words.extend(exps.tau.iter().chain(&exps.leaf));
        words.push(exps.eta);
    }
    words
}

/// A claim of a fold with each word zero, for the sizes of a key. It is
/// a false claim. The search for the sizes uses it.
pub fn zero_claim(layout: &KeyLayout) -> FoldedClaimValues {
    let sizes = Sizes::of(layout);
    claim_values(layout, &vec![0; fold::folded_len(&sizes)]).expect("the length of a claim")
}
