//! Candidate note commitments and signed value balance for recovery tests.
//!
//! Outputs use Pasta Poseidon and one-time recipient tags. Each commitment
//! includes a uniqueness input, as an Orchard note includes rho, so that no
//! two notes share a commitment and with it a nullifier. The spending fixture
//! exercises membership in a one-level tree.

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
    circuit::{Layouter, Region, SimpleFloorPlanner, Value},
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Instance, Selector},
    poly::Rotation,
};
use orchard::{
    constants::L_VALUE,
    value::{NoteValue, Sign, ValueSum},
};

use super::{Cell, Fp};

/// Private domains for the test relation. All hash calls have a fixed length.
const OWNER_DOMAIN: u64 = 1;
pub(super) const NOTE_DOMAIN: u64 = 2;
const NULLIFIER_DOMAIN: u64 = 3;
const NODE_DOMAIN: u64 = 4;
pub(super) const WIDTH: usize = 3;
pub(super) const RATE: usize = 2;

/// The fixture models a 256-bit transaction digest as two 128-bit Fp words.
const DIGEST_WORDS: usize = 2;

#[derive(Clone)]
pub(super) struct NoteFields {
    pub(super) value: Value<NoteValue>,
    pub(super) nonce: Value<Fp>,
}

impl NoteFields {
    pub(super) fn unknown() -> Self {
        Self {
            value: Value::unknown(),
            nonce: Value::unknown(),
        }
    }
}

#[derive(Clone)]
struct Output {
    fields: NoteFields,
    owner_tag: Value<Fp>,
    /// The uniqueness input of a note that no spend accompanies.
    rho: Value<Fp>,
}

#[derive(Clone)]
struct Spend {
    fields: NoteFields,
    rho: Value<Fp>,
    secret: Value<Fp>,
    sibling: Value<Fp>,
    is_right: Value<bool>,
}

#[derive(Clone)]
struct LocalBundle {
    spend: Option<Spend>,
    output: Option<Output>,
}

#[derive(Clone)]
pub(super) struct Config {
    witness: Column<Advice>,
    public: Column<Instance>,
    poseidon: Pow5Config<Fp, WIDTH, RATE>,
    swap: CondSwapConfig,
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
        let balance = BalanceConfig::configure(meta);
        Self {
            witness,
            public,
            poseidon,
            swap,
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
            |mut region| region.assign_advice(|| "note witness", self.witness, 0, || value),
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

    /// Commit to a note under its uniqueness input. The caller makes that
    /// input unique: the nullifier of the note spent alongside, or a public
    /// value that the consensus rules never repeat.
    pub(super) fn commitment(
        &self,
        mut layouter: impl Layouter<Fp>,
        owner: Cell,
        rho: Cell,
        fields: &NoteFields,
    ) -> Result<(Cell, Cell), Error> {
        let domain = self.domain(layouter.namespace(|| "note domain"), NOTE_DOMAIN)?;
        let amount = self.load(
            layouter.namespace(|| "note value"),
            fields.value.map(|value| Fp::from(value.inner())),
        )?;
        let nonce = self.load(layouter.namespace(|| "note nonce"), fields.nonce)?;
        let cm = self.hash(
            layouter.namespace(|| "committed note"),
            [domain, owner, amount.clone(), nonce, rho],
        )?;
        Ok((cm, amount))
    }
}

impl Circuit<Fp> for LocalBundle {
    type Config = Config;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            spend: self.spend.as_ref().map(|_| Spend {
                fields: NoteFields::unknown(),
                rho: Value::unknown(),
                secret: Value::unknown(),
                sibling: Value::unknown(),
                is_right: Value::unknown(),
            }),
            output: self.output.as_ref().map(|_| Output {
                fields: NoteFields::unknown(),
                owner_tag: Value::unknown(),
                rho: Value::unknown(),
            }),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
        Config::configure(meta)
    }

    fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        config.bind_digest(layouter.namespace(|| "transaction digest"))?;
        let mut row = DIGEST_WORDS;
        let mut inputs = Vec::new();
        let mut spent = None;
        if let Some(spend) = &self.spend {
            let secret = config.load(layouter.namespace(|| "owner secret"), spend.secret)?;
            let domain = config.domain(layouter.namespace(|| "owner domain"), OWNER_DOMAIN)?;
            let owner =
                config.hash(layouter.namespace(|| "owner tag"), [domain, secret.clone()])?;
            let rho = config.load(layouter.namespace(|| "spent note rho"), spend.rho)?;
            let (cm, value) = config.commitment(
                layouter.namespace(|| "spent note"),
                owner,
                rho,
                &spend.fields,
            )?;
            inputs.push(value);

            let domain =
                config.domain(layouter.namespace(|| "nullifier domain"), NULLIFIER_DOMAIN)?;
            let nf = config.hash(
                layouter.namespace(|| "new note nullifier"),
                [domain, secret, cm.clone()],
            )?;
            let root = config.merkle_parent(
                layouter.namespace(|| "note membership"),
                NODE_DOMAIN,
                cm,
                spend.sibling,
                spend.is_right,
            )?;
            layouter.constrain_instance(root.cell(), config.public, row)?;
            layouter.constrain_instance(nf.cell(), config.public, row + 1)?;
            row += 2;
            spent = Some(nf);
        }

