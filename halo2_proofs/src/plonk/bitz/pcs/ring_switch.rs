//! Reduce the factored bit inner product to one bit MLE evaluation, then
//! ring-switch it into an inner product over the packed witness words.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;

use super::{
    super::binary_field::{dot, equality_table, interpolate, ProductSum},
    BitLinearMap, Exchange, Packed, Shape, SumClaimGf, F, PACKING_LOG,
};

const LANES: usize = 1 << PACKING_LOG;

pub(super) fn reduce(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    claim: SumClaimGf,
    witness: Option<&Packed>,
) -> Option<(Vec<F>, F)> {
    let (point, evaluation) = bit_sumcheck(exchange, shape, claim, witness)?;
    let (lane_point, packed_point) = point.split_at(PACKING_LOG);
    let packed_eq = equality_table(packed_point);
    let transposed = witness.map(|witness| tensor_slices(&packed_eq, witness));
    let slices: Vec<_> = (0..LANES)
        .map(|i| exchange.field(|| transposed.as_ref().unwrap()[i]))
        .collect::<Option<_>>()?;

    // If W_h is the packed word and e_h the equality weight of that
    // word's index, slice k claims the sum of W_h for which bit k of e_h
    // is set. Transposing their coefficients gives the bit lane sums.
    let low = equality_table(lane_point);
    let evaluate_lane = BitLinearMap::new(&low);
    let reconstructed = (0..LANES).zip(&slices).fold(F::ZERO, |value, (k, &slice)| {
        value + F::from_bits(1 << k) * evaluate_lane.at(0, &slice.to_bytes())
    });
    if evaluation != reconstructed {
        return None;
    }
    // A fresh seven-coordinate equality vector batches all 128 slice claims.
    let batch = equality_table(&exchange.challenge(PACKING_LOG)?);
    let weights = BitLinearMap::new(&batch);
    let weights = packed_eq
        .into_par_iter()
        .map(|value| weights.at(0, &value.to_bytes()))
        .collect();
    Some((weights, dot(&slices, &batch)))
}

fn bit_sumcheck(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    claim: SumClaimGf,
    witness: Option<&Packed>,
) -> Option<(Vec<F>, F)> {
    let SumClaimGf { terms, mut target } = claim;
    let (mut rows, columns): (Vec<_>, Vec<_>) = terms.into_iter().unzip();
    let mut combined = witness.map(|witness| {
        columns
            .iter()
            .map(|weights| combine_columns(shape, weights, witness))
            .collect::<Vec<_>>()
    });
    let mut point = Vec::with_capacity(shape.log_bits());

    while rows[0].len() > 1 {
        let coefficients = combined.as_ref().map(|tables| {
            tables
                .iter()
                .zip(&rows)
                .map(|(table, weights)| round(table, weights))
                .fold([F::ZERO; 2], sum_pair)
        });
        let challenge = message_round(exchange, coefficients, &mut target)?;
        point.push(challenge);
        for table in rows.iter_mut().chain(combined.iter_mut().flatten()) {
            bind(table, challenge);
        }
    }

    let mut weights = vec![F::ZERO; shape.columns()];
    for (bound, columns) in rows.iter().zip(&columns) {
        for (weight, &column) in weights.iter_mut().zip(columns) {
            *weight += column * bound[0];
        }
    }
    let mut columns = witness.map(|witness| folded_rows(shape, &point, witness));
    while weights.len() > 1 {
        let coefficients = columns.as_ref().map(|table| round(table, &weights));
        let challenge = message_round(exchange, coefficients, &mut target)?;
        point.push(challenge);
        bind(&mut weights, challenge);
        if let Some(table) = &mut columns {
            bind(table, challenge);
        }
    }
    let evaluation = exchange.field(|| columns.as_ref().unwrap()[0])?;
    (target == evaluation * weights[0]).then_some((point, evaluation))
}

fn message_round(
    exchange: &mut Exchange<'_>,
    coefficients: Option<[F; 2]>,
    target: &mut F,
) -> Option<F> {
    let c0 = exchange.field(|| coefficients.unwrap()[0])?;
    let c2 = exchange.field(|| coefficients.unwrap()[1])?;
    let x = exchange.scalar()?;
    *target = c0 + x * (*target + (x + F::ONE) * c2);
    Some(x)
}

fn round(values: &[F], weights: &[F]) -> [F; 2] {
    const BLOCK: usize = 1 << 10;
    #[cfg(feature = "multicore")]
    let blocks = values.par_chunks(BLOCK).zip(weights.par_chunks(BLOCK));
    #[cfg(not(feature = "multicore"))]
    let blocks = values.chunks(BLOCK).zip(weights.chunks(BLOCK));
    blocks
        .map(|(values, weights)| {
            let mut endpoint = ProductSum::default();
            let mut quadratic = ProductSum::default();
            for (a, b) in values.chunks_exact(2).zip(weights.chunks_exact(2)) {
                endpoint.add(a[0], b[0]);
                quadratic.add(a[0] + a[1], b[0] + b[1]);
            }
            [endpoint.sum(), quadratic.sum()]
        })
        .the_best_reduce(|| [F::ZERO; 2], sum_pair)
        .unwrap()
}

fn sum_pair([a, b]: [F; 2], [c, d]: [F; 2]) -> [F; 2] {
    [a + c, b + d]
}

fn bind(values: &mut Vec<F>, x: F) {
    for i in 0..values.len() / 2 {
        values[i] = interpolate(values[2 * i], values[2 * i + 1], x);
    }
    values.truncate(values.len() / 2);
}

fn combine_columns(shape: Shape, weights: &[F], witness: &Packed) -> Vec<F> {
    let mut values = vec![F::ZERO; shape.rows()];
    let words = shape.rows() / 64;
    for (column, &weight) in weights
        .iter()
        .enumerate()
        .filter(|&(_, &weight)| weight != F::ZERO)
    {
        for (i, &bits) in witness.words[column * words..][..words].iter().enumerate() {
            for bit in set_bits(u128::from(bits)) {
                values[i * 64 + bit] += weight;
            }
        }
    }
    values
}

fn folded_rows(shape: Shape, point: &[F], witness: &Packed) -> Vec<F> {
    let weights = equality_table(point);
    let words = shape.rows() / 64;
    witness
        .words
        .par_chunks_exact(words)
        .map(|column| {
            column.iter().zip(weights.chunks_exact(64)).fold(
                F::ZERO,
                |mut sum, (&bits, weights)| {
                    for bit in set_bits(u128::from(bits)) {
                        sum += weights[bit];
                    }
                    sum
                },
            )
        })
        .collect()
}

fn tensor_slices(eq: &[F], witness: &Packed) -> [F; LANES] {
    const BLOCK: usize = 4096;
    (0..eq.len().div_ceil(BLOCK))
        .into_par_iter()
        .map(|block| {
            let start = block * BLOCK;
            let mut slices = [F::ZERO; LANES];
            for (i, &weight) in eq.iter().enumerate().skip(start).take(BLOCK) {
                let word = F::from_bits(
                    u128::from(witness.words[2 * i]) | (u128::from(witness.words[2 * i + 1]) << 64),
                );
                for bit in set_bits(weight.bits()) {
                    slices[bit] += word;
                }
            }
            slices
        })
        .the_best_reduce(
            || [F::ZERO; LANES],
            |mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += y;
                }
                a
            },
        )
        .unwrap()
}

fn set_bits(mut bits: u128) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let bit = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(bit)
    })
}
