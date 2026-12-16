mod binary_circuit;
#[cfg(feature = "unstable-hinoki-fingerprint")]
mod fingerprint;
mod indexed_lookup;

use super::{keygen::relation_digest, *};
use crate::{
    circuit::{Layouter, SimpleFloorPlanner, Value as CircuitValue},
    plonk::{
        hinoki::{BinaryCircuit, InstanceShape},
        Advice, Assigned, Circuit, Column, ConstraintSystem, Error, Expression, Instance, Selector,
    },
    poly::Rotation,
};

fn keygen(
    circuit: &impl Circuit<Fp>,
    domain: &'static [u8],
    shape: Option<InstanceShape>,
    profile: OpeningProfile<'_>,
) -> Result<HinokiKey, String> {
    HinokiKey::from_circuit_with_separated_binary(
        4,
        circuit,
        domain,
        shape,
        BinaryCircuit::default(),
        profile,
    )
}

#[derive(Clone)]
struct StaticConfig {
    advice: Column<Advice>,
    public: Column<Instance>,
    selector: Selector,
    fixed: Column<crate::plonk::Fixed>,
}

struct StaticCircuit;

impl Circuit<Fp> for StaticCircuit {
    type Config = StaticConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        let config = StaticConfig {
            advice: cs.advice_column(),
            public: cs.instance_column(),
            selector: cs.selector(),
            fixed: cs.fixed_column(),
        };
        cs.enable_equality(config.advice);
        cs.enable_equality(config.public);
        cs.enable_equality(config.fixed);
        cs.enable_constant(config.fixed);
        cs.create_gate("fixed sum", |meta| {
            let q = meta.query_selector(config.selector);
            let a = meta.query_advice(config.advice, Rotation::cur());
            let f = meta.query_fixed(config.fixed);
            let witness = meta.query_advice(config.advice, Rotation::next());
            [
                q.clone() * (a - f),
                q * (witness.clone() * witness - Expression::Constant(Fp::from(4))),
            ]
        });
        config
    }

    fn synthesize(
        &self,
        config: StaticConfig,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let cell = layouter.assign_region(
            || "static rows",
            |mut region| {
                config.selector.enable(&mut region, 0)?;
                let fixed = region.assign_fixed(
                    || "rational fixed",
                    config.fixed,
                    0,
                    || CircuitValue::known(Assigned::Rational(Fp::from(6), Fp::from(2))),
                )?;
                let advice = region.assign_advice_from_constant(
                    || "constant advice",
                    config.advice,
                    0,
                    Fp::from(3),
                )?;
                region.assign_advice(
                    || "square root",
                    config.advice,
                    1,
                    || CircuitValue::known(Fp::from(2)),
                )?;
                region.constrain_equal(fixed.cell(), advice.cell())?;
                Ok(advice)
            },
        )?;
        layouter.constrain_instance(cell.cell(), config.public, 2)
    }
}

struct PublicIncrementCircuit(Fp);

impl Circuit<Fp> for PublicIncrementCircuit {
    type Config = (Column<Advice>, Column<Instance>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self(Fp::ZERO)
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = cs.advice_column();
        let public = cs.instance_column();
        let selector = cs.selector();
        cs.create_gate("public increment", |meta| {
            let q = meta.query_selector(selector);
            let a = meta.query_advice(advice, Rotation::cur());
            let p = meta.query_instance(public, Rotation(1));
            [
                q.clone() * (a.clone() - p.clone() - Expression::Constant(Fp::ONE)),
                q * (a * p - Expression::Constant(Fp::from(6))),
            ]
        });
        (advice, public, selector)
    }

    fn synthesize(
        &self,
        (advice, _, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "public increment",
            |mut region| {
                selector.enable(&mut region, 0)?;
                region.assign_advice(
                    || "incremented input",
                    advice,
                    0,
                    || CircuitValue::known(self.0),
                )?;
                Ok(())
            },
        )
    }
}

/// Each public cell is constrained only by a range check that the packed
/// witness discharges through its slot width.
struct PublicRangeCircuit(Fp);

#[derive(Clone)]
struct PublicRangeConfig {
    advice: Column<Advice>,
    public: Column<Instance>,
    table: crate::plonk::TableColumn,
    bit: Selector,
    lookup: Selector,
}

