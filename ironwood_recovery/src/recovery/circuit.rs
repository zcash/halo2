//! Full-depth test circuit for one-note ZIP 2005 recovery.
//!
//! Bind the recovery key to a legacy note and check the note's membership
//! and original nullifier. The payment constraints bind a candidate output
//! and enforce the public value balance. The circuit exposes `rk` for the
//! separate RedPallas signature check.

mod curve;
mod hash;
mod keys;
mod payment;
mod proof;
mod reduction;
mod rigidity;
mod witness;

use alloc::{vec, vec::Vec};

use self::{
    curve::{CompleteCurve, CurvePoint},
    hash::{qr_preimage, HashConfig, PREIMAGE_BYTES},
    keys::ASK_DOMAIN,
    payment::{public_balance, Config as PaymentConfig, NoteFields, NOTE_DOMAIN, RATE, WIDTH},
    reduction::ReductionConfig,
};
use super::{
    prf_expand, LegacyLeaf, RecoveryPath, RecoverySpendingKey, RecoveryTree, DEPTH, KEY_BYTES,
    LEGACY_LEAF_DOMAIN, LEGACY_NODE_DOMAIN,
};
use ff::{Field, FromUniformBytes, PrimeField};
use group::{Curve, CurveAffine as _, GroupEncoding};
use halo2_gadgets::{
    ecc::chip::FixedPoint as _,
    poseidon::primitives::{ConstantLength, Hash, P128Pow5T3},
};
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
    keys::{FullViewingKey, Scope, SpendingKey},
    value::NoteValue,
    Note, NoteVersion,
};
use pasta_curves::{
    arithmetic::CurveAffine as _,
    pallas::{self, Base as Fp, Scalar},
};
use proptest::{
    strategy::{Strategy, ValueTree},
    test_runner::TestRunner,
};

type Cell = AssignedCell<Fp, Fp>;
const FIELD_BYTES: usize = 32;
const WORD_BYTES: usize = size_of::<u64>();
const FIELD_WORDS: usize = FIELD_BYTES / WORD_BYTES;
const WORD_BITS: usize = u64::BITS as usize;
const RHO_WORD: usize = 2 * FIELD_WORDS + L_VALUE / WORD_BITS;
const PSI_WORD: usize = RHO_WORD + FIELD_WORDS;
const BASE_ENCODING_BITS: usize = FIELD_WORDS * WORD_BITS;
// The primary inputs start with the recovery root, then rk and the nullifier.
const ROOT_ROW: usize = 0;
const RK_ROW: usize = ROOT_ROW + 1;
const NULLIFIER_ROW: usize = RK_ROW + 2;
const COMMITMENT_ROW: usize = NULLIFIER_ROW + 1;

/// The key witness of the statement. It holds exactly one branch, and the
/// circuit keeps private which one.
#[derive(Clone, Copy)]
enum RecoveryAuthority {
    /// `sk`, from which `ak`, `nk` and `rivk_ext` all derive.
    Legacy([u8; KEY_BYTES]),
    /// `qsk`, with the `ak` and `nk` that `rivk_ext` binds to its `qk`.
    Quantum {
        qsk: [u8; KEY_BYTES],
        ak: pallas::Affine,
        nk: Fp,
    },
}

struct RecoveryNoteOpening {
    preimage: [Value<u8>; PREIMAGE_BYTES],
    path: Value<RecoveryPath>,
    authority: Value<RecoveryAuthority>,
    internal_scope: Value<bool>,
    alpha: Value<Scalar>,
    output: NoteFields,
    owner: Value<Fp>,
}

