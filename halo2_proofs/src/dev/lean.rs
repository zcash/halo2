//! Transcribes a circuit's constraints and logical layout, for rendering as Lean.
//!
//! [`transcribe`] runs `configure` and then synthesizes the circuit once, as key
//! generation does, against the recorder that collects the logical region
//! footprints `MockProver` checks. The closure of a fixed or a table assignment is
//! run, the closure of an advice assignment is not, and the value of an instance
//! cell is unknown. The circuit's floor planner is never invoked, so regions are
//! described by index and offset rather than by absolute row: this is the layout
//! the circuit asked for, before placement.
//!
//! # Constraints
//!
//! Gates and lookup arguments are kept as the [`ConstraintSystem`] that `configure`
//! built, before selector compression: selectors are logical, and no fixed column
//! has yet been allocated to hold them. Where a region applies each of them, and
//! what each is where nothing switches it on, are the footprint's.
//!
//! # Layout
//!
//! The annotations that name what a circuit lays out are evaluated and kept: the
//! region name, the enclosing namespace stack with any [`ComponentId`], and each
//! cell's name and [`CellAnnotation::cell_type`]. Relations that take no annotation
//! (equality, constant, and instance constraints) are recorded as edges between
//! cells.
//!
//! The values a circuit fixes are kept: fixed cells, constants, and table cells.
//! Witness values are never computed, and instance values are unknown.
//!
//! [`ComponentId`]: crate::circuit::ComponentId
//! [`CellAnnotation::cell_type`]: crate::circuit::CellAnnotation::cell_type

use ff::Field;

use crate::{
    circuit::footprint::{
        self, record::LayoutRecord, Constraint, RegionReads, RegionRequests, Unguarded,
    },
    plonk::{Circuit, ConstraintSystem, Error},
};

/// Synthesizes `circuit` as key generation does, and returns its constraints and
/// annotated logical layout.
///
/// The closure of a fixed or a table assignment is run, the closure of an advice
/// assignment is not, and the value of an instance cell is unknown. The circuit is
/// synthesized as it is given, and its floor planner is not invoked.
///
/// Returns [`Error::BoundsFailure`] for a circuit with a region that uses an offset
/// that no row can have, whose layout cannot be stated.
pub fn transcribe<F: Field, C: Circuit<F>>(circuit: &C) -> Result<Transcription<F>, Error> {
    let mut constraint_system = ConstraintSystem::default();
    let config = C::configure(&mut constraint_system);

    let (requests, layout) = footprint::collect_annotated(circuit, config)?;
    if requests.unusable_offsets().next().is_some() {
        return Err(Error::BoundsFailure);
    }
    Ok(Transcription {
        reads: requests.reads(&constraint_system),
        unguarded: footprint::unguarded(&constraint_system),
        constraint_system,
        requests,
        layout,
    })
}