impl Circuit<Fp> for PublicRangeCircuit {
    type Config = PublicRangeConfig;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self(Fp::ZERO)
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        let config = PublicRangeConfig {
            advice: cs.advice_column(),
            public: cs.instance_column(),
            table: cs.lookup_table_column(),
            bit: cs.selector(),
            lookup: cs.complex_selector(),
        };
        cs.enable_equality(config.advice);
        cs.enable_equality(config.public);
        cs.create_gate("public bit", |meta| {
            let q = meta.query_selector(config.bit);
            let p = meta.query_instance(config.public, Rotation::cur());
            [q * p.clone() * (Expression::Constant(Fp::ONE) - p)]
        });
        cs.lookup(|meta| {
            let q = meta.query_selector(config.lookup);
            let a = meta.query_advice(config.advice, Rotation::cur());
            vec![(q * a, config.table)]
        });
        config
    }

    fn synthesize(
        &self,
        config: PublicRangeConfig,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_table(
            || "two-bit range",
            |mut table| {
                for value in 0..4 {
                    table.assign_cell(
                        || "range value",
                        config.table,
                        value,
                        || CircuitValue::known(Fp::from(value as u64)),
                    )?;
                }
                Ok(())
            },
        )?;
        let copied = layouter.assign_region(
            || "public range checks",
            |mut region| {
                config.bit.enable(&mut region, 0)?;
                config.lookup.enable(&mut region, 1)?;
                region.assign_advice(
                    || "copied public input",
                    config.advice,
                    1,
                    || CircuitValue::known(self.0),
                )
            },
        )?;
        layouter.constrain_instance(copied.cell(), config.public, 1)
    }
}

/// Compiles to no product constraint. The gate is either linear in the advice
/// or a product that no row enables.
struct NoProductCircuit<const LINEAR: bool>(Fp);

impl<const LINEAR: bool> Circuit<Fp> for NoProductCircuit<LINEAR> {
    type Config = (Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self(Fp::ZERO)
    }

    fn configure(cs: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = cs.advice_column();
        let selector = cs.selector();
        cs.create_gate("difference or product", |meta| {
            let q = meta.query_selector(selector);
            let a = meta.query_advice(advice, Rotation::cur());
            let b = meta.query_advice(advice, Rotation::next());
            let one = Expression::Constant(Fp::ONE);
            [q * if LINEAR { a - b - one } else { a * b - one }]
        });
        (advice, selector)
    }

    fn synthesize(
        &self,
        (advice, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "difference or product",
            |mut region| {
                if LINEAR {
                    selector.enable(&mut region, 0)?;
                }
                region.assign_advice(|| "a", advice, 0, || CircuitValue::known(self.0))?;
                region.assign_advice(|| "b", advice, 1, || CircuitValue::known(Fp::ONE))?;
                Ok(())
            },
        )
    }
}

#[test]
fn circuit_layout_reports_assigned_advice_locations() {
    let circuit = StaticCircuit;
    let mut locations = Vec::new();
    crate::plonk::hinoki::CircuitLayout::from_circuit(4, &circuit, |index, name, address| {
        locations.push((index, name.to_owned(), address));
    })
    .unwrap();
    assert_eq!(
        locations,
        [
            (0, "static rows".to_owned(), (0, 0)),
            (0, "static rows".to_owned(), (0, 1)),
        ]
    );
}

