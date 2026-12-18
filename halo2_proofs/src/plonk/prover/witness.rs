use ff::Field;
use std::ops::RangeTo;

use super::super::{
    circuit::{Advice, Any, Assignment, Circuit, Column, Fixed, FloorPlanner, Instance, Selector},
    Error,
};
use crate::{circuit::Value, plonk::Assigned};

pub(in crate::plonk) fn synthesize_advice_columns<'a, F, ConcreteCircuit>(
    k: u32,
    circuit: &ConcreteCircuit,
    instances: &'a [&'a [F]],
    config: ConcreteCircuit::Config,
    constants: Vec<Column<Fixed>>,
    num_advice_columns: usize,
    unusable_rows_start: usize,
) -> Result<Vec<Vec<Assigned<F>>>, Error>
where
    F: Field,
    ConcreteCircuit: Circuit<F>,
{
    let rows = 1usize.checked_shl(k).ok_or(Error::BoundsFailure)?;
    let mut witness = WitnessCollection {
        k,
        advice: vec![vec![Assigned::Zero; rows]; num_advice_columns],
        instances,
        // The prover will not be allowed to assign values to advice
        // cells that exist within inactive rows, which include some
        // number of blinding factors and an extra row for use in the
        // permutation argument.
        usable_rows: ..unusable_rows_start,
        _marker: std::marker::PhantomData,
    };

    // Synthesize the circuit to obtain the witness and other information.
    ConcreteCircuit::FloorPlanner::synthesize(&mut witness, circuit, config, constants)?;

    Ok(witness.advice)
}

pub(super) struct WitnessCollection<'a, F: Field> {
    pub(super) k: u32,
    pub(super) advice: Vec<Vec<Assigned<F>>>,
    pub(super) instances: &'a [&'a [F]],
    pub(super) usable_rows: RangeTo<usize>,
    pub(super) _marker: std::marker::PhantomData<F>,
}

impl<'a, F: Field> Assignment<F> for WitnessCollection<'a, F> {
    fn enter_region<NR, N>(&mut self, _: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        // Do nothing; we don't care about regions in this context.
    }

    fn exit_region(&mut self) {
        // Do nothing; we don't care about regions in this context.
    }

    fn enable_selector<A, AR>(&mut self, _: A, _: &Selector, _: usize) -> Result<(), Error>
    where
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        // We only care about advice columns here

        Ok(())
    }

    fn query_instance(&self, column: Column<Instance>, row: usize) -> Result<Value<F>, Error> {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        let column = self
            .instances
            .get(column.index())
            .ok_or(Error::BoundsFailure)?;
        // The verifier and MockProver zero-pad each supplied instance column.
        Ok(Value::known(column.get(row).copied().unwrap_or(F::ZERO)))
    }

    fn assign_advice<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Advice>,
        row: usize,
        to: V,
        _: crate::circuit::Cell,
        _: Option<crate::circuit::Cell>,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        *self
            .advice
            .get_mut(column.index())
            .and_then(|v| v.get_mut(row))
            .ok_or(Error::BoundsFailure)? = to().into_field().assign()?;

        Ok(())
    }

    fn assign_fixed<V, VR, A, AR>(
        &mut self,
        _: A,
        _: Column<Fixed>,
        _: usize,
        _: V,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        // We only care about advice columns here

        Ok(())
    }

    fn copy(&mut self, _: Column<Any>, _: usize, _: Column<Any>, _: usize) -> Result<(), Error> {
        // We only care about advice columns here

        Ok(())
    }

    fn fill_from_row(
        &mut self,
        _: Column<Fixed>,
        _: usize,
        _: Value<Assigned<F>>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn push_namespace<NR, N>(&mut self, _: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        // Do nothing; we don't care about namespaces in this context.
    }

    fn pop_namespace(&mut self, _: Option<String>) {
        // Do nothing; we don't care about namespaces in this context.
    }
}

#[cfg(test)]
mod tests {
    use pasta_curves::pallas::Base as Fp;

    use super::*;
    use crate::circuit::Cell;

    #[test]
    fn instance_queries_zero_pad_only_usable_rows_of_existing_columns() {
        let instances: &[&[Fp]] = &[&[Fp::from(9)]];
        let columns = WitnessCollection {
            advice: vec![vec![Assigned::Zero; 4]],
            instances,
            k: 2,
            usable_rows: ..2,
            _marker: std::marker::PhantomData,
        };
        let column = Column::<Instance>::new(0, Instance);
        assert_eq!(
            columns.query_instance(column, 0).unwrap().assign().unwrap(),
            Fp::from(9)
        );
        assert_eq!(
            columns.query_instance(column, 1).unwrap().assign().unwrap(),
            Fp::ZERO
        );
        assert!(matches!(
            columns.query_instance(column, 2),
            Err(Error::NotEnoughRowsAvailable { current_k: 2 })
        ));

        assert!(matches!(
            columns.query_instance(Column::<Instance>::new(1, Instance), 0),
            Err(Error::BoundsFailure)
        ));
    }

    #[test]
    fn strict_advice_assignments() {
        let mut columns = WitnessCollection {
            advice: vec![vec![Assigned::Zero; 4]],
            instances: &[] as &[&[Fp]],
            k: 2,
            usable_rows: ..2,
            _marker: std::marker::PhantomData,
        };
        let column = Column::<Advice>::new(0, Advice);
        assert!(matches!(
            columns.assign_advice(
                || "",
                column,
                2,
                || Value::known(Fp::ONE),
                Cell::for_test(column, 2),
                None
            ),
            Err(Error::NotEnoughRowsAvailable { current_k: 2 })
        ));
        columns
            .assign_advice(
                || "",
                column,
                0,
                || Value::known(Fp::ONE),
                Cell::for_test(column, 0),
                None,
            )
            .unwrap();
        assert_eq!(columns.advice[0][0].evaluate(), Fp::ONE);
        assert!(matches!(
            columns.assign_advice(
                || "",
                column,
                0,
                Value::<Fp>::unknown,
                Cell::for_test(column, 0),
                None
            ),
            Err(Error::Synthesis)
        ));
        assert!(matches!(
            columns.assign_advice(
                || "",
                Column::<Advice>::new(1, Advice),
                0,
                || Value::known(Fp::ONE),
                Cell::for_test(Column::<Advice>::new(1, Advice), 0),
                None
            ),
            Err(Error::BoundsFailure)
        ));
    }

    #[test]
    fn assignment_callback_follows_row_check_and_precedes_cell_lookup() {
        let mut columns = WitnessCollection {
            advice: vec![vec![Assigned::Zero; 2]],
            instances: &[] as &[&[Fp]],
            k: 1,
            usable_rows: ..1,
            _marker: std::marker::PhantomData,
        };
        let column = Column::<Advice>::new(0, Advice);
        let mut called = false;
        assert!(matches!(
            columns.assign_advice(
                || "",
                column,
                1,
                || {
                    called = true;
                    Value::known(Fp::ONE)
                },
                Cell::for_test(column, 1),
                None
            ),
            Err(Error::NotEnoughRowsAvailable { current_k: 1 })
        ));
        assert!(!called);
        assert!(matches!(
            columns.assign_advice(
                || "",
                Column::<Advice>::new(1, Advice),
                0,
                || {
                    called = true;
                    Value::known(Fp::ONE)
                },
                Cell::for_test(Column::<Advice>::new(1, Advice), 0),
                None
            ),
            Err(Error::BoundsFailure)
        ));
        assert!(called);
        assert_eq!(columns.advice[0][0].evaluate(), Fp::ZERO);
    }
}
