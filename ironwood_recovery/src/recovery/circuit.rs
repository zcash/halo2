//! The modeled IronwoodJoinSplit over the rehashed Ironwood tree.
//!
//! One spending key authorizes two recoverable inputs. Each input selects its
//! address scope, and a zero-valued input can omit membership. Both outputs
//! use Orchard NoteCommit and the corresponding input nullifier as rho.

mod curve;
mod hash;
mod keys;
mod payment;
mod proof;
mod reduction;
mod rigidity;
mod witness;

use alloc::{vec, vec::Vec};

use ff::{Field, PrimeField};
use group::{Curve, CurveAffine as _, GroupEncoding};
use halo2_gadgets::ecc::chip::FixedPoint as _;
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, SimpleFloorPlanner, Value},
    dev::MockProver,
    plonk::{Circuit, ConstraintSystem, Error},
};
use orchard::{
    builder::testing::arb_spendable_note,
    constants::{
        fixed_bases::spend_auth_g::generator as spend_auth_generator, OrchardBaseFieldBases,
        OrchardCommitDomains, L_ORCHARD_BASE, L_VALUE,
    },
    keys::{FullViewingKey, Scope},
    note::{ExtractedNoteCommitment, RandomSeed, Rho},
    value::NoteValue,
    Note, NoteVersion,
};
use pasta_curves::pallas::{self, Base as Fp, Scalar};
use proptest::{
    strategy::{Strategy, ValueTree},
    test_runner::TestRunner,
};

use self::{
    curve::{CompleteCurve, CurvePoint},
    hash::{qr_preimage, HashConfig, PREIMAGE_BYTES},
    payment::Config as PaymentConfig,
    reduction::ReductionConfig,
};
use super::{
    LegacyLeaf, RecoveryPath, RecoveryTree, DEPTH, KEY_BYTES, LEGACY_LEAF_DOMAIN,
    LEGACY_NODE_DOMAIN,
};

type Cell = AssignedCell<Fp, Fp>;
type Config = (
    [HashConfig; NOTES],
    ReductionConfig,
    CompleteCurve,
    PaymentConfig,
);
const FIELD_BYTES: usize = 32;
const WORD_BYTES: usize = size_of::<u64>();
const FIELD_WORDS: usize = FIELD_BYTES / WORD_BYTES;
const WORD_BITS: usize = u64::BITS as usize;
const RHO_WORD: usize = 2 * FIELD_WORDS + L_VALUE / WORD_BITS;
const PSI_WORD: usize = RHO_WORD + FIELD_WORDS;
const POINT_BITS: usize = FIELD_WORDS * WORD_BITS;

const NOTES: usize = 2;
const ROOT_ROW: usize = 0;
const NULLIFIER_ROW: usize = ROOT_ROW + 1;
const COMMITMENT_ROW: usize = NULLIFIER_ROW + NOTES;
const PRIMARY_LEN: usize = COMMITMENT_ROW + NOTES;
const ROW_LOG: u32 = 16;

struct InputNote {
    preimage: [Value<u8>; PREIMAGE_BYTES],
    path: Value<RecoveryPath>,
    internal: Value<bool>,
}

struct OutputNote {
    gd: Value<pallas::Affine>,
    pkd: Value<pallas::Affine>,
    value: Value<u64>,
    psi: Value<Fp>,
    rcm: Value<Scalar>,
}

struct IronwoodJoinSplit {
    sk: Value<[u8; KEY_BYTES]>,
    inputs: [InputNote; NOTES],
    outputs: [OutputNote; NOTES],
}