        let mut outputs = Vec::new();
        if let Some(output) = &self.output {
            let owner = config.load(layouter.namespace(|| "recipient tag"), output.owner_tag)?;
            // A note created alongside a spend takes that spend's nullifier,
            // as in Orchard. A bundle that only creates a note exposes the
            // input, and the consensus rules keep it unique.
            let rho = match spent {
                Some(nullifier) => nullifier,
                None => {
                    let rho = config.load(layouter.namespace(|| "output rho"), output.rho)?;
                    layouter.constrain_instance(rho.cell(), config.public, row + 1)?;
                    rho
                }
            };
            let (cm, value) = config.commitment(
                layouter.namespace(|| "new output"),
                owner,
                rho,
                &output.fields,
            )?;
            outputs.push(value);
            layouter.constrain_instance(cm.cell(), config.public, row)?;
        }
        config.balance.enforce(layouter, &inputs, &outputs)
    }
}

/// Two-bit windows exactly divide the Orchard note value width.
const WINDOW_BITS: usize = 2;
const BALANCE_ROW: usize = 0;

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
        meta.create_gate("signed bundle balance", |meta| {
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

    /// Copy the very cells whose values are committed by the note gadgets.
    /// The caller determines the number of inputs and outputs in the circuit shape.
    pub(super) fn enforce(
        &self,
        mut layouter: impl Layouter<Fp>,
        inputs: &[Cell],
        outputs: &[Cell],
    ) -> Result<(), Error> {
        for value in inputs.iter().chain(outputs) {
            layouter.assign_region(
                || "unsigned note value",
                |mut region| {
                    self.range.copy_decompose(
                        &mut region,
                        0,
                        value.clone(),
                        true,
                        L_VALUE,
                        L_VALUE / WINDOW_BITS,
                    )?;
                    Ok(())
                },
            )?;
        }
        // The number of summands is bounded by the row limit over Fp, so
        // the integer sum of 64-bit values cannot wrap around the field.
        let total = layouter.assign_region(
            || "sum recovered inputs and committed outputs",
            |mut region| {
                let mut sum =
                    region.assign_advice_from_constant(|| "initial sum", self.sum, 0, Fp::ZERO)?;
                for row in 0..inputs.len().max(outputs.len()) {
                    self.step.enable(&mut region, row)?;
                    let input = copy_or_zero(&mut region, self.input, row, inputs.get(row))?;
                    let output = copy_or_zero(&mut region, self.output, row, outputs.get(row))?;
                    let next_sum =
                        sum.value().copied() + input.value().copied() - output.value().copied();
                    sum = region.assign_advice(|| "running sum", self.sum, row + 1, || next_sum)?;
                }
                Ok(sum)
            },
        )?;
        layouter.constrain_instance(total.cell(), self.balance, BALANCE_ROW)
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

pub(super) fn public_balance(balance: ValueSum) -> Vec<Vec<Fp>> {
    let (magnitude, sign) = balance.magnitude_sign();
    let magnitude = Fp::from(magnitude);
    let value = match sign {
        Sign::Positive => magnitude,
        Sign::Negative => -magnitude,
    };
    alloc::vec![alloc::vec![value]]
}

mod output_tests {
    use alloc::vec;
    use proptest::prelude::*;

    use super::*;
    use ff::FromUniformBytes;
    use halo2_gadgets::poseidon::primitives;
    use halo2_proofs::dev::MockProver;
    use halo2_proofs::plonk::fri::{FriParameters, LookupArgument, ReferenceKey, ReferenceProof};
    use orchard::value::testing::arb_positive_note_value;

    const CASES: u32 = 2;
    const ROW_LOG: u32 = 9;
    const BLOWUP_LOG: u32 = 2;
    const QUERY_COUNT: usize = 8;
    const AMOUNT_LIMIT: u64 = 10;

    fn hash<const N: usize>(values: [Fp; N]) -> Fp {
        primitives::Hash::<Fp, P128Pow5T3, ConstantLength<N>, WIDTH, RATE>::init().hash(values)
    }

    fn prove(circuit: &LocalBundle, instances: Vec<Vec<Fp>>) -> (ReferenceKey, ReferenceProof) {
        let fixture = MockProver::run(ROW_LOG, circuit, instances.clone()).unwrap();
        let masked = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture(
            &fixture,
            masked,
            1 << ROW_LOG,
            1 << ROW_LOG,
            LookupArgument::Permutation,
        )
        .unwrap();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        assert!(key.verify(&instances, &proof));
        (key, proof)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(CASES))]

        #[test]
        fn proves_creation_then_recipient_spend(
            amount in arb_positive_note_value(AMOUNT_LIMIT),
            secret_bytes in any::<[u8; 64]>(),
            nonce_bytes in any::<[u8; 64]>(),
            sibling_bytes in any::<[u8; 64]>(),
            rho_bytes in any::<[u8; 64]>(),
            is_right in any::<bool>(),
        ) {
            let secret = Fp::from_uniform_bytes(&secret_bytes);
            let nonce = Fp::from_uniform_bytes(&nonce_bytes);
            let sibling = Fp::from_uniform_bytes(&sibling_bytes);
            let rho = Fp::from_uniform_bytes(&rho_bytes);
            let owner = hash([Fp::from(OWNER_DOMAIN), secret]);
            let commitment = hash([Fp::from(NOTE_DOMAIN), owner, Fp::from(amount.inner()), nonce, rho]);
            let nullifier = hash([Fp::from(NULLIFIER_DOMAIN), secret, commitment]);
            let (left, right) = if is_right { (sibling, commitment) } else { (commitment, sibling) };
            let anchor = hash([Fp::from(NODE_DOMAIN), left, right]);
            let fields = NoteFields { value: Value::known(amount), nonce: Value::known(nonce) };
            let create = LocalBundle { spend: None, output: Some(Output { fields: fields.clone(), owner_tag: Value::known(owner), rho: Value::known(rho) }) };
            let mut create_public = vec![vec![Fp::ZERO, Fp::ZERO, commitment, rho]];
            create_public.extend(public_balance(NoteValue::ZERO - amount));
            prove(&create, create_public.clone());
            // The commitment opens under its own uniqueness input alone.
            create_public[0][3] += Fp::ONE;
            prop_assert!(MockProver::run(ROW_LOG, &create, create_public).unwrap().verify().is_err());

            let spend = LocalBundle {
                spend: Some(Spend { fields, rho: Value::known(rho), secret: Value::known(secret), sibling: Value::known(sibling), is_right: Value::known(is_right) }),
                output: None,
            };
            let mut spend_public = vec![vec![Fp::ONE, Fp::ZERO, anchor, nullifier]];
            spend_public.extend(public_balance(amount - NoteValue::ZERO));
            let (key, proof) = prove(&spend, spend_public.clone());

            let mut other_transaction = spend_public.clone();
            other_transaction[0][0] += Fp::ONE;
            prop_assert!(!key.verify(&other_transaction, &proof));
            let mut wrong_owner = spend.clone();
            wrong_owner.spend.as_mut().unwrap().secret = Value::known(secret + Fp::ONE);
            prop_assert!(MockProver::run(ROW_LOG, &wrong_owner, spend_public).unwrap().verify().is_err());
        }
    }
}

mod balance_tests {
    use super::*;
    use halo2_proofs::dev::MockProver;
    use halo2_proofs::plonk::fri::{FriParameters, LookupArgument, ReferenceKey};

    const ROW_LOG: u32 = 8;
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
                            .map(|(row, &value)| {
                                region.assign_advice(|| "value", column, row, || value)
                            })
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
        let instances = public_balance(((input - output) + (input - output)).unwrap());
        let key_instances = public_balance(NoteValue::ZERO - NoteValue::ZERO);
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
        assert!(!key.verify(&public_balance(input - output), &proof));
    }

    #[test]
    fn constrains_unsigned_values_and_both_balance_signs() {
        let value = NoteValue::from_raw(INPUT_AMOUNT);
        for (inputs, outputs) in [
            (alloc::vec![value], alloc::vec![]),
            (alloc::vec![], alloc::vec![value]),
        ] {
            let balance = inputs.first().copied().unwrap_or(NoteValue::ZERO)
                - outputs.first().copied().unwrap_or(NoteValue::ZERO);
            let fixture = BalanceFixture::new(&inputs, &outputs);
            let prover = MockProver::run(ROW_LOG, &fixture, public_balance(balance)).unwrap();
            assert!(prover.verify().is_ok());
        }

        let invalid = -Fp::ONE;
        let fixture = BalanceFixture {
            inputs: alloc::vec![Value::known(invalid)],
            outputs: alloc::vec![],
        };
        let prover = MockProver::run(ROW_LOG, &fixture, alloc::vec![alloc::vec![invalid]]).unwrap();
        assert!(prover.verify().is_err());
    }
}
