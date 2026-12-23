use pasta_curves::Fp;

use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    dev::{FailureLocation, MockProver, VerifyFailure},
    plonk::{Advice, Any, Assignment, Circuit, Column, ConstraintSystem, Error},
};

/// Assigns the first two rows of an advice column in one region.
struct TwoCells;

impl Circuit<Fp> for TwoCells {
    type Config = Column<Advice>;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        meta.enable_equality(advice);
        advice
    }

    fn synthesize(
        &self,
        advice: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "two cells",
            |mut region| {
                for offset in 0..2 {
                    region.assign_advice(|| "one", advice, offset, || Value::known(Fp::one()))?;
                }
                Ok(())
            },
        )
    }
}

/// Replays the backend event of an equality constraint between two rows of the
/// advice column.
fn verify_copy(left: usize, right: usize) -> Result<(), Vec<VerifyFailure>> {
    let mut prover = MockProver::run(4, &TwoCells, vec![]).unwrap();
    let advice = Column::new(0, Any::Advice);
    prover.copy(advice, left, advice, right).unwrap();
    prover.verify()
}

fn unassigned(row: usize) -> VerifyFailure {
    VerifyFailure::EqualityOnUnassignedCell {
        column: (Any::Advice, 0).into(),
        location: FailureLocation::OutsideRegion { row },
    }
}

#[test]
fn an_equality_on_assigned_cells_is_accepted() {
    assert_eq!(verify_copy(0, 1), Ok(()));
}

#[test]
fn an_equality_on_a_cell_that_was_never_assigned_is_reported() {
    // The assigned cell has a value, and the other has none to compare it with.
    assert_eq!(verify_copy(0, 5), Err(vec![unassigned(5)]));
    // Neither cell has a value, so the two would otherwise compare as equal.
    assert_eq!(verify_copy(5, 6), Err(vec![unassigned(5), unassigned(6)]));
}