impl Circuit<Fp> for IronwoodJoinSplit {
    type Config = Config;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            sk: Value::unknown(),
            inputs: core::array::from_fn(|_| InputNote {
                preimage: [Value::unknown(); PREIMAGE_BYTES],
                path: Value::unknown(),
                internal: Value::unknown(),
            }),
            outputs: core::array::from_fn(|_| OutputNote {
                gd: Value::unknown(),
                pkd: Value::unknown(),
                value: Value::unknown(),
                psi: Value::unknown(),
                rcm: Value::unknown(),
            }),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let first_hash = HashConfig::configure(meta);
        let second_hash = first_hash.second_lane(meta);
        (
            [first_hash, second_hash],
            ReductionConfig::configure(meta),
            CompleteCurve::configure(meta),
            PaymentConfig::configure(meta),
        )
    }

    fn synthesize(
        &self,
        config: Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let (hashes, _, curve, payment) = &config;
        let hash = &hashes[0];
        hash.load_table(&mut layouter)?;
        curve.load(&mut layouter)?;
        let (nk, ivks) = derive_keys(&config, layouter.namespace(|| "shared keys"), self.sk)?;

        let mut inputs = Vec::with_capacity(NOTES);
        let mut outputs = Vec::with_capacity(NOTES);
        for (index, (input, output)) in self.inputs.iter().zip(&self.outputs).enumerate() {
            let (nullifier, value) = input.open(
                &config,
                layouter.namespace(|| format!("input {index}")),
                &nk,
                &ivks,
                &hashes[index],
            )?;
            layouter.constrain_instance(nullifier.cell(), hash.instance, NULLIFIER_ROW + index)?;
            inputs.push(value);

            let (commitment, value) = output.commit(
                &config,
                layouter.namespace(|| format!("output {index}")),
                &nullifier,
            )?;
            layouter.constrain_instance(
                commitment.cell(),
                hash.instance,
                COMMITMENT_ROW + index,
            )?;
            outputs.push(value);
        }

        payment
            .balance
            .enforce(layouter.namespace(|| "value balance"), &inputs, &outputs)?;
        payment.bind_digest(layouter.namespace(|| "transaction digest"))
    }
}

fn derive_keys(
    ([hash, randomness_hash], reduction, curve, _): &Config,
    mut layouter: impl Layouter<Fp>,
    sk: Value<[u8; KEY_BYTES]>,
) -> Result<(Cell, [Cell; 2]), Error> {
    let keys = hash.legacy_key_limbs(
        randomness_hash,
        reduction,
        layouter.namespace(|| "legacy key PRFs"),
        sk,
    )?;
    let ask = reduction.limb_bits(layouter.namespace(|| "ask bits"), &keys.ask)?;
    let ak = curve.multiply(layouter.namespace(|| "ak"), spend_auth_generator(), &ask)?;
    let ak = reduction.base_words(layouter.namespace(|| "canonical ak"), &ak.inner().x())?;
    let nk = reduction.base_from_words(layouter.namespace(|| "nk"), &keys.nk)?;
    let internal_rivk = randomness_hash.internal_rivk_limbs(
        reduction,
        layouter.namespace(|| "internal rivk"),
        &keys.external_rivk,
        &ak,
        &keys.nk,
    )?;

    let ak_bits = reduction.limb_bits(layouter.namespace(|| "ak bits"), &ak)?;
    let nk_bits = reduction.limb_bits(layouter.namespace(|| "nk bits"), &keys.nk)?;
    let message = [&ak_bits[..L_ORCHARD_BASE], &nk_bits[..L_ORCHARD_BASE]].concat();
    let domain = OrchardCommitDomains::CommitIvk;
    let ivk_hash =
        curve.sinsemilla_hash(layouter.namespace(|| "shared IVK hash"), &domain, &message)?;

    let mut derive_ivk = |scope: &'static str, rivk: &[Cell]| {
        let mut layouter = layouter.namespace(|| scope);
        let bits = reduction.limb_bits(layouter.namespace(|| "rivk bits"), rivk)?;
        let ivk = curve
            .blind_sinsemilla(
                layouter.namespace(|| "CommitIvk"),
                &domain,
                &ivk_hash,
                &bits,
            )?
            .inner()
            .x();
        reduction.require_nonzero(layouter.namespace(|| "nonzero ivk"), &ivk)?;
        Ok::<_, Error>(ivk)
    };
    let external = derive_ivk("external ivk", &keys.external_rivk)?;
    let internal = derive_ivk("internal ivk", &internal_rivk)?;
    Ok((nk, [external, internal]))
}

