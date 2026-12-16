use group::ff::Field;
#[cfg(feature = "batch")]
use halo2_proofs::plonk::BatchVerifier;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    pasta::{EqAffine, Fp},
    plonk::{
        create_proof, keygen_pk, keygen_vk, verify_proof, Advice, Circuit, Column,
        ConstraintSystem, Error, Instance, Selector, SingleVerifier, TableColumn,
    },
    poly::{commitment::Params, Rotation},
    transcript::{Blake2bRead, Blake2bWrite, Challenge255},
};
use rand_core::{Infallible, SeedableRng, TryRng};

const K: u32 = 5;

#[derive(Clone)]
struct CompatibilityCircuit {
    x: Value<Fp>,
    y: Value<Fp>,
}

#[derive(Clone)]
struct CompatibilityConfig {
    x: Column<Advice>,
    x_copy: Column<Advice>,
    y: Column<Advice>,
    sum: Column<Advice>,
    instance: Column<Instance>,
    selector: Selector,
    table: TableColumn,
}

impl Circuit<Fp> for CompatibilityCircuit {
    type Config = CompatibilityConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            x: Value::unknown(),
            y: Value::unknown(),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let x = meta.advice_column();
        let x_copy = meta.advice_column();
        let y = meta.advice_column();
        let sum = meta.advice_column();
        let instance = meta.instance_column();
        let selector = meta.selector();
        let table = meta.lookup_table_column();

        meta.enable_equality(x);
        meta.enable_equality(x_copy);
        meta.enable_equality(sum);
        meta.enable_equality(instance);

        meta.create_gate("addition", |meta| {
            let selector = meta.query_selector(selector);
            let x = meta.query_advice(x, Rotation::cur());
            let y = meta.query_advice(y, Rotation::cur());
            let sum = meta.query_advice(sum, Rotation::cur());
            vec![selector * (x + y - sum)]
        });

        meta.lookup(|meta| {
            let y = meta.query_advice(y, Rotation::cur());
            vec![(y, table)]
        });

        CompatibilityConfig {
            x,
            x_copy,
            y,
            sum,
            instance,
            selector,
            table,
        }
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_table(
            || "lookup values",
            |mut table| {
                for value in 0..=8u64 {
                    table.assign_cell(
                        || "lookup value",
                        config.table,
                        value as usize,
                        || Value::known(Fp::from(value)),
                    )?;
                }
                Ok(())
            },
        )?;

        let sum_cell = layouter.assign_region(
            || "addition witness",
            |mut region| {
                config.selector.enable(&mut region, 0)?;
                let x = region.assign_advice(|| "x", config.x, 0, || self.x)?;
                let x_copy = region.assign_advice(|| "x copy", config.x_copy, 0, || self.x)?;
                region.assign_advice(|| "y", config.y, 0, || self.y)?;
                let sum = region.assign_advice(|| "sum", config.sum, 0, || self.x + self.y)?;
                region.constrain_equal(x.cell(), x_copy.cell())?;
                Ok(sum)
            },
        )?;

        layouter.constrain_instance(sum_cell.cell(), config.instance, 0)
    }
}

// A small deterministic generator keeps the proof's blinding values stable without enabling an
// extra RNG crate feature or adding a dependency to this integration test.
#[derive(Clone)]
struct DeterministicRng(u64);

impl SeedableRng for DeterministicRng {
    type Seed = [u8; 8];

    fn from_seed(seed: Self::Seed) -> Self {
        Self(u64::from_le_bytes(seed))
    }
}

impl DeterministicRng {
    fn next(&mut self) -> u64 {
        // SplitMix64: small, reproducible, and sufficient for test-only proof randomness.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
}

impl TryRng for DeterministicRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Ok(self.next() as u32)
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Ok(self.next())
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), Self::Error> {
        for chunk in dest.chunks_mut(8) {
            let bytes = self.next().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
        Ok(())
    }
}

#[test]
fn ipa_proof_bytes_are_stable() {
    let params = Params::<EqAffine>::new(K);
    let witness_free = CompatibilityCircuit {
        x: Value::known(Fp::from(3)),
        y: Value::known(Fp::from(4)),
    }
    .without_witnesses();
    let vk = keygen_vk(&params, &witness_free).expect("keygen_vk");
    let pk = keygen_pk(&params, vk, &witness_free).expect("keygen_pk");

    let public = [Fp::from(7), Fp::from(8)];
    let circuits = [
        CompatibilityCircuit {
            x: Value::known(Fp::from(3)),
            y: Value::known(Fp::from(4)),
        },
        CompatibilityCircuit {
            x: Value::known(Fp::from(5)),
            y: Value::known(Fp::from(3)),
        },
    ];
    let instance_columns = public.iter().map(|value| vec![*value]).collect::<Vec<_>>();
    let instance_sets = instance_columns
        .iter()
        .map(|columns| [columns.as_slice()])
        .collect::<Vec<_>>();
    let instances = instance_sets
        .iter()
        .map(|columns| columns.as_slice())
        .collect::<Vec<_>>();

    let mut transcript = Blake2bWrite::<_, _, Challenge255<_>>::init(Vec::new());
    create_proof(
        &params,
        &pk,
        &circuits,
        &instances,
        DeterministicRng::from_seed(*b"halo2-v1"),
        &mut transcript,
    )
    .expect("create_proof");
    let proof = transcript.finalize();

    let mut verify_transcript = Blake2bRead::<_, _, Challenge255<_>>::init(&proof[..]);
    assert!(verify_proof(
        &params,
        pk.get_vk(),
        SingleVerifier::new(&params),
        &instances,
        &mut verify_transcript,
    )
    .is_ok());

    let changed_public = [public[0], public[1] + Fp::ONE];
    let changed_columns = changed_public
        .iter()
        .map(|value| vec![*value])
        .collect::<Vec<_>>();
    let changed_sets = changed_columns
        .iter()
        .map(|columns| [columns.as_slice()])
        .collect::<Vec<_>>();
    let changed_instances = changed_sets
        .iter()
        .map(|columns| columns.as_slice())
        .collect::<Vec<_>>();
    let mut changed_transcript = Blake2bRead::<_, _, Challenge255<_>>::init(&proof[..]);
    assert!(verify_proof(
        &params,
        pk.get_vk(),
        SingleVerifier::new(&params),
        &changed_instances,
        &mut changed_transcript,
    )
    .is_err());

    let mut truncated_transcript =
        Blake2bRead::<_, _, Challenge255<_>>::init(&proof[..proof.len() - 1]);
    assert!(verify_proof(
        &params,
        pk.get_vk(),
        SingleVerifier::new(&params),
        &instances,
        &mut truncated_transcript,
    )
    .is_err());

    #[cfg(feature = "batch")]
    {
        let mut batch = BatchVerifier::new();
        let batch_instances = instance_columns
            .iter()
            .map(|columns| vec![columns.clone()])
            .collect::<Vec<_>>();
        batch.add_proof(batch_instances, proof.clone());
        assert!(batch.finalize(&params, pk.get_vk()));
    }

    let digest = blake2b_simd::Params::new()
        .hash_length(32)
        .hash(&proof)
        .to_hex()
        .to_string();
    assert_eq!(proof.len(), 2464, "proof byte length changed");
    assert_eq!(
        digest, "dd54356a89b868b580bcc1d7fad639a438f940c11696bcdc70703205a72d9d73",
        "proof bytes changed"
    );
}
