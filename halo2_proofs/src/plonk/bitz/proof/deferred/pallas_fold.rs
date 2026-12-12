//! EXPERIMENT (Pallas fold): the fold of the claims on the Pallas matrix
//! work of several proofs of one key.
//!
//! The claim of a proof (`PallasClaim`, switch `deferp`) has a matrix point
//! `(tau, rho, eta)` and two values. Both are values of one vector, the
//! extended bit weights of the matrix point:
//!
//! - Index `b` below `2^n` holds the weight of bit `b` of the packed
//!   witness: `V(b) = sum_e eq(tau, e) A(e, b) + eta sum_t eq(rho, t) L(t, b)
//!   + eta^2 sum_t eq(rho, t) eq(tau, e(t)) C(t, b)`. `A` holds the linear
//!   terms of the equations, `L` the left factors of the product terms and
//!   `C` the right factors with the coefficient of the term. `e(t)` is the
//!   equation of term `t`. A slot with the weight `w` gives `w 2^i` to bit
//!   `i` of the slot.
//! - Index `2^n` holds the constant `K = sum_e eq(tau, e) c_e`.
//!
//! The claimed weight is the value of the multilinear extension of this
//! vector at `(bit point, 0)`. The claimed constant is its value at the
//! index `2^n`. A fold gives one claim of the same kind at a general point,
//! so a fold takes the claim of an earlier fold as an input.
//!
//! The protocol has the three sumchecks of the fold of the gate claims
//! (`proof/binary/deferred.rs`), over the Pallas field: over the bits, over
//! the product terms and over the equations. A challenge of the fold is an
//! integer of 248 bits. It covers a key with the
//! quadratic product form and no lookup. The lookup part of a Pallas claim
//! is a sum of fractions. It has no fold here.

use std::fmt;

use ff::{Field, FromUniformBytes, PrimeField};
use pasta_curves::pallas::Base as Fp;

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

use super::{Claims, PallasClaim};
use crate::plonk::bitz::{
    parallel,
    proof::{
        sumcheck::{absorb, arity, dot_round, eq_table, eval_round, fold},
        Batch, Key,
    },
    transcript::Blake3Transcript,
};

/// The domain of the transcript of a fold of Pallas claims.
const DOMAIN: &str = "Halo2 BitZ deferred Pallas claim fold v1";

/// The one claim of a fold of Pallas claims: the extended bit weights of
/// the matrix point `(tau, products, eta)` have the value `value` at `point`.
#[derive(Clone)]
pub struct FoldedPallasClaim {
    tau: Vec<Fp>,
    products: Vec<Fp>,
    eta: Fp,
    /// The point of the bits, with one more coordinate for the constant.
    point: Vec<Fp>,
    value: Fp,
    /// The digest of the relation of the key.
    key: [u8; 32],
}

impl fmt::Debug for FoldedPallasClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FoldedPallasClaim")
            .finish_non_exhaustive()
    }
}

/// The claim of a fold as plain values, for a circuit that checks a fold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedPallasValues {
    /// The point of the equations.
    pub tau: Vec<Fp>,
    /// The point of the product terms.
    pub products: Vec<Fp>,
    /// The challenge that joins the three values of the matrices.
    pub eta: Fp,
    /// The point of the bits, with one more coordinate for the constant.
    pub point: Vec<Fp>,
    /// The claimed value of the extended bit weights at the point.
    pub value: Fp,
}

impl FoldedPallasValues {
    /// The field elements in the order of the transcript of a fold.
    pub fn fields(&self) -> impl Iterator<Item = Fp> + '_ {
        self.tau
            .iter()
            .chain(&self.products)
            .chain([&self.eta])
            .chain(&self.point)
            .chain([&self.value])
            .copied()
    }
}

impl FoldedPallasClaim {
    /// The number of field elements of the claim.
    pub fn field_elements(&self) -> usize {
        self.tau.len() + self.products.len() + self.point.len() + 2
    }

    /// The claim as plain values.
    pub fn values(&self) -> FoldedPallasValues {
        FoldedPallasValues {
            tau: self.tau.clone(),
            products: self.products.clone(),
            eta: self.eta,
            point: self.point.clone(),
            value: self.value,
        }
    }
}

/// The proof of a fold of Pallas claims.
#[derive(Clone, Debug)]
pub struct PallasFoldProof(Vec<u8>);

impl PallasFoldProof {
    /// The bytes of the proof.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// A proof from its bytes. `Key::check_fold_pallas` checks them.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

/// One input of a fold: the claims of a proof, or the claim of a fold.
#[derive(Clone, Copy, Debug)]
pub enum PallasFoldInput<'a> {
    /// The claims that `Key::verify_core` returned for one proof.
    Proof(&'a Claims),
    /// The claim that `Key::check_fold_pallas` or `Key::fold_pallas` returned.
    Folded(&'a FoldedPallasClaim),
}

impl<'a> From<&'a Claims> for PallasFoldInput<'a> {
    fn from(claims: &'a Claims) -> Self {
        Self::Proof(claims)
    }
}

impl<'a> From<&'a FoldedPallasClaim> for PallasFoldInput<'a> {
    fn from(claim: &'a FoldedPallasClaim) -> Self {
        Self::Folded(claim)
    }
}

/// A failure of the fold of Pallas claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PallasFoldError {
    /// The profile of the key has no Pallas claims. It needs the switches
    /// `defer` and `deferp`.
    NoSplit,
    /// The relation has lookups. The lookup part of a Pallas claim is a
    /// sum of fractions. This fold does not cover it.
    Lookups,
    /// The relation has the factored product form. This fold covers the
    /// quadratic form only.
    Factored,
    /// A fold needs one input or more, and each proof needs a Pallas claim.
    NoClaims,
    /// A claim comes from a key with another relation.
    OtherKey,
    /// The key has no Pallas bit layout (an fp64 key).
    NoBitLayout,
    /// The relation has batched bit products or shared selections. They
    /// exist only in a separated binary layout. This fold does not cover it.
    Separated,
    /// A claim has a point of the wrong length for this key.
    Shape,
    /// The prover found a work nonce that does not fit the proof format.
    Nonce,
    /// The system gives no random bytes for a start claim.
    Randomness,
    /// The fold proof does not fit the claims.
    Rejected,
}

impl fmt::Display for PallasFoldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoSplit => "the profile has no claims on the Pallas matrix work",
            Self::Lookups => "the fold of Pallas claims does not cover lookups",
            Self::Factored => "the fold of Pallas claims does not cover the factored product form",
            Self::NoClaims => "a fold needs one Pallas claim or more",
            Self::OtherKey => "a Pallas claim comes from a key with another relation",
            Self::NoBitLayout => "the key has no Pallas bit layout",
            Self::Separated => "the fold of Pallas claims does not cover a separated binary layout",
            Self::Shape => "a Pallas claim has a point of the wrong length",
            Self::Nonce => "a work nonce of the fold does not fit two bytes",
            Self::Randomness => "the system gives no random bytes",
            Self::Rejected => "the fold proof does not fit the Pallas claims",
        })
    }
}

impl std::error::Error for PallasFoldError {}

/// The sizes of the Pallas matrices of a key, as logarithms.
#[derive(Clone, Copy)]
struct Sizes {
    bits: usize,
    equations: usize,
    products: usize,
}

