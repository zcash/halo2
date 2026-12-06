//! Check that a constraint pins each witness cell of the recovery relation.
//!
//! Two tests look for a cell that was meant to be pinned and is not, as it
//! would be after a lost selector row or a lost copy.
//!
//! `pins_every_assigned_cell` substitutes other values in each assigned
//! advice cell on its own, and evaluates every gate and lookup that reads the
//! cell. It takes a cell in a copy cycle as pinned by the cycle, whatever the
//! gates say. That is most cells, because a gadget copies its result to
//! wherever the next gadget reads it.
//!
//! `rejects_lies_about_computed_cells` covers those. It replaces one value
//! that a gadget of this circuit assigns, or one point or limb that it has
//! `halo2_gadgets` witness, and lets the witness generator compute every
//! later value from the replacement, so that each copy agrees with the lie.
//! A gate or a lookup on the cell, or a copy that ties it to an earlier
//! cell, then has to reject it. A gadget that fails to enable the selector
//! of such a gate leaves its result free, and this test finds it.
//!
//! A lie stays within the range of its cell, so it cannot show that a range
//! check is missing. The second test therefore also lists the sites whose
//! cells a lookup confines to its table.
//!
//! Neither test sees freedom that takes a change to two or more cells, each
//! of which a constraint rejects on its own. The second samples the
//! assignments of each site, and it does not replace what the gadgets of
//! `halo2_gadgets` compute within themselves.

