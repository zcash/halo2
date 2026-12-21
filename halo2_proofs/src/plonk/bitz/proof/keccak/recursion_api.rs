//! EXPERIMENT (Keccak claims): the Keccak GKR alone, for a circuit that
//! runs the Keccak part of the verifier core.
//!
//! In a proof, the Keccak GKR runs in the main transcript, after the bit
//! gates and the product rows. A test of a circuit part cannot start a
//! transcript gadget in the middle of that transcript. These two
//! functions run the prover and the core of the Keccak GKR on a
//! transcript of their own. The messages and the checks are the messages
//! and the checks of the Keccak part of a proof.

use super::{deferred::core, KeccakProof};
use crate::plonk::bitz::{
    binary_field::F128,
    circuit::relation::Packed,
    pcs::{Shape, SumClaimGf},
    proof::{deferred::keccak_values::KeccakClaimValues, sumcheck::arity},
    recursion_api::NativeTranscript,
    BinaryCircuit,
};

/// The result of the core of a Keccak GKR proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeccakCore {
    /// The two points, the challenge and the 23 open equations.
    pub claim: KeccakClaimValues,
    /// The part of the permutations in the target of the claim on the
    /// witness bits, without their public constant.
    pub target: u128,
}

/// Prove the permutations of a circuit for the given input bits. Return
/// the messages of the Keccak GKR: the Keccak part of a proof.
pub fn keccak_gkr_prove(
    binary: &BinaryCircuit,
    inputs: &[bool],
    transcript: &mut NativeTranscript,
) -> Result<Vec<u8>, String> {
    let bits = binary.evaluate(inputs).map_err(str::to_string)?;
    let shape = Shape::new(10, arity(bits.len() + 1).saturating_sub(10))
        .ok_or("no grid for the witness")?;
    let mut witness = Packed::new(1 << shape.log_bits());
    for (i, _) in bits.iter().enumerate().filter(|(_, &bit)| bit) {
        witness.words[i / 64] |= 1 << (i % 64);
    }
    let terms = (0..shape.columns())
        .map(|column| {
            let mut unit = vec![F128::ZERO; shape.columns()];
            unit[column] = F128::ONE;
            (vec![F128::ZERO; shape.rows()], unit)
        })
        .collect();
    let mut claim = SumClaimGf::new(shape, terms, F128::ZERO).ok_or("no claim on the grid")?;
    let proof = KeccakProof::prove(binary, 0, &witness, &shape, &mut claim, &mut transcript.0)
        .map_err(|error| error.to_string())?;
    Ok(proof.bytes().to_vec())
}

/// The core of the Keccak GKR for the messages of a proof of `count`
/// permutations: `KeccakProof::verify_core`. `None` when a check fails.
pub fn keccak_gkr_core(
    count: usize,
    proof: &[u8],
    transcript: &mut NativeTranscript,
) -> Option<KeccakCore> {
    let (point, target) = core(proof, count, &mut transcript.0)?;
    Some(KeccakCore {
        claim: KeccakClaimValues::of(&point)?,
        target: target.bits(),
    })
}
