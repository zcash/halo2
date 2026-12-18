//! Shared sumcheck rounds, folding, and transcript operations.

use std::ops::{Add, Mul, Sub};

use ff::{Field, FromUniformBytes, PrimeField};
#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use super::super::proof_encoding::take;
#[cfg(feature = "unstable-hinoki-fingerprint")]
use crate::plonk::hinoki::fingerprint::capture;
use crate::{
    multicore::TheBestReduce,
    plonk::hinoki::{binary_field::F128, transcript::Blake3Transcript},
};

const WORK_BITS: u32 = 10;

pub(in crate::plonk::hinoki::proof) fn arity(len: usize) -> usize {
    len.next_power_of_two().ilog2() as usize
}

pub(in crate::plonk::hinoki::proof) fn sample(transcript: &mut Blake3Transcript) -> Fp {
    let mut bytes = [0; 64];
    transcript.fill_sampling_bytes(&mut bytes);
    Fp::from_uniform_bytes(&bytes)
}

pub(in crate::plonk::hinoki::proof) fn eq_table<S: SumcheckField>(point: &[S]) -> Vec<S> {
    let mut table = vec![S::SC_ZERO; 1 << point.len()];
    table[0] = S::SC_ONE;
    for (i, &at) in point.iter().enumerate() {
        let half = 1 << i;
        let (lo, hi) = table[..2 * half].split_at_mut(half);
        for (l, h) in lo.iter_mut().zip(hi) {
            *h = *l * at;
            *l = *l - *h;
        }
    }
    table
}

pub(in crate::plonk::hinoki::proof) fn sample_eq(
    transcript: &mut Blake3Transcript,
    log: usize,
) -> (Vec<Fp>, Fp) {
    let point = (0..log).map(|_| sample(transcript)).collect::<Vec<_>>();
    let low = point.first().copied().unwrap_or(Fp::ZERO);
    (eq_table(&point), low)
}

fn work(transcript: &mut Blake3Transcript) -> blake3::Hasher {
    let mut seed = [0; 32];
    transcript.fill_sampling_bytes(&mut seed);
    let mut work = blake3::Hasher::new_derive_key("zcash/halo2-blake3-bitz/work/v1");
    work.update(&seed);
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    capture::circuit_work_seed(&seed);
    work
}

fn valid_work(work: &blake3::Hasher, nonce: u64) -> bool {
    let digest = work.clone().update(&nonce.to_le_bytes()).finalize();
    u32::from_le_bytes(digest.as_bytes()[..4].try_into().unwrap()).leading_zeros() >= WORK_BITS
}

pub(in crate::plonk::hinoki::proof) fn grind(transcript: &mut Blake3Transcript) -> u64 {
    let work = work(transcript);
    let nonce = (0..).find(|&n| valid_work(&work, n)).unwrap();
    transcript.absorb_slice(&nonce.to_le_bytes());
    nonce
}

pub(in crate::plonk::hinoki::proof) fn check_work(
    transcript: &mut Blake3Transcript,
    nonce: u64,
) -> Option<()> {
    // One event stands for the whole check, so the events of its sample and of the nonce
    // are left out.
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    let _events = capture::circuit_work_begin();
    let work = work(transcript);
    let accepted = valid_work(&work, nonce);
    #[cfg(feature = "unstable-hinoki-fingerprint")]
    capture::circuit_work(
        transcript.capture_handle(),
        nonce,
        || {
            *work
                .clone()
                .update(&nonce.to_le_bytes())
                .finalize()
                .as_bytes()
        },
        accepted,
    );
    if !accepted {
        return None;
    }
    transcript.absorb_slice(&nonce.to_le_bytes());
    Some(())
}

pub(in crate::plonk::hinoki::proof) trait SumcheckField:
    Copy + Send + Sync + Eq + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self>
{
    const SC_ZERO: Self;
    const SC_ONE: Self;
    type Bytes: AsRef<[u8]>;

    fn encode(self) -> Self::Bytes;
    fn decode(bytes: &mut &[u8]) -> Option<Self>;
    fn challenge(transcript: &mut Blake3Transcript) -> Self;
}

impl SumcheckField for Fp {
    const SC_ZERO: Self = Self::ZERO;
    const SC_ONE: Self = Self::ONE;
    type Bytes = [u8; 32];

    fn encode(self) -> Self::Bytes {
        self.to_repr()
    }