use alloc::{string::String, vec, vec::Vec};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use super::{
    join_split_fixture,
    witness::{self, Lie, Witness},
    Fp, IronwoodJoinSplit, ROW_LOG,
};
use ff::{Field, PrimeField};
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    dev::{
        plonk_fixture::{
            advice_column_index, advice_query, fixed_query, instance_query, synthesize_advice,
            PlonkFixture,
        },
        MockProver,
    },
    plonk::{
        Advice, Any, Circuit, Column, ConstraintSystem, Error, Expression, Instance, Selector,
    },
    poly::Rotation,
};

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
    /// The kind and index of each column of the copy permutation.
    copy_columns: Vec<(Any, usize)>,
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
            copy_columns: layout.copy_columns.clone(),
            mapping: fixture.permutation().to_vec(),
        };
        for (index, lookup) in layout.lookups.iter().enumerate() {
            let table = (0..relation.usable)
                .map(|row| relation.tuple(&relation.advice, &lookup.table, row, None))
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

    /// Evaluate on the given advice columns, with one cell substituted.
    fn evaluate(
        &self,
        advice: &[Vec<Fp>],
        expression: &Expression<Fp>,
        row: usize,
        edit: Option<Edit>,
    ) -> Fp {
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
                    _ => advice[column][row],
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
        advice: &[Vec<Fp>],
        expressions: &[Expression<Fp>],
        row: usize,
        edit: Option<Edit>,
    ) -> Vec<[u8; 32]> {
        expressions
            .iter()
            .map(|expression| self.evaluate(advice, expression, row, edit).to_repr())
            .collect()
    }

    /// Whether some gate or lookup that reads the cell fails on the given
    /// advice columns, with one cell substituted.
    fn reader_fails(&self, advice: &[Vec<Fp>], cell: (usize, usize), edit: Option<Edit>) -> bool {
        let (column, row) = cell;
        let gates = self.gate_readers.get(&column).into_iter().flatten();
        gates.into_iter().any(|&(gate, rotation)| {
            let at = self.row(row, -rotation);
            self.evaluate(advice, &self.gates[gate], at, edit) != Fp::ZERO
        }) || self.lookup_fails(advice, cell, edit)
    }

    /// Whether some lookup that reads the cell fails.
    fn lookup_fails(
        &self,
        advice: &[Vec<Fp>],
        (column, row): (usize, usize),
        edit: Option<Edit>,
    ) -> bool {
        let lookups = self.lookup_readers.get(&column).into_iter().flatten();
        lookups.into_iter().any(|&(lookup, rotation)| {
            let at = self.row(row, -rotation);
            let Lookup { inputs, table } = &self.lookups[lookup];
            at < self.usable && !table.contains(&self.tuple(advice, inputs, at, edit))
        })
    }

    /// Whether a copy constraint ties the cell to a cell that holds another
    /// value on the given advice columns. Public inputs are left out, because
    /// a statement follows the cells that it exposes.
    fn copy_fails(&self, advice: &[Vec<Fp>], (column, row): (usize, usize)) -> bool {
        let Some(&position) = self.copied.get(&column) else {
            return false;
        };
        let mut at = self.mapping[position][row];
        while at != (position, row) {
            let other = match self.copy_columns[at.0] {
                (Any::Advice, column) => Some(advice[column][at.1]),
                (Any::Fixed, column) => Some(self.fixed[column][at.1]),
                (Any::Instance, _) => None,
            };
            if other.is_some_and(|other| other != advice[column][row]) {
                return true;
            }
            at = self.mapping[at.0][at.1];
        }
        false
    }

    /// The advice cells that the copy constraints tie to this one.
    fn copies(&self, (column, row): (usize, usize)) -> Vec<(usize, usize)> {
        let mut copies = Vec::new();
        let Some(&position) = self.copied.get(&column) else {
            return copies;
        };
        let mut at = self.mapping[position][row];
        while at != (position, row) {
            if let (Any::Advice, column) = self.copy_columns[at.0] {
                copies.push((column, at.1));
            }
            at = self.mapping[at.0][at.1];
        }
        copies
    }

    /// Whether every constraint that reads the cell still holds after the
    /// edit. A cell in a copy cycle never accepts one.
    fn accepts(&self, edit: Edit) -> bool {
        let (column, row, _) = edit;
        let copied = self
            .copied
            .get(&column)
            .is_some_and(|&position| self.mapping[position][row] != (position, row));
        !copied && !self.reader_fails(&self.advice, (column, row), Some(edit))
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
    let (circuit, instances) = join_split_fixture();
    let prover = MockProver::run(ROW_LOG, &circuit, instances).unwrap();
    let fixture = prover.plonk_fixture();
    let relation = Relation::new(&fixture);
    // The evaluator agrees with the fixture before any substitution.
    assert!((0..relation.rows).all(|row| {
        let holds = |gate| relation.evaluate(&relation.advice, gate, row, None) == Fp::ZERO;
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

    let (.., curve, _) = IronwoodJoinSplit::configure(&mut ConstraintSystem::default());
    let (coordinates, hints) = curve.addition_columns();
    let coordinates = coordinates.map(advice_column_index);
    let hints = hints.map(advice_column_index);
    let unexpected: Vec<_> = unpinned
        .into_iter()
        .filter(|&(region, column, row)| {
            if region != ADDITION_REGION {
                return true;
            }
            let [xp, yp, xq, yq] = coordinates.map(|column| relation.advice[column][row]);
            let same_x = xp == xq;
            // The gate leaves λ, α, β, γ and δ free in these exceptional
            // additions. Check the corresponding coordinates at each row.
            let exceptional = [
                same_x && yp.is_zero_vartime(),
                same_x,
                xp.is_zero_vartime(),
                xq.is_zero_vartime(),
                (yp + yq).is_zero_vartime(),
            ];
            !hints
                .into_iter()
                .zip(exceptional)
                .any(|(hint, free)| column == hint && free)
        })
        .collect();
    assert!(unexpected.is_empty(), "{unexpected:?}");
}

/// Where a lie about one assignment is rejected, nearest first.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Rejection {
    /// By a gate, a lookup or a copy on the lied cell. For a point or a limb
    /// that `halo2_gadgets` witnessed, also by one on a copy of the cell,
    /// which is where a gadget of this circuit binds it.
    #[default]
    Cell,
    /// By a constraint on another cell of the same region that the lie
    /// changed.
    Region,
    /// By a constraint on a cell that the lie changed in a later region.
    Later,
    /// By none. The relation holds for the statement that the changed cells
    /// expose, as it does for another value of a private input.
    Nowhere,
}

/// An honest synthesis, against which the synthesis of a lie is compared.
struct Honest {
    relation: Relation,
    /// One plus the index of the region that assigned each advice cell, in
    /// the order of synthesis.
    region: Vec<Vec<u32>>,
    /// The first row on which each region assigned advice.
    start: Vec<usize>,
}

impl Honest {
    fn new(fixture: &PlonkFixture<'_, Fp>) -> Self {
        let relation = Relation::new(fixture);
        let mut region = vec![vec![0; relation.rows]; relation.advice.len()];
        let mut start = Vec::new();
        for (index, _, column, row) in fixture.assigned_advice_by_region() {
            region[column][row] = index as u32 + 1;
            if start.len() <= index {
                start.resize(index + 1, usize::MAX);
            }
            start[index] = start[index].min(row);
        }
        Self {
            relation,
            region,
            start,
        }
    }

    /// Where the relation rejects the advice columns of a synthesis that
    /// told the lie, and whether a lookup confines the lied cell to its
    /// table. A lie stays in the range of its cell, so only the second says
    /// that the cell has a range check.
    fn rejection(&self, advice: &[Vec<Fp>], lie: Lie) -> (Rejection, bool) {
        let honest = &self.relation.advice;
        let changed = || {
            self.region
                .iter()
                .enumerate()
                .flat_map(move |(column, regions)| {
                    let differs = move |row: &usize| advice[column][*row] != honest[column][*row];
                    let rows = (0..regions.len()).filter(differs);
                    rows.map(move |row| (regions[row], (column, row)))
                })
                .filter(|&(region, _)| region != 0)
        };
        // Regions are synthesized in order, and a lie changes nothing that
        // was assigned before it. The first region with a changed cell is
        // therefore the one that holds the lie.
        let region = changed()
            .map(|(region, _)| region)
            .min()
            .expect("a lie changes the cell that it is told about");
        let fails = |cell| {
            self.relation.reader_fails(advice, cell, None) || self.relation.copy_fails(advice, cell)
        };
        let in_region = || changed().filter(|&(other, _)| other == region);
        let mut confined = false;
        let at_cell = match lie {
            Lie::Cell {
                column,
                offset,
                honest: computed,
                told,
            } => {
                let cell = (column, self.start[region as usize - 1] + offset);
                assert_eq!(
                    (honest[cell.0][cell.1], advice[cell.0][cell.1]),
                    (computed, told),
                    "each region with a lie assigns advice on its first row"
                );
                // No table holds the largest element of the field.
                let outside = Some((cell.0, cell.1, -Fp::ONE));
                confined = self.relation.lookup_fails(honest, cell, outside);
                fails(cell)
            }
            // The lie changes nothing else in the region that witnesses it.
            Lie::Gadget => in_region()
                .any(|(_, cell)| fails(cell) || self.relation.copies(cell).into_iter().any(fails)),
        };
        let rejection = if at_cell {
            Rejection::Cell
        } else if in_region().any(|(_, cell)| fails(cell)) {
            Rejection::Region
        } else if changed().any(|(_, cell)| fails(cell)) {
            Rejection::Later
        } else {
            Rejection::Nowhere
        };
        (rejection, confined)
    }
}

/// Lie about assignments of each site, which is the set of assignments that
/// share an annotation. Return the farthest rejection of each site, and
/// whether a lookup confines every lied cell of the site.
fn rejections<C: Circuit<Fp> + Sync>(
    row_log: u32,
    circuit: &C,
    instances: &[Vec<Fp>],
    lies_per_site: usize,
) -> BTreeMap<String, (Rejection, bool)> {
    let (prover, sites) =
        witness::sites(|| MockProver::run(row_log, circuit, instances.to_vec()).unwrap());
    let honest = Honest::new(&prover.plonk_fixture());
    drop(prover);

    let mut assignments = BTreeMap::<&str, Vec<usize>>::new();
    for (assignment, site) in sites.iter().enumerate() {
        assignments.entry(site).or_default().push(assignment);
    }
    // The first and the last assignment of each site, and others between
    // them that follow no period of a gadget's rows.
    let mut lies = Vec::new();
    for (&site, assignments) in &assignments {
        let mut picked = BTreeSet::from([0, assignments.len() - 1]);
        let mut state = assignments.len() as u64;
        while picked.len() < lies_per_site.min(assignments.len()) {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            picked.insert((state >> 33) as usize % assignments.len());
        }
        lies.extend(picked.into_iter().map(|index| (site, assignments[index])));
    }

    let next = AtomicUsize::new(0);
    let sites = Mutex::new(BTreeMap::<String, (Rejection, bool)>::new());
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(MAX_WORKERS) {
            scope.spawn(|| {
                while let Some(&(site, assignment)) = lies.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let synthesize = || synthesize_advice(row_log, circuit, instances).unwrap();
                    let (advice, lie) = witness::lie(assignment, synthesize);
                    let (rejection, confined) =
                        honest.rejection(&advice, lie.expect("the assignment is made"));
                    let mut sites = sites.lock().unwrap();
                    let site = sites.entry(site.into()).or_insert((Rejection::Cell, true));
                    *site = (rejection.max(site.0), confined && site.1);
                }
            });
        }
    });
    sites.into_inner().unwrap()
}

