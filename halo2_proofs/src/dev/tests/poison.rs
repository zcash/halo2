use std::marker::PhantomData;

use group::ff::Field;
use pasta_curves::Fp;

use crate::{
    circuit::{floor_planner::V1, Layouter, SimpleFloorPlanner, Value},
    dev::{FailureLocation, MockProver, VerifyFailure},
    plonk::{
        Advice, Circuit, Column, ConstraintSystem, Error, Expression, Fixed, FloorPlanner,
        Selector, TableColumn,
    },
    poly::Rotation,
};

const K: u32 = 4;

#[derive(Clone, Copy, Debug)]
enum Gate {
    AdviceLeft,
    AdviceRight,
    InstanceLeft,
    InstanceRight,
    FixedLeft,
    FixedRight,
    CompoundFixed,
    LiteralZero,
    ScaledZero,
    FirstMasked,
    FirstUnmasked,
}

impl Gate {
    const ALL: [Self; 11] = [
        Self::AdviceLeft,
        Self::AdviceRight,
        Self::InstanceLeft,
        Self::InstanceRight,
        Self::FixedLeft,
        Self::FixedRight,
        Self::CompoundFixed,
        Self::LiteralZero,
        Self::ScaledZero,
        Self::FirstMasked,
        Self::FirstUnmasked,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::AdviceLeft => "advice times previous",
            Self::AdviceRight => "previous times advice",
            Self::InstanceLeft => "instance times previous",
            Self::InstanceRight => "previous times instance",
            Self::FixedLeft => "fixed times previous",
            Self::FixedRight => "previous times fixed",
            Self::CompoundFixed => "computed fixed mask times previous",
            Self::LiteralZero => "literal zero times previous",
            Self::ScaledZero => "previous scaled by zero",
            Self::FirstMasked => "previous with first-row mask",
            Self::FirstUnmasked => "previous without first-row mask",
        }
    }
}

#[derive(Clone)]
struct PoisonConfig {
    advice: Column<Advice>,
    fixed: Column<Fixed>,
    enabled: [Selector; Gate::ALL.len()],
    first: Selector,
    invalid: Selector,
    usable_rows: usize,
}

struct PoisonCircuit<P> {
    gate: Gate,
    witness: Fp,
    coefficient: Fp,
    invalid: bool,
    planner: PhantomData<P>,
}

impl<P: FloorPlanner> Circuit<Fp> for PoisonCircuit<P> {
    type Config = PoisonConfig;
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self {
            gate: self.gate,
            witness: Fp::ZERO,
            coefficient: self.coefficient,
            invalid: self.invalid,
            planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        let fixed = meta.fixed_column();
        let enabled = Gate::ALL.map(|_| meta.complex_selector());
        let first = meta.complex_selector();
        let invalid = meta.selector();

        for (gate, enabled) in Gate::ALL.into_iter().zip(enabled) {
            meta.create_gate(gate.name(), |meta| {
                let q_enabled = meta.query_selector(enabled);
                let previous = meta.query_advice(advice, Rotation::prev());
                let expression = match gate {
                    Gate::AdviceLeft | Gate::AdviceRight => {
                        let current = meta.query_advice(advice, Rotation::cur());
                        q_enabled
                            * match gate {
                                Gate::AdviceLeft => current * previous,
                                _ => previous * current,
                            }
                    }
                    Gate::InstanceLeft | Gate::InstanceRight => {
                        let public = meta.query_instance(instance, Rotation::cur());
                        q_enabled
                            * match gate {
                                Gate::InstanceLeft => public * previous,
                                _ => previous * public,
                            }
                    }
                    Gate::FixedLeft | Gate::FixedRight | Gate::CompoundFixed => {
                        let coefficient = meta.query_fixed(fixed);
                        q_enabled
                            * match gate {
                                Gate::FixedLeft => coefficient * previous,
                                Gate::FixedRight => previous * coefficient,
                                _ => {
                                    (coefficient.clone() * coefficient.clone() - coefficient)
                                        * previous
                                }
                            }
                    }
                    Gate::LiteralZero => q_enabled * (Expression::Constant(Fp::ZERO) * previous),
                    Gate::ScaledZero => q_enabled * (previous * Fp::ZERO),
                    Gate::FirstMasked => {
                        let q_first = meta.query_selector(first);
                        q_enabled * (Expression::Constant(Fp::ONE) - q_first) * previous
                    }
                    Gate::FirstUnmasked => q_enabled * previous,
                };
                vec![expression]
            });
        }
        meta.create_gate("independent invalid gate", |meta| {
            let q = meta.query_selector(invalid);
            let current = meta.query_advice(advice, Rotation::cur());
            vec![q * (current - Expression::Constant(Fp::ONE))]
        });

        PoisonConfig {
            advice,
            fixed,
            enabled,
            first,
            invalid,
            usable_rows: (1 << K) - (meta.blinding_factors() + 1),
        }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "all usable rows",
            |mut region| {
                config.first.enable(&mut region, 0)?;
                for row in 0..config.usable_rows {
                    region.assign_advice(
                        || "witness",
                        config.advice,
                        row,
                        || Value::known(self.witness),
                    )?;
                    region.assign_fixed(
                        || "coefficient",
                        config.fixed,
                        row,
                        || Value::known(self.coefficient),
                    )?;
                    if row == 0 || matches!(self.gate, Gate::FirstMasked | Gate::FirstUnmasked) {
                        config.enabled[self.gate as usize].enable(&mut region, row)?;
                    }
                }
                if self.invalid {
                    config.invalid.enable(&mut region, 1)?;
                }
                Ok(())
            },
        )
    }
}

