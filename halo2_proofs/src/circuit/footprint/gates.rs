//! Cell reads of gate polynomials before selector compression.

use std::collections::{BTreeMap, BTreeSet};

use ff::Field;

use crate::plonk::{Any, Column, ConstraintSystem, Expression};

/// A surviving read and whether its term is suppressed with all selectors disabled.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    column: Column<Any>,
    rotation: i64,
    selector_dependent: bool,
}

/// Returns the region-local cells read by gates over the region's forward extent.
///
/// Start with `0..height`, then extend through the furthest surviving read of a term
/// that requires an enabled selector. Evaluate every gate over that fixed extent,
/// including unconditional terms and negated selectors. Those subsequent reads do
/// not recursively extend it. An unconditional term cannot extend the extent merely
/// because another term or gate uses a selector enabled on the same row.
///
/// Selectors are `(selector index, local row)` pairs from the uncompressed constraint
/// system. Constants and selectors are evaluated exactly, allowing zero products to
/// suppress reads. All cell queries remain unknown, even fixed and instance queries:
/// their values must not be used to suppress other reads. Instance cells themselves
/// are external to the region and are omitted from the result and the extent.
///
/// Rotations are applied without wrapping or clipping to the region, so the result
/// can contain negative rows and rows beyond the extent used to evaluate gates.
pub(super) fn required_cells<F: Field>(
    cs: &ConstraintSystem<F>,
    selectors: &BTreeSet<(usize, usize)>,
    height: usize,
) -> BTreeSet<(Column<Any>, i64)> {
    if height == 0 || cs.gates.is_empty() {
        return BTreeSet::new();
    }

    // The input is ordered by selector index, so each row's selector list is sorted.
    let mut selectors_by_row = BTreeMap::<usize, Vec<usize>>::new();
    for &(selector, row) in selectors {
        if row < height {
            selectors_by_row.entry(row).or_default().push(selector);
        }
    }

    // Walk each selector pattern only once, without expanding products into
    // monomials. Only enabled rows can anchor an extension of the initial extent.
    let mut reads_by_pattern = BTreeMap::<Vec<usize>, Vec<Read>>::new();
    let mut last_row = i64::try_from(height - 1).expect("region row does not fit in i64");
    for (&row, enabled) in &selectors_by_row {
        let reads = reads_by_pattern
            .entry(enabled.clone())
            .or_insert_with(|| pattern_reads(cs, enabled));
        let row = i64::try_from(row).expect("region row does not fit in i64");
        for read in reads.iter().filter(|read| read.selector_dependent) {
            last_row = last_row.max(rotated_row(row, read.rotation));
        }
    }

    let empty_reads = pattern_reads(cs, &[]);
    let mut required = BTreeSet::new();
    let mut next_row = Some(0);
    for (&row, enabled) in &selectors_by_row {
        let row = i64::try_from(row).expect("region row does not fit in i64");
        if let Some(start) = next_row.filter(|&start| start < row) {
            append_rows(&mut required, &empty_reads, start, row - 1);
        }
        append_rows(&mut required, &reads_by_pattern[enabled], row, row);
        next_row = row.checked_add(1);
    }
    if let Some(start) = next_row.filter(|&start| start <= last_row) {
        append_rows(&mut required, &empty_reads, start, last_row);
    }
    required
}

fn pattern_reads<F: Field>(cs: &ConstraintSystem<F>, enabled: &[usize]) -> Vec<Read> {
    let mut reads = Vec::new();
    for gate in &cs.gates {
        for polynomial in gate.polynomials() {
            let _ = evaluate(polynomial, cs, enabled, &mut reads);
        }
    }
    reads.sort_unstable();
    reads.dedup();
    reads
}

fn rotated_row(row: i64, rotation: i64) -> i64 {
    row.checked_add(rotation)
        .expect("rotated region row does not fit in i64")
}

