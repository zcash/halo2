//! Shared hash constraints for ZIP 2005 recovery.
//!
//! BLAKE2b constrains note randomness and key expansion. BLAKE3 handles
//! quantum-key derivation.

use alloc::{vec, vec::Vec};

use super::{
    reduction::ReductionConfig, witness::Witness, Cell, Fp, Scalar, FIELD_BYTES, WORD_BYTES,
};
use crate::recovery::PRF_EXPAND_PERSONALIZATION;
use ff::PrimeField;
use group::GroupEncoding;
use halo2_gadgets::utilities::range_check;
use halo2_proofs::{
    circuit::{Layouter, Region, SimpleFloorPlanner, Value},
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Instance, Selector, TableColumn},
    poly::Rotation,
};

/// The ZIP 2005 domain separator for the V3 note randomness preimage.
const ZIP2005_ORCHARD_QR_RCM_DOMAIN_SEPARATOR: u8 = 0x0b;

/// BLAKE2b parameters from RFC 7693, Sections 2.1, 2.6 and 2.7.
const IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
const MIX_COLUMNS: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
];
const ROUNDS: usize = 12;
const BLAKE2B_ROTATIONS: [usize; 4] = [32, 24, 16, 63];
const BLOCK_WORDS: usize = 16;
const BLOCK_BYTES: usize = BLOCK_WORDS * WORD_BYTES;
pub(super) const DIGEST_WORDS: usize = IV.len();
const PARAMETER_WORD: u64 = 0x0101_0040; // Fanout 1, depth 1, no key, 64-byte digest.

/// ZIP 2005 frames the preimage as rseed, domain, gd, pkd, value, rho, psi.
pub(super) const DOMAIN_OFFSET: usize = FIELD_BYTES;
const RHO_OFFSET: usize = DOMAIN_OFFSET + 1 + 2 * FIELD_BYTES + WORD_BYTES;
const PSI_OFFSET: usize = RHO_OFFSET + FIELD_BYTES;
pub(super) const PREIMAGE_BYTES: usize = PSI_OFFSET + FIELD_BYTES;
/// Domain of PrfExpand::PSI in zcash_spec.
const PSI_DOMAIN: u64 = 0x09;

const NIBBLE_BITS: usize = 4;
const RADIX: u64 = 1 << NIBBLE_BITS;
pub(super) const NIBBLES: usize = u64::BITS as usize / NIBBLE_BITS;
pub(super) const NIBBLES_PER_BYTE: usize = u8::BITS as usize / NIBBLE_BITS;
const HIGH_BIT_SHIFT: usize = NIBBLE_BITS - 1;

type Word<const N: usize = NIBBLES> = [Cell; N];

#[derive(Clone)]
pub(super) struct HashConfig {
    left: Column<Advice>,
    right: Column<Advice>,
    aux: Column<Advice>,
    nibble: Column<Advice>,
    high: Column<Advice>,
    carry: Column<Advice>,
    rotated: Column<Advice>,
    packed: Column<Advice>,
    pub(super) instance: Column<Instance>,
    truth_table: [TableColumn; 4],
    range: Selector,
    xor: Selector,
    add: Selector,
    rotate: Selector,
    pack: Selector,
}

impl HashConfig {
    pub(super) fn configure(meta: &mut ConstraintSystem<Fp>) -> Self {
        let constant = meta.fixed_column();
        meta.enable_constant(constant);
        let instance = meta.instance_column();
        meta.enable_equality(instance);
        let truth_table = core::array::from_fn(|_| meta.lookup_table_column());
        Self::configure_lane(meta, instance, truth_table)
    }

    /// A separate set of advice columns that shares the XOR and range table.
    pub(super) fn second_lane(&self, meta: &mut ConstraintSystem<Fp>) -> Self {
        Self::configure_lane(meta, self.instance, self.truth_table)
    }

