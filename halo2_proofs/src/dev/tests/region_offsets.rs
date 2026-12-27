use std::marker::PhantomData;

use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{MockProver, VerifyFailure},
    plonk::{
        Any, Circuit, Column, ConstraintSystem, Error, Expression, Fixed, FloorPlanner, Selector,
    },
};

/// The first region assigns offset 2 of a fixed column. The second assigns the
/// offset given, and enables there a gate that its value satisfies.
struct Offset<P>(usize, PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for Offset<P> {
    type Config = (Column<Fixed>, Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(self.0, PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let fixed = meta.fixed_column();
        let selector = meta.selector();
        meta.create_gate("gate", |cells| {
            vec![
                cells.query_selector(selector)
                    * (cells.query_fixed(fixed) - Expression::Constant(Fp::from(7))),
            ]
        });
        (fixed, selector)
    }

    fn synthesize(
        &self,
        (fixed, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "first",
            |mut region| {
                region
                    .assign_fixed(|| "cell", fixed, 2, || Value::known(Fp::from(1)))
                    .map(|_| ())
            },
        )?;
        layouter.assign_region(
            || "second",
            |mut region| {
                region.assign_fixed(|| "cell", fixed, self.0, || Value::known(Fp::from(7)))?;
                selector.enable(&mut region, self.0)
            },
        )
    }
}

fn run<P: FloorPlanner>(offset: usize) -> Result<MockProver<Fp>, Error> {
    MockProver::run(4, &Offset::<P>(offset, PhantomData), vec![])
}

fn out_of_range(offset: usize) -> VerifyFailure {
    VerifyFailure::RegionOffsetOutOfRange {
        region: (1, "second").into(),
        offset,
    }
}

#[test]
fn an_offset_within_the_circuit_is_accepted() {
    assert_eq!(run::<SimpleFloorPlanner>(1).unwrap().verify(), Ok(()));
    assert_eq!(run::<V1>(1).unwrap().verify(), Ok(()));
}

#[test]
fn an_offset_that_wraps_to_a_row_of_the_circuit_is_reported() {
    // `SimpleFloorPlanner` starts the second region at row 3, and adds the offset
    // without noticing that the sum overflows, which places the cell and its
    // selector in row 1, within the first region.
    let offset = usize::MAX - 1;
    assert_eq!(
        run::<SimpleFloorPlanner>(offset).unwrap().verify(),
        Err(vec![out_of_range(offset)])
    );

    // Here the sum is row 2, which the first region assigned.
    assert_eq!(
        run::<SimpleFloorPlanner>(usize::MAX).unwrap().verify(),
        Err(vec![
            out_of_range(usize::MAX),
            VerifyFailure::RegionFootprintsOverlap {
                first_region: (0, "first").into(),
                other_region: (1, "second").into(),
                column: Column::new(0, Any::Fixed).into(),
                row: 2,
            },
        ])
    );
}

#[test]
fn an_offset_that_no_floor_planner_can_place_fails_synthesis() {
    for offset in [1 << 31, usize::MAX - 4] {
        assert!(matches!(
            run::<SimpleFloorPlanner>(offset),
            Err(Error::NotEnoughRowsAvailable { current_k: 4 })
        ));
    }
    for offset in [1 << 31, usize::MAX - 1, usize::MAX] {
        assert!(matches!(
            run::<V1>(offset),
            Err(Error::NotEnoughRowsAvailable { current_k: 4 })
        ));
    }
}
