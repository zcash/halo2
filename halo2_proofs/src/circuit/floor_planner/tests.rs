use std::marker::PhantomData;

use ff::Field;
use pasta_curves::{EqAffine, Fp};

use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    dev::MockProver,
    plonk::{
        keygen_vk, Advice, Circuit, Column, ConstraintSystem, Error, Fixed, FloorPlanner, Selector,
    },
    poly::commitment::Params,
};

use super::V1;

#[derive(Clone, Copy)]
enum Write {
    LateFixed,
    LateAdvice,
    LateSelector,
    LateRow,
    Duplicate,
    Overflow,
    Wrap,
}

struct Writes<P>(Write, PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for Writes<P> {
    type Config = (Column<Advice>, Column<Fixed>, Column<Fixed>, Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(self.0, PhantomData)
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        let a = cs.advice_column();
        let f = cs.fixed_column();
        cs.enable_equality(a);
        cs.enable_constant(f);
        (a, f, cs.fixed_column(), cs.selector())
    }

    fn synthesize(
        &self,
        (a, f, z, s): Self::Config,
        mut l: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        l.assign_region(
            || "contradiction",
            |mut r| {
                let c = r.assign_advice(|| "one", a, 0, || Value::known(Fp::ONE))?;
                r.constrain_constant(c.cell(), Fp::ZERO)?;
                r.constrain_constant(c.cell(), Fp::ONE)
            },
        )?;
        l.assign_region(
            || "later region",
            |mut r| {
                // Measurement sees an unknown switch. Key generation sees a one.
                let switch = r.assign_fixed(|| "switch", z, 0, || Value::known(Fp::ONE))?;
                let mut known = false;
                switch.value().map(|_| known = true);
                let (column, offset) = match self.0 {
                    // The simple planner previously overwrote the zero in f[0].
                    Write::LateFixed if known => (f, 0),
                    Write::LateRow if known => (z, 1),
                    Write::LateSelector if known => return s.enable(&mut r, 0),
                    Write::LateAdvice if known => {
                        r.assign_advice(|| "extra", a, 0, || Value::known(Fp::ZERO))?;
                        return Ok(());
                    }
                    Write::Duplicate => (z, 0),
                    Write::Overflow => (f, usize::MAX),
                    Write::Wrap => (f, usize::MAX - 1),
                    _ => return Ok(()),
                };
                r.assign_fixed(|| "later", column, offset, || Value::known(Fp::ONE))?;
                Ok(())
            },
        )
    }
}

fn check_planner<P: FloorPlanner>() {
    let params = Params::<EqAffine>::new(4);
    for kind in [
        Write::LateFixed,
        Write::LateAdvice,
        Write::LateSelector,
        Write::LateRow,
        Write::Duplicate,
        Write::Overflow,
        Write::Wrap,
    ] {
        let circuit = Writes::<P>(kind, PhantomData);
        for error in [
            keygen_vk(&params, &circuit).unwrap_err(),
            MockProver::run(4, &circuit, vec![]).unwrap_err(),
        ] {
            match kind {
                Write::Duplicate => {
                    assert!(matches!(error, Error::FixedCellAlreadyAssigned { .. }))
                }
                Write::Overflow | Write::Wrap => assert!(matches!(
                    error,
                    Error::BoundsFailure | Error::NotEnoughRowsAvailable { .. }
                )),
                _ => assert!(matches!(error, Error::RegionShapeMismatch)),
            }
        }
    }
}

#[test]
fn assignments_must_fit_measured_regions() {
    check_planner::<SimpleFloorPlanner>();
    check_planner::<V1>();
}

#[test]
fn v1_visits_every_measured_region_exactly_once() {
    struct Regions(usize);

    impl Circuit<Fp> for Regions {
        type Config = ();
        type FloorPlanner = V1;

        fn without_witnesses(&self) -> Self {
            Self(1)
        }

        fn configure(_: &mut ConstraintSystem<Fp>) {}

        fn synthesize(&self, _: (), mut l: impl Layouter<Fp>) -> Result<(), Error> {
            for _ in 0..self.0 {
                l.assign_region(|| "empty", |_| Ok(()))?;
            }
            Ok(())
        }
    }

    for count in [0, 2] {
        assert!(matches!(
            MockProver::run(4, &Regions(count), vec![]),
            Err(Error::RegionShapeMismatch)
        ));
    }
    MockProver::run(4, &Regions(1), vec![]).unwrap();
}
