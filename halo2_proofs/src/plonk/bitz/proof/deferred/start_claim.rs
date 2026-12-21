//! EXPERIMENT (random start claim): a true claim of a fold at a random
//! point, with no proof and no fold.
//!
//! A line of folds starts from a claim that the prover gives. Each later
//! accumulated claim is a function of this claim and of the proofs of the
//! line. With a fixed start claim, the accumulated claims are functions of
//! the proofs alone: an observer who guesses the witness of each step can
//! make the proofs and compare. With a start claim at a random point, the
//! transcript of each fold absorbs values that the observer does not know.
//!
//! The claim is true: the key evaluates its matrices at the point. The
//! cost is one evaluation of each matrix, the cost of one settle.

use std::fmt;

use rand::{rngs::SysRng, TryRng};

use super::{
    gates::{FoldedClaim as FoldedGates, GatePoint},
    FoldedClaim,
};
use crate::plonk::bitz::{
    binary_field::F128,
    proof::{
        gf_exp::{self, ExpPoint},
        gf_rows::deferred::RowPoint,
        keccak::deferred::KeccakPoint,
        sumcheck::arity,
        Key,
    },
};

/// A failure of the start claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartClaimError {
    /// The profile of the key has no split. It needs the clear profile
    /// `beep:` with the switch `defer`.
    NoSplit,
    /// The key has no gate matrix.
    NoMatrix,
    /// The system gives no random bytes.
    Randomness,
}

impl fmt::Display for StartClaimError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoSplit => "the profile has no core and settle split",
            Self::NoMatrix => "the key has no gate matrix",
            Self::Randomness => "the system gives no random bytes",
        })
    }
}

impl std::error::Error for StartClaimError {}

/// 32 random bytes of the system.
pub(in crate::plonk::bitz::proof) fn system_seed() -> Option<[u8; 32]> {
    let mut seed = [0; 32];
    SysRng.try_fill_bytes(&mut seed).ok()?;
    Some(seed)
}

/// The stream of a seed for one use.
pub(in crate::plonk::bitz::proof) fn stream(
    seed: &[u8; 32],
    context: &[u8],
) -> blake3::OutputReader {
    blake3::Hasher::new_keyed(seed)
        .update(context)
        .finalize_xof()
}

impl Key {
    /// A true claim on the gate matrix of this key at a random point, from
    /// random bytes of the system. A line of folds starts from it.
    pub fn random_start_claim(&self) -> Result<FoldedClaim, StartClaimError> {
        let seed = system_seed().ok_or(StartClaimError::Randomness)?;
        self.start_claim_from_seed(&seed)
    }

    /// A true claim on the gate matrix of this key at the point of a
    /// seed. The seed must be secret and new for each line: the point
    /// hides nothing from a party that knows the seed.
    ///
    /// The point has each part of the claim of a fold: the gates, the
    /// product rows, the Keccak permutations with one open equation on the
    /// linear layer, the exponent rows, and the bits with one more
    /// coordinate for the constant.
    pub fn start_claim_from_seed(&self, seed: &[u8; 32]) -> Result<FoldedClaim, StartClaimError> {
        if !self.defers() {
            return Err(StartClaimError::NoSplit);
        }
        if !self.ordinary_binary_proof() {
            return Err(StartClaimError::NoMatrix);
        }
        let relation = &self.relation.binary;
        let mut stream = stream(seed, b"Halo2 BitZ start claim on the gate matrix v1");
        let mut next = || {
            let mut bytes = [0; 16];
            stream.fill(&mut bytes);
            F128::from_bytes(bytes)
        };
        let mut many = |count: usize| (0..count).map(|_| next()).collect::<Vec<_>>();
        let gates = GatePoint {
            z: many(arity(relation.gates.len())),
            rho: many(arity(relation.products.len())),
            eta: many(1)[0],
        };
        let rows = self.has_gf_rows().then(|| {
            let rows = arity(relation.gf_rows.rows.len());
            RowPoint {
                tau: many(rows),
                r: many(rows),
                eta: many(1)[0],
            }
        });
        let exps = self.has_gf_exps().then(|| {
            let rows = arity(relation.gf_exps.rows.len());
            ExpPoint {
                tau: many(rows),
                leaf: many(rows + gf_exp::TREE),
                eta: many(1)[0],
            }
        });
        let keccak = self
            .has_keccak()
            .then(|| KeccakPoint::folded_at(relation, &mut many));
        let point = many(self.shape.log_bits() + 1);
        let (&y, bits) = point.split_last().expect("one coordinate or more");
        let (weight, constant) = self
            .matrix()
            .values(&gates, rows.as_ref(), keccak.as_ref(), exps.as_ref(), bits)
            .ok_or(StartClaimError::NoMatrix)?;
        // The value of the extended weight vector: the code of
        // `FoldedClaim::settle` in `proof/binary/deferred.rs`.
        let index = bits.iter().fold(y, |all, &x| all * (x + F128::ONE));
        Ok(FoldedClaim(FoldedGates {
            gates,
            rows,
            keccak,
            exps,
            point,
            value: (F128::ONE + y) * weight + index * constant,
            key: self.digest,
        }))
    }
}

