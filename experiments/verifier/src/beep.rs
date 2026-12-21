//! The BEEP opening of the clear profile, as `closed::run` checks it
//! (`pcs/beep/closed.rs`). The transcript is the transcript of that
//! function, step by step.

use halo2_proofs::plonk::bitz::{
    recursion_api::{gf128_inverse, merkle_leaf_with, merkle_verify_paths_with, BeepLayout},
    BinaryWire,
};
use recursion::{
    merkle::{self, HashKind},
    native::novel_basis_constants,
    GadgetError, WORD_BITS,
};

use crate::dual::{bit, Bytes, Gf, Reader, Tx, V};

/// The claim that the ring switch leaves: the packed words, weighted by
/// the structured ring-switch vector, have the value `target`.
pub struct PackedClaim {
    /// The root of the witness commitment.
    pub root: Bytes,
    /// The two binding values of the commitment (16 bytes each).
    pub binding: Bytes,
    /// The digest of the ring-switch transcript.
    pub context: Bytes,
    /// The coordinates of the packed words in the ring-switch point.
    pub point: Vec<Gf>,
    /// The weight of each of the 128 slices.
    pub batch: Vec<Gf>,
    pub target: Gf,
}

/// One structured term of the weight vector (`Term` in `closed.rs`).
struct Term {
    scalar: Gf,
    factors: Vec<Gf>,
    used: usize,
}

struct Weights {
    scale: Gf,
    terms: Vec<Term>,
    folds: Vec<Gf>,
    normalizers: Vec<u128>,
    inverses: Vec<u128>,
}

impl Weights {
    /// The factors of the basis row of `point` on `log` variables
    /// (`NovelBasis::factors`).
    fn factors(&self, v: &mut V, log: usize, point: &Gf) -> Result<Vec<Gf>, GadgetError> {
        let mut value = point.clone();
        let mut factors = Vec::with_capacity(log);
        for i in 0..log {
            factors.push(v.scale(&value, self.inverses[i]));
            if i + 1 < log {
                let shifted = v.add(&value, &v.constant(self.normalizers[i]))?;
                value = v.mul(&value, &shifted)?;
            }
        }
        Ok(factors)
    }

    fn push(&mut self, v: &mut V, log: usize, scalar: &Gf, point: &Gf) -> Result<(), GadgetError> {
        let factors = self.factors(v, log, point)?;
        self.terms.push(Term {
            scalar: scalar.clone(),
            factors,
            used: 0,
        });
        Ok(())
    }

    /// Multiply the vector by `gamma[0]`. Then add `gamma[1 + i]` times the
    /// basis row of `points[i]`.
    fn batch(
        &mut self,
        v: &mut V,
        log: usize,
        gamma: &[Gf],
        points: &[Gf],
    ) -> Result<(), GadgetError> {
        let (weight, coefficients) = gamma.split_first().ok_or(GadgetError::Shape)?;
        if coefficients.len() != points.len() {
            return Err(GadgetError::Shape);
        }
        self.scale = v.mul(&self.scale, weight)?;
        for term in &mut self.terms {
            term.scalar = v.mul(&term.scalar, weight)?;
        }
        for (scalar, point) in coefficients.iter().zip(points) {
            self.push(v, log, scalar, point)?;
        }
        Ok(())
    }

    /// Fold the lowest variable at `x`.
    fn bind_low(&mut self, v: &mut V, x: &Gf) -> Result<(), GadgetError> {
        self.folds.push(x.clone());
        for term in &mut self.terms {
            // scalar * (1 + x * (1 + factor))
            let factor = v.plus_one(&term.factors[term.used])?;
            let high = v.mul(x, &factor)?;
            let weight = v.plus_one(&high)?;
            term.scalar = v.mul(&term.scalar, &weight)?;
            term.used += 1;
        }
        Ok(())
    }
}

