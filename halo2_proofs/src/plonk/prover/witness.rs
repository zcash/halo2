use ff::Field;
use std::ops::RangeTo;

use super::super::{
    circuit::{Advice, Any, Assignment, Circuit, Column, Fixed, FloorPlanner, Instance, Selector},
    Error,
};
use crate::{
    circuit::{
        Cell, CellAnnotation, NamespaceAnnotation, RegionAnnotation, SelectorAnnotation, Value,
    },
    plonk::Assigned,
};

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

pub(super) struct WitnessCollection<'a, F: Field, Storage = Vec<Vec<Assigned<F>>>> {
    pub(super) k: u32,
    pub(super) advice: Storage,
    pub(super) instances: &'a [&'a [F]],
    pub(super) usable_rows: RangeTo<usize>,
    pub(super) _marker: std::marker::PhantomData<F>,
}

trait AdviceStorage<F> {
    fn slot(&mut self, column: usize, row: usize) -> Result<Option<&mut Assigned<F>>, Error>;
}

impl<F> AdviceStorage<F> for Vec<Vec<Assigned<F>>> {
    fn slot(&mut self, column: usize, row: usize) -> Result<Option<&mut Assigned<F>>, Error> {
        self.get_mut(column)
            .and_then(|values| values.get_mut(row))
            .map(Some)
            .ok_or(Error::BoundsFailure)
    }
}

/// Maps the cells read by a compiled relation into a compact advice vector.
#[cfg(feature = "unstable-hinoki")]
pub(in crate::plonk) struct AdviceSelection {
    rows: usize,
    columns: usize,
    masks: Vec<u64>,
    ranks: Vec<u32>,
    len: usize,
}

#[cfg(feature = "unstable-hinoki")]
impl AdviceSelection {
    const WORD_BITS: usize = u64::BITS as usize;

    pub(in crate::plonk) fn new(
        rows: usize,
        cells: usize,
        reads: impl Iterator<Item = usize>,
    ) -> Self {
        assert!(cells <= u32::MAX as usize);
        let mut masks = vec![0u64; cells.div_ceil(Self::WORD_BITS)];
        for cell in reads {
            assert!(cell < cells);
            masks[cell / Self::WORD_BITS] |= 1 << (cell % Self::WORD_BITS);
        }
        let mut rank = 0u32;
        // Each rank counts the selected cells in all preceding words.
        let ranks = masks
            .iter()
            .map(|mask| {
                let before = rank;
                rank += mask.count_ones();
                before
            })
            .collect();
        Self {
            rows,
            columns: cells / rows,
            masks,
            ranks,
            len: rank as usize,
        }
    }

    pub(in crate::plonk) fn rank(&self, cell: usize) -> Option<usize> {
        let word = cell / Self::WORD_BITS;
        let mask = *self.masks.get(word)?;
        let bit = 1u64 << (cell % Self::WORD_BITS);
        (mask & bit != 0).then(|| (self.ranks[word] + (mask & (bit - 1)).count_ones()) as usize)
    }

    pub(in crate::plonk) fn len(&self) -> usize {
        self.len
    }
}

#[cfg(feature = "unstable-hinoki")]
struct SelectedAdvice<'a, F> {
    selection: &'a AdviceSelection,
    values: Vec<Assigned<F>>,
}

#[cfg(feature = "unstable-hinoki")]
impl<F> AdviceStorage<F> for SelectedAdvice<'_, F> {
    fn slot(&mut self, column: usize, row: usize) -> Result<Option<&mut Assigned<F>>, Error> {
        if column >= self.selection.columns || row >= self.selection.rows {
            return Err(Error::BoundsFailure);
        }
        let cell = column * self.selection.rows + row;
        Ok(self
            .selection
            .rank(cell)
            .map(|index| &mut self.values[index]))
    }
}

#[cfg(feature = "unstable-hinoki")]
pub(in crate::plonk) fn synthesize_selected_advice<'a, F, C>(
    k: u32,
    circuit: &C,
    instances: &'a [&'a [F]],
    config: C::Config,
    constants: Vec<Column<Fixed>>,
    num_advice_columns: usize,
    unusable_rows_start: usize,
    selection: &AdviceSelection,
) -> Result<Vec<Assigned<F>>, Error>
where
    F: Field,
    C: Circuit<F>,
{
    if 1usize.checked_shl(k) != Some(selection.rows) || num_advice_columns != selection.columns {
        return Err(Error::BoundsFailure);
    }
    let mut witness = WitnessCollection {
        k,
        advice: SelectedAdvice {
            selection,
            values: vec![Assigned::Zero; selection.len()],
        },
        instances,
        usable_rows: ..unusable_rows_start,
        _marker: std::marker::PhantomData,
    };
    C::FloorPlanner::synthesize(&mut witness, circuit, config, constants)?;
    Ok(witness.advice.values)
}

impl<'a, F: Field, Storage: AdviceStorage<F>> Assignment<F> for WitnessCollection<'a, F, Storage> {
    fn enter_region<NR, N>(&mut self, _: N)
    where
        NR: RegionAnnotation,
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
        AR: SelectorAnnotation,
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
        _: Cell,
        _: Option<Cell>,
    ) -> Result<(), Error>
    where
        V: FnOnce() -> Value<VR>,
        VR: Into<Assigned<F>>,
        A: FnOnce() -> AR,
        AR: CellAnnotation,
    {
        if !self.usable_rows.contains(&row) {
            return Err(Error::not_enough_rows_available(self.k));
        }

        // Evaluate every callback, including unretained cells, in the original
        // order. Assignment can have side effects and can fail.
        let value = to().into_field().assign()?;
        if let Some(slot) = self.advice.slot(column.index(), row)? {
            *slot = value;
        }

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
        AR: CellAnnotation,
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
        NR: NamespaceAnnotation,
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

    #[cfg(feature = "unstable-hinoki")]
    #[test]
    fn selected_advice_keeps_the_last_assignment_and_checks_unretained_cells() {
        let selection = AdviceSelection::new(128, 256, [129, 0, 65, 65].into_iter());
        assert_eq!(
            [0, 65, 129].map(|cell| selection.rank(cell)),
            [Some(0), Some(1), Some(2)]
        );
        assert_eq!(selection.rank(64), None);
        let mut witness = WitnessCollection {
            k: 7,
            advice: SelectedAdvice {
                selection: &selection,
                values: vec![Assigned::Zero; selection.len()],
            },
            instances: &[] as &[&[Fp]],
            usable_rows: ..127,
            _marker: std::marker::PhantomData,
        };
        let column = Column::<Advice>::new(1, Advice);
        for value in [1, 2] {
            witness
                .assign_advice(
                    || "",
                    column,
                    1,
                    || Value::known(Fp::from(value)),
                    Cell::for_test(column, 1),
                    None,
                )
                .unwrap();
        }
        assert!(matches!(
            witness.assign_advice(
                || "",
                column,
                0,
                Value::<Fp>::unknown,
                Cell::for_test(column, 0),
                None
            ),
            Err(Error::Synthesis)
        ));
        assert_eq!(
            witness
                .advice
                .values
                .into_iter()
                .map(Assigned::evaluate)
                .collect::<Vec<_>>(),
            [Fp::ZERO, Fp::ZERO, Fp::from(2)]
        );
    }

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
                None,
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
                None,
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
                None,
            ),
            Err(Error::BoundsFailure)
        ));
        assert!(called);
        assert_eq!(columns.advice[0][0].evaluate(), Fp::ZERO);
    }
}