    fn decode(bytes: &mut &[u8]) -> Option<Self> {
        Self::from_repr(take(bytes)?).into()
    }

    fn challenge(transcript: &mut Blake3Transcript) -> Self {
        sample(transcript)
    }
}

impl SumcheckField for F128 {
    const SC_ZERO: Self = Self::ZERO;
    const SC_ONE: Self = Self::ONE;
    type Bytes = [u8; 16];

    fn encode(self) -> Self::Bytes {
        self.to_bytes()
    }

    fn decode(bytes: &mut &[u8]) -> Option<Self> {
        Some(Self::from_bytes(take(bytes)?))
    }

    fn challenge(transcript: &mut Blake3Transcript) -> Self {
        let mut bytes = [0; 16];
        transcript.fill_sampling_bytes(&mut bytes);
        Self::from_bytes(bytes)
    }
}

pub(in crate::plonk::hinoki::proof) fn absorb<S: SumcheckField>(
    transcript: &mut Blake3Transcript,
    value: S,
) {
    transcript.absorb_slice(value.encode().as_ref());
}

#[derive(Clone, Copy)]
pub(in crate::plonk::hinoki::proof) struct Round<S = Fp> {
    pub(in crate::plonk::hinoki::proof) coefficients: [S; 2],
    pub(in crate::plonk::hinoki::proof) nonce: u64,
}

pub(in crate::plonk::hinoki::proof) fn eval_round<S: SumcheckField>(
    claim: S,
    [c0, c2]: [S; 2],
    at: S,
) -> S {
    c0 + at * (claim - c0 - c0 + c2 * (at - S::SC_ONE))
}

pub(in crate::plonk::hinoki::proof) fn prove_round<S: SumcheckField>(
    coefficients: [S; 2],
    transcript: &mut Blake3Transcript,
) -> (Round<S>, S) {
    coefficients.iter().for_each(|&x| absorb(transcript, x));
    let nonce = grind(transcript);
    (
        Round {
            coefficients,
            nonce,
        },
        S::challenge(transcript),
    )
}

pub(in crate::plonk::hinoki::proof) fn fold<S: SumcheckField>(values: Vec<S>, at: S) -> Vec<S> {
    #[cfg(feature = "multicore")]
    let pairs = values.par_chunks(2);
    #[cfg(not(feature = "multicore"))]
    let pairs = values.chunks(2);
    pairs
        .map(|pair| pair[0] + at * (pair.get(1).copied().unwrap_or(S::SC_ZERO) - pair[0]))
        .collect()
}

pub(in crate::plonk::hinoki::proof) type Sumcheck<S = Fp> = (Vec<Round<S>>, Vec<S>, [S; 2]);

