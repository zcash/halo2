use std::marker::PhantomData;

use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{placement::Placement, MockProver, VerifyFailure},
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

/// Two regions of one name that each assign the same fixed cell, requested in two
/// namespaces, or with `SAME_NAMESPACE` in one.
struct Repeated<P, const SAME_NAMESPACE: bool>(PhantomData<P>);

impl<P: FloorPlanner, const SAME_NAMESPACE: bool> Circuit<Fp> for Repeated<P, SAME_NAMESPACE> {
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
        for namespace in ["first", "second"] {
            let namespace = if SAME_NAMESPACE { "first" } else { namespace };
            layouter.namespace(|| namespace).assign_region(
                || "repeated",
                |mut region| {
                    region.assign_fixed(|| "one", fixed, 0, || Value::known(Fp::one()))?;
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

fn placements<P: FloorPlanner, const SAME_NAMESPACE: bool>() -> Vec<Option<(usize, usize)>> {
    let prover = MockProver::run(4, &Repeated::<P, SAME_NAMESPACE>(PhantomData), vec![]).unwrap();
    assert_eq!(prover.verify(), Ok(()));
    prover
        .region_placements
        .iter()
        .map(|placement| match placement {
            Placement::Placed(placed) => Some((placed.region, placed.origin)),
            Placement::Unidentified | Placement::Absent => None,
        })
        .collect()
}

#[test]
fn regions_of_one_signature_are_identified_by_their_namespaces() {
    assert_eq!(
        placements::<SimpleFloorPlanner, false>(),
        vec![Some((0, 0)), Some((1, 1))]
    );
    assert_eq!(placements::<V1, false>().iter().flatten().count(), 2);
    // Nothing tells the regions apart where they were requested in one namespace.
    assert_eq!(placements::<SimpleFloorPlanner, true>(), vec![None; 2]);
    assert_eq!(placements::<V1, true>(), vec![None; 2]);
}