/// One input as the fold sees it: the matrix point, the claims on the
/// extended bit weights of this point, and the bytes for the transcript.
struct View {
    tau: Vec<Fp>,
    products: Vec<Fp>,
    eta: Fp,
    /// Each claim: a point of `bits + 1` coordinates and the value.
    entries: Vec<(Vec<Fp>, Fp)>,
    bytes: Vec<u8>,
}

impl View {
    /// The tag of the input kind, then each field element in 32 bytes.
    fn encode(tag: u8, fields: impl Iterator<Item = Fp>) -> Vec<u8> {
        let mut bytes = vec![tag];
        for field in fields {
            bytes.extend_from_slice(field.to_repr().as_ref());
        }
        bytes
    }

    fn proof(claim: &PallasClaim, sizes: Sizes) -> Result<Self, PallasFoldError> {
        if claim.lookup_eta.is_some()
            || !claim.lookups.is_empty()
            || !claim.values.lookups.is_empty()
        {
            return Err(PallasFoldError::Lookups);
        }
        if claim.bits.len() != sizes.bits {
            return Err(PallasFoldError::Shape);
        }
        // The weight is the value at `(bits, 0)`. The constant is the
        // value at the index `2^bits`.
        let mut weight = claim.bits.clone();
        weight.push(Fp::ZERO);
        let mut constant = vec![Fp::ZERO; sizes.bits];
        constant.push(Fp::ONE);
        let fields = claim
            .tau
            .iter()
            .chain(&claim.products)
            .chain([&claim.eta])
            .chain(&claim.bits)
            .chain([&claim.values.constant, &claim.values.weight])
            .copied();
        Ok(Self {
            tau: claim.tau.clone(),
            products: claim.products.clone(),
            eta: claim.eta,
            entries: vec![
                (weight, claim.values.weight),
                (constant, claim.values.constant),
            ],
            bytes: Self::encode(0, fields),
        })
    }

    fn folded(claim: &FoldedPallasClaim, sizes: Sizes) -> Result<Self, PallasFoldError> {
        if claim.point.len() != sizes.bits + 1 {
            return Err(PallasFoldError::Shape);
        }
        Ok(Self {
            tau: claim.tau.clone(),
            products: claim.products.clone(),
            eta: claim.eta,
            entries: vec![(claim.point.clone(), claim.value)],
            bytes: Self::encode(1, claim.values().fields()),
        })
    }
}

enum Stream<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

/// The transcript of a fold and the bytes of its proof.
struct Io<'a> {
    transcript: Blake3Transcript,
    stream: Stream<'a>,
}

impl<'a> Io<'a> {
    /// The work for one challenge: the work of the fold of the gate claims.
    const WORK_BITS: u32 = 2;
    /// The bytes of one challenge.
    const CHALLENGE_BYTES: usize = 31;

    /// The transcript absorbs the key, the sizes and each input in full.
    fn new(key: &Key, sizes: Sizes, views: &[View], stream: Stream<'a>) -> Self {
        let mut transcript = key.beep.transcript(DOMAIN);
        transcript.absorb_slice(&key.digest);
        transcript.absorb_slice(&[
            sizes.bits as u8,
            sizes.equations as u8,
            sizes.products as u8,
        ]);
        transcript.absorb_slice(&(views.len() as u64).to_le_bytes());
        for view in views {
            transcript.absorb_slice(&view.bytes);
        }
        Self { transcript, stream }
    }

    /// Send (prover) or read (verifier) one field element and absorb it.
    fn field(&mut self, produce: impl FnOnce() -> Fp) -> Option<Fp> {
        let value = match &mut self.stream {
            Stream::Prove(bytes) => {
                let value = produce();
                bytes.extend_from_slice(value.to_repr().as_ref());
                value
            }
            Stream::Verify(bytes) => {
                let (value, rest) = bytes.split_at_checked(32)?;
                *bytes = rest;
                Option::<Fp>::from(Fp::from_repr(value.try_into().ok()?))?
            }
        };
        absorb(&mut self.transcript, value);
        Some(value)
    }

    /// One challenge, after its work nonce of two bytes.
    fn challenge(&mut self) -> Option<Fp> {
        match &mut self.stream {
            Stream::Prove(bytes) => {
                let nonce = self.transcript.grind(Self::WORK_BITS);
                bytes.extend_from_slice(&u16::try_from(nonce).ok()?.to_le_bytes());
            }
            Stream::Verify(bytes) => {
                let (nonce, rest) = bytes.split_at_checked(2)?;
                *bytes = rest;
                let nonce = u64::from(u16::from_le_bytes(nonce.try_into().ok()?));
                self.transcript.check_work(nonce, Self::WORK_BITS)?;
            }
        }
        // A challenge is an integer of 31 transcript bytes. It is below
        // `2^248`, so it is below the modulus, and its 32 bytes with a
        // last zero byte are its canonical form. A circuit that checks a
        // fold reads it with one cell and needs no reduction.
        let mut repr = [0u8; 32];
        self.transcript
            .fill_sampling_bytes(&mut repr[..Self::CHALLENGE_BYTES]);
        Option::<Fp>::from(Fp::from_repr(repr))
    }

    /// One round: the two coefficients and the challenge. Return the
    /// challenge and the next claim.
    fn round(&mut self, claim: Fp, produce: impl FnOnce() -> [Fp; 2]) -> Option<(Fp, Fp)> {
        // The verifier reads both coefficients. It makes none.
        let made = match &self.stream {
            Stream::Prove(_) => produce(),
            Stream::Verify(_) => [Fp::ZERO; 2],
        };
        let c0 = self.field(|| made[0])?;
        let c2 = self.field(|| made[1])?;
        let at = self.challenge()?;
        Some((at, eval_round(claim, [c0, c2], at)))
    }
}

/// eq(a, b) for two points.
fn eq_at(a: &[Fp], b: &[Fp]) -> Fp {
    a.iter().zip(b).fold(Fp::ONE, |all, (&x, &y)| {
        all * (Fp::ONE - x - y + (x * y).double())
    })
}

/// The powers `x, x^2, ...` of a challenge.
fn powers(x: Fp, count: usize) -> Vec<Fp> {
    std::iter::successors(Some(x), |&power| Some(power * x))
        .take(count)
        .collect()
}

/// The equality weights of a point as two half tables. The weight of an
/// index is the product of one entry of each table.
struct Halves {
    low: Vec<Fp>,
    high: Vec<Fp>,
    shift: usize,
}

impl Halves {
    fn new(point: &[Fp]) -> Self {
        let shift = point.len() / 2;
        Self {
            low: eq_table(&point[..shift]),
            high: eq_table(&point[shift..]),
            shift,
        }
    }

    #[inline]
    fn at(&self, index: usize) -> Fp {
        self.low[index & ((1 << self.shift) - 1)] * self.high[index >> self.shift]
    }
}

/// A vector with few entries that are not zero: the index and the value
/// of each entry, in rising order of the index.
///
/// EXPERIMENT (prover memory): the vector has one buffer. `new` and `fold`
/// write in that buffer, so a round does not hold two copies.
struct Sparse {
    entries: Vec<(usize, Fp)>,
}

