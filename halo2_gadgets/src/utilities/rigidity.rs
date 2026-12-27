//! Assignments that a test can replace, to check that constraints pin each value.
//!
//! A chip assigns what it computes with [`Witness::witness`] and reads its operands
//! back from assigned cells. A point or a limb that another chip witnesses for it passes
//! through [`point`] or [`limbs`].
//!
//! With the `test-dependencies` feature, a test can replace the value of one such
//! assignment with `lie`. The witness generator then computes every later value from the
//! replacement, as a prover would who lies about one value and follows the rules from
//! there, and the test checks where the constraints reject the lie. `sites` lists the
//! assignments of a synthesis. Without the feature, every assignment is plain.
//!
//! A synthesis can pass over its circuit more than once: the mock prover collects what
//! each region requests, with and without witnesses, before it assigns them. Every pass
//! makes the same assignments in the same order, so they are counted within a pass, and
//! a lie replaces the same one in each. A circuit wrapped in `Passes` marks where each
//! pass starts. For any other circuit a pass starts where its first cell is assigned
//! again, which misplaces that assignment and any value passed on before it.

use halo2_proofs::{
    circuit::{AssignedCell, CellAnnotation, Region, Value},
    plonk::{Advice, Column, Error},
};
use pasta_curves::pallas;

#[cfg(feature = "test-dependencies")]
pub use self::lies::{lie, sites, Lie, Passes};

type Cell = AssignedCell<pallas::Base, pallas::Base>;

/// Pass on a point that a chip is about to witness. With the `test-dependencies`
/// feature, it counts as one assignment, and its replacement is another point of the
/// curve, so that the curve equation alone accepts it.
pub fn point(site: &'static str, value: Value<pallas::Affine>) -> Value<pallas::Affine> {
    #[cfg(feature = "test-dependencies")]
    return lies::point(site, value);
    #[cfg(not(feature = "test-dependencies"))]
    {
        let _ = site;
        value
    }
}

/// Pass on the limbs that a range check is about to witness. With the
/// `test-dependencies` feature, each counts as one assignment, and its replacement has
/// the same number of bits.
pub fn limbs<const N: usize>(site: &'static str, limbs: Value<[u64; N]>) -> Value<[u64; N]> {
    #[cfg(feature = "test-dependencies")]
    return lies::limbs(site, limbs);
    #[cfg(not(feature = "test-dependencies"))]
    {
        let _ = site;
        limbs
    }
}

/// Assignment of the values that a chip computes.
pub trait Witness {
    /// Assign a private input, or a value computed from assigned cells.
    fn witness<V, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        to: V,
    ) -> Result<Cell, Error>
    where
        V: FnMut() -> Value<pallas::Base>,
        A: Fn() -> AR,
        AR: CellAnnotation;
}

impl Witness for Region<'_, pallas::Base> {
    fn witness<V, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        to: V,
    ) -> Result<Cell, Error>
    where
        V: FnMut() -> Value<pallas::Base>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        #[cfg(feature = "test-dependencies")]
        return lies::witness(self, annotation, column, offset, to);
        #[cfg(not(feature = "test-dependencies"))]
        self.assign_advice(annotation, column, offset, to)
    }
}

#[cfg(feature = "test-dependencies")]
mod lies {
    use std::{cell::RefCell, thread_local};

    use ff::{Field, PrimeField};
    use group::{Curve, Group};
    use halo2_proofs::{
        circuit::{CellAnnotation, Layouter, Region, Value},
        plonk::{Advice, Circuit, Column, ConstraintSystem, Error},
    };
    use pasta_curves::pallas;

    use super::Cell;

