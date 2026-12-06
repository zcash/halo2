//! Private PRF preimages for both ZIP 2005 recovery-key branches and scopes.

use alloc::vec::Vec;

use super::{
    hash::{HashConfig, Hasher, NIBBLES, NIBBLES_PER_BYTE},
    reduction::ReductionConfig,
    Cell, Fp, Scalar,
};
use crate::recovery::{KEY_BYTES, QK_CONTEXT, RIVK_EXT_DOMAIN};
use halo2_proofs::{
    circuit::{Layouter, Value},
    plonk::Error,
};

/// PrfExpand domains for the three Orchard components in BindKeys^sk.
pub(super) const ASK_DOMAIN: u8 = 0x06;
const NK_DOMAIN: u8 = 0x07;
const LEGACY_RIVK_DOMAIN: u8 = 0x08;
const INTERNAL_RIVK_DOMAIN: u8 = 0x83;

/// Canonical radix-2^64 limbs. The scalar and base values use distinct moduli.
pub(super) struct LegacyKeyLimbs {
    pub(super) ask: Vec<Cell>,
    pub(super) nk: Vec<Cell>,
    pub(super) external_rivk: Vec<Cell>,
}

impl HashConfig {
    pub(super) fn legacy_key_limbs(
        &self,
        reduction: &ReductionConfig,
        mut layouter: impl Layouter<Fp>,
        spending_key: Value<[u8; KEY_BYTES]>,
    ) -> Result<LegacyKeyLimbs, Error> {
        let [ask_hash, nk_hash, rivk_hash] = layouter.assign_region(
            || "ZIP 2005 BindKeys^sk PRFs",
            |mut region| {
                let mut hasher = Hasher::new(self, &mut region)?;
                let key = hasher.assign_preimage(&spending_key.transpose_array())?;
                Ok([
                    hasher.expand_key(&key, ASK_DOMAIN)?,
                    hasher.expand_key(&key, NK_DOMAIN)?,
                    hasher.expand_key(&key, LEGACY_RIVK_DOMAIN)?,
                ])
            },
        )?;

        Ok(LegacyKeyLimbs {
            ask: reduction.reduce::<Scalar>(layouter.namespace(|| "ask mod Fq"), &ask_hash)?,
            nk: reduction.reduce::<Fp>(layouter.namespace(|| "nk mod Fp"), &nk_hash)?,
            external_rivk: reduction
                .reduce::<Scalar>(layouter.namespace(|| "legacy rivk mod Fq"), &rivk_hash)?,
        })
    }

    /// Bind qsk to qk with BLAKE3 and derive rivk_ext from qk, ak and nk.
    /// The PRF takes ak as its x-coordinate alone, whichever sign the
    /// point has.
    pub(super) fn quantum_external_rivk_limbs(
        &self,
        reduction: &ReductionConfig,
        mut layouter: impl Layouter<Fp>,
        qsk: Value<[u8; KEY_BYTES]>,
        ak_words: &[Cell],
        nk_words: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        let digest = layouter.assign_region(
            || "ZIP 2005 qsk and external rivk",
            |mut region| {
                let mut hasher = Hasher::new(self, &mut region)?;
                let secret = hasher.assign_preimage(&qsk.transpose_array())?;
                let qk = hasher.blake3(QK_CONTEXT, &secret)?;
                let ak = hasher.encode_words(ak_words.iter())?;
                let nk = hasher.encode_words(nk_words.iter())?;
                hasher.expand_rivk(&qk, RIVK_EXT_DOMAIN, &ak, &nk)
            },
        )?;
        reduction.reduce::<Scalar>(layouter.namespace(|| "qsk rivk_ext mod Fq"), &digest)
    }

    /// Derive the internal incoming-viewing-key randomness from rivk_ext.
    pub(super) fn internal_rivk_limbs(
        &self,
        reduction: &ReductionConfig,
        mut layouter: impl Layouter<Fp>,
        external_rivk: &[Cell],
        ak_words: &[Cell],
        nk_words: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        let digest = layouter.assign_region(
            || "ZIP 32 internal rivk",
            |mut region| {
                let mut hasher = Hasher::new(self, &mut region)?;
                let key = hasher.encode_words(external_rivk.iter())?;
                let ak = hasher.encode_words(ak_words.iter())?;
                let nk = hasher.encode_words(nk_words.iter())?;
                hasher.expand_rivk(&key, INTERNAL_RIVK_DOMAIN, &ak, &nk)
            },
        )?;
        reduction.reduce::<Scalar>(layouter.namespace(|| "internal rivk mod Fq"), &digest)
    }
}

