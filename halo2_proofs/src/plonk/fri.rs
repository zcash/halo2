//! Experimental PLONK and Merkle/FRI over the Pallas base field.
//!
//! A [`ReferenceKey`] binds the synthesized constraints, fixed values, copy
//! permutation, and FRI parameters. Prove from a [`MockProver`](crate::dev::MockProver)
//! fixture and verify against the trusted key and public inputs.
//!
//! This backend is intended for experiments with synthetic witnesses. The
//! composed protocol requires a complete soundness and zero-knowledge analysis.

use std::collections::BTreeMap;

use blake3::Hasher;
use ff::{Field, FromUniformBytes, PrimeField};
#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use crate::arithmetic::{
    eval_polynomial, kate_division, parallelize, recursive_butterfly_arithmetic,
};

mod constraints;
mod opening;
mod protocol;

pub use protocol::{LookupArgument, ReferenceKey, ReferenceProof};

const LEAF_DOMAIN: &str = "Halo 2 FRI leaf v3";
const NODE_DOMAIN: &str = "Halo 2 FRI interior node v2";
const SALTED_LEAF_DOMAIN: &str = "Halo 2 FRI salted leaf v3";
const TRANSCRIPT_DOMAIN: &str = "Halo 2 FRI transcript v6";
pub(super) const SALT_BYTES: usize = 32;
/// The most evaluations that one commitment holds at a time. A larger table
/// is evaluated and hashed one coset of the domain at a time.
const MAX_TABLE_VALUES: usize = 1 << 24;
type Digest = [u8; blake3::OUT_LEN];
type Salt = [u8; SALT_BYTES];
pub(super) type Entropy<'a> = Option<&'a mut dyn FnMut(&mut [u8])>;

pub(super) fn draw_entropy<const N: usize>(
    source: &mut dyn FnMut(&mut [u8]),
    count: usize,
) -> Vec<[u8; N]> {
    let mut output = vec![[0; N]; count];
    source(output.as_flattened_mut());
    output
}

pub(super) fn fill_from_blocks(source: &mut impl FnMut() -> [u8; 64], output: &mut [u8]) {
    for chunk in output.chunks_mut(64) {
        chunk.copy_from_slice(&source()[..chunk.len()]);
    }
}

/// Parameters for the FRI opening verifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FriParameters {
    degree_bound: u32,
    domain_log: u32,
    queries: usize,
    query_grinding_bits: u32,
    fold_rounds: u32,
}

impl FriParameters {
    /// Construct a one-fold profile with a power-of-two coefficient bound.
    /// Grinding is disabled until set with [`Self::with_query_grinding`].
    pub fn new(degree_log: u32, blowup_log: u32, queries: usize) -> Option<Self> {
        Self::from_bounds(
            1u32.checked_shl(degree_log)?,
            degree_log.checked_add(blowup_log)?,
            queries,
        )
    }

    /// Construct a one-fold profile with an exact coefficient bound.
    ///
    /// The bound must be a positive multiple of eight. The number of
    /// evaluation points must exceed the next power of two at least as
    /// large as the bound. Choose parameters for the statement and the
    /// soundness target.
    pub fn from_bounds(degree_bound: u32, domain_log: u32, queries: usize) -> Option<Self> {
        let params = Self {
            degree_bound,
            domain_log,
            queries,
            query_grinding_bits: 0,
            fold_rounds: 1,
        };
        params.is_valid().then_some(params)
    }

    /// Set the number of eight-way folds.
    ///
    /// The coefficient bound must be divisible by the combined folding
    /// factor.
    pub fn with_folds(mut self, rounds: u32) -> Option<Self> {
        self.fold_rounds = rounds;
        self.is_valid().then_some(self)
    }

    /// Set the required leading zero bits for the query-phase proof of work.
    pub fn with_query_grinding(mut self, bits: u32) -> Option<Self> {
        if bits > u64::BITS {
            return None;
        }
        self.query_grinding_bits = bits;
        Some(self)
    }

    /// The exclusive upper bound on the committed polynomial's degree.
    pub fn degree_bound(self) -> usize {
        self.degree_bound as usize
    }

    /// The number of query positions.
    pub(super) fn queries(self) -> usize {
        self.queries
    }

    const fn folding_factor(self) -> usize {
        1 << (opening::FOLD_LOG * self.fold_rounds)
    }

    /// Every fold must test a whole number of octets at its degree bound.
    fn has_exact_degree_bound(self) -> bool {
        let Some(fold_log) = opening::FOLD_LOG.checked_mul(self.fold_rounds) else {
            return false;
        };
        self.fold_rounds != 0
            && fold_log <= self.domain_log
            && fold_log < usize::BITS
            && self.degree_bound != 0
            && (self.degree_bound as usize).is_multiple_of(self.folding_factor())
    }

    fn final_len(self) -> usize {
        self.degree_bound().div_ceil(self.folding_factor())
    }

    // The second byte records extra folds. A one-fold domain retains its
    // original encoding, and the last two bytes are reserved.
    fn encoded_domain(self) -> [u8; 4] {
        [
            u8::try_from(self.domain_log).expect("the domain fits the field"),
            u8::try_from(self.fold_rounds - 1).expect("the folds fit the domain"),
            0,
            0,
        ]
    }

    /// Bound the combined-oracle values beyond those fixed by preceding
    /// checks, together with the final coefficients.
    pub(super) fn folding_exposures(self) -> usize {
        self.queries
            .saturating_mul(opening::ARITY - 1)
            .saturating_mul(self.fold_rounds as usize)
            .saturating_add(self.final_len())
    }