impl InputNote {
    fn open(
        &self,
        (_, reduction, curve, payment): &Config,
        mut layouter: impl Layouter<Fp>,
        nk: &Cell,
        ivks: &[Cell; 2],
        hash: &HashConfig,
    ) -> Result<(Cell, Cell), Error> {
        let (words, rcm) = hash.note_hash_limbs(
            reduction,
            layouter.namespace(|| "ZIP 2005 note hash"),
            &self.preimage,
        )?;
        let rho_words = &words[RHO_WORD..PSI_WORD];
        reduction.require_base_words(layouter.namespace(|| "canonical rho"), rho_words)?;
        let bits = reduction.limb_bits(layouter.namespace(|| "encoded V3 note"), &words)?;
        let blinder = reduction.limb_bits(layouter.namespace(|| "derived blinder bits"), &rcm)?;
        // The PRF absorbs the full canonical encodings of rho and psi.
        // Sinsemilla absorbs only the low 255 bits of the same cells.
        let message = [
            &bits[..RHO_WORD * WORD_BITS + L_ORCHARD_BASE],
            &bits[PSI_WORD * WORD_BITS..PSI_WORD * WORD_BITS + L_ORCHARD_BASE],
        ]
        .concat();
        let commitment = curve.sinsemilla_commit(
            layouter.namespace(|| "legacy NoteCommit"),
            OrchardCommitDomains::NoteCommit,
            &message,
            &blinder,
        )?;

        let scope = payment.load(
            layouter.namespace(|| "input key scope"),
            self.internal.map(|internal| Fp::from(u64::from(internal))),
        )?;
        let ivk = reduction.choose_words(
            layouter.namespace(|| "select input ivk"),
            &scope,
            &ivks[..1],
            &ivks[1..],
        )?;
        let ivk_bits = base_bits(reduction, layouter.namespace(|| "ivk bits"), &ivk[0])?;
        let gd: Value<pallas::Affine> = self.preimage
            [hash::DOMAIN_OFFSET + 1..hash::DOMAIN_OFFSET + 1 + FIELD_BYTES]
            .iter()
            .copied()
            .collect::<Value<Vec<_>>>()
            .map(|bytes| {
                pallas::Affine::from_bytes(&bytes.try_into().unwrap())
                    .unwrap_or(pallas::Affine::identity())
            });
        let gd = curve.point(
            layouter.namespace(|| "diversified base"),
            witness::point("diversified base", gd),
        )?;
        reduction.require_nonzero(layouter.namespace(|| "nonidentity gd"), &gd.inner().y())?;
        bind_point_encoding(
            reduction,
            layouter.namespace(|| "bind gd"),
            &gd,
            &bits[..POINT_BITS],
        )?;
        let pkd = curve.multiply_variable(layouter.namespace(|| "[ivk] gd"), &gd, &ivk_bits)?;
        bind_point_encoding(
            reduction,
            layouter.namespace(|| "bind pkd"),
            &pkd,
            &bits[POINT_BITS..2 * POINT_BITS],
        )?;

        let rho = reduction.base_from_words(layouter.namespace(|| "rho"), rho_words)?;
        let psi = reduction.base_from_words(layouter.namespace(|| "psi"), &words[PSI_WORD..])?;
        let prf = payment.hash(
            layouter.namespace(|| "Orchard nullifier PRF"),
            [nk.clone(), rho.clone()],
        )?;
        let scalar = reduction.add_base(layouter.namespace(|| "nullifier scalar"), &prf, &psi)?;
        let scalar_bits = base_bits(reduction, layouter.namespace(|| "nullifier bits"), &scalar)?;
        let mask = curve.multiply(
            layouter.namespace(|| "nullifier fixed base"),
            OrchardBaseFieldBases::NullifierK.generator(),
            &scalar_bits,
        )?;
        let nullifier = commitment
            .add(layouter.namespace(|| "Orchard nullifier"), &mask)?
            .inner()
            .x();

        let domain = payment.domain(
            layouter.namespace(|| "legacy leaf domain"),
            LEGACY_LEAF_DOMAIN,
        )?;
        let mut root = payment.hash(
            layouter.namespace(|| "legacy leaf"),
            [domain, commitment.inner().x(), rho],
        )?;
        for level in 0..DEPTH {
            root = payment.merkle_parent(
                layouter.namespace(|| "legacy path"),
                LEGACY_NODE_DOMAIN + level as u64,
                root,
                self.path.as_ref().map(|path| path.siblings[level]),
                self.path
                    .as_ref()
                    .map(|path| (path.position >> level) & 1 == 1),
            )?;
        }
        let value = words[RHO_WORD - 1].clone();
        payment.require_membership(
            layouter.namespace(|| "real input membership"),
            &value,
            &root,
            (hash.instance, ROOT_ROW),
        )?;
        Ok((nullifier, value))
    }
}

