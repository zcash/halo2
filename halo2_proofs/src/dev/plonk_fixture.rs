//! Read-only access to synthesized PLONK fixtures.

use ff::Field;

use crate::{
    circuit::Value,
    plonk::{
        Advice, AdviceQuery, Any, Assigned, Assignment, Circuit, Column, ConstraintSystem, Error,
        Expression, Fixed, FixedQuery, FloorPlanner, Instance, InstanceQuery, Selector,
    },
};

use super::{CellValue, MockProver};

/// Ordered columns and constraints of a synthesized fixture.
#[derive(Debug)]
pub struct PlonkLayout<F: Field> {
    /// Maximum constraint degree.
    pub degree: usize,
    /// Number of fixed columns, including compressed selectors.
    pub num_fixed_columns: usize,
    /// Number of advice columns.
    pub num_advice_columns: usize,
    /// Number of public input columns.
    pub num_instance_columns: usize,
    /// Column kind and index for each copy-permutation column.
    pub copy_columns: Vec<(Any, usize)>,
    /// Gate constraints in synthesis order.
    pub gates: Vec<Vec<Expression<F>>>,
    /// Lookup arguments in synthesis order.
    pub lookups: Vec<Lookup<F>>,
    /// Rotations used by the circuit's queries.
    pub rotations: Vec<i32>,
}

/// Ordered lookup input and table expressions.
#[derive(Debug)]
pub struct Lookup<F: Field> {
    /// Expressions for one tuple in the input.
    pub inputs: Vec<Expression<F>>,
    /// Expressions for one tuple in the table.
    pub table: Vec<Expression<F>>,
}

/// Read-only access to the layout and assignments of a prover fixture.
#[derive(Debug)]
pub struct PlonkFixture<'a, F: Field>(&'a MockProver<F>);

impl<F: Field> MockProver<F> {
    /// Borrow this synthesis as a typed PLONK fixture.
    pub fn plonk_fixture(&self) -> PlonkFixture<'_, F> {
        PlonkFixture(self)
    }
}

impl<F: Field> PlonkFixture<'_, F> {
    /// Copy the compressed constraint system's ordered metadata.
    pub fn layout(&self) -> PlonkLayout<F> {
        let cs = &self.0.cs;
        PlonkLayout {
            degree: cs.degree(),
            num_fixed_columns: cs.num_fixed_columns,
            num_advice_columns: cs.num_advice_columns,
            num_instance_columns: cs.num_instance_columns,
            copy_columns: cs
                .permutation
                .get_columns()
                .into_iter()
                .map(|column| (*column.column_type(), column.index()))
                .collect(),
            gates: cs
                .gates
                .iter()
                .map(|gate| gate.polynomials().to_vec())
                .collect(),
            lookups: cs
                .lookups
                .iter()
                .map(|lookup| Lookup {
                    inputs: lookup.input_expressions.clone(),
                    table: lookup.table_expressions.clone(),
                })
                .collect(),
            rotations: cs
                .advice_queries
                .iter()
                .map(|(_, rotation)| rotation.0)
                .chain(cs.fixed_queries.iter().map(|(_, rotation)| rotation.0))
                .chain(cs.instance_queries.iter().map(|(_, rotation)| rotation.0))
                .collect(),
        }
    }

    /// Return the pinned description used to compare fixture shapes.
    pub fn shape(&self) -> String {
        format!("{:?}", self.0.cs.pinned())
    }

    /// Return the log of the row count.
    pub fn row_log(&self) -> u32 {
        self.0.k
    }

    /// Return the number of usable rows.
    pub fn active_rows(&self) -> usize {
        self.0.usable_rows.end
    }

    /// Borrow the target (column, row) for each cell in the copy permutation.
    pub fn permutation(&self) -> &[Vec<(usize, usize)>] {
        &self.0.permutation.mapping
    }

    /// Read fixed columns, treating unassigned cells as zero.
    pub fn fixed(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .fixed
            .iter()
            .map(|column| column.iter().map(cell_value::<F>))
    }

    /// Read advice columns, treating unassigned cells as zero.
    pub fn advice(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .advice
            .iter()
            .map(|column| column.iter().map(cell_value::<F>))
    }

    /// Iterate the advice cells assigned in each region, as the region's name
    /// and the (column, row) of the cell. The order is unspecified.
    pub fn assigned_advice(&self) -> impl Iterator<Item = (&str, usize, usize)> + '_ {
        self.assigned_advice_by_region()
            .map(|(_, region, column, row)| (region, column, row))
    }

    /// Iterate the same cells, each with the index of its region in the order
    /// of synthesis before the region's name. The order of a region's cells
    /// is unspecified.
    pub fn assigned_advice_by_region(
        &self,
    ) -> impl Iterator<Item = (usize, &str, usize, usize)> + '_ {
        self.0
            .regions
            .iter()
            .enumerate()
            .flat_map(|(index, region)| {
                region
                    .cells
                    .iter()
                    .filter(|(column, _)| *column.column_type() == Any::Advice)
                    .map(move |(column, row)| (index, region.name.as_str(), column.index(), *row))
            })
    }

    /// Read public input columns padded with zeros to the row count.
    pub fn instances(
        &self,
    ) -> impl ExactSizeIterator<Item = impl ExactSizeIterator<Item = F> + '_> + '_ {
        self.0
            .instance
            .iter()
            .map(|column| column.iter().map(|value| value.value()))
    }
}

fn cell_value<F: Field>(cell: &CellValue<F>) -> F {
    match cell {
        CellValue::Assigned(value) => *value,
        CellValue::Unassigned | CellValue::Poison(_) => F::ZERO,
    }
}

