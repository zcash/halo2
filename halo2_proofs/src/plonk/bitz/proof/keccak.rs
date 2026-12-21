//! EXPERIMENT (Keccak GKR): one GKR for all Keccak-f\[1600\] permutations.
//!
//! The protocol follows the design of the Keccak chain of MORPS
//! (`docs/keccak-gkr.tex`, MIT, copyright 2026 Liam Eagen). The code is
//! written for the data structures of this backend. No function is a port.
//!
//! Notation. There are `N = 2^nu` permutations, `h` is the index of one.
//! A state is a table on the cube `s = (z, x, y)` with 6 + 3 + 3 bits. It is
//! zero at `x >= 5` and at `y >= 5`. `L` is the linear part of a round
//! (theta, rho, pi). The layers are `w_0 = L(in)`,
//! `w_i = L(chi(w_{i-1}) + rc_{i-1})` and `out = chi(w_23) + rc_23`.
//! Only `in` and `out` are committed.
//!
//! 1. The verifier samples a point `(tau, p)`. The prover sends
//!    `gamma = out~(tau, p)`, the multilinear extension of the output bits.
//! 2. For `i = 23` down to `0`, a claim `gamma` at `(tau, p)` on the table
//!    above `w_i` becomes a claim on `w_i`. With the weights `P = eq(p, .)`
//!    for `i = 23` and `P = L^T eq(p, .)` below, the claim is
//!    `gamma + <P, rc_i> = sum_h eq(tau, h) sum_s P(s) (a + c + b * c)`,
//!    where `a = w_i(h, s)`, and `b` and `c` are `w_i` at `x + 1` and `x + 2`.
//!    - `nu` rounds bind `h`. The factor `eq(tau, h)` is not in the round
//!      polynomial, so its degree is 2. The prover sends two coefficients.
//!    - Nine rounds bind `z` and `y`. The degree is 3. The prover sends
//!      three coefficients. `x` stays free, so `b` and `c` stay shifted
//!      reads of the folded table.
//!    - The prover sends the five values `v_x = w_i~(r_h, r_y, x, r_z)`.
//!      The verifier evaluates `P~(r_z, x, r_y)` itself and checks the last
//!      claim: `sum_x P~_x (v_x + v_{x+2} + v_{x+1} * v_{x+2})`.
//!    - The verifier samples `sigma_x`. The new claim is
//!      `sum_x eq(sigma_x, x) v_x` at `(r_h, (r_z, sigma_x, r_y))`.
//! 3. The last claim is on `w_0 = L(in)`. With `P_0 = L^T eq(p, .)` it is
//!    `sum_h eq(tau, h) <P_0, in_h>`: a linear claim on the input bits.
//! 4. The verifier samples `eta`. The output claim times `eta` and the
//!    input claim times `eta^2` join the claim of the bit gates. Each has a
//!    weight for each committed bit: `eq(tau, h) * P(s)`.
//!
//! The linear layer is in the sumcheck weights. No sumcheck round and no
//! proof byte belongs to it.

use std::fmt;

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, ProductSum, F128 as Gf},
    circuit::{
        binary_circuit::keccak::{
            layers, Permutations, LANES, ROTATIONS, ROUNDS, ROUND_CONSTANTS, STATE_BITS,
        },
        relation::Packed,
    },
    counters::{self, Phase},
    pcs::{Shape, SumClaimGf, LAZY_SIZE},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    binary_sumcheck::{BitSums, ColumnSums},
    proof_encoding::take,
    sumcheck::{absorb, arity, check_work, grind, SumcheckField},
};

/// EXPERIMENT (Keccak claims): the verifier core and the claims.
pub(super) mod deferred;
/// EXPERIMENT (masked last proof): the Keccak GKR of a masked profile.
pub(in crate::plonk::bitz) mod masked;
mod prover;
/// EXPERIMENT (Keccak claims): the Keccak GKR alone, for a circuit test.
pub(in crate::plonk::bitz) mod recursion_api;

