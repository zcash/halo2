//! Cell reads of gate polynomials and lookup input expressions before selector
//! compression.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::iter;

use ff::Field;

use crate::plonk::{Any, Column, ConstraintSystem, Expression, Fixed};

/// A constraint whose expressions read cells: a gate, or the input expressions of a
/// lookup. A lookup's table expressions are fixed table columns, not region cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Constraint {
    /// The gate at this index of `ConstraintSystem::gates`.
    Gate(usize),
    /// The lookup at this index of `ConstraintSystem::lookups`.
    Lookup(usize),
}

/// A surviving read and whether its term requires an active selector/fixed guard.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    constraint: Constraint,
    column: Column<Any>,
    rotation: i64,
    guarded: bool,
    owned: bool,
}

/// A surviving advice read in a gate polynomial or a lookup's input expressions,
/// attributed to this region at this row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ConstraintRead {
    pub(crate) constraint: Constraint,
    /// The region-local row at which the constraint is applied.
    pub(crate) constraint_offset: usize,
    pub(crate) column: Column<Any>,
    pub(crate) cell_offset: i64,
}

/// Returns the region-local cells read by gates and lookup inputs over the region's
/// forward extent. A lookup's input expressions are evaluated as the polynomials of
/// a gate are, since the lookup argument applies them at every row as a gate does.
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
#[cfg(test)]
pub(super) fn required_cells<F: Field>(
    cs: &ConstraintSystem<F>,
    selectors: &BTreeSet<(usize, usize)>,
    height: usize,
) -> BTreeSet<(Column<Any>, i64)> {
    required_cells_with_fixed(cs, selectors, height, |_, _| None)
}

/// Like [`required_cells`], but evaluates fixed queries using their final values.
///
/// `fixed` receives the column and signed region-local row *after* rotation, even
/// for queries before row zero or beyond the region. `None` keeps a query unknown;
/// advice and instance queries are always unknown. Values must be stable during
/// this call. Fixed reads that establish a zero coefficient remain required, but
/// reads of the factor they suppress do not.
///
/// Known nonzero fixed coefficients can guard forward reads, just like enabled
/// selectors. Only reads belonging to guarded terms on `0..height` extend the
/// evaluation extent; independent terms and reads on the extension cannot do so.
/// Coefficients are evaluated separately at each row, not cached by selector pattern.
#[cfg(test)]
pub(super) fn required_cells_with_fixed<F: Field>(
    cs: &ConstraintSystem<F>,
    selectors: &BTreeSet<(usize, usize)>,
    height: usize,
    fixed: impl FnMut(Column<Fixed>, i64) -> Option<F>,
) -> BTreeSet<(Column<Any>, i64)> {
    required_cells_with_provenance(cs, selectors, height, fixed, &BTreeSet::new()).0
}

