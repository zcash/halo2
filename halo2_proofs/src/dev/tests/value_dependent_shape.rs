use alloc::borrow::ToOwned;
use alloc::vec::Vec;
use std::marker::PhantomData;

use ff::Field;
use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{metadata, FailureLocation, MockProver, VerifyFailure},
    plonk::{Advice, Any, Circuit, Column, ConstraintSystem, Error, Fixed, FloorPlanner, Selector},
};

/// What the second region does once it sees that the value of its own fixed cell
/// has been computed.
#[derive(Clone, Copy, Debug)]
enum Write {
    Nothing,
    /// Assigns the cell where the floor planner places the constant of the first
    /// region.
    Fixed,
    /// Assigns the advice cell of the first region.
    Advice,
    Selector,
    /// Assigns the row after the one that it always assigns.
    Row,
}

struct Writes<P> {
    write: Write,
    /// The constant that the first region constrains its advice cell, a one, to equal.
    constant: Fp,
    planner: PhantomData<P>,
}

impl<P> Writes<P> {
    fn new(write: Write, constant: Fp) -> Self {
        Self {
            write,
            constant,
            planner: PhantomData,
        }
    }
}

impl<P: FloorPlanner> Circuit<Fp> for Writes<P> {
    type Config = (Column<Advice>, Column<Fixed>, Column<Fixed>, Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self::new(self.write, self.constant)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let constants = meta.fixed_column();
        meta.enable_equality(advice);
        meta.enable_constant(constants);
        (advice, constants, meta.fixed_column(), meta.selector())
    }

    fn synthesize(
        &self,
        (advice, constants, fixed, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "first",
            |mut region| {
                let one = region.assign_advice(|| "one", advice, 0, || Value::known(Fp::ONE))?;
                // The second row leaves the constants column free at the first row
                // under either floor planner.
                region.assign_advice(|| "last row", advice, 1, || Value::known(Fp::ONE))?;
                region.constrain_constant(one.cell(), self.constant)
            },
        )?;
        layouter.assign_region(
            || "second",
            |mut region| {
                let switch =
                    region.assign_fixed(|| "switch", fixed, 0, || Value::known(Fp::ONE))?;
                let mut computed = false;
                switch.value().map(|_| computed = true);
                if !computed {
                    return Ok(());
                }
                match self.write {
                    Write::Nothing => (),
                    Write::Fixed => {
                        region.assign_fixed(|| "late", constants, 0, || Value::known(Fp::ONE))?;
                    }
                    Write::Advice => {
                        region.assign_advice(|| "late", advice, 0, || Value::known(Fp::ONE))?;
                    }
                    Write::Selector => selector.enable(&mut region, 0)?,
                    Write::Row => {
                        region.assign_fixed(|| "late", fixed, 1, || Value::known(Fp::ONE))?;
                    }
                }
                Ok(())
            },
        )
    }
}

/// The failure for the second region, which sees the value of its fixed cell only
/// when values are computed.
fn depends_on_values(
    cells: Vec<(metadata::Column, usize)>,
    selectors: Vec<(usize, usize)>,
) -> Vec<VerifyFailure> {
    vec![VerifyFailure::RegionShapeMismatch {
        region_index: 1,
        without_witnesses: Some("second".to_owned()),
        with_witnesses: Some("second".to_owned()),
        only_without_cells: vec![],
        only_with_cells: cells,
        only_without_reads: vec![],
        only_with_reads: vec![],
        only_without_selectors: vec![],
        only_with_selectors: selectors,
    }]
}

fn late_fixed_write_failures() -> Vec<VerifyFailure> {
    let constants = Column::new(0, Any::Fixed);
    let mut failures = depends_on_values(vec![(constants.into(), 0)], vec![]);
    failures.push(VerifyFailure::CellAssignedInMultipleRegions {
        first_region: metadata::CellOwner::OutsideRegion,
        other_region: (1, "second").into(),
        column: constants,
        row: 0,
    });
    failures
}

