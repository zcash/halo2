//! Rehashed note membership and integer value balance for IronwoodJoinSplit.

use alloc::vec::Vec;

use ff::Field;
use halo2_gadgets::{
    poseidon::{
        primitives::{ConstantLength, P128Pow5T3},
        Hash, Pow5Chip, Pow5Config,
    },
    utilities::{
        cond_swap::{CondSwapChip, CondSwapConfig, CondSwapInstructions},
        decompose_running_sum::RunningSumConfig,
    },
};
use halo2_proofs::{
    circuit::{Layouter, Region, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Instance, Selector},
    poly::Rotation,
};
use orchard::constants::L_VALUE;

use super::{witness::Witness, Cell, Fp};

const WIDTH: usize = 3;
const RATE: usize = 2;

/// The fixture models a 256-bit transaction digest as two 128-bit Fp words.
const DIGEST_WORDS: usize = 2;

#[derive(Clone)]
pub(super) struct Config {
    witness: Column<Advice>,
    public: Column<Instance>,
    poseidon: Pow5Config<Fp, WIDTH, RATE>,
    swap: CondSwapConfig,
    membership: Selector,
    pub(super) balance: BalanceConfig,
}

impl Config {
    pub(super) fn configure(meta: &mut ConstraintSystem<Fp>) -> Self {
        let witness = meta.advice_column();
        let public = meta.instance_column();
        meta.enable_equality(witness);
        meta.enable_equality(public);
        let state = core::array::from_fn(|_| meta.advice_column());
        let partial_sbox = meta.advice_column();
        let rc_a = core::array::from_fn(|_| meta.fixed_column());
        let rc_b = core::array::from_fn(|_| meta.fixed_column());
        let poseidon = Pow5Chip::configure::<P128Pow5T3>(meta, state, partial_sbox, rc_a, rc_b);
        let swap_columns = core::array::from_fn(|_| meta.advice_column());
        for column in swap_columns.iter().skip(1).copied() {
            meta.enable_equality(column);
        }
        let swap = CondSwapChip::configure(meta, swap_columns);
        let membership = meta.selector();
        meta.create_gate("nonzero input requires membership", |meta| {
            let q = meta.query_selector(membership);
            let value = meta.query_advice(witness, Rotation::cur());
            let root = meta.query_advice(witness, Rotation::next());
            let anchor = meta.query_advice(witness, Rotation(2));
            [q * value * (root - anchor)]
        });
        let balance = BalanceConfig::configure(meta);
        Self {
            witness,
            public,
            poseidon,
            swap,
            membership,
            balance,
        }
    }

    pub(super) fn bind_digest(&self, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        // No arithmetic constraint reads the digest, so the relation alone
        // accepts any value, as `MockProver` shows. The verifier hashes every
        // public input into the proof transcript. Chosen-message
        // signature-of-knowledge security is a separate proof obligation.
        layouter.assign_region(
            || "transaction digest",
            |mut region| {
                for row in 0..DIGEST_WORDS {
                    region.assign_advice_from_instance(
                        || "transaction digest word",
                        self.public,
                        row,
                        self.witness,
                        row,
                    )?;
                }
                Ok(())
            },
        )
    }

    pub(super) fn hash<const N: usize>(
        &self,
        mut layouter: impl Layouter<Fp>,
        message: [Cell; N],
    ) -> Result<Cell, Error> {
        let chip = Pow5Chip::construct(self.poseidon.clone());
        let hash = Hash::<Fp, _, P128Pow5T3, ConstantLength<N>, WIDTH, RATE>::init(
            chip,
            layouter.namespace(|| "Poseidon initialization"),
        )?;
        hash.hash(layouter.namespace(|| "Poseidon hash"), message)
    }

    pub(super) fn domain(
        &self,
        mut layouter: impl Layouter<Fp>,
        value: u64,
    ) -> Result<Cell, Error> {
        layouter.assign_region(
            || "hash domain",
            |mut region| {
                region.assign_advice_from_constant(|| "domain", self.witness, 0, Fp::from(value))
            },
        )
    }

    pub(super) fn load(
        &self,
        mut layouter: impl Layouter<Fp>,
        value: Value<Fp>,
    ) -> Result<Cell, Error> {
        layouter.assign_region(
            || "note witness",
            |mut region| region.witness(|| "note witness", self.witness, 0, || value),
        )
    }

    pub(super) fn merkle_parent(
        &self,
        mut layouter: impl Layouter<Fp>,
        domain: u64,
        child: Cell,
        sibling: Value<Fp>,
        is_right: Value<bool>,
    ) -> Result<Cell, Error> {
        let swap = CondSwapChip::construct(self.swap.clone());
        let (left, right) = swap.swap(
            layouter.namespace(|| "path position"),
            (child, sibling),
            is_right,
        )?;
        let domain = self.domain(layouter.namespace(|| "node domain"), domain)?;
        self.hash(
            layouter.namespace(|| "Merkle parent"),
            [domain, left, right],
        )
    }