impl Circuit<Fp> for RecoveryNoteOpening {
    type Config = (HashConfig, ReductionConfig, CompleteCurve, PaymentConfig);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            preimage: [Value::unknown(); PREIMAGE_BYTES],
            path: Value::unknown(),
            authority: Value::unknown(),
            internal_scope: Value::unknown(),
            alpha: Value::unknown(),
            output: NoteFields::unknown(),
            owner: Value::unknown(),
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        (
            HashConfig::configure(meta),
            ReductionConfig::configure(meta),
            CompleteCurve::configure(meta),
            PaymentConfig::configure(meta),
        )
    }

    fn synthesize(
        &self,
        (hash, reduction, curve, payment): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        hash.load_table(&mut layouter)?;
        curve.load(&mut layouter)?;
        let (words, rcm) = hash.note_hash_limbs(
            &reduction,
            layouter.namespace(|| "ZIP 2005 note hash"),
            &self.preimage,
        )?;
        let rho = &words[RHO_WORD..PSI_WORD];
        reduction.require_base_words(layouter.namespace(|| "canonical rho"), rho)?;
        let bits = reduction.limb_bits(layouter.namespace(|| "encoded V3 note"), &words)?;
        let blinder = reduction.limb_bits(layouter.namespace(|| "derived blinder bits"), &rcm)?;
        // Sinsemilla absorbs 255 bits each of rho and psi. The PRF absorbs
        // their full canonical encodings, and both consume the same limbs.
        let message = [
            &bits[..RHO_WORD * WORD_BITS + L_ORCHARD_BASE],
            &bits[PSI_WORD * WORD_BITS..PSI_WORD * WORD_BITS + L_ORCHARD_BASE],
        ]
        .concat();
        let commitment = curve.sinsemilla_commit(
            layouter.namespace(|| "complete legacy NoteCommit"),
            OrchardCommitDomains::NoteCommit,
            &message,
            &blinder,
        )?;
        // Complete additions produce a defined point. ZIP 2005 permits the
        // identity commitment, whose extracted x-coordinate is zero.

        // BindKeys^sk derives every key component from sk. The quantum
        // branch runs it on a placeholder and discards the result.
        let spending_key = self.authority.map(|authority| match authority {
            RecoveryAuthority::Legacy(spending_key) => spending_key,
            RecoveryAuthority::Quantum { .. } => [0; KEY_BYTES],
        });
        let derived = hash.legacy_key_limbs(
            &reduction,
            layouter.namespace(|| "legacy spending authority"),
            spending_key,
        )?;
        let ask = reduction.limb_bits(layouter.namespace(|| "ask bits"), &derived.ask)?;
        let derived_ak = curve.multiply(
            layouter.namespace(|| "spending key point"),
            spend_auth_generator(),
            &ask,
        )?;

        // The quantum branch takes ak and nk as given and binds them to qk.
        let given = self.authority.map(|authority| match authority {
            RecoveryAuthority::Legacy(_) => (pallas::Affine::identity(), Fp::ZERO),
            RecoveryAuthority::Quantum { ak, nk, .. } => (ak, nk),
        });
        let given_ak = curve.point(
            layouter.namespace(|| "quantum FVK ak"),
            witness::point("given ak", given.map(|(ak, _)| ak)),
        )?;
        let given_nk = payment.load(
            layouter.namespace(|| "quantum FVK nk"),
            given.map(|(_, nk)| nk),
        )?;
        let given_nk = reduction.base_words(layouter.namespace(|| "canonical nk"), &given_nk)?;

        // One private tag selects the branch of every key component, so that
        // a witness cannot take ak, nk and rivk_ext from different branches.
        let quantum = self.authority.map(|authority| match authority {
            RecoveryAuthority::Legacy(_) => false,
            RecoveryAuthority::Quantum { .. } => true,
        });
        let branch = payment.load(
            layouter.namespace(|| "key branch"),
            quantum.map(|quantum| Fp::from(u64::from(quantum))),
        )?;
        let ak_coordinates = reduction.choose_words(
            layouter.namespace(|| "select ak"),
            &branch,
            &[derived_ak.inner().x(), derived_ak.inner().y()],
            &[given_ak.inner().x(), given_ak.inner().y()],
        )?;
        let nk_words = reduction.choose_words(
            layouter.namespace(|| "select nk"),
            &branch,
            &derived.nk,
            &given_nk,
        )?;
        let chosen_ak = quantum
            .zip(derived_ak.inner().point())
            .zip(given_ak.inner().point())
            .map(|((quantum, derived), given)| if quantum { given } else { derived });
        let ak = curve.point(layouter.namespace(|| "ak"), witness::point("ak", chosen_ak))?;
        layouter.assign_region(
            || "bind ak to its branch",
            |mut region| {
                region.constrain_equal(ak.inner().x().cell(), ak_coordinates[0].cell())?;
                region.constrain_equal(ak.inner().y().cell(), ak_coordinates[1].cell())
            },
        )?;
        reduction.require_nonzero(
            layouter.namespace(|| "nonidentity authorization key"),
            &ak.inner().y(),
        )?;
        // The statement leaves the sign of the point free, and ak is its
        // x-coordinate wherever a hash or commitment takes it.
        let ak_words =
            reduction.base_words(layouter.namespace(|| "canonical ak"), &ak.inner().x())?;

        // rk rerandomizes ak by alpha, as in the legacy Action.
        let alpha = self.alpha.map(|alpha| {
            let bytes = alpha.to_repr();
            core::array::from_fn(|i| {
                let word = &bytes[i * WORD_BYTES..(i + 1) * WORD_BYTES];
                u64::from_le_bytes(word.try_into().unwrap())
            })
        });
        let alpha = reduction.witness_words::<FIELD_WORDS>(&mut layouter, "alpha limb", alpha)?;
        let alpha = reduction.limb_bits(layouter.namespace(|| "alpha bits"), &alpha)?;
        let randomizer = curve.multiply(
            layouter.namespace(|| "spend authorization randomizer"),
            spend_auth_generator(),
            &alpha,
        )?;
        let rk = ak.add(layouter.namespace(|| "rk"), &randomizer)?;
        reduction.require_nonzero(
            layouter.namespace(|| "nonidentity randomized key"),
            &rk.inner().y(),
        )?;
        for (row, coordinate) in [rk.inner().x(), rk.inner().y()].iter().enumerate() {
            layouter.constrain_instance(coordinate.cell(), hash.instance, RK_ROW + row)?;
        }

        // In the quantum branch rivk_ext hashes ak and nk under qk, and
        // knowing the qsk behind qk is the statement of SoK^qsk.
        let qsk = self.authority.map(|authority| match authority {
            RecoveryAuthority::Legacy(_) => [0; KEY_BYTES],
            RecoveryAuthority::Quantum { qsk, .. } => qsk,
        });
        let quantum_rivk = hash.quantum_external_rivk_limbs(
            &reduction,
            layouter.namespace(|| "qsk key binding"),
            qsk,
            &ak_words,
            &nk_words,
        )?;
        let external_rivk = reduction.choose_words(
            layouter.namespace(|| "select rivk_ext"),
            &branch,
            &derived.external_rivk,
            &quantum_rivk,
        )?;
        let internal_rivk = hash.internal_rivk_limbs(
            &reduction,
            layouter.namespace(|| "internal key binding"),
            &external_rivk,
            &ak_words,
            &nk_words,
        )?;
        let scope = payment.load(
            layouter.namespace(|| "key scope"),
            self.internal_scope
                .map(|internal| Fp::from(u64::from(internal))),
        )?;
        let rivk = reduction.choose_words(
            layouter.namespace(|| "select key scope"),
            &scope,
            &external_rivk,
            &internal_rivk,
        )?;
        let ak_bits = reduction.limb_bits(layouter.namespace(|| "ak bits"), &ak_words)?;
        let nk_bits = reduction.limb_bits(layouter.namespace(|| "nk bits"), &nk_words)?;
        let message = [&ak_bits[..L_ORCHARD_BASE], &nk_bits[..L_ORCHARD_BASE]].concat();
        let rivk = reduction.limb_bits(layouter.namespace(|| "rivk bits"), &rivk)?;
        let ivk = curve
            .sinsemilla_commit(
                layouter.namespace(|| "complete CommitIvk"),
                OrchardCommitDomains::CommitIvk,
                &message,
                &rivk,
            )?
            .inner()
            .x();
        reduction.require_nonzero(layouter.namespace(|| "nonzero ivk"), &ivk)?;
        let ivk_words = reduction.base_words(layouter.namespace(|| "canonical ivk"), &ivk)?;
        let ivk_bits = reduction.limb_bits(layouter.namespace(|| "ivk bits"), &ivk_words)?;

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
        bind_point_encoding(
            &reduction,
            layouter.namespace(|| "bind gd"),
            &gd,
            &bits[..BASE_ENCODING_BITS],
        )?;
        let pkd = curve.multiply_variable(layouter.namespace(|| "[ivk] gd"), &gd, &ivk_bits)?;
        bind_point_encoding(
            &reduction,
            layouter.namespace(|| "bind pkd"),
            &pkd,
            &bits[BASE_ENCODING_BITS..2 * BASE_ENCODING_BITS],
        )?;

        let nk = reduction.base_from_words(layouter.namespace(|| "nk"), &nk_words)?;
        let rho_value = reduction.base_from_words(layouter.namespace(|| "rho"), rho)?;
        let psi = reduction.base_from_words(layouter.namespace(|| "psi"), &words[PSI_WORD..])?;
        let prf = payment.hash(
            layouter.namespace(|| "Orchard nullifier PRF"),
            [nk, rho_value.clone()],
        )?;
        let scalar = reduction.add_base(layouter.namespace(|| "nullifier scalar"), &prf, &psi)?;
        let limbs =
            reduction.base_words(layouter.namespace(|| "canonical nullifier scalar"), &scalar)?;
        let scalar_bits = reduction.limb_bits(layouter.namespace(|| "nullifier bits"), &limbs)?;
        let mask = curve.multiply(
            layouter.namespace(|| "nullifier fixed base"),
            OrchardBaseFieldBases::NullifierK.generator(),
            &scalar_bits,
        )?;
        let nullifier = commitment
            .add(layouter.namespace(|| "Orchard nullifier"), &mask)?
            .inner()
            .x();
        layouter.constrain_instance(nullifier.cell(), hash.instance, NULLIFIER_ROW)?;

        // The new note takes the nullifier of the note it replaces as its
        // uniqueness input, as an Orchard output takes the nullifier of the
        // note spent in its Action.
        let owner = payment.load(layouter.namespace(|| "new recipient"), self.owner)?;
        let (output_cm, output_amount) = payment.commitment(
            layouter.namespace(|| "new note"),
            owner,
            nullifier.clone(),
            &self.output,
        )?;
        layouter.constrain_instance(output_cm.cell(), hash.instance, COMMITMENT_ROW)?;
        let value = words[RHO_WORD - 1].clone();
        payment.balance.enforce(
            layouter.namespace(|| "recovered bundle balance"),
            &[value],
            &[output_amount],
        )?;
        payment.bind_digest(layouter.namespace(|| "transaction digest"))?;

        let domain = payment.domain(
            layouter.namespace(|| "legacy leaf domain"),
            LEGACY_LEAF_DOMAIN,
        )?;
        let mut root = payment.hash(
            layouter.namespace(|| "legacy leaf"),
            [domain, commitment.inner().x(), rho_value],
        )?;
        let path = self.path.as_ref();
        for level in 0..DEPTH {
            root = payment.merkle_parent(
                layouter.namespace(|| "legacy path"),
                LEGACY_NODE_DOMAIN + level as u64,
                root,
                path.map(|path| path.siblings[level]),
                path.map(|path| (path.position >> level) & 1 == 1),
            )?;
        }
        layouter.constrain_instance(root.cell(), hash.instance, ROOT_ROW)
    }
}