impl OutputNote {
    fn commit(
        &self,
        (_, reduction, curve, payment): &Config,
        mut layouter: impl Layouter<Fp>,
        rho: &Cell,
    ) -> Result<(Cell, Cell), Error> {
        let gd = curve.point(layouter.namespace(|| "output gd"), self.gd)?;
        reduction.require_nonzero(layouter.namespace(|| "nonidentity gd"), &gd.inner().y())?;
        let pkd = curve.point(layouter.namespace(|| "output pkd"), self.pkd)?;
        let value = payment.load(
            layouter.namespace(|| "output value"),
            self.value.map(Fp::from),
        )?;
        let psi = payment.load(layouter.namespace(|| "output psi"), self.psi)?;

        let mut message = point_bits(reduction, layouter.namespace(|| "encode gd"), &gd)?;
        message.extend(point_bits(
            reduction,
            layouter.namespace(|| "encode pkd"),
            &pkd,
        )?);
        message.extend(reduction.limb_bits(
            layouter.namespace(|| "encode output value"),
            core::slice::from_ref(&value),
        )?);
        message.extend(base_bits(
            reduction,
            layouter.namespace(|| "encode output rho"),
            rho,
        )?);
        message.extend(base_bits(
            reduction,
            layouter.namespace(|| "encode output psi"),
            &psi,
        )?);

        // The published cost model takes psi and rcm as output witnesses.
        let rcm = reduction.witness_words::<FIELD_WORDS>(
            &mut layouter,
            "output blinder limb",
            self.rcm.map(|scalar| {
                let bytes = scalar.to_repr();
                core::array::from_fn(|i| {
                    u64::from_le_bytes(
                        bytes[i * WORD_BYTES..(i + 1) * WORD_BYTES]
                            .try_into()
                            .unwrap(),
                    )
                })
            }),
        )?;
        let blinder = reduction.limb_bits(layouter.namespace(|| "output blinder bits"), &rcm)?;
        let cmx = curve
            .sinsemilla_commit(
                layouter.namespace(|| "output NoteCommit"),
                OrchardCommitDomains::NoteCommit,
                &message,
                &blinder,
            )?
            .inner()
            .x();
        Ok((cmx, value))
    }
}

fn base_bits(
    reduction: &ReductionConfig,
    mut layouter: impl Layouter<Fp>,
    value: &Cell,
) -> Result<Vec<Cell>, Error> {
    let words = reduction.base_words(layouter.namespace(|| "canonical base encoding"), value)?;
    let mut bits = reduction.limb_bits(layouter.namespace(|| "base bits"), &words)?;
    bits.truncate(L_ORCHARD_BASE);
    Ok(bits)
}

fn point_bits(
    reduction: &ReductionConfig,
    mut layouter: impl Layouter<Fp>,
    point: &CurvePoint,
) -> Result<Vec<Cell>, Error> {
    let mut bits = base_bits(
        reduction,
        layouter.namespace(|| "x bits"),
        &point.inner().x(),
    )?;
    let y = reduction.base_words(layouter.namespace(|| "canonical y"), &point.inner().y())?;
    let y = reduction.limb_bits(layouter.namespace(|| "y parity"), &y[..1])?;
    bits.push(y[0].clone());
    Ok(bits)
}

fn bind_point_encoding(
    reduction: &ReductionConfig,
    mut layouter: impl Layouter<Fp>,
    point: &CurvePoint,
    encoded: &[Cell],
) -> Result<(), Error> {
    let expected = point_bits(reduction, layouter.namespace(|| "point bits"), point)?;
    assert_eq!(encoded.len(), POINT_BITS);
    layouter.assign_region(
        || "bind canonical compressed point",
        |mut region| {
            for (expected, input) in expected.iter().zip(encoded) {
                region.constrain_equal(expected.cell(), input.cell())?;
            }
            Ok(())
        },
    )
}

fn join_split_fixture() -> (IronwoodJoinSplit, Vec<Vec<Fp>>) {
    fixture_with_values([9, 5], [7, 6], [2, 3])
}

