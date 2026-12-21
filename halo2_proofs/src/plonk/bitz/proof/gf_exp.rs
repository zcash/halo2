//! EXPERIMENT (exponent rows): one GKR for all rows `c = g^e`.
//!
//! Row `j` has a public base `g_j`, exponent bits `e_(j,i)` and a
//! committed word `c_j`. The leaf `(j, i)` is `1 + e_(j,i) * (g_j^(2^i) + 1)`.
//! It is `g_j^(2^i)` when the bit is one and one when the bit is zero. A
//! row without bit `i` and an index without a row have the leaf one. The
//! product of the 128 leaves of row `j` is `g_j^(e_j)`.
//!
//! The leaves are the lowest layer of a forest of binary product trees of
//! depth 7. Layer `d` has `2^d` nodes for each row. Node `x` of layer `d`
//! is the product of the nodes `x` and `x + 2^(n + d)` of layer `d + 1`,
//! where `2^n` is the padded number of rows. Leaf `(j, i)` has the index
//! `j + i * 2^n`.
//!
//! 1. The verifier samples `tau`. The prover sends `root`, the sum of
//!    `eq(tau, j) * c_j` over the rows. The claim on layer 0 at `tau` is
//!    `root` plus the weight of the indices without a row.
//! 2. For each layer, a sumcheck reduces the claim `P_d(y) = v` to the two
//!    values `P_(d+1)(r, 0)` and `P_(d+1)(r, 1)`. The verifier checks that
//!    their product is the last claim of the sumcheck, samples a new
//!    coordinate and joins the two values to one claim on layer `d + 1`.
//!    This is the protocol of `pcs/gkr.rs` (`reduce_dense`, with the round
//!    of `reduce_round_coefficients`), in the main transcript.
//! 3. The last claim is on the leaves at a point `(r, s)`. It is linear in
//!    the exponent bits: bit `(j, i)` has the weight
//!    `eq(r, j) * eq(s, i) * (g_j^(2^i) + 1)`, and the constant is one.
//! 4. The verifier samples `eta`. The claim `eta * root + eta^2 * leaf` is
//!    one linear claim on the committed bits. It joins the claim of the
//!    bit gates, as the claim of the product rows does.

use std::fmt;

use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, ProductSum, F128 as Gf},
    circuit::{binary_circuit::gf::exp::TREE_LOG, relation::Packed},
    pcs::{Shape, SumClaimGf, LAZY_SIZE},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    binary_sumcheck::{deferred::SplitEq, BitSums, ColumnSums},
    gf_rows::read_word,
    proof_encoding::{read_rounds, take, write_rounds},
    sumcheck::{absorb, arity, check_work, fold, grind, prove_round, Round, SumcheckField},
};

/// A failure of the exponent-row prover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GfExpError {
    /// A word or an exponent bit is outside the grid of the opening.
    Shape,
    /// The witness does not satisfy an exponent row.
    Unsatisfied,
    /// The profile masks the bit gates. It has no masked exponent rows.
    MaskedProfile,
}

impl fmt::Display for GfExpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shape => "GF exponent rows do not fit the opening shape",
            Self::Unsatisfied => "the witness does not satisfy a GF exponent row",
            Self::MaskedProfile => "GF exponent rows need a profile with clear binary gates",
        })
    }
}

/// The sumcheck of one layer and the two values of the layer below.
pub(super) struct Layer {
    pub(super) rounds: Vec<Round<Gf>>,
    pub(super) values: [Gf; 2],
    nonce: u64,
}

pub(super) struct GfExpProof {
    batch_nonce: u64,
    pub(super) root: Gf,
    pub(super) layers: Vec<Layer>,
    combine_nonce: u64,
}

/// The challenges of one exponent-row proof.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct ExpPoint {
    /// The batch point of the rows.
    pub(in crate::plonk::bitz::proof) tau: Vec<Gf>,
    /// The point of the leaf claim: the row index, then the bit index.
    pub(in crate::plonk::bitz::proof) leaf: Vec<Gf>,
    /// The challenge that joins the root claim and the leaf claim.
    pub(in crate::plonk::bitz::proof) eta: Gf,
}

const DOMAIN: &[u8] = b"GF exponent rows v1";

/// The depth of a product tree: the number of variables of the bit index.
pub(in crate::plonk::bitz::proof) const TREE: usize = TREE_LOG;