/// For the tests of a key with a gate matrix: the start claim settles,
/// two seeds give two claims, a changed value does not settle, and the
/// fold of the start claim and of the claims of a proof settles.
impl Key {
    /// For negative tests: a prover of a fold that makes the check of
    /// `check_fold` pass also for an input claim with a false value. The
    /// claim of such a fold is false, so it does not settle. For true
    /// inputs this is `fold`.
    pub fn fold_forced(
        &self,
        inputs: &[super::FoldInput<'_>],
    ) -> Result<(super::FoldProof, FoldedClaim), super::DeferError> {
        if !self.defers() {
            return Err(super::DeferError::NoSplit);
        }
        let inputs = self.gate_inputs(inputs)?;
        let (proof, claim) =
            super::gates::fold_with(&self.matrix(), self.fold_transcript(), &inputs, true)
                .ok_or(super::DeferError::FoldFailed)?;
        Ok((super::FoldProof(proof), FoldedClaim(claim)))
    }
}

#[cfg(test)]
pub(in crate::plonk::bitz::proof) fn check_start_claim(key: &Key, claims: &super::Claims) {
    use super::FoldInput;
    let first = key.start_claim_from_seed(&[1; 32]).unwrap();
    let second = key.start_claim_from_seed(&[2; 32]).unwrap();
    let again = key.start_claim_from_seed(&[1; 32]).unwrap();
    assert!(key.settle_folded(&first));
    assert!(key.settle_folded(&second));
    assert_eq!(first.values(), again.values());
    assert_ne!(first.values(), second.values());
    assert_eq!(first.values().rows.is_some(), key.has_gf_rows());
    assert_eq!(first.values().keccak.is_some(), key.has_keccak());
    assert_eq!(first.values().exps.is_some(), key.has_gf_exps());
    let random = [
        key.random_start_claim().unwrap(),
        key.random_start_claim().unwrap(),
    ];
    assert!(key.settle_folded(&random[0]));
    assert_ne!(random[0].values(), random[1].values());
    let mut wrong = first.values();
    wrong.value ^= 1;
    assert!(!key.settle_folded(&key.folded_claim_from_values(&wrong)));
    // A line starts with the fold of the start claim and of a proof claim.
    let mut after = Vec::new();
    for start in [&first, &second] {
        let inputs = [FoldInput::Folded(start), FoldInput::Proof(claims)];
        let (proof, folded) = key.fold(&inputs).unwrap();
        let checked = key.check_fold(&inputs, &proof).unwrap();
        assert_eq!(checked.values(), folded.values());
        assert!(key.settle_folded(&checked));
        after.push(checked.values());
    }
    // The same proof claim after two start claims: two accumulated claims.
    assert_ne!(after[0], after[1]);
    // A false start claim. The honest prover of the fold gives a proof
    // that the check rejects. The forced prover gives a proof that the
    // check accepts, and the claim of the fold does not settle. The same
    // holds for the next fold of the line.
    let wrong = key.folded_claim_from_values(&wrong);
    let inputs = [FoldInput::Folded(&wrong), FoldInput::Proof(claims)];
    let (proof, _) = key.fold(&inputs).unwrap();
    assert!(key.check_fold(&inputs, &proof).is_err());
    let (proof, folded) = key.fold_forced(&inputs).unwrap();
    let checked = key.check_fold(&inputs, &proof).unwrap();
    assert_eq!(checked.values(), folded.values());
    assert!(!key.settle_folded(&checked));
    let inputs = [FoldInput::Folded(&checked), FoldInput::Proof(claims)];
    let (proof, _) = key.fold_forced(&inputs).unwrap();
    let last = key.check_fold(&inputs, &proof).unwrap();
    assert!(!key.settle_folded(&last));
    // For true inputs the forced prover is the honest prover.
    let inputs = [FoldInput::Folded(&first), FoldInput::Proof(claims)];
    assert_eq!(
        key.fold_forced(&inputs).unwrap().0.as_bytes(),
        key.fold(&inputs).unwrap().0.as_bytes()
    );
}