pub(in crate::plonk::hinoki::proof) fn dot_round<S: SumcheckField>(
    left: &[S],
    right: &[S],
) -> [S; 2] {
    #[cfg(feature = "multicore")]
    let pairs = left.par_chunks(2).zip(right.par_chunks(2));
    #[cfg(not(feature = "multicore"))]
    let pairs = left.chunks(2).zip(right.chunks(2));
    pairs
        .map(|(a, b)| {
            let a1 = a.get(1).copied().unwrap_or(S::SC_ZERO);
            let b1 = b.get(1).copied().unwrap_or(S::SC_ZERO);
            [a[0] * b[0], (a1 - a[0]) * (b1 - b[0])]
        })
        .the_best_reduce(|| [S::SC_ZERO; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
        .unwrap_or([S::SC_ZERO; 2])
}

/// Fold both tables in place and accumulate the next round from each
/// resulting pair while it is still in registers.
pub(in crate::plonk::hinoki::proof) fn fold_dot_round<S: SumcheckField>(
    left: &mut Vec<S>,
    right: &mut Vec<S>,
    at: S,
) -> [S; 2] {
    let mut constant = S::SC_ZERO;
    let mut quadratic = S::SC_ZERO;
    let len = left.len();
    let next = len.div_ceil(2);
    let interpolate = |a: S, b: S| a + at * (b - a);
    for i in 0..len / 4 {
        let j = 4 * i;
        let a0 = interpolate(left[j], left[j + 1]);
        let a1 = interpolate(left[j + 2], left[j + 3]);
        let b0 = interpolate(right[j], right[j + 1]);
        let b1 = interpolate(right[j + 2], right[j + 3]);
        left[2 * i] = a0;
        left[2 * i + 1] = a1;
        right[2 * i] = b0;
        right[2 * i + 1] = b1;
        constant = constant + a0 * b0;
        quadratic = quadratic + (a1 - a0) * (b1 - b0);
    }
    let tail = len - len % 4;
    if tail < len {
        let a0 = interpolate(
            left[tail],
            left.get(tail + 1).copied().unwrap_or(S::SC_ZERO),
        );
        let b0 = interpolate(
            right[tail],
            right.get(tail + 1).copied().unwrap_or(S::SC_ZERO),
        );
        let mut a1 = S::SC_ZERO;
        let mut b1 = S::SC_ZERO;
        if tail + 2 < len {
            a1 = interpolate(left[tail + 2], S::SC_ZERO);
            b1 = interpolate(right[tail + 2], S::SC_ZERO);
            left[tail / 2 + 1] = a1;
            right[tail / 2 + 1] = b1;
        }
        left[tail / 2] = a0;
        right[tail / 2] = b0;
        constant = constant + a0 * b0;
        quadratic = quadratic + (a1 - a0) * (b1 - b0);
    }
    left.truncate(next);
    right.truncate(next);
    [constant, quadratic]
}

pub(in crate::plonk::hinoki::proof) fn prove_dot_with<S: SumcheckField>(
    mut left: Vec<S>,
    mut right: Vec<S>,
    mut claim: S,
    transcript: &mut Blake3Transcript,
    mut message: impl FnMut(usize, [S; 2]) -> [S; 2],
) -> Result<Sumcheck<S>, &'static str> {
    let mut rounds = Vec::new();
    let mut point = Vec::new();
    let serial = crate::multicore::current_num_threads() == 1;
    let mut coefficients = dot_round(&left, &right);
    while left.len() > 1 {
        let (round, at) = prove_round(message(rounds.len(), coefficients), transcript);
        claim = eval_round(claim, coefficients, at);
        if serial {
            coefficients = fold_dot_round(&mut left, &mut right, at);
        } else {
            left = fold(left, at);
            right = fold(right, at);
            coefficients = dot_round(&left, &right);
        }
        rounds.push(round);
        point.push(at);
    }
    // An empty table is all zero, as the padding of each round already assumes.
    let terminal = [&left, &right].map(|table| table.first().copied().unwrap_or(S::SC_ZERO));
    if claim != terminal[0] * terminal[1] {
        return Err("batched constraints fail");
    }
    Ok((rounds, point, terminal))
}

pub(in crate::plonk::hinoki::proof) fn replay<S: SumcheckField>(
    rounds: &[Round<S>],
    log: usize,
    mut claim: S,
    transcript: &mut Blake3Transcript,
) -> Option<(S, Vec<S>)> {
    if rounds.len() != log {
        return None;
    }
    let mut point = Vec::with_capacity(log);
    for round in rounds {
        round
            .coefficients
            .iter()
            .for_each(|&c| absorb(transcript, c));
        check_work(transcript, round.nonce)?;
        let at = S::challenge(transcript);
        claim = eval_round(claim, round.coefficients, at);
        point.push(at);
    }
    Some((claim, point))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fused_fold_matches_separate_sumcheck_passes() {
        for len in 2..17 {
            let left: Vec<_> = (1..=len).map(|i| Fp::from(i * 43 + 17)).collect();
            let right: Vec<_> = (1..=len).map(|i| Fp::from(i * 331 + 73)).collect();
            let x = Fp::from(53);
            let (mut a, mut b) = (left.clone(), right.clone());
            let coefficients = fold_dot_round(&mut a, &mut b, x);
            assert_eq!(a, fold(left, x));
            assert_eq!(b, fold(right, x));
            assert_eq!(coefficients, dot_round(&a, &b));
        }
    }

    #[test]
    fn dot_sumcheck_accepts_only_a_zero_claim_for_empty_tables() {
        let prove = |claim| {
            let mut transcript = Blake3Transcript::with_domain("empty dot sumcheck test");
            prove_dot_with(vec![], vec![], claim, &mut transcript, |_, message| message)
        };
        let (rounds, point, terminal) = prove(Fp::ZERO).unwrap();
        assert!(rounds.is_empty() && point.is_empty());
        assert_eq!(terminal, [Fp::ZERO; 2]);
        assert!(prove(Fp::ONE).is_err());
    }
}