    /// Bind every opening parameter to the trusted PLONK verifier key.
    pub(super) fn key_bytes(self) -> [u8; 25] {
        // Keep the transcript encoding of the power-of-two profiles. A
        // separate tag binds the exact bound for a non-power-of-two octet.
        let (degree, tag) = if self.degree_bound.is_power_of_two() {
            (self.degree_bound.ilog2(), 1)
        } else {
            (self.degree_bound, 2)
        };
        let mut bytes = [0; 25];
        bytes[..4].copy_from_slice(&degree.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.encoded_domain());
        bytes[8..16].copy_from_slice(&(self.queries as u64).to_le_bytes());
        bytes[16..20].copy_from_slice(&self.query_grinding_bits.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.final_len().ilog2().to_le_bytes());
        bytes[24] = tag;
        bytes
    }

    /// The encoding of these parameters in a verifier key.
    pub(super) fn to_bytes(self) -> [u8; 16] {
        let words = [
            self.degree_bound,
            u32::from_le_bytes(self.encoded_domain()),
            u32::try_from(self.queries).expect("the constructors bound the query count"),
            self.query_grinding_bits,
        ];
        let mut bytes = [0; 16];
        for (chunk, word) in bytes.chunks_exact_mut(4).zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    /// Read parameters from a verifier key. They must describe a domain with
    /// room for the degree bound and a bound that the fold tests exactly.
    pub(super) fn from_bytes(bytes: [u8; 16]) -> Option<Self> {
        let word = |index: usize| {
            u32::from_le_bytes(bytes[4 * index..][..4].try_into().expect("four bytes"))
        };
        if bytes[6] != 0 || bytes[7] != 0 {
            return None;
        }
        let params = Self {
            degree_bound: word(0),
            domain_log: u32::from(bytes[4]),
            queries: usize::try_from(word(2)).ok()?,
            query_grinding_bits: word(3),
            fold_rounds: u32::from(bytes[5]) + 1,
        };
        params.is_valid().then_some(params)
    }

    fn is_valid(self) -> bool {
        self.domain_log <= Fp::S
            && 1usize.checked_shl(self.domain_log).is_some()
            && self
                .degree_bound
                .checked_next_power_of_two()
                .is_some_and(|size| size.ilog2() < self.domain_log)
            && self.has_exact_degree_bound()
            && self.queries != 0
            && u32::try_from(self.queries).is_ok()
            && self.query_grinding_bits <= u64::BITS
    }

    fn domain(self) -> Domain {
        let mut omega = Fp::ROOT_OF_UNITY;
        for _ in self.domain_log..Fp::S {
            omega = omega.square();
        }
        Domain {
            log_size: self.domain_log,
            shift: Fp::MULTIPLICATIVE_GENERATOR,
            omega,
        }
    }
}

/// The root of the polynomial's encoded evaluations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Commitment(Digest);

impl Commitment {
    pub(super) fn from_bytes(bytes: Digest) -> Self {
        Self(bytes)
    }

    /// Return the Merkle root bytes for an enclosing transcript.
    pub fn as_bytes(&self) -> &[u8; blake3::OUT_LEN] {
        &self.0
    }
}

/// A claimed evaluation of the committed polynomial.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EvaluationClaim {
    /// The point to evaluate at.
    pub point: Fp,
    /// The claimed value at the point.
    pub value: Fp,
}

/// Requested points for a polynomial held by the prover.
#[derive(Clone, Copy, Debug)]
pub struct OpeningRequest<'a> {
    /// Polynomial and its Merkle commitment.
    pub polynomial: &'a CommittedPolynomial,
    /// Points to open outside the common evaluation domain.
    pub points: &'a [Fp],
}

/// A commitment and the ordered evaluation claims for that polynomial.
#[derive(Clone, Copy, Debug)]
pub struct PolynomialClaims<'a> {
    /// The commitment supplied by the verifier's caller.
    pub commitment: Commitment,
    /// The opening claims to authenticate against this commitment.
    pub evaluations: &'a [EvaluationClaim],
}

/// A proof of one or more evaluations across committed polynomials.
#[derive(Clone, Debug)]
pub struct OpeningProof {
    final_polynomial: Vec<Fp>,
    query_nonce: Option<u64>,
    openings: opening::Openings,
}

impl OpeningProof {
    /// The PLONK verifier requires a salt on every opened table leaf and
    /// none on the composition, which the folding mask already hides.
    pub(super) fn salts_only_tables(&self) -> bool {
        self.openings.salts_only_tables()
    }

    pub(super) fn payload_bytes(&self) -> usize {
        self.openings.payload_bytes()
            + self.final_polynomial.len() * 32
            + self.query_nonce.map_or(0, |_| size_of::<u64>())
    }
}

/// A polynomial and the Merkle tree for its evaluation codeword.
pub struct CommittedPolynomial(CommittedBatch);

impl core::fmt::Debug for CommittedPolynomial {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("CommittedPolynomial")
            .field("params", &self.0.params)
            .field("commitment", &self.commitment())
            .finish_non_exhaustive()
    }
}

impl CommittedPolynomial {
    /// Evaluate and commit to a public polynomial in ascending coefficient order.
    ///
    /// This constructor has no witness hiding. Do not use it to commit private
    /// trace columns.
    pub fn new(params: FriParameters, coefficients: Vec<Fp>) -> Option<Self> {
        Self::commit(params, coefficients, None)
    }

    /// Commit to encoded evaluations with a fresh salt per Merkle leaf.
    ///
    /// Salts hide unopened leaves, but the opening still reveals evaluations.
    /// Private witness columns also require polynomial masking.
    pub fn new_salted(
        params: FriParameters,
        coefficients: Vec<Fp>,
        mut entropy: impl FnMut() -> [u8; 64],
    ) -> Option<Self> {
        Self::commit(
            params,
            coefficients,
            Some(&mut |output| fill_from_blocks(&mut entropy, output)),
        )
    }

