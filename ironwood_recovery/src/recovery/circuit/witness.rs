//! Witness assignment that a test can replace.
//!
//! The gadgets of this circuit assign what they compute with
//! [`Witness::witness`] and read their operands back from assigned cells. A
//! point or a limb that `halo2_gadgets` witnesses for them passes through
//! [`point`] or [`limbs`]. A test can replace the value of one such
//! assignment. The witness generator then computes every later value from
//! the replacement, as a prover would who lies about one value and follows
//! the rules from there. `rigidity` checks where the relation rejects each
//! such lie.

use std::cell::RefCell;

use super::{Cell, Fp};
use ff::{Field, PrimeField};
use group::{Curve, Group};
use halo2_proofs::{
    circuit::{Region, Value},
    dev::plonk_fixture::advice_column_index,
    plonk::{Advice, Column, Error},
};
use pasta_curves::pallas;

/// What a test replaced.
#[derive(Clone, Copy, Debug)]
pub(super) enum Lie {
    /// One cell: its column, its row within its region, the value that the
    /// witness generator computed and the value assigned in its place.
    Cell {
        column: usize,
        offset: usize,
        honest: Fp,
        told: Fp,
    },
    /// A point or a limb, in whichever cells `halo2_gadgets` went on to
    /// witness it.
    Gadget,
}

/// The assignments of the synthesis that runs on this thread.
#[derive(Default)]
struct Synthesis {
    /// The number of assignments so far.
    count: usize,
    /// The annotation of each one, when a test asks for them.
    sites: Option<Vec<String>>,
    /// The assignment to replace, and the replacement once it is made.
    target: Option<usize>,
    lie: Option<Lie>,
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

/// Run a synthesis and return the annotation of each assignment that it
/// makes through [`Witness::witness`], [`point`] or [`limbs`], in order.
pub(super) fn sites<T>(synthesis: impl FnOnce() -> T) -> (T, Vec<String>) {
    let _reset = Reset;
    SYNTHESIS.with_borrow_mut(|state| state.sites = Some(Vec::new()));
    let result = synthesis();
    let sites = SYNTHESIS.with_borrow_mut(|state| state.sites.take());
    (result, sites.unwrap())
}

/// Run a synthesis with the value of one assignment replaced, counting the
/// assignments in the order of [`sites`].
pub(super) fn lie<T>(assignment: usize, synthesis: impl FnOnce() -> T) -> (T, Option<Lie>) {
    let _reset = Reset;
    SYNTHESIS.with_borrow_mut(|state| state.target = Some(assignment));
    let result = synthesis();
    (result, SYNTHESIS.with_borrow_mut(|state| state.lie.take()))
}

/// Count an assignment of this synthesis, and return whether it is the one
/// to replace.
fn replaces(site: impl FnOnce() -> String) -> bool {
    SYNTHESIS.with_borrow_mut(|state| {
        let assignment = state.count;
        state.count += 1;
        if let Some(sites) = &mut state.sites {
            sites.push(site());
        }
        state.target == Some(assignment)
    })
}

fn tell(lie: Lie) {
    SYNTHESIS.with_borrow_mut(|state| state.lie = Some(lie));
}

/// Flip the lowest bit. The result is another value in every range of the
/// form [0, 2^k) that holds the first, so a range check alone accepts it.
fn replacement(value: Fp) -> Fp {
    if value.is_odd().into() {
        value - Fp::ONE
    } else {
        value + Fp::ONE
    }
}

/// Pass on a point that a gadget is about to witness. It counts as one
/// assignment, and its replacement is another point of the curve, so the
/// curve equation alone accepts it.
pub(super) fn point(site: &'static str, value: Value<pallas::Affine>) -> Value<pallas::Affine> {
    value.map(|honest| {
        if !replaces(|| site.into()) {
            return honest;
        }
        tell(Lie::Gadget);
        (pallas::Point::from(honest) + pallas::Point::generator()).to_affine()
    })
}

/// Pass on the limbs that a range check is about to witness. Each counts as
/// one assignment, and its replacement has the same number of bits.
pub(super) fn limbs<const N: usize>(site: &'static str, limbs: Value<[u64; N]>) -> Value<[u64; N]> {
    limbs.map(|mut limbs| {
        for limb in &mut limbs {
            if replaces(|| site.into()) {
                tell(Lie::Gadget);
                *limb ^= 1;
            }
        }
        limbs
    })
}

pub(super) trait Witness {
    /// Assign a private input, or a value computed from assigned cells.
    fn witness<V, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        to: V,
    ) -> Result<Cell, Error>
    where
        V: FnMut() -> Value<Fp>,
        A: Fn() -> AR,
        AR: Into<String>;
}

impl Witness for Region<'_, Fp> {
    fn witness<V, A, AR>(
        &mut self,
        annotation: A,
        column: Column<Advice>,
        offset: usize,
        mut to: V,
    ) -> Result<Cell, Error>
    where
        V: FnMut() -> Value<Fp>,
        A: Fn() -> AR,
        AR: Into<String>,
    {
        self.assign_advice(&annotation, column, offset, || {
            // A layouter asks for the value once, when it assigns the cell.
            to().map(|honest| {
                if !replaces(|| annotation().into()) {
                    return honest;
                }
                let told = replacement(honest);
                tell(Lie::Cell {
                    column: advice_column_index(column),
                    offset,
                    honest,
                    told,
                });
                told
            })
        })
    }
}
