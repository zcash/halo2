//! Shared add, rotate, and XOR operations for binary hash gadgets.

use core::array;

use halo2_proofs::{
    circuit::binary::{input, output, BinaryWire, Segment},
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

/// XOR and rotation are affine: they build no gate, and so have no name of
/// their own. The caller names the result.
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
    let positions = [a, b, c, d];
    let (a, b, c, d) = segment.nest(
        "mix",
        (
            input(|| "a", &state[a]),
            input(|| "b", &state[b]),
            input(|| "c", &state[c]),
            input(|| "d", &state[d]),
            input(|| "x", x),
            input(|| "y", y),
        ),
        |mix, (a, b, c, d, x, y)| {
            let sum = mix.add_words(&[&a, &b, &x])?;
            mix.annotate(|| "a + b + x", &sum);
            let rotated_d = xor_rotated_right(&d, &sum, rotations[0])?;
            mix.annotate(|| "d after its first rotation", &rotated_d);
            let added_c = mix.add_words(&[&c, &rotated_d])?;
            mix.annotate(|| "c after its first addition", &added_c);
            let rotated_b = xor_rotated_right(&b, &added_c, rotations[1])?;
            mix.annotate(|| "b after its first rotation", &rotated_b);

            let a = mix.add_words(&[&sum, &rotated_b, &y])?;
            let d = xor_rotated_right(&rotated_d, &a, rotations[2])?;
            let c = mix.add_words(&[&added_c, &d])?;
            let b = xor_rotated_right(&rotated_b, &c, rotations[3])?;
            Ok((
                output(|| "a'", a),
                output(|| "b'", b),
                output(|| "c'", c),
                output(|| "d'", d),
            ))
        },
    )?;
    for (position, word) in positions.into_iter().zip([a, b, c, d]) {
        state[position] = word;
    }
    Ok(())
}