#[test]
fn direct_circuit_proof_round_trip_and_invalid_input() {
    let circuit = StaticCircuit;
    let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
    let instance: &[&[Fp]] = &[&column];
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let key = keygen(&circuit, b"test circuit", None, profile).unwrap();
    let other_domain_key = keygen(&circuit, b"other test circuit", None, profile).unwrap();
    assert_eq!(key.circuit_digest(), other_domain_key.circuit_digest());
    assert_ne!(key.key_digest(), other_domain_key.key_digest());
    let proof = key
        .prove_circuit_with_binary(&circuit, instance, &[])
        .unwrap();
    assert!(!other_domain_key.verify(instance, &proof));
    assert!(key.verify(instance, &proof));
    let decoded = HinokiProof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(instance, &decoded));

    let invalid = [Fp::ZERO, Fp::ZERO, Fp::from(4)];
    assert!(!key.verify(&[&invalid], &proof));
    assert!(key
        .prove_circuit_with_binary(&circuit, &[&[Fp::from(3)]], &[])
        .is_err());
    assert!(key
        .prove_circuit_with_binary(&circuit, instance, &[true])
        .is_err());

    for affine in [false, true] {
        let mut builder = crate::plonk::hinoki::BinaryCircuitBuilder::new();
        let input = builder.input().unwrap();
        if affine {
            builder.assign(input, None).unwrap();
        }
        let binary_key = HinokiKey::from_circuit_with_separated_binary(
            4,
            &circuit,
            b"test circuit",
            None,
            builder.build(),
            profile,
        )
        .unwrap();
        assert_ne!(key.circuit_digest(), binary_key.circuit_digest());
        assert!(!binary_key.verify(instance, &proof));
        assert!(binary_key
            .prove_circuit_with_binary(&circuit, instance, &[])
            .is_err());
        assert!(binary_key
            .prove_circuit_with_binary(&circuit, instance, &[true, false])
            .is_err());
        let binary_proof = binary_key
            .prove_circuit_with_binary(&circuit, instance, &[true])
            .unwrap();
        let binary_proof = HinokiProof::from_bytes(&binary_key, &binary_proof.to_bytes()).unwrap();
        assert!(binary_key.verify(instance, &binary_proof));
    }
    let mut extra = decoded.to_bytes();
    extra.push(0);
    assert!(HinokiProof::from_bytes(&key, &extra).is_none());
}

#[test]
fn circuits_without_product_constraints_prove_and_verify() {
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    // A product gate that no row enables leaves no witness at all.
    let circuit = NoProductCircuit::<false>(Fp::from(5));
    let key = keygen(&circuit, b"no products", None, profile).unwrap();
    assert!(key.relation.products.is_empty());
    assert_eq!(key.relation.bits, 0);
    let proof = key.prove_circuit_with_binary(&circuit, &[], &[]).unwrap();
    assert!(key.verify(&[], &proof));

    // A linear gate keeps its witness and still constrains it.
    let circuit = NoProductCircuit::<true>(Fp::from(2));
    let key = keygen(&circuit, b"no products", None, profile).unwrap();
    assert!(key.relation.products.is_empty());
    assert_ne!(key.relation.bits, 0);
    let proof = key.prove_circuit_with_binary(&circuit, &[], &[]).unwrap();
    assert!(key.verify(&[], &proof));
    let unsatisfied = NoProductCircuit::<true>(Fp::from(3));
    assert!(key
        .prove_circuit_with_binary(&unsatisfied, &[], &[])
        .is_err());
}

#[test]
fn key_digest_binds_the_domain_and_opening_parameters() {
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let key = |domain, profile| keygen(&StaticCircuit, domain, None, profile).unwrap();
    let pinned = key(b"test circuit", profile);
    assert_eq!(
        pinned.key_digest(),
        key(b"test circuit", profile).key_digest()
    );
    // Each change keeps the relation and its digest.
    let others = [
        key(b"other test circuit", profile),
        key(
            b"test circuit",
            OpeningProfile {
                query_grinding: 18,
                ..profile
            },
        ),
        key(
            b"test circuit",
            OpeningProfile {
                recursive_k: 4,
                ..profile
            },
        ),
        key(
            b"test circuit",
            OpeningProfile {
                row_log: Some(17),
                ..profile
            },
        ),
        key(
            b"test circuit",
            OpeningProfile {
                ladder: "beep-mask-pallas-compact:5-8",
                ..profile
            },
        ),
        key(
            b"test circuit",
            OpeningProfile {
                ladder: "beep-mask-pallas-compact:6-8~14-10",
                ..profile
            },
        ),
    ];
    let mut digests = vec![pinned.key_digest()];
    for other in &others {
        assert_eq!(other.circuit_digest(), pinned.circuit_digest());
        assert!(!digests.contains(&other.key_digest()));
        digests.push(other.key_digest());
    }
}

