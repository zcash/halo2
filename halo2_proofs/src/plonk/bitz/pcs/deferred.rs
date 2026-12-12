//! EXPERIMENT (deferred claims): the opening verifier as a core and a
//! settle step.
//!
//! The core does each check of `Opening::verify` for the clear profile,
//! with two differences:
//!
//! - It does not build the weight vector of the binary gates. The proof
//!   holds the value of all weights at the point of the bit sumcheck. The
//!   core subtracts the part of the lift, which it computes itself. The
//!   rest is a claim on the gate matrix of the circuit. `settle` checks it.
//! - It computes each structured weight from its closed form: the lift
//!   term on the opening grid, and the BEEP weight vector (`beep/closed.rs`).
//!
//! Until `settle` accepts the claim, the core proves nothing.

use super::{
    beep::closed::{self, ClosedClaim},
    dot, equality_table, gkr,
    integer_folds::{row_images, Powers},
    ArithmeticClaim, BitLinearMap, Exchange, Opening, PairedProof, RowExponents, Shape, SparseLift,
    SumClaimGf, Wire, ARITHMETIC_FOLDS, F, FOLD_LANES, FOLD_LOG, PACKING_LOG,
};
use crate::plonk::bitz::counters::{self, Phase};
use ff::PrimeField;

/// The claim that the core leaves open.
pub(in crate::plonk::bitz) struct OpeningClaim {
    /// The point of the bit sumcheck on the opening grid.
    pub(in crate::plonk::bitz) point: Vec<F>,
    /// The batch challenge of the binary claim.
    pub(in crate::plonk::bitz) scale: F,
    /// The claimed value of `scale` times the binary weights at `point`.
    pub(in crate::plonk::bitz) value: F,
}

/// The result of the core of an opening.
pub(in crate::plonk::bitz) struct CoreOutput {
    /// The open claim. It is `None` when the opening has no binary claim.
    pub(in crate::plonk::bitz) claim: Option<OpeningClaim>,
}

/// The verifier side of the integer folds, before the claim on the rows.
struct Lift {
    shape: Shape,
    images: [Vec<F>; ARITHMETIC_FOLDS],
    point: Vec<F>,
    target: F,
}