    /// Check the computed root for every input with nonzero value.
    pub(super) fn require_membership(
        &self,
        mut layouter: impl Layouter<Fp>,
        value: &Cell,
        root: &Cell,
        anchor: (Column<Instance>, usize),
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "input membership",
            |mut region| {
                self.membership.enable(&mut region, 0)?;
                value.copy_advice(|| "input value", &mut region, self.witness, 0)?;
                root.copy_advice(|| "computed root", &mut region, self.witness, 1)?;
                region.assign_advice_from_instance(
                    || "public anchor",
                    anchor.0,
                    anchor.1,
                    self.witness,
                    2,
                )?;
                Ok(())
            },
        )
    }
}

/// Two-bit windows exactly divide the Orchard note value width.
const WINDOW_BITS: usize = 2;
const PUBLIC_IN: usize = 0;
const PUBLIC_OUT: usize = 1;

#[derive(Clone, Debug)]
pub(super) struct BalanceConfig {
    input: Column<Advice>,
    output: Column<Advice>,
    sum: Column<Advice>,
    balance: Column<Instance>,
    step: Selector,
    range: RunningSumConfig<Fp, WINDOW_BITS>,
}

impl BalanceConfig {
    pub(super) fn configure(meta: &mut ConstraintSystem<Fp>) -> Self {
        let input = meta.advice_column();
        let output = meta.advice_column();
        let sum = meta.advice_column();
        let balance = meta.instance_column();
        for column in [input, output, sum] {
            meta.enable_equality(column);
        }
        meta.enable_equality(balance);
        let constants = meta.fixed_column();
        meta.enable_constant(constants);

        let step = meta.selector();
        meta.create_gate("join-split balance", |meta| {
            let step = meta.query_selector(step);
            let input = meta.query_advice(input, Rotation::cur());
            let output = meta.query_advice(output, Rotation::cur());
            let before = meta.query_advice(sum, Rotation::cur());
            let after = meta.query_advice(sum, Rotation::next());
            [step * (before + input - output - after)]
        });
        let range_step = meta.selector();
        let range_words = meta.advice_column();
        let range = RunningSumConfig::configure(meta, range_step, range_words);
        Self {
            input,
            output,
            sum,
            balance,
            step,
            range,
        }
    }

    /// Enforce public inputs plus note inputs equal public outputs plus note outputs.
    pub(super) fn enforce(
        &self,
        mut layouter: impl Layouter<Fp>,
        inputs: &[Cell],
        outputs: &[Cell],
    ) -> Result<(), Error> {
        let (public_in, public_out) = layouter.assign_region(
            || "public values in and out",
            |mut region| {
                let public_in = region.assign_advice_from_instance(
                    || "public value in",
                    self.balance,
                    PUBLIC_IN,
                    self.input,
                    0,
                )?;
                let public_out = region.assign_advice_from_instance(
                    || "public value out",
                    self.balance,
                    PUBLIC_OUT,
                    self.output,
                    0,
                )?;
                Ok((public_in, public_out))
            },
        )?;
        let inputs: Vec<_> = inputs.iter().chain([&public_in]).collect();
        let outputs: Vec<_> = outputs.iter().chain([&public_out]).collect();
        for value in inputs.iter().chain(&outputs) {
            layouter.assign_region(
                || "unsigned value",
                |mut region| {
                    self.range.copy_decompose(
                        &mut region,
                        0,
                        (*value).clone(),
                        true,
                        L_VALUE,
                        L_VALUE / WINDOW_BITS,
                    )?;
                    Ok(())
                },
            )?;
        }

        // Even at the circuit's row limit, summing 64-bit values cannot
        // wrap around Fp. Equality here therefore means integer equality.
        layouter.assign_region(
            || "sum join-split values",
            |mut region| {
                let mut sum =
                    region.assign_advice_from_constant(|| "initial sum", self.sum, 0, Fp::ZERO)?;
                for row in 0..inputs.len().max(outputs.len()) {
                    self.step.enable(&mut region, row)?;
                    let input =
                        copy_or_zero(&mut region, self.input, row, inputs.get(row).copied())?;
                    let output =
                        copy_or_zero(&mut region, self.output, row, outputs.get(row).copied())?;
                    let next_sum =
                        sum.value().copied() + input.value().copied() - output.value().copied();
                    sum = region.witness(|| "running sum", self.sum, row + 1, || next_sum)?;
                }
                region.constrain_constant(sum.cell(), Fp::ZERO)
            },
        )
    }
}

fn copy_or_zero(
    region: &mut Region<'_, Fp>,
    column: Column<Advice>,
    row: usize,
    cell: Option<&Cell>,
) -> Result<Cell, Error> {
    match cell {
        Some(cell) => cell.copy_advice(|| "note value", region, column, row),
        None => region.assign_advice_from_constant(|| "absent note", column, row, Fp::ZERO),
    }
}