/// Retain provenance only for advice reads anchored by this region's selectors or by
/// its fixed cells in `local_cells`. The value of any other fixed cell can suppress
/// reads, but cannot make a domain-wide gate or lookup belong to this region.
pub(super) fn required_cells_with_provenance<F: Field>(
    cs: &ConstraintSystem<F>,
    selectors: &BTreeSet<(usize, usize)>,
    height: usize,
    mut fixed: impl FnMut(Column<Fixed>, i64) -> Option<F>,
    local_cells: &BTreeSet<(Column<Any>, usize)>,
) -> (BTreeSet<(Column<Any>, i64)>, BTreeSet<ConstraintRead>) {
    if height == 0 || (cs.gates.is_empty() && cs.lookups.is_empty()) {
        return (BTreeSet::new(), BTreeSet::new());
    }

    // The input is ordered by selector index, so each row's selector list is sorted.
    let mut selectors_by_row = BTreeMap::<usize, Vec<usize>>::new();
    for &(selector, row) in selectors {
        if row < height {
            selectors_by_row.entry(row).or_default().push(selector);
        }
    }

    // Cache only conservative templates, with fixed values unknown. A template
    // without fixed reads is valid at every row of its selector pattern, and an
    // empty template lets us skip arbitrarily large spans without querying fixed.
    let mut reads_by_pattern = BTreeMap::<Vec<usize>, Vec<Read>>::new();
    let mut last_row = i64::try_from(height - 1).expect("region row does not fit in i64");
    let mut required = BTreeSet::new();
    let mut owned = BTreeSet::new();
    for (&row, enabled) in &selectors_by_row {
        let template = reads_by_pattern
            .entry(enabled.clone())
            .or_insert_with(|| row_reads(cs, enabled, 0, &mut |_, _| None, local_cells));
        let row = i64::try_from(row).expect("region row does not fit in i64");
        append_span(
            cs,
            enabled,
            template,
            &mut fixed,
            &mut required,
            &mut owned,
            local_cells,
            &mut last_row,
            row,
            row,
            true,
        );
    }

    let empty_reads = row_reads(cs, &[], 0, &mut |_, _| None, local_cells);
    let initial_last_row = i64::try_from(height - 1).expect("region row does not fit in i64");
    let mut next_row = Some(0);
    for &row in selectors_by_row.keys() {
        let row = i64::try_from(row).expect("region row does not fit in i64");
        if let Some(start) = next_row.filter(|&start| start < row) {
            append_span(
                cs,
                &[],
                &empty_reads,
                &mut fixed,
                &mut required,
                &mut owned,
                local_cells,
                &mut last_row,
                start,
                row - 1,
                true,
            );
        }
        next_row = row.checked_add(1);
    }
    if let Some(start) = next_row.filter(|&start| start <= initial_last_row) {
        append_span(
            cs,
            &[],
            &empty_reads,
            &mut fixed,
            &mut required,
            &mut owned,
            local_cells,
            &mut last_row,
            start,
            initial_last_row,
            true,
        );
    }
    // Freeze the extent before evaluating the extension: no recursive growth.
    if let Some(start) = initial_last_row
        .checked_add(1)
        .filter(|&start| start <= last_row)
    {
        let end = last_row;
        append_span(
            cs,
            &[],
            &empty_reads,
            &mut fixed,
            &mut required,
            &mut owned,
            local_cells,
            &mut last_row,
            start,
            end,
            false,
        );
    }
    (required, owned)
}

fn row_reads<F: Field>(
    cs: &ConstraintSystem<F>,
    enabled: &[usize],
    row: i64,
    fixed: &mut impl FnMut(Column<Fixed>, i64) -> Option<F>,
    local_cells: &BTreeSet<(Column<Any>, usize)>,
) -> Vec<Read> {
    let mut reads = Vec::new();
    let mut attribute = |constraint, expressions: &mut dyn Iterator<Item = &Expression<F>>| {
        let start = reads.len();
        for expression in expressions {
            let _ = evaluate(expression, cs, enabled, row, fixed, local_cells, &mut reads);
        }
        let surviving = &mut reads[start..];
        let owned = surviving.iter().any(|read| read.owned);
        for read in surviving {
            read.constraint = constraint;
            read.owned = owned;
        }
    };
    for (gate_index, gate) in cs.gates.iter().enumerate() {
        // In q * A[cur] + B[next], q anchors the polynomial, not just A.
        // Pruning has already removed reads in disabled terms. Do not carry
        // this attribution into a different polynomial in the same gate.
        for polynomial in gate.polynomials() {
            attribute(Constraint::Gate(gate_index), &mut iter::once(polynomial));
        }
    }
    // A lookup constrains its input expressions together, as one tuple in the
    // table: a guard on one of them anchors the whole tuple.
    for (lookup_index, lookup) in cs.lookups.iter().enumerate() {
        attribute(
            Constraint::Lookup(lookup_index),
            &mut lookup.input_expressions.iter(),
        );
    }
    reads.sort_unstable();
    reads.dedup();
    reads
}

/// Append a span whose selector pattern is constant. Only fixed-dependent
/// templates need per-row evaluation; otherwise work scales with output cells.
#[allow(clippy::too_many_arguments)]
fn append_span<F: Field>(
    cs: &ConstraintSystem<F>,
    enabled: &[usize],
    template: &[Read],
    fixed: &mut impl FnMut(Column<Fixed>, i64) -> Option<F>,
    required: &mut BTreeSet<(Column<Any>, i64)>,
    owned: &mut BTreeSet<ConstraintRead>,
    local_cells: &BTreeSet<(Column<Any>, usize)>,
    last_row: &mut i64,
    start: i64,
    end: i64,
    extend: bool,
) {
    let extend_through = |last_row: &mut i64, reads: &[Read], row| {
        for read in reads.iter().filter(|read| read.guarded) {
            *last_row = (*last_row).max(rotated_row(row, read.rotation));
        }
    };
    if template
        .iter()
        .any(|read| read.column.column_type() == &Any::Fixed)
    {
        for row in start..=end {
            let reads = row_reads(cs, enabled, row, fixed, local_cells);
            if extend {
                extend_through(last_row, &reads, row);
            }
            append_rows(required, owned, &reads, row, row);
        }
    } else {
        if extend {
            extend_through(last_row, template, end);
        }
        append_rows(required, owned, template, start, end);
    }
}

