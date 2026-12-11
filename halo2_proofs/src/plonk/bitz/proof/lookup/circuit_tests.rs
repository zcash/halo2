use super::super::{assemble, BinaryCircuit, Key, OpeningProfile, Proof, Relation};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Expression, Selector, TableColumn},
    poly::Rotation,
};
use ff::Field;
use pasta_curves::pallas::Base as Fp;

const TABLE_LEN: usize = 1 << 10;

fn plain(index: u64) -> [Fp; 3] {
    [
        Fp::from(index),
        -Fp::from(11 + 17 * index),
        Fp::from(29 + index * index),
    ]
}

fn tagged(index: u64) -> [Fp; 4] {
    [
        Fp::ONE,
        Fp::from(index),
        -Fp::from(31 + 13 * index),
        Fp::from(47 + 3 * index * index),
    ]
}

#[derive(Clone)]
struct LookupConfig<const N: usize> {
    advice: [Column<Advice>; N],
    table: [TableColumn; N],
    selector: Selector,
}

impl<const N: usize> LookupConfig<N> {
    fn configure(cs: &mut ConstraintSystem<Fp>, default: [Fp; N], key: [bool; N]) -> Self {
        let config = Self {
            advice: std::array::from_fn(|_| cs.advice_column()),
            table: std::array::from_fn(|_| cs.lookup_table_column()),
            selector: cs.complex_selector(),
        };
        let entries = |meta: &mut crate::plonk::VirtualCells<'_, Fp>| {
            let q = meta.query_selector(config.selector);
            std::array::from_fn::<_, N, _>(|i| {
                let value = meta.query_advice(config.advice[i], Rotation::cur());
                let default = Expression::Constant(default[i]);
                (
                    q.clone() * (value - default.clone()) + default,
                    config.table[i],
                )
            })
        };
        cs.lookup_with_key(|meta| {
            entries(meta)
                .into_iter()
                .zip(key)
                .map(|((x, col), k)| (x, col, k))
                .collect()
        });
        if N == 3 && key[0] {
            // Reuse the very same columns for membership without a declared key.
            cs.lookup(|meta| entries(meta).into());
        }
        config
    }

    fn assign(
        &self,
        layouter: &mut impl Layouter<Fp>,
        table_rows: impl IntoIterator<Item = [Fp; N]>,
        inputs: &[[Fp; N]],
    ) -> Result<(), Error> {
        let table_rows: Vec<_> = table_rows.into_iter().collect();
        layouter.assign_table(
            || "indexed table",
            |mut table| {
                for (offset, row) in table_rows.iter().enumerate() {
                    for (column, value) in self.table.iter().zip(row) {
                        table.assign_cell(
                            || "table value",
                            *column,
                            offset,
                            || Value::known(*value),
                        )?;
                    }
                }
                Ok(())
            },
        )?;
        layouter.assign_region(
            || "lookup inputs",
            |mut region| {
                for (offset, row) in inputs.iter().enumerate() {
                    self.selector.enable(&mut region, offset)?;
                    for (column, value) in self.advice.iter().zip(row) {
                        region.assign_advice(
                            || "input value",
                            *column,
                            offset,
                            || Value::known(*value),
                        )?;
                    }
                }
                Ok(())
            },
        )
    }
}

#[derive(Clone)]
struct MixedLookups {
    plain: Vec<[Fp; 3]>,
    tagged: Vec<[Fp; 4]>,
    table_delta: Fp,
    short: [Fp; 3],
}

impl Circuit<Fp> for MixedLookups {
    type Config = (LookupConfig<3>, LookupConfig<4>, LookupConfig<3>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        self.clone()
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        (
            LookupConfig::configure(cs, plain(0), [true, false, false]),
            LookupConfig::configure(cs, [Fp::ZERO; 4], [true, true, false, false]),
            LookupConfig::configure(cs, plain(0), [false; 3]),
        )
    }

