//! Helpers over words of GF(2^128), built from product rows.
//!
//! A `GfLinear` is a linear form over committed words with public constants.
//! A sum and a product by a public constant cost nothing. Each product of
//! two forms costs one row and 128 witness bits.

use halo2_proofs::plonk::bitz::{gf128_mul, BinaryWire, GfLinear, GfWord};

use crate::{bit, native, Circuit, GadgetError, WORD_BITS};

/// The form of the constant one.
pub fn one() -> GfLinear {
    GfLinear::constant(1)
}

/// The product of two forms, as the form of a new word.
pub fn mul(circuit: &mut Circuit, a: &GfLinear, b: &GfLinear) -> Result<GfLinear, GadgetError> {
    Ok(GfLinear::word(&circuit.builder.gf_mul(a, b)?))
}

/// `a * b + d`, as the form of a new word.
pub fn mul_add(
    circuit: &mut Circuit,
    a: &GfLinear,
    b: &GfLinear,
    d: &GfLinear,
) -> Result<GfLinear, GadgetError> {
    Ok(GfLinear::word(&circuit.builder.gf_mul_add(a, b, d)?))
}

/// A word from at most 128 bits, the lowest first. The other bits are zero.
/// The bits get new contiguous slots (128 affine gates, no AND gate).
pub fn word_from_bits(circuit: &mut Circuit, bits: &[BinaryWire]) -> Result<GfWord, GadgetError> {
    if bits.len() > WORD_BITS {
        return Err(GadgetError::Length);
    }
    let mut slots = Vec::with_capacity(WORD_BITS);
    for i in 0..WORD_BITS {
        let wire = bits.get(i).cloned().unwrap_or_default();
        slots.push(bit(circuit.builder.assign(wire, None))?);
    }
    Ok(circuit.builder.gf_word(&slots)?)
}

/// The equality polynomial at two points: `prod_i (1 + r_i + x_i)`.
/// In characteristic two, `r x + (1 + r)(1 + x) = 1 + r + x`.
/// Each coordinate of each point is a form: a wire point or a public point.
/// The cost is `n - 1` rows for `n` coordinates.
pub fn eq_point(
    circuit: &mut Circuit,
    r: &[GfLinear],
    x: &[GfLinear],
) -> Result<GfLinear, GadgetError> {
    if r.len() != x.len() {
        return Err(GadgetError::Shape);
    }
    let mut product: Option<GfLinear> = None;
    for (a, b) in r.iter().zip(x) {
        let factor = one().plus(a)?.plus(b)?;
        product = Some(match product {
            None => factor,
            Some(product) => mul(circuit, &product, &factor)?,
        });
    }
    Ok(product.unwrap_or_else(one))
}

/// The values `eq(point, j)` for each index `j`, in the order of the native
/// `equality_table`: coordinate `k` of the point goes with bit `k` of `j`.
/// The cost is `2^n - 2` rows.
pub fn eq_table(circuit: &mut Circuit, point: &[GfLinear]) -> Result<Vec<GfLinear>, GadgetError> {
    let mut weights = vec![one()];
    for (k, x) in point.iter().enumerate() {
        for i in 0..weights.len() {
            // The first product is 1 * x: it needs no row.
            let high = if k == 0 {
                x.clone()
            } else {
                mul(circuit, &weights[i], x)?
            };
            weights[i] = weights[i].clone().plus(&high)?;
            weights.push(high);
        }
    }
    Ok(weights)
}

/// The dot product of forms with public constants. It costs nothing.
pub fn dot_public(constants: &[u128], words: &[GfLinear]) -> Result<GfLinear, GadgetError> {
    if constants.len() != words.len() {
        return Err(GadgetError::Shape);
    }
    let mut sum = GfLinear::default();
    for (&constant, word) in constants.iter().zip(words) {
        sum = sum.plus(&word.clone().scale(constant))?;
    }
    Ok(sum)
}

/// The dot product of two lists of forms. The cost is one row for each pair.
pub fn dot(circuit: &mut Circuit, a: &[GfLinear], b: &[GfLinear]) -> Result<GfLinear, GadgetError> {
    if a.len() != b.len() {
        return Err(GadgetError::Shape);
    }
    let mut sum = GfLinear::default();
    for (x, y) in a.iter().zip(b) {
        sum = sum.plus(&mul(circuit, x, y)?)?;
    }
    Ok(sum)
}

/// `lo + x * (hi + lo)`: one row.
pub fn interpolate(
    circuit: &mut Circuit,
    lo: &GfLinear,
    hi: &GfLinear,
    x: &GfLinear,
) -> Result<GfLinear, GadgetError> {
    mul_add(circuit, x, &hi.clone().plus(lo)?, lo)
}

/// The fold of one opened row of a BEEP query (`beep.rs`: `dot(row,
/// fold_basis)`). `fold_basis` is `eq_table` of the fold challenges of the
/// level. The cost is one row for each lane.
pub fn fold_row(
    circuit: &mut Circuit,
    row: &[GfLinear],
    fold_basis: &[GfLinear],
) -> Result<GfLinear, GadgetError> {
    dot(circuit, row, fold_basis)
}

/// The value `dot(message, basis.at(log, point))` of the native verifier:
/// the evaluation of the message polynomial, in the basis of the code, at
/// the field element `point`. The verifier computes it for each query of
/// the last level, with `point` = the query index.
///
/// The subspace polynomial values need no inversion: each normalizer is a
/// public constant. The cost is `2^log - 1 + log - 1` rows.
pub fn novel_basis_eval(
    circuit: &mut Circuit,
    message: &[GfLinear],
    point: &GfLinear,
    log: usize,
) -> Result<GfLinear, GadgetError> {
    if message.len() != 1 << log {
        return Err(GadgetError::Shape);
    }
    let (normalizers, inverses) = native::novel_basis_constants(log);
    let mut values = message.to_vec();
    let mut value = point.clone();
    for i in 0..log {
        let normalized = value.clone().scale(inverses[i]);
        let mut folded = Vec::with_capacity(values.len() / 2);
        for pair in values.chunks_exact(2) {
            folded.push(mul_add(circuit, &normalized, &pair[1], &pair[0])?);
        }
        values = folded;
        if i + 1 < log {
            let shifted = value.clone().plus(&GfLinear::constant(normalizers[i]))?;
            value = mul(circuit, &value, &shifted)?;
        }
    }
    Ok(values.remove(0))
}

/// The native value of [`novel_basis_eval`], with the same steps.
pub fn novel_basis_eval_native(message: &[u128], point: u128, log: usize) -> u128 {
    let (normalizers, inverses) = native::novel_basis_constants(log);
    let mut values = message.to_vec();
    let mut value = point;
    for i in 0..log {
        let normalized = gf128_mul(value, inverses[i]);
        values = values
            .chunks_exact(2)
            .map(|pair| pair[0] ^ gf128_mul(normalized, pair[1]))
            .collect();
        value = gf128_mul(value, value ^ normalizers[i]);
    }
    values[0]
}