impl Sparse {
    fn new(mut entries: Vec<(usize, Fp)>) -> Self {
        // EXPERIMENT (engineering pass): the sort runs on the threads of
        // the pool. The entries of one index are next to each other after
        // any sort by the index, and the loop below adds them. An addition
        // in the field is exact, so the order of the terms does not change
        // the sum.
        #[cfg(feature = "multicore")]
        entries.par_sort_unstable_by_key(|entry| entry.0);
        #[cfg(not(feature = "multicore"))]
        entries.sort_unstable_by_key(|entry| entry.0);
        // Add the entries of one index. The write position is not after
        // the read position.
        let mut kept = 0;
        for read in 0..entries.len() {
            let (at, value) = entries[read];
            if kept > 0 && entries[kept - 1].0 == at {
                entries[kept - 1].1 += value;
            } else {
                entries[kept] = (at, value);
                kept += 1;
            }
        }
        entries.truncate(kept);
        Self { entries }
    }

    /// EXPERIMENT (engineering pass): ranges of the entries for the threads
    /// of the pool, in order. No range ends inside a pair: a pair holds an
    /// even index `2 m` and the odd index `2 m + 1` after it, and a bound at
    /// the odd entry of such a pair moves one entry up. An even entry is
    /// always the first entry of its pair, so the pairs of a walk from the
    /// start of each range are the pairs of the walk from entry zero.
    fn ranges(&self) -> Vec<std::ops::Range<usize>> {
        let len = self.entries.len();
        let parts = parallel::parts(len);
        let mut bounds = Vec::with_capacity(parts + 1);
        bounds.push(0);
        for k in 1..parts {
            let mut at = len * k / parts;
            if at > 0
                && at < len
                && self.entries[at].0 & 1 == 1
                && self.entries[at - 1].0 == self.entries[at].0 ^ 1
            {
                at += 1;
            }
            let last = *bounds.last().expect("the first bound");
            bounds.push(at.clamp(last, len));
        }
        bounds.push(len);
        bounds.windows(2).map(|pair| pair[0]..pair[1]).collect()
    }

    /// For each table of weights in `rest`, the sums of `weight * low` and
    /// of `weight * (high - low)` over the pairs of entries `(2 m, 2 m + 1)`
    /// with an entry that is not zero, where `weight` is the weight of `m`.
    ///
    /// EXPERIMENT (engineering pass): the ranges of entries run on the
    /// threads of the pool. An addition in the field is exact, so the sums
    /// are the sums of the serial walk.
    fn pair_sums(&self, rest: &[Halves]) -> Vec<[Fp; 2]> {
        let range_sums = |range: std::ops::Range<usize>| {
            let mut sums = vec![[Fp::ZERO; 2]; rest.len()];
            let mut i = range.start;
            while i < range.end {
                let (pair, low, high, read) = pair_at(&self.entries, i);
                for (sum, rest) in sums.iter_mut().zip(rest) {
                    let weight = rest.at(pair);
                    sum[0] += weight * low;
                    sum[1] += weight * (high - low);
                }
                i += read;
            }
            sums
        };
        let add = |mut left: Vec<[Fp; 2]>, right: Vec<[Fp; 2]>| {
            for (left, right) in left.iter_mut().zip(right) {
                left[0] += right[0];
                left[1] += right[1];
            }
            left
        };
        let ranges = self.ranges();
        #[cfg(feature = "multicore")]
        let all = ranges.into_par_iter().map(range_sums).reduce_with(add);
        #[cfg(not(feature = "multicore"))]
        let all = ranges.into_iter().map(range_sums).reduce(add);
        all.unwrap_or_else(|| vec![[Fp::ZERO; 2]; rest.len()])
    }

    /// Bind the lowest variable to `at`. Each pair reads one or two
    /// entries and writes one, so the write position is not after the read
    /// position.
    ///
    /// EXPERIMENT (engineering pass): each range of entries folds in place
    /// on a thread of the pool and writes its pairs from its first entry.
    /// Then the folded ranges move down, in order, so the vector holds the
    /// entries of the serial fold.
    fn fold(&mut self, at: Fp) {
        let ranges = self.ranges();
        let fold_range = |entries: &mut [(usize, Fp)]| {
            let mut kept = 0;
            let mut i = 0;
            while i < entries.len() {
                let (pair, low, high, read) = pair_at(entries, i);
                entries[kept] = (pair, low + at * (high - low));
                kept += 1;
                i += read;
            }
            kept
        };
        let mut pieces = Vec::with_capacity(ranges.len());
        let mut rest = self.entries.as_mut_slice();
        for range in &ranges {
            let (piece, later) = rest.split_at_mut(range.len());
            pieces.push(piece);
            rest = later;
        }
        #[cfg(feature = "multicore")]
        let kept: Vec<usize> = pieces.into_par_iter().map(fold_range).collect();
        #[cfg(not(feature = "multicore"))]
        let kept: Vec<usize> = pieces.into_iter().map(fold_range).collect();
        let mut write = 0;
        for (range, kept) in ranges.iter().zip(kept) {
            self.entries
                .copy_within(range.start..range.start + kept, write);
            write += kept;
        }
        self.entries.truncate(write);
    }

    /// The value of the entry with index zero.
    fn first(&self) -> Fp {
        match self.entries.first() {
            Some(&(0, value)) => value,
            _ => Fp::ZERO,
        }
    }
}

/// The pair that starts at entry `i`: the index `m` of the pair
/// `(2 m, 2 m + 1)`, its two values, and the number of entries read.
fn pair_at(entries: &[(usize, Fp)], i: usize) -> (usize, Fp, Fp, usize) {
    let (at, value) = entries[i];
    if at & 1 == 1 {
        return (at >> 1, Fp::ZERO, value, 1);
    }
    match entries.get(i + 1) {
        Some(&(next, high)) if next == at | 1 => (at >> 1, value, high, 2),
        _ => (at >> 1, value, Fp::ZERO, 1),
    }
}

/// The result of a sumcheck on tables: the point, the last claim and the
/// end value of each pair of tables.
type PairEnds = (Vec<Fp>, Fp, Vec<(Fp, Fp)>);

/// A sumcheck on a sum of products of two tables.
fn sum_pairs(
    io: &mut Io<'_>,
    variables: usize,
    mut claim: Fp,
    mut pairs: Vec<(Vec<Fp>, Vec<Fp>)>,
) -> Option<PairEnds> {
    let mut point = Vec::with_capacity(variables);
    for _ in 0..variables {
        let (at, next) = io.round(claim, || {
            pairs.iter().fold([Fp::ZERO; 2], |sum, (left, right)| {
                let [constant, quadratic] = dot_round(left, right);
                [sum[0] + constant, sum[1] + quadratic]
            })
        })?;
        claim = next;
        pairs = pairs
            .into_iter()
            .map(|(left, right)| (fold(left, at), fold(right, at)))
            .collect();
        point.push(at);
    }
    let ends = pairs
        .iter()
        .map(|(left, right)| (left[0], right[0]))
        .collect();
    Some((point, claim, ends))
}

/// The rounds of a sumcheck for the verifier: the point and the last claim.
fn read_rounds(io: &mut Io<'_>, variables: usize, mut claim: Fp) -> Option<(Vec<Fp>, Fp)> {
    let mut point = Vec::with_capacity(variables);
    for _ in 0..variables {
        let (at, next) = io.round(claim, || [Fp::ZERO; 2])?;
        claim = next;
        point.push(at);
    }
    Some((point, claim))
}