    fn commit(
        params: FriParameters,
        coefficients: Vec<Fp>,
        mut entropy: Entropy<'_>,
    ) -> Option<Self> {
        if coefficients.len() > params.degree_bound() {
            return None;
        }
        Some(Self(CommittedBatch::new(
            &Lde::new(params),
            vec![coefficients],
            &mut entropy,
        )?))
    }

    /// Return the public commitment.
    pub fn commitment(&self) -> Commitment {
        self.0.commitment().root
    }

    /// Open at points outside the evaluation domain.
    pub fn open(&self, points: &[Fp]) -> Option<(Vec<EvaluationClaim>, OpeningProof)> {
        let (mut claims, proof) = open_batch(&[OpeningRequest {
            polynomial: self,
            points,
        }])?;
        Some((claims.pop().unwrap(), proof))
    }
}

/// One commitment to a batch of columns in a fixed order.
#[derive(Clone, Copy, Debug)]
pub(super) struct BatchCommitment {
    pub(super) root: Commitment,
    pub(super) width: usize,
}

/// Polynomials committed together using the row layout selected by the key.
pub(super) struct CommittedBatch {
    params: FriParameters,
    coefficients: Vec<Vec<Fp>>,
    tree: MerkleTree,
}

impl CommittedBatch {
    pub(super) fn new(
        lde: &Lde,
        mut coefficients: Vec<Vec<Fp>>,
        entropy: &mut Entropy<'_>,
    ) -> Option<Self> {
        let params = lde.params;
        let degree_bound = params.degree_bound();
        if coefficients.is_empty()
            || coefficients
                .iter()
                .any(|column| column.len() > degree_bound)
        {
            return None;
        }
        for column in &mut coefficients {
            column.resize(degree_bound, Fp::ZERO);
        }
        let tree = Self::tree(lde, &coefficients, entropy, MAX_TABLE_VALUES);
        Some(Self {
            params,
            coefficients,
            tree,
        })
    }

    /// Hash the rows of the evaluation table. A table above `max_values`
    /// evaluations is never whole in memory.
    fn tree(
        lde: &Lde,
        coefficients: &[Vec<Fp>],
        entropy: &mut Entropy<'_>,
        max_values: usize,
    ) -> MerkleTree {
        let len = lde.domain.len();
        if coefficients.len().saturating_mul(len) <= max_values {
            let evaluations = lde.evaluate_columns(coefficients);
            return MerkleTree::new(len, entropy, |hasher, row, salt| {
                hash_leaf(hasher, evaluations.iter().map(|column| &column[row]), salt)
            });
        }
        // The domain is a union of cosets of a subgroup that is large enough
        // to hold a polynomial below the degree bound. Coset `index` holds
        // the rows `index + cosets * i`.
        let cosets = lde.cosets();
        let salts = MerkleTree::salts(len, entropy);
        let mut leaves = vec![[0; blake3::OUT_LEN]; len];
        let mut digests = vec![[0; blake3::OUT_LEN]; len / cosets];
        for index in 0..cosets {
            #[cfg(feature = "multicore")]
            let columns = coefficients.par_iter();
            #[cfg(not(feature = "multicore"))]
            let columns = coefficients.iter();
            let evaluations: Vec<_> = columns
                .map(|column| lde.evaluate_coset(column, index))
                .collect();
            parallelize(&mut digests, |chunk, start| {
                let mut hasher = leaf_hasher(salts.is_some());
                for (i, digest) in (start..).zip(chunk) {
                    let salt = salts.as_ref().map(|salts| &salts[index + cosets * i]);
                    *digest = hash_leaf(
                        &mut hasher,
                        evaluations.iter().map(|column| &column[i]),
                        salt,
                    );
                }
            });
            let rows = leaves[index..].iter_mut().step_by(cosets);
            for (leaf, digest) in rows.zip(&digests) {
                *leaf = *digest;
            }
        }
        MerkleTree::from_leaves(leaves, salts)
    }

    pub(super) fn coefficients(&self) -> &[Vec<Fp>] {
        &self.coefficients
    }

    pub(super) fn commitment(&self) -> BatchCommitment {
        BatchCommitment {
            root: Commitment(self.tree.root()),
            width: self.coefficients.len(),
        }
    }
}