impl Hasher<'_, '_> {
    fn expand_key(&mut self, key: &[Cell], domain: u8) -> Result<Vec<Cell>, Error> {
        assert_eq!(key.len(), KEY_BYTES * NIBBLES_PER_BYTE);
        let mut message = key.to_vec();
        let domain = self.constant::<NIBBLES>(u64::from(domain));
        message.extend_from_slice(&domain[..NIBBLES_PER_BYTE]);
        self.hash(&message)
    }

    fn expand_rivk(
        &mut self,
        key: &[Cell],
        domain: u8,
        ak_encoding: &[Cell],
        nk_encoding: &[Cell],
    ) -> Result<Vec<Cell>, Error> {
        assert_eq!(key.len(), KEY_BYTES * NIBBLES_PER_BYTE);
        assert_eq!(ak_encoding.len(), KEY_BYTES * NIBBLES_PER_BYTE);
        assert_eq!(nk_encoding.len(), KEY_BYTES * NIBBLES_PER_BYTE);
        let mut message = Vec::with_capacity((KEY_BYTES * 3 + 1) * NIBBLES_PER_BYTE);
        message.extend_from_slice(key);
        let separator = self.constant::<NIBBLES>(u64::from(domain));
        message.extend_from_slice(&separator[..NIBBLES_PER_BYTE]);
        message.extend_from_slice(ak_encoding);
        message.extend_from_slice(nk_encoding);
        self.hash(&message)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use proptest::{
        strategy::{Strategy, ValueTree},
        test_runner::TestRunner,
    };

    use super::super::curve::CompleteCurve;
    use super::*;
    use ff::PrimeField;
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::MockProver,
        plonk::{Circuit, ConstraintSystem},
    };
    use orchard::{
        builder::testing::arb_spendable_note,
        constants::fixed_bases::spend_auth_g::generator as spend_auth_generator,
        keys::{FullViewingKey, Scope},
        value::NoteValue,
        NoteVersion,
    };

    struct LegacyKeys {
        spending_key: Value<[u8; KEY_BYTES]>,
    }

    impl Circuit<Fp> for LegacyKeys {
        type Config = (HashConfig, ReductionConfig, CompleteCurve);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                spending_key: Value::unknown(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
            (
                HashConfig::configure(meta),
                ReductionConfig::configure(meta),
                CompleteCurve::configure(meta),
            )
        }

        fn synthesize(
            &self,
            (hash, reduction, curve): Self::Config,
            mut layouter: impl Layouter<Fp>,
        ) -> Result<(), Error> {
            hash.load_table(&mut layouter)?;
            let limbs = hash.legacy_key_limbs(
                &reduction,
                layouter.namespace(|| "legacy key derivation"),
                self.spending_key,
            )?;
            curve.load(&mut layouter)?;
            let ask =
                reduction.limb_bits(layouter.namespace(|| "canonical ask bits"), &limbs.ask)?;
            let ak = curve.multiply(
                layouter.namespace(|| "ak from the legacy spending key"),
                spend_auth_generator(),
                &ask,
            )?;
            let ak_x = ak.inner().x();
            for (row, cell) in core::iter::once(&ak_x)
                .chain(&limbs.nk)
                .chain(&limbs.external_rivk)
                .enumerate()
            {
                layouter.constrain_instance(cell.cell(), hash.instance, row)?;
            }
            Ok(())
        }
    }

    // Three BLAKE2b compressions and their respective canonical reductions.
    const ROW_LOG: u32 = 16;

    #[test]
    fn matches_legacy_orchard_key_prfs() {
        let (sk, _, _, _) = arb_spendable_note(NoteValue::ZERO, NoteVersion::V3)
            .new_tree(&mut TestRunner::deterministic())
            .unwrap()
            .current();
        let fvk = FullViewingKey::from(&sk);
        let ak = Fp::from_repr(fvk.to_bytes()[..KEY_BYTES].try_into().unwrap()).unwrap();
        let mut expected = vec![ak];
        expected.extend(
            [
                fvk.nk().inner().to_repr(),
                fvk.rivk(Scope::External).inner().to_repr(),
            ]
            .iter()
            .flat_map(|bytes| bytes.as_chunks::<{ size_of::<u64>() }>().0)
            .map(|word| Fp::from(u64::from_le_bytes(*word))),
        );
        let circuit = LegacyKeys {
            spending_key: Value::known(*sk.to_bytes()),
        };
        MockProver::run(ROW_LOG, &circuit, vec![expected])
            .unwrap()
            .assert_satisfied();
    }
}