/// A failure of the Keccak prover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeccakGkrError {
    /// A slot of a permutation is outside the grid of the opening.
    Shape,
    /// The witness does not satisfy a permutation.
    Unsatisfied,
    /// The profile masks the bit gates. It has no masked Keccak proof.
    MaskedProfile,
    /// The circuit has permutations and no committed bit.
    NoSlots,
    /// A work nonce does not fit 16 bits.
    Work,
}

impl fmt::Display for KeccakGkrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shape => "Keccak permutations do not fit the opening shape",
            Self::Unsatisfied => "the witness does not satisfy a Keccak permutation",
            Self::MaskedProfile => "Keccak permutations need a profile with clear binary gates",
            Self::NoSlots => "Keccak permutations need a committed bit",
            Self::Work => "a work nonce of the Keccak proof does not fit 16 bits",
        })
    }
}

const DOMAIN: &[u8] = b"Keccak-f[1600] GKR v1";
/// The variables of the state cube: 6 of `z`, 3 of `x`, 3 of `y`.
const STATE_VARIABLES: usize = 12;
/// The rounds that bind `z` and `y`.
const DENSE_ROUNDS: usize = 9;
/// The values of `x` with a lane.
const SLICES: usize = 5;
/// The size of the cube of `z` and `y`.
const DENSE_CELLS: usize = 1 << DENSE_ROUNDS;

/// The messages of the prover, in the order of the protocol: each field
/// element in 16 bytes, each work nonce in 2 bytes.
pub(super) struct KeccakProof {
    bytes: Vec<u8>,
    /// EXPERIMENT (Keccak claims): the public constant of the projection.
    /// Only the prover sets it, for the switch `defer`.
    constant: Gf,
}

/// An evaluation claim: the table at `(tau, point)` has this value.
#[derive(Clone)]
struct Claim {
    tau: Vec<Gf>,
    point: Vec<Gf>,
    value: Gf,
}

/// What the prover does with a witness that breaks a permutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    /// Refuse the witness. This is the prover.
    Refuse,
    /// A test: send the output claim of the committed bits.
    #[cfg_attr(not(test), allow(dead_code))]
    ClaimCommitted,
    /// A test: send the output claim of the computed outputs.
    #[cfg_attr(not(test), allow(dead_code))]
    ClaimComputed,
}

/// The number of field elements and of work nonces of a proof.
fn message_counts(log: usize) -> (usize, usize) {
    let layer = 2 * log + 3 * DENSE_ROUNDS + SLICES;
    (1 + ROUNDS * layer, 2 + ROUNDS * (log + DENSE_ROUNDS + 1))
}

/// The number of bytes of the proof for `count` permutations.
pub(super) fn proof_bytes(count: usize) -> usize {
    let (values, nonces) = message_counts(arity(count));
    16 * values + 2 * nonces
}

/// The prover side of the transcript.
struct Sink<'a> {
    transcript: &'a mut Blake3Transcript,
    bytes: Vec<u8>,
    grind: std::time::Duration,
}

impl Sink<'_> {
    fn send(&mut self, value: Gf) {
        absorb(self.transcript, value);
        self.bytes.extend_from_slice(&value.to_bytes());
    }

    /// Search the work nonce, then draw `count` challenges.
    fn challenges(&mut self, count: usize) -> Result<Vec<Gf>, KeccakGkrError> {
        let start = std::time::Instant::now();
        let nonce = grind(self.transcript);
        self.grind += start.elapsed();
        let nonce = u16::try_from(nonce).map_err(|_| KeccakGkrError::Work)?;
        self.bytes.extend_from_slice(&nonce.to_le_bytes());
        Ok((0..count).map(|_| Gf::challenge(self.transcript)).collect())
    }

    fn challenge(&mut self) -> Result<Gf, KeccakGkrError> {
        Ok(self.challenges(1)?[0])
    }
}

/// EXPERIMENT (masked last proof): what the prover of a layer needs from a
/// transcript. The clear proof uses `Sink`. The masked proof sends each
/// value with a pad, in the exchange of the opening (`masked.rs`).
pub(super) trait Channel {
    fn send(&mut self, value: Gf);
    /// Search the work nonce, then draw one challenge.
    fn challenge(&mut self) -> Result<Gf, KeccakGkrError>;
    /// The time of the work nonces so far.
    fn grind(&self) -> std::time::Duration;
}