/// Open several polynomials with one FRI proof.
///
/// All commitments must use identical parameters. The evaluation claims in the
/// returned vectors follow the order of the requests and their points.
pub fn open_batch(
    requests: &[OpeningRequest<'_>],
) -> Option<(Vec<Vec<EvaluationClaim>>, OpeningProof)> {
    open_singletons(requests, None)
}

/// Open several polynomials and salt each folded Merkle oracle.
/// Salted leaves alone do not make private polynomial openings zero knowledge.
pub fn open_batch_salted(
    requests: &[OpeningRequest<'_>],
    mut entropy: impl FnMut() -> [u8; 64],
) -> Option<(Vec<Vec<EvaluationClaim>>, OpeningProof)> {
    open_singletons(
        requests,
        Some(&mut |output| fill_from_blocks(&mut entropy, output)),
    )
}

fn open_singletons(
    requests: &[OpeningRequest<'_>],
    entropy: Entropy<'_>,
) -> Option<(Vec<Vec<EvaluationClaim>>, OpeningProof)> {
    let batches: Vec<_> = requests
        .iter()
        .map(|request| &request.polynomial.0)
        .collect();
    let points: Vec<_> = requests.iter().map(|request| request.points).collect();
    if points.iter().any(|points| points.is_empty()) {
        return None;
    }
    let lde = Lde::new(batches.first()?.params);
    prove_openings(&lde, &batches, &points, &[], entropy)
}

/// Open the columns of each batch in commitment order. The context is the
/// caller's own transcript, which every challenge of the opening then binds.
/// A column with no evaluation claims contributes only its degree test.
pub(super) fn prove_openings(
    lde: &Lde,
    batches: &[&CommittedBatch],
    points: &[&[Fp]],
    context: &[u8],
    entropy: Entropy<'_>,
) -> Option<(Vec<Vec<EvaluationClaim>>, OpeningProof)> {
    let params = lde.params;
    if !params.has_exact_degree_bound()
        || batches.is_empty()
        || batches.iter().any(|batch| batch.params != params)
    {
        return None;
    }
    let coefficients: Vec<_> = batches
        .iter()
        .flat_map(|batch| &batch.coefficients)
        .collect();
    let domain = lde.domain;
    if coefficients.len() != points.len()
        || points
            .iter()
            .flat_map(|points| points.iter())
            .any(|point| domain.contains(*point))
    {
        return None;
    }
    #[cfg(feature = "multicore")]
    let columns = coefficients.par_iter().zip(points);
    #[cfg(not(feature = "multicore"))]
    let columns = coefficients.iter().zip(points);
    let claims: Vec<Vec<_>> = columns
        .map(|(coefficients, points)| {
            points
                .iter()
                .map(|&point| EvaluationClaim {
                    point,
                    value: eval_polynomial(coefficients, point),
                })
                .collect()
        })
        .collect();
    let commitments: Vec<_> = batches.iter().map(|batch| batch.commitment()).collect();
    let statement: Vec<_> = claims.iter().map(Vec::as_slice).collect();

    let mut transcript = Transcript::new(context, params, &commitments, &statement);
    let mix = transcript.challenge(b"mix");
    // Combine equal-denominator terms in coefficient form. For each point z,
    // synthetic division is linear, so the weighted sum only needs one
    // division by X - z. Assign powers in the verifier's original order.
    let mut groups = BTreeMap::<Option<Fp>, Vec<(&[Fp], Fp)>>::new();
    let mut power = Fp::ONE;
    for (polynomial, evaluations) in coefficients.into_iter().zip(&claims) {
        // Include each original polynomial to test its own degree bound.
        groups.entry(None).or_default().push((polynomial, power));
        power *= mix;
        for claim in evaluations {
            groups
                .entry(Some(claim.point))
                .or_default()
                .push((polynomial, power));
            power *= mix;
        }
    }
    let mut composition = vec![Fp::ZERO; params.degree_bound()];
    let mut combined = vec![Fp::ZERO; params.degree_bound()];
    for (point, terms) in groups {
        let destination = if point.is_some() {
            combined.fill(Fp::ZERO);
            &mut combined
        } else {
            &mut composition
        };
        parallelize(destination, |chunk, start| {
            for (column, weight) in &terms {
                add_scaled(chunk, &column[start..start + chunk.len()], *weight);
            }
        });
        if let Some(point) = point {
            let quotient = kate_division(&combined, point);
            for (value, term) in composition.iter_mut().zip(quotient) {
                *value += term;
            }
        }
    }
    drop(combined);

    let composition = lde.evaluate(&composition);
    let proof = opening::prove(lde, batches, composition, transcript, entropy)?;
    Some((claims, proof))
}

fn add_scaled(destination: &mut [Fp], coefficients: &[Fp], scale: Fp) {
    for (accumulator, coefficient) in destination.iter_mut().zip(coefficients) {
        *accumulator += scale * coefficient;
    }
}

/// Check a batch of evaluation claims for the same committed polynomial.
pub fn verify(
    params: FriParameters,
    commitment: Commitment,
    claims: &[EvaluationClaim],
    proof: &OpeningProof,
) -> bool {
    verify_batch(
        params,
        &[PolynomialClaims {
            commitment,
            evaluations: claims,
        }],
        proof,
    )
}

/// Check one FRI proof for the ordered commitments and their evaluation claims.
pub fn verify_batch(
    params: FriParameters,
    claims: &[PolynomialClaims<'_>],
    proof: &OpeningProof,
) -> bool {
    let commitments: Vec<_> = claims
        .iter()
        .map(|polynomial| BatchCommitment {
            root: polynomial.commitment,
            width: 1,
        })
        .collect();
    let evaluations: Vec<_> = claims
        .iter()
        .map(|polynomial| polynomial.evaluations)
        .collect();
    evaluations
        .iter()
        .all(|evaluations| !evaluations.is_empty())
        && verify_openings(params, &commitments, &evaluations, &[], proof)
}

/// Check openings against the verifier's ordered layout of committed batches
/// and the context that the prover opened them under.
pub(super) fn verify_openings(
    params: FriParameters,
    commitments: &[BatchCommitment],
    claims: &[&[EvaluationClaim]],
    context: &[u8],
    proof: &OpeningProof,
) -> bool {
    let domain = params.domain();
    if !params.has_exact_degree_bound()
        || commitments.is_empty()
        || commitments.iter().any(|batch| batch.width == 0)
        || commitments.iter().map(|batch| batch.width).sum::<usize>() != claims.len()
        || claims
            .iter()
            .flat_map(|claims| claims.iter())
            .any(|claim| domain.contains(claim.point))
        || proof.final_polynomial.len() != params.final_len()
    {
        return false;
    }

    let transcript = Transcript::new(context, params, commitments, claims);
    opening::verify(params, commitments, claims, proof, transcript)
}

fn composition_at(
    values: impl Iterator<Item = Fp>,
    point: Fp,
    claims: &[&[EvaluationClaim]],
    mix: Fp,
) -> Fp {
    let mut result = Fp::ZERO;
    let mut power = Fp::ONE;
    for (value, &evaluations) in values.zip(claims) {
        result += power * value;
        power *= mix;
        for claim in evaluations {
            result += power * (value - claim.value) * (point - claim.point).invert().unwrap();
            power *= mix;
        }
    }
    result
}

/// Reuse the coset scales and FFT twiddles across all commitment rounds.
pub(super) struct Lde {
    params: FriParameters,
    domain: Domain,
    scales: Vec<Fp>,
    twiddles: Vec<Fp>,
}

impl Lde {
    pub(super) fn new(params: FriParameters) -> Self {
        let domain = params.domain();
        let powers = |base: Fp, count| {
            core::iter::successors(Some(Fp::ONE), move |power| Some(*power * base))
                .take(count)
                .collect()
        };
        Self {
            params,
            domain,
            scales: powers(domain.shift, params.degree_bound()),
            twiddles: powers(domain.omega, domain.len() / 2),
        }
    }

    fn evaluate_columns(&self, columns: &[Vec<Fp>]) -> Vec<Vec<Fp>> {
        #[cfg(feature = "multicore")]
        let columns = columns.par_iter();
        #[cfg(not(feature = "multicore"))]
        let columns = columns.iter();
        columns.map(|column| self.evaluate(column)).collect()
    }

    fn evaluate(&self, coefficients: &[Fp]) -> Vec<Fp> {
        let domain = self.domain;
        let mut evaluations = vec![Fp::ZERO; domain.len()];
        for (index, (coefficient, scale)) in coefficients.iter().zip(&self.scales).enumerate() {
            // Place the scaled prefix directly into the FFT's bit-reversed
            // input layout. Every remaining coefficient is zero.
            let reversed = index.reverse_bits() >> (usize::BITS - domain.log_size);
            evaluations[reversed] = *coefficient * scale;
        }
        recursive_butterfly_arithmetic(&mut evaluations, domain.len(), 1, &self.twiddles);
        evaluations
    }

    /// The number of cosets of the smallest subgroup with at least as many
    /// points as the degree bound. The domain is their union.
    fn cosets(&self) -> usize {
        self.domain.len() / self.params.degree_bound().next_power_of_two()
    }

    /// Evaluate at the domain points `index + cosets * i`, in the order of i.
    fn evaluate_coset(&self, coefficients: &[Fp], index: usize) -> Vec<Fp> {
        let cosets = self.cosets();
        let len = self.domain.len() / cosets;
        let log_len = len.ilog2();
        // Those points are the subgroup of order `len` times this offset.
        let offset = self.domain.omega.pow_vartime([index as u64]);
        let mut power = Fp::ONE;
        let mut evaluations = vec![Fp::ZERO; len];
        for (i, (coefficient, scale)) in coefficients.iter().zip(&self.scales).enumerate() {
            let reversed = i.reverse_bits() >> (usize::BITS - log_len);
            evaluations[reversed] = *coefficient * scale * power;
            power *= offset;
        }
        recursive_butterfly_arithmetic(&mut evaluations, len, cosets, &self.twiddles);
        evaluations
    }
}

#[derive(Clone, Copy)]
struct Domain {
    log_size: u32,
    shift: Fp,
    omega: Fp,
}

impl Domain {
    fn len(self) -> usize {
        1 << self.log_size
    }

    fn point(self, index: usize) -> Fp {
        self.shift * self.omega.pow_vartime([index as u64])
    }

    fn contains(self, point: Fp) -> bool {
        let exponent = [1u64 << self.log_size];
        point.pow_vartime(exponent) == self.shift.pow_vartime(exponent)
    }

    fn squared(self) -> Self {
        Self {
            log_size: self.log_size - 1,
            shift: self.shift.square(),
            omega: self.omega.square(),
        }
    }

    fn fold(self, values: &[Fp], challenge: Fp) -> Vec<Fp> {
        let (low, high) = values.split_at(self.len() / 2);
        let inverse_step = self.omega.invert().unwrap();
        let inverse_shift = self.shift.invert().unwrap();
        let mut folded = vec![Fp::ZERO; low.len()];
        parallelize(&mut folded, |chunk, start| {
            let mut inverse_x = inverse_shift * inverse_step.pow_vartime([start as u64]);
            for (index, value) in (start..).zip(chunk) {
                *value = fold_pair(low[index], high[index], inverse_x, challenge);
                inverse_x *= inverse_step;
            }
        });
        folded
    }

    /// Interpolate on the subcoset of the requested size. FRI binds the
    /// coefficients before sampling queries against the whole folded domain.
    fn interpolate(self, values: &[Fp], count: usize) -> Vec<Fp> {
        debug_assert_eq!(values.len(), self.len());
        if count == 1 {
            return vec![values[0]];
        }
        // The FFT uses a power-of-two subcoset even when the verifier
        // requires an exact, smaller coefficient count.
        let fft_len = count.next_power_of_two();
        let stride = self.len() / fft_len;
        let log_count = fft_len.ilog2();
        let mut coefficients: Vec<_> = (0..fft_len)
            .map(|i| values[(i.reverse_bits() >> (usize::BITS - log_count)) * stride])
            .collect();
        let omega_inv = self.omega.pow_vartime([stride as u64]).invert().unwrap();
        let twiddles: Vec<_> = core::iter::successors(Some(Fp::ONE), |x| Some(x * omega_inv))
            .take(fft_len / 2)
            .collect();
        recursive_butterfly_arithmetic(&mut coefficients, fft_len, 1, &twiddles);
        coefficients.truncate(count);
        let step = self.shift.invert().unwrap();
        let mut scale = Fp::TWO_INV.pow_vartime([u64::from(log_count)]);
        for coefficient in &mut coefficients {
            *coefficient *= scale;
            scale *= step;
        }
        coefficients
    }
}

fn fold_pair(low: Fp, high: Fp, inverse_x: Fp, challenge: Fp) -> Fp {
    // Find the even and odd parts of the polynomial from evaluations at x and -x.
    (low + high + challenge * inverse_x * (low - high)) * Fp::TWO_INV
}

fn query_positions(indices: &[usize], leaf_count: usize) -> Vec<usize> {
    let mut positions: Vec<_> = indices.iter().map(|index| index % leaf_count).collect();
    positions.sort_unstable();
    positions.dedup();
    positions
}

#[derive(Clone, Debug)]
struct OpenedLeaf {
    values: Vec<Fp>,
    salt: Option<Salt>,
}

/// Leaves are ordered by their transcript-derived indices. Sibling hashes are
/// ordered by level, then by the parent index at that level.
#[derive(Clone, Debug)]
struct MerkleOpening {
    leaves: Vec<OpenedLeaf>,
    siblings: Vec<Digest>,
}

impl MerkleOpening {
    fn is_salted(&self) -> bool {
        self.leaves.iter().all(|leaf| leaf.salt.is_some())
    }

    fn payload_bytes(&self) -> usize {
        self.siblings.len() * blake3::OUT_LEN
            + self
                .leaves
                .iter()
                .map(|leaf| leaf.values.len() * 32 + leaf.salt.map_or(0, |_| SALT_BYTES))
                .sum::<usize>()
    }

    fn verify(&self, root: Digest, height: u32, positions: &[usize]) -> bool {
        self.verify_with(root, height, positions, |_, state, leaf| {
            Some(hash_leaf(state, &leaf.values, leaf.salt.as_ref()))
        })
    }

    fn verify_with(
        &self,
        root: Digest,
        height: u32,
        positions: &[usize],
        mut hash: impl FnMut(usize, &mut Hasher, &OpenedLeaf) -> Option<Digest>,
    ) -> bool {
        if self.leaves.len() != positions.len() {
            return false;
        }
        let mut salted = leaf_hasher(true);
        let mut unsalted = leaf_hasher(false);
        let mut nodes = Vec::with_capacity(positions.len());
        for (&index, leaf) in positions.iter().zip(&self.leaves) {
            let state = if leaf.salt.is_some() {
                &mut salted
            } else {
                &mut unsalted
            };
            let Some(digest) = hash(index, state, leaf) else {
                return false;
            };
            nodes.push((index, digest));
        }

        let mut siblings = self.siblings.iter();
        let mut hasher = Hasher::new_derive_key(NODE_DOMAIN);
        let mut parents = Vec::with_capacity(nodes.len());
        for _ in 0..height {
            for (index, node, sibling) in pair_siblings(nodes.drain(..)) {
                let Some(sibling) = sibling.or_else(|| siblings.next().copied()) else {
                    return false;
                };
                let (left, right) = if index & 1 == 0 {
                    (node, sibling)
                } else {
                    (sibling, node)
                };
                parents.push((index / 2, hash_node(&mut hasher, &left, &right)));
            }
            core::mem::swap(&mut nodes, &mut parents);
        }
        nodes.as_slice() == [(0, root)] && siblings.next().is_none()
    }
}

// Each level visits sorted, distinct nodes. Siblings already in the opening
// combine directly, so the proof only carries hashes outside those subtrees.
fn pair_siblings<T>(
    nodes: impl Iterator<Item = (usize, T)>,
) -> impl Iterator<Item = (usize, T, Option<T>)> {
    let mut nodes = nodes.peekable();
    core::iter::from_fn(move || {
        let (index, node) = nodes.next()?;
        let sibling = if nodes.peek().is_some_and(|(next, _)| *next == (index ^ 1)) {
            nodes.next().map(|(_, value)| value)
        } else {
            None
        };
        Some((index, node, sibling))
    })
}

struct MerkleTree {
    levels: Vec<Vec<Digest>>,
    salts: Option<Vec<Salt>>,
}

impl MerkleTree {
    fn new(
        len: usize,
        entropy: &mut Entropy<'_>,
        hash_row: impl Fn(&mut Hasher, usize, Option<&Salt>) -> Digest + Sync,
    ) -> Self {
        let salts = Self::salts(len, entropy);
        let mut leaves = vec![[0; blake3::OUT_LEN]; len];
        parallelize(&mut leaves, |chunk, start| {
            let mut hasher = leaf_hasher(salts.is_some());
            for (index, leaf) in (start..).zip(chunk) {
                *leaf = hash_row(
                    &mut hasher,
                    index,
                    salts.as_ref().map(|salts| &salts[index]),
                );
            }
        });
        Self::from_leaves(leaves, salts)
    }

    /// Draw one salt for each leaf when the commitment hides its rows.
    fn salts(len: usize, entropy: &mut Entropy<'_>) -> Option<Vec<Salt>> {
        entropy.as_mut().map(|source| draw_entropy(*source, len))
    }

    fn from_leaves(leaves: Vec<Digest>, salts: Option<Vec<Salt>>) -> Self {
        debug_assert!(leaves.len().is_power_of_two());
        let mut levels: Vec<Vec<Digest>> = vec![leaves];
        while let Some(children) = levels.last().filter(|level| level.len() > 1) {
            let mut parents = vec![[0; blake3::OUT_LEN]; children.len() / 2];
            parallelize(&mut parents, |chunk, start| {
                let mut hasher = Hasher::new_derive_key(NODE_DOMAIN);
                for (index, parent) in (start..).zip(chunk) {
                    *parent =
                        hash_node(&mut hasher, &children[index * 2], &children[index * 2 + 1]);
                }
            });
            levels.push(parents);
        }
        Self { levels, salts }
    }

    fn root(&self) -> Digest {
        self.levels.last().unwrap()[0]
    }

    fn open(&self, positions: &[usize], values: impl Fn(usize) -> Vec<Fp> + Sync) -> MerkleOpening {
        #[cfg(feature = "multicore")]
        let positions_iter = positions.par_iter();
        #[cfg(not(feature = "multicore"))]
        let positions_iter = positions.iter();
        let leaves = positions_iter
            .map(|&index| OpenedLeaf {
                values: values(index),
                salt: self.salts.as_ref().map(|salts| salts[index]),
            })
            .collect();

        let mut siblings = Vec::new();
        let mut nodes = positions.to_vec();
        let mut parents = Vec::with_capacity(nodes.len());
        for level in &self.levels[..self.levels.len() - 1] {
            for (index, (), sibling) in pair_siblings(nodes.drain(..).map(|index| (index, ()))) {
                if sibling.is_none() {
                    siblings.push(level[index ^ 1]);
                }
                parents.push(index / 2);
            }
            core::mem::swap(&mut nodes, &mut parents);
        }
        MerkleOpening { leaves, siblings }
    }
}

fn leaf_hasher(salted: bool) -> Hasher {
    Hasher::new_derive_key(if salted {
        SALTED_LEAF_DOMAIN
    } else {
        LEAF_DOMAIN
    })
}

fn hash_leaf<'a>(
    state: &mut Hasher,
    values: impl IntoIterator<Item = &'a Fp>,
    salt: Option<&Salt>,
) -> Digest {
    state.reset();
    if let Some(salt) = salt {
        state.update(salt);
    }
    for value in values {
        state.update(value.to_repr().as_ref());
    }
    *state.finalize().as_bytes()
}

fn hash_node(state: &mut Hasher, left: &Digest, right: &Digest) -> Digest {
    *state
        .reset()
        .update(left)
        .update(right)
        .finalize()
        .as_bytes()
}

pub(super) fn hash_xof(state: &Hasher) -> [u8; 64] {
    let mut bytes = [0; 64];
    state.finalize_xof().fill(&mut bytes);
    bytes
}

struct Transcript(Hasher);

fn valid_query_nonce(seed: &Digest, nonce: u64, bits: u32) -> bool {
    let hash = blake3::keyed_hash(seed, &nonce.to_le_bytes());
    let prefix = u64::from_be_bytes(hash.as_bytes()[..8].try_into().unwrap());
    prefix.leading_zeros() >= bits
}

fn grind_queries(seed: &Digest, bits: u32) -> Option<u64> {
    #[cfg(feature = "multicore")]
    if maybe_rayon::current_num_threads() > 1 {
        // Search consecutive batches so serial and parallel runs use the
        // same first valid nonce.
        const BATCH_SIZE: usize = 1 << 16;
        return (0..=u64::MAX).step_by(BATCH_SIZE).find_map(|start| {
            (0..BATCH_SIZE)
                .into_par_iter()
                .map(|offset| start + offset as u64)
                .find_first(|&nonce| valid_query_nonce(seed, nonce, bits))
        });
    }
    (0..=u64::MAX).find(|&nonce| valid_query_nonce(seed, nonce, bits))
}

impl Transcript {
    fn new(
        context: &[u8],
        params: FriParameters,
        commitments: &[BatchCommitment],
        claims: &[&[EvaluationClaim]],
    ) -> Self {
        let mut transcript = Self(Hasher::new_derive_key(TRANSCRIPT_DOMAIN));
        // The caller's transcript comes first. Without it the opening would
        // depend on the statement only through the points of the claims.
        transcript.absorb(&(context.len() as u64).to_le_bytes());
        transcript.absorb(context);
        transcript.absorb(&params.key_bytes());
        transcript.absorb(&(commitments.len() as u64).to_le_bytes());
        let mut columns = claims.iter();
        for batch in commitments {
            transcript.absorb(batch.root.as_bytes());
            transcript.absorb(&(batch.width as u64).to_le_bytes());
            for &evaluations in columns.by_ref().take(batch.width) {
                transcript.absorb(&(evaluations.len() as u64).to_le_bytes());
                for claim in evaluations {
                    transcript.absorb(claim.point.to_repr().as_ref());
                    transcript.absorb(claim.value.to_repr().as_ref());
                }
            }
        }
        transcript
    }

    fn absorb(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn squeeze(&mut self, label: &[u8]) -> [u8; 64] {
        let digest = hash_xof(self.0.update(label));
        self.0.update(&digest);
        digest
    }

    fn challenge(&mut self, label: &[u8]) -> Fp {
        Fp::from_uniform_bytes(&self.squeeze(label))
    }

    /// Derive the public key for the nonce search from the full transcript
    /// before querying. The keyed hash separates the work check from the
    /// Fiat–Shamir hashes that choose query indices.
    fn grinding_seed(&self) -> Digest {
        *self
            .0
            .clone()
            .update(b"query grinding")
            .finalize()
            .as_bytes()
    }

    fn query_index(&mut self, domain: Domain) -> usize {
        let digest = self.squeeze(b"query");
        let index = u64::from_le_bytes(digest[..8].try_into().unwrap());
        (index as usize) & (domain.len() - 1)
    }

    fn absorb_final(&mut self, final_polynomial: &[Fp]) {
        for coefficient in final_polynomial {
            self.absorb(coefficient.to_repr().as_ref());
        }
    }

    fn prove_queries(
        &mut self,
        params: FriParameters,
        domain: Domain,
        final_polynomial: &[Fp],
    ) -> Option<(Option<u64>, Vec<usize>)> {
        self.absorb_final(final_polynomial);
        let nonce = if params.query_grinding_bits == 0 {
            None
        } else {
            let nonce = grind_queries(&self.grinding_seed(), params.query_grinding_bits)?;
            self.absorb(&nonce.to_le_bytes());
            Some(nonce)
        };
        Some((
            nonce,
            (0..params.queries)
                .map(|_| self.query_index(domain))
                .collect(),
        ))
    }

    fn verify_queries(
        &mut self,
        params: FriParameters,
        domain: Domain,
        proof: &OpeningProof,
    ) -> Option<Vec<usize>> {
        self.absorb_final(&proof.final_polynomial);
        match (params.query_grinding_bits, proof.query_nonce) {
            (0, None) => {}
            (bits, Some(nonce))
                if bits > 0 && valid_query_nonce(&self.grinding_seed(), nonce, bits) =>
            {
                self.absorb(&nonce.to_le_bytes());
            }
            _ => return None,
        }
        Some(
            (0..params.queries)
                .map(|_| self.query_index(domain))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_multiple_points_and_rejects_inconsistent_claims() {
        let params = FriParameters::new(3, 2, 8).unwrap();
        let coefficients = (1..=8).map(Fp::from).collect();
        let committed = CommittedPolynomial::new(params, coefficients).unwrap();
        let (mut claims, proof) = committed.open(&[Fp::ZERO, Fp::ONE]).unwrap();
        assert_eq!(claims[0].value, Fp::ONE);
        assert_eq!(claims[1].value, Fp::from(36));
        assert!(verify(params, committed.commitment(), &claims, &proof));

        claims[1].value += Fp::ONE;
        assert!(!verify(params, committed.commitment(), &claims, &proof));
    }

    #[test]
    fn verifies_query_grinding_nonce() {
        let params = FriParameters::new(3, 2, 8)
            .unwrap()
            .with_query_grinding(8)
            .unwrap();
        let polynomial = CommittedPolynomial::new(params, vec![Fp::ONE, Fp::from(2)]).unwrap();
        let (claims, mut proof) = polynomial.open(&[Fp::ZERO]).unwrap();
        let root = polynomial.commitment();
        assert!(verify(params, root, &claims, &proof));

        let nonce = proof.query_nonce.take().unwrap();
        assert!(!verify(params, root, &claims, &proof));
        proof.query_nonce = Some(nonce.wrapping_add(1));
        assert!(!verify(params, root, &claims, &proof));
    }

    #[test]
    fn multiproof_shares_siblings_and_rejects_extra_data() {
        let leaf_count = 8;
        let rows = |index| {
            vec![
                Fp::from(index as u64),
                Fp::from((index + leaf_count) as u64),
            ]
        };
        let tree = MerkleTree::new(leaf_count, &mut None, |hasher, index, salt| {
            hash_leaf(hasher, &rows(index), salt)
        });
        let positions = query_positions(&[9, 3, 3, 1, 2], leaf_count);
        assert_eq!(positions, [1, 2, 3]);
        let mut opening = tree.open(&positions, rows);
        assert_eq!(opening.leaves.len(), 3);
        // Only leaf 0 and the subtree at indices 4–7 are siblings that
        // cannot be reconstructed from the three opened leaves.
        assert_eq!(opening.siblings, [tree.levels[0][0], tree.levels[2][1]]);
        let height = leaf_count.ilog2();
        assert!(opening.verify(tree.root(), height, &positions));

        opening.leaves.swap(0, 1);
        assert!(!opening.verify(tree.root(), height, &positions));
        opening.leaves.swap(0, 1);
        opening.siblings.push([0; blake3::OUT_LEN]);
        assert!(!opening.verify(tree.root(), height, &positions));
    }

    #[test]
    fn commits_a_large_table_by_coset_to_the_same_tree() {
        // A bound below the size of one coset, and one that fills it.
        let exact = FriParameters {
            degree_bound: 24,
            ..FriParameters::new(5, 3, 4).unwrap()
        };
        for params in [exact, FriParameters::new(5, 2, 4).unwrap()] {
            let lde = Lde::new(params);
            assert!(lde.cosets() > 1);
            let columns: Vec<Vec<_>> = (1..=3)
                .map(|column| {
                    let coefficients = 0..params.degree_bound() as u64;
                    coefficients
                        .map(|i| Fp::from(column * i * i + column))
                        .collect()
                })
                .collect();
            for salted in [false, true] {
                let tree = |max_values| {
                    let mut state = 0u8;
                    let mut stream = |output: &mut [u8]| {
                        for byte in output {
                            state = state.wrapping_mul(31).wrapping_add(7);
                            *byte = state;
                        }
                    };
                    let mut entropy: Entropy<'_> = if salted { Some(&mut stream) } else { None };
                    CommittedBatch::tree(&lde, &columns, &mut entropy, max_values)
                };
                let (whole, by_coset) = (tree(usize::MAX), tree(0));
                assert_eq!(whole.levels, by_coset.levels);
                assert_eq!(whole.salts, by_coset.salts);
                assert_eq!(whole.salts.is_some(), salted);
            }
        }
    }

    #[test]
    fn binds_all_remainder_coefficients() {
        let params = FriParameters::new(6, 2, 16).unwrap();
        let polynomial =
            CommittedPolynomial::new(params, (1..=64).map(Fp::from).collect()).unwrap();
        let (claims, mut proof) = polynomial.open(&[Fp::ZERO, Fp::ONE]).unwrap();
        assert_eq!(proof.final_polynomial.len(), 8);
        assert!(verify(params, polynomial.commitment(), &claims, &proof));
        let last = proof.final_polynomial.pop().unwrap();
        assert!(!verify(params, polynomial.commitment(), &claims, &proof));
        proof.final_polynomial.push(last + Fp::ONE);
        assert!(!verify(params, polynomial.commitment(), &claims, &proof));
    }
}
