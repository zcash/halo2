//! The BitZ reduction authenticates the integer folds with GKR. The
//! resulting bit claim and the optional BLAKE3 claim share one BEEP opening.

mod beep;
mod commitment;
mod gkr;
mod ring_switch;

use std::time::Instant;

use maybe_rayon::prelude::*;

pub(super) use self::beep::{Binding, Policy, FIRST_FOLD_LOG};
use self::{
    beep::PackedClaim,
    commitment::{Hash, Oracle},
};

use super::{
    binary_field::{dot, equality_table, F128 as F},
    circuit::relation::Packed,
    transcript::Blake3Transcript,
};

pub(super) const ARITHMETIC_FOLDS: usize = 3;
pub(super) const OPENING_RADIX: u128 = 1 << 86;
const FOLD_LOG: usize = 2;
const FOLD_LANES: usize = 1 << FOLD_LOG;
const PACKING_LOG: usize = 7;

#[derive(Clone, Copy)]
pub(super) struct Shape {
    rows_log: usize,
    columns_log: usize,
}

impl Shape {
    pub(super) fn new(rows_log: usize, columns_log: usize) -> Option<Self> {
        // The integer lifts must fit strictly inside the group order.
        let rows = 1usize.checked_shl(rows_log.try_into().ok()?)?;
        (rows_log >= PACKING_LOG
            && rows_log.checked_add(columns_log)? <= 25
            && (rows as u128).checked_mul(OPENING_RADIX - 1)? < u128::MAX)
            .then_some(Self {
                rows_log,
                columns_log,
            })
    }

    pub(super) fn log_rows(self) -> usize {
        self.rows_log
    }

    pub(super) fn log_bits(self) -> usize {
        self.rows_log + self.columns_log
    }

    pub(super) fn log_packed_len(self) -> usize {
        self.log_bits() - PACKING_LOG
    }

    pub(super) fn rows(self) -> usize {
        1 << self.rows_log
    }

    pub(super) fn columns(self) -> usize {
        1 << self.columns_log
    }

    fn frame(self) -> [u8; 2] {
        [self.rows_log as u8, self.columns_log as u8]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Root(pub(super) Hash);

type Weights = (Vec<F>, Vec<F>);
pub(super) type RowExponents = [Vec<u128>; ARITHMETIC_FOLDS];

pub(super) struct SumClaimGf {
    terms: Vec<Weights>,
    target: F,
}

impl SumClaimGf {
    pub(super) fn new(shape: Shape, terms: Vec<Weights>, target: F) -> Option<Self> {
        (!terms.is_empty()
            && terms
                .iter()
                .all(|(rows, cols)| rows.len() == shape.rows() && cols.len() == shape.columns()))
        .then_some(Self { terms, target })
    }
}

pub(super) struct PairedProof {
    pub(super) reduction: Vec<u8>,
    pub(super) opening: Vec<u8>,
}

pub(super) struct CommittedWitness {
    message: Vec<F>,
    oracle: Oracle,
}

impl CommittedWitness {
    pub(super) fn new(policy: &Policy, witness: &Packed) -> Self {
        let message: Vec<_> = witness
            .words
            .chunks_exact(2)
            .map(|w| F::from_bits(u128::from(w[0]) | (u128::from(w[1]) << 64)))
            .collect();
        let oracle = policy.initial_params().commit(&message);
        Self { message, oracle }
    }

    pub(super) fn root(&self) -> Root {
        Root(self.oracle.root())
    }

    pub(super) fn binding(&self, policy: &Policy) -> Binding {
        policy.bind(self.root().0, &self.message)
    }
}

pub(super) struct Opening<'a> {
    pub(super) shape: Shape,
    pub(super) policy: &'a Policy,
    pub(super) root: Root,
    pub(super) binding: &'a Binding,
    pub(super) context: [u8; 32],
    pub(super) compact_work: bool,
}

impl Opening<'_> {
    fn exchange<'a>(&self, domain: &str, wire: Wire<'a>) -> Exchange<'a> {
        let mut transcript = Blake3Transcript::with_domain(domain);
        transcript.absorb_slice(&self.context);
        transcript.absorb_slice(&self.root.0);
        transcript.absorb_slice(self.binding);
        transcript.absorb_slice(&self.shape.frame());
        transcript.absorb_slice(&self.policy.frame());
        if self.compact_work {
            transcript.absorb_slice(b"compact opening work v1");
        }
        Exchange {
            transcript,
            wire,
            compact_work: self.compact_work,
        }
    }

    pub(super) fn prove(
        &self,
        weights: &RowExponents,
        binary: Option<SumClaimGf>,
        witness: &Packed,
        committed: &CommittedWitness,
    ) -> Option<PairedProof> {
        let mut reduction = self.exchange("Halo2 BitZ product reduction v2", Wire::new());
        let (arithmetic, _) =
            integer_reduction(&mut reduction, self.shape, weights, Some(witness))?;
        let reduction = reduction.into_bytes();
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::new());
        opening.transcript.absorb_slice(&reduction);
        let claim = batch(&mut opening, arithmetic, binary);
        let (weights, target) =
            ring_switch::reduce(&mut opening, self.shape, claim, Some(witness))?;
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        let proof = beep::prove(self.policy, claim, &committed.message, &committed.oracle)?;
        let mut opening = opening.into_bytes();
        opening.extend_from_slice(&proof);
        Some(PairedProof { reduction, opening })
    }

    pub(super) fn verify(
        &self,
        weights: &RowExponents,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
    ) -> Option<[Vec<u128>; ARITHMETIC_FOLDS]> {
        let mut reduction = self.exchange(
            "Halo2 BitZ product reduction v2",
            Wire::Verify(&proof.reduction),
        );
        let (arithmetic, folds) = integer_reduction(&mut reduction, self.shape, weights, None)?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.transcript.absorb_slice(&proof.reduction);
        let claim = batch(&mut opening, arithmetic, binary);
        let (weights, target) = ring_switch::reduce(&mut opening, self.shape, claim, None)?;
        let claim = PackedClaim {
            root: self.root.0,
            binding: self.binding,
            context: opening.context(),
            weights,
            target,
        };
        beep::verify(self.policy, claim, opening.remaining()).then_some(folds)
    }
}

