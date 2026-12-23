use std::marker::PhantomData;

use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{MockProver, VerifyFailure},
    plonk::{Assignment, Circuit, Column, ConstraintSystem, Error, Fixed, FloorPlanner},
};

/// A floor planner that places nothing.
struct PlacesNothing;

impl FloorPlanner for PlacesNothing {
    fn synthesize<F: ff::Field, CS: Assignment<F>, C: Circuit<F>>(
        _: &mut CS,
        _: &C,
        _: C::Config,
        _: Vec<Column<Fixed>>,
    ) -> Result<(), Error> {
        Ok(())
    }
}

/// A region that assigns nothing, and then a region that assigns one fixed cell.
struct TwoRegions<P>(PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for TwoRegions<P> {
    type Config = Column<Fixed>;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        meta.fixed_column()
    }

    fn synthesize(
        &self,
        fixed: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(|| "empty", |_| Ok(()))?;
        layouter.assign_region(
            || "one cell",
            |mut region| {
                region.assign_fixed(|| "one", fixed, 0, || Value::known(Fp::one()))?;
                Ok(())
            },
        )
    }
}

fn verify<P: FloorPlanner>() -> Result<(), Vec<VerifyFailure>> {
    MockProver::run(4, &TwoRegions::<P>(PhantomData), vec![])
        .unwrap()
        .verify()
}

#[test]
fn a_region_that_the_floor_planner_does_not_place_is_reported() {
    // The region that assigns nothing has nothing to be placed.
    assert_eq!(
        verify::<PlacesNothing>(),
        Err(vec![VerifyFailure::RegionNotPlaced {
            region: (1, "one cell").into(),
        }])
    );
}

#[test]
fn a_region_that_the_floor_planner_places_is_not_reported() {
    assert_eq!(verify::<SimpleFloorPlanner>(), Ok(()));
    assert_eq!(verify::<V1>(), Ok(()));
}