    fn synthesize(
        &self,
        (plain_config, tagged_config, short_config): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        // Physical table order need not agree with the ten-bit indices.
        plain_config.assign(
            &mut layouter,
            (0..TABLE_LEN).map(|row| {
                let index = ((73 * row + 19) % TABLE_LEN) as u64;
                let mut values = plain(index);
                if index == 23 {
                    values[2] += self.table_delta;
                }
                values
            }),
            &self.plain,
        )?;
        tagged_config.assign(
            &mut layouter,
            std::iter::once([Fp::ZERO; 4])
                .chain((0..TABLE_LEN).map(|row| tagged(((37 * row + 101) % TABLE_LEN) as u64))),
            &self.tagged,
        )?;
        // The same arity does not suffice: this table needs ordinary membership checks.
        short_config.assign(&mut layouter, [plain(0), plain(23)], &[self.short])
    }
}

#[test]
fn ordinary_keygen_round_trip_with_mixed_indexed_lookups() {
    check_mixed_lookups("beep:6-8", false);
}

#[test]
fn masked_round_trip_with_mixed_indexed_lookups() {
    check_mixed_lookups("beep-mask-pallas:6-8", false);
}

#[test]
fn split_indexed_tables_round_trip_with_masked_gates() {
    check_mixed_lookups("beep-mask-pallas:6-8", true);
}

fn check_mixed_lookups(ladder: &str, shared: bool) {
    let circuit = MixedLookups {
        plain: [0, 23, 23, 1023].map(plain).to_vec(),
        tagged: vec![[Fp::ZERO; 4], tagged(0), tagged(23), tagged(1023)],
        table_delta: Fp::ZERO,
        short: plain(23),
    };
    let profile = OpeningProfile {
        ladder,
        row_log: None,
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let keygen = |circuit: &MixedLookups| {
        if shared {
            let mut cs = ConstraintSystem::default();
            let config = MixedLookups::configure(&mut cs);
            let data = assemble(11, cs, config, circuit).unwrap();
            let relation =
                Relation::compile_binary(&data, None, BinaryCircuit::default(), false, Some(128))
                    .unwrap();
            Key::from_relation(relation, b"test circuit", profile, true).unwrap()
        } else {
            Key::from_circuit(11, circuit, b"test circuit", profile).unwrap()
        }
    };
    let key = keygen(&circuit.without_witnesses());
    if shared {
        assert!(key.relation.lookups.is_empty());
        assert_eq!(key.relation.selections.len(), 2);
    } else {
        assert_eq!(key.relation.lookups.len(), 2);
        let plain_lookup = key
            .relation
            .lookups
            .iter()
            .find(|l| l.kind.columns() == 3)
            .unwrap();
        assert_eq!(plain_lookup.inputs.len(), circuit.plain.len());
        assert!(key.relation.lookups.iter().any(|l| l.kind.columns() == 4));
    }

    let proof = key.prove_circuit(&circuit, &[]).unwrap();
    assert!(key.verify(&[], &proof));
    let decoded = Proof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(&[], &decoded));

    let mut changed_table = circuit.clone();
    changed_table.table_delta = Fp::ONE;
    let other_key = keygen(&changed_table);
    assert_ne!(key.circuit_digest(), other_key.circuit_digest());
    assert!(!other_key.verify(&[], &proof));

    let check_rejected = |candidate: &MixedLookups| {
        let proof = key.prove_circuit(candidate, &[]);
        if shared {
            assert!(!proof.is_ok_and(|proof| key.verify(&[], &proof)));
        } else {
            assert!(proof.is_err());
        }
    };
    // Each wrong tuple uses coordinates from the other table at the same index.
    let mut wrong_plain = circuit.clone();
    wrong_plain.plain[1][1..].copy_from_slice(&tagged(23)[2..]);
    check_rejected(&wrong_plain);
    let mut wrong_tagged = circuit.clone();
    wrong_tagged.tagged[2][2..].copy_from_slice(&plain(23)[1..]);
    check_rejected(&wrong_tagged);

    let mut wrong_short = circuit.clone();
    wrong_short.short = plain(1);
    check_rejected(&wrong_short);

    let mut wrong_disabled = circuit;
    wrong_disabled.tagged[0][2] = Fp::ONE;
    check_rejected(&wrong_disabled);
}