    fn configure_lane(
        meta: &mut ConstraintSystem<Fp>,
        instance: Column<Instance>,
        truth_table: [TableColumn; 4],
    ) -> Self {
        let [left, right, aux, nibble, high, carry, rotated, packed] =
            core::array::from_fn(|_| meta.advice_column());
        for column in [left, right, aux, nibble, high, carry, rotated, packed] {
            meta.enable_equality(column);
        }
        let range = meta.complex_selector();
        let xor = meta.complex_selector();
        let add = meta.selector();
        let rotate = meta.selector();
        let pack = meta.selector();

        meta.lookup(|meta| {
            let q = meta.query_selector(range);
            let n = meta.query_advice(nibble, Rotation::cur());
            vec![(q * n, truth_table[0])]
        });
        meta.lookup(|meta| {
            let q = meta.query_selector(xor);
            let inputs = [left, right, nibble, high];
            inputs
                .into_iter()
                .zip(truth_table)
                .map(|(column, table)| {
                    (
                        q.clone() * meta.query_advice(column, Rotation::cur()),
                        table,
                    )
                })
                .collect()
        });
        meta.create_gate("addition modulo the word radix", |meta| {
            let q = meta.query_selector(add);
            let [a, b, c, z, before] = [left, right, aux, nibble, carry]
                .map(|column| meta.query_advice(column, Rotation::cur()));
            let after = meta.query_advice(carry, Rotation::next());
            let allowed_carry = range_check(after.clone(), 3);
            [
                q.clone() * (a + b + c + before - z - after * Fp::from(RADIX)),
                q * allowed_carry,
            ]
        });
        meta.create_gate("one-bit cyclic left rotation", |meta| {
            let q = meta.query_selector(rotate);
            let [z, top, previous_top, out] = [nibble, high, aux, rotated]
                .map(|column| meta.query_advice(column, Rotation::cur()));
            [q * (z * Fp::from(2) - top * Fp::from(RADIX) + previous_top - out)]
        });
        meta.create_gate("pack nibbles into a word", |meta| {
            let q = meta.query_selector(pack);
            let before = meta.query_advice(packed, Rotation::cur());
            let after = meta.query_advice(packed, Rotation::next());
            let z = meta.query_advice(nibble, Rotation::cur());
            [q * (before * Fp::from(RADIX) + z - after)]
        });

        Self {
            left,
            right,
            aux,
            nibble,
            high,
            carry,
            rotated,
            packed,
            instance,
            truth_table,
            range,
            xor,
            add,
            rotate,
            pack,
        }
    }

    pub(super) fn load_table(&self, layouter: &mut impl Layouter<Fp>) -> Result<(), Error> {
        layouter.assign_table(
            || "nibble XOR and high bit",
            |mut table| {
                for a in 0..RADIX {
                    for b in 0..RADIX {
                        let z = a ^ b;
                        let row = (a * RADIX + b) as usize;
                        for (column, value) in
                            self.truth_table
                                .into_iter()
                                .zip([a, b, z, z >> HIGH_BIT_SHIFT])
                        {
                            table.assign_cell(
                                || "truth table entry",
                                column,
                                row,
                                || Value::known(Fp::from(value)),
                            )?;
                        }
                    }
                }
                Ok(())
            },
        )
    }
}

pub(super) struct Hasher<'r, 'a> {
    config: &'r HashConfig,
    region: &'r mut Region<'a, Fp>,
    row: usize,
    constants: [Cell; RADIX as usize],
}

impl<'r, 'a> Hasher<'r, 'a> {
    pub(super) fn new(
        config: &'r HashConfig,
        region: &'r mut Region<'a, Fp>,
    ) -> Result<Self, Error> {
        let constants = (0..RADIX)
            .map(|i| {
                region.assign_advice_from_constant(
                    || "constant nibble",
                    config.nibble,
                    i as usize,
                    Fp::from(i),
                )
            })
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .unwrap();
        Ok(Self {
            config,
            region,
            row: RADIX as usize,
            constants,
        })
    }

    pub(super) fn constant<const N: usize>(&self, word: u64) -> Word<N> {
        core::array::from_fn(|i| {
            let digit = (word >> (i * NIBBLE_BITS)) % RADIX;
            self.constants[digit as usize].clone()
        })
    }

