//! The GF(2^128) side of the lift: powers of the generator with an
//! exponent of bit wires (`Powers::at` and `Powers::row_image` in `pcs.rs`).
//!
//! With the option `exp_rows` a power is one exponent row of Hinoki: 128
//! witness bits for the word and no gate. The proof of the circuit then
//! holds a GKR for all exponent rows.
//!
//! Without `exp_rows` (the default): the native code reads a table for each window of
//! the exponent. A circuit has no table read. Here a window of `WINDOW`
//! bits gives one word: each bit of the word is a sum of products of the
//! window bits.

use halo2_proofs::plonk::bitz::{gf128_mul, BinaryWire};
use recursion::GadgetError;

use crate::dual::{bit, Gf, V};

/// The bits of one window of an exponent, without `gate_windows`.
pub const WINDOW: usize = 6;

/// The generator of the lift: the element X.
const GENERATOR: u128 = 2;

/// The values `g^(2^j)` for the generator `g = X`.
fn squares() -> Vec<u128> {
    let mut power = GENERATOR;
    (0..128)
        .map(|_| {
            let current = power;
            power = gf128_mul(power, power);
            current
        })
        .collect()
}

/// The word `table[m]`, where `m` is the number of the bit wires `bits`.
///
/// With `gate_windows`: bit `i` of the word is `f_i + top * g_i`, where
/// `top` is the highest bit of the window and `f_i`, `g_i` are sums of
/// products of the other bits. Each bit is one gate with one product, and
/// the 128 gate outputs are the word. The cost is `2^(w-1) - w` AND
/// gates and 128 gates for `w` bits.
///
/// Without: `2^w - w - 1` AND gates and 128 slots.
pub fn table_word(
    v: &mut V,
    bits: &[BinaryWire],
    table: &[u128],
    index: usize,
) -> Result<Gf, GadgetError> {
    if table.len() != 1 << bits.len() {
        return Err(GadgetError::Shape);
    }
    let split = v.options.gate_windows && bits.len() >= 2;
    let (low, top) = if split {
        bits.split_at(bits.len() - 1)
    } else {
        (bits, &[][..])
    };
    // The product of the bits of each subset of the low bits.
    let mut monomials = vec![BinaryWire::constant(true)];
    for mask in 1..1usize << low.len() {
        let first = mask.trailing_zeros() as usize;
        let rest = mask & (mask - 1);
        monomials.push(if rest == 0 {
            low[first].clone()
        } else {
            bit(v.circuit.builder.and(&monomials[rest], &low[first]))?
        });
    }
    // The coefficient of each monomial: the sum of the table over the subsets.
    let mut coefficients = table.to_vec();
    for i in 0..bits.len() {
        for mask in 0..table.len() {
            if mask >> i & 1 == 1 {
                coefficients[mask] ^= coefficients[mask ^ (1 << i)];
            }
        }
    }
    let sum = |v: &V, coefficients: &[u128], i: usize| {
        let mut wire = BinaryWire::default();
        for (monomial, coefficient) in monomials.iter().zip(coefficients) {
            if coefficient >> i & 1 == 1 {
                // EXPERIMENT (engineering pass): the sum grows in place.
                v.circuit.builder.xor_assign(&mut wire, monomial)?;
            }
        }
        Ok::<_, GadgetError>(wire)
    };
    let mut wires = Vec::with_capacity(128);
    let half = monomials.len();
    for i in 0..128 {
        let linear = sum(v, &coefficients[..half], i)?;
        wires.push(match top.first() {
            Some(top) => {
                let factor = sum(v, &coefficients[half..], i)?;
                bit(v
                    .circuit
                    .builder
                    .assign(linear, Some([top.clone(), factor])))?
            }
            None => linear,
        });
    }
    v.word_of_wires(&wires, table[index])
}

/// The widths of the windows for an exponent of `bits` bits: the split
/// with the least cost, where a window of `w` bits costs its AND gates,
/// 128 gates for the word and 128 bits for one product.
fn windows(bits: usize) -> Vec<usize> {
    const LARGEST: usize = 9;
    let cost = |w: usize| (1usize << (w - 1)) - w + 256;
    let mut best: Vec<(usize, usize)> = vec![(0, 0)];
    for n in 1..=bits {
        best.push(
            (1..=LARGEST.min(n))
                .map(|w| (best[n - w].0 + cost(w), w))
                .min()
                .expect("one window"),
        );
    }
    let mut widths = Vec::new();
    let mut n = bits;
    while n > 0 {
        widths.push(best[n].1);
        n -= best[n].1;
    }
    widths
}

/// `g^exponent` as one exponent row. A wire that is not a slot gets a
/// slot first: one gate without a product.
fn power_row(v: &mut V, bits: &[BinaryWire], exponent: u128) -> Result<Gf, GadgetError> {
    let mut slots = Vec::with_capacity(bits.len());
    for wire in bits {
        slots.push(if v.circuit.builder.wire_index(wire).is_ok() {
            wire.clone()
        } else {
            bit(v.circuit.builder.assign(wire.clone(), None))?
        });
    }
    let word = v.circuit.builder.gf_exp(GENERATOR, &slots)?;
    let wires = v.circuit.builder.gf_bits(&word)?;
    let value = squares()
        .iter()
        .enumerate()
        .filter(|(i, _)| exponent >> i & 1 == 1)
        .fold(1, |all, (_, &square)| gf128_mul(all, square));
    v.word_of_wires(&wires, value)
}

/// `g^exponent` for an exponent of bit wires, the lowest bit first.
/// `exponent` is the native value of the bits.
pub fn power(v: &mut V, bits: &[BinaryWire], exponent: u128) -> Result<Gf, GadgetError> {
    if bits.len() > 128 {
        return Err(GadgetError::Length);
    }
    if v.options.exp_rows && !bits.is_empty() {
        return power_row(v, bits, exponent);
    }
    let widths = if v.options.gate_windows {
        windows(bits.len())
    } else {
        bits.chunks(WINDOW).map(<[_]>::len).collect()
    };
    let squares = squares();
    let mut product: Option<Gf> = None;
    let mut offset = 0;
    for width in widths {
        let window = &bits[offset..offset + width];
        let table: Vec<u128> = (0..1usize << width)
            .map(|m| {
                (0..width)
                    .filter(|j| m >> j & 1 == 1)
                    .fold(1, |all, j| gf128_mul(all, squares[offset + j]))
            })
            .collect();
        let m = ((exponent >> offset) & ((1 << width) - 1)) as usize;
        let word = table_word(v, window, &table, m)?;
        product = Some(match product {
            None => word,
            Some(product) => v.mul(&product, &word)?,
        });
        offset += width;
    }
    Ok(product.unwrap_or_else(|| v.constant(1)))
}
