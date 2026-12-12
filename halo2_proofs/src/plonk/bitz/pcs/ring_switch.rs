//! Reduce the factored bit inner product to one bit MLE evaluation, then
//! ring-switch it into an inner product over the packed witness words.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;

use super::{
    super::binary_field::{dot, equality_table, interpolate, ProductSum},
    trace_packing, BinaryMasks, BitLinearMap, Exchange, LazyRounds, LowRows, Packed, Shape,
    SumClaimGf, F, LAZY_ROUNDS, PACKING_LOG,
};

/// EXPERIMENT (prover memory): the binary circuit and the place of its
/// first bit, for the second run of the projections of lazy rows.
type LazyCircuit<'a> = Option<(&'a super::super::BinaryCircuit, usize)>;

const LANES: usize = 1 << PACKING_LOG;

#[cfg(test)]
thread_local! {
    /// The next clear proofs of this thread do not check the bit claim.
    pub(in crate::plonk::bitz) static UNCHECKED_PROVER: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    /// EXPERIMENT (prover memory): the number of ring switches of this
    /// thread that took a claim with lazy rows.
    pub(in crate::plonk::bitz) static LAZY_CLAIMS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

pub(super) fn reduce(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    claim: SumClaimGf,
    witness: Option<&Packed>,
) -> Option<(Vec<F>, F)> {
    reduce_with(exchange, shape, claim, witness, false, None)
}

/// EXPERIMENT (deferred claims): with `send_weight`, the prover sends the
/// value of the weights at the point of the sumcheck. A verifier core reads
/// it and does not evaluate the weights (`pcs/deferred.rs`).
pub(super) fn reduce_with(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    claim: SumClaimGf,
    witness: Option<&Packed>,
    send_weight: bool,
    circuit: LazyCircuit<'_>,
) -> Option<(Vec<F>, F)> {
    let mut terminal = bit_sumcheck(exchange, shape, claim, witness, None, circuit)?;
    if send_weight {
        let weight = terminal.weight;
        terminal.weight = exchange.field(|| weight)?;
    }
    let evaluation = exchange.field(|| terminal.witness_value.unwrap())?;
    // EXPERIMENT (GF rows): a test can make the prover go on with a false
    // claim. The verifier must then reject the proof at this check.
    #[cfg(test)]
    let unchecked = witness.is_some() && UNCHECKED_PROVER.get();
    #[cfg(not(test))]
    let unchecked = false;
    if !unchecked && terminal.target != evaluation * terminal.weight {
        return None;
    }
    let point = terminal.point;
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

/// EXPERIMENT (prover memory): `circuit` is for a claim with lazy rows, as
/// in `reduce_with`. The lazy rows change no message: the clear part of a
/// round message is the same field element, and `message_round` adds the
/// mask of the round to it one time, as it does for a claim with rows.
pub(super) fn reduce_masked(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    mut claim: SumClaimGf,
    layout: BinaryMasks,
    prover: Option<(&Packed, &[F])>,
    circuit: LazyCircuit<'_>,
) -> Option<(Vec<F>, F)> {
    let mut mask_weights = std::mem::take(&mut claim.mask_weights);
    let affine_words = layout.affine_words();
    if mask_weights.len() != affine_words {
        return None;
    }
    let terminal = bit_sumcheck(
        exchange,
        shape,
        claim,
        prover.map(|(witness, _)| witness),
        prover.map(|(_, masks)| &masks[affine_words..affine_words + 2 * layout.rounds]),
        circuit,
    )?;
    let (lane_point, packed_point) = terminal.point.split_at(PACKING_LOG);
    let packed_eq = equality_table(packed_point);
    let lane_weights: [F; LANES] = equality_table(lane_point)
        .try_into()
        .unwrap_or_else(|_| unreachable!("one weight per bit of a packed word"));
    let lane_weights = lane_weights.map(|w| w * terminal.weight);
    let slices = prover.map(|(witness, _)| tensor_slices(&packed_eq, witness));
    // Include the inherited mask claim as its value times the product of
    // all address coordinates. Its Boolean cube sum is that value, and it
    // affects only the linear coefficient in each round.
    let tail = terminal.point.iter().fold(F::ONE, |acc, &x| acc * x);
    for weight in &mut mask_weights {
        *weight *= tail;
    }
    mask_weights.extend(sumcheck_mask_weights(&terminal.point));
    trace_packing::reduce(
        exchange,
        trace_packing::Claim {
            target: terminal.target,
            word_weights: &packed_eq[..layout.witness_words],
            lane_weights: &lane_weights,
            sumcheck_weights: &mask_weights,
        },
        slices.as_ref().zip(prover.map(|(_, pads)| pads)),
    )
}

// An unweighted sum of univariates has zero marginal in early rounds
// in characteristic two. The tail factor keeps each round's mask alive.
// Mask i is (a_i + b_i (X_i^2 + X_i)) * product_{j > i} X_j.
// Its Boolean cube sum is zero for every choice of coefficients.
fn sumcheck_mask_weights(point: &[F]) -> Vec<F> {
    let mut weights = vec![F::ZERO; 2 * point.len()];
    let mut tail = F::ONE;
    for (&x, pair) in point.iter().zip(weights.chunks_exact_mut(2)).rev() {
        pair.copy_from_slice(&[tail, tail * (x * x + x)]);
        tail *= x;
    }
    weights
}

struct Terminal {
    point: Vec<F>,
    target: F,
    weight: F,
    witness_value: Option<F>,
}

fn bit_sumcheck(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    claim: SumClaimGf,
    witness: Option<&Packed>,
    masks: Option<&[F]>,
    circuit: LazyCircuit<'_>,
) -> Option<Terminal> {
    let SumClaimGf {
        terms,
        mut target,
        lazy,
        ..
    } = claim;
    let (mut rows, columns): (Vec<_>, Vec<_>) = terms.into_iter().unzip();
    // EXPERIMENT (prover memory): a term with no rows is a lazy term. The
    // first rounds read its part of the message from the sums. Then the
    // second run of the projections gives its rows, bound at the
    // challenges of these rounds.
    let waits: Vec<bool> = rows.iter().map(Vec::is_empty).collect();
    let mut lazy = match lazy {
        Some(lazy) => {
            witness?;
            #[cfg(test)]
            LAZY_CLAIMS.set(LAZY_CLAIMS.get() + 1);
            let rounds = LazyRounds::new(&lazy);
            Some((lazy, rounds))
        }
        None if waits.contains(&true) => return None,
        None => None,
    };
    let mut combined = witness.map(|witness| {
        columns
            .iter()
            .map(|weights| RowWitness::new(shape, weights, witness))
            .collect::<Vec<_>>()
    });
    let mut point = Vec::with_capacity(shape.log_bits());
    let mut packed = None;
    // EXPERIMENT (prover memory): the time of each part, for the trace.
    let trace = witness.is_some() && std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some();
    let mut clock = std::time::Instant::now();
    let mut part = |name: &str| {
        if trace {
            eprintln!(
                "    ring_part {name} ms={:.3}",
                clock.elapsed().as_secs_f64() * 1e3
            );
        }
        clock = std::time::Instant::now();
    };
    part("start");
    let rounds = match &lazy {
        Some(_) => shape.log_rows(),
        None => rows[0].len().trailing_zeros() as usize,
    };
    for _ in 0..rounds {
        let waiting = lazy.is_some() && point.len() < LAZY_ROUNDS;
        let coefficients = combined.as_ref().map(|tables| {
            let sums = tables
                .iter()
                .zip(&rows)
                .zip(&waits)
                .filter(|&(_, &waits)| !(waits && waiting))
                .map(|((table, weights), _)| match &packed {
                    Some(lookup) => table.packed_round(weights, point.len(), lookup),
                    None => table.round(weights),
                })
                .fold([F::ZERO; 2], sum_pair);
            match &lazy {
                Some((_, rounds)) if waiting => sum_pair(sums, rounds.round()),
                _ => sums,
            }
        });
        let challenge = message_round(exchange, coefficients, masks, point.len(), &mut target)?;
        point.push(challenge);
        for (weights, &waits) in rows.iter_mut().zip(&waits) {
            if !(waits && waiting) {
                bind(weights, challenge);
            }
        }
        if point.len() == LAZY_ROUNDS {
            part("first row rounds");
        }
        if waiting {
            if let Some((_, rounds)) = &mut lazy {
                rounds.bind(challenge);
            }
            if point.len() == LAZY_ROUNDS {
                let (lazy, _) = lazy.take()?;
                let (relation, start) = circuit?;
                // A lazy term has one column.
                let column = |term: usize| columns[term].iter().position(|&w| w != F::ZERO);
                let lazy_terms = (0..rows.len()).filter(|&term| waits[term]);
                let mut low = LowRows::new(shape, lazy_terms.clone().map(column), &point)?;
                lazy.replay(relation, start, &mut low)?;
                for term in lazy_terms {
                    rows[term] = low.take(column(term)?)?;
                }
                part("second run of the projections");
            }
        }
        if let Some(tables) = &mut combined {
            packed = (point.len() <= PACKED_ROW_ROUNDS)
                .then(|| BitLinearMap::new(&equality_table(&point)).0.remove(0));
            for table in tables {
                table.advance(
                    challenge,
                    packed.as_ref().filter(|_| point.len() == PACKED_ROW_ROUNDS),
                );
            }
            if point.len() == PACKED_ROW_ROUNDS {
                packed = None;
            }
        }
    }

    part("other row rounds");
    let mut weights = vec![F::ZERO; shape.columns()];
    for (bound, columns) in rows.iter().zip(&columns) {
        for (weight, &column) in weights.iter_mut().zip(columns) {
            *weight += column * bound[0];
        }
    }
    let mut columns = witness.map(|witness| folded_rows(shape, &point, witness));
    while weights.len() > 1 {
        let coefficients = columns.as_ref().map(|table| round(table, &weights));
        let challenge = message_round(exchange, coefficients, masks, point.len(), &mut target)?;
        point.push(challenge);
        bind(&mut weights, challenge);
        if let Some(table) = &mut columns {
            bind(table, challenge);
        }
    }
    part("column rounds");
    Some(Terminal {
        point,
        target,
        weight: weights[0],
        witness_value: columns.map(|table| table[0]),
    })
}

fn message_round(
    exchange: &mut Exchange<'_>,
    coefficients: Option<[F; 2]>,
    masks: Option<&[F]>,
    round: usize,
    target: &mut F,
) -> Option<F> {
    let mask = |i| masks.map_or(F::ZERO, |pads| pads[2 * round + i]);
    let c0 = exchange.field(|| coefficients.unwrap()[0] + mask(0))?;
    let c2 = exchange.field(|| coefficients.unwrap()[1] + mask(1))?;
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

const PACKED_ROW_ROUNDS: usize = 3;

/// A term with a single nonzero column weight uses one lookup per group
/// of up to eight witness bits before materializing its folded values.
enum RowWitness<'a> {
    Packed { words: &'a [u64], coefficient: F },
    Dense(Vec<F>),
}

impl<'a> RowWitness<'a> {
    fn new(shape: Shape, weights: &[F], witness: &'a Packed) -> Self {
        let mut columns = weights.iter().enumerate().filter(|&(_, &w)| w != F::ZERO);
        if let Some((column, &coefficient)) = columns.next() {
            if columns.next().is_none() {
                let words = shape.rows() / u64::BITS as usize;
                return Self::Packed {
                    words: &witness.words[column * words..(column + 1) * words],
                    coefficient,
                };
            }
        }
        Self::Dense(combine_columns(shape, weights, witness))
    }

    fn round(&self, weights: &[F]) -> [F; 2] {
        match self {
            Self::Dense(values) => round(values, weights),
            Self::Packed { words, coefficient } => {
                let select = |weight: F, bits: u64| {
                    F::from_bits(weight.bits() & 0u128.wrapping_sub(u128::from(bits & 1)))
                };
                let mut endpoint = F::ZERO;
                let mut quadratic = F::ZERO;
                for (&bits, weights) in words.iter().zip(weights.chunks_exact(u64::BITS as usize)) {
                    let mut bits = bits;
                    for pair in weights.chunks_exact(2) {
                        endpoint += select(pair[0], bits);
                        quadratic += select(pair[0] + pair[1], bits ^ (bits >> 1));
                        bits >>= 2;
                    }
                }
                [endpoint * *coefficient, quadratic * *coefficient]
            }
        }
    }

    fn packed_round(&self, weights: &[F], rounds: usize, lookup: &[F; 256]) -> [F; 2] {
        let Self::Packed { words, coefficient } = self else {
            return self.round(weights);
        };
        let width = 1 << rounds;
        let mut endpoint = ProductSum::default();
        let mut quadratic = ProductSum::default();
        for (&word, weights) in words
            .iter()
            .zip(weights.chunks_exact(u64::BITS as usize / width))
        {
            let mut bits = word;
            for pair in weights.chunks_exact(2) {
                let a0 = lookup[usize::from(bits as u8)];
                let a1 = lookup[usize::from((bits >> width) as u8)];
                endpoint.add(a0, pair[0]);
                quadratic.add(a0 + a1, pair[0] + pair[1]);
                bits >>= 2 * width;
            }
        }
        [
            endpoint.sum() * *coefficient,
            quadratic.sum() * *coefficient,
        ]
    }

    fn advance(&mut self, at: F, unpack: Option<&[F; 256]>) {
        match self {
            Self::Dense(values) => bind(values, at),
            Self::Packed { words, coefficient } => {
                if let Some(lookup) = unpack {
                    let scaled;
                    let lookup = if *coefficient == F::ONE {
                        lookup
                    } else {
                        scaled = lookup.map(|value| value * *coefficient);
                        &scaled
                    };
                    let mut values = Vec::with_capacity(words.len() * u64::BITS as usize / 8);
                    for &word in words.iter() {
                        for byte in word.to_le_bytes() {
                            values.push(lookup[usize::from(byte)]);
                        }
                    }
                    *self = Self::Dense(values);
                }
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_column_round_matches_dense() {
        let shape = Shape::new(7, 2).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words.iter_mut().enumerate() {
            *word = (i as u64 + 17).wrapping_mul(0xa2b6_0434_7e5a_a946);
        }
        let weights: Vec<_> = (0..shape.rows())
            .map(|i| F::from_bits((i as u128 + 1) * 0x8185_c027))
            .collect();
        for col in 0..shape.columns() {
            let mut columns = vec![F::ZERO; shape.columns()];
            columns[col] = F::from_bits((col as u128 + 1) * 0x2a7b);
            let mut dense = combine_columns(shape, &columns, &witness);
            let mut weights = weights.clone();
            let mut packed = RowWitness::new(shape, &columns, &witness);
            assert!(matches!(packed, RowWitness::Packed { .. }));
            assert_eq!(packed.round(&weights), round(&dense, &weights));
            let mut point = Vec::new();
            for i in 0..PACKED_ROW_ROUNDS {
                let challenge = F::from_bits(0x7753_39ea << i);
                point.push(challenge);
                bind(&mut dense, challenge);
                bind(&mut weights, challenge);
                let lookup = BitLinearMap::new(&equality_table(&point)).0.remove(0);
                packed.advance(
                    challenge,
                    (point.len() == PACKED_ROW_ROUNDS).then_some(&lookup),
                );
                assert_eq!(
                    packed.packed_round(&weights, point.len(), &lookup),
                    round(&dense, &weights)
                );
            }
            let RowWitness::Dense(values) = packed else {
                unreachable!();
            };
            assert_eq!(values, dense);
        }
    }

    #[test]
    fn mask_rounds_match_the_sum_over_the_boolean_tail() {
        const DIMENSION: usize = 4;
        let pads = [13, 17, 19, 23, 31, 37, 41, 43].map(F::from_bits);
        let point = [5, 3, 11, 47].map(F::from_bits);
        let evaluate = |point: &[F]| dot(&pads, &sumcheck_mask_weights(point));
        let mut target = F::ZERO;
        for (i, &x) in point.iter().enumerate() {
            let round = |at| {
                (0..1 << (DIMENSION - i - 1)).fold(F::ZERO, |sum, tail| {
                    let mut input = point;
                    input[i] = at;
                    for (j, value) in input[i + 1..].iter_mut().enumerate() {
                        *value = F::from_bits(tail >> j & 1);
                    }
                    sum + evaluate(&input)
                })
            };
            assert_eq!(round(F::ZERO) + round(F::ONE), target);
            target = pads[2 * i] + x * (target + (x + F::ONE) * pads[2 * i + 1]);
            assert_eq!(round(x), target);
        }
        assert_eq!(target, evaluate(&point));
    }
}