fn bind_point_encoding(
    reduction: &ReductionConfig,
    mut layouter: impl Layouter<Fp>,
    point: &CurvePoint,
    encoded: &[Cell],
) -> Result<(), Error> {
    let x = point.inner().x();
    let y = point.inner().y();
    reduction.require_nonzero(layouter.namespace(|| "nonidentity point"), &y)?;
    let x = reduction.base_words(layouter.namespace(|| "canonical x"), &x)?;
    let y = reduction.base_words(layouter.namespace(|| "canonical y"), &y)?;
    let x = reduction.limb_bits(layouter.namespace(|| "x bits"), &x)?;
    let y = reduction.limb_bits(layouter.namespace(|| "y bits"), &y[..1])?;
    assert_eq!(encoded.len(), BASE_ENCODING_BITS);
    layouter.assign_region(
        || "bind canonical compressed point",
        |mut region| {
            for (expected, input) in x[..L_ORCHARD_BASE].iter().chain(&y[..1]).zip(encoded) {
                region.constrain_equal(expected.cell(), input.cell())?;
            }
            Ok(())
        },
    )
}

const ROW_LOG: u32 = 17;
const NOTE_VALUE: u64 = 9;
const OUTPUT_VALUE: u64 = 7;

#[derive(Clone, Copy)]
enum TestAuthority {
    Legacy,
    Quantum,
}

