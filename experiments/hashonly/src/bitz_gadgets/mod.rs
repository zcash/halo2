// A copy of halo2_gadgets at f8f290d6 (utilities/binary_arx.rs without its tests,
// MIX_COLUMNS, the BLAKE3 constants and utilities/blake3/binary.rs; blake2b.rs
// holds the BLAKE2b part), typed on
// plonk::bitz. halo2_gadgets now builds on plonk::hinoki, and this experiment
// proves with the retired opening that this branch keeps as plonk::bitz.
#![allow(dead_code)]

pub mod blake2b;

use core::array;

use halo2_proofs::plonk::bitz::{BinaryCircuitBuilder, BinaryWire};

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
pub(crate) const MIX_COLUMNS: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
];
const WORD_BITS: usize = u32::BITS as usize;
const CV_WORDS: usize = 8;
const BLOCK_WORDS: usize = 2 * CV_WORDS;
const IV: [u32; 4] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a];
const ROTATIONS: [usize; 4] = [16, 12, 8, 7];
const PERMUTATION: [usize; BLOCK_WORDS] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const ROUNDS: usize = 7;
const CHUNK_START: u32 = 1 << 0;
const CHUNK_END: u32 = 1 << 1;
const ROOT: u32 = 1 << 3;
const DERIVE_KEY_MATERIAL: u32 = 1 << 6;





/// Hash one full block of material under a BLAKE3 derive-key context.
///
/// The block is sixteen 32-bit words in message order, with bits least
/// significant first within each word. The eight output words are in digest
/// order with contiguous committed bits in the same bit order.
///
/// # Errors
///
/// Returns an error for wires from a different builder or if the builder
/// reaches its capacity.
pub fn derive_key_block(
    circuit: &mut BinaryCircuitBuilder,
    context: &str,
    block: &[[BinaryWire; WORD_BITS]; BLOCK_WORDS],
) -> Result<[[BinaryWire; WORD_BITS]; CV_WORDS], &'static str> {
    if circuit.folds_constants() {
        for wire in block.iter().flatten() {
            circuit.validate(wire)?;
        }
    }
    let key = ::blake3::hazmat::hash_derive_key_context(context);
    let key_words = key.as_chunks::<{ size_of::<u32>() }>().0;
    let mut state: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|i| {
        let word = if i < CV_WORDS {
            u32::from_le_bytes(key_words[i])
        } else if i < CV_WORDS + IV.len() {
            IV[i - CV_WORDS]
        } else {
            // Counter low and high, byte length, and flags.
            let parameters = [
                0,
                0,
                ::blake3::BLOCK_LEN as u32,
                CHUNK_START | CHUNK_END | ROOT | DERIVE_KEY_MATERIAL,
            ];
            parameters[i - CV_WORDS - IV.len()]
        };
        constant_word(u64::from(word))
    });
    let mut schedule: [usize; BLOCK_WORDS] = array::from_fn(|i| i);
    for _ in 0..ROUNDS {
        for (positions, [x, y]) in MIX_COLUMNS.into_iter().zip(schedule.as_chunks::<2>().0) {
            mix(
                circuit, &mut state, positions, &block[*x], &block[*y], ROTATIONS,
            )?;
        }
        schedule = PERMUTATION.map(|i| schedule[i]);
    }

    let mut digest = array::from_fn(|_| constant_word(0));
    for (i, word) in digest.iter_mut().enumerate() {
        *word = commit_word(
            circuit,
            xor_rotated_right(&state[i], &state[i + CV_WORDS], 0)?,
        )?;
    }
    Ok(digest)
}