fn fixture_with_values(
    inputs: [u64; NOTES],
    outputs: [u64; NOTES],
    public: [u64; 2],
) -> (IronwoodJoinSplit, Vec<Vec<Fp>>) {
    let mut runner = TestRunner::deterministic();
    let base = |runner: &mut TestRunner, amount| {
        arb_spendable_note(NoteValue::from_raw(amount), NoteVersion::V3)
            .new_tree(runner)
            .unwrap()
            .current()
    };
    let (sk, first, _, _) = base(&mut runner, inputs[0]);
    let (_, second, _, _) = base(&mut runner, inputs[1]);
    let fvk = FullViewingKey::from(&sk);
    let scopes = [Scope::External, Scope::Internal];
    let notes: [Note; NOTES] = core::array::from_fn(|index| {
        let note = [&first, &second][index];
        Note::from_parts(
            fvk.address(note.recipient().diversifier(), scopes[index]),
            note.value(),
            note.rho(),
            *note.rseed(),
            NoteVersion::V3,
        )
        .unwrap()
    });

    let tree = RecoveryTree::build(
        notes
            .iter()
            .filter(|note| note.value() != NoteValue::ZERO)
            .map(LegacyLeaf::from),
    )
    .unwrap();
    let nullifiers = notes.each_ref().map(|note| note.nullifier(&fvk));
    let mut primary = vec![tree.anchor().root];
    primary.extend(nullifiers.map(|nf| Fp::from_repr(nf.to_bytes()).unwrap()));

    let input_notes = core::array::from_fn(|index| {
        let path = if inputs[index] == 0 {
            RecoveryPath {
                position: 0,
                siblings: [Fp::ZERO; DEPTH],
            }
        } else {
            let position = inputs[..index].iter().filter(|&&value| value != 0).count() as u32;
            tree.path(position).unwrap()
        };
        InputNote {
            preimage: qr_preimage(&notes[index]).map(Value::known),
            path: Value::known(path),
            internal: Value::known(scopes[index] == Scope::Internal),
        }
    });
    let output_notes = core::array::from_fn(|index| {
        let (_, note, _, _) = base(&mut runner, outputs[index]);
        let rho = Rho::from_bytes(&nullifiers[index].to_bytes()).unwrap();
        let seed = RandomSeed::from_bytes(*note.rseed().as_bytes(), &rho).unwrap();
        let note =
            Note::from_parts(note.recipient(), note.value(), rho, seed, NoteVersion::V3).unwrap();
        let cmx = ExtractedNoteCommitment::from(note.commitment());
        primary.push(Fp::from_repr(cmx.to_bytes()).unwrap());
        let gd = note.recipient().g_d();
        let pkd = note.recipient().pk_d().inner();
        let psi = seed.psi(&rho);
        let rcm = seed.rcm_v3(&rho, &gd, &pkd, outputs[index], &psi);
        OutputNote {
            gd: Value::known(gd.to_affine()),
            pkd: Value::known(pkd.to_affine()),
            value: Value::known(outputs[index]),
            psi: Value::known(psi),
            rcm: Value::known(rcm.inner()),
        }
    });
    let digest = blake3::hash(b"synthetic IronwoodJoinSplit");
    let digest = digest
        .as_bytes()
        .as_chunks::<{ size_of::<u128>() }>()
        .0
        .iter()
        .map(|word| Fp::from_u128(u128::from_le_bytes(*word)))
        .collect();
    let instances = vec![primary, digest, public.map(Fp::from).to_vec()];
    let circuit = IronwoodJoinSplit {
        sk: Value::known(*sk.to_bytes()),
        inputs: input_notes,
        outputs: output_notes,
    };
    (circuit, instances)
}

#[test]
fn joinsplits_inputs_from_both_address_scopes() {
    let (circuit, instances) = join_split_fixture();
    MockProver::run(ROW_LOG, &circuit, instances)
        .unwrap()
        .assert_satisfied();
}

#[test]
fn zero_value_input_can_omit_membership() {
    let (circuit, instances) = fixture_with_values([9, 0], [6, 3], [0, 0]);
    MockProver::run(ROW_LOG, &circuit, instances)
        .unwrap()
        .assert_satisfied();
}

#[test]
fn rejects_wrong_membership_for_a_nonzero_input() {
    let (mut circuit, instances) = join_split_fixture();
    circuit.inputs[1].path = circuit.inputs[1].path.clone().map(|mut path| {
        path.position ^= 1;
        path
    });
    assert!(MockProver::run(ROW_LOG, &circuit, instances)
        .unwrap()
        .verify()
        .is_err());
}