    pub(super) fn assign_preimage(&mut self, preimage: &[Value<u8>]) -> Result<Vec<Cell>, Error> {
        self.assign_nibbles("preimage nibble", preimage)
    }

    /// Assign the nibbles of each byte, low nibble first, as range-checked
    /// cells that nothing yet ties to another cell.
    fn assign_nibbles(
        &mut self,
        annotation: &'static str,
        bytes: &[Value<u8>],
    ) -> Result<Vec<Cell>, Error> {
        let mut nibbles = Vec::with_capacity(bytes.len() * NIBBLES_PER_BYTE);
        for byte in bytes {
            for i in 0..NIBBLES_PER_BYTE {
                let shift = i * NIBBLE_BITS;
                let limb = |byte: u8| (u64::from(byte) >> shift) % RADIX;
                self.config.range.enable(self.region, self.row)?;
                let value = byte.map(limb).map(Fp::from);
                nibbles.push(self.region.witness(
                    || annotation,
                    self.config.nibble,
                    self.row,
                    || value,
                )?);
                self.row += 1;
            }
        }
        Ok(nibbles)
    }

    /// Re-encode constrained radix-2^64 words as little-endian hash nibbles.
    pub(super) fn encode_words<'w>(
        &mut self,
        words: impl Iterator<Item = &'w Cell>,
    ) -> Result<Vec<Cell>, Error> {
        let mut encoding = Vec::new();
        for word in words {
            let bytes = word.value().map(|value| -> [u8; WORD_BYTES] {
                value.to_repr()[..WORD_BYTES].try_into().unwrap()
            });
            let nibbles = self.assign_nibbles("encoded nibble", &bytes.transpose_array())?;
            let packed = self.pack::<NIBBLES>(nibbles.as_slice().try_into().unwrap())?;
            self.region.constrain_equal(word.cell(), packed.cell())?;
            encoding.extend(nibbles);
        }
        Ok(encoding)
    }

    fn add_and_xor<const N: usize>(
        &mut self,
        [x, y, extra]: [&Word<N>; 3],
        xor_word: &Word<N>,
        rotation: usize,
    ) -> Result<(Word<N>, Word<N>), Error> {
        let mut carry = self.constants[0].copy_advice(
            || "initial carry",
            self.region,
            self.config.carry,
            self.row,
        )?;
        let mut result = Vec::with_capacity(N);
        for i in 0..N {
            let row = self.row;
            self.config.add.enable(self.region, row)?;
            self.config.range.enable(self.region, row)?;
            x[i].copy_advice(|| "left", self.region, self.config.left, row)?;
            y[i].copy_advice(|| "right", self.region, self.config.right, row)?;
            extra[i].copy_advice(|| "third summand", self.region, self.config.aux, row)?;
            let total = digit(&x[i]) + digit(&y[i]) + digit(&extra[i]) + digit(&carry);
            result.push(self.region.witness(
                || "sum nibble",
                self.config.nibble,
                row,
                || total.map(|n| Fp::from(n % RADIX)),
            )?);
            self.row += 1;
            carry = self.region.witness(
                || "next carry",
                self.config.carry,
                self.row,
                || total.map(|n| Fp::from(n / RADIX)),
            )?;
        }
        let sum = result.try_into().unwrap();
        // The final carry is the only assignment on this row. The next XOR
        // can start here because it uses disjoint columns.
        let mixed = self.xor_rotated_right(xor_word, &sum, rotation)?;
        Ok((sum, mixed))
    }

    fn xor_rotated_right<const N: usize>(
        &mut self,
        a: &Word<N>,
        b: &Word<N>,
        shift: usize,
    ) -> Result<Word<N>, Error> {
        let start = self.row;
        let mut xor = Vec::with_capacity(N);
        let mut high = Vec::with_capacity(N);
        for i in 0..N {
            let row = self.row;
            self.config.xor.enable(self.region, row)?;
            a[i].copy_advice(|| "left", self.region, self.config.left, row)?;
            b[i].copy_advice(|| "right", self.region, self.config.right, row)?;
            let value = digit(&a[i]).zip(digit(&b[i])).map(|(a, b)| a ^ b);
            xor.push(self.region.witness(
                || "XOR",
                self.config.nibble,
                row,
                || value.map(Fp::from),
            )?);
            high.push(self.region.witness(
                || "high bit",
                self.config.high,
                row,
                || value.map(|z| Fp::from(z >> HIGH_BIT_SHIFT)),
            )?);
            self.row += 1;
        }
        if shift % NIBBLE_BITS == NIBBLE_BITS - 1 {
            let mut rotated = Vec::with_capacity(N);
            for i in 0..N {
                let row = start + i;
                let previous = &high[(i + N - 1) % N];
                previous.copy_advice(|| "incoming high bit", self.region, self.config.aux, row)?;
                self.config.rotate.enable(self.region, row)?;
                let value = digit(&xor[i]) * Value::known(2) + digit(previous)
                    - digit(&high[i]) * Value::known(RADIX);
                rotated.push(self.region.witness(
                    || "rotated nibble",
                    self.config.rotated,
                    row,
                    || value.map(Fp::from),
                )?);
            }
            // A left rotation by one bit followed by a whole-nibble
            // rotation implements right shifts of 7 or 63 bits.
            rotated.rotate_left(((shift + 1) / NIBBLE_BITS) % N);
            Ok(rotated.try_into().unwrap())
        } else {
            assert_eq!(shift % NIBBLE_BITS, 0);
            xor.rotate_left(shift / NIBBLE_BITS);
            Ok(xor.try_into().unwrap())
        }
    }

    fn mix<const N: usize>(
        &mut self,
        v: &mut [Word<N>],
        [a, b, c, d]: [usize; 4],
        x: &Word<N>,
        y: &Word<N>,
        rotations: [usize; 4],
    ) -> Result<(), Error> {
        let zero = self.constant(0);
        (v[a], v[d]) = self.add_and_xor([&v[a], &v[b], x], &v[d], rotations[0])?;
        (v[c], v[b]) = self.add_and_xor([&v[c], &v[d], &zero], &v[b], rotations[1])?;
        (v[a], v[d]) = self.add_and_xor([&v[a], &v[b], y], &v[d], rotations[2])?;
        (v[c], v[b]) = self.add_and_xor([&v[c], &v[d], &zero], &v[b], rotations[3])?;
        Ok(())
    }

    fn compress(
        &mut self,
        h: &mut [Word],
        block: &[Word],
        bytes: usize,
        last: bool,
    ) -> Result<(), Error> {
        let mut iv = IV;
        iv[4] ^= bytes as u64;
        if last {
            iv[6] = !iv[6];
        }
        let mut v = Vec::from(&*h);
        v.extend(iv.map(|word| self.constant(word)));
        for round in 0..ROUNDS {
            let order = SIGMA[round % SIGMA.len()];
            for (positions, words) in MIX_COLUMNS.into_iter().zip(order.as_chunks::<2>().0) {
                self.mix(
                    &mut v,
                    positions,
                    &block[words[0]],
                    &block[words[1]],
                    BLAKE2B_ROTATIONS,
                )?;
            }
        }
        for (index, word) in h.iter_mut().enumerate() {
            let left = self.xor_rotated_right(word, &v[index], 0)?;
            *word = self.xor_rotated_right(&left, &v[index + DIGEST_WORDS], 0)?;
        }
        Ok(())
    }

    fn pack<const N: usize>(&mut self, word: &Word<N>) -> Result<Cell, Error> {
        let mut acc = self.constants[0].copy_advice(
            || "initial packed word",
            self.region,
            self.config.packed,
            self.row,
        )?;
        for limb in word.iter().rev() {
            self.config.pack.enable(self.region, self.row)?;
            limb.copy_advice(
                || "nibble to pack",
                self.region,
                self.config.nibble,
                self.row,
            )?;
            let value =
                acc.value().copied() * Value::known(Fp::from(RADIX)) + limb.value().copied();
            self.row += 1;
            acc = self
                .region
                .witness(|| "packed word", self.config.packed, self.row, || value)?;
        }
        self.row += 1;
        Ok(acc)
    }

    pub(super) fn hash(&mut self, preimage: &[Cell]) -> Result<Vec<Cell>, Error> {
        let bytes = preimage.len() / NIBBLES_PER_BYTE;
        let word_count = bytes.div_ceil(BLOCK_BYTES) * BLOCK_WORDS;
        let mut message = preimage.to_vec();
        message.resize(word_count * NIBBLES, self.constants[0].clone());
        let message = message.as_chunks::<NIBBLES>().0;
        let mut initial = IV;
        initial[0] ^= PARAMETER_WORD;
        for (word, personalization) in initial[6..]
            .iter_mut()
            .zip(PRF_EXPAND_PERSONALIZATION.as_chunks::<WORD_BYTES>().0)
        {
            *word ^= u64::from_le_bytes(*personalization);
        }
        let mut h: [Word; DIGEST_WORDS] = initial.map(|word| self.constant(word));
        let blocks = message.as_chunks::<BLOCK_WORDS>().0;
        let last = blocks.len() - 1;
        for (index, block) in blocks.iter().enumerate() {
            self.compress(
                &mut h,
                block,
                ((index + 1) * BLOCK_BYTES).min(bytes),
                index == last,
            )?;
        }
        h.iter().map(|word| self.pack(word)).collect()
    }
}