fn rotated_row(row: i64, rotation: i64) -> i64 {
    row.checked_add(rotation)
        .expect("rotated region row does not fit in i64")
}

fn append_rows(
    required: &mut BTreeSet<(Column<Any>, i64)>,
    owned: &mut BTreeSet<ConstraintRead>,
    reads: &[Read],
    start: i64,
    end: i64,
) {
    // A sparse selector-only gate with a huge rotation must not scan billions of
    // empty rows. If there are reads, work and storage scale with the output cells.
    if reads.is_empty() {
        return;
    }
    for row in start..=end {
        for read in reads {
            let cell_offset = rotated_row(row, read.rotation);
            required.insert((read.column, cell_offset));
            if read.owned && read.column.column_type() == &Any::Advice {
                owned.insert(ConstraintRead {
                    constraint: read.constraint,
                    constraint_offset: usize::try_from(row)
                        .expect("constraint row does not fit in usize"),
                    column: read.column,
                    cell_offset,
                });
            }
        }
    }
}

/// Scalars under the actual coefficients and with all guards disabled. In the
/// latter, selectors and known fixed queries are zero; unknown fixed, advice and
/// instance queries stay unknown. A nonzero baseline prevents an unconditional
/// term such as `(1 + fixed) * advice` from borrowing the fixed query's guard.
struct Scalars<F> {
    enabled: Option<F>,
    disabled: Option<F>,
    /// Disable only local controls. A fixed cell outside `local_cells` keeps its value.
    local_disabled: Option<F>,
}

impl<F: Field> Scalars<F> {
    fn constant(value: F) -> Self {
        Self {
            enabled: Some(value),
            disabled: Some(value),
            local_disabled: Some(value),
        }
    }

    fn unknown() -> Self {
        Self {
            enabled: None,
            disabled: None,
            local_disabled: None,
        }
    }
}

