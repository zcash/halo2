//! EXPERIMENT (deferred claims): the BEEP verifier without the dense weight
//! vector.
//!
//! The weight vector of the clear profile is a sum of structured vectors:
//!
//! - The ring-switch term. Entry `h` is `phi(eq(point, h))`. Here `phi` is the
//!   map over GF(2) that sends the bit `k` of its input to `batch[k]`.
//! - One term for each binding sample, each fold sample and each query of a
//!   level that is not the last one. Entry `j` of such a term is the product
//!   of one factor for each set bit of `j` (`NovelBasis::factors`).
//!
//! The verifier needs the weights only for the product with the last
//! message. This file computes that product from the structure. The cost is
//! about `2^final_log` products for each term, and 256 products for each
//! folded variable for the ring-switch term.
//!
//! The transcript is the transcript of `prove_or_verify`, step by step.

use super::{
    commitment, counters, dot, equality_table, interpolate, Binding, Hash, NovelBasis, Phase,
    Policy, Transcript, Wire, Work, BINDING_SAMPLES, F, FIELD_BITS,
};

/// The packed claim of the ring switch, with its weights in structured form.
pub(in crate::plonk::bitz::pcs) struct ClosedClaim<'a> {
    pub root: Hash,
    pub binding: &'a Binding,
    pub context: [u8; 32],
    /// The coordinates of the packed words in the ring-switch point.
    pub point: &'a [F],
    /// The weight of each of the 128 slices.
    pub batch: &'a [F],
    pub target: F,
}

/// One structured term of the weight vector on the variables that are not
/// folded yet. Entry `j` is `scalar` times the factors of the set bits of `j`.
struct Term {
    scalar: F,
    factors: Vec<F>,
    /// The number of factors that the folds have used.
    used: usize,
}

/// The weight vector in structured form.
struct Weights {
    /// The scale of the ring-switch term.
    scale: F,
    terms: Vec<Term>,
    /// The fold challenges, in order.
    folds: Vec<F>,
}

impl Weights {
    fn new() -> Self {
        Self {
            scale: F::ONE,
            terms: Vec::new(),
            folds: Vec::new(),
        }
    }

    /// Multiply the vector by `gamma[0]`. Then add `gamma[1 + i]` times the
    /// basis row of `points[i]` on `log` variables.
    fn batch(&mut self, basis: &NovelBasis, log: usize, gamma: &[F], points: &[F]) {
        let _scope = counters::enter(Phase::BeepWeights);
        let (&weight, coefficients) = gamma.split_first().unwrap();
        assert_eq!(coefficients.len(), points.len());
        self.scale *= weight;
        for term in &mut self.terms {
            term.scalar *= weight;
        }
        for (&scalar, &point) in coefficients.iter().zip(points) {
            self.push(basis, log, scalar, point);
        }
    }

    fn push(&mut self, basis: &NovelBasis, log: usize, scalar: F, point: F) {
        let _scope = counters::enter(Phase::BeepWeights);
        self.terms.push(Term {
            scalar,
            factors: basis.factors(log, point),
            used: 0,
        });
    }

    /// Fold the lowest variable at `x`. A pair of entries of a term is
    /// `(v, v * factor)`. Its fold is `v * (1 + x * (1 + factor))`.
    fn bind_low(&mut self, x: F) {
        let _scope = counters::enter(Phase::BeepWeights);
        self.folds.push(x);
        for term in &mut self.terms {
            term.scalar *= F::ONE + x * (F::ONE + term.factors[term.used]);
            term.used += 1;
        }
    }

    /// The product of the folded weight vector with the last message.
    fn dot(&self, message: &[F], point: &[F], batch: &[F]) -> Option<F> {
        let _scope = counters::enter(Phase::BeepWeights);
        let mut sum = self.scale * ring_switch_dot(message, point, batch, &self.folds)?;
        for term in &self.terms {
            sum += term.scalar * evaluate(message, &term.factors[term.used..])?;
        }
        Some(sum)
    }
}

