//! Check that no single witness cell of the recovery relation can change.
//!
//! For every assigned advice cell, substitute other values and evaluate each
//! gate and lookup that reads the cell, and the cell's copy constraint. A
//! cell that accepts a substitute is not pinned by the constraint system on
//! its own, as it would be after a lost selector row or a lost copy. The
//! check does not see freedom that two or more cells share.

use alloc::{vec, vec::Vec};
use std::collections::{BTreeSet, HashMap, HashSet};

use super::{recovery_fixture, Fp, RecoveryNoteOpening, TestAuthority, ROW_LOG};
use ff::{Field, PrimeField};
use halo2_proofs::{
    dev::{
        plonk_fixture::{
            advice_column_index, advice_query, fixed_query, instance_query, PlonkFixture,
        },
        MockProver,
    },
    plonk::{Any, Circuit, ConstraintSystem, Expression},
};
use orchard::keys::Scope;

/// The region in which `halo2_gadgets` assigns its complete addition.
const ADDITION_REGION: &str = "complete point addition";

/// A substitution of one advice cell.
type Edit = (usize, usize, Fp);

/// The input expressions of a lookup and the tuples of its table.
struct Lookup {
    inputs: Vec<Expression<Fp>>,
    table: HashSet<Vec<[u8; 32]>>,
}

/// The assignment and constraints of a synthesized fixture, indexed by the
/// advice column that each gate and lookup reads.
struct Relation {
    rows: usize,
    usable: usize,
    fixed: Vec<Vec<Fp>>,
    advice: Vec<Vec<Fp>>,
    instance: Vec<Vec<Fp>>,
    gates: Vec<Expression<Fp>>,
    gate_readers: HashMap<usize, Vec<(usize, i32)>>,
    lookups: Vec<Lookup>,
    lookup_readers: HashMap<usize, Vec<(usize, i32)>>,
    /// The permutation column of each advice column that takes part in it.
    copied: HashMap<usize, usize>,
    mapping: Vec<Vec<(usize, usize)>>,
}

/// The advice cells that an expression reads, as column and rotation.
fn advice_reads(expression: &Expression<Fp>) -> BTreeSet<(usize, i32)> {
    let join = |mut left: BTreeSet<_>, right: BTreeSet<_>| {
        left.extend(right);
        left
    };
    expression.evaluate(
        &|_| BTreeSet::new(),
        &|_| unreachable!("selector compression replaces virtual selectors"),
        &|_| BTreeSet::new(),
        &|query| BTreeSet::from([advice_query(query)]),
        &|_| BTreeSet::new(),
        &|reads| reads,
        &join,
        &join,
        &|reads, _| reads,
    )
}

impl Relation {
    fn new(fixture: &PlonkFixture<'_, Fp>) -> Self {
        let layout = fixture.layout();
        let gates: Vec<_> = layout.gates.iter().flatten().cloned().collect();
        let mut gate_readers = HashMap::<_, Vec<_>>::new();
        for (index, gate) in gates.iter().enumerate() {
            for (column, rotation) in advice_reads(gate) {
                gate_readers
                    .entry(column)
                    .or_default()
                    .push((index, rotation));
            }
        }
        let mut relation = Self {
            rows: 1 << fixture.row_log(),
            usable: fixture.active_rows(),
            fixed: fixture.fixed().map(Iterator::collect).collect(),
            advice: fixture.advice().map(Iterator::collect).collect(),
            instance: fixture.instances().map(Iterator::collect).collect(),
            gates,
            gate_readers,
            lookups: Vec::new(),
            lookup_readers: HashMap::new(),
            copied: layout
                .copy_columns
                .iter()
                .enumerate()
                .filter(|(_, (kind, _))| *kind == Any::Advice)
                .map(|(position, (_, column))| (*column, position))
                .collect(),
            mapping: fixture.permutation().to_vec(),
        };
        for (index, lookup) in layout.lookups.iter().enumerate() {
            let table = (0..relation.usable)
                .map(|row| relation.tuple(&lookup.table, row, None))
                .collect();
            for (column, rotation) in lookup.inputs.iter().flat_map(advice_reads) {
                let readers = relation.lookup_readers.entry(column).or_default();
                readers.push((index, rotation));
            }
            relation.lookups.push(Lookup {
                inputs: lookup.inputs.clone(),
                table,
            });
        }
        relation
    }