/// EXPERIMENT (SHA3 line): the transposed map of the projection, for a
/// fold. `bits` gives a value to each bit of the opening grid. Return
/// the value of the word of each row, and the value of each leaf
/// `(g_j^(2^i) + 1) * e_(j,i)` at the index `j + i * 2^n`. The rows add
/// no constant.
pub(in crate::plonk::bitz::proof) fn forms(
    relation: &BinaryCircuit,
    start: usize,
    bits: &SplitEq,
) -> [Vec<Gf>; 2] {
    let exps = &relation.gf_exps;
    let log = arity(exps.rows.len());
    let mut words = vec![Gf::ZERO; 1 << log];
    let mut leaves = vec![Gf::ZERO; 1 << (log + TREE_LOG)];
    for (j, row) in exps.rows.iter().enumerate() {
        // Bit `k` of the word has the weight `X^k`.
        words[j] = bits.word(start + row.word as usize);
        let squares = &exps.squares[row.base as usize];
        for (i, (&slot, &square)) in exps.exponent(row).iter().zip(squares).enumerate() {
            leaves[j + (i << log)] = (square + Gf::ONE) * bits.at(start + slot as usize);
        }
    }
    [words, leaves]
}

/// The sum of `eq(point, j)` over `j < count`, with `count <= 2^len`.
/// It costs one product for each coordinate.
fn below(point: &[Gf], count: usize) -> Gf {
    if count >> point.len() != 0 {
        return Gf::ONE;
    }
    let mut sum = Gf::ZERO;
    let mut prefix = Gf::ONE;
    // The indices below `count` share its high bits up to a bit that is
    // one in `count` and zero in the index.
    for (k, &x) in point.iter().enumerate().rev() {
        if count >> k & 1 == 1 {
            sum += prefix * (Gf::ONE + x);
            prefix *= x;
        } else {
            prefix *= Gf::ONE + x;
        }
    }
    sum
}

impl GfExpProof {
    /// Prove all exponent rows. Add the linear claim on the bits to `claim`.
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        witness: &Packed,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Result<Self, GfExpError> {
        let exps = &relation.gf_exps;
        let count = exps.rows.len();
        let log = arity(count);
        transcript.absorb_slice(DOMAIN);
        let batch_nonce = grind(transcript);
        let tau: Vec<_> = (0..log).map(|_| Gf::challenge(transcript)).collect();

        // The forest, from the leaves up to the roots.
        let mut leaves = vec![Gf::ONE; 1 << (log + TREE_LOG)];
        for (j, row) in exps.rows.iter().enumerate() {
            let squares = &exps.squares[row.base as usize];
            for (i, (&slot, &square)) in exps.exponent(row).iter().zip(squares).enumerate() {
                if witness.bit(start + slot as usize) {
                    leaves[j + (i << log)] = square;
                }
            }
        }
        let mut forest = vec![leaves];
        for _ in 0..TREE_LOG {
            let children = forest.last().expect("the leaves");
            let (low, high) = children.split_at(children.len() / 2);
            forest.push(low.iter().zip(high).map(|(&a, &b)| a * b).collect());
        }
        let roots = forest.pop().expect("the roots");

        let mut root = ProductSum::default();
        let mut satisfied = true;
        for ((row, &weight), &power) in exps.rows.iter().zip(&eq_table(&tau)).zip(&roots) {
            let word = read_word(witness, start + row.word as usize);
            satisfied &= word == power;
            root.add(weight, word);
        }
        #[cfg(test)]
        let satisfied = satisfied || UNCHECKED_PROVER.get();
        if !satisfied {
            return Err(GfExpError::Unsatisfied);
        }
        let root = root.sum();
        absorb(transcript, root);

        let mut value = root + Gf::ONE + below(&tau, count);
        let mut point = tau.clone();
        let mut layers = Vec::with_capacity(TREE_LOG);
        while let Some(mut left) = forest.pop() {
            let right = left.split_off(left.len() / 2);
            layers.push(prove_layer(left, right, &mut point, &mut value, transcript));
        }
        let combine_nonce = grind(transcript);
        let eta = Gf::challenge(transcript);
        let exp = ExpPoint {
            tau,
            leaf: point,
            eta,
        };
        *claim.unit_columns().1 += target(root, value, eta);
        exp.project(relation, start, shape, claim)
            .ok_or(GfExpError::Shape)?;
        Ok(Self {
            batch_nonce,
            root,
            layers,
            combine_nonce,
        })
    }

