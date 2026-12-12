//! Dense witness masking for the BEEP opening.
//!
//! Write the committed message as interleaved even and odd entries. The even
//! entries contain random low-degree coefficients followed by the witness.
//! The odd entries are independently random and mask the entire first fold.
//! This padding masks BEEP's linear views, conditional on its input opening
//! claim. In the opening-only profile, the circuit and BitZ reductions still
//! expose witness values.

use rand::{rngs::SysRng, TryRng};

use super::{NovelBasis, F};

#[cfg(test)]
thread_local! {
    /// EXPERIMENT (prover memory), tests only: a test fixes the random
    /// seeds of the next proofs of this thread. The value is a seed and
    /// the number of seeds drawn from it. Two proofs with the same fixed
    /// seed draw the same pads, masks and salts, so a test can compare
    /// the bytes of two masked proofs. No build without `cfg(test)` has
    /// this value.
    pub(in crate::plonk::bitz) static FIXED_SEED: std::cell::Cell<Option<([u8; 32], u64)>> =
        const { std::cell::Cell::new(None) };
}

pub(super) fn random_seed() -> Option<[u8; 32]> {
    #[cfg(test)]
    if let Some((seed, drawn)) = FIXED_SEED.get() {
        FIXED_SEED.set(Some((seed, drawn + 1)));
        return Some(*blake3::keyed_hash(&seed, &drawn.to_le_bytes()).as_bytes());
    }
    let mut seed = [0; 32];
    SysRng.try_fill_bytes(&mut seed).ok()?;
    Some(seed)
}

fn random_stream() -> Option<blake3::OutputReader> {
    Some(blake3::Hasher::new_keyed(&random_seed()?).finalize_xof())
}

fn random_field(stream: &mut blake3::OutputReader) -> F {
    let mut bytes = [0; size_of::<F>()];
    stream.fill(&mut bytes);
    F::from_bytes(bytes)
}

pub(super) fn fields(count: usize) -> Option<Vec<F>> {
    let mut stream = random_stream()?;
    Some((0..count).map(|_| random_field(&mut stream)).collect())
}

pub(super) fn pad(message: Vec<F>, active: usize, half: usize) -> Option<Vec<F>> {
    let (data, unused) = message.split_at_checked(active)?;
    if unused.iter().any(|&word| word != F::ZERO) {
        return None;
    }
    let mut stream = random_stream()?;
    let mut random_word = || random_field(&mut stream);
    let mut padded = Vec::with_capacity(2 * half);
    for _ in 0..half - active {
        padded.extend([random_word(), random_word()]);
    }
    for &word in data {
        padded.extend([word, random_word()]);
    }
    Some(padded)
}

pub(super) fn extend_weights(weights: &[F], active: usize, half: usize) -> Vec<F> {
    let mut extended = vec![F::ZERO; 2 * half];
    // The logical witness has a zero tail beyond the compiled relation.
    // The opening only assigns weights to the occupied packed words.
    for (pair, &weight) in extended[2 * (half - active)..]
        .chunks_exact_mut(2)
        .zip(&weights[..active])
    {
        pair[0] = weight;
    }
    extended
}

/// Evaluate sum_l z^l P_l(z^lanes), where P_l is the code's lane polynomial.
/// The terms from distinct lanes have distinct degrees modulo the lane count,
/// so a nonzero message gives a nonzero polynomial of degree below 2^log.
/// Every evaluation observes at most one point of each lane polynomial, just
/// as a row query does. Its random low-degree coefficients cover these views.
pub(super) fn evaluation(basis: &NovelBasis, log: usize, lanes_log: usize, z: F) -> Vec<F> {
    let lanes = 1 << lanes_log;
    let lane_point = (0..lanes_log).fold(z, |value, _| value * value);
    let mut powers = Vec::with_capacity(lanes);
    let mut power = F::ONE;
    for _ in 0..lanes {
        powers.push(power);
        power *= z;
    }
    basis
        .at(log - lanes_log, lane_point)
        .into_iter()
        .flat_map(|weight| powers.iter().map(move |&power| weight * power))
        .collect()
}