fn verify<P: FloorPlanner>(
    gate: Gate,
    witness: Fp,
    coefficient: Fp,
    invalid: bool,
) -> Result<(), Vec<VerifyFailure>> {
    let mut meta = ConstraintSystem::default();
    let config = PoisonCircuit::<P>::configure(&mut meta);
    let circuit = PoisonCircuit::<P> {
        gate,
        witness,
        coefficient,
        invalid,
        planner: PhantomData,
    };
    MockProver::run(K, &circuit, vec![vec![witness; config.usable_rows]])
        .unwrap()
        .verify()
}

fn poisoned(gate: Gate) -> VerifyFailure {
    VerifyFailure::ConstraintPoisoned {
        constraint: ((gate as usize, gate.name()).into(), 0, "").into(),
    }
}

fn boundary_failures(gate: Gate) -> Vec<VerifyFailure> {
    vec![
        // The ownership check also reports the relative query before the region;
        // poison must still be reported independently of this existing failure.
        VerifyFailure::CellBeforeRegion {
            region: (0, "all usable rows").into(),
            column: (crate::plonk::Any::Advice, 0).into(),
            offset: -1,
        },
        poisoned(gate),
    ]
}

fn witness_zero_does_not_mask_poison<P: FloorPlanner>(gates: &[Gate]) {
    // At usable row zero, the previous-row query wraps to the last, poisoned row.
    // The result must not depend on the current advice or instance value, or on
    // which side of the multiplication contains the poisoned query.
    for &gate in gates {
        for witness in [Fp::ZERO, Fp::ONE] {
            assert_eq!(
                verify::<P>(gate, witness, Fp::ONE, false),
                Err(boundary_failures(gate)),
                "{gate:?}, witness {witness:?}",
            );
        }
    }
}

#[test]
fn advice_zero_does_not_mask_poison() {
    let gates = [Gate::AdviceLeft, Gate::AdviceRight];
    witness_zero_does_not_mask_poison::<SimpleFloorPlanner>(&gates);
    witness_zero_does_not_mask_poison::<V1>(&gates);
}

#[test]
fn instance_zero_does_not_mask_poison() {
    let gates = [Gate::InstanceLeft, Gate::InstanceRight];
    witness_zero_does_not_mask_poison::<SimpleFloorPlanner>(&gates);
    witness_zero_does_not_mask_poison::<V1>(&gates);
}