/// `[H^ask(sk)] G`. The statement takes it without the sign adjustment that
/// key generation applies to `ask`.
fn derived_ak(spending_key: &SpendingKey) -> pallas::Affine {
    let ask = prf_expand(spending_key.to_bytes(), ASK_DOMAIN).finalize();
    let ask = Scalar::from_uniform_bytes(ask.as_array());
    (pallas::Point::from(spend_auth_generator()) * ask).to_affine()
}

fn has_odd_y(point: pallas::Affine) -> bool {
    point.coordinates().unwrap().y().to_repr()[0] & 1 == 1
}

/// The public coordinates of `rk` for this `ak` and randomizer.
fn randomized(ak: pallas::Affine, alpha: Scalar) -> [Fp; 2] {
    let randomizer = pallas::Point::from(spend_auth_generator()) * alpha;
    let rk = (pallas::Point::from(ak) + randomizer).to_affine();
    let rk = rk.coordinates().unwrap();
    [*rk.x(), *rk.y()]
}

fn fixture_key() -> SpendingKey {
    let (spending_key, ..) = arb_spendable_note(NoteValue::ZERO, NoteVersion::V3)
        .new_tree(&mut TestRunner::deterministic())
        .unwrap()
        .current();
    spending_key
}

fn fresh_alpha() -> Scalar {
    let mut rng = rand::rng();
    Scalar::random(&mut rng)
}

fn recovery_fixture(authority: TestAuthority, scope: Scope) -> (RecoveryNoteOpening, Vec<Vec<Fp>>) {
    recovery_fixture_for(&fixture_key(), authority, scope, fresh_alpha())
}

fn recovery_fixture_for(
    spending_key: &SpendingKey,
    authority: TestAuthority,
    scope: Scope,
    alpha: Scalar,
) -> (RecoveryNoteOpening, Vec<Vec<Fp>>) {
    recovery_fixture_with(spending_key, authority, scope, NoteVersion::V3, alpha)
}