/// The sum of `message[j]` times the factors of the set bits of `j`.
fn evaluate(v: &mut V, message: &[Gf], factors: &[Gf]) -> Result<Gf, GadgetError> {
    if message.len() != 1 << factors.len() {
        return Err(GadgetError::Shape);
    }
    let mut values = message.to_vec();
    for factor in factors {
        let mut next = Vec::with_capacity(values.len() / 2);
        for pair in values.chunks_exact(2) {
            next.push(v.mul_add(factor, &pair[1], &pair[0])?);
        }
        values = next;
    }
    values.pop().ok_or(GadgetError::Shape)
}

/// The transpose of a 128 x 128 bit matrix of committed words: bit `k` of
/// word `l` of the result is bit `l` of word `k`. Each new word gets 128
/// slots. No gate has a product.
pub fn transpose(v: &mut V, words: &[Gf]) -> Result<Vec<Gf>, GadgetError> {
    if words.len() != WORD_BITS {
        return Err(GadgetError::Shape);
    }
    let mut bits = Vec::with_capacity(WORD_BITS);
    for word in words {
        bits.push(v.bytes(word)?.wires);
    }
    (0..WORD_BITS)
        .map(|l| {
            let wires: Vec<BinaryWire> = bits.iter().map(|word| word[l].clone()).collect();
            let value = words.iter().enumerate().fold(0u128, |value, (k, word)| {
                value | ((word.value >> l & 1) << k)
            });
            v.word_of_wires(&wires, value)
        })
        .collect()
}

/// The product of the last message with the folded ring-switch term
/// (`ring_switch_dot` in `closed.rs`).
///
/// The tensor `M` is the sum of `message[u] (x) eq(high, u)`. Its column
/// `k` is the sum of the message words whose weight has bit `k`. Each
/// pair of a weight bit and a message word costs 128 AND gates.
fn ring_switch_dot(
    v: &mut V,
    message: &[(Gf, Bytes)],
    point: &[Gf],
    batch: &[Gf],
    folds: &[Gf],
) -> Result<Gf, GadgetError> {
    let (low, high) = point
        .split_at_checked(folds.len())
        .ok_or(GadgetError::Shape)?;
    if message.len() != 1 << high.len() || batch.len() != WORD_BITS {
        return Err(GadgetError::Shape);
    }
    let weights = v.eq_table(high)?;
    let mut column_wires = vec![vec![BinaryWire::default(); WORD_BITS]; WORD_BITS];
    let mut column_values = [0u128; WORD_BITS];
    for ((_, word), weight) in message.iter().zip(&weights) {
        let weight_bits = v.bytes(weight)?;
        for k in 0..WORD_BITS {
            if weight.value >> k & 1 == 1 {
                column_values[k] ^= u128::from_le_bytes(
                    word.value[..].try_into().map_err(|_| GadgetError::Length)?,
                );
            }
            for (column, wire) in column_wires[k].iter_mut().zip(&word.wires) {
                let product = bit(v.circuit.builder.and(&weight_bits.wires[k], wire))?;
                // EXPERIMENT (engineering pass): the sum grows in place.
                v.circuit.builder.xor_assign(column, &product)?;
            }
        }
    }
    let mut columns = Vec::with_capacity(WORD_BITS);
    for (wires, value) in column_wires.iter().zip(column_values) {
        columns.push(v.word_of_wires(wires, value)?);
    }
    // `Tensor::fold`: multiply by `1 (x) 1 + x (x) 1 + 1 (x) p`.
    for (x, p) in folds.iter().zip(low) {
        let mut rows = transpose(v, &columns)?;
        for row in &mut rows {
            *row = v.mul(row, p)?;
        }
        let right = transpose(v, &rows)?;
        for (column, right) in columns.iter_mut().zip(&right) {
            let sum = v.add(column, right)?;
            *column = v.mul_add(column, x, &sum)?;
        }
    }
    v.dot(&columns, batch)
}