/// The sum of `message[j]` times the factors of the set bits of `j`.
/// This costs `message.len() - 1` products.
fn evaluate(message: &[F], factors: &[F]) -> Option<F> {
    if message.len() != 1 << factors.len() {
        return None;
    }
    let mut values = message.to_vec();
    for &factor in factors {
        for i in 0..values.len() / 2 {
            values[i] = values[2 * i] + factor * values[2 * i + 1];
        }
        values.truncate(values.len() / 2);
    }
    Some(values[0])
}

/// An element of the tensor product of the field with itself over GF(2).
/// `columns[k]` is the left coefficient of the right basis element `X^k`.
struct Tensor([F; FIELD_BITS]);

impl Tensor {
    /// Bit `k` of entry `l` of the result is bit `l` of entry `k`.
    fn transpose(values: &[F; FIELD_BITS]) -> [F; FIELD_BITS] {
        let mut result = [0u128; FIELD_BITS];
        for (k, value) in values.iter().enumerate() {
            let mut bits = value.bits();
            while bits != 0 {
                result[bits.trailing_zeros() as usize] |= 1 << k;
                bits &= bits - 1;
            }
        }
        result.map(F::from_bits)
    }

    /// Multiply by `1 (x) 1 + x (x) 1 + 1 (x) p`. This is the sum of
    /// `eq(x, h) (x) eq(p, h)` for the two values of the bit `h`.
    fn fold(&mut self, x: F, p: F) {
        // The rows are the right coefficients of the left basis elements.
        let rows = Self::transpose(&self.0).map(|row| row * p);
        let right = Self::transpose(&rows);
        for (column, right) in self.0.iter_mut().zip(right) {
            *column += *column * x + right;
        }
    }
}

/// The product of the last message with the folded ring-switch term.
///
/// Entry `u` of the folded term is the sum over the folded bits `h` of
/// `eq(folds, h) * phi(eq(low, h) * eq(high, u))`. The sum over `u` with
/// the message is `Phi(T * M)`. Here `T` is the product of the tensors
/// `1 + x (x) 1 + 1 (x) p` of the folded variables, `M` is the sum of
/// `message[u] (x) eq(high, u)`, and `Phi(a (x) y)` is `a * phi(y)`.
fn ring_switch_dot(message: &[F], point: &[F], batch: &[F], folds: &[F]) -> Option<F> {
    let (low, high) = point.split_at_checked(folds.len())?;
    if message.len() != 1 << high.len() || batch.len() != FIELD_BITS {
        return None;
    }
    let mut columns = [F::ZERO; FIELD_BITS];
    for (&word, weight) in message.iter().zip(equality_table(high)) {
        let mut bits = weight.bits();
        while bits != 0 {
            columns[bits.trailing_zeros() as usize] += word;
            bits &= bits - 1;
        }
    }
    let mut tensor = Tensor(columns);
    for (&x, &p) in folds.iter().zip(low) {
        tensor.fold(x, p);
    }
    Some(dot(&tensor.0, batch))
}

/// The dense ring-switch term. Only a profile without `noweights` uses it,
/// for the transcript.
fn dense_weights(point: &[F], batch: &[F]) -> Vec<F> {
    equality_table(point)
        .into_iter()
        .map(|value| {
            let mut bits = value.bits();
            let mut sum = F::ZERO;
            while bits != 0 {
                sum += batch[bits.trailing_zeros() as usize];
                bits &= bits - 1;
            }
            sum
        })
        .collect()
}

pub(in crate::plonk::bitz::pcs) fn verify(
    policy: &Policy,
    claim: ClosedClaim<'_>,
    proof: &[u8],
) -> bool {
    let _scope = counters::enter(Phase::Beep);
    let mut transcript = Transcript::new(policy, Wire::Verify(proof));
    run(policy, claim, &mut transcript).is_some() && matches!(transcript.wire, Wire::Verify([]))
}