/// Build the witness and public inputs for a note of the given version. The
/// tree, the nullifier and the preimage all follow that note.
fn recovery_fixture_with(
    spending_key: &SpendingKey,
    authority: TestAuthority,
    scope: Scope,
    version: NoteVersion,
    alpha: Scalar,
) -> (RecoveryNoteOpening, Vec<Vec<Fp>>) {
    let amount = NoteValue::from_raw(NOTE_VALUE);
    let output_amount = NoteValue::from_raw(OUTPUT_VALUE);
    let mut runner = TestRunner::deterministic();
    let (_, base, _, _) = arb_spendable_note(amount, NoteVersion::V3)
        .new_tree(&mut runner)
        .unwrap()
        .current();
    let legacy_fvk = FullViewingKey::from(spending_key);
    let (fvk, authority, ak) = match authority {
        TestAuthority::Legacy => (
            legacy_fvk,
            RecoveryAuthority::Legacy(*spending_key.to_bytes()),
            derived_ak(spending_key),
        ),
        TestAuthority::Quantum => {
            let secret = RecoverySpendingKey::derive(spending_key);
            let mut bytes = legacy_fvk.to_bytes();
            bytes[2 * KEY_BYTES..].copy_from_slice(&secret.external_rivk(&legacy_fvk).to_repr());
            let fvk = FullViewingKey::from_bytes(&bytes).unwrap();
            let ak = pallas::Affine::from_bytes(&bytes[..KEY_BYTES].try_into().unwrap()).unwrap();
            let nk = Fp::from_repr(bytes[KEY_BYTES..2 * KEY_BYTES].try_into().unwrap()).unwrap();
            let qsk = secret.0;
            (fvk, RecoveryAuthority::Quantum { qsk, ak, nk }, ak)
        }
    };
    let note = Note::from_parts(
        fvk.address(base.recipient().diversifier(), scope),
        base.value(),
        base.rho(),
        *base.rseed(),
        version,
    )
    .unwrap();
    // Use a distinct first leaf to exercise the right-child branch.
    let (_, sibling, _, _) = arb_spendable_note(NoteValue::ZERO, NoteVersion::V3)
        .new_tree(&mut runner)
        .unwrap()
        .current();
    let tree = RecoveryTree::build([LegacyLeaf::from(&sibling), LegacyLeaf::from(&note)]).unwrap();
    let mut public = vec![tree.anchor().root];
    public.extend(randomized(ak, alpha));
    let nullifier = Fp::from_repr(note.nullifier(&fvk).to_bytes()).unwrap();
    public.push(nullifier);

    let mut rng = rand::rng();
    let owner = Fp::random(&mut rng);
    let nonce = Fp::random(&mut rng);
    let output_cm = Hash::<Fp, P128Pow5T3, ConstantLength<5>, WIDTH, RATE>::init().hash([
        Fp::from(NOTE_DOMAIN),
        owner,
        Fp::from(output_amount.inner()),
        nonce,
        nullifier,
    ]);
    public.push(output_cm);
    let digest = blake3::hash(b"synthetic Ironwood recovery payment");
    let digest = digest
        .as_bytes()
        .as_chunks::<{ size_of::<u128>() }>()
        .0
        .iter()
        .map(|word| Fp::from_u128(u128::from_le_bytes(*word)))
        .collect::<Vec<_>>();
    let mut instances = vec![public, digest];
    instances.extend(public_balance(amount - output_amount));
    let circuit = RecoveryNoteOpening {
        preimage: qr_preimage(&note).map(Value::known),
        path: Value::known(tree.path(1).unwrap()),
        authority: Value::known(authority),
        internal_scope: Value::known(scope == Scope::Internal),
        alpha: Value::known(alpha),
        owner: Value::known(owner),
        output: NoteFields {
            value: Value::known(output_amount),
            nonce: Value::known(nonce),
        },
    };
    (circuit, instances)
}

fn satisfied(circuit: &RecoveryNoteOpening, instances: Vec<Vec<Fp>>) -> bool {
    let prover = MockProver::run(ROW_LOG, circuit, instances).unwrap();
    prover.verify().is_ok()
}

#[test]
fn recovery_fixture_uses_fresh_private_randomizers() {
    let (_, first) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    let (_, second) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    assert_eq!(&first[0][..RK_ROW], &second[0][..RK_ROW]);
    assert_eq!(first[0][NULLIFIER_ROW], second[0][NULLIFIER_ROW]);
    assert_ne!(
        &first[0][RK_ROW..RK_ROW + 2],
        &second[0][RK_ROW..RK_ROW + 2]
    );
    assert_ne!(first[0][COMMITMENT_ROW], second[0][COMMITMENT_ROW]);
}