    fn row(&self, row: usize, rotation: i32) -> usize {
        (row as i64 + i64::from(rotation)).rem_euclid(self.rows as i64) as usize
    }

    fn evaluate(&self, expression: &Expression<Fp>, row: usize, edit: Option<Edit>) -> Fp {
        expression.evaluate(
            &|constant| constant,
            &|_| unreachable!("selector compression replaces virtual selectors"),
            &|query| {
                let (column, rotation) = fixed_query(query);
                self.fixed[column][self.row(row, rotation)]
            },
            &|query| {
                let (column, rotation) = advice_query(query);
                let row = self.row(row, rotation);
                match edit {
                    Some((edited, at, value)) if (edited, at) == (column, row) => value,
                    _ => self.advice[column][row],
                }
            },
            &|query| {
                let (column, rotation) = instance_query(query);
                self.instance[column][self.row(row, rotation)]
            },
            &|value| -value,
            &|left, right| left + right,
            &|left, right| left * right,
            &|value, scalar| value * scalar,
        )
    }

    fn tuple(
        &self,
        expressions: &[Expression<Fp>],
        row: usize,
        edit: Option<Edit>,
    ) -> Vec<[u8; 32]> {
        expressions
            .iter()
            .map(|expression| self.evaluate(expression, row, edit).to_repr())
            .collect()
    }

    /// Whether every constraint that reads the cell still holds after the edit.
    fn accepts(&self, edit: Edit) -> bool {
        let (column, row, _) = edit;
        let copied = self
            .copied
            .get(&column)
            .is_some_and(|&position| self.mapping[position][row] != (position, row));
        let gates = self.gate_readers.get(&column).into_iter().flatten();
        let lookups = self.lookup_readers.get(&column).into_iter().flatten();
        !copied
            && gates.into_iter().all(|&(gate, rotation)| {
                let at = self.row(row, -rotation);
                self.evaluate(&self.gates[gate], at, Some(edit)) == Fp::ZERO
            })
            && lookups.into_iter().all(|&(lookup, rotation)| {
                let at = self.row(row, -rotation);
                let Lookup { inputs, table } = &self.lookups[lookup];
                at >= self.usable || table.contains(&self.tuple(inputs, at, Some(edit)))
            })
    }

    /// The cells among `cells` that accept some value other than their own.
    fn unpinned<'a>(&self, cells: &[(&'a str, usize, usize)]) -> Vec<(&'a str, usize, usize)> {
        let small = (0..=16).map(Fp::from);
        cells
            .iter()
            .copied()
            .filter(|&(_, column, row)| {
                let value = self.advice[column][row];
                [
                    value + Fp::ONE,
                    value - Fp::ONE,
                    value.double() + Fp::from(7),
                ]
                .into_iter()
                .chain(small.clone())
                .any(|other| other != value && self.accepts((column, row, other)))
            })
            .collect()
    }
}

#[test]
fn pins_every_assigned_cell() {
    let (circuit, instances) = recovery_fixture(TestAuthority::Quantum, Scope::Internal);
    let prover = MockProver::run(ROW_LOG, &circuit, instances).unwrap();
    let fixture = prover.plonk_fixture();
    let relation = Relation::new(&fixture);
    // The evaluator agrees with the fixture before any substitution.
    assert!((0..relation.rows).all(|row| {
        let holds = |gate| relation.evaluate(gate, row, None) == Fp::ZERO;
        relation.gates.iter().all(holds)
    }));

    let cells: Vec<_> = fixture.assigned_advice().collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let unpinned: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = cells
            .chunks(cells.len().div_ceil(workers))
            .map(|cells| scope.spawn(|| relation.unpinned(cells)))
            .collect();
        let found = workers.into_iter().map(|worker| worker.join().unwrap());
        found.flatten().collect()
    });

    // The inverse hints of a complete addition are free where their divisor
    // is zero, as when it adds the identity. No other cell may be.
    let (.., curve, _) = RecoveryNoteOpening::configure(&mut ConstraintSystem::default());
    let hints = curve.addition_hints().map(advice_column_index);
    let unexpected: Vec<_> = unpinned
        .iter()
        .filter(|(region, column, _)| *region != ADDITION_REGION || !hints.contains(column))
        .collect();
    assert_eq!(unexpected, vec![] as Vec<&(&str, usize, usize)>);
    assert!(unpinned.len() < cells.len() / 500);
}