impl Channel for Sink<'_> {
    fn send(&mut self, value: Gf) {
        Sink::send(self, value);
    }

    fn challenge(&mut self) -> Result<Gf, KeccakGkrError> {
        Sink::challenge(self)
    }

    fn grind(&self) -> std::time::Duration {
        self.grind
    }
}

/// The verifier side of the transcript.
struct Source<'a> {
    transcript: &'a mut Blake3Transcript,
    bytes: &'a [u8],
}

impl Source<'_> {
    fn receive(&mut self) -> Option<Gf> {
        let value = Gf::from_bytes(take(&mut self.bytes)?);
        absorb(self.transcript, value);
        Some(value)
    }

    /// Check the work nonce, then draw `count` challenges.
    fn challenges(&mut self, count: usize) -> Option<Vec<Gf>> {
        let nonce = u16::from_le_bytes(take(&mut self.bytes)?);
        check_work(self.transcript, u64::from(nonce))?;
        Some((0..count).map(|_| Gf::challenge(self.transcript)).collect())
    }

    fn challenge(&mut self) -> Option<Gf> {
        Some(self.challenges(1)?[0])
    }
}

impl KeccakProof {
    /// Prove all permutations. Add the two linear claims on the committed
    /// bits to `claim`.
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        witness: &Packed,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Result<Self, KeccakGkrError> {
        #[cfg(test)]
        let check = tests::CHECK.get();
        #[cfg(not(test))]
        let check = Check::Refuse;
        let keccak = &relation.keccak;
        let log = arity(keccak.len());
        let trace = std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
        let mut clock = std::time::Instant::now();
        let mut mark = |name: &str| {
            // EXPERIMENT (prover memory): the memory of the part that ends here.
            crate::plonk::bitz::memprobe::mark(name);
            if trace {
                let now = std::time::Instant::now();
                let ms = now.duration_since(clock).as_secs_f64() * 1e3;
                clock = now;
                eprintln!("keccak_part {name} ms={ms:.3}");
            }
        };

        let states = prover::States::new(keccak, start, witness, check)?;
        mark("states");
        transcript.absorb_slice(DOMAIN);
        let mut sink = Sink {
            transcript,
            bytes: Vec::with_capacity(proof_bytes(keccak.len())),
            grind: std::time::Duration::ZERO,
        };
        let mut point = sink.challenges(log + STATE_VARIABLES)?;
        let tau = point.split_off(STATE_VARIABLES);
        let value = states.output_claim(&tau, &state_eq(&point), check);
        sink.send(value);
        let output = Claim { tau, point, value };
        let mut current = Claim {
            tau: output.tau.clone(),
            point: output.point.clone(),
            value,
        };
        let mut parts = prover::Parts::default();
        for round in (0..ROUNDS).rev() {
            let weights = layer_weights(round, &current.point);
            let sum = current.value + constant_weight(&weights, round);
            let end = prover::layer(
                states.layer(round),
                &current.tau,
                &weights,
                sum,
                &mut sink,
                &mut parts,
                check,
            )?;
            for value in end.slices {
                sink.send(value);
            }
            let lanes = sink.challenges(3)?;
            current = next_claim(end.instance, &end.dense, &lanes, &end.slices);
        }
        let grind = sink.grind;
        mark("layers");
        let eta = sink.challenge()?;
        let before = claim.target();
        project(relation, start, shape, &output, &current, eta, claim)
            .ok_or(KeccakGkrError::Shape)?;
        // The projection adds the two claimed values and the constant.
        let constant = claim.target() + before + eta * (output.value + eta * current.value);
        mark("projection");
        if trace {
            for (name, time) in [
                ("of which work nonces", grind),
                ("of which rounds on bits", parts.bits),
                ("of which rows", parts.rows),
                ("of which rounds on rows", parts.folds),
                ("of which rounds of z and y", parts.dense),
            ] {
                eprintln!("keccak_part {name} ms={:.3}", time.as_secs_f64() * 1e3);
            }
        }
        debug_assert_eq!(sink.bytes.len(), proof_bytes(keccak.len()));
        Ok(Self {
            bytes: sink.bytes,
            constant,
        })
    }

