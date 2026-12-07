use ff::Field;
use std::ops::RangeTo;

use super::super::{
    circuit::{
        Advice, Any, Assignment, Circuit, Column, ConstraintSystem, Fixed, FloorPlanner, Instance,
        Selector,
    },
    Error,
};
use crate::{
    arithmetic::CurveAffine,
    circuit::Value,
    plonk::Assigned,
    poly::{commitment::Params, EvaluationDomain, LagrangeCoeff, Polynomial},
};

pub(in crate::plonk) fn synthesize_advice_columns<'a, C, ConcreteCircuit>(
    params: &Params<C>,
    domain: &EvaluationDomain<C::Scalar>,
    meta: &ConstraintSystem<C::Scalar>,
    circuit: &ConcreteCircuit,
    instances: &'a [&'a [C::Scalar]],
    config: ConcreteCircuit::Config,
    unusable_rows_start: usize,
) -> Result<Vec<Polynomial<Assigned<C::Scalar>, LagrangeCoeff>>, Error>
where
    C: CurveAffine,
    ConcreteCircuit: Circuit<C::Scalar>,
{
    let mut witness = WitnessCollection {
        k: params.k,
        advice: vec![domain.empty_lagrange_assigned(); meta.num_advice_columns],
        instances,
        // The prover will not be allowed to assign values to advice
        // cells that exist within inactive rows, which include some
        // number of blinding factors and an extra row for use in the
        // permutation argument.
        usable_rows: ..unusable_rows_start,
        _marker: std::marker::PhantomData,
    };

    // Synthesize the circuit to obtain the witness and other information.
    ConcreteCircuit::FloorPlanner::synthesize(
        &mut witness,
        circuit,
        config,
        meta.constants.clone(),
    )?;

    Ok(witness.advice)
}

pub(super) struct WitnessCollection<'a, F: Field> {
    pub(super) k: u32,
    pub(super) advice: Vec<Polynomial<Assigned<F>, LagrangeCoeff>>,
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

        self.instances
            .get(column.index())
            .and_then(|column| column.get(row))
            .map(|v| Value::known(*v))
            .ok_or(Error::BoundsFailure)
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