/// A circuit's constraints and logical layout, before floor planning.
///
/// It is what [`transcribe`] read from a circuit, and holds nothing else: it cannot
/// be built or changed otherwise, so its rendering is of the circuit.
#[derive(Debug)]
pub struct Transcription<F: Field> {
    /// The constraint system `configure` built, before selector compression.
    constraint_system: ConstraintSystem<F>,
    /// The footprint of each region, in synthesis order.
    requests: RegionRequests<F>,
    /// What the gates and the lookup inputs read in each region, and where each
    /// region applies them.
    reads: Vec<RegionReads>,
    /// What each gate and the inputs of each lookup are where nothing switches them
    /// on.
    unguarded: Vec<(Constraint, Unguarded<F>)>,
    /// The annotations, the order of the assignments, the tables, and the relations
    /// and values that the circuit declares.
    layout: LayoutRecord<F>,
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell as Counter, collections::BTreeSet};

    use pasta_curves::Fp;

    use super::*;
    use crate::{
        circuit::{
            footprint::record::{
                AssignmentKind, RecordedConstraint, RecordedNamespace, RecordedTableCell,
            },
            CellAnnotation, ComponentId, Layouter, NamespaceAnnotation, SimpleFloorPlanner, Value,
        },
        plonk::{
            Advice, Any, Circuit, Column, Constraint, ConstraintSystem, Error, Expression, Fixed,
            Selector, TableColumn,
        },
        poly::Rotation,
    };

    /// A cell annotation that declares a value type.
    struct Typed {
        name: &'static str,
        ty: &'static str,
    }

    impl CellAnnotation for Typed {
        fn as_str(&self) -> &str {
            self.name
        }

        fn cell_type(&self) -> Option<&str> {
            Some(self.ty)
        }
    }

    /// A namespace annotation that identifies a component.
    struct Named {
        name: &'static str,
        component: Option<ComponentId>,
    }

    impl NamespaceAnnotation for Named {
        fn as_str(&self) -> &str {
            self.name
        }

        fn component(&self) -> Option<&ComponentId> {
            self.component.as_ref()
        }
    }

    #[derive(Clone)]
    struct TestCircuit {
        with_witness: bool,
    }

    #[derive(Clone, Debug)]
    struct Config {
        a: Column<Advice>,
        f: Column<Fixed>,
        s: Selector,
        q: Selector,
        t: TableColumn,
    }

    impl Circuit<Fp> for TestCircuit {
        type Config = Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                with_witness: false,
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            let a = meta.advice_column();
            let f = meta.fixed_column();
            meta.enable_equality(a);
            meta.enable_equality(f);
            let s = meta.selector();
            let q = meta.complex_selector();
            let t = meta.lookup_table_column();

            meta.create_gate("mul", |meta| {
                let s = meta.query_selector(s);
                let a = meta.query_advice(a, Rotation::cur());
                let f = meta.query_fixed(f);
                let one = Expression::Constant(Fp::ONE);
                let constraints: Vec<Constraint<Fp>> = vec![
                    ("product", s.clone() * (a.clone() * f - one)).into(),
                    (s * a).into(),
                ];
                constraints
            });

            meta.lookup(|meta| {
                let q = meta.query_selector(q);
                let a = meta.query_advice(a, Rotation::cur());
                vec![(q * a, t)]
            });

            Config { a, f, s, q, t }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let cell = layouter.assign_region(
                || "outer",
                |mut region| {
                    let x = region.assign_advice(
                        || Typed {
                            name: "x",
                            ty: "Fp",
                        },
                        config.a,
                        1,
                        || {
                            if self.with_witness {
                                Value::known(Fp::from(7))
                            } else {
                                Value::unknown()
                            }
                        },
                    )?;
                    region.assign_fixed(
                        || Typed {
                            name: "k",
                            ty: "Fp",
                        },
                        config.f,
                        1,
                        || Value::known(Fp::from(3)),
                    )?;
                    config.s.enable(&mut region, 1)?;
                    config.q.enable(&mut region, 1)?;
                    let cell = x.cell();
                    region.constrain_constant(cell, Fp::from(7))?;
                    Ok(cell)
                },
            )?;

            layouter.assign_region(
                || "second",
                |mut region| {
                    let y =
                        region.assign_advice(|| "y", config.a, 2, || Value::known(Fp::from(9)))?;
                    // The circuit declares this equality twice.
                    region.constrain_equal(cell, y.cell())?;
                    region.constrain_equal(cell, y.cell())
                },
            )?;

            let mut nested = layouter.namespace(|| Named {
                name: "gadget",
                component: Some(ComponentId::new("test-component")),
            });
            nested.assign_region(
                || "nested",
                |mut region| {
                    region.assign_advice(|| "z", config.a, 0, || Value::known(Fp::from(1)))?;
                    Ok(())
                },
            )?;
            nested.assign_table(
                || "lookup",
                |mut table| {
                    table.assign_cell(
                        || Typed {
                            name: "row0",
                            ty: "Fp",
                        },
                        config.t,
                        0,
                        || Value::known(Fp::from(0)),
                    )
                },
            )?;
            drop(nested);

            // The same region again, outside the namespace.
            layouter.assign_region(
                || "nested",
                |mut region| {
                    region.assign_advice(|| "z", config.a, 0, || Value::known(Fp::from(1)))?;
                    Ok(())
                },
            )
        }
    }

    fn transcribe_test_circuit() -> Transcription<Fp> {
        transcribe(&TestCircuit { with_witness: true }).expect("synthesis succeeds")
    }

    #[test]
    fn records_regions_and_assignments() {
        let transcription = transcribe_test_circuit();
        assert_eq!(transcription.layout.regions.len(), 4);

        let outer = &transcription.layout.regions[0];
        assert_eq!(outer.name, "outer");
        assert!(outer.namespaces.is_empty());
        assert_eq!(outer.assignments.len(), 2);

        let x = &outer.assignments[0];
        assert_eq!(x.kind, AssignmentKind::Advice);
        assert_eq!(x.name.as_deref(), Some("x"));
        assert_eq!(x.cell_type.as_deref(), Some("Fp"));
        assert_eq!(*x.cell.region_index(), 0);
        assert_eq!(x.cell.row_offset(), 1);
        assert_eq!(x.cell.column().column_type(), &Any::Advice);

        let k = &outer.assignments[1];
        assert_eq!(k.kind, AssignmentKind::Fixed(Some(Fp::from(3))));
        assert_eq!(k.name.as_deref(), Some("k"));
        assert_eq!(k.cell.row_offset(), 1);

        assert_eq!(
            transcription.requests.regions()[0].selectors,
            BTreeSet::from([(0, 1), (1, 1)])
        );
        assert!(matches!(
            &outer.constraints[..],
            &[RecordedConstraint::Constant(cell, value)]
                if cell.is_same(&x.cell) && value == Fp::from(7),
        ));

        let second = &transcription.layout.regions[1];
        assert_eq!(second.assignments[0].name.as_deref(), Some("y"));
        assert_eq!(second.constraints.len(), 2);
        for constraint in &second.constraints {
            assert!(matches!(
                constraint,
                RecordedConstraint::Equal(left, right)
                    if left.is_same(&x.cell) && right.is_same(&second.assignments[0].cell),
            ));
        }
    }

    #[test]
    fn records_namespaces_and_components() {
        let transcription = transcribe_test_circuit();

        // Regions outside a namespace carry no namespace stack.
        assert!(transcription.layout.regions[0].namespaces.is_empty());
        assert!(transcription.layout.regions[1].namespaces.is_empty());

        // The nested region records the enclosing namespace and its component.
        let nested = &transcription.layout.regions[2];
        assert_eq!(nested.name, "nested");
        assert_eq!(
            nested.namespaces,
            vec![RecordedNamespace {
                entry: 0,
                name: "gadget".to_owned(),
                component: Some(ComponentId::new("test-component")),
            }]
        );

        // A table entered through the same namespace records it too.
        assert_eq!(transcription.layout.tables.len(), 1);
        let table = &transcription.layout.tables[0];
        assert_eq!(table.name, "lookup");
        assert_eq!(table.namespaces, nested.namespaces);
        // The table column is stored in the second fixed column.
        assert_eq!(
            table.cells,
            vec![RecordedTableCell {
                fixed_column: 1,
                offset: 0,
                name: Some("row0".to_owned()),
                value: Some(Fp::ZERO),
            }]
        );
    }

    #[test]
    fn transcribes_as_key_generation_synthesizes() {
        /// Counts the closures that a synthesis runs.
        struct Counts {
            advice: Counter<usize>,
            fixed: Counter<usize>,
            table: Counter<usize>,
        }

        impl Circuit<Fp> for Counts {
            type Config = (Column<Advice>, Column<Fixed>, TableColumn);
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                unreachable!("a circuit is transcribed as it is given")
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                (
                    meta.advice_column(),
                    meta.fixed_column(),
                    meta.lookup_table_column(),
                )
            }

            fn synthesize(
                &self,
                (a, f, t): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                let count = |counter: &Counter<usize>| {
                    counter.set(counter.get() + 1);
                    Value::known(Fp::ONE)
                };
                layouter.assign_region(
                    || "region",
                    |mut region| {
                        let advice = region.assign_advice(|| "a", a, 0, || count(&self.advice))?;
                        advice
                            .value()
                            .map(|_| panic!("no advice value is computed"));
                        region.assign_fixed(|| "f", f, 0, || count(&self.fixed))?;
                        Ok(())
                    },
                )?;
                layouter.assign_table(
                    || "table",
                    |mut table| table.assign_cell(|| "t", t, 0, || count(&self.table)),
                )
            }
        }

        let circuit = Counts {
            advice: Counter::new(0),
            fixed: Counter::new(0),
            table: Counter::new(0),
        };
        transcribe(&circuit).expect("synthesis succeeds");
        // The circuit is synthesized once.
        assert_eq!(circuit.advice.get(), 0);
        assert_eq!(circuit.fixed.get(), 1);
        assert_eq!(circuit.table.get(), 1);
    }

    #[test]
    fn a_region_with_an_offset_that_no_row_can_have_is_rejected() {
        struct Offset(usize);

        impl Circuit<Fp> for Offset {
            type Config = (Column<Advice>, Selector);
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self(self.0)
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                (meta.advice_column(), meta.selector())
            }

            fn synthesize(
                &self,
                (advice, selector): Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "region",
                    |mut region| {
                        region.assign_advice(|| "cell", advice, 0, || Value::known(Fp::ONE))?;
                        selector.enable(&mut region, self.0)
                    },
                )
            }
        }

        assert!(transcribe(&Offset((1 << 31) - 1)).is_ok());
        for offset in [1 << 31, usize::MAX] {
            assert!(matches!(
                transcribe(&Offset(offset)),
                Err(Error::BoundsFailure)
            ));
        }
    }
}
