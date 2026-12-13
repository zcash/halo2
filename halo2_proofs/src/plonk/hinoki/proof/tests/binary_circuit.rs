use super::{Key, OpeningProfile, Proof};
use crate::{
    circuit::{
        binary::{SegmentInput, SegmentOutput, WordAdditions},
        Layouter, SimpleFloorPlanner, Value,
    },
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Instance},
};
use pasta_curves::pallas::Base as Fp;

fn configure(meta: &mut ConstraintSystem<Fp>) -> (Column<Advice>, Column<Instance>) {
    let advice = meta.advice_column();
    let instance = meta.instance_column();
    meta.enable_equality(advice);
    meta.enable_equality(instance);
    (advice, instance)
}

/// The AND of two bit cells, which is the public input. The arithmetic circuit
/// has no gate: the binary circuit computes the output cell.
#[derive(Default)]
struct And([Value<bool>; 2]);

impl Circuit<Fp> for And {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self::default()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        configure(meta)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let operands = layouter.assign_region(
            || "operands",
            |mut region| {
                (0..2)
                    .map(|offset| {
                        region.assign_advice(
                            || "bit",
                            advice,
                            offset,
                            || self.0[offset].map(|bit| Fp::from(u64::from(bit))),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        let outputs = layouter.assign_segment(
            || "and",
            WordAdditions::default(),
            &[
                SegmentInput::from_cell(&|| "left".into(), &operands[0], 1),
                SegmentInput::from_cell(&|| "right".into(), &operands[1], 1),
            ],
            |mut segment, inputs| {
                let output = segment.and(&inputs[0][0], &inputs[1][0])?;
                Ok(vec![SegmentOutput::new(|| "output".into(), &[output])])
            },
        )?;
        let output = layouter.assign_region(
            || "output",
            |mut region| region.assign_advice_from_bits(|| "output", advice, 0, &outputs[0]),
        )?;
        layouter.constrain_instance(output.cell(), instance, 0)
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

fn check_binary_binding(ladder: &str) {
    let key = Key::from_circuit_with_binary(
        &And::default(),
        b"test circuit",
        None,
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
    let circuit = And([Value::known(true); 2]);
    let proof = key.prove_circuit(&circuit, &[&one]).unwrap();
    let proof = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[&one], &proof));
    assert!(!key.verify(&[&zero], &proof));

    // The output cell is the AND of the operands, so no witness has it equal a
    // public input of zero, and the prover stops.
    assert!(key.prove_circuit(&circuit, &[&zero]).is_err());
}