fn run(policy: &Policy, statement: ClosedClaim<'_>, transcript: &mut Transcript<'_>) -> Option<()> {
    let ClosedClaim {
        mut root,
        binding,
        context,
        point,
        batch,
        target,
    } = statement;
    // Only the clear profile has this structure.
    if policy.active_words.is_some()
        || binding.mixer_seed.is_some()
        || point.len() != policy.packed_log
        || batch.len() != FIELD_BITS
    {
        return None;
    }
    let sent = || -> Vec<F> { unreachable!("the verifier reads each message") };
    let basis = NovelBasis::new(policy.packed_log);
    let mut log = policy.packed_log;
    let mut params = policy.params(0, log);
    let initial = policy.security(&params, 0);
    policy.bind_policy(&mut transcript.challenger, root, None);
    transcript.challenger.absorb_slice(&binding.values);
    transcript.challenger.absorb_slice(&context);
    if !policy.prep.no_weights {
        let weights = counters::scope(Phase::BeepWeights, || dense_weights(point, batch));
        for weight in weights {
            transcript.challenger.absorb_slice(&weight.to_bytes());
        }
    }
    transcript.challenger.absorb_slice(&target.to_bytes());
    // The points of `Policy::binding_rows`.
    let mut challenger = policy.transcript("Halo2 BEEP witness binding v1");
    policy.bind_policy(&mut challenger, root, None);
    let pins = challenger.fields(BINDING_SAMPLES);
    let pin_claims: Vec<_> = binding
        .values
        .chunks_exact(16)
        .map(|chunk| F::from_bytes(chunk.try_into().unwrap()))
        .collect();
    transcript.work(initial.batch_work, Work::Batch)?;
    let gamma = transcript.points(pins.len() + 1);
    let mut claim = gamma[0] * target + dot(&gamma[1..], &pin_claims);
    let mut weights = Weights::new();
    weights.batch(&basis, log, &gamma, &pins);

    for (level, geometry) in policy.levels().iter().enumerate() {
        let security = policy.security(&params, level);
        let mut fold_point = Vec::with_capacity(geometry.lanes_log);
        for _ in 0..geometry.lanes_log {
            log -= 1;
            let evaders = transcript.points(security.fold_samples(log));
            let answers = transcript.fields(2 * evaders.len(), sent)?;
            let polynomial = transcript.fields(2, sent)?;
            transcript.work(security.fold_work, Work::Fold)?;
            let x = transcript.challenger.field();
            fold_point.push(x);
            claim = polynomial[0] + x * (claim + (x + F::ONE) * polynomial[1]);
            weights.bind_low(x);

            transcript.work(security.batch_work, Work::Batch)?;
            let gamma = transcript.points(evaders.len() + 1);
            claim *= gamma[0];
            for (pair, &coeff) in answers.chunks_exact(2).zip(&gamma[1..]) {
                claim += coeff * interpolate(pair[0], pair[1], x);
            }
            weights.batch(&basis, log, &gamma, &evaders);
        }

        let (next, final_message) = if level + 1 == policy.level_count {
            let message = transcript.fields(1 << log, sent)?;
            if weights.dot(&message, point, batch)? != claim {
                return None;
            }
            (None, Some(message))
        } else {
            let new_params = policy.params(level + 1, log);
            let new_security = policy.security(&new_params, level + 1);
            let new_root = transcript.hashes(1, || unreachable!())?[0];
            let pins = transcript.points(new_security.binding_samples(log));
            let pin_claims = transcript.fields(pins.len(), sent)?;
            (
                Some((new_params, new_security, new_root, pins, pin_claims)),
                None,
            )
        };

        transcript.work(policy.query_work, Work::Query)?;
        let cap_log = policy
            .prep
            .cap_log
            .map(|cap_log| usize::from(cap_log).min(security.positions.ilog2() as usize));
        let indices = if cap_log.is_some() {
            transcript.repeated_positions(security.queries, security.positions)
        } else {
            transcript.positions(security.queries, security.positions)
        };
        let width = params.lanes();
        let fold_basis = equality_table(&fold_point);
        let opened = if let Some(message) = &final_message {
            // Each row costs `2^log - 1` products here. The dense verifier
            // uses two times that number.
            let expected: Vec<_> = indices
                .iter()
                .map(|&i| evaluate(message, &basis.factors(log, F::from_bits(i as u128))))
                .collect::<Option<_>>()?;
            transcript.final_rows(
                security.queries,
                &fold_basis,
                cap_log.is_some(),
                sent,
                |j| expected[j],
            )?
        } else {
            transcript.opened_rows(security.queries * width, sent)?
        };
        let (cap, siblings) = if let Some(cap_log) = cap_log {
            let cap = if cap_log == 0 {
                vec![root]
            } else {
                transcript.opening_hashes(1 << cap_log, || unreachable!())?
            };
            let length = security.positions.ilog2() as usize - cap_log;
            let siblings = transcript.opening_hashes(indices.len() * length, || unreachable!())?;
            (Some(cap), siblings)
        } else {
            let hash_count = commitment::sibling_count(&indices, security.positions);
            (
                None,
                transcript.opening_hashes(hash_count, || unreachable!())?,
            )
        };
        // EXPERIMENT (first recursion, SHA3): the hashes of the profile, as
        // in `prove_or_verify`.
        let hashes = policy.prep.tree_hashes();
        let leaf_hashes: Vec<_> = opened
            .chunks_exact(width)
            .map(|row| hashes.leaf(row))
            .collect();
        let authentic = match &cap {
            Some(cap) => hashes.verify_paths(
                root,
                security.positions,
                cap,
                &indices,
                &leaf_hashes,
                &siblings,
            ),
            None => hashes.verify(root, security.positions, &indices, &leaf_hashes, &siblings),
        };
        if !authentic {
            return None;
        }
        if final_message.is_some() {
            // The reconstructed lanes already enforce the fold relation.
            return Some(());
        }
        let folded_queries: Vec<_> = opened
            .chunks_exact(width)
            .map(|row| dot(row, &fold_basis))
            .collect();
        let (new_params, new_security, new_root, pins, pin_claims) = next?;
        transcript.work(new_security.batch_work, Work::Batch)?;
        let gamma = transcript.points(1 + pin_claims.len() + indices.len());
        let (pin_coefficients, query_coefficients) = gamma[1..].split_at(pin_claims.len());
        claim = gamma[0] * claim
            + dot(pin_coefficients, &pin_claims)
            + dot(query_coefficients, &folded_queries);
        weights.batch(&basis, log, &gamma[..1 + pins.len()], &pins);
        for (&coeff, i) in query_coefficients.iter().zip(indices) {
            weights.push(&basis, log, coeff, F::from_bits(i as u128));
        }
        params = new_params;
        root = new_root;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The structured product is the product with the dense folded vector.
    #[test]
    fn structured_weights_match_the_dense_vector() {
        const LOG: usize = 9;
        const FOLDS: usize = 5;
        let field =
            |seed: u128| F::from_bits(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835));
        let point: Vec<_> = (0..LOG as u128).map(|i| field(i + 3)).collect();
        let batch: Vec<_> = (0..FIELD_BITS as u128).map(|i| field(i + 100)).collect();
        let basis = NovelBasis::new(LOG);
        let mut dense = dense_weights(&point, &batch);
        let mut closed = Weights::new();
        let mut log = LOG;
        let batch_dense = |dense: &mut Vec<F>, log: usize, gamma: &[F], points: &[F]| {
            let rows: Vec<_> = points.iter().map(|&z| basis.at(log, z)).collect();
            super::super::batch_weights(dense, gamma, &rows);
        };
        let gamma = [field(7), field(8), field(9)];
        let points = [field(10), field(11)];
        batch_dense(&mut dense, log, &gamma, &points);
        closed.batch(&basis, log, &gamma, &points);
        for fold in 0..FOLDS as u128 {
            log -= 1;
            let x = field(20 + fold);
            super::super::bind_low(&mut dense, x);
            closed.bind_low(x);
            let gamma = [field(30 + fold), field(40 + fold)];
            let points = [field(50 + fold)];
            batch_dense(&mut dense, log, &gamma, &points);
            closed.batch(&basis, log, &gamma, &points);
        }
        let message: Vec<_> = (0..1u128 << log).map(|i| field(i + 1000)).collect();
        assert_eq!(
            closed.dot(&message, &point, &batch),
            Some(dot(&dense, &message))
        );
        // The row of a query position.
        let row = basis.at(log, F::from_bits(5));
        assert_eq!(
            evaluate(&message, &basis.factors(log, F::from_bits(5))),
            Some(dot(&message, &row))
        );
    }
}