#[test]
fn recovers_both_key_branches_and_address_scopes() {
    for authority in [TestAuthority::Legacy, TestAuthority::Quantum] {
        for scope in [Scope::External, Scope::Internal] {
            let (circuit, instances) = recovery_fixture(authority, scope);
            let prover = MockProver::run(ROW_LOG, &circuit, instances).unwrap();
            prover.assert_satisfied();
        }
    }
}

#[test]
fn recovers_internal_notes_for_either_sign_of_ak() {
    // The internal rivk hashes ak as an x-coordinate, so a legacy key
    // recovers its change whichever sign `[H^ask(sk)] G` has.
    assert!(!has_odd_y(derived_ak(&fixture_key())));
    let spending_key = (1..)
        .filter_map(|byte| SpendingKey::from_bytes([byte; KEY_BYTES]).into_option())
        .find(|spending_key| has_odd_y(derived_ak(spending_key)))
        .unwrap();
    let (circuit, instances) = recovery_fixture_for(
        &spending_key,
        TestAuthority::Legacy,
        Scope::Internal,
        fresh_alpha(),
    );
    assert!(satisfied(&circuit, instances));
}

#[test]
fn rejects_wrong_balance_for_recovered_legacy_note() {
    let (circuit, mut instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    let amount = NoteValue::from_raw(NOTE_VALUE);
    let output_amount = NoteValue::from_raw(OUTPUT_VALUE);
    instances.pop();
    instances.extend(public_balance(amount - amount));
    assert_ne!(amount, output_amount);
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_wrong_quantum_secret_and_scope() {
    let (mut circuit, instances) = recovery_fixture(TestAuthority::Quantum, Scope::Internal);
    circuit.authority = circuit.authority.map(|authority| match authority {
        RecoveryAuthority::Quantum { ak, nk, .. } => RecoveryAuthority::Quantum {
            qsk: [0; KEY_BYTES],
            ak,
            nk,
        },
        RecoveryAuthority::Legacy(_) => unreachable!(),
    });
    assert!(!satisfied(&circuit, instances));

    let (mut circuit, instances) = recovery_fixture(TestAuthority::Legacy, Scope::Internal);
    circuit.internal_scope = Value::known(false);
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_an_rk_that_does_not_rerandomize_ak() {
    let (circuit, mut instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    instances[0][RK_ROW] += Fp::ONE;
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_identity_randomized_key() {
    let spending_key = fixture_key();
    let ask = prf_expand(spending_key.to_bytes(), ASK_DOMAIN).finalize();
    let ask = Scalar::from_uniform_bytes(ask.as_array());
    let (mut circuit, mut instances) = recovery_fixture_for(
        &spending_key,
        TestAuthority::Legacy,
        Scope::External,
        fresh_alpha(),
    );
    circuit.alpha = Value::known(-ask);
    instances[0][RK_ROW..RK_ROW + 2].fill(Fp::ZERO);
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_a_quantum_address_under_the_legacy_branch() {
    // The owner of a quantum address holds the sk that its qsk came from,
    // but BindKeys^sk derives another rivk_ext from it. The public rk
    // follows the legacy ak, so only the key binding can fail.
    let spending_key = fixture_key();
    let alpha = fresh_alpha();
    let (mut circuit, mut instances) = recovery_fixture_for(
        &spending_key,
        TestAuthority::Quantum,
        Scope::External,
        alpha,
    );
    let rk = randomized(derived_ak(&spending_key), alpha);
    instances[0][RK_ROW..RK_ROW + 2].copy_from_slice(&rk);
    circuit.authority = Value::known(RecoveryAuthority::Legacy(*spending_key.to_bytes()));
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_tampered_public_inputs() {
    let (circuit, instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    for row in [ROOT_ROW, NULLIFIER_ROW, COMMITMENT_ROW] {
        let mut tampered = instances.clone();
        tampered[0][row] += Fp::ONE;
        assert!(!satisfied(&circuit, tampered), "row {row}");
    }
}

#[test]
fn rejects_an_incorrect_legacy_path() {
    let (mut circuit, instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    circuit.path = circuit.path.map(|mut path| {
        path.position ^= 1;
        path
    });
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_another_value_for_the_recovered_note() {
    // The leaf fixes the value through the note randomness, which hashes
    // every field. A balance that follows the claimed value does not help.
    let (mut circuit, mut instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    let value = hash::DOMAIN_OFFSET + 1 + 2 * FIELD_BYTES;
    circuit.preimage[value] = circuit.preimage[value].map(|byte| byte ^ 1);
    let claimed = NoteValue::from_raw(NOTE_VALUE ^ 1);
    instances.pop();
    instances.extend(public_balance(claimed - NoteValue::from_raw(OUTPUT_VALUE)));
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_a_note_with_legacy_commitment_randomness() {
    // A V2 note derives rcm from rseed and rho alone. Its commitment may be
    // in the tree, but the relation opens only the ZIP 2005 derivation.
    let (circuit, instances) = recovery_fixture_with(
        &fixture_key(),
        TestAuthority::Legacy,
        Scope::External,
        NoteVersion::V2,
        fresh_alpha(),
    );
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_another_spending_key_for_a_legacy_note() {
    // The public rk follows the other key's ak, so only the key binding
    // between that key and the note's address can fail.
    let other = SpendingKey::from_bytes([7; KEY_BYTES]).unwrap();
    let alpha = fresh_alpha();
    let (mut circuit, mut instances) = recovery_fixture_for(
        &fixture_key(),
        TestAuthority::Legacy,
        Scope::External,
        alpha,
    );
    let rk = randomized(derived_ak(&other), alpha);
    instances[0][RK_ROW..RK_ROW + 2].copy_from_slice(&rk);
    circuit.authority = Value::known(RecoveryAuthority::Legacy(*other.to_bytes()));
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn rejects_a_viewing_key_holder_under_the_quantum_branch() {
    // A full viewing key reveals the ak and nk of a legacy address. With a
    // qsk of the holder's choice they derive another rivk_ext.
    let spending_key = fixture_key();
    let viewing_key = FullViewingKey::from(&spending_key).to_bytes();
    let ak = pallas::Affine::from_bytes(&viewing_key[..KEY_BYTES].try_into().unwrap()).unwrap();
    let nk = Fp::from_repr(viewing_key[KEY_BYTES..2 * KEY_BYTES].try_into().unwrap()).unwrap();
    let alpha = fresh_alpha();
    let (mut circuit, mut instances) =
        recovery_fixture_for(&spending_key, TestAuthority::Legacy, Scope::External, alpha);
    instances[0][RK_ROW..RK_ROW + 2].copy_from_slice(&randomized(ak, alpha));
    circuit.authority = Value::known(RecoveryAuthority::Quantum {
        qsk: [9; KEY_BYTES],
        ak,
        nk,
    });
    assert!(!satisfied(&circuit, instances));
}

#[test]
fn recovers_under_the_quantum_branch_for_either_sign_of_ak() {
    // Only the x-coordinate of ak enters a hash or a commitment. The prover
    // takes the sign whose rk the signer can sign for.
    let alpha = fresh_alpha();
    let (mut circuit, mut instances) = recovery_fixture_for(
        &fixture_key(),
        TestAuthority::Quantum,
        Scope::External,
        alpha,
    );
    let mut negated = pallas::Affine::identity();
    circuit.authority = circuit.authority.map(|authority| match authority {
        RecoveryAuthority::Quantum { qsk, ak, nk } => {
            negated = -ak;
            RecoveryAuthority::Quantum { qsk, ak: -ak, nk }
        }
        RecoveryAuthority::Legacy(_) => unreachable!(),
    });
    let rk = randomized(negated, alpha);
    assert_ne!(instances[0][RK_ROW..RK_ROW + 2], rk);
    instances[0][RK_ROW..RK_ROW + 2].copy_from_slice(&rk);
    assert!(satisfied(&circuit, instances));
}

#[test]
fn leaves_the_transaction_digest_to_the_transcript() {
    // No constraint reads the digest, so the relation holds for any value.
    // A proof binds it because the verifier hashes the public inputs.
    let (circuit, mut instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    instances[1][0] += Fp::ONE;
    assert!(satisfied(&circuit, instances));
}

#[test]
fn signer_uses_the_unadjusted_key_of_the_legacy_branch() {
    use orchard::{
        keys::SpendAuthorizingKey,
        primitives::redpallas::{SigningKey, SpendAuth, VerificationKey},
    };
    use rand_core::SeedableRng;

    // The statement takes `[H^ask(sk)] G` as ak, whatever its sign. A wallet
    // stores ask negated when that point has an odd y, so its own signature
    // verifies under the proof's rk only for a point with an even y.
    let message = b"recovery spend authorization";
    let scalar = Scalar::from_uniform_bytes(&[5; 64]);
    for odd in [false, true] {
        let spending_key = (1..)
            .filter_map(|byte| SpendingKey::from_bytes([byte; KEY_BYTES]).into_option())
            .find(|spending_key| has_odd_y(derived_ak(spending_key)) == odd)
            .unwrap();
        let [x, y] = randomized(derived_ak(&spending_key), scalar);
        let exposed = pallas::Affine::from_xy(x, y).unwrap().to_bytes();
        let rk = VerificationKey::<SpendAuth>::try_from(exposed).unwrap();

        let ask = prf_expand(spending_key.to_bytes(), ASK_DOMAIN).finalize();
        let ask = Scalar::from_uniform_bytes(ask.as_array());
        let unadjusted = SigningKey::<SpendAuth>::try_from(ask.to_repr()).unwrap();
        let mut rng = chacha20::ChaCha20Rng::from_seed([3; 32]);
        let signature = unadjusted.randomize(&scalar).sign(&mut rng, message);
        assert!(rk.verify(message, &signature).is_ok());

        let wallet = SpendAuthorizingKey::from(&spending_key).randomize(&scalar);
        let signature = wallet.sign(&mut rng, message);
        assert_eq!(rk.verify(message, &signature).is_ok(), !odd);
    }
}

/// Prove one recovery under each key branch with the recovery FRI profile,
/// and verify both under one key.
#[test]
#[ignore = "run in release mode with about 6 GiB available for proving"]
fn proves_recoveries_under_fri() {
    use self::proof::RecoveryKey;
    use std::time::Instant;

    let (circuit, instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
    let fixture = MockProver::run(ROW_LOG, &circuit, instances.clone()).unwrap();
    let key = RecoveryKey::from_fixture(&fixture).unwrap();
    let start = Instant::now();
    let proof = key.prove_fixture(&fixture, &instances).unwrap();
    let proving = start.elapsed();
    drop(fixture);
    let start = Instant::now();
    assert!(key.verify(&instances, &proof));
    println!(
        "recovery proving_ms={:.0} verification_ms={:.0} proof_bytes={}",
        proving.as_secs_f64() * 1_000.0,
        start.elapsed().as_secs_f64() * 1_000.0,
        proof.to_bytes().len(),
    );

    let proof = key.read_proof(&instances, &proof.to_bytes()).unwrap();
    assert!(key.verify(&instances, &proof));

    // The verifier hashes every public input, including the transaction
    // digest, into its proof transcript. This check tests transcript binding;
    // it does not establish chosen-message signature-of-knowledge security.
    let balance = instances.len() - 1;
    for (column, row) in [
        (0, 0),
        (0, RK_ROW),
        (0, NULLIFIER_ROW),
        (0, COMMITMENT_ROW),
        (1, 0),
        (balance, 0),
    ] {
        let mut tampered = instances.clone();
        tampered[column][row] += Fp::ONE;
        assert!(!key.verify(&tampered, &proof), "column {column} row {row}");
    }

    // The key does not depend on the witness, so it serves the other branch
    // and scope. Neither proof verifies for the other statement.
    let (circuit, other) = recovery_fixture(TestAuthority::Quantum, Scope::Internal);
    let fixture = MockProver::run(ROW_LOG, &circuit, other.clone()).unwrap();
    let other_proof = key.prove_fixture(&fixture, &other).unwrap();
    assert!(key.verify(&other, &other_proof));
    assert!(!key.verify(&instances, &other_proof));
    assert!(!key.verify(&other, &proof));
}

mod pinned_proof {
    use super::proof::RecoveryKey;
    use super::*;
    mod support {
        include!("../../tests/support/proof_fixture.rs");
    }

    fn fixture() -> (MockProver<Fp>, Vec<Vec<Fp>>) {
        let (circuit, instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
        let fixture = MockProver::run(ROW_LOG, &circuit, instances.clone()).unwrap();
        (fixture, instances)
    }

    #[test]
    fn stored_recovery_proof_verifies() {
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

        let mut missing_digest = canonical.clone();
        missing_digest[1].clear();
        let mut extra_primary_row = canonical.clone();
        extra_primary_row[0].push(Fp::ZERO);
        let mut identity_rk = canonical.clone();
        identity_rk[0][RK_ROW..RK_ROW + 2].fill(Fp::ZERO);
        let mut oversized_digest_word = canonical.clone();
        oversized_digest_word[1][0] = Fp::from_u128(u128::MAX) + Fp::ONE;
        for malformed in [
            missing_digest,
            extra_primary_row,
            identity_rk,
            oversized_digest_word,
        ] {
            assert!(key.read_proof(&malformed, encoded_proof).is_none());
            assert!(!key.verify(&malformed, &proof));
        }
    }

    #[test]
    fn recovery_prover_rejects_missing_digest() {
        let (circuit, mut instances) = recovery_fixture(TestAuthority::Legacy, Scope::External);
        instances[1].clear();
        let fixture = MockProver::run(ROW_LOG, &circuit, instances.clone()).unwrap();
        fixture.assert_satisfied();
        let key = RecoveryKey::from_fixture(&fixture).unwrap();
        assert!(key.prove_fixture(&fixture, &instances).is_none());
    }

    #[test]
    #[ignore = "regenerates the pinned recovery fixture in release mode"]
    fn write_recovery_proof_fixture() {
        let (fixture, instances) = fixture();
        let key = RecoveryKey::from_fixture(&fixture).unwrap();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        drop(fixture);
        assert!(key.verify(&instances, &proof));
        support::write("recovery", &key, &instances, &proof.to_bytes());
    }
}