#[test]
fn decoding_and_verification_check_framed_stream_lengths() {
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8~14-10",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let key = keygen(&StaticCircuit, b"proof framing", None, profile).unwrap();
    let instance: &[&[Fp]] = &[&[Fp::ZERO, Fp::ZERO, Fp::from(3)]];
    let proof = key
        .prove_circuit_with_binary(&StaticCircuit, instance, &[])
        .unwrap();
    let bytes = proof.to_bytes();
    assert!(key.verify(instance, &proof));
    let check = |stream: fn(&mut HinokiProof) -> &mut Vec<u8>| {
        let mut proof = HinokiProof::from_bytes(&key, &bytes).unwrap();
        let len = stream(&mut proof).len();
        // An extra hash preserves the opening's alignment. Verification
        // must consume every stream exactly, even after decoding.
        stream(&mut proof).extend_from_slice(&[0; 32]);
        assert!(!key.verify(instance, &proof));

        // Re-encode the length with the payload, so the framing and EOF
        // checks alone would accept every case.
        for bad_len in [len - 1, len + 1, 0, len + (1 << 20)] {
            stream(&mut proof).resize(bad_len, 0);
            assert!(HinokiProof::from_bytes(&key, &proof.to_bytes()).is_none());
        }
    };
    check(|proof| &mut proof.pallas);
    check(|proof| &mut proof.opening.reduction);
    check(|proof| &mut proof.opening.opening);
}

#[test]
fn compact_beep_round_trips_and_binds_the_mixer_seed() {
    let circuit = StaticCircuit;
    let column = [Fp::ZERO, Fp::ZERO, Fp::from(3)];
    let instance: &[&[Fp]] = &[&column];
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-7",
        row_log: Some(16),
        recursive_k: 4,
        query_grinding: 0,
        final_log: 0,
    };
    let key = keygen(&circuit, b"compact BEEP test", None, profile).unwrap();
    let bytes = key
        .prove_circuit_with_binary(&circuit, instance, &[])
        .unwrap()
        .to_bytes();
    let fresh = key
        .prove_circuit_with_binary(&circuit, instance, &[])
        .unwrap();
    assert_ne!(fresh.to_bytes(), bytes);
    let proof = HinokiProof::from_bytes(&key, &bytes).unwrap();
    assert_eq!(proof.to_bytes(), bytes);
    assert!(key.verify(instance, &proof));
    let mut tampered = proof.to_bytes();
    tampered[32] ^= 1;
    let proof = HinokiProof::from_bytes(&key, &tampered).unwrap();
    assert!(!key.verify(instance, &proof));
}

#[test]
fn instance_shape_reduces_widths_and_rejects_invalid_inputs() {
    use crate::plonk::hinoki::InstanceValue::{Field, Signed, Unsigned};

    let circuit = PublicIncrementCircuit(Fp::from(3));
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let unshaped = keygen(&circuit, b"test circuit", None, profile).unwrap();
    let key = keygen(
        &circuit,
        b"test circuit",
        Some(InstanceShape::new([[
            Unsigned(0),
            Unsigned(2),
            Field,
            Signed(64),
        ]])),
        profile,
    )
    .unwrap();
    let widths = |key: &HinokiKey| {
        key.relation
            .slots
            .iter()
            .map(|slot| slot.width)
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&unshaped), [Fp::NUM_BITS as usize; 2]);
    let mut narrow = widths(&key);
    narrow.sort_unstable();
    assert_eq!(narrow, [2, 3]);
    assert_eq!(key.relation.bits, 5);
    assert!(key.relation.bits < unshaped.relation.bits);
    assert_eq!(key.relation.products.len(), 1);

    let column = [Fp::ZERO, Fp::from(2), -Fp::ONE, -Fp::ONE];
    let instance: &[&[Fp]] = &[&column];
    let proof = key
        .prove_circuit_with_binary(&circuit, instance, &[])
        .unwrap();
    assert!(key.verify(instance, &proof));
    let decoded = HinokiProof::from_bytes(&key, &proof.to_bytes()).unwrap();
    assert!(key.verify(instance, &decoded));

    let invalid = [
        [Fp::ONE, column[1], column[2], column[3]],
        [column[0], Fp::from(4), column[2], column[3]],
        [column[0], -Fp::ONE, column[2], column[3]],
        [column[0], column[1], column[2], Fp::from(1u64 << 63)],
    ];
    for column in &invalid {
        let instance: &[&[Fp]] = &[column];
        assert!(!key.accepts_instance(instance));
        assert!(key
            .prove_circuit_with_binary(&circuit, instance, &[])
            .is_err());
        assert!(!key.verify(instance, &proof));
    }
    let longer = [column[0], column[1], column[2], column[3], Fp::ZERO];
    assert!(unshaped.accepts_instance(&[&column[..3]]));
    assert!(unshaped.accepts_instance(&[&longer]));
    // As in Halo 2, public inputs cannot extend past the usable rows.
    let usable = unshaped.relation.usable_rows_end;
    assert!(usable < unshaped.relation.rows);
    assert!(unshaped.accepts_instance(&[&vec![Fp::ZERO; usable]]));
    assert!(!unshaped.accepts_instance(&[&vec![Fp::ZERO; usable + 1]]));
    for instance in [&[&column[..3]][..], &[&longer[..]][..], &[][..]] {
        assert!(!key.accepts_instance(instance));
        assert!(key
            .prove_circuit_with_binary(&circuit, instance, &[])
            .is_err());
        assert!(!key.verify(instance, &proof));
    }
}