fn digit(cell: &Cell) -> Value<u64> {
    cell.value().map(|value| u64::from(value.to_repr()[0]))
}

impl HashConfig {
    /// Return the word encoding used in the QR hash and its reduced blinder.
    pub(super) fn note_hash_limbs(
        &self,
        reduction: &ReductionConfig,
        mut layouter: impl Layouter<Fp>,
        preimage: &[Value<u8>; PREIMAGE_BYTES],
    ) -> Result<(Vec<Cell>, Vec<Cell>), Error> {
        let (digest, psi_digest, note_words) = layouter.assign_region(
            || "ZIP 2005 BLAKE2b",
            |mut region| {
                let mut hasher = Hasher::new(self, &mut region)?;
                let note = [
                    &hasher.assign_preimage(&preimage[..DOMAIN_OFFSET])?[..],
                    &hasher.constant::<NIBBLES>(u64::from(ZIP2005_ORCHARD_QR_RCM_DOMAIN_SEPARATOR))
                        [..NIBBLES_PER_BYTE],
                    &hasher.assign_preimage(&preimage[DOMAIN_OFFSET + 1..])?[..],
                ]
                .concat();
                let domain = DOMAIN_OFFSET * NIBBLES_PER_BYTE;
                let rho = RHO_OFFSET * NIBBLES_PER_BYTE;
                let psi = PSI_OFFSET * NIBBLES_PER_BYTE;
                let psi_preimage = [
                    &note[..domain],
                    &hasher.constant::<NIBBLES>(PSI_DOMAIN)[..NIBBLES_PER_BYTE],
                    &note[rho..psi],
                ]
                .concat();
                let psi_digest = hasher.hash(&psi_preimage)?;
                let note_words = note[domain + NIBBLES_PER_BYTE..]
                    .as_chunks::<NIBBLES>()
                    .0
                    .iter()
                    .map(|word| hasher.pack(word))
                    .collect::<Result<Vec<_>, _>>()?;
                let digest = hasher.hash(&note)?;
                Ok((digest, psi_digest, note_words))
            },
        )?;
        let derived_psi =
            reduction.reduce::<Fp>(layouter.namespace(|| "Pallas base reduction"), &psi_digest)?;
        layouter.assign_region(
            || "bind psi to the committed note",
            |mut region| {
                for (input, derived) in note_words[note_words.len() - derived_psi.len()..]
                    .iter()
                    .zip(&derived_psi)
                {
                    region.constrain_equal(input.cell(), derived.cell())?;
                }
                Ok(())
            },
        )?;
        let rcm = reduction
            .reduce::<Scalar>(layouter.namespace(|| "Pallas scalar reduction"), &digest)?;
        Ok((note_words, rcm))
    }
}