fn append_rows(required: &mut BTreeSet<(Column<Any>, i64)>, reads: &[Read], start: i64, end: i64) {
    // A sparse selector-only gate with a huge rotation must not scan billions of
    // empty rows. If there are reads, work and storage scale with the output cells.
    if reads.is_empty() {
        return;
    }
    for row in start..=end {
        for read in reads {
            required.insert((read.column, rotated_row(row, read.rotation)));
        }
    }
}

/// Scalars determined by constants/selectors under the actual pattern and with
/// all selectors disabled. Cell queries remain unknown in both evaluations.
struct Scalars<F> {
    enabled: Option<F>,
    disabled: Option<F>,
}

impl<F: Field> Scalars<F> {
    fn constant(value: F) -> Self {
        Self {
            enabled: Some(value),
            disabled: Some(value),
        }
    }

    fn unknown() -> Self {
        Self {
            enabled: None,
            disabled: None,
        }
    }
}

/// Appends surviving reads, tracking selector dependence separately for each term.
/// In a product, a factor known to vanish with all selectors disabled makes the
/// other factor's reads selector-dependent. A sum does not transfer that property
/// between terms. This also handles `(q * a + r * b) * c` without distributing it.
fn evaluate<F: Field>(
    expression: &Expression<F>,
    cs: &ConstraintSystem<F>,
    enabled: &[usize],
    reads: &mut Vec<Read>,
) -> Scalars<F> {
    match expression {
        Expression::Constant(value) => Scalars::constant(*value),
        Expression::Selector(selector) => Scalars {
            enabled: Some(if enabled.binary_search(&selector.0).is_ok() {
                F::ONE
            } else {
                F::ZERO
            }),
            disabled: Some(F::ZERO),
        },
        Expression::Fixed(query) => {
            reads.push(Read {
                column: cs.fixed_queries[query.index].0.into(),
                rotation: i64::from(query.rotation.0),
                selector_dependent: false,
            });
            Scalars::unknown()
        }
        Expression::Advice(query) => {
            reads.push(Read {
                column: cs.advice_queries[query.index].0.into(),
                rotation: i64::from(query.rotation.0),
                selector_dependent: false,
            });
            Scalars::unknown()
        }
        Expression::Instance(_) => Scalars::unknown(),
        Expression::Negated(inner) => {
            let inner = evaluate(inner, cs, enabled, reads);
            Scalars {
                enabled: inner.enabled.map(|value| -value),
                disabled: inner.disabled.map(|value| -value),
            }
        }
        Expression::Sum(left, right) => {
            let left = evaluate(left, cs, enabled, reads);
            let right = evaluate(right, cs, enabled, reads);
            Scalars {
                enabled: left
                    .enabled
                    .zip(right.enabled)
                    .map(|(left, right)| left + right),
                disabled: left
                    .disabled
                    .zip(right.disabled)
                    .map(|(left, right)| left + right),
            }
        }
        Expression::Product(left, right) => {
            let start = reads.len();
            let left = evaluate(left, cs, enabled, reads);
            let middle = reads.len();
            let right = evaluate(right, cs, enabled, reads);
            if left.enabled == Some(F::ZERO) || right.enabled == Some(F::ZERO) {
                // Preserve reads already collected from other terms or polynomials.
                reads.truncate(start);
            } else {
                if right.disabled == Some(F::ZERO) {
                    for read in &mut reads[start..middle] {
                        read.selector_dependent = true;
                    }
                }
                if left.disabled == Some(F::ZERO) {
                    for read in &mut reads[middle..] {
                        read.selector_dependent = true;
                    }
                }
            }
            let product = |left: Option<F>, right: Option<F>| {
                if left == Some(F::ZERO) || right == Some(F::ZERO) {
                    Some(F::ZERO)
                } else {
                    left.zip(right).map(|(left, right)| left * right)
                }
            };
            Scalars {
                enabled: product(left.enabled, right.enabled),
                disabled: product(left.disabled, right.disabled),
            }
        }
        Expression::Scaled(inner, scalar) => {
            if *scalar == F::ZERO {
                Scalars::constant(F::ZERO)
            } else {
                let inner = evaluate(inner, cs, enabled, reads);
                Scalars {
                    enabled: inner.enabled.map(|value| value * scalar),
                    disabled: inner.disabled.map(|value| value * scalar),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::required_cells;
    use crate::{
        pasta::Fp,
        plonk::{ConstraintSystem, Expression},
        poly::Rotation,
    };
    use ff::Field;
    use std::collections::BTreeSet;

    #[test]
    fn sparse_selectors_preserve_signed_rotations() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        cs.create_gate("rotated reads", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation(-3));
            let b = meta.query_advice(b, Rotation(2));
            vec![q * (a + b)]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0), (q.0, 4)]), 5),
            BTreeSet::from([(a.into(), -3), (a.into(), 1), (b.into(), 2), (b.into(), 6)])
        );
    }

    #[test]
    fn negated_selector_reads_interior_gaps() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let a = cs.advice_column();
        cs.create_gate("negated selector", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation(-2));
            vec![(Expression::Constant(Fp::ONE) - q) * a]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0), (q.0, 3)]), 4),
            BTreeSet::from([(a.into(), -1), (a.into(), 0)])
        );
    }

    #[test]
    fn composite_selectors_use_field_arithmetic() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let r = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        cs.create_gate("composite selectors", |meta| {
            let q = meta.query_selector(q);
            let r = meta.query_selector(r);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            let one = Expression::Constant(Fp::ONE);
            vec![
                q.clone() * (one - r.clone()) * a,
                (q + r - Expression::Constant(Fp::from(2))) * b,
            ]
        });

        // Neither, q only, r only, then both. The second coefficient is -2, -1,
        // -1, 0 respectively, rather than the result of Boolean OR/negation.
        let selectors = BTreeSet::from([(q.0, 1), (q.0, 3), (r.0, 2), (r.0, 3)]);
        assert_eq!(
            required_cells(&cs, &selectors, 4),
            BTreeSet::from([(a.into(), 1), (b.into(), 0), (b.into(), 1), (b.into(), 2)])
        );
    }

    #[test]
    fn selector_sum_can_cancel_when_enabled() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let a = cs.advice_column();
        cs.create_gate("selector scalar cancellation", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::cur());
            vec![(q.clone() + q - Expression::Constant(Fp::from(2))) * a]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 2),
            BTreeSet::from([(a.into(), 1)])
        );
    }

    #[test]
    fn independently_gated_terms_keep_only_their_own_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let r = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        cs.create_gate("independent terms", |meta| {
            let q = meta.query_selector(q);
            let r = meta.query_selector(r);
            let a = meta.query_advice(a, Rotation::prev());
            let b = meta.query_advice(b, Rotation::next());
            let c = meta.query_advice(c, Rotation::cur());
            vec![q * a + b * r + c]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0), (r.0, 2)]), 3),
            BTreeSet::from([
                (a.into(), -1),
                (b.into(), 3),
                (c.into(), 0),
                (c.into(), 1),
                (c.into(), 2),
                (c.into(), 3),
            ])
        );
    }

    #[test]
    fn forward_reads_extend_all_gate_patterns_without_recursive_growth() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        cs.create_gate("forward extent", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation(3));
            let b = meta.query_advice(b, Rotation::cur());
            let c = meta.query_advice(c, Rotation(2));
            vec![q.clone() * a, (Expression::Constant(Fp::ONE) - q) * b, c]
        });

        // The last event is at row 2, but q's read anchors an extent through row 5.
        // The ungated read reaches row 7 without extending the evaluation again.
        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 2)]), 3),
            [(a.into(), 5)]
                .into_iter()
                .chain([0, 1, 3, 4, 5].map(|row| (b.into(), row)))
                .chain((2..=7).map(|row| (c.into(), row)))
                .collect()
        );
    }

    #[test]
    fn composite_masks_extend_only_for_surviving_selector_dependent_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let r = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("composite extent", |meta| {
            let q = meta.query_selector(q);
            let r = meta.query_selector(r);
            let a = meta.query_advice(a, Rotation(2));
            let b = meta.query_advice(b, Rotation(100));
            let one = Expression::Constant(Fp::ONE);
            vec![
                q.clone() * (one - r.clone()) * a,
                (q - r) * b,
                meta.query_advice(observed, Rotation::cur()),
            ]
        });

        // q * (1-r) and q-r survive with q only, but both vanish with q and r.
        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 1)]), 2),
            [(a.into(), 3), (b.into(), 101)]
                .into_iter()
                .chain((0..=101).map(|row| (observed.into(), row)))
                .collect()
        );
        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 1), (r.0, 1)]), 2),
            (0..2).map(|row| (observed.into(), row)).collect()
        );
        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 2),
            (0..2).map(|row| (observed.into(), row)).collect()
        );
    }

    #[test]
    fn unconditional_terms_do_not_borrow_an_incidental_selector_anchor() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("mixed terms", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation(2));
            let b = meta.query_advice(b, Rotation(20));
            let c = meta.query_advice(c, Rotation(30));
            vec![
                q.clone() * a + b,
                (Expression::Constant(Fp::ONE) + q) * c,
                meta.query_advice(observed, Rotation::cur()),
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 1),
            [(a.into(), 2)]
                .into_iter()
                .chain((20..=22).map(|row| (b.into(), row)))
                .chain((30..=32).map(|row| (c.into(), row)))
                .chain((0..=2).map(|row| (observed.into(), row)))
                .collect()
        );
    }

    #[test]
    fn products_of_gated_sums_extend_reads_on_either_side() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let r = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("nested gated sums", |meta| {
            let q = meta.query_selector(q);
            let r = meta.query_selector(r);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation(100));
            let c = meta.query_advice(c, Rotation(4));
            let sum = q * a + r * b;
            vec![
                sum.clone() * c.clone(),
                c * sum,
                meta.query_advice(observed, Rotation::cur()),
            ]
        });

        // c is selector-dependent through the whole sum; inactive r*b must not
        // contribute b's much larger rotation to the extent.
        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 1),
            [(a.into(), 0), (c.into(), 4)]
                .into_iter()
                .chain((0..=4).map(|row| (observed.into(), row)))
                .collect()
        );
    }

    #[test]
    fn instance_reads_do_not_extend_local_extent() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let i = cs.instance_column();
        let a = cs.advice_column();
        cs.create_gate("external forward read", |meta| {
            vec![
                meta.query_selector(q) * meta.query_instance(i, Rotation(i32::MAX)),
                meta.query_advice(a, Rotation::cur()),
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 1),
            BTreeSet::from([(a.into(), 0)])
        );
    }

    #[test]
    fn large_gated_rotation_skips_empty_spans() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.selector();
        let a = cs.advice_column();
        cs.create_gate("large forward read", |meta| {
            vec![meta.query_selector(q) * meta.query_advice(a, Rotation(i32::MAX))]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 1),
            BTreeSet::from([(a.into(), i64::from(i32::MAX))])
        );
        #[cfg(target_pointer_width = "64")]
        {
            // Inclusive bounds must also support the largest representable row,
            // without needing to represent its exclusive upper endpoint.
            let row = (i64::MAX - i64::from(i32::MAX)) as usize;
            assert_eq!(
                required_cells(&cs, &BTreeSet::from([(q.0, row)]), row + 1),
                BTreeSet::from([(a.into(), i64::MAX)])
            );
        }
    }

    #[test]
    fn cancelled_large_rotation_does_not_extend_other_gate_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let r = cs.complex_selector();
        let a = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("cancelled large forward read", |meta| {
            let q = meta.query_selector(q);
            let r = meta.query_selector(r);
            vec![
                (q - r) * meta.query_advice(a, Rotation(i32::MAX)),
                meta.query_advice(observed, Rotation::cur()),
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::from([(q.0, 0), (r.0, 0)]), 1),
            BTreeSet::from([(observed.into(), 0)])
        );
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    #[should_panic(expected = "rotated region row does not fit in i64")]
    fn overflowing_forward_extent_is_checked_before_scanning_rows() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.selector();
        let a = cs.advice_column();
        cs.create_gate("overflowing read", |meta| {
            vec![meta.query_selector(q) * meta.query_advice(a, Rotation(2))]
        });
        let height = i64::MAX as usize;
        let _ = required_cells(&cs, &BTreeSet::from([(q.0, height - 1)]), height);
    }

    #[test]
    fn unconditional_reads_include_fixed_but_not_instance_cells() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let f = cs.fixed_column();
        let i = cs.instance_column();
        cs.create_gate("unconditional reads", |meta| {
            let a = meta.query_advice(a, Rotation::prev());
            let f = meta.query_fixed(f);
            let i = meta.query_instance(i, Rotation::next());
            vec![f * a.clone(), i * a]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 2),
            BTreeSet::from([(a.into(), -1), (a.into(), 0), (f.into(), 0), (f.into(), 1)])
        );
    }

    #[test]
    fn zero_products_and_scalings_do_not_read_cells() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let b = cs.advice_column();
        cs.create_gate("constant zeros", |meta| {
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            let zero = Expression::Constant(Fp::ZERO);
            let one = Expression::Constant(Fp::ONE);
            vec![
                b.clone(),
                zero.clone() * a.clone(),
                a.clone() * zero,
                a.clone() * Fp::ZERO,
                (one.clone() + -one) * a.clone(),
                b + a * Expression::Constant(Fp::ZERO),
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 1),
            BTreeSet::from([(b.into(), 0)])
        );
    }

    #[test]
    fn nested_zero_products_erase_only_their_own_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        cs.create_gate("nested products", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            let c = meta.query_advice(c, Rotation::cur());
            vec![
                c.clone() + (a.clone() * q.clone()) * b.clone(),
                (q.clone() * a + q * b) * c,
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 1),
            BTreeSet::from([(c.into(), 0)])
        );
    }

    #[test]
    fn query_cancellation_never_suppresses_other_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let f = cs.fixed_column();
        let i = cs.instance_column();
        cs.create_gate("queries stay unknown", |meta| {
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            let f = meta.query_fixed(f);
            let i = meta.query_instance(i, Rotation::cur());
            vec![
                (a.clone() - a) * b.clone(),
                (f.clone() - f) * b.clone(),
                (i.clone() - i) * b,
            ]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 1),
            BTreeSet::from([(a.into(), 0), (b.into(), 0), (f.into(), 0)])
        );
    }

    #[test]
    fn instance_only_coefficient_is_unknown_not_zero() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let i = cs.instance_column();
        cs.create_gate("external coefficient", |meta| {
            let a = meta.query_advice(a, Rotation::cur());
            let i = meta.query_instance(i, Rotation::cur());
            vec![i * a]
        });

        assert_eq!(
            required_cells(&cs, &BTreeSet::new(), 1),
            BTreeSet::from([(a.into(), 0)])
        );
    }

    #[test]
    fn empty_regions_and_disabled_gates_have_no_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        assert!(required_cells(&cs, &BTreeSet::new(), 3).is_empty());

        let q = cs.selector();
        let a = cs.advice_column();
        cs.create_gate("disabled gate", |meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::cur());
            vec![q * a]
        });

        assert!(required_cells(&cs, &BTreeSet::from([(q.0, 0)]), 0).is_empty());
        assert!(required_cells(&cs, &BTreeSet::new(), 3).is_empty());
        assert!(required_cells(&cs, &BTreeSet::from([(q.0, 3)]), 3).is_empty());
    }
}