/// Require a challenge to differ from one: the OR of the bits of
/// `x + 1` is one. The cost is 127 AND gates.
fn check_not_one(v: &mut V, label: &str, x: &Gf) -> Result<(), GadgetError> {
    let bits = v.bytes(x)?.wires;
    let one = BinaryWire::constant(true);
    // `all` is one when each bit of `x + 1` is zero.
    let mut all = bits[0].clone();
    for wire in &bits[1..] {
        let zero = bit(v.circuit.builder.xor(wire, &one))?;
        all = bit(v.circuit.builder.and(&all, &zero))?;
    }
    v.check_zero(label, &[all], x.value != 1);
    Ok(())
}

fn hashes(bytes: &Bytes) -> Vec<[u8; 32]> {
    bytes
        .value
        .chunks_exact(32)
        .map(|hash| hash.try_into().expect("32 bytes"))
        .collect()
}

fn hash_wires(bytes: &Bytes) -> Vec<Vec<BinaryWire>> {
    bytes.wires.chunks_exact(256).map(<[_]>::to_vec).collect()
}

/// Check the BEEP opening of `claim` against the proof bytes of `proof`.
pub fn verify(
    v: &mut V,
    layout: &BeepLayout,
    claim: PackedClaim,
    proof: &mut Reader,
) -> Result<(), GadgetError> {
    let PackedClaim {
        mut root,
        binding,
        context,
        point,
        batch,
        target,
    } = claim;
    if point.len() != layout.packed_log || batch.len() != WORD_BITS || binding.len() != 32 {
        return Err(GadgetError::Shape);
    }
    let cap_bound = layout.cap_log.ok_or(GadgetError::Shape)?;
    let (normalizers, inverses) = novel_basis_constants(layout.packed_log);
    let mut log = layout.packed_log;

    let mut tx = Tx::new(v, "Halo2 BEEP opening v1")?;
    tx.absorb(v, &root)?;
    tx.absorb_constant(v, &layout.frame)?;
    tx.absorb(v, &binding)?;
    tx.absorb(v, &context)?;
    tx.absorb_gf(v, &target)?;
    // The points of `Policy::binding_rows`.
    let mut pin_tx = Tx::new(v, "Halo2 BEEP witness binding v1")?;
    pin_tx.absorb(v, &root)?;
    pin_tx.absorb_constant(v, &layout.frame)?;
    let pins = pin_tx.fields(v, 2)?;
    let pin_claims = [
        v.word(&binding.slice(0, 16))?,
        v.word(&binding.slice(16, 16))?,
    ];
    v.part("transcript");

    let first = layout.levels.first().ok_or(GadgetError::Shape)?;
    tx.work(
        v,
        "beep first batch work",
        &proof.take(8)?,
        first.batch_work,
    )?;
    let gamma = tx.fields(v, pins.len() + 1)?;
    v.part("transcript");
    let mut claim = v.mul(&gamma[0], &target)?;
    let pinned = v.dot(&gamma[1..], &pin_claims)?;
    claim = v.add(&claim, &pinned)?;
    let mut weights = Weights {
        scale: v.constant(1),
        terms: Vec::new(),
        folds: Vec::new(),
        normalizers,
        inverses,
    };
    weights.batch(v, log, &gamma, &pins)?;
    v.part("folds");

    let last = layout.levels.len() - 1;
    for (index, level) in layout.levels.iter().enumerate() {
        let mut fold_point = Vec::with_capacity(level.lanes_log);
        for &samples in &level.fold_samples {
            log -= 1;
            let evaders = tx.fields(v, samples)?;
            let mut answers = Vec::with_capacity(2 * samples);
            for _ in 0..2 * samples {
                let (answer, bytes) = proof.gf(v)?;
                tx.absorb(v, &bytes)?;
                answers.push(answer);
            }
            let mut polynomial = Vec::with_capacity(2);
            for _ in 0..2 {
                let (coefficient, bytes) = proof.gf(v)?;
                tx.absorb(v, &bytes)?;
                polynomial.push(coefficient);
            }
            tx.work(v, "beep fold work", &proof.take(8)?, level.fold_work)?;
            let x = tx.field(v)?;
            tx.work(v, "beep batch work", &proof.take(8)?, level.batch_work)?;
            let gamma = tx.fields(v, samples + 1)?;
            v.part("transcript");
            // claim = p0 + x * (claim + (x + 1) * p1)
            let x_one = v.plus_one(&x)?;
            let high = v.mul(&x_one, &polynomial[1])?;
            let inner = v.add(&claim, &high)?;
            claim = v.mul_add(&x, &inner, &polynomial[0])?;
            weights.bind_low(v, &x)?;
            claim = v.mul(&claim, &gamma[0])?;
            for (pair, coefficient) in answers.chunks_exact(2).zip(&gamma[1..]) {
                // interpolate(lo, hi, x) = lo + x * (hi + lo)
                let difference = v.add(&pair[0], &pair[1])?;
                let at = v.mul_add(&x, &difference, &pair[0])?;
                let term = v.mul(coefficient, &at)?;
                claim = v.add(&claim, &term)?;
            }
            weights.batch(v, log, &gamma, &evaders)?;
            fold_point.push(x);
            v.part("folds");
        }

        let lanes = 1usize << level.lanes_log;
        let positions_log = level.positions_log;
        let cap_log = cap_bound.min(positions_log);
        let mut message = Vec::new();
        let mut next = None;
        if index == last {
            for _ in 0..1usize << log {
                let (word, bytes) = proof.gf(v)?;
                tx.absorb(v, &bytes)?;
                message.push((word, bytes));
            }
            v.part("transcript");
            let words: Vec<Gf> = message.iter().map(|(word, _)| word.clone()).collect();
            let mut sum = ring_switch_dot(v, &message, &point, &batch, &weights.folds)?;
            sum = v.mul(&weights.scale, &sum)?;
            for term in &weights.terms {
                let value = evaluate(v, &words, &term.factors[term.used..])?;
                let product = v.mul(&term.scalar, &value)?;
                sum = v.add(&sum, &product)?;
            }
            v.check_eq("beep last message", &sum, &claim)?;
            v.part("last message");
        } else {
            let following = &layout.levels[index + 1];
            let new_root = proof.take(32)?;
            tx.absorb(v, &new_root)?;
            let pins = tx.fields(v, following.binding_samples)?;
            let mut pin_claims = Vec::with_capacity(pins.len());
            for _ in 0..pins.len() {
                let (value, bytes) = proof.gf(v)?;
                tx.absorb(v, &bytes)?;
                pin_claims.push(value);
            }
            next = Some((new_root, pins, pin_claims, following.batch_work));
        }

        tx.work(v, "beep query work", &proof.take(8)?, layout.query_work)?;
        let mut positions = Vec::with_capacity(level.queries);
        for _ in 0..level.queries {
            positions.push(tx.position(v, positions_log)?);
        }
        v.part("transcript");
        let fold_basis = v.eq_table(&fold_point)?;
        v.part("folds");

        // The opened rows. Each row is `lanes` words and their bytes.
        let mut rows: Vec<(Vec<Gf>, Bytes)> = Vec::with_capacity(level.queries);
        if index == last {
            // `final_rows`: the proof leaves out lane zero. The circuit
            // takes it as a private word. The fold relation fixes it,
            // because the weight of lane zero is not zero.
            for x in &fold_point {
                check_not_one(v, "beep last fold challenge is one", x)?;
            }
            let words: Vec<Gf> = message.iter().map(|(word, _)| word.clone()).collect();
            let inverse = gf128_inverse(fold_basis[0].value).unwrap_or(0);
            for (wires, position) in &positions {
                let index_word = v.word_of_wires(wires, *position as u128)?;
                let factors = weights.factors(v, log, &index_word)?;
                let expected = evaluate(v, &words, &factors)?;
                let mut row = vec![v.constant(0)];
                let mut bytes = Bytes::default();
                for _ in 1..lanes {
                    let (word, lane) = proof.gf(v)?;
                    row.push(word);
                    bytes.append(&lane);
                }
                let rest = row[1..].iter().zip(&fold_basis[1..]).fold(
                    expected.value,
                    |sum, (word, weight)| {
                        sum ^ halo2_proofs::plonk::bitz::gf128_mul(word.value, weight.value)
                    },
                );
                let omitted = halo2_proofs::plonk::bitz::gf128_mul(rest, inverse);
                row[0] = v.auxiliary_word("lane zero of a last row", omitted)?;
                let lane = v.bytes(&row[0])?;
                let folded = v.dot(&row, &fold_basis)?;
                v.check_eq("beep last row fold", &folded, &expected)?;
                rows.push((row, lane.concat(&bytes)));
            }
            v.part("folds");
        } else {
            for _ in 0..level.queries {
                let mut row = Vec::with_capacity(lanes);
                let mut bytes = Bytes::default();
                for _ in 0..lanes {
                    let (word, lane) = proof.gf(v)?;
                    row.push(word);
                    bytes.append(&lane);
                }
                rows.push((row, bytes));
            }
        }

        // The Merkle openings below the cap.
        let cap = if cap_log == 0 {
            root.clone()
        } else {
            proof.take(32 << cap_log)?
        };
        let length = positions_log - cap_log;
        let siblings = proof.take(32 * level.queries * length)?;
        let leaf_hashes: Vec<[u8; 32]> = rows
            .iter()
            .map(|(row, _)| {
                merkle_leaf_with(
                    v.hashes.leaves == HashKind::Sha3,
                    &row.iter().map(|word| word.value).collect::<Vec<_>>(),
                )
            })
            .collect();
        let authentic = merkle_verify_paths_with(
            v.hashes.nodes == HashKind::Sha3,
            root.value[..].try_into().map_err(|_| GadgetError::Length)?,
            1 << positions_log,
            &hashes(&cap),
            &positions
                .iter()
                .map(|(_, value)| *value)
                .collect::<Vec<_>>(),
            &leaf_hashes,
            &hashes(&siblings),
        );
        if !authentic {
            v.failures.push(format!("beep level {index} merkle"));
        }
        let cap_wires = hash_wires(&cap);
        let cap_root = merkle::cap_root_with(v.hashes.nodes, &mut v.circuit, &cap_wires)?;
        v.circuit.assert_equal(&cap_root, &root.wires)?;
        let sibling_wires = hash_wires(&siblings);
        for (query, ((_, bytes), (position, _))) in rows.iter().zip(&positions).enumerate() {
            merkle::open_row_below_cap_with(
                v.hashes.leaves,
                v.hashes.nodes,
                &mut v.circuit,
                &bytes.wires,
                None,
                position,
                &sibling_wires[query * length..(query + 1) * length],
                &cap_wires,
            )?;
        }
        v.part("merkle");

        let Some((new_root, pins, pin_claims, batch_work)) = next else {
            // The rows of the last level already satisfy the fold relation.
            return Ok(());
        };
        let mut folded = Vec::with_capacity(rows.len());
        for (row, _) in &rows {
            folded.push(v.dot(row, &fold_basis)?);
        }
        v.part("folds");
        tx.work(v, "beep batch work", &proof.take(8)?, batch_work)?;
        let gamma = tx.fields(v, 1 + pin_claims.len() + positions.len())?;
        v.part("transcript");
        let (pin_coefficients, query_coefficients) = gamma[1..].split_at(pin_claims.len());
        claim = v.mul(&gamma[0], &claim)?;
        let pinned = v.dot(pin_coefficients, &pin_claims)?;
        let queried = v.dot(query_coefficients, &folded)?;
        claim = v.add(&claim, &pinned)?;
        claim = v.add(&claim, &queried)?;
        weights.batch(v, log, &gamma[..1 + pins.len()], &pins)?;
        for (coefficient, (wires, position)) in query_coefficients.iter().zip(&positions) {
            let index_word = v.word_of_wires(wires, *position as u128)?;
            weights.push(v, log, coefficient, &index_word)?;
        }
        v.part("folds");
        root = new_root;
    }
    Err(GadgetError::Shape)
}