/// Each term is a factored row-by-column coefficient table. All weights are
/// derived from earlier challenges, public inputs and already bound messages.
fn batch(
    exchange: &mut Exchange<'_>,
    mut arithmetic: SumClaimGf,
    binary: Option<SumClaimGf>,
) -> SumClaimGf {
    if let Some(mut binary) = binary {
        exchange
            .transcript
            .absorb_slice(&arithmetic.target.to_bytes());
        exchange.transcript.absorb_slice(&binary.target.to_bytes());
        let beta = exchange.transcript.field();
        arithmetic.target += beta * binary.target;
        for (_, columns) in &mut binary.terms {
            columns.iter_mut().for_each(|col| *col *= beta);
        }
        arithmetic.terms.extend(binary.terms);
    }
    arithmetic
}

fn integer_reduction(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    weights: &RowExponents,
    witness: Option<&Packed>,
) -> Option<(SumClaimGf, [Vec<u128>; ARITHMETIC_FOLDS])> {
    let start = Instant::now();
    let exp = Powers::new();
    let column_sums = witness.map(|witness| integer_folds(witness, shape, weights));
    let folds: [Vec<u128>; ARITHMETIC_FOLDS] = weights
        .iter()
        .enumerate()
        .map(|(fold, rows)| {
            let bound = rows.iter().sum::<u128>();
            (0..shape.columns())
                .map(|column| {
                    let value = exchange
                        .message(|| column_sums.as_ref().unwrap()[column][fold].to_le_bytes())?;
                    let value = u128::from_le_bytes(value);
                    (value <= bound).then_some(value)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    let mut roots: Vec<_> = folds.iter().flatten().map(|&value| exp.at(value)).collect();
    // The padded fourth lane is the constant-one product tree.
    roots.resize(FOLD_LANES * shape.columns(), F::ONE);
    let target = dot(&roots, &equality_table(&point));
    let images: [Vec<F>; ARITHMETIC_FOLDS] = weights.each_ref().map(|rows| {
        rows.into_par_iter()
            .map(|&value| exp.row_image(value))
            .collect()
    });
    let folds_done = Instant::now();
    let (point, target) = gkr::reduce(exchange, shape, &images, witness, point, target)?;
    if witness.is_some() && std::env::var_os("IRONWOOD_BITZ_OPENING_TIMINGS").is_some() {
        eprintln!(
            "bitz_integer folds_ms={:.3} product_reduction_ms={:.3}",
            (folds_done - start).as_secs_f64() * 1e3,
            folds_done.elapsed().as_secs_f64() * 1e3
        );
    }

    // The terminal leaf is 1 + (g^u - 1) b. The same bit appears in all
    // three folds, so the fold coordinates join the public row weights.
    let (column_point, rest) = point.split_at(shape.columns_log);
    let (fold_point, row_point) = rest.split_at(FOLD_LOG);
    let fold_weights = equality_table(fold_point);
    let rows = equality_table(row_point)
        .into_iter()
        .enumerate()
        .map(|(row, weight)| {
            let coefficient = images
                .iter()
                .zip(&fold_weights)
                .fold(F::ZERO, |sum, (values, &alpha)| {
                    sum + alpha * (values[row] + F::ONE)
                });
            weight * coefficient
        })
        .collect();
    let cols = equality_table(column_point);
    let claim = SumClaimGf::new(shape, vec![(rows, cols)], target + F::ONE)?;
    Some((claim, folds))
}

/// Sum the row exponents for each column, visiting the witness bits once for
/// all of the integer lifts.
fn integer_folds(
    witness: &Packed,
    shape: Shape,
    weights: &RowExponents,
) -> Vec<[u128; ARITHMETIC_FOLDS]> {
    let words = shape.rows() / 64;
    (0..shape.columns())
        .into_par_iter()
        .map(|column| {
            let mut sums = [0; ARITHMETIC_FOLDS];
            for (word, &bits) in witness.words[column * words..][..words].iter().enumerate() {
                let offset = word * 64;
                let mut bits = bits;
                while bits != 0 {
                    let row = offset + bits.trailing_zeros() as usize;
                    for (sum, weights) in sums.iter_mut().zip(weights) {
                        *sum += weights[row];
                    }
                    bits &= bits - 1;
                }
            }
            sums
        })
        .collect()
}

struct Powers([[F; 256]; 16]);

impl Powers {
    fn new() -> Self {
        // X generates the multiplicative group of this polynomial field.
        // The test below checks all nine prime factors of its order.
        let mut power = F::from_bits(2);
        Self(std::array::from_fn(|_| {
            let mut element = F::ONE;
            std::array::from_fn(|i| {
                let current = element;
                element *= power;
                if i == 255 {
                    power = element;
                }
                current
            })
        }))
    }

    fn row_image(&self, exponent: u128) -> F {
        const ROW_BYTES: usize = (OPENING_RADIX.trailing_zeros() as usize).div_ceil(8);
        if exponent >= OPENING_RADIX {
            return self.at(exponent);
        }
        let bytes = exponent.to_le_bytes();
        let powers: [F; ROW_BYTES] = std::array::from_fn(|i| self.0[i][bytes[i] as usize]);
        // The independent halves shorten the multiplication dependency chain.
        let (low, high) = powers.split_at(ROW_BYTES / 2);
        let product = |powers: &[F]| powers.iter().copied().reduce(|a, b| a * b).unwrap();
        product(low) * product(high)
    }

    fn at(&self, exponent: u128) -> F {
        exponent
            .to_le_bytes()
            .iter()
            .zip(&self.0)
            .rev()
            .skip_while(|(&byte, _)| byte == 0)
            .fold(F::ONE, |total, (&byte, table)| total * table[byte as usize])
    }
}

enum Wire<'a> {
    Prove(Vec<u8>),
    Verify(&'a [u8]),
}

impl Wire<'_> {
    fn new() -> Self {
        Self::Prove(Vec::new())
    }
}

struct Exchange<'a> {
    transcript: Blake3Transcript,
    wire: Wire<'a>,
    compact_work: bool,
}

impl Exchange<'_> {
    fn message<const LEN: usize>(
        &mut self,
        produce: impl FnOnce() -> [u8; LEN],
    ) -> Option<[u8; LEN]> {
        let message = match &mut self.wire {
            Wire::Prove(bytes) => {
                let message = produce();
                bytes.extend_from_slice(&message);
                message
            }
            Wire::Verify(bytes) => {
                let (message, rest) = bytes.split_at_checked(LEN)?;
                *bytes = rest;
                message.try_into().ok()?
            }
        };
        self.transcript.absorb_slice(&message);
        Some(message)
    }

    fn field(&mut self, produce: impl FnOnce() -> F) -> Option<F> {
        self.message(|| produce().to_bytes()).map(F::from_bytes)
    }

    fn challenge(&mut self, coordinates: usize) -> Option<Vec<F>> {
        // Match the previous opening's local work for a challenge block.
        // The optimistic algebraic term is bounded by 3k / 2^128.
        let bits = (3 * coordinates - 1).ilog2() + 1;
        match &mut self.wire {
            Wire::Prove(bytes) => {
                let nonce = self.transcript.grind(bits);
                if self.compact_work {
                    // These local challenges require at most six bits of work.
                    // The transcript still absorbs the nonce as a u64.
                    bytes.extend_from_slice(&u16::try_from(nonce).ok()?.to_le_bytes());
                } else {
                    bytes.extend_from_slice(&nonce.to_le_bytes());
                }
            }
            Wire::Verify(bytes) => {
                let nonce = if self.compact_work {
                    let (nonce, rest) = bytes.split_at_checked(2)?;
                    *bytes = rest;
                    u64::from(u16::from_le_bytes(nonce.try_into().ok()?))
                } else {
                    let (nonce, rest) = bytes.split_at_checked(8)?;
                    *bytes = rest;
                    u64::from_le_bytes(nonce.try_into().ok()?)
                };
                self.transcript.check_work(nonce, bits)?;
            }
        };
        Some(self.transcript.fields(coordinates))
    }

    fn scalar(&mut self) -> Option<F> {
        Some(self.challenge(1)?[0])
    }

    fn into_bytes(self) -> Vec<u8> {
        match self.wire {
            Wire::Prove(bytes) => bytes,
            Wire::Verify(_) => unreachable!(),
        }
    }

    fn remaining(&self) -> &[u8] {
        match self.wire {
            Wire::Prove(_) => unreachable!(),
            Wire::Verify(bytes) => bytes,
        }
    }

    fn context(&mut self) -> [u8; 32] {
        let mut context = [0; 32];
        self.transcript.fill_sampling_bytes(&mut context);
        context
    }
}

/// Lookup tables for a binary linear form in groups of eight coefficients.
struct BitLinearMap(Vec<[F; 256]>);

impl BitLinearMap {
    fn new(coefficients: &[F]) -> Self {
        Self(
            coefficients
                .chunks(8)
                .map(|bits| {
                    let mut table = [F::ZERO; 256];
                    for (i, &bit) in bits.iter().enumerate() {
                        let n = 1 << i;
                        for j in 0..n {
                            table[j + n] = table[j] + bit;
                        }
                    }
                    // The short final group has no coefficients for higher bits.
                    for i in (1 << bits.len())..table.len() {
                        table[i] = table[i % (1 << bits.len())];
                    }
                    table
                })
                .collect(),
        )
    }

    fn at(&self, offset: usize, mask: &[u8]) -> F {
        mask.iter()
            .zip(&self.0[offset..])
            .fold(F::ZERO, |sum, (&byte, table)| sum + table[byte as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_image_generator() {
        let generator = F::from_bits(2);
        let powers = Powers::new();
        for prime in [3, 5, 17, 257, 641, 65537, 274177, 6700417, 67280421310721] {
            let x = u128::MAX / prime;
            assert_ne!(generator.pow(x), F::ONE);
            assert_eq!(powers.at(x), generator.pow(x));
        }
        assert_eq!(powers.at(0), F::ONE);
        assert_eq!(powers.at(u128::MAX), F::ONE);
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn opens_integer_and_binary_claims_against_one_commitment() {
        let shape = Shape::new(7, 10).unwrap();
        let policy = Policy::new(shape.log_packed_len(), [4, 5], 0, 4).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, word) in witness.words.iter_mut().enumerate() {
            *word = (i as u64).wrapping_mul(0xc32b_ad02_da66_7dcd);
        }
        let committed = CommittedWitness::new(&policy, &witness);
        let binding = committed.binding(&policy);
        let statement = Opening {
            shape,
            policy: &policy,
            root: committed.root(),
            binding: &binding,
            context: [37; 32],
            compact_work: false,
        };
        let weights: RowExponents = std::array::from_fn(|fold| {
            (0..shape.rows())
                .map(|i| (OPENING_RADIX - 1) - ((fold + 2) * i) as u128)
                .collect()
        });
        let binary = || {
            let rows: Vec<_> = (0..shape.rows())
                .map(|row| F::from_bits((3 * row + 1) as u128))
                .collect();
            let mut columns = vec![F::ZERO; shape.columns()];
            columns[9] = F::from_bits(57);
            columns[71] = F::from_bits(17);
            let expected = columns
                .iter()
                .enumerate()
                .fold(F::ZERO, |sum, (col, &value)| {
                    sum + rows
                        .iter()
                        .enumerate()
                        .fold(F::ZERO, |acc, (row, &weight)| {
                            if witness.bit(col * shape.rows() + row) {
                                acc + value * weight
                            } else {
                                acc
                            }
                        })
                });
            SumClaimGf::new(shape, vec![(rows, columns)], expected).unwrap()
        };
        let mut proof = statement
            .prove(&weights, Some(binary()), &witness, &committed)
            .unwrap();
        let expected = weights.each_ref().map(|rows| {
            (0..shape.columns())
                .map(|col| {
                    rows.iter()
                        .enumerate()
                        .filter(|(row, _)| witness.bit(col * shape.rows() + row))
                        .map(|(_, &weight)| weight)
                        .sum()
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(
            statement.verify(&weights, Some(binary()), &proof).unwrap(),
            expected
        );
        assert!(statement.verify(&weights, None, &proof).is_none());

        proof.reduction[0] ^= 1;
        assert!(statement.verify(&weights, Some(binary()), &proof).is_none());
        proof.reduction[0] ^= 1;
        *proof.opening.last_mut().unwrap() ^= 1;
        assert!(statement.verify(&weights, Some(binary()), &proof).is_none());
    }
}
