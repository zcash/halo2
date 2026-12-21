//! Shared add, rotate, and XOR operations for binary hash gadgets.

use core::array;

use halo2_proofs::plonk::hinoki::{BinaryCircuitBuilder, BinaryWire};

pub(crate) type Word<const N: usize> = [BinaryWire; N];

pub(crate) fn constant_word<const N: usize>(value: u64) -> Word<N> {
    array::from_fn(|bit| BinaryWire::constant(value >> bit & 1 != 0))
}

pub(crate) fn try_word<const N: usize>(
    mut bit: impl FnMut(usize) -> Result<BinaryWire, &'static str>,
) -> Result<Word<N>, &'static str> {
    let mut word = array::from_fn(|_| BinaryWire::default());
    for (i, output) in word.iter_mut().enumerate() {
        *output = bit(i)?;
    }
    Ok(word)
}

pub(crate) fn commit_word<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    mut word: Word<N>,
) -> Result<Word<N>, &'static str> {
    for bit in &mut word {
        *bit = circuit.assign(core::mem::take(bit), None)?;
    }
    Ok(word)
}

pub(crate) fn xor_rotated_right<const N: usize>(
    a: &Word<N>,
    b: &Word<N>,
    amount: usize,
) -> Result<Word<N>, &'static str> {
    try_word(|i| {
        let source = (i + amount) % N;
        a[source].clone().xor(&b[source])
    })
}

fn is_zero<const N: usize>(word: &Word<N>) -> bool {
    word.iter().all(|bit| bit.constant_value() == Some(false))
}

fn carry(
    circuit: &mut BinaryCircuitBuilder,
    a: &BinaryWire,
    b: &BinaryWire,
    c: &BinaryWire,
) -> Result<BinaryWire, &'static str> {
    if circuit.folds_constants() {
        let fixed = |x, y, remaining: &BinaryWire| {
            if x == y {
                BinaryWire::constant(x)
            } else {
                remaining.clone()
            }
        };
        match (a.constant_value(), b.constant_value(), c.constant_value()) {
            (Some(x), Some(y), _) => return Ok(fixed(x, y, c)),
            (Some(x), _, Some(y)) => return Ok(fixed(x, y, b)),
            (_, Some(x), Some(y)) => return Ok(fixed(x, y, a)),
            _ => {}
        }
    }
    // In characteristic two, (a+b)(a+c)+a is the majority bit ab+ac+bc.
    circuit.assign(a.clone(), Some([a.clone().xor(b)?, a.clone().xor(c)?]))
}

fn add<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    a: &Word<N>,
    b: &Word<N>,
) -> Result<Word<N>, &'static str> {
    if circuit.folds_constants() {
        if is_zero(a) {
            return Ok(b.clone());
        }
        if is_zero(b) {
            return Ok(a.clone());
        }
    }
    if circuit.use_word_addition(2) {
        return circuit.add_words(&[a, b]);
    }
    let mut carry_in = BinaryWire::default();
    try_word(|i| {
        let sum = a[i].clone().xor(&b[i])?.xor(&carry_in)?;
        if i + 1 < N {
            carry_in = carry(circuit, &carry_in, &a[i], &b[i])?;
        }
        circuit.derive(sum)
    })
}

fn add_three<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    a: &Word<N>,
    b: &Word<N>,
    c: &Word<N>,
) -> Result<Word<N>, &'static str> {
    if circuit.folds_constants() {
        if is_zero(a) {
            return add(circuit, b, c);
        }
        if is_zero(b) {
            return add(circuit, a, c);
        }
        if is_zero(c) {
            return add(circuit, a, b);
        }
    }
    if circuit.use_word_addition(3) {
        return circuit.add_words(&[a, b, c]);
    }
    // Carry-save addition writes a+b+c as parity + 2*majority.
    let parity = try_word::<N>(|i| a[i].clone().xor(&b[i])?.xor(&c[i]))?;
    let shifted = try_word(|i| {
        if i == 0 {
            Ok(BinaryWire::default())
        } else {
            carry(circuit, &a[i - 1], &b[i - 1], &c[i - 1])
        }
    })?;
    add(circuit, &parity, &shifted)
}

pub(crate) fn mix<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    state: &mut [Word<N>],
    [a, b, c, d]: [usize; 4],
    x: &Word<N>,
    y: &Word<N>,
    rotations: [usize; 4],
) -> Result<(), &'static str> {
    state[a] = add_three(circuit, &state[a], &state[b], x)?;
    state[d] = xor_rotated_right(&state[d], &state[a], rotations[0])?;
    state[c] = add(circuit, &state[c], &state[d])?;
    state[b] = xor_rotated_right(&state[b], &state[c], rotations[1])?;
    state[a] = add_three(circuit, &state[a], &state[b], y)?;
    state[d] = xor_rotated_right(&state[d], &state[a], rotations[2])?;
    state[c] = add(circuit, &state[c], &state[d])?;
    state[b] = xor_rotated_right(&state[b], &state[c], rotations[3])?;
    Ok(())
}