    /// The round checks: the steps of the verifier without the projection.
    /// Return the challenges and the part of the rows in the target of the
    /// claim on the witness bits. The rows have no public constant.
    pub(in crate::plonk::bitz::proof) fn verify_core(
        &self,
        relation: &BinaryCircuit,
        transcript: &mut Blake3Transcript,
    ) -> Option<(ExpPoint, Gf)> {
        let count = relation.gf_exps.rows.len();
        let log = arity(count);
        if self.layers.len() != TREE_LOG {
            return None;
        }
        transcript.absorb_slice(DOMAIN);
        check_work(transcript, self.batch_nonce)?;
        let tau: Vec<_> = (0..log).map(|_| Gf::challenge(transcript)).collect();
        absorb(transcript, self.root);
        let mut value = self.root + Gf::ONE + below(&tau, count);
        let mut point = tau.clone();
        for layer in &self.layers {
            if layer.rounds.len() != point.len() {
                return None;
            }
            for (y, round) in point.iter_mut().zip(&layer.rounds) {
                round
                    .coefficients
                    .iter()
                    .for_each(|&c| absorb(transcript, c));
                check_work(transcript, round.nonce)?;
                let x = Gf::challenge(transcript);
                value = eval_round(value, round.coefficients, *y, x);
                *y = x;
            }
            let [left, right] = layer.values;
            if left * right != value {
                return None;
            }
            layer.values.iter().for_each(|&v| absorb(transcript, v));
            check_work(transcript, layer.nonce)?;
            let next = Gf::challenge(transcript);
            value = left + next * (left + right);
            point.push(next);
        }
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        let target = target(self.root, value, eta);
        Some((
            ExpPoint {
                tau,
                leaf: point,
                eta,
            },
            target,
        ))
    }

    /// Check the GKR. Add the linear claim on the bits to `claim`.
    /// The opening then checks the joined claim against the commitment.
    pub(super) fn verify(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
        transcript: &mut Blake3Transcript,
    ) -> Option<()> {
        let (point, target) = self.verify_core(relation, transcript)?;
        *claim.unit_columns().1 += target;
        point.project(relation, start, shape, claim)
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        bytes.extend_from_slice(&self.root.to_bytes());
        for layer in &self.layers {
            write_rounds(bytes, &layer.rounds);
            for value in layer.values {
                bytes.extend_from_slice(&value.to_bytes());
            }
            bytes.extend_from_slice(&layer.nonce.to_le_bytes());
        }
        bytes.extend_from_slice(&self.combine_nonce.to_le_bytes());
    }

    pub(super) fn read(bytes: &mut &[u8], relation: &BinaryCircuit) -> Option<Self> {
        let log = arity(relation.gf_exps.rows.len());
        let batch_nonce = u64::from_le_bytes(take(bytes)?);
        let root = Gf::from_bytes(take(bytes)?);
        let layers = (0..TREE_LOG)
            .map(|depth| {
                Some(Layer {
                    rounds: read_rounds(bytes, log + depth)?,
                    values: [Gf::from_bytes(take(bytes)?), Gf::from_bytes(take(bytes)?)],
                    nonce: u64::from_le_bytes(take(bytes)?),
                })
            })
            .collect::<Option<_>>()?;
        let combine_nonce = u64::from_le_bytes(take(bytes)?);
        Some(Self {
            batch_nonce,
            root,
            layers,
            combine_nonce,
        })
    }
}

/// The part of the two claims in the target: `eta * root + eta^2 * leaf`,
/// where the leaf claim without its constant one is `value + 1`.
fn target(root: Gf, value: Gf, eta: Gf) -> Gf {
    eta * (root + eta * (value + Gf::ONE))
}

/// One round in coefficient form. Write `q = q0 + q1 X + q2 X^2` for the
/// sum without the equality factor of this coordinate. The claim is
/// `(1 + y) q(0) + y q(1) = q0 + y (q1 + q2)`. The prover sends `q1` and
/// `q2`. The next claim is `q(x)`.
fn eval_round(claim: Gf, [linear, high]: [Gf; 2], y: Gf, x: Gf) -> Gf {
    claim + (x + y) * linear + (x * x + y) * high
}