    /// Check the sumchecks. Add the two linear claims on the committed bits
    /// to `claim`. The opening then checks the joined claim against the
    /// commitment.
    pub(super) fn verify(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Option<()> {
        let log = arity(relation.keccak.len());
        if self.bytes.len() != proof_bytes(relation.keccak.len()) {
            return None;
        }
        transcript.absorb_slice(DOMAIN);
        let mut source = Source {
            transcript,
            bytes: &self.bytes,
        };
        let mut point = source.challenges(log + STATE_VARIABLES)?;
        let tau = point.split_off(STATE_VARIABLES);
        let value = source.receive()?;
        let output = Claim { tau, point, value };
        let mut current = Claim {
            tau: output.tau.clone(),
            point: output.point.clone(),
            value,
        };
        for round in (0..ROUNDS).rev() {
            let (weights, constant) = counters::scope(Phase::KeccakLayers, || {
                let weights = layer_weights(round, &current.point);
                let constant = constant_weight(&weights, round);
                (weights, constant)
            });
            let mut sum = current.value + constant;
            // The rounds of the permutation index. The round polynomial has
            // no factor eq(tau, .): q(0) follows from the claim.
            let mut instance = Vec::with_capacity(log);
            for &tau in &current.tau {
                let [linear, square] = [source.receive()?, source.receive()?];
                let at = source.challenge()?;
                let constant = sum + tau * (linear + square);
                sum = constant + at * (linear + at * square);
                instance.push(at);
            }
            // The rounds of z and y. The sum rule gives the linear term.
            let mut dense = Vec::with_capacity(DENSE_ROUNDS);
            for _ in 0..DENSE_ROUNDS {
                let [constant, square, cube] =
                    [source.receive()?, source.receive()?, source.receive()?];
                let at = source.challenge()?;
                let linear = sum + square + cube;
                sum = constant + at * (linear + at * (square + at * cube));
                dense.push(at);
            }
            let mut slices = [Gf::ZERO; SLICES];
            for slice in &mut slices {
                *slice = source.receive()?;
            }
            let folded = counters::scope(Phase::KeccakLayers, || fold_weights(&weights, &dense));
            if sum != layer_end(&folded, &slices) {
                return None;
            }
            let lanes = source.challenges(3)?;
            current = next_claim(instance, &dense, &lanes, &slices);
        }
        let eta = source.challenge()?;
        if !source.bytes.is_empty() {
            return None;
        }
        project(relation, start, shape, &output, &current, eta, claim)
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.bytes);
    }

    pub(super) fn read(bytes: &mut &[u8], relation: &BinaryCircuit) -> Option<Self> {
        let (proof, rest) = bytes.split_at_checked(proof_bytes(relation.keccak.len()))?;
        *bytes = rest;
        Some(Self {
            bytes: proof.to_vec(),
            constant: Gf::ZERO,
        })
    }
}

/// The table `eq(point, (z, x, y))` on the cells with a lane. The index is
/// `64 * (x + 5 * y) + z`. The point holds the coordinates of `z`, then of
/// `x`, then of `y`.
fn state_eq(point: &[Gf]) -> Vec<Gf> {
    let z = eq_table(&point[..6]);
    let x = eq_table(&point[6..9]);
    let y = eq_table(&point[9..]);
    let mut table = Vec::with_capacity(STATE_BITS);
    for &y in &y[..5] {
        for &x in &x[..5] {
            let lane = x * y;
            table.extend(z.iter().map(|&z| lane * z));
        }
    }
    table
}