fn fixed_zero_masks_poison<P: FloorPlanner>() {
    for gate in [Gate::FixedLeft, Gate::FixedRight, Gate::CompoundFixed] {
        let zero_coefficient = if matches!(gate, Gate::CompoundFixed) {
            // f * f - f is zero at f = 1, without a literal zero operand.
            Fp::ONE
        } else {
            Fp::ZERO
        };
        for witness in [Fp::ZERO, Fp::ONE] {
            assert_eq!(verify::<P>(gate, witness, zero_coefficient, false), Ok(()));
            assert_eq!(
                verify::<P>(gate, witness, Fp::from(2), false),
                Err(boundary_failures(gate)),
            );
        }
    }
    for gate in [Gate::LiteralZero, Gate::ScaledZero] {
        assert_eq!(verify::<P>(gate, Fp::ONE, Fp::ONE, false), Ok(()));
    }
}

#[test]
fn fixed_computed_and_literal_zero_mask_poison() {
    fixed_zero_masks_poison::<SimpleFloorPlanner>();
    fixed_zero_masks_poison::<V1>();
}

fn previous_row_needs_first_row_mask<P: FloorPlanner>() {
    // Regression for #533: q_enabled is enabled on every usable row, including
    // row zero. Only (1 - q_first) excludes its unusable previous-row query.
    assert_eq!(
        verify::<P>(Gate::FirstMasked, Fp::ZERO, Fp::ONE, false),
        Ok(()),
    );
    assert_eq!(
        verify::<P>(Gate::FirstUnmasked, Fp::ZERO, Fp::ONE, false),
        Err(boundary_failures(Gate::FirstUnmasked)),
    );
}

#[test]
fn first_row_fixed_mask_allows_previous_row_gate_on_all_usable_rows() {
    previous_row_needs_first_row_mask::<SimpleFloorPlanner>();
    previous_row_needs_first_row_mask::<V1>();
}

fn independent_failure_is_preserved<P: FloorPlanner>() {
    for gate in [Gate::FixedLeft, Gate::AdviceLeft] {
        let failures = verify::<P>(gate, Fp::ZERO, Fp::ZERO, true).unwrap_err();
        assert!(failures.iter().any(|failure| matches!(
            failure,
            VerifyFailure::ConstraintNotSatisfied { constraint, .. }
                if constraint == &((Gate::ALL.len(), "independent invalid gate").into(), 0, "").into()
        )));
        if matches!(gate, Gate::AdviceLeft) {
            for failure in boundary_failures(gate) {
                assert!(failures.contains(&failure));
            }
            assert_eq!(failures.len(), 3);
        } else {
            assert_eq!(failures.len(), 1);
        }
    }
}

#[test]
fn poison_masks_do_not_hide_independent_constraint_failures() {
    independent_failure_is_preserved::<SimpleFloorPlanner>();
    independent_failure_is_preserved::<V1>();
}

/// A lookup with no selector, which reads the row after each usable row.
struct UnselectedLookup<P>(PhantomData<P>);

impl<P: FloorPlanner> Circuit<Fp> for UnselectedLookup<P> {
    type Config = (Column<Advice>, TableColumn);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Self(PhantomData)
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let table = meta.lookup_table_column();
        meta.lookup(|cells| vec![(cells.query_advice(advice, Rotation::next()), table)]);
        (advice, table)
    }

    fn synthesize(
        &self,
        (advice, table): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let zero = || Value::known(Fp::ZERO);
        layouter.assign_table(
            || "table",
            |mut cells| cells.assign_cell(|| "zero", table, 0, zero),
        )?;
        layouter.assign_region(
            || "region",
            |mut region| region.assign_advice(|| "zero", advice, 0, zero).map(|_| ()),
        )
    }
}

fn unselected_lookup<P: FloorPlanner>() -> MockProver<Fp> {
    MockProver::run(K, &UnselectedLookup::<P>(PhantomData), vec![]).unwrap()
}

#[test]
fn lookup_of_a_blinded_row_is_reported() {
    for prover in [
        unselected_lookup::<SimpleFloorPlanner>(),
        unselected_lookup::<V1>(),
    ] {
        assert_eq!(
            prover.verify(),
            Err(vec![VerifyFailure::Lookup {
                lookup_index: 0,
                location: FailureLocation::OutsideRegion {
                    row: prover.usable_rows.end - 1,
                },
            }])
        );
    }
}

#[test]
#[should_panic(expected = "circuit was not satisfied")]
fn lookup_of_a_blinded_row_is_rendered() {
    unselected_lookup::<SimpleFloorPlanner>().assert_satisfied();
}
