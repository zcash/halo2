//! Shared add, rotate, and XOR operations for binary hash gadgets.

use halo2_proofs::{
    circuit::binary::{Segment, Word},
    plonk::Error,
};

/// The `M` words that `word` gives for each index.
pub(crate) fn try_words<const N: usize, const M: usize>(
    word: impl FnMut(usize) -> Result<Word<N>, Error>,
) -> Result<[Word<N>; M], Error> {
    let words = (0..M).map(word).collect::<Result<Vec<_>, _>>()?;
    Ok(words.try_into().expect("there is a word for each index"))
}

/// The constants `values` as words.
pub(crate) fn constant_words<const N: usize, const M: usize>(
    values: [u64; M],
) -> Result<[Word<N>; M], Error> {
    try_words(|word| Word::constant(values[word]))
}

pub(crate) fn xor_rotated_right<const N: usize>(
    a: &Word<N>,
    b: &Word<N>,
    amount: usize,
) -> Result<Word<N>, Error> {
    Ok(a.xor(b)?.rotate_right(amount))
}

/// The mixing function that BLAKE2b and BLAKE3 share, on the words of `state`
/// at `positions`.
pub(crate) fn mix<const N: usize>(
    segment: &mut Segment<'_>,
    state: &mut [Word<N>],
    [a, b, c, d]: [usize; 4],
    x: &Word<N>,
    y: &Word<N>,
    rotations: [usize; 4],
) -> Result<(), Error> {
    state[a] = segment.add_words(&[&state[a], &state[b], x])?;
    state[d] = xor_rotated_right(&state[d], &state[a], rotations[0])?;
    state[c] = segment.add_words(&[&state[c], &state[d]])?;
    state[b] = xor_rotated_right(&state[b], &state[c], rotations[1])?;
    state[a] = segment.add_words(&[&state[a], &state[b], y])?;
    state[d] = xor_rotated_right(&state[d], &state[a], rotations[2])?;
    state[c] = segment.add_words(&[&state[c], &state[d]])?;
    state[b] = xor_rotated_right(&state[b], &state[c], rotations[3])?;
    Ok(())
}