/// Appends surviving reads, tracking guard dependence separately for each term.
/// In a product, a factor known to vanish with all guards disabled makes the
/// other factor's reads guarded. A sum does not transfer that property between
/// terms. This handles `(q * a + fixed * b) * c` without distributing products.
fn evaluate<F: Field>(
    expression: &Expression<F>,
    cs: &ConstraintSystem<F>,
    enabled: &[usize],
    row: i64,
    fixed: &mut impl FnMut(Column<Fixed>, i64) -> Option<F>,
    local_cells: &BTreeSet<(Column<Any>, usize)>,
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
            local_disabled: Some(F::ZERO),
        },
        Expression::Fixed(query) => {
            let column = cs.fixed_queries[query.index].0;
            let rotation = i64::from(query.rotation.0);
            reads.push(Read {
                constraint: Constraint::Gate(0),
                column: column.into(),
                rotation,
                guarded: false,
                owned: false,
            });
            let cell_row = rotated_row(row, rotation);
            let value = fixed(column, cell_row);
            let local = usize::try_from(cell_row)
                .ok()
                .is_some_and(|offset| local_cells.contains(&(column.into(), offset)));
            Scalars {
                enabled: value,
                disabled: value.map(|_| F::ZERO),
                local_disabled: if local { value.map(|_| F::ZERO) } else { value },
            }
        }
        Expression::Advice(query) => {
            reads.push(Read {
                constraint: Constraint::Gate(0),
                column: cs.advice_queries[query.index].0.into(),
                rotation: i64::from(query.rotation.0),
                guarded: false,
                owned: false,
            });
            Scalars::unknown()
        }
        Expression::Instance(_) => Scalars::unknown(),
        Expression::Negated(inner) => {
            let inner = evaluate(inner, cs, enabled, row, fixed, local_cells, reads);
            Scalars {
                enabled: inner.enabled.map(|value| -value),
                disabled: inner.disabled.map(|value| -value),
                local_disabled: inner.local_disabled.map(|value| -value),
            }
        }
        Expression::Sum(left, right) => {
            let left = evaluate(left, cs, enabled, row, fixed, local_cells, reads);
            let right = evaluate(right, cs, enabled, row, fixed, local_cells, reads);
            Scalars {
                enabled: left
                    .enabled
                    .zip(right.enabled)
                    .map(|(left, right)| left + right),
                disabled: left
                    .disabled
                    .zip(right.disabled)
                    .map(|(left, right)| left + right),
                local_disabled: left
                    .local_disabled
                    .zip(right.local_disabled)
                    .map(|(left, right)| left + right),
            }
        }
        Expression::Product(left, right) => {
            let start = reads.len();
            let left = evaluate(left, cs, enabled, row, fixed, local_cells, reads);
            let middle = reads.len();
            let right = evaluate(right, cs, enabled, row, fixed, local_cells, reads);
            if left.enabled == Some(F::ZERO) || right.enabled == Some(F::ZERO) {
                // Keep only a zero factor's proof of zero, never the other factor.
                // If both vanish, retain both controls unless one needs no reads
                // at all (e.g. a disabled selector or a literal zero).
                let left_zero = left.enabled == Some(F::ZERO);
                let right_zero = right.enabled == Some(F::ZERO);
                if (left_zero && start == middle) || (right_zero && middle == reads.len()) {
                    reads.truncate(start);
                } else if left_zero && !right_zero {
                    reads.truncate(middle);
                } else if right_zero && !left_zero {
                    reads.drain(start..middle);
                }
                // A vanishing product supplies no active guard for forward extent.
                for read in &mut reads[start..] {
                    read.guarded = false;
                    read.owned = false;
                }
            } else {
                if right.local_disabled == Some(F::ZERO) {
                    for read in &mut reads[start..middle] {
                        read.owned = true;
                    }
                }
                if left.local_disabled == Some(F::ZERO) {
                    for read in &mut reads[middle..] {
                        read.owned = true;
                    }
                }
                if right.disabled == Some(F::ZERO) {
                    for read in &mut reads[start..middle] {
                        read.guarded = true;
                    }
                }
                if left.disabled == Some(F::ZERO) {
                    for read in &mut reads[middle..] {
                        read.guarded = true;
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
                local_disabled: product(left.local_disabled, right.local_disabled),
            }
        }
        Expression::Scaled(inner, scalar) => {
            if *scalar == F::ZERO {
                Scalars::constant(F::ZERO)
            } else {
                let inner = evaluate(inner, cs, enabled, row, fixed, local_cells, reads);
                Scalars {
                    enabled: inner.enabled.map(|value| value * scalar),
                    disabled: inner.disabled.map(|value| value * scalar),
                    local_disabled: inner.local_disabled.map(|value| value * scalar),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        required_cells, required_cells_with_fixed, required_cells_with_provenance, Constraint,
        ConstraintRead,
    };
    use crate::{
        pasta::Fp,
        plonk::{Advice, Column, ConstraintSystem, Expression},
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
    fn fixed_coefficients_are_evaluated_per_row_not_selector_pattern() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        let b = cs.advice_column();
        cs.create_gate("row-varying fixed coefficient", |meta| {
            let q = meta.query_selector(q);
            let f = meta.query_fixed(f);
            let one = Expression::Constant(Fp::ONE);
            vec![
                q.clone() * f.clone() * meta.query_advice(a, Rotation::cur()),
                q * (one - f) * meta.query_advice(b, Rotation::cur()),
            ]
        });
        let selectors = (0..3).map(|row| (q.0, row)).collect();
        assert_eq!(
            required_cells_with_fixed(&cs, &selectors, 3, |column, row| {
                assert_eq!(column, f);
                match row {
                    0 => Some(Fp::ZERO),
                    1 => Some(Fp::ONE),
                    _ => None,
                }
            }),
            BTreeSet::from([
                (f.into(), 0),
                (f.into(), 1),
                (f.into(), 2),
                (a.into(), 1),
                (a.into(), 2),
                (b.into(), 0),
                (b.into(), 2),
            ])
        );
    }

    #[test]
    fn fixed_zeros_preserve_controls_but_prune_other_factors() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let f = cs.fixed_column();
        let g = cs.fixed_column();
        let a = cs.advice_column();
        let b = cs.advice_column();
        cs.create_gate("fixed zero controls", |meta| {
            let f = meta.query_fixed(f);
            let g = meta.query_fixed(g);
            let a = meta.query_advice(a, Rotation(i32::MAX));
            let b = meta.query_advice(b, Rotation::cur());
            let zero = Expression::Constant(Fp::ZERO);
            vec![
                f.clone() * a.clone(),
                a.clone() * f.clone(),
                (f.clone() - f.clone()) * a.clone(),
                (f.clone() * b.clone()) * a.clone(),
                a.clone() * (b * f.clone()),
                (f.clone() + g.clone()) * a,
                f.clone() * g.clone(),
                g.clone() * f.clone(),
                zero.clone() * (g.clone() + f.clone()),
                (g + f) * zero,
            ]
        });
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |column, _| {
                (column == f).then_some(Fp::ZERO)
            }),
            // g is needed by the sum, but advice is needed only there: g is
            // unknown so f + g cannot be folded to zero.
            BTreeSet::from([
                (f.into(), 0),
                (g.into(), 0),
                (a.into(), i64::from(i32::MAX))
            ])
        );
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |_, _| Some(Fp::ZERO)),
            BTreeSet::from([(f.into(), 0), (g.into(), 0)])
        );
    }

    #[test]
    fn cancelled_fixed_guard_does_not_extend_independent_reads() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("cancelled fixed guard", |meta| {
            let q = meta.query_selector(q);
            let f = meta.query_fixed(f);
            vec![
                q * (f - Expression::Constant(Fp::ONE)) * meta.query_advice(a, Rotation(i32::MAX)),
                meta.query_advice(observed, Rotation::cur()),
            ]
        });
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::from([(q.0, 0)]), 1, |_, _| Some(Fp::ONE)),
            BTreeSet::from([(f.into(), 0), (observed.into(), 0)])
        );
    }

    #[test]
    fn disabled_selectors_and_literal_zeros_do_not_require_fixed_controls() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        cs.create_gate("inactive fixed controls", |meta| {
            let q = meta.query_selector(q);
            let f = meta.query_fixed(f);
            let a = meta.query_advice(a, Rotation::cur());
            let zero = Expression::Constant(Fp::ZERO);
            vec![
                q.clone() * (f.clone() * a.clone()),
                (f.clone() * a) * q,
                zero.clone() * f.clone(),
                f.clone() * zero,
                f * Fp::ZERO,
            ]
        });
        assert!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 100, |_, _| panic!(
                "inactive fixed query"
            ))
            .is_empty()
        );
    }

    #[test]
    fn nonzero_fixed_guards_extend_only_their_own_terms_without_recursive_growth() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("fixed guarded extent", |meta| {
            let f = meta.query_fixed(f);
            vec![
                f.clone() * meta.query_advice(a, Rotation(2)),
                (Expression::Constant(Fp::ONE) + f) * meta.query_advice(b, Rotation(20)),
                meta.query_advice(c, Rotation(30)),
                meta.query_advice(observed, Rotation::cur()),
            ]
        });
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |_, _| Some(Fp::ONE)),
            (0..=2)
                .map(|row| (f.into(), row))
                .chain((2..=4).map(|row| (a.into(), row)))
                .chain((20..=22).map(|row| (b.into(), row)))
                .chain((30..=32).map(|row| (c.into(), row)))
                .chain((0..=2).map(|row| (observed.into(), row)))
                .collect()
        );
        // Unknown fixed values still require their operands, but cannot anchor
        // a forward extension by themselves.
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |_, _| None),
            BTreeSet::from([
                (f.into(), 0),
                (a.into(), 2),
                (b.into(), 20),
                (c.into(), 30),
                (observed.into(), 0),
            ])
        );
    }

    #[test]
    fn fixed_guarded_sums_extend_reads_on_either_side() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let f = cs.fixed_column();
        let g = cs.fixed_column();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let c = cs.advice_column();
        let observed = cs.advice_column();
        cs.create_gate("fixed guarded sums", |meta| {
            let sum = meta.query_fixed(f) * meta.query_advice(a, Rotation::cur())
                + meta.query_fixed(g) * meta.query_advice(b, Rotation(100));
            let c = meta.query_advice(c, Rotation(3));
            vec![
                sum.clone() * c.clone(),
                c * sum,
                meta.query_advice(observed, Rotation::cur()),
            ]
        });
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |column, row| {
                Some(if column == f && row == 0 {
                    Fp::ONE
                } else {
                    Fp::ZERO
                })
            }),
            [(a.into(), 0), (c.into(), 3)]
                .into_iter()
                .chain((0..=3).flat_map(|row| [
                    (f.into(), row),
                    (g.into(), row),
                    (observed.into(), row)
                ]))
                .collect()
        );
    }

    #[test]
    fn known_fixed_values_never_fold_advice_or_instance_queries() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let i = cs.instance_column();
        cs.create_gate("unknown witness and instance", |meta| {
            let f = meta.query_fixed(f);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            let i = meta.query_instance(i, Rotation::cur());
            vec![
                (f.clone() + a.clone() - a) * b.clone(),
                (f + i.clone() - i) * b,
            ]
        });
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::new(), 1, |_, _| Some(Fp::ZERO)),
            BTreeSet::from([(f.into(), 0), (a.into(), 0), (b.into(), 0)])
        );
    }

    #[test]
    fn fixed_callback_receives_signed_rotated_local_rows() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        cs.create_gate("rotated fixed query", |meta| {
            let mut fixed = meta.query_fixed(f);
            // The public query API currently only permits unrotated fixed
            // queries; construct the expression's rotation to test the callback.
            if let Expression::Fixed(query) = &mut fixed {
                query.rotation = Rotation(-3);
            }
            vec![meta.query_selector(q) * fixed * meta.query_advice(a, Rotation::cur())]
        });
        let mut queried = BTreeSet::new();
        assert_eq!(
            required_cells_with_fixed(
                &cs,
                &BTreeSet::from([(q.0, 0), (q.0, 4)]),
                5,
                |column, row| {
                    assert_eq!(column, f);
                    queried.insert(row);
                    Some(if row < 0 { Fp::ZERO } else { Fp::ONE })
                }
            ),
            BTreeSet::from([(f.into(), -3), (f.into(), 1), (a.into(), 4)])
        );
        assert_eq!(queried, BTreeSet::from([-3, 1]));
    }

    #[test]
    fn unknown_fixed_provider_keeps_huge_selector_rotations_sparse() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let q = cs.complex_selector();
        let f = cs.fixed_column();
        let a = cs.advice_column();
        cs.create_gate("large fixed guarded read", |meta| {
            vec![
                meta.query_selector(q)
                    * meta.query_fixed(f)
                    * meta.query_advice(a, Rotation(i32::MAX)),
            ]
        });
        let mut calls = 0;
        assert_eq!(
            required_cells_with_fixed(&cs, &BTreeSet::from([(q.0, 0)]), 1, |_, row| {
                calls += 1;
                assert_eq!(row, 0);
                None
            }),
            BTreeSet::from([(f.into(), 0), (a.into(), i64::from(i32::MAX))])
        );
        assert_eq!(calls, 1);
        #[cfg(target_pointer_width = "64")]
        {
            let row = (i64::MAX - i64::from(i32::MAX)) as usize;
            assert_eq!(
                required_cells_with_fixed(&cs, &BTreeSet::from([(q.0, row)]), row + 1, |_, _| None),
                BTreeSet::from([(f.into(), row as i64), (a.into(), i64::MAX)])
            );
        }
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

    #[test]
    fn lookup_inputs_are_read_as_gate_polynomials_are() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let q = cs.complex_selector();
        let table = cs.lookup_table_column();
        cs.lookup(|meta| {
            let q = meta.query_selector(q);
            let a = meta.query_advice(a, Rotation::next());
            let b = meta.query_advice(b, Rotation::cur());
            vec![(q * a + b, table)]
        });
        let (required, owned) = required_cells_with_provenance(
            &cs,
            &BTreeSet::from([(q.0, 0)]),
            1,
            |_, _| None,
            &BTreeSet::new(),
        );
        // The guarded read of `a` extends the extent to row 1, where the
        // unconditional read of `b` is also required.
        assert_eq!(
            required,
            BTreeSet::from([(a.into(), 1), (b.into(), 0), (b.into(), 1)])
        );
        // The selector anchors the whole input at row 0 only.
        let read = |column: Column<Advice>, cell_offset| ConstraintRead {
            constraint: Constraint::Lookup(0),
            constraint_offset: 0,
            column: column.into(),
            cell_offset,
        };
        assert_eq!(owned, BTreeSet::from([read(a, 1), read(b, 0)]));
    }
}
