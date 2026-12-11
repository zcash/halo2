use super::{
    fp64_proof::{Fp64Key, Fp64Proof},
    Key, OpeningProfile, Proof,
};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::BinaryCircuitBuilder, Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

// Halo2 only copies the third cell to the instance. The AND is enforced by BitZ.
#[derive(Default)]
struct Cells([bool; 3]);

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        (advice, instance)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let output = layouter.assign_region(
            || "binary inputs and output",
            |mut region| {
                let assign = |region: &mut crate::circuit::Region<'_, Fp>, row: usize| {
                    region.assign_advice(
                        || "bit",
                        advice,
                        row,
                        || Value::known(Fp::from(u64::from(self.0[row]))),
                    )
                };
                assign(&mut region, 0)?;
                assign(&mut region, 1)?;
                Ok(assign(&mut region, 2)?.cell())
            },
        )?;
        layouter.constrain_instance(output, instance, 0)
    }
}

#[test]
fn binary_and_is_bound_to_halo2_cells_and_the_instance() {
    check_binary_binding("beep:6-8");
}

#[test]
fn masked_binary_and_is_bound_to_halo2_cells_and_the_instance() {
    check_binary_binding("beep-mask-gkr:6-8");
}

#[test]
fn separated_binary_claim_binds_halo2_cells() {
    let mut builder = BinaryCircuitBuilder::new();
    let left = builder.input().unwrap();
    let right = builder.input().unwrap();
    let output = builder.and(&left, &right).unwrap();
    for (row, bit) in [left, right, output].into_iter().enumerate() {
        builder.bind((0, row), &[bit]).unwrap();
    }
    let key = Fp64Key::from_circuit_with_separated_binary(
        4,
        &Cells::default(),
        b"test separated binary bindings",
        None,
        builder.build(),
        OpeningProfile {
            ladder: "beep-mask-pallas-compact:6-8",
            row_log: Some(16),
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap();
    assert_eq!(key.opening_columns(), (1, 16));
    let inputs = [true, true];
    let public = [Fp::from(1)];
    let proof = key
        .prove_circuit_with_binary(&Cells([true, true, true]), &[&public], &inputs)
        .unwrap();
    let proof = Fp64Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&public], &proof));

    let zero = [Fp::from(0)];
    // Both witnesses satisfy their own relations, but their bound bits differ.
    if let Ok(proof) = key.prove_circuit_with_binary(&Cells([true, true, false]), &[&zero], &inputs)
    {
        assert!(!key.verify(&[&zero], &proof));
    }
}

fn check_binary_binding(ladder: &str) {
    let mut builder = BinaryCircuitBuilder::new();
    let a = builder.input().unwrap();
    let b = builder.input().unwrap();
    let c = builder.and(&a, &b).unwrap();
    for (row, bit) in [a, b, c].into_iter().enumerate() {
        builder.bind((0, row), &[bit]).unwrap();
    }
    let key = Key::from_circuit_with_binary(
        4,
        &Cells::default(),
        b"test circuit",
        None,
        builder.build(),
        OpeningProfile {
            ladder,
            row_log: None,
            recursive_k: 3,
            query_grinding: 0,
            final_log: 0,
        },
    )
    .unwrap();
    let one = [Fp::from(1)];
    let zero = [Fp::from(0)];
    let cells = Cells([true, true, true]);
    let inputs = [true, true];
    let proof = key
        .prove_circuit_with_binary(&cells, &[&one], &inputs)
        .unwrap();
    let proof = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&one], &proof));
    assert!(!key.verify(&[&zero], &proof));

    // Both sides are internally consistent: only the cross-system binding fails.
    let wrong_output = Cells([true, true, false]);
    assert!(key
        .prove_circuit_with_binary(&wrong_output, &[&zero], &inputs)
        .is_err());
    assert!(key
        .prove_circuit_with_binary(&cells, &[&one], &[true])
        .is_err());
}