/// Each worker holds the advice columns of one synthesis, a third of a
/// gigabyte for the recovery circuit.
const MAX_WORKERS: usize = 4;
const LIES_PER_SITE: usize = 24;

/// The sites of the recovery circuit where no constraint on the lied cell
/// rejects every lie.
const NOT_PINNED: [(&str, Rejection); 8] = [
    // A limb of a reduction, like the quotient and remainder limbs below.
    // The carries of its integer equalities tie the limbs to the reduced
    // value, and the last carry has to be zero.
    ("complement limb", Rejection::Later),
    // The point that the bytes of the note encode. `bind_point_encoding`
    // ties its coordinates to those bytes through their limbs and bits.
    ("diversified base", Rejection::Later),
    // The nibbles of a word that a hash takes as input. The word that they
    // pack to is tied to the original a few rows on.
    ("encoded nibble", Rejection::Region),
    // Private single-cell inputs, including scope and output value and psi.
    ("note witness", Rejection::Nowhere),
    // The blinder is a private output witness in the modeled relation.
    ("output blinder limb", Rejection::Nowhere),
    // The note opening ties the two note preimages and the shared key to
    // later constraints.
    ("preimage nibble", Rejection::Later),
    ("quotient limb", Rejection::Later),
    ("remainder limb", Rejection::Later),
];