    /// A circuit that marks where each pass of its synthesis starts, so that [`sites`]
    /// and [`lie`] count the assignments of every pass from its start.
    #[derive(Debug)]
    pub struct Passes<'a, C>(Pass<'a, C>);

    #[derive(Debug)]
    enum Pass<'a, C> {
        Witnessed(&'a C),
        Blank(C),
    }

    impl<'a, C> Passes<'a, C> {
        /// Mark the passes of a synthesis of `circuit`.
        pub fn new(circuit: &'a C) -> Self {
            Self(Pass::Witnessed(circuit))
        }

        fn circuit(&self) -> &C {
            match &self.0 {
                Pass::Witnessed(circuit) => circuit,
                Pass::Blank(circuit) => circuit,
            }
        }
    }

    impl<C: Circuit<pallas::Base>> Circuit<pallas::Base> for Passes<'_, C> {
        type Config = C::Config;
        type FloorPlanner = C::FloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(Pass::Blank(self.circuit().without_witnesses()))
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            C::configure(meta)
        }

        fn synthesize(
            &self,
            config: Self::Config,
            layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            SYNTHESIS.with_borrow_mut(|state| {
                if state.runs() {
                    state.marked = true;
                    state.count = 0;
                    state.lie = None;
                    state.measuring = false;
                    if let Some(sites) = &mut state.sites {
                        sites.clear();
                    }
                }
            });
            self.circuit().synthesize(config, layouter)
        }
    }

    /// What a test replaced.
    #[derive(Clone, Copy, Debug)]
    pub enum Lie {
        /// One cell: its column, its row within its region, the value that the
        /// witness generator computed and the value assigned in its place.
        Cell {
            /// The column of the cell.
            column: Column<Advice>,
            /// The row of the cell, from the start of its region.
            offset: usize,
            /// The value that the witness generator computed.
            honest: pallas::Base,
            /// The value assigned in its place.
            told: pallas::Base,
        },
        /// A point or a limb, in whichever cells another chip went on to witness it.
        Gadget,
    }

    /// The assignments of the synthesis that runs on this thread.
    #[derive(Default)]
    struct Synthesis {
        /// The number of assignments so far in this pass over the circuit.
        count: usize,
        /// The first cell that a pass assigns, and the number of assignments before it.
        first: Option<(String, usize)>,
        /// The number of assignments in a pass, once a second pass has begun.
        pass: Option<usize>,
        /// Whether the circuit marks where each pass starts.
        marked: bool,
        /// Whether a layouter is measuring a region, and asks for no values.
        measuring: bool,
        /// The annotation of each one in a pass, when a test asks for them.
        sites: Option<Vec<String>>,
        /// The assignment to replace, and the replacement once it is made.
        target: Option<usize>,
        lie: Option<Lie>,
    }

    impl Synthesis {
        /// Whether [`sites`] or [`lie`] is running a synthesis.
        fn runs(&self) -> bool {
            self.sites.is_some() || self.target.is_some()
        }
    }

    thread_local! {
        static SYNTHESIS: RefCell<Synthesis> = RefCell::default();
    }

    /// Clears the state of a synthesis, also when its witness generator panics.
    struct Reset;

    impl Drop for Reset {
        fn drop(&mut self) {
            SYNTHESIS.take();
        }
    }

    /// Run a synthesis and return the annotation of each assignment that a pass of it
    /// makes through [`Witness::witness`], [`point`] or [`limbs`], in order.
    ///
    /// [`Witness::witness`]: super::Witness::witness
    /// [`point`]: super::point
    /// [`limbs`]: super::limbs
    pub fn sites<T>(synthesis: impl FnOnce() -> T) -> (T, Vec<String>) {
        let _reset = Reset;
        SYNTHESIS.with_borrow_mut(|state| state.sites = Some(Vec::new()));
        let result = synthesis();
        let sites = SYNTHESIS.with_borrow_mut(|state| state.sites.take());
        (result, sites.unwrap())
    }

    /// Run a synthesis with the value of one assignment replaced in each pass, counting
    /// the assignments in the order of [`sites`]. The lie returned is that of the last
    /// pass, which is the one that assigns the witness.
    pub fn lie<T>(assignment: usize, synthesis: impl FnOnce() -> T) -> (T, Option<Lie>) {
        let _reset = Reset;
        SYNTHESIS.with_borrow_mut(|state| state.target = Some(assignment));
        let result = synthesis();
        (result, SYNTHESIS.with_borrow_mut(|state| state.lie.take()))
    }

    /// Count an assignment of this pass, and return its position in the pass. Outside
    /// of [`sites`] and [`lie`] there is nothing to count.
    fn count(site: impl FnOnce() -> String) -> Option<usize> {
        SYNTHESIS.with_borrow_mut(|state| {
            if !state.runs() {
                return None;
            }
            if !state.marked && state.pass == Some(state.count) {
                // The next pass starts over, and tells the lie again.
                state.count = 0;
                state.lie = None;
            }
            if state.marked || state.pass.is_none() {
                if let Some(sites) = &mut state.sites {
                    sites.push(site());
                }
            }
            state.count += 1;
            Some(state.count - 1)
        })
    }

    /// Count a point or a limb that a chip passes on. A layouter that measures a
    /// region runs its code and asks for no values, so one that follows a cell of the
    /// region there does not count.
    fn passed_on(site: &'static str) -> Option<usize> {
        if SYNTHESIS.with_borrow(|state| state.measuring) {
            return None;
        }
        count(|| site.into())
    }

    /// Whether the assignment at this position of its pass is the one to replace.
    fn replaces(position: Option<usize>) -> bool {
        position.is_some() && position == SYNTHESIS.with_borrow(|state| state.target)
    }

    /// Note a cell that [`witness`] assigned, with its position if the layouter asked
    /// for its value. The first cell of a pass marks the next pass when it comes round
    /// again. Its region and its row identify a cell within a pass, and only its
    /// `Debug` form exposes them.
    fn assigned(cell: &Cell, position: Option<usize>) {
        SYNTHESIS.with_borrow_mut(|state| {
            if !state.runs() {
                return;
            }
            state.measuring = position.is_none();
            if state.marked {
                return;
            }
            let Some(position) = position else {
                return;
            };
            let cell = format!("{:?}", cell.cell());
            match &state.first {
                None => state.first = Some((cell, position)),
                Some((first, before)) if *first == cell => {
                    let before = *before;
                    if state.pass.is_none() {
                        // The assignments counted so far, less those of this pass.
                        let pass = position - before;
                        state.pass = Some(pass);
                        state.lie = None;
                        if let Some(sites) = &mut state.sites {
                            sites.truncate(pass);
                        }
                    }
                    state.count = before + 1;
                }
                Some(_) => {}
            }
        })
    }

    fn tell(lie: Lie) {
        SYNTHESIS.with_borrow_mut(|state| state.lie = Some(lie));
    }

    /// Flip the lowest bit. The result is another value in every range of the form
    /// [0, 2^k) that holds the first, so a range check alone accepts it.
    fn replacement(value: pallas::Base) -> pallas::Base {
        if value.is_odd().into() {
            value - pallas::Base::ONE
        } else {
            value + pallas::Base::ONE
        }
    }

    pub(super) fn point(site: &'static str, value: Value<pallas::Affine>) -> Value<pallas::Affine> {
        let position = passed_on(site);
        value.map(|honest| {
            if !replaces(position) {
                return honest;
            }
            tell(Lie::Gadget);
            (pallas::Point::from(honest) + pallas::Point::generator()).to_affine()
        })
    }

    pub(super) fn limbs<const N: usize>(
        site: &'static str,
        limbs: Value<[u64; N]>,
    ) -> Value<[u64; N]> {
        let positions: [_; N] = std::array::from_fn(|_| passed_on(site));
        limbs.map(|mut limbs| {
            for (limb, position) in limbs.iter_mut().zip(positions) {
                if replaces(position) {
                    tell(Lie::Gadget);
                    *limb ^= 1;
                }
            }
            limbs
        })
    }

    pub(super) fn witness<V, A, AR>(
        region: &mut Region<'_, pallas::Base>,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        mut to: V,
    ) -> Result<Cell, Error>
    where
        V: FnMut() -> Value<pallas::Base>,
        A: Fn() -> AR,
        AR: CellAnnotation,
    {
        let mut position = None;
        let cell = region.assign_advice(&annotation, column, offset, || {
            // A layouter asks for the value once, when it assigns the cell or collects
            // what its region requests, and not at all when it measures the region.
            position = count(|| annotation().as_str().to_owned());
            to().map(|honest| {
                if !replaces(position) {
                    return honest;
                }
                let told = replacement(honest);
                tell(Lie::Cell {
                    column,
                    offset,
                    honest,
                    told,
                });
                told
            })
        })?;
        assigned(&cell, position);
        Ok(cell)
    }
}

