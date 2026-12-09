//! A Pallas chip for point witnessing and complete addition.

use halo2_proofs::{
    circuit::{Chip, Layouter, Value},
    plonk::{Advice, Column, ConstraintSystem, Error},
};
use pasta_curves::pallas;

use super::{add, witness_point, EccPoint};

/// Configuration for [`CompleteAddChip`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteAddConfig {
    point: witness_point::PointConfig,
    pub(super) add: add::Config,
}

/// A chip for witnessing Pallas points and adding them, including the identity.
///
/// This chip uses nine advice columns. It configures no lookup tables and
/// allocates no fixed columns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteAddChip {
    config: CompleteAddConfig,
}

impl Chip<pallas::Base> for CompleteAddChip {
    type Config = CompleteAddConfig;
    type Loaded = ();

    fn config(&self) -> &Self::Config {
        &self.config
    }

    fn loaded(&self) -> &Self::Loaded {
        &()
    }
}

impl CompleteAddChip {
    /// Configures point witnessing and complete addition.
    ///
    /// The first four advice columns carry point coordinates and become
    /// equality-enabled. The remaining five carry the addition witnesses.
    pub fn configure(
        meta: &mut ConstraintSystem<pallas::Base>,
        advices: [Column<Advice>; 9],
    ) -> CompleteAddConfig {
        let [x_p, y_p, x_qr, y_qr, lambda, alpha, beta, gamma, delta] = advices;
        let point = witness_point::PointConfig::configure(meta, x_p, y_p);
        let add = add::Config::configure(
            meta, x_p, y_p, x_qr, y_qr, lambda, alpha, beta, gamma, delta,
        );
        CompleteAddConfig { point, add }
    }

    /// Constructs the chip from its configuration.
    pub fn construct(config: CompleteAddConfig) -> Self {
        Self { config }
    }

    /// Witnesses a point, representing the identity as `(0, 0)`.
    pub fn witness_point(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        value: Value<pallas::Affine>,
    ) -> Result<EccPoint, Error> {
        layouter.assign_region(
            || "witness point",
            |mut region| self.config.point.point(value, 0, &mut region),
        )
    }

    /// Witnesses a constant point, representing the identity as `(0, 0)`.
    ///
    /// The caller must enable a fixed column for constants.
    pub fn witness_point_from_constant(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        point: pallas::Affine,
    ) -> Result<EccPoint, Error> {
        layouter.assign_region(
            || "witness point (constant)",
            |mut region| self.config.point.constant_point(point, 0, &mut region),
        )
    }

    /// Performs complete point addition, returning `a + b`.
    pub fn add(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        a: &EccPoint,
        b: &EccPoint,
    ) -> Result<EccPoint, Error> {
        layouter.assign_region(
            || "complete point addition",
            |mut region| self.config.add.assign_region(a, b, 0, &mut region),
        )
    }
}

#[cfg(test)]
mod tests {
    use ff::Field;
    use group::{Curve, Group};
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::MockProver,
        plonk::{Circuit, Instance},
    };
    use pasta_curves::arithmetic::CurveAffine;

    use super::*;

    #[derive(Default)]
    struct AddCircuit {
        a: Value<pallas::Affine>,
        b: Value<pallas::Affine>,
    }

    impl Circuit<pallas::Base> for AddCircuit {
        type Config = (CompleteAddConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let advices = std::array::from_fn(|_| meta.advice_column());
            let config = CompleteAddChip::configure(meta, advices);
            assert_eq!(meta.degree(), 6);
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let instance = meta.instance_column();
            meta.enable_equality(instance);
            (config, instance)
        }

        fn synthesize(
            &self,
            (config, instance): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            let chip = CompleteAddChip::construct(config);
            let a = chip.witness_point(layouter.namespace(|| "a"), self.a)?;
            let b = chip.witness_point(layouter.namespace(|| "b"), self.b)?;
            let identity = chip.witness_point_from_constant(
                layouter.namespace(|| "identity"),
                pallas::Point::identity().to_affine(),
            )?;
            let sum = chip.add(layouter.namespace(|| "a + b"), &a, &b)?;
            let sum = chip.add(layouter.namespace(|| "sum + identity"), &sum, &identity)?;
            layouter.constrain_instance(sum.x().cell(), instance, 0)?;
            layouter.constrain_instance(sum.y().cell(), instance, 1)
        }
    }

    #[test]
    fn adds_pallas_points() {
        let p = pallas::Point::generator();
        let identity = pallas::Point::identity();
        for (a, b) in [
            (p, p.double()),
            (p, p),
            (p, -p),
            (p, identity),
            (identity, p),
            (identity, identity),
        ] {
            let circuit = AddCircuit {
                a: Value::known(a.to_affine()),
                b: Value::known(b.to_affine()),
            };
            let sum = (a + b).to_affine();
            let mut expected = Option::from(sum.coordinates()).map_or(
                vec![pallas::Base::ZERO; 2],
                |coords: pasta_curves::arithmetic::Coordinates<pallas::Affine>| {
                    vec![*coords.x(), *coords.y()]
                },
            );
            MockProver::run(5, &circuit, vec![expected.clone()])
                .unwrap()
                .assert_satisfied();

            expected[0] += pallas::Base::ONE;
            assert!(MockProver::run(5, &circuit, vec![expected])
                .unwrap()
                .verify()
                .is_err());
        }
    }
}