impl Key {
    /// The sizes of the Pallas matrices, for a key that this fold covers.
    fn pallas_fold_sizes(&self) -> Result<Sizes, PallasFoldError> {
        if !self.defers_pallas() {
            Err(PallasFoldError::NoSplit)
        } else if !self.relation.lookups.is_empty() {
            Err(PallasFoldError::Lookups)
        } else if self.factored.is_some() {
            Err(PallasFoldError::Factored)
        } else if self.chunks.is_none() {
            Err(PallasFoldError::NoBitLayout)
        } else if !self.relation.bit_products.is_empty() || !self.relation.selections.is_empty() {
            Err(PallasFoldError::Separated)
        } else {
            Ok(Sizes {
                bits: self.bit_log(),
                equations: arity(self.relation.equations.len()),
                products: arity(self.relation.products.len()),
            })
        }
    }

    /// The inputs of a fold as claims on the matrices of this key.
    fn pallas_views(
        &self,
        sizes: Sizes,
        inputs: &[PallasFoldInput<'_>],
    ) -> Result<Vec<View>, PallasFoldError> {
        if inputs.is_empty() {
            return Err(PallasFoldError::NoClaims);
        }
        inputs
            .iter()
            .map(|input| {
                let view = match input {
                    PallasFoldInput::Proof(claims) => {
                        // A proof with a gate claim names its key there.
                        if claims
                            .gates
                            .as_ref()
                            .is_some_and(|gates| gates.key != self.digest)
                        {
                            return Err(PallasFoldError::OtherKey);
                        }
                        let claim = claims.pallas.as_ref().ok_or(PallasFoldError::NoClaims)?;
                        View::proof(claim, sizes)?
                    }
                    PallasFoldInput::Folded(claim) => {
                        if claim.key != self.digest {
                            return Err(PallasFoldError::OtherKey);
                        }
                        View::folded(claim, sizes)?
                    }
                };
                if view.tau.len() != sizes.equations || view.products.len() != sizes.products {
                    return Err(PallasFoldError::Shape);
                }
                Ok(view)
            })
            .collect()
    }

    /// The slot weights and the constant of a matrix point: the code of
    /// `settle_pallas` for a key with no lookup.
    fn pallas_batch(&self, tau: &[Fp], products: &[Fp], eta: Fp) -> Batch {
        let relation = &self.relation;
        let equations = eq_table(tau);
        let coordinate_mix = tau.first().copied().unwrap_or(Fp::ZERO);
        let mut words = vec![Fp::ZERO; relation.slots.len()];
        let mut constant = Fp::ZERO;
        for (equation, &weight) in relation.equations.iter().zip(&equations) {
            constant += weight * equation.constant;
            for &(slot, coefficient) in &equation.linear {
                words[slot as usize] += weight * coefficient;
            }
        }
        let mut batch = Batch {
            equations,
            coordinate_mix,
            words,
            constant,
            lookups: Vec::new(),
        };
        batch.project(&relation.products, products, eta);
        batch
    }

    /// The value of the extended bit weights of a matrix point at a point
    /// of `bits + 1` coordinates. `None` for a key with no Pallas bit
    /// layout.
    fn pallas_extended_value(
        &self,
        tau: &[Fp],
        products: &[Fp],
        eta: Fp,
        point: &[Fp],
    ) -> Option<Fp> {
        let chunks = self.chunks.as_ref()?;
        let batch = self.pallas_batch(tau, products, eta);
        let (last, bits) = point.split_last()?;
        let weight = chunks.evaluate(&chunks.word_weights(&batch.words), bits);
        let index = bits.iter().fold(*last, |all, &at| all * (Fp::ONE - at));
        Some((Fp::ONE - last) * weight + index * batch.constant)
    }

    /// The extended bit weights of a matrix point as a sparse vector.
    fn pallas_extended_vector(&self, view: &View, sizes: Sizes) -> Option<Sparse> {
        let chunks = self.chunks.as_ref()?;
        let batch = self.pallas_batch(&view.tau, &view.products, view.eta);
        let bits = chunks.words().map(|(word, _, _)| usize::from(word.width));
        let mut entries = Vec::with_capacity(bits.sum::<usize>() + 1);
        for (word, slot, basis) in chunks.words() {
            let mut weight = batch.words[slot] * basis;
            for i in 0..usize::from(word.width) {
                entries.push((word.bit + i, weight));
                weight = weight.double();
            }
        }
        entries.push((1 << sizes.bits, batch.constant));
        Some(Sparse::new(entries))
    }

    /// The value of the interval polynomial of each slot at a point of the
    /// bits: `sum_i 2^i eq(point, first bit + i)` over the bits of the slot.
    fn pallas_slot_values(&self, point: &[Fp]) -> Option<Vec<Fp>> {
        let chunks = self.chunks.as_ref()?;
        let weights = Halves::new(point);
        let mut slots = vec![Fp::ZERO; self.relation.slots.len()];
        for (word, slot, basis) in chunks.words() {
            let value = (0..usize::from(word.width))
                .rev()
                .fold(Fp::ZERO, |value, i| {
                    value.double() + weights.at(word.bit + i)
                });
            slots[slot] += basis * value;
        }
        Some(slots)
    }

    /// The prover of a fold. `None` when a work nonce does not fit.
    ///
    /// With `forced`, the prover makes the two end checks of the verifier
    /// pass also when an input claim is false: it moves the difference
    /// into the first value that it sends for the bits and into the value
    /// of the row of `A`. The claim of such a fold is false. For true
    /// inputs the difference is zero and the proof is the honest proof.
    fn pallas_fold_prove(
        &self,
        sizes: Sizes,
        views: &[View],
        forced: bool,
    ) -> Option<(Vec<u8>, FoldedPallasClaim)> {
        let relation = &self.relation;
        let mut io = Io::new(self, sizes, views, Stream::Prove(Vec::new()));

        // The bits: one sumcheck over the extended vectors of all inputs.
        let lambda = io.challenge()?;
        let count = views.iter().map(|view| view.entries.len()).sum();
        // The scale of each claim: its power of lambda times the equality
        // weight of the bound coordinates of its point.
        let mut scales = powers(lambda, count);
        let mut claim = views
            .iter()
            .flat_map(|view| &view.entries)
            .zip(&scales)
            .fold(Fp::ZERO, |sum, ((_, value), &scale)| sum + scale * value);
        let mut vectors: Vec<Sparse> = views
            .iter()
            .map(|view| self.pallas_extended_vector(view, sizes))
            .collect::<Option<_>>()?;
        let mut point = Vec::with_capacity(sizes.bits + 1);
        for round in 0..=sizes.bits {
            let (at, next) = io.round(claim, || {
                let mut coefficients = [Fp::ZERO; 2];
                let mut scales = scales.iter();
                for (view, vector) in views.iter().zip(&vectors) {
                    // For each claim of this input: the sums of the low
                    // values and of the differences, with the equality
                    // weights of the coordinates that are not bound yet.
                    let rest: Vec<Halves> = view
                        .entries
                        .iter()
                        .map(|(point, _)| Halves::new(&point[round + 1..]))
                        .collect();
                    let sums = vector.pair_sums(&rest);
                    for ((point, _), sum) in view.entries.iter().zip(sums) {
                        let scale = *scales.next().expect("a scale for each claim");
                        let x = point[round];
                        // ((1 - x) + (2 x - 1) t) (sum[0] + sum[1] t)
                        coefficients[0] += scale * (Fp::ONE - x) * sum[0];
                        coefficients[1] += scale * (x.double() - Fp::ONE) * sum[1];
                    }
                }
                coefficients
            })?;
            claim = next;
            let mut scales = scales.iter_mut();
            for view in views {
                for (point, _) in &view.entries {
                    let x = point[round];
                    *scales.next().expect("a scale for each claim") *=
                        Fp::ONE - x - at + (x * at).double();
                }
            }
            for vector in &mut vectors {
                vector.fold(at);
            }
            point.push(at);
        }
        // The value of each extended vector at the common point.
        let mut values: Vec<Fp> = vectors.iter().map(Sparse::first).collect();
        if forced {
            // The weight of each input in the end check of the verifier.
            let mut scale = scales.iter();
            let at: Vec<Fp> = views
                .iter()
                .map(|view| scale.by_ref().take(view.entries.len()).sum())
                .collect();
            let expected = values
                .iter()
                .zip(&at)
                .fold(Fp::ZERO, |sum, (&value, &at)| sum + value * at);
            if let Some(inverse) = Option::<Fp>::from(at[0].invert()) {
                values[0] += (claim - expected) * inverse;
            }
        }
        let mut weights = Vec::with_capacity(views.len());
        for value in values {
            weights.push(io.field(|| value)?);
        }

        // The three row vectors of the matrices at the common point.
        let (last, bits) = point.split_last()?;
        let slots = self.pallas_slot_values(bits)?;
        let scale = Fp::ONE - last;
        let index = bits.iter().fold(*last, |all, &at| all * (Fp::ONE - at));
        let form = |form: &[(u32, Fp)]| {
            scale
                * form.iter().fold(Fp::ZERO, |sum, &(slot, coefficient)| {
                    sum + coefficient * slots[slot as usize]
                })
        };
        let mut a = vec![Fp::ZERO; 1 << sizes.equations];
        for (value, equation) in a.iter_mut().zip(&relation.equations) {
            *value = form(&equation.linear) + index * equation.constant;
        }
        let mut l = vec![Fp::ZERO; 1 << sizes.products];
        let mut c = vec![Fp::ZERO; 1 << sizes.products];
        for ((left, right), term) in l.iter_mut().zip(&mut c).zip(&relation.products) {
            *left = form(&term.factors.left);
            *right = term.factors.coefficient * form(&term.factors.right);
        }

        // The products.
        let nu = powers(io.challenge()?, views.len());
        let tau: Vec<Vec<Fp>> = views.iter().map(|view| eq_table(&view.tau)).collect();
        let mut equation_weights = vec![Fp::ZERO; 1 << sizes.equations];
        for (table, &nu) in tau.iter().zip(&nu) {
            for (weight, &entry) in equation_weights.iter_mut().zip(table) {
                *weight += nu * entry;
            }
        }
        let linear = a
            .iter()
            .zip(&equation_weights)
            .fold(Fp::ZERO, |sum, (&a, &weight)| sum + a * weight);
        let linear = io.field(|| linear)?;
        let claim = nu
            .iter()
            .zip(&weights)
            .fold(-linear, |sum, (&nu, &weight)| sum + nu * weight);
        let mut left_weights = vec![Fp::ZERO; 1 << sizes.products];
        let mut pairs = Vec::with_capacity(views.len() + 1);
        for ((view, table), &nu) in views.iter().zip(&tau).zip(&nu) {
            let rho = eq_table(&view.products);
            for (weight, &entry) in left_weights.iter_mut().zip(&rho) {
                *weight += nu * view.eta * entry;
            }
            // The right factors of this input: the row of `C` times the
            // equality weight of the equation of each term.
            let mut right = vec![Fp::ZERO; 1 << sizes.products];
            for ((value, &c), term) in right.iter_mut().zip(&c).zip(&relation.products) {
                *value = c * table[term.equation];
            }
            let scale = nu * view.eta.square();
            pairs.push((right, rho.into_iter().map(|entry| scale * entry).collect()));
        }
        pairs.insert(0, (l, left_weights));
        let (rho, last, ends) = sum_pairs(&mut io, sizes.products, claim, pairs)?;
        let left = io.field(|| ends[0].0)?;
        let right_claim = last - left * ends[0].1;

        // The equations.
        let omega = io.challenge()?;
        let terms = eq_table(&rho);
        let mut d = vec![Fp::ZERO; 1 << sizes.equations];
        for ((&c, &weight), term) in c.iter().zip(&terms).zip(&relation.products) {
            d[term.equation] += weight * c;
        }
        let mut right_weights = vec![Fp::ZERO; 1 << sizes.equations];
        for ((view, table), &nu) in views.iter().zip(&tau).zip(&nu) {
            let scale = omega * nu * view.eta.square() * eq_at(&view.products, &rho);
            for (weight, &entry) in right_weights.iter_mut().zip(table) {
                *weight += scale * entry;
            }
        }
        let pairs = vec![(a, equation_weights), (d, right_weights)];
        let claim = linear + omega * right_claim;
        let (tau, last, ends) = sum_pairs(&mut io, sizes.equations, claim, pairs)?;
        let mut a = ends[0].0;
        if forced {
            let expected = a * ends[0].1 + ends[1].0 * ends[1].1;
            if let Some(inverse) = Option::<Fp>::from(ends[0].1.invert()) {
                a += (last - expected) * inverse;
            }
        }
        let a = io.field(|| a)?;
        let d = io.field(|| ends[1].0)?;
        let eta = io.challenge()?;
        let Stream::Prove(bytes) = io.stream else {
            return None;
        };
        Some((
            bytes,
            FoldedPallasClaim {
                tau,
                products: rho,
                eta,
                point,
                value: a + eta * (left + eta * d),
                key: self.digest,
            },
        ))
    }

    /// The verifier of a fold. It reads no entry of a matrix.
    fn pallas_fold_check(
        &self,
        sizes: Sizes,
        views: &[View],
        proof: &[u8],
    ) -> Option<FoldedPallasClaim> {
        let mut io = Io::new(self, sizes, views, Stream::Verify(proof));

        // The bits.
        let lambda = io.challenge()?;
        let count = views.iter().map(|view| view.entries.len()).sum();
        let scales = powers(lambda, count);
        let claim = views
            .iter()
            .flat_map(|view| &view.entries)
            .zip(&scales)
            .fold(Fp::ZERO, |sum, ((_, value), &scale)| sum + scale * value);
        let (point, last) = read_rounds(&mut io, sizes.bits + 1, claim)?;
        let mut weights = Vec::with_capacity(views.len());
        for _ in views {
            weights.push(io.field(|| Fp::ZERO)?);
        }
        let mut scale = scales.iter();
        let mut expected = Fp::ZERO;
        for (view, &weight) in views.iter().zip(&weights) {
            let at = view.entries.iter().fold(Fp::ZERO, |sum, (entry, _)| {
                sum + *scale.next().expect("a scale for each claim") * eq_at(entry, &point)
            });
            expected += at * weight;
        }
        if last != expected {
            return None;
        }

        // The products.
        let nu = powers(io.challenge()?, views.len());
        let linear = io.field(|| Fp::ZERO)?;
        let claim = nu
            .iter()
            .zip(&weights)
            .fold(-linear, |sum, (&nu, &weight)| sum + nu * weight);
        let (rho, last) = read_rounds(&mut io, sizes.products, claim)?;
        let left = io.field(|| Fp::ZERO)?;
        // The equality weight of the product point of each input.
        let terms: Vec<Fp> = views
            .iter()
            .map(|view| eq_at(&view.products, &rho))
            .collect();
        let left_weight = views
            .iter()
            .zip(&nu)
            .zip(&terms)
            .fold(Fp::ZERO, |sum, ((view, &nu), &term)| {
                sum + nu * view.eta * term
            });
        let right_claim = last - left * left_weight;

        // The equations.
        let omega = io.challenge()?;
        let (tau, last) = read_rounds(&mut io, sizes.equations, linear + omega * right_claim)?;
        let a = io.field(|| Fp::ZERO)?;
        let d = io.field(|| Fp::ZERO)?;
        let mut a_weight = Fp::ZERO;
        let mut d_weight = Fp::ZERO;
        for ((view, &nu), &term) in views.iter().zip(&nu).zip(&terms) {
            let equation = nu * eq_at(&view.tau, &tau);
            a_weight += equation;
            d_weight += equation * view.eta.square() * term;
        }
        if last != a * a_weight + omega * d * d_weight {
            return None;
        }
        let eta = io.challenge()?;
        let Stream::Verify(rest) = io.stream else {
            return None;
        };
        rest.is_empty().then(|| FoldedPallasClaim {
            tau,
            products: rho,
            eta,
            point,
            value: a + eta * (left + eta * d),
            key: self.digest,
        })
    }

    /// Reduce the Pallas claims of several proofs of this key, or the
    /// claims of earlier folds, to one claim.
    pub fn fold_pallas(
        &self,
        inputs: &[PallasFoldInput<'_>],
    ) -> Result<(PallasFoldProof, FoldedPallasClaim), PallasFoldError> {
        let sizes = self.pallas_fold_sizes()?;
        let views = self.pallas_views(sizes, inputs)?;
        let (proof, claim) = self
            .pallas_fold_prove(sizes, &views, false)
            .ok_or(PallasFoldError::Nonce)?;
        Ok((PallasFoldProof(proof), claim))
    }

    /// For negative tests: a prover of a fold that makes the checks of
    /// `check_fold_pallas` pass also for a false input claim. The claim of
    /// such a fold is false, so it does not settle. For true inputs this
    /// is `fold_pallas`.
    pub fn fold_pallas_forced(
        &self,
        inputs: &[PallasFoldInput<'_>],
    ) -> Result<(PallasFoldProof, FoldedPallasClaim), PallasFoldError> {
        let sizes = self.pallas_fold_sizes()?;
        let views = self.pallas_views(sizes, inputs)?;
        let (proof, claim) = self
            .pallas_fold_prove(sizes, &views, true)
            .ok_or(PallasFoldError::Nonce)?;
        Ok((PallasFoldProof(proof), claim))
    }

    /// Check a fold of Pallas claims. The result is the one claim that
    /// stays open. This reads no entry of a matrix.
    pub fn check_fold_pallas(
        &self,
        inputs: &[PallasFoldInput<'_>],
        proof: &PallasFoldProof,
    ) -> Result<FoldedPallasClaim, PallasFoldError> {
        let sizes = self.pallas_fold_sizes()?;
        let views = self.pallas_views(sizes, inputs)?;
        self.pallas_fold_check(sizes, &views, &proof.0)
            .ok_or(PallasFoldError::Rejected)
    }

    /// Evaluate the Pallas matrices and check the claim of a fold.
    pub fn settle_folded_pallas(&self, claim: &FoldedPallasClaim) -> bool {
        self.pallas_fold_sizes().is_ok_and(|sizes| {
            claim.key == self.digest
                && claim.tau.len() == sizes.equations
                && claim.products.len() == sizes.products
                && claim.point.len() == sizes.bits + 1
                && self.pallas_extended_value(&claim.tau, &claim.products, claim.eta, &claim.point)
                    == Some(claim.value)
        })
    }

    /// The true claim at a chosen point: this evaluates the matrices. A
    /// line of folds can start from it. `value` of the input is not read.
    pub fn pallas_claim_at(
        &self,
        at: &FoldedPallasValues,
    ) -> Result<FoldedPallasClaim, PallasFoldError> {
        let sizes = self.pallas_fold_sizes()?;
        if at.tau.len() != sizes.equations
            || at.products.len() != sizes.products
            || at.point.len() != sizes.bits + 1
        {
            return Err(PallasFoldError::Shape);
        }
        Ok(FoldedPallasClaim {
            tau: at.tau.clone(),
            products: at.products.clone(),
            eta: at.eta,
            point: at.point.clone(),
            value: self
                .pallas_extended_value(&at.tau, &at.products, at.eta, &at.point)
                .ok_or(PallasFoldError::NoBitLayout)?,
            key: self.digest,
        })
    }

    /// EXPERIMENT (random start claim): a true claim on the Pallas
    /// matrices of this key at a random point, from random bytes of the
    /// system. A line of folds starts from it.
    pub fn random_pallas_start_claim(&self) -> Result<FoldedPallasClaim, PallasFoldError> {
        let seed = super::start_claim::system_seed().ok_or(PallasFoldError::Randomness)?;
        self.pallas_start_claim_from_seed(&seed)
    }

    /// A true claim on the Pallas matrices of this key at the point of a
    /// seed. The seed must be secret and new for each line.
    pub fn pallas_start_claim_from_seed(
        &self,
        seed: &[u8; 32],
    ) -> Result<FoldedPallasClaim, PallasFoldError> {
        let sizes = self.pallas_fold_sizes()?;
        let mut stream =
            super::start_claim::stream(seed, b"Halo2 BitZ start claim on the Pallas matrices v1");
        let mut many = |count: usize| {
            (0..count)
                .map(|_| {
                    let mut bytes = [0; 64];
                    stream.fill(&mut bytes);
                    Fp::from_uniform_bytes(&bytes)
                })
                .collect::<Vec<_>>()
        };
        self.pallas_claim_at(&FoldedPallasValues {
            tau: many(sizes.equations),
            products: many(sizes.products),
            eta: many(1)[0],
            point: many(sizes.bits + 1),
            value: Fp::ZERO,
        })
    }

    /// A folded Pallas claim on the matrices of this key from plain
    /// values. No fold check has made it. `Key::settle_folded_pallas`
    /// tells if it is true.
    pub fn folded_pallas_from_values(&self, values: &FoldedPallasValues) -> FoldedPallasClaim {
        FoldedPallasClaim {
            tau: values.tau.clone(),
            products: values.products.clone(),
            eta: values.eta,
            point: values.point.clone(),
            value: values.value,
            key: self.digest,
        }
    }

    /// The sizes of the Pallas matrices as logarithms: the bits of the bit
    /// sumcheck, the equations and the product terms. `None` for a key
    /// that the fold of Pallas claims does not cover.
    pub fn pallas_matrix_sizes(&self) -> Option<[usize; 3]> {
        self.pallas_fold_sizes()
            .ok()
            .map(|sizes| [sizes.bits, sizes.equations, sizes.products])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        plonk::{
            bitz::{BinaryCircuitBuilder, BinaryWire, OpeningProfile, Proof},
            Advice, Circuit, Column, ConstraintSystem, Error, Expression, Instance, Selector,
        },
        poly::Rotation,
    };

    const ROWS: usize = 6;

    /// Rows with the gate `x * y = z + 5`. The cells `x` and `y` of row 0
    /// and the cell `x` of row 1 are bits of the binary circuit. The cell
    /// `z` of the last row is public.
    #[derive(Default)]
    struct Products([bool; 2]);

    impl Products {
        fn rows(&self) -> Vec<[Fp; 3]> {
            let [a, b] = self.0.map(|bit| Fp::from(u64::from(bit)));
            (0..ROWS as u64)
                .map(|row| {
                    let (x, y) = match row {
                        0 => (a, b),
                        1 => (a * b, Fp::from(11)),
                        _ => (Fp::from(row * 1000 + 3), Fp::from(row * row + 77) + a),
                    };
                    [x, y, x * y - Fp::from(5)]
                })
                .collect()
        }
    }

    impl Circuit<Fp> for Products {
        type Config = ([Column<Advice>; 3], Column<Instance>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let advice = [(); 3].map(|_| meta.advice_column());
            let instance = meta.instance_column();
            let selector = meta.selector();
            for column in advice {
                meta.enable_equality(column);
            }
            meta.enable_equality(instance);
            meta.create_gate("product", |meta| {
                let q = meta.query_selector(selector);
                let [x, y, z] = advice.map(|column| meta.query_advice(column, Rotation::cur()));
                [q * (x * y - z - Expression::Constant(Fp::from(5)))]
            });
            (advice, instance, selector)
        }

        fn synthesize(
            &self,
            (advice, instance, selector): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let output = layouter.assign_region(
                || "products",
                |mut region| {
                    let mut last = None;
                    for (row, values) in self.rows().into_iter().enumerate() {
                        selector.enable(&mut region, row)?;
                        for (column, value) in advice.into_iter().zip(values) {
                            let cell = region.assign_advice(
                                || "cell",
                                column,
                                row,
                                || Value::known(value),
                            )?;
                            last = Some(cell.cell());
                        }
                    }
                    Ok(last.expect("a row"))
                },
            )?;
            layouter.constrain_instance(output, instance, 0)
        }
    }

    fn key(ladder: &str, gates: usize) -> Key {
        let mut builder = BinaryCircuitBuilder::new();
        let a = builder.input().unwrap();
        let b = builder.input().unwrap();
        let c = builder.and(&a, &b).unwrap();
        let mut wire = builder.xor(&c, &BinaryWire::constant(true)).unwrap();
        for _ in 0..gates {
            let not = builder.xor(&wire, &BinaryWire::constant(true)).unwrap();
            let and = builder.and(&not, &a).unwrap();
            wire = builder.xor(&and, &b).unwrap();
        }
        builder.bind((0, 0), &[a]).unwrap();
        builder.bind((1, 0), &[b]).unwrap();
        builder.bind((0, 1), &[c]).unwrap();
        Key::from_circuit_with_binary(
            5,
            &Products::default(),
            b"pallas fold test",
            None,
            builder.build(),
            OpeningProfile {
                ladder,
                row_log: None,
                recursive_k: 3,
                query_grinding: 0,
                final_log: 0,
            },
        )
        .unwrap()
    }

    fn prove(key: &Key, a: bool, b: bool) -> (Fp, Proof) {
        let circuit = Products([a, b]);
        let instance = circuit.rows()[ROWS - 1][2];
        let proof = key
            .prove_circuit_with_binary(&circuit, &[&[instance]], &[a, b])
            .unwrap();
        (instance, Proof::from_bytes(key, &proof.to_bytes()).unwrap())
    }

    fn claims(key: &Key, a: bool, b: bool) -> Claims {
        let (instance, proof) = prove(key, a, b);
        let claims = key.verify_core(&[&[instance]], &proof).unwrap();
        assert!(key.settle(&claims));
        claims
    }

    /// The prover runs the protocol on the inputs. Tell if the verifier
    /// accepts the fold and the claim of the fold settles.
    ///
    /// A second prover makes the checks of the fold pass for any inputs.
    /// For true inputs it gives the same proof. For a false input the
    /// verifier accepts its fold, and the claim of the fold must not settle.
    fn fold_settles(key: &Key, inputs: &[PallasFoldInput<'_>]) -> bool {
        let (proof, folded) = key.fold_pallas(inputs).unwrap();
        let settles = key.check_fold_pallas(inputs, &proof).is_ok_and(|checked| {
            assert_eq!(checked.values(), folded.values());
            key.settle_folded_pallas(&checked)
        });
        let (forced_proof, forced) = key.fold_pallas_forced(inputs).unwrap();
        let checked = key.check_fold_pallas(inputs, &forced_proof).unwrap();
        assert_eq!(checked.values(), forced.values());
        assert_eq!(key.settle_folded_pallas(&checked), settles);
        assert_eq!(forced_proof.as_bytes() == proof.as_bytes(), settles);
        settles
    }

    #[test]
    fn fold_of_the_pallas_claims_of_several_proofs() {
        for ladder in [
            "beep:6-8+rtx+hints+defer+deferp",
            "beep:6-8+defer+deferp+lift7",
            "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3+lift7",
        ] {
            let key = key(ladder, 40);
            assert!(key.defers_pallas());
            assert!(!key.relation.products.is_empty());
            let all = [(true, true), (true, false), (false, true)].map(|(a, b)| claims(&key, a, b));
            let inputs: Vec<PallasFoldInput<'_>> = all.iter().map(PallasFoldInput::from).collect();

            // One input, two inputs, three inputs.
            for count in 1..=3 {
                assert!(fold_settles(&key, &inputs[..count]));
            }
            // A chain: the claim of a fold and the claim of a proof.
            let (proof, folded) = key.fold_pallas(&inputs[..2]).unwrap();
            let chain = [PallasFoldInput::from(&folded), inputs[2]];
            assert!(fold_settles(&key, &chain));
            let (chain_proof, chained) = key.fold_pallas(&chain).unwrap();
            assert!(key.settle_folded_pallas(&chained));
            // Two claims of folds.
            assert!(fold_settles(&key, &[(&folded).into(), (&chained).into()]));

            // A true claim at a chosen point, with no proof and no fold.
            let mut at = chained.values();
            at.eta += Fp::from(3);
            at.tau[0] = Fp::from(7);
            at.point[1] = Fp::from(9);
            let start = key.pallas_claim_at(&at).unwrap();
            assert!(key.settle_folded_pallas(&start));
            assert_ne!(start.values().value, chained.values().value);
            assert!(fold_settles(&key, &[(&start).into(), inputs[0]]));
            // EXPERIMENT (random start claim): the claim of a seed is
            // true, two seeds give two claims, and the same proof claim
            // after two start claims gives two accumulated claims.
            let starts =
                [[1; 32], [2; 32]].map(|seed| key.pallas_start_claim_from_seed(&seed).unwrap());
            assert_ne!(starts[0].values(), starts[1].values());
            assert_ne!(
                key.random_pallas_start_claim().unwrap().values(),
                key.random_pallas_start_claim().unwrap().values()
            );
            let after = starts.each_ref().map(|start| {
                assert!(key.settle_folded_pallas(start));
                let line = [start.into(), inputs[0]];
                assert!(fold_settles(&key, &line));
                key.fold_pallas(&line).unwrap().1.values()
            });
            assert_ne!(after[0], after[1]);
            // The values of a claim give the claim again.
            let again = key.folded_pallas_from_values(&chained.values());
            assert!(key.settle_folded_pallas(&again));

            // A false claim of a proof: the fold does not settle, also
            // when the prover runs the protocol on the false claim.
            type Change = fn(&mut PallasClaim);
            let changes: [Change; 6] = [
                |claim| claim.values.weight += Fp::ONE,
                |claim| claim.values.constant += Fp::ONE,
                |claim| claim.tau[0] += Fp::ONE,
                |claim| *claim.products.last_mut().unwrap() += Fp::ONE,
                |claim| claim.eta += Fp::ONE,
                |claim| claim.bits[3] += Fp::ONE,
            ];
            for change in changes {
                let mut false_claims = claims(&key, true, true);
                change(false_claims.pallas.as_mut().unwrap());
                assert!(!key.settle(&false_claims));
                assert!(!fold_settles(&key, &[(&false_claims).into(), inputs[1]]));
                assert!(!fold_settles(
                    &key,
                    &[(&folded).into(), (&false_claims).into()]
                ));
                // The proof of the fold of the true claims does not fit.
                assert!(!key
                    .check_fold_pallas(&[(&false_claims).into(), inputs[1]], &proof)
                    .is_ok_and(|claim| key.settle_folded_pallas(&claim)));
            }
            // A false claim of a fold.
            type FoldedChange = fn(&mut FoldedPallasClaim);
            let changes: [FoldedChange; 5] = [
                |claim| claim.value += Fp::ONE,
                |claim| claim.tau[0] += Fp::ONE,
                |claim| claim.products[0] += Fp::ONE,
                |claim| claim.eta += Fp::ONE,
                |claim| *claim.point.last_mut().unwrap() += Fp::ONE,
            ];
            for change in changes {
                let mut false_claim = folded.clone();
                change(&mut false_claim);
                assert!(!key.settle_folded_pallas(&false_claim));
                assert!(!fold_settles(&key, &[(&false_claim).into(), inputs[2]]));
                assert!(!key
                    .check_fold_pallas(&[(&false_claim).into(), inputs[2]], &chain_proof)
                    .is_ok_and(|claim| key.settle_folded_pallas(&claim)));
            }

            // A changed byte of the proof of a fold. The last two bytes
            // are the nonce of the last challenge: another nonce with
            // enough work gives another true claim.
            let bytes = chain_proof.as_bytes();
            for at in (0..bytes.len() - 2).step_by(7) {
                let mut changed = bytes.to_vec();
                changed[at] ^= 1;
                assert!(
                    !key.check_fold_pallas(&chain, &PallasFoldProof::from_bytes(changed))
                        .is_ok_and(|claim| key.settle_folded_pallas(&claim)),
                    "byte {at}"
                );
            }
            let mut long = bytes.to_vec();
            long.push(0);
            assert_eq!(
                key.check_fold_pallas(&chain, &PallasFoldProof::from_bytes(long))
                    .unwrap_err(),
                PallasFoldError::Rejected
            );
            // The proof of a fold fits one list of inputs, in one order.
            assert!(!key
                .check_fold_pallas(&[chain[1], chain[0]], &chain_proof)
                .is_ok_and(|claim| key.settle_folded_pallas(&claim)));
            assert!(!key
                .check_fold_pallas(&chain[..1], &chain_proof)
                .is_ok_and(|claim| key.settle_folded_pallas(&claim)));

            // The typed failures.
            assert_eq!(key.fold_pallas(&[]).unwrap_err(), PallasFoldError::NoClaims);
            let other = super::tests::key(ladder, 41);
            assert_eq!(
                other.fold_pallas(&inputs).unwrap_err(),
                PallasFoldError::OtherKey
            );
            assert_eq!(
                other.check_fold_pallas(&chain, &chain_proof).unwrap_err(),
                PallasFoldError::OtherKey
            );
            let mut short = folded.clone();
            short.point.pop();
            assert_eq!(
                key.fold_pallas(&[(&short).into()]).unwrap_err(),
                PallasFoldError::Shape
            );
        }
        let plain = key("beep:6-8+defer", 40);
        assert_eq!(
            plain.fold_pallas(&[]).unwrap_err(),
            PallasFoldError::NoSplit
        );
    }

    /// The sparse vector of a matrix point has the values that settle reads.
    #[test]
    fn the_extended_vector_has_the_value_of_settle() {
        let key = key("beep:6-8+defer+deferp+lift7", 40);
        let sizes = key.pallas_fold_sizes().unwrap();
        let claims = claims(&key, true, false);
        let view = View::proof(claims.pallas.as_ref().unwrap(), sizes).unwrap();
        let vector = key.pallas_extended_vector(&view, sizes).unwrap();
        for (point, value) in &view.entries {
            let weights = Halves::new(point);
            let sum = vector
                .entries
                .iter()
                .fold(Fp::ZERO, |sum, &(index, entry)| {
                    sum + weights.at(index) * entry
                });
            assert_eq!(sum, *value);
            assert_eq!(
                key.pallas_extended_value(&view.tau, &view.products, view.eta, point),
                Some(*value)
            );
        }
    }

    /// EXPERIMENT (engineering pass): the proof of a fold of Pallas claims
    /// and its claim do not depend on the number of threads.
    #[test]
    fn a_pallas_fold_has_the_same_bytes_for_each_number_of_threads() {
        let key = key(
            "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3+lift7",
            40,
        );
        let all = [(true, true), (false, true)].map(|(a, b)| claims(&key, a, b));
        let inputs: Vec<PallasFoldInput<'_>> = all.iter().map(PallasFoldInput::from).collect();
        let fold = |threads: usize| {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let (proof, folded) = key.fold_pallas(&inputs).unwrap();
                (proof.as_bytes().to_vec(), folded.values())
            })
        };
        let one = fold(1);
        for threads in [2, 3, 8] {
            let other = fold(threads);
            assert!(other.0 == one.0, "{threads} threads");
            assert!(other.1 == one.1, "{threads} threads");
        }
    }

    /// EXPERIMENT (engineering pass): the parallel sums and fold of a
    /// sparse vector give the values of a serial walk, for 1 to 7 threads.
    #[test]
    fn the_parallel_walk_of_a_sparse_vector_is_the_serial_walk() {
        // Entries at even and odd places, single and in pairs, with
        // repeated indices that `new` adds.
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            seed >> 33
        };
        let entries: Vec<(usize, Fp)> = (0..60_000)
            .map(|_| ((next() % 90_000) as usize, Fp::from(next())))
            .collect();
        let point: Vec<Fp> = (0..17).map(|_| Fp::from(next())).collect();
        let other: Vec<Fp> = (0..16).map(|_| Fp::from(next())).collect();
        // The serial reference: a table of all entries.
        let mut table = vec![Fp::ZERO; 1 << 17];
        for &(at, value) in &entries {
            table[at] += value;
        }
        let rest = [Halves::new(&point[1..]), Halves::new(&other)];
        let expected_sums: Vec<[Fp; 2]> = rest
            .iter()
            .map(|rest| {
                table
                    .chunks(2)
                    .enumerate()
                    .fold([Fp::ZERO; 2], |sum, (m, pair)| {
                        let weight = rest.at(m);
                        [
                            sum[0] + weight * pair[0],
                            sum[1] + weight * (pair[1] - pair[0]),
                        ]
                    })
            })
            .collect();
        let at = Fp::from(12345);
        let folded: Vec<Fp> = table
            .chunks(2)
            .map(|pair| pair[0] + at * (pair[1] - pair[0]))
            .collect();
        for threads in [1, 2, 3, 7] {
            let pool = maybe_rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let mut vector = Sparse::new(entries.clone());
                assert_eq!(vector.pair_sums(&rest), expected_sums);
                vector.fold(at);
                let mut dense = vec![Fp::ZERO; 1 << 16];
                for &(index, value) in &vector.entries {
                    dense[index] = value;
                }
                assert_eq!(dense, folded);
                assert!(vector.entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
            });
        }
    }
}