/// The lies that [`sweep`] tells about each site, at most.
#[cfg(all(test, feature = "test-dependencies"))]
pub(crate) const LIES_PER_SITE: usize = 24;

/// Each site of a circuit, and whether the constraints accepted a lie about it.
#[cfg(all(test, feature = "test-dependencies"))]
pub(crate) type Sweep = std::collections::BTreeMap<std::string::String, bool>;

/// The sweep that a test expects, from each site and whether a lie about it is accepted.
#[cfg(all(test, feature = "test-dependencies"))]
pub(crate) fn expected(sites: &[(&str, bool)]) -> Sweep {
    use std::string::ToString;
    sites
        .iter()
        .map(|&(site, accepted)| (site.to_string(), accepted))
        .collect()
}

/// Lie about assignments of every site of a circuit, and return each site with
/// whether the constraints accepted a lie about it.
///
/// A site is the set of assignments that share an annotation. The lies replace the
/// first and the last assignment of each site, and others between them that follow
/// no period of a gadget's rows, up to `lies_per_site`. A lie that leaves the
/// witness generator unable to continue counts as rejected: no prover who follows
/// the rules from the lie can complete the witness.
///
/// A circuit under this test should expose nothing, so that a lie about one of its
/// private inputs is accepted, and a lie about a computed value can only be rejected
/// by a constraint, never by a public input that no longer follows it.
#[cfg(all(test, feature = "test-dependencies"))]
pub(crate) fn sweep<C: halo2_proofs::plonk::Circuit<pallas::Base> + Sync>(
    row_log: u32,
    circuit: &C,
    instances: &[std::vec::Vec<pallas::Base>],
    lies_per_site: usize,
) -> Sweep {
    use halo2_proofs::dev::MockProver;
    use std::{
        collections::{BTreeMap, BTreeSet},
        string::ToString,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Mutex,
        },
        vec::Vec,
    };

    let circuit = &Passes::new(circuit);
    let run = || MockProver::run(row_log, circuit, instances.to_vec());
    let (honest, sites) = sites(run);
    honest.unwrap().assert_satisfied();

    let mut assignments = BTreeMap::<&str, Vec<usize>>::new();
    for (assignment, site) in sites.iter().enumerate() {
        assignments.entry(site).or_default().push(assignment);
    }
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
    let accepted = Mutex::new(BTreeSet::new());
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(&(site, assignment)) = lies.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let (prover, lie) = lie(assignment, run);
                    assert!(lie.is_some(), "{site} was not assigned");
                    if prover.is_ok_and(|prover| prover.verify().is_ok()) {
                        accepted.lock().unwrap().insert(site.to_string());
                    }
                }
            });
        }
    });
    let accepted = accepted.into_inner().unwrap();
    assignments
        .into_keys()
        .map(|site| (site.to_string(), accepted.contains(site)))
        .collect()
}