fn check_writes<P: FloorPlanner>() {
    let verify = |write, constant| {
        MockProver::run(4, &Writes::<P>::new(write, constant), vec![])
            .unwrap()
            .verify()
    };
    let advice = Column::new(0, Any::Advice);

    assert_eq!(verify(Write::Nothing, Fp::ONE), Ok(()));

    // Both floor planners measured the second region as one cell of another fixed
    // column, and so placed the constant of the first region where it then writes.
    assert_eq!(
        verify(Write::Fixed, Fp::ONE),
        Err(late_fixed_write_failures())
    );

    // The second region was measured without the advice column, and so was placed
    // on the rows of the first.
    let mut expected = depends_on_values(vec![(advice.into(), 0)], vec![]);
    expected.push(VerifyFailure::CellAssignedInMultipleRegions {
        first_region: (0, "first").into(),
        other_region: (1, "second").into(),
        column: advice,
        row: 0,
    });
    assert_eq!(verify(Write::Advice, Fp::ONE), Err(expected));

    assert_eq!(
        verify(Write::Selector, Fp::ONE),
        Err(depends_on_values(vec![], vec![(0, 0)]))
    );
    assert_eq!(
        verify(Write::Row, Fp::ONE),
        Err(depends_on_values(vec![((Any::Fixed, 1).into(), 1)], vec![]))
    );
}

#[test]
fn a_region_may_not_request_more_once_its_values_are_computed() {
    check_writes::<SimpleFloorPlanner>();
    check_writes::<V1>();
}

#[test]
fn a_late_fixed_write_cannot_replace_an_unsatisfied_constant() {
    let verify = |write| {
        MockProver::run(
            4,
            &Writes::<SimpleFloorPlanner>::new(write, Fp::ZERO),
            vec![],
        )
        .unwrap()
        .verify()
    };
    // The advice cell is one, and the constant that it must equal is zero.
    assert_eq!(
        verify(Write::Nothing),
        Err(vec![
            VerifyFailure::Permutation {
                column: (Any::Advice, 0).into(),
                location: FailureLocation::InRegion {
                    region: (0, "first").into(),
                    offset: 0,
                },
            },
            VerifyFailure::Permutation {
                column: (Any::Fixed, 0).into(),
                location: FailureLocation::OutsideRegion { row: 0 },
            },
        ])
    );
    // The simple floor planner assigns the constant before the second region, whose
    // late write replaces the zero with a one. The equality then holds, and these
    // failures are all that is left to report.
    assert_eq!(verify(Write::Fixed), Err(late_fixed_write_failures()));
}

/// A region that is requested only when the value of an earlier fixed cell has been
/// computed.
struct LateRegion;

impl Circuit<Fp> for LateRegion {
    type Config = Column<Fixed>;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        meta.fixed_column()
    }

    fn synthesize(
        &self,
        fixed: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let switch = layouter.assign_region(
            || "switch",
            |mut region| region.assign_fixed(|| "switch", fixed, 0, || Value::known(Fp::ONE)),
        )?;
        let mut computed = false;
        switch.value().map(|_| computed = true);
        if computed {
            layouter.assign_region(
                || "late",
                |mut region| {
                    region.assign_fixed(|| "late", fixed, 0, || Value::known(Fp::ONE))?;
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

#[test]
fn a_region_may_not_be_requested_only_once_values_are_computed() {
    let fixed: metadata::Column = (Any::Fixed, 0).into();
    assert_eq!(
        MockProver::run(4, &LateRegion, vec![]).unwrap().verify(),
        Err(vec![VerifyFailure::RegionShapeMismatch {
            region_index: 1,
            without_witnesses: None,
            with_witnesses: Some("late".to_owned()),
            only_without_cells: vec![],
            only_with_cells: vec![(fixed, 0)],
            only_without_reads: vec![],
            only_with_reads: vec![],
            only_without_selectors: vec![],
            only_with_selectors: vec![],
        }])
    );
}
