//! Shared add, rotate, and XOR operations for binary hash gadgets.

use halo2_proofs::{
    circuit::binary::{input, output, Segment, Word},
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

/// XOR and rotation are affine: they build no gate, and so have no name of
/// their own. The caller names the result.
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