impl Lift {
    /// The steps of `integer_reduction` for the verifier.
    fn verify(
        exchange: &mut Exchange<'_>,
        shape: Shape,
        weights: &RowExponents,
        columns: &[pasta_curves::pallas::Base],
        value: pasta_curves::pallas::Base,
    ) -> Option<Self> {
        let exp = Powers::new();
        let folds: [Vec<u128>; ARITHMETIC_FOLDS] = weights
            .iter()
            .map(|rows| {
                let bound = rows.iter().sum::<u128>();
                (0..shape.columns())
                    .map(|_| {
                        let value = u128::from_le_bytes(exchange.message(|| unreachable!())?);
                        (value <= bound).then_some(value)
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
        let mut roots: Vec<_> = folds.iter().flatten().map(|&value| exp.at(value)).collect();
        roots.resize(FOLD_LANES * shape.columns(), F::ONE);
        let target = dot(&roots, &equality_table(&point));
        let images = row_images(&exp, weights);
        let (point, target, _) = gkr::reduce(exchange, shape, &images, None, point, target, None)?;
        // The value of `recompose`, with one sum for each digit. This
        // costs three products for each column and not four.
        type Fp = pasta_curves::pallas::Base;
        let radix = Fp::from_u128(super::OPENING_RADIX);
        let recomposed = folds
            .iter()
            .rev()
            .fold(<Fp as ff::Field>::ZERO, |sum: Fp, digits| {
                columns
                    .iter()
                    .zip(digits)
                    .fold(sum * radix, |sum: Fp, (&weight, &digit)| {
                        sum + weight * Fp::from_u128(digit)
                    })
            });
        if recomposed != value {
            return None;
        }
        Some(Self {
            shape,
            images,
            point,
            // The terminal leaf is 1 + (g^u - 1) b. See `row_claim`.
            target: target + F::ONE,
        })
    }

    /// The value at `point` of the weights of `row_claim` on the opening
    /// grid `opening`. With a sparse lift, the weights are the weights
    /// that `SparseLift::embed` writes.
    ///
    /// Bit `row` of column `j` of the lift grid has the weight
    /// `eq(rows, row) * coefficient(row) * eq(columns, j)`. The value is
    /// the product of a sum over the rows and a sum over the columns.
    fn weight(&self, sparse: Option<&SparseLift>, opening: Shape, point: &[F]) -> Option<F> {
        let (column_point, rest) = self.point.split_at(self.shape.columns_log);
        let (fold_point, row_point) = rest.split_at(FOLD_LOG);
        let (low, high) = point.split_at_checked(self.shape.rows_log)?;
        // Entry `row` is eq(row_point, row) * eq(low, row).
        let mut pairs = vec![F::ONE];
        for (&a, &b) in row_point.iter().zip(low) {
            let one = a * b;
            let zero = one + a + b + F::ONE;
            for i in 0..pairs.len() {
                pairs.push(pairs[i] * one);
                pairs[i] *= zero;
            }
        }
        let rows = self.images.iter().zip(equality_table(fold_point)).fold(
            F::ZERO,
            |sum, (values, alpha)| {
                let all = pairs
                    .iter()
                    .zip(values)
                    .fold(F::ZERO, |sum, (&pair, &value)| {
                        sum + pair * (value + F::ONE)
                    });
                sum + alpha * all
            },
        );
        let columns = match sparse {
            Some(lift) => {
                if high.len() != opening.log_bits() - self.shape.rows_log {
                    return None;
                }
                lift.blocks.iter().zip(equality_table(column_point)).fold(
                    F::ZERO,
                    |sum, (&block, weight)| {
                        // eq(high, block) for the bits of the block number.
                        let at = high.iter().enumerate().fold(weight, |all, (i, &x)| {
                            all * if block >> i & 1 == 1 { x } else { x + F::ONE }
                        });
                        sum + at
                    },
                )
            }
            None => {
                if high.len() != column_point.len() {
                    return None;
                }
                // The multilinear extension of eq(column_point, .) at `high`.
                column_point
                    .iter()
                    .zip(high)
                    .fold(F::ONE, |all, (&a, &b)| all * (a + b + F::ONE))
            }
        };
        Some(rows * columns)
    }
}

impl SumClaimGf {
    pub(in crate::plonk::bitz) fn target(&self) -> F {
        self.target
    }

    /// The value of the weights at a point of the grid `shape`.
    pub(in crate::plonk::bitz) fn evaluate(&self, shape: Shape, point: &[F]) -> Option<F> {
        let (rows, columns) = point.split_at_checked(shape.rows_log)?;
        if columns.len() != shape.columns_log {
            return None;
        }
        let rows = equality_table(rows);
        let columns = equality_table(columns);
        Some(self.terms.iter().fold(F::ZERO, |sum, (row, column)| {
            // A term of the gate projection has one column.
            let mut nonzero = column.iter().zip(&columns).filter(|(w, _)| **w != F::ZERO);
            let column = match (nonzero.next(), nonzero.next()) {
                (Some((&weight, &at)), None) if weight == F::ONE => at,
                _ => dot(column, &columns),
            };
            sum + column * dot(row, &rows)
        }))
    }

    /// The weights as one vector that starts at a bit index. The vector
    /// has the columns from the first one with a weight to the last one.
    pub(in crate::plonk::bitz) fn range(&self, shape: Shape) -> (usize, Vec<F>) {
        // A term of the gate projection has one column with the weight one.
        let columns: Option<Vec<_>> = self
            .terms
            .iter()
            .map(|(_, column)| {
                let mut nonzero = column.iter().enumerate().filter(|(_, w)| **w != F::ZERO);
                match (nonzero.next(), nonzero.next()) {
                    (Some((index, &weight)), None) if weight == F::ONE => Some(index),
                    _ => None,
                }
            })
            .collect();
        let Some(columns) = columns.filter(|columns| !columns.is_empty()) else {
            return (0, self.dense(shape));
        };
        let first = columns.iter().copied().min().unwrap_or(0);
        let last = columns.iter().copied().max().unwrap_or(0);
        let mut weights = vec![F::ZERO; (last - first + 1) * shape.rows()];
        for ((rows, _), &column) in self.terms.iter().zip(&columns) {
            let target = &mut weights[(column - first) * shape.rows()..];
            for (weight, &row) in target.iter_mut().zip(rows) {
                *weight += row;
            }
        }
        (first * shape.rows(), weights)
    }

    /// The weights as one vector on the grid `shape`.
    pub(in crate::plonk::bitz) fn dense(&self, shape: Shape) -> Vec<F> {
        let mut weights = vec![F::ZERO; 1 << shape.log_bits()];
        for (rows, columns) in &self.terms {
            for (target, &column) in weights.chunks_exact_mut(shape.rows()).zip(columns) {
                if column == F::ONE {
                    for (weight, &row) in target.iter_mut().zip(rows) {
                        *weight += row;
                    }
                } else if column != F::ZERO {
                    for (weight, &row) in target.iter_mut().zip(rows) {
                        *weight += column * row;
                    }
                }
            }
        }
        weights
    }
}

impl Opening<'_> {
    /// The verifier has a core and a settle step.
    pub(super) fn defers(&self) -> bool {
        self.policy.defers() && self.binary_masks.is_none() && self.binary_circuit.is_none()
    }

    /// `Opening::verify` with the split: the core, then the claim on the
    /// given binary weights.
    pub(super) fn verify_split(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<SumClaimGf>,
        proof: &PairedProof,
    ) -> Option<()> {
        let target = binary.as_ref().map(SumClaimGf::target);
        let core = self.verify_core(arithmetic, target, proof)?;
        match (core.claim, binary) {
            (None, None) => Some(()),
            (Some(claim), Some(binary)) => {
                let weight = binary.evaluate(self.shape, &claim.point)?;
                (claim.value == claim.scale * weight).then_some(())
            }
            _ => None,
        }
    }

    /// Each check of `Opening::verify` but the value of the binary weights
    /// at the point of the bit sumcheck. `binary` is the target of the
    /// binary claim.
    pub(in crate::plonk::bitz) fn verify_core(
        &self,
        arithmetic: &ArithmeticClaim<'_>,
        binary: Option<F>,
        proof: &PairedProof,
    ) -> Option<CoreOutput> {
        if !self.defers() {
            return None;
        }
        let mut reduction = self.exchange(
            "Halo2 BitZ product reduction v2",
            Wire::Verify(&proof.reduction),
        );
        let lift = Lift::verify(
            &mut reduction,
            self.lift_shape(),
            arithmetic.rows,
            arithmetic.columns,
            arithmetic.value,
        )?;
        if !reduction.remaining().is_empty() {
            return None;
        }
        let link = reduction.link();
        counters::phase(Phase::RingSwitch);
        let mut opening = self.exchange("Halo2 BitZ ring switch v1", Wire::Verify(&proof.opening));
        opening.absorb_reduction(&proof.reduction, link);
        // The steps of `batch`.
        let mut target = lift.target;
        let scale = binary.map(|binary| {
            opening.transcript.absorb_slice(&target.to_bytes());
            opening.transcript.absorb_slice(&binary.to_bytes());
            let beta = opening.transcript.field();
            target += beta * binary;
            beta
        });
        // The rounds of `ring_switch::bit_sumcheck`, without the weights.
        let sent = || -> F { unreachable!("the verifier reads each message") };
        let mut point = Vec::with_capacity(self.shape.log_bits());
        for _ in 0..self.shape.log_bits() {
            let c0 = opening.field(sent)?;
            let c2 = opening.field(sent)?;
            let x = opening.scalar()?;
            target = c0 + x * (target + (x + F::ONE) * c2);
            point.push(x);
        }
        // The steps of `ring_switch::reduce_with`.
        let weight = opening.field(sent)?;
        let evaluation = opening.field(sent)?;
        if target != evaluation * weight {
            return None;
        }
        let (lane_point, packed_point) = point.split_at(PACKING_LOG);
        let slices: Vec<_> = (0..1 << PACKING_LOG)
            .map(|_| opening.field(sent))
            .collect::<Option<_>>()?;
        let evaluate_lane = BitLinearMap::new(&equality_table(lane_point));
        let reconstructed = slices
            .iter()
            .enumerate()
            .fold(F::ZERO, |value, (k, slice)| {
                value + F::from_bits(1 << k) * evaluate_lane.at(0, &slice.to_bytes())
            });
        if evaluation != reconstructed {
            return None;
        }
        let batch = equality_table(&opening.challenge(PACKING_LOG)?);
        let packed_target = dot(&slices, &batch);
        // The weight of the lift at the point. The rest is the open claim.
        let lift_weight =
            counters::scope(Phase::Lift, || lift.weight(self.sparse, self.shape, &point))?;
        let claim = match scale {
            Some(scale) => Some(OpeningClaim {
                point: point.clone(),
                scale,
                value: weight + lift_weight,
            }),
            None if weight == lift_weight => None,
            None => return None,
        };
        let context = opening.context();
        let packed = ClosedClaim {
            root: self.root.0,
            binding: self.binding,
            context,
            point: packed_point,
            batch: &batch,
            target: packed_target,
        };
        closed::verify(self.policy, packed, opening.remaining()).then_some(CoreOutput { claim })
    }
}