#[test]
fn range_checks_bind_public_cells_without_other_readers() {
    let circuit = PublicRangeCircuit(Fp::from(3));
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    let key = keygen(&circuit, b"test circuit", None, profile).unwrap();
    let column = [Fp::ONE, Fp::from(3)];
    let instance: &[&[Fp]] = &[&column];
    // The gate and the lookup each leave one public cell with no other
    // reader. Both still need a slot and an instance equation.
    assert_eq!(key.relation.public.len(), 2);
    let proof = key
        .prove_circuit_with_binary(&circuit, instance, &[])
        .unwrap();
    assert!(key.verify(instance, &proof));

    for invalid in [[Fp::from(2), column[1]], [column[0], Fp::from(4)]] {
        let instance: &[&[Fp]] = &[&invalid];
        assert!(key
            .prove_circuit_with_binary(&PublicRangeCircuit(invalid[1]), instance, &[])
            .is_err());
        assert!(!key.verify(instance, &proof));
    }
}

#[test]
fn unshaped_digest_binds_the_usable_instance_rows() {
    use crate::plonk::keygen::assembly::Assembly;

    // Extra rotations in a disabled gate change the blinding rows but
    // produce no additional equations.
    let compile = |rotations: i32| {
        let mut cs = ConstraintSystem::default();
        cs.instance_column();
        let a = cs.advice_column();
        let off = cs.selector();
        cs.create_gate("disabled", |m| {
            let q = m.query_selector(off);
            (0..rotations)
                .map(|i| q.clone() * m.query_advice(a, Rotation(i)))
                .collect::<Vec<_>>()
        });
        let data = Assembly::new(4, &cs).unwrap().finish(cs);
        Relation::compile(&data, None).unwrap()
    };
    let longer = compile(1);
    let shorter = compile(6);
    let column = vec![Fp::ZERO; longer.usable_rows_end];
    assert!(longer.accepts_instance(&[&column]));
    assert!(!shorter.accepts_instance(&[&column]));
    assert_ne!(relation_digest(&longer), relation_digest(&shorter));
}

#[test]
fn instance_shape_dimensions_and_descriptor_are_bound_to_key() {
    use crate::plonk::hinoki::InstanceValue::{Field, Signed};

    let circuit = PublicIncrementCircuit(Fp::ONE);
    let profile = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    for shape in [
        InstanceShape::new(Vec::<Vec<_>>::new()),
        InstanceShape::new([[Field], [Field]]),
        InstanceShape::new([vec![Field; 17]]),
    ] {
        assert!(keygen(&circuit, b"test circuit", Some(shape), profile).is_err());
    }
    let unshaped = keygen(&circuit, b"test circuit", None, profile).unwrap();
    // A declared column may fill the usable rows but not the rows after them.
    let usable = unshaped.relation.usable_rows_end;
    for (len, accepted) in [(usable, true), (usable + 1, false)] {
        let shape = InstanceShape::new([vec![Field; len]]);
        let key = keygen(&circuit, b"test circuit", Some(shape), profile);
        assert_eq!(key.is_ok(), accepted);
    }
    let field = keygen(
        &circuit,
        b"test circuit",
        Some(InstanceShape::new([[Field, Field]])),
        profile,
    )
    .unwrap();
    let signed = keygen(
        &circuit,
        b"test circuit",
        Some(InstanceShape::new([[Field, Signed(64)]])),
        profile,
    )
    .unwrap();
    assert_eq!(field.relation.bits, unshaped.relation.bits);
    assert_eq!(signed.relation.bits, unshaped.relation.bits);
    assert_ne!(field.circuit_digest(), unshaped.circuit_digest());
    assert_ne!(field.circuit_digest(), signed.circuit_digest());
}