#[test]
fn rejects_wrong_scope_and_requires_the_same_key_for_both_inputs() {
    let (mut circuit, instances) = join_split_fixture();
    // The second note is still in the tree and under the right spending key.
    circuit.inputs[1].internal = Value::known(false);
    assert!(MockProver::run(ROW_LOG, &circuit, instances.clone())
        .unwrap()
        .verify()
        .is_err());

    circuit.inputs[1].internal = Value::known(true);
    circuit.sk = Value::known([42; KEY_BYTES]);
    assert!(MockProver::run(ROW_LOG, &circuit, instances)
        .unwrap()
        .verify()
        .is_err());
}

#[test]
fn rejects_an_incorrect_output_commitment() {
    let (circuit, mut instances) = join_split_fixture();
    instances[0][COMMITMENT_ROW + 1] += Fp::ONE;
    assert!(MockProver::run(ROW_LOG, &circuit, instances)
        .unwrap()
        .verify()
        .is_err());
}

mod pinned_proof {
    use super::proof::RecoveryKey;
    use super::*;
    mod support {
        include!("../../tests/support/proof_fixture.rs");
    }

    fn fixture() -> (MockProver<Fp>, Vec<Vec<Fp>>) {
        let (circuit, instances) = join_split_fixture();
        let fixture = MockProver::run(ROW_LOG, &circuit, instances.clone()).unwrap();
        (fixture, instances)
    }

    #[test]
    fn stored_join_split_proof_verifies() {
        let (fixture, instances) = fixture();
        let key = RecoveryKey::from_fixture(&fixture).unwrap();
        drop(fixture);
        let case = include_bytes!("../../tests/fixtures/recovery.bin");
        support::check(
            &key,
            &instances,
            include_bytes!("../../tests/fixtures/recovery.circuit"),
            case,
        );

        let public_len = instances.iter().map(Vec::len).sum::<usize>() * FIELD_BYTES;
        let (public, encoded_proof) = case.split_at(public_len);
        let mut fields = public.chunks_exact(FIELD_BYTES).map(|bytes| {
            Fp::from_repr_vartime(bytes.try_into().unwrap()).expect("canonical public input")
        });
        let canonical: Vec<Vec<Fp>> = instances
            .iter()
            .map(|column| fields.by_ref().take(column.len()).collect())
            .collect();
        let proof = key.read_proof(&canonical, encoded_proof).unwrap();

        for (column, row) in [
            (0, ROOT_ROW),
            (0, NULLIFIER_ROW),
            (0, NULLIFIER_ROW + 1),
            (0, COMMITMENT_ROW),
            (0, COMMITMENT_ROW + 1),
            (1, 0),
            (2, 0),
            (2, 1),
        ] {
            let mut changed = canonical.clone();
            changed[column][row] += Fp::ONE;
            assert!(!key.verify(&changed, &proof), "column {column}, row {row}");
        }

        let mut missing_digest = canonical.clone();
        missing_digest[1].clear();
        let mut missing_public_amount = canonical.clone();
        missing_public_amount[2].pop();
        let mut oversized_digest = canonical.clone();
        oversized_digest[1][0] = Fp::from_u128(u128::MAX) + Fp::ONE;
        for malformed in [missing_digest, missing_public_amount, oversized_digest] {
            assert!(key.read_proof(&malformed, encoded_proof).is_none());
            assert!(!key.verify(&malformed, &proof));
        }
    }

    #[test]
    #[ignore = "regenerates the pinned JoinSplit fixture in release mode"]
    fn write_join_split_proof_fixture() {
        let (fixture, instances) = fixture();
        let key = RecoveryKey::from_fixture(&fixture).unwrap();
        let start = std::time::Instant::now();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        println!(
            "join_split proving_ms={:.0}",
            start.elapsed().as_secs_f64() * 1_000.0
        );
        drop(fixture);
        let start = std::time::Instant::now();
        assert!(key.verify(&instances, &proof));
        println!(
            "join_split verification_ms={:.0}",
            start.elapsed().as_secs_f64() * 1_000.0
        );
        support::write("recovery", &key, &instances, &proof.to_bytes());
    }
}