/// The sumcheck of one layer: `sum_x eq(point, x) left(x) right(x) = value`.
/// Replace the point by the challenges and one new coordinate, and the
/// value by the claim on the layer below.
fn prove_layer(
    mut left: Vec<Gf>,
    mut right: Vec<Gf>,
    point: &mut Vec<Gf>,
    value: &mut Gf,
    transcript: &mut Blake3Transcript,
) -> Layer {
    let coordinates = point.len();
    // The equality weights of the coordinates after the current one.
    let mut weights = eq_table(&point[coordinates.min(1)..]);
    let mut rounds = Vec::with_capacity(coordinates);
    for i in 0..coordinates {
        let mut at_zero = ProductSum::default();
        let mut at_one = ProductSum::default();
        let mut high = ProductSum::default();
        for ((a, b), &weight) in left
            .chunks_exact(2)
            .zip(right.chunks_exact(2))
            .zip(&weights)
        {
            at_zero.add(weight, a[0] * b[0]);
            at_one.add(weight, a[1] * b[1]);
            high.add(weight, (a[0] + a[1]) * (b[0] + b[1]));
        }
        let high = high.sum();
        let linear = at_zero.sum() + at_one.sum() + high;
        let (round, x) = prove_round([linear, high], transcript);
        *value = eval_round(*value, [linear, high], point[i], x);
        point[i] = x;
        left = fold(left, x);
        right = fold(right, x);
        if i + 1 < coordinates {
            weights = weights.chunks_exact(2).map(|w| w[0] + w[1]).collect();
        }
        rounds.push(round);
    }
    let values = [left[0], right[0]];
    values.iter().for_each(|&v| absorb(transcript, v));
    let nonce = grind(transcript);
    let next = Gf::challenge(transcript);
    *value = values[0] + next * (values[0] + values[1]);
    point.push(next);
    Layer {
        rounds,
        values,
        nonce,
    }
}

impl ExpPoint {
    /// Add the weights of the two claims at this point to a claim on the
    /// witness bits. This is the public work that the core does not do.
    /// The word of row `j` has the weight `eta * eq(tau, j)`. Exponent bit
    /// `(j, i)` has the weight `eta^2 * eq(r, j) * eq(s, i) * (g_j^(2^i) + 1)`.
    pub(in crate::plonk::bitz::proof) fn project(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
    ) -> Option<()> {
        let (mut sums, _) = ColumnSums::new(claim, shape);
        self.project_into(relation, start, &mut sums)?;
        // EXPERIMENT (prover memory): a claim with lazy rows keeps the
        // second run of the projection.
        if let Some(lazy) = claim.lazy_rows() {
            let point = self.clone();
            lazy.record(Box::new(move |relation, start, low| {
                point.project_into(relation, start, low)
            }));
        }
        Some(())
    }

    /// EXPERIMENT (prover memory): `project` into any place for the
    /// weights of the bits. The exponent rows add no constant.
    pub(in crate::plonk::bitz::proof) fn project_into<S: BitSums + ?Sized>(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        sums: &mut S,
    ) -> Option<()> {
        let exps = &relation.gf_exps;
        let log = arity(exps.rows.len());
        if self.tau.len() != log || self.leaf.len() != log + TREE_LOG {
            return None;
        }
        let (row_point, bit_point) = self.leaf.split_at(log);
        let batch = eq_table(&self.tau);
        let rows = eq_table(row_point);
        let bits = eq_table(bit_point);
        let eta_squared = self.eta * self.eta;
        // For each base, the weight of each bit index without the row.
        let tables: Vec<Vec<Gf>> = exps
            .squares
            .iter()
            .map(|squares| {
                squares
                    .iter()
                    .zip(&bits)
                    .map(|(&square, &bit)| eta_squared * bit * (square + Gf::ONE))
                    .collect()
            })
            .collect();
        // EXPERIMENT (prover memory): a place with folded rows has one
        // more factor for each bit (`BitSums::low`). The weight of the row
        // takes this factor one time.
        let low = sums.low();
        for ((row, &batch), &at_row) in exps.rows.iter().zip(&batch).zip(&rows) {
            sums.add_word(start + row.word as usize, self.eta * batch)?;
            let table = &tables[row.base as usize];
            let slots = exps.exponent(row).iter().zip(table);
            match low.map(|low| low.map(|low| at_row * low)) {
                Some(with_low) => {
                    for (&slot, &weight) in slots {
                        let at = start + slot as usize;
                        sums.add_low(at, with_low[at % LAZY_SIZE] * weight)?;
                    }
                }
                None => {
                    for (&slot, &weight) in slots {
                        sums.add_bit(start + slot as usize, at_row * weight)?;
                    }
                }
            }
        }
        Some(())
    }
}

/// EXPERIMENT (masked last proof): the exponent rows of a masked profile.
pub(in crate::plonk::bitz) mod masked;

#[cfg(test)]
thread_local! {
    /// The next proofs of this thread do not check the exponent rows. A
    /// test uses it to make a proof for a wrong power. The verifier must
    /// reject this proof. The tests are in `gf_rows/tests/exp.rs`.
    pub(super) static UNCHECKED_PROVER: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}