/// The transpose of the linear part of a round: `L^T V`. Then
/// `<V, L(a)> = <L^T V, a>` for each state `a`.
fn pullback(weights: &[Gf]) -> Vec<Gf> {
    // The transpose of pi and rho: the lane (u, v) reads the lane
    // (v, 2 (u - v)) that it moves to, at the rotated position.
    let mut moved = vec![Gf::ZERO; STATE_BITS];
    for v in 0..5 {
        for u in 0..5 {
            let source = 64 * (v + 5 * ((2 * (u + 5 - v)) % 5));
            let rotation = ROTATIONS[u + 5 * v] as usize;
            for (z, cell) in moved[64 * (u + 5 * v)..][..64].iter_mut().enumerate() {
                *cell = weights[source + (z + rotation) % 64];
            }
        }
    }
    // The transpose of theta: a cell adds the column sums at x + 1, and at
    // x - 1 one position up.
    let mut columns = vec![Gf::ZERO; 5 * 64];
    for lane in 0..LANES {
        for z in 0..64 {
            columns[64 * (lane % 5) + z] += moved[64 * lane + z];
        }
    }
    let mut result = moved;
    for lane in 0..LANES {
        let x = lane % 5;
        for z in 0..64 {
            result[64 * lane + z] +=
                columns[64 * ((x + 1) % 5) + z] + columns[64 * ((x + 4) % 5) + (z + 1) % 64];
        }
    }
    result
}

/// The weights `P` of the sumcheck that ends on `w_round`.
fn layer_weights(round: usize, point: &[Gf]) -> Vec<Gf> {
    let weights = state_eq(point);
    if round + 1 == ROUNDS {
        weights
    } else {
        pullback(&weights)
    }
}

/// The weight of the round constant: `<P, rc_round>`.
fn constant_weight(weights: &[Gf], round: usize) -> Gf {
    (0..64)
        .filter(|z| (ROUND_CONSTANTS[round] >> z) & 1 != 0)
        .fold(Gf::ZERO, |sum, z| sum + weights[z])
}

/// The weights at the point of z and y, for each x: `P~(r_z, x, r_y)`.
fn fold_weights(weights: &[Gf], dense: &[Gf]) -> [Gf; SLICES] {
    let at = eq_table(dense);
    std::array::from_fn(|x| {
        let mut sum = ProductSum::default();
        for y in 0..5 {
            let lane = &weights[64 * (x + 5 * y)..][..64];
            for (&weight, &at) in lane.iter().zip(&at[64 * y..]) {
                sum.add(weight, at);
            }
        }
        sum.sum()
    })
}

/// The last claim of a layer from the five values of `w` and the weights.
fn layer_end(weights: &[Gf; SLICES], slices: &[Gf; SLICES]) -> Gf {
    (0..SLICES).fold(Gf::ZERO, |sum, x| {
        let (b, c) = (slices[(x + 1) % SLICES], slices[(x + 2) % SLICES]);
        sum + weights[x] * (slices[x] + c + b * c)
    })
}

/// The claim on `w` at the point `(instance, (r_z, lanes, r_y))`.
fn next_claim(instance: Vec<Gf>, dense: &[Gf], lanes: &[Gf], slices: &[Gf; SLICES]) -> Claim {
    let at = eq_table(lanes);
    let value = slices
        .iter()
        .zip(&at)
        .fold(Gf::ZERO, |sum, (&slice, &at)| sum + slice * at);
    let mut point = dense[..6].to_vec();
    point.extend_from_slice(lanes);
    point.extend_from_slice(&dense[6..]);
    Claim {
        tau: instance,
        point,
        value,
    }
}

/// Add `eta * (output claim) + eta^2 * (input claim)` to the claim on the
/// committed bits. The output bit `s` of the permutation `h` has the weight
/// `eta * eq(tau, h) * eq(p, s)`. An input bit has the weight
/// `eta^2 * eq(tau', h) * (L^T eq(p', .))(s)` on each slot of its form. Its
/// constant goes to the target. A permutation above the count has the input
/// zero and a constant output.
fn project(
    relation: &BinaryCircuit,
    start: usize,
    shape: &Shape,
    output: &Claim,
    input: &Claim,
    eta: Gf,
    claim: &mut SumClaimGf,
) -> Option<()> {
    let (mut sums, target) = ColumnSums::new(claim, shape);
    *target += project_into(relation, start, output, input, eta, &mut sums)?;
    // EXPERIMENT (prover memory): a claim with lazy rows keeps the second
    // run of the projection.
    if let Some(lazy) = claim.lazy_rows() {
        let (output, input) = (output.clone(), input.clone());
        lazy.record(Box::new(move |relation, start, low| {
            project_into(relation, start, &output, &input, eta, low).map(|_| ())
        }));
    }
    Some(())
}