pub(super) fn qr_preimage(note: &orchard::Note) -> [u8; PREIMAGE_BYTES] {
    let address = note.recipient();
    let mut bytes = Vec::with_capacity(PREIMAGE_BYTES);
    bytes.extend_from_slice(note.rseed().as_bytes());
    bytes.push(ZIP2005_ORCHARD_QR_RCM_DOMAIN_SEPARATOR);
    bytes.extend_from_slice(&address.g_d().to_bytes());
    bytes.extend_from_slice(&address.pk_d().to_bytes());
    bytes.extend_from_slice(&note.value().inner().to_le_bytes());
    bytes.extend_from_slice(&note.rho().to_bytes());
    bytes.extend_from_slice(&note.rseed().psi(&note.rho()).to_repr());
    bytes.try_into().unwrap()
}

struct QrRcmHash {
    preimage: [Value<u8>; PREIMAGE_BYTES],
}

impl Circuit<Fp> for QrRcmHash {
    type Config = (HashConfig, ReductionConfig);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            preimage: [Value::unknown(); PREIMAGE_BYTES],
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        (
            HashConfig::configure(meta),
            ReductionConfig::configure(meta),
        )
    }

    fn synthesize(
        &self,
        (config, reduction): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        config.load_table(&mut layouter)?;
        let (_, rcm) = config.note_hash_limbs(
            &reduction,
            layouter.namespace(|| "QR note hash"),
            &self.preimage,
        )?;
        for (index, word) in rcm.iter().enumerate() {
            layouter.constrain_instance(word.cell(), config.instance, index)?;
        }
        Ok(())
    }
}