/// Synthesize a circuit and return its advice columns alone, with every
/// unassigned cell as zero, as [`PlonkFixture::advice`] gives them.
///
/// A [`MockProver`] also keeps what it needs to check an assignment. For a
/// large circuit that is most of its memory and much of its time.
pub fn synthesize_advice<F: Field, C: Circuit<F>>(
    k: u32,
    circuit: &C,
    instances: &[Vec<F>],
) -> Result<Vec<Vec<F>>, Error> {
    let mut cs = ConstraintSystem::default();
    let config = C::configure(&mut cs);
    let mut columns = AdviceColumns {
        advice: vec![vec![F::ZERO; 1 << k]; cs.num_advice_columns],
        instances,
    };
    C::FloorPlanner::synthesize(&mut columns, circuit, config, cs.constants.clone())?;
    Ok(columns.advice)
}

/// An [`Assignment`] that keeps the advice values and nothing else.
struct AdviceColumns<'a, F: Field> {
    advice: Vec<Vec<F>>,
    instances: &'a [Vec<F>],
}

impl<F: Field> Assignment<F> for AdviceColumns<'_, F> {
    fn enter_region<NR, N>(&mut self, _: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
    }

    fn exit_region(&mut self) {}

    fn enable_selector<A, AR>(&mut self, _: A, _: &Selector, _: usize) -> Result<(), Error>
    where
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        Ok(())
    }

    fn query_instance(&self, column: Column<Instance>, row: usize) -> Result<Value<F>, Error> {
        let column = self.instances.get(column.index());
        let column = column.ok_or(Error::BoundsFailure)?;
        Ok(Value::known(column.get(row).copied().unwrap_or(F::ZERO)))
    }

    fn assign_advice<V, VR, A, AR>(
        &mut self,
        _: A,
        column: Column<Advice>,
        row: usize,
        to: V,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        let cell = self.advice.get_mut(column.index());
        let cell = cell.and_then(|column| column.get_mut(row));
        *cell.ok_or(Error::BoundsFailure)? = to().into_field().evaluate().assign()?;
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
        Ok(())
    }

    fn copy(&mut self, _: Column<Any>, _: usize, _: Column<Any>, _: usize) -> Result<(), Error> {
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
    }

    fn pop_namespace(&mut self, _: Option<String>) {}
}

/// Return an advice column's index among the advice columns.
pub fn advice_column_index(column: Column<Advice>) -> usize {
    column.index()
}

/// Return a fixed query's column index and row rotation.
pub fn fixed_query(query: FixedQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}

/// Return an advice query's column index and row rotation.
pub fn advice_query(query: AdviceQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}

/// Return an instance query's column index and row rotation.
pub fn instance_query(query: InstanceQuery) -> (usize, i32) {
    (query.column_index, query.rotation.0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pasta_curves::pallas::Base as Fp;

    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner},
        poly::Rotation,
    };

    /// Doubles a private value in one region and adds a public one in the
    /// next.
    struct Sum(Value<Fp>);

    #[derive(Clone)]
    struct Config {
        left: Column<Advice>,
        right: Column<Advice>,
        public: Column<Instance>,
        double: Selector,
    }

    impl Circuit<Fp> for Sum {
        type Config = Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self(Value::unknown())
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            let config = Config {
                left: meta.advice_column(),
                right: meta.advice_column(),
                public: meta.instance_column(),
                double: meta.selector(),
            };
            meta.enable_equality(config.left);
            meta.enable_equality(config.public);
            meta.create_gate("double", |meta| {
                let q = meta.query_selector(config.double);
                let left = meta.query_advice(config.left, Rotation::cur());
                let right = meta.query_advice(config.right, Rotation::cur());
                [q * (left * Fp::from(2) - right)]
            });
            config
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            let double = layouter.assign_region(
                || "double",
                |mut region| {
                    config.double.enable(&mut region, 0)?;
                    region.assign_advice(|| "value", config.left, 0, || self.0)?;
                    let double = self.0.map(|value| value.double());
                    region.assign_advice(|| "double", config.right, 0, || double)
                },
            )?;
            layouter.assign_region(
                || "add",
                |mut region| {
                    let public = region.assign_advice_from_instance(
                        || "public",
                        config.public,
                        0,
                        config.left,
                        0,
                    )?;
                    let sum = double.value().copied() + public.value().copied();
                    region.assign_advice(|| "sum", config.right, 0, || sum)
                },
            )?;
            Ok(())
        }
    }

    #[test]
    fn advice_only_synthesis_matches_the_mock_prover() {
        let circuit = Sum(Value::known(Fp::from(3)));
        let instances = vec![vec![Fp::from(5)]];
        let prover = MockProver::run(4, &circuit, instances.clone()).unwrap();
        prover.assert_satisfied();
        let fixture = prover.plonk_fixture();

        let advice: Vec<Vec<Fp>> = fixture.advice().map(Iterator::collect).collect();
        assert_eq!(synthesize_advice(4, &circuit, &instances).unwrap(), advice);
        assert_eq!(advice[1][..2], [Fp::from(6), Fp::from(11)]);

        // Each cell names the region that assigned it, in order of synthesis.
        let assigned: BTreeSet<_> = fixture.assigned_advice_by_region().collect();
        assert_eq!(assigned.len(), fixture.assigned_advice().count());
        let expected = [
            (0, "double", 0, 0),
            (0, "double", 1, 0),
            (1, "add", 0, 1),
            (1, "add", 1, 1),
        ];
        assert_eq!(assigned, BTreeSet::from(expected));
    }
}
