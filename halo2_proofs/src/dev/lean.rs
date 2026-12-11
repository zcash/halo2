//! Transcribes a circuit's constraints and logical layout, for rendering as Lean.
//!
//! [`transcribe`] runs `configure` and then synthesizes the circuit against the
//! recorder that also collects logical region footprints. The circuit's floor
//! planner is never invoked, so regions are described by index and offset rather
//! than by absolute row: this is the layout the circuit asked for, before placement.
//!
//! # Constraints
//!
//! Gates and lookup arguments are kept as the [`ConstraintSystem`] that `configure`
//! built, before selector compression: selectors are logical, and no fixed column
//! has yet been allocated to hold them.
//!
//! # Layout
//!
//! Every annotation the assignment API accepts is evaluated and kept: the region
//! name, the enclosing namespace stack with any [`ComponentId`], each cell's name
//! and [`CellAnnotation::cell_type`], and each selector activation. Relations that
//! take no annotation (equality, constant, and instance constraints) are recorded
//! as edges between cells.
//!
//! The values a circuit fixes are kept: fixed cells, constants, and table cells.
//! Witness values are not. Each assignment records whether its witness was known,
//! and instance values are always unknown here.
//!
//! [`ComponentId`]: crate::circuit::ComponentId
//! [`CellAnnotation::cell_type`]: crate::circuit::CellAnnotation::cell_type

use ff::Field;

use crate::{
    circuit::{footprint, Value},
    plonk::{Circuit, ConstraintSystem, Error},
};

pub use crate::circuit::footprint::record::{
    AssignmentKind, RecordedAssignment, RecordedConstraint, RecordedInstanceConstraint,
    RecordedNamespace, RecordedRegion, RecordedSelector, RecordedTable, RecordedTableCell,
};

/// Synthesizes `circuit` and returns its constraints and annotated logical layout.
///
/// The circuit's floor planner is not invoked.
pub fn transcribe<F: Field, C: Circuit<F>>(circuit: &C) -> Result<Transcription<F>, Error> {
    let mut constraint_system = ConstraintSystem::default();
    let config = C::configure(&mut constraint_system);

    let (_, layout) = footprint::collect_record(circuit, config, |_, _| Ok(Value::unknown()))?;
    Ok(Transcription {
        constraint_system,
        regions: layout.regions,
        tables: layout.tables,
        instance_constraints: layout.instance_constraints,
    })
}

/// A circuit's constraints and logical layout, before floor planning.
#[derive(Clone, Debug)]
pub struct Transcription<F: Field> {
    /// The constraint system `configure` built, before selector compression.
    pub constraint_system: ConstraintSystem<F>,
    /// Regions, in synthesis order.
    pub regions: Vec<RecordedRegion<F>>,
    /// Tables, in synthesis order.
    pub tables: Vec<RecordedTable<F>>,
    /// Instance constraints, in synthesis order.
    pub instance_constraints: Vec<RecordedInstanceConstraint>,
}

#[cfg(test)]
mod tests {
    use pasta_curves::Fp;

    use super::*;
    use crate::{
        circuit::{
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
                let a = meta.query_advice(a, Rotation::cur());
                vec![(a, t)]
            });

            Config { a, f, s, t }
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
                        0,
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
        assert_eq!(transcription.regions.len(), 4);

        let outer = &transcription.regions[0];
        assert_eq!(outer.name, "outer");
        assert!(outer.namespaces.is_empty());
        assert_eq!(outer.assignments.len(), 2);

        let x = &outer.assignments[0];
        assert_eq!(x.kind, AssignmentKind::Advice);
        assert_eq!(x.name.as_deref(), Some("x"));
        assert_eq!(x.cell_type.as_deref(), Some("Fp"));
        assert!(x.has_witness);
        assert_eq!(*x.cell.region_index(), 0);
        assert_eq!(x.cell.row_offset(), 0);
        assert_eq!(x.cell.column().column_type(), &Any::Advice);

        let k = &outer.assignments[1];
        assert_eq!(k.kind, AssignmentKind::Fixed(Some(Fp::from(3))));
        assert_eq!(k.name.as_deref(), Some("k"));
        assert_eq!(k.cell.row_offset(), 1);

        assert_eq!(
            outer.selectors,
            vec![RecordedSelector {
                selector: 0,
                offset: 1,
                name: None,
            }]
        );
        assert!(matches!(
            &outer.constraints[..],
            &[RecordedConstraint::Constant(cell, value)]
                if cell.is_same(&x.cell) && value == Fp::from(7),
        ));

        let second = &transcription.regions[1];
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
        assert!(transcription.regions[0].namespaces.is_empty());
        assert!(transcription.regions[1].namespaces.is_empty());

        // The nested region records the enclosing namespace and its component.
        let nested = &transcription.regions[2];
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
        assert_eq!(transcription.tables.len(), 1);
        let table = &transcription.tables[0];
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
    fn records_witness_absence() {
        let transcription = transcribe(&TestCircuit {
            with_witness: false,
        })
        .expect("synthesis succeeds");
        assert!(!transcription.regions[0].assignments[0].has_witness);
        // A constant assignment carries a known value even without a witness.
        assert!(transcription.regions[0].assignments[1].has_witness);
    }
}