/// The sites with a range check: every nibble that a hash takes as input,
/// adds or exclusive-ors.
const CONFINED: [&str; 5] = [
    "XOR",
    "encoded nibble",
    "high bit",
    "preimage nibble",
    "sum nibble",
];

/// A gate, a lookup or a copy on its own cell pins every value that a gadget
/// of this circuit computes, and every point that it has `halo2_gadgets`
/// witness for it. `NOT_PINNED` lists the hints that a later constraint
/// rejects and the private inputs, which the tests of `circuit` cover.
#[test]
fn rejects_lies_about_computed_cells() {
    let (circuit, instances) = join_split_fixture();
    let sites = rejections(ROW_LOG, &circuit, &instances, LIES_PER_SITE);
    assert!(sites.len() > NOT_PINNED.len());
    let not_pinned: Vec<_> = sites
        .iter()
        .filter(|(_, (rejection, _))| *rejection != Rejection::Cell)
        .map(|(site, (rejection, _))| (site.as_str(), *rejection))
        .collect();
    assert_eq!(not_pinned, NOT_PINNED);
    let confined = sites.iter().filter(|(_, (_, confined))| *confined);
    let confined: Vec<_> = confined.map(|(site, _)| site.as_str()).collect();
    assert_eq!(confined, CONFINED);
}

/// A gadget that doubles a private input, with or without its selector.
struct Doubling {
    input: Value<Fp>,
    enabled: bool,
}

#[derive(Clone)]
struct DoublingConfig {
    input: Column<Advice>,
    double: Column<Advice>,
    public: Column<Instance>,
    selector: Selector,
}

impl Circuit<Fp> for Doubling {
    type Config = DoublingConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            input: Value::unknown(),
            enabled: self.enabled,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let config = DoublingConfig {
            input: meta.advice_column(),
            double: meta.advice_column(),
            public: meta.instance_column(),
            selector: meta.selector(),
        };
        meta.enable_equality(config.double);
        meta.enable_equality(config.public);
        meta.create_gate("double", |meta| {
            let q = meta.query_selector(config.selector);
            let input = meta.query_advice(config.input, Rotation::cur());
            let double = meta.query_advice(config.double, Rotation::cur());
            [q * (input * Fp::from(2) - double)]
        });
        config
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let double = layouter.assign_region(
            || "doubling",
            |mut region| {
                if self.enabled {
                    config.selector.enable(&mut region, 0)?;
                }
                let input = region.witness(|| "input", config.input, 0, || self.input)?;
                let double = input.value().map(Fp::double);
                region.witness(|| "double", config.double, 0, || double)
            },
        )?;
        layouter.constrain_instance(double.cell(), config.public, 0)
    }
}

/// The lies find a gadget that does not enable its selector. A check of the
/// honest witness does not, because that witness still satisfies the circuit.
#[test]
fn lies_find_a_selector_that_is_not_enabled() {
    let rejections = |enabled| {
        let circuit = Doubling {
            input: Value::known(Fp::from(3)),
            enabled,
        };
        let instances = [vec![Fp::from(6)]];
        let prover = MockProver::run(4, &circuit, instances.to_vec()).unwrap();
        prover.assert_satisfied();
        rejections(4, &circuit, &instances, 1)
    };
    let sites = |double| {
        BTreeMap::from([
            ("double".into(), (double, false)),
            ("input".into(), (Rejection::Nowhere, false)),
        ])
    };
    assert_eq!(rejections(true), sites(Rejection::Cell));
    assert_eq!(rejections(false), sites(Rejection::Nowhere));
}