/// EXPERIMENT (prover memory): `project` into any place for the weights
/// of the bits. Return the part of the target.
fn project_into<S: BitSums + ?Sized>(
    relation: &BinaryCircuit,
    start: usize,
    output: &Claim,
    input: &Claim,
    eta: Gf,
    sums: &mut S,
) -> Option<Gf> {
    let keccak = &relation.keccak;
    let count = keccak.len();
    let log = arity(count);
    if [output, input]
        .iter()
        .any(|claim| claim.tau.len() != log || claim.point.len() != STATE_VARIABLES)
    {
        return None;
    }

    let instances = eq_table(&output.tau);
    let cells = state_eq(&output.point);
    let mut constant = eta * output.value;
    let padding = instances[count..]
        .iter()
        .fold(Gf::ZERO, |sum, &weight| sum + weight);
    if padding != Gf::ZERO {
        let zero = layers(&[0; LANES]).1;
        constant += eta * padding * state_dot(&cells, &zero);
    }
    // The output is contiguous. Each permutation has the same weights of
    // the cells, times its own weight.
    sums.add_runs(
        &mut keccak
            .outputs
            .iter()
            .zip(&instances)
            .map(|(&first, &instance)| (start + first as usize, eta * instance)),
        &cells,
    )?;

    let instances = eq_table(&input.tau);
    let cells = pullback(&state_eq(&input.point));
    let eta_squared = eta * eta;
    constant += eta_squared * input.value;
    // EXPERIMENT (prover memory): a place with folded rows has one more
    // factor for each bit (`BitSums::low`). The weight of the permutation
    // takes this factor one time, so a slot costs one product, not two.
    let low = sums.low();
    for (index, &instance) in instances[..count].iter().enumerate() {
        let weight = eta_squared * instance;
        let constants = keccak.constants(index);
        let with_low = low.map(|low| low.map(|low| weight * low));
        for (bit, &cell) in cells.iter().enumerate() {
            let constant_bit = (constants[bit / 64] >> (bit % 64)) & 1 != 0;
            match &with_low {
                Some(with_low) => {
                    if constant_bit {
                        constant += weight * cell;
                    }
                    for &slot in keccak.terms(index, bit) {
                        let at = start + slot as usize;
                        sums.add_low(at, with_low[at % LAZY_SIZE] * cell)?;
                    }
                }
                None => {
                    let weight = weight * cell;
                    if constant_bit {
                        constant += weight;
                    }
                    for &slot in keccak.terms(index, bit) {
                        sums.add_bit(start + slot as usize, weight)?;
                    }
                }
            }
        }
    }
    Some(constant)
}

/// The sum of the weights at the one bits of a state.
fn state_dot(weights: &[Gf], state: &[u64; LANES]) -> Gf {
    let mut sum = Gf::ZERO;
    for (lane, &bits) in state.iter().enumerate() {
        let mut bits = bits;
        while bits != 0 {
            sum += weights[64 * lane + bits.trailing_zeros() as usize];
            bits &= bits - 1;
        }
    }
    sum
}

/// Read 64 witness bits that start at `bit`.
fn read_lane(witness: &Packed, bit: usize) -> u64 {
    let index = bit / 64;
    let shift = bit % 64;
    let limb = |i: usize| witness.words.get(index + i).copied().unwrap_or(0);
    if shift == 0 {
        limb(0)
    } else {
        (limb(0) >> shift) | (limb(1) << (64 - shift))
    }
}

/// The input of each permutation from the witness.
fn read_inputs(keccak: &Permutations, start: usize, witness: &Packed) -> Vec<[u64; LANES]> {
    (0..keccak.len())
        .map(|index| {
            keccak.input(index, |slot| {
                let bit = start + slot as usize;
                witness
                    .words
                    .get(bit / 64)
                    .is_some_and(|word| (word >> (bit % 64)) & 1 != 0)
            })
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
