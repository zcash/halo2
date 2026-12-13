//! Shared add, rotate, and XOR operations for binary hash gadgets.

use core::array;

use halo2_proofs::{
    circuit::binary::{BinaryWire, Segment},
    plonk::Error,
};

pub(crate) type Word<const N: usize> = [BinaryWire; N];

pub(crate) fn constant_word<const N: usize>(value: u64) -> Word<N> {
    array::from_fn(|bit| BinaryWire::constant(value >> bit & 1 != 0))
}

pub(crate) fn try_word<const N: usize>(
    mut bit: impl FnMut(usize) -> Result<BinaryWire, Error>,
) -> Result<Word<N>, Error> {
    let mut word = array::from_fn(|_| BinaryWire::default());
    for (i, output) in word.iter_mut().enumerate() {
        *output = bit(i)?;
    }
    Ok(word)
}

pub(crate) fn xor_rotated_right<const N: usize>(
    a: &Word<N>,
    b: &Word<N>,
    amount: usize,
) -> Result<Word<N>, Error> {
    try_word(|i| {
        let source = (i + amount) % N;
        a[source].clone().xor(&b[source])
    })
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