mod tests {
    use proptest::prelude::*;

    use super::*;
    use ff::FromUniformBytes;
    use halo2_proofs::dev::MockProver;
    use orchard::{builder::testing::arb_spendable_note, value::NoteValue, NoteVersion};

    const ROW_LOG: u32 = 16;
    const CASES: u32 = 1;
    const NOTE_AMOUNT: u64 = 9;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(CASES))]

        #[test]
        fn matches_the_v3_note_implementation(
            (_, note, _, _) in arb_spendable_note(NoteValue::from_raw(NOTE_AMOUNT), NoteVersion::V3),
        ) {
            let address = note.recipient();
            let g_d = address.g_d();
            let pk_d = address.pk_d().inner();
            let psi = note.rseed().psi(&note.rho());
            let bytes = qr_preimage(&note);
            let hash = blake2b_simd::Params::new().personal(PRF_EXPAND_PERSONALIZATION).hash(&bytes);
            let scalar = Scalar::from_uniform_bytes(hash.as_array());
            let expected = note.rseed().rcm_v3(
                &note.rho(), &g_d, &pk_d, note.value().inner(), &psi,
            );
            prop_assert_eq!(scalar.to_repr(), expected.inner().to_repr());
            let fields = |scalar: Scalar| {
                scalar.to_repr().as_chunks::<WORD_BYTES>().0.iter()
                    .map(|word| Fp::from(u64::from_le_bytes(*word)))
                    .collect::<Vec<_>>()
            };
            let circuit = QrRcmHash { preimage: bytes.map(Value::known) };
            MockProver::run(ROW_LOG, &circuit, vec![fields(scalar)]).unwrap().assert_satisfied();

            // The new rcm corresponds to a changed preimage but the psi
            // field is inconsistent with the unchanged rseed and rho.
            let mut bytes = bytes;
            bytes[PSI_OFFSET] ^= 1;
            let hash = blake2b_simd::Params::new().personal(PRF_EXPAND_PERSONALIZATION).hash(&bytes);
            let inconsistent_psi = QrRcmHash { preimage: bytes.map(Value::known) };
            let changed = MockProver::run(ROW_LOG, &inconsistent_psi, vec![fields(Scalar::from_uniform_bytes(hash.as_array()))]).unwrap();
            prop_assert!(changed.verify().is_err());
        }
    }
}