mod balance_tests {
    use super::*;
    use ff::PrimeField;
    use halo2_proofs::plonk::fri::{FriParameters, LookupArgument, ReferenceKey};
    use halo2_proofs::{circuit::SimpleFloorPlanner, dev::MockProver, plonk::Circuit};
    use orchard::value::NoteValue;

    const ROW_LOG: u32 = 9;
    const BLOWUP_LOG: u32 = 2;
    const QUERY_COUNT: usize = 8;
    const INPUT_AMOUNT: u64 = 9;
    const OUTPUT_AMOUNT: u64 = 4;

    #[derive(Clone)]
    struct BalanceFixture {
        inputs: Vec<Value<Fp>>,
        outputs: Vec<Value<Fp>>,
    }

    impl BalanceFixture {
        fn new(inputs: &[NoteValue], outputs: &[NoteValue]) -> Self {
            let values = |values: &[NoteValue]| {
                values
                    .iter()
                    .map(|v| Value::known(Fp::from(v.inner())))
                    .collect()
            };
            Self {
                inputs: values(inputs),
                outputs: values(outputs),
            }
        }
    }

    impl Circuit<Fp> for BalanceFixture {
        type Config = BalanceConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                inputs: alloc::vec![Value::unknown(); self.inputs.len()],
                outputs: alloc::vec![Value::unknown(); self.outputs.len()],
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            BalanceConfig::configure(meta)
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            let (inputs, outputs) = layouter.assign_region(
                || "note value fixtures",
                |mut region| {
                    let mut assign = |column, values: &[Value<Fp>]| {
                        values
                            .iter()
                            .enumerate()
                            .map(|(row, &value)| region.witness(|| "value", column, row, || value))
                            .collect::<Result<Vec<_>, _>>()
                    };
                    Ok((
                        assign(config.input, &self.inputs)?,
                        assign(config.output, &self.outputs)?,
                    ))
                },
            )?;
            config.enforce(layouter, &inputs, &outputs)
        }
    }

    #[test]
    fn proves_balance_with_an_independent_verifier_key() {
        let input = NoteValue::from_raw(INPUT_AMOUNT);
        let output = NoteValue::from_raw(OUTPUT_AMOUNT);
        let fixture = BalanceFixture::new(&[input, input], &[output, output]);
        let instances = public_values(2, 12);
        let key_instances = public_values(0, 0);
        let empty_shape = BalanceFixture::new(&[NoteValue::ZERO; 2], &[NoteValue::ZERO; 2]);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture(
            &MockProver::run(ROW_LOG, &empty_shape, key_instances).unwrap(),
            params,
            1 << ROW_LOG,
            1 << ROW_LOG,
            LookupArgument::Permutation,
        )
        .unwrap();
        let proof_fixture = MockProver::run(ROW_LOG, &fixture, instances.clone()).unwrap();
        let proof = key.prove_fixture(&proof_fixture, &instances).unwrap();
        assert!(key.verify(&instances, &proof));
        assert!(!key.verify(&public_values(2, 11), &proof));
        // The proof binds both amounts, even for the same net value.
        assert!(!key.verify(&public_values(3, 13), &proof));
    }

    fn public_values(input: u64, output: u64) -> Vec<Vec<Fp>> {
        alloc::vec![alloc::vec![Fp::from(input), Fp::from(output)]]
    }

    #[test]
    fn constrains_unsigned_values_and_public_balance() {
        let value = NoteValue::from_raw(INPUT_AMOUNT);
        for (inputs, outputs, public) in [
            (
                alloc::vec![value],
                alloc::vec![],
                public_values(0, INPUT_AMOUNT),
            ),
            (
                alloc::vec![],
                alloc::vec![value],
                public_values(INPUT_AMOUNT, 0),
            ),
        ] {
            let fixture = BalanceFixture::new(&inputs, &outputs);
            MockProver::run(ROW_LOG, &fixture, public)
                .unwrap()
                .assert_satisfied();
        }

        let empty = BalanceFixture::new(&[], &[]);
        let too_large = Fp::from_u128(1u128 << L_VALUE);
        for invalid in [-Fp::ONE, too_large] {
            let instances = alloc::vec![alloc::vec![invalid, invalid]];
            assert!(MockProver::run(ROW_LOG, &empty, instances)
                .unwrap()
                .verify()
                .is_err());

            let fixture = BalanceFixture {
                inputs: alloc::vec![Value::known(invalid)],
                outputs: alloc::vec![Value::known(invalid)],
            };
            assert!(MockProver::run(ROW_LOG, &fixture, public_values(0, 0))
                .unwrap()
                .verify()
                .is_err());
        }
        assert!(MockProver::run(ROW_LOG, &empty, public_values(1, 0))
            .unwrap()
            .verify()
            .is_err());
    }
}
