use std::marker::PhantomData;

use ff::Field;
use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{MockProver, VerifyFailure},
    plonk::{Advice, Any, Circuit, Column, ConstraintSystem, Error, FloorPlanner},
};

#[derive(Clone, Copy)]
enum Failure {
    /// The region's closure succeeds.
    None,
    /// The circuit returns the error of the region's closure.
    Returned,
    /// The circuit drops the error, and assigns another region.
    Dropped,
    /// The circuit drops the error of its last region.
    DroppedAtEnd,
}

struct Abandoning<P>(Failure, PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for Abandoning<P> {
    type Config = Column<Advice>;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(self.0, PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        meta.advice_column()
    }

    fn synthesize(
        &self,
        advice: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let first = layouter.assign_region(
            || "first",
            |mut region| {
                let cell = region.assign_advice(|| "cell", advice, 0, || Value::known(Fp::ONE))?;
                if matches!(self.0, Failure::None) {
                    return Ok(());
                }
                // The column is not equality-enabled. Only a backend that records
                // copies returns this error, after the floor planner has entered the
                // region to assign it.
                region.constrain_equal(cell.cell(), cell.cell())
            },
        );
        match self.0 {
            Failure::None | Failure::Returned => first?,
            Failure::Dropped => (),
            Failure::DroppedAtEnd => return Ok(()),
        }
        layouter.assign_region(
            || "second",
            |mut region| {
                region.assign_advice(|| "cell", advice, 0, || Value::known(Fp::ONE))?;
                Ok(())
            },
        )
    }
}

fn check_abandoned_regions<P: FloorPlanner>() {
    let run = |failure| MockProver::run(4, &Abandoning::<P>(failure, PhantomData), vec![]);

    assert_eq!(run(Failure::None).unwrap().verify(), Ok(()));
    // A circuit that returns the error cannot be synthesized.
    assert!(matches!(
        run(Failure::Returned),
        Err(Error::ColumnNotInPermutation(column)) if column == Column::new(0, Any::Advice)
    ));
    for failure in [Failure::Dropped, Failure::DroppedAtEnd] {
        assert_eq!(
            run(failure).unwrap().verify(),
            Err(vec![VerifyFailure::RegionAbandoned {
                region: (0, "first").into(),
            }])
        );
    }
}

#[test]
fn a_region_whose_error_the_circuit_drops_is_reported() {
    check_abandoned_regions::<SimpleFloorPlanner>();
    check_abandoned_regions::<V1>();
}