#[cfg(all(test, feature = "test-dependencies"))]
mod tests {
    use halo2_proofs::{
        circuit::{Layouter, SimpleFloorPlanner},
        dev::MockProver,
        plonk::{Circuit, ConstraintSystem, Selector},
        poly::Rotation,
    };

    use super::*;

    /// A gate that doubles a private input, if the gadget enables its selector.
    struct Doubling {
        enabled: bool,
    }

    const DOUBLING: Doubling = Doubling { enabled: true };

    impl Circuit<pallas::Base> for Doubling {
        type Config = (Column<Advice>, Column<Advice>, Selector);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Doubling {
                enabled: self.enabled,
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let (input, double, selector) =
                (meta.advice_column(), meta.advice_column(), meta.selector());
            meta.create_gate("double", |meta| {
                let q = meta.query_selector(selector);
                let input = meta.query_advice(input, Rotation::cur());
                let double = meta.query_advice(double, Rotation::cur());
                [q * (input * pallas::Base::from(2) - double)]
            });
            (input, double, selector)
        }

        fn synthesize(
            &self,
            (input, double, selector): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "doubling",
                |mut region| {
                    if self.enabled {
                        selector.enable(&mut region, 0)?;
                    }
                    let three = Value::known(pallas::Base::from(3));
                    let input = region.witness(|| "input", input, 0, || three)?;
                    let twice = input.value().map(|value| value.double());
                    region.witness(|| "double", double, 0, || twice)
                },
            )?;
            Ok(())
        }
    }

    #[test]
    fn unrelated_assignments_do_not_shift_the_target() {
        let assign = || limbs("pair", Value::known([42, 60]));
        let (_, sites) = sites(assign);
        assert_eq!(sites, ["pair", "pair"]);

        let _ = limbs("unrelated", Value::known([0]));
        let (pair, lie) = lie(1, assign);
        assert!(matches!(lie, Some(Lie::Gadget)));
        pair.assert_if_known(|pair| *pair == [42, 61]);
    }

    #[test]
    fn a_lie_changes_one_assignment() {
        let row_log = 4;
        let (prover, sites) = sites(|| MockProver::run(row_log, &DOUBLING, vec![]).unwrap());
        assert_eq!(sites, ["input", "double"]);
        assert_eq!(prover.verify(), Ok(()));

        let (prover, lie) = lie(1, || MockProver::run(row_log, &DOUBLING, vec![]).unwrap());
        assert!(matches!(lie, Some(Lie::Cell { offset: 0, .. })));
        assert!(prover.verify().is_err());
    }

    /// The sweep finds a gadget that does not enable its selector. A check of the
    /// honest witness does not, because that witness still satisfies the circuit.
    #[test]
    fn the_sweep_finds_a_selector_that_is_not_enabled() {
        let sweep = |enabled| sweep(4, &Doubling { enabled }, &[], 1);
        // The input is private and nothing is exposed, so a lie about it is accepted.
        assert_eq!(sweep(true), expected(&[("double", false), ("input", true)]));
        assert_eq!(sweep(false), expected(&[("double", true), ("input", true)]));
    }
}
