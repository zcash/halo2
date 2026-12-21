//! A BLAKE2b-512 chip over the Pallas base field.
//!
//! The chip holds each 64-bit word as sixteen little-endian nibbles. A lookup constrains
//! every XOR and every nibble a hash takes as input, and gates constrain the additions,
//! the one-bit rotations and the packing of nibbles into words. A hash takes its
//! personalization as a parameter, and no key.

use crate::utilities::{range_check, reduction::CheckedWord, rigidity::Witness};
use ff::PrimeField;
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, Region, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Selector, TableColumn},
    poly::Rotation,
};
use pasta_curves::pallas;

#[cfg(feature = "unstable-hinoki")]
pub mod binary;

type Cell = AssignedCell<pallas::Base, pallas::Base>;

/// A cell constrained to hold one nibble (a value from 0 through 15).
///
/// The field is private so callers can only obtain a nibble from the hasher's
/// range-checked assignments or constants. This is the input type for [`Blake2bHasher::hash`].
#[derive(Clone, Debug)]
pub struct CheckedNibble(pub(crate) Cell);

impl CheckedNibble {
    /// The assigned cell, for binding this nibble to another circuit value.
    pub fn cell(&self) -> &Cell {
        &self.0
    }
}

const WORD_BYTES: usize = std::mem::size_of::<u64>();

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
pub(crate) const MIX_COLUMNS: [[usize; 4]; 8] = [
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
/// The number of 64-bit words in a BLAKE2b-512 digest.
pub const DIGEST_WORDS: usize = IV.len();
const PARAMETER_WORD: u64 = 0x0101_0040; // Fanout 1, depth 1, no key, 64-byte digest.
/// The personalization fills the last two words of the parameter block.
pub const PERSONALIZATION_BYTES: usize = 2 * WORD_BYTES;

fn initial_state(personalization: &[u8; PERSONALIZATION_BYTES]) -> [u64; DIGEST_WORDS] {
    let mut initial = IV;
    initial[0] ^= PARAMETER_WORD;
    for (word, personal) in initial[6..]
        .iter_mut()
        .zip(personalization.as_chunks::<WORD_BYTES>().0)
    {
        *word ^= u64::from_le_bytes(*personal);
    }
    initial
}

fn compression_iv(bytes: usize, last: bool) -> [u64; DIGEST_WORDS] {
    let mut iv = IV;
    iv[4] ^= bytes as u64;
    if last {
        iv[6] = !iv[6];
    }
    iv
}

pub(crate) const NIBBLE_BITS: usize = 4;
const RADIX: u64 = 1 << NIBBLE_BITS;
/// The number of nibbles in a 64-bit word.
pub const NIBBLES: usize = u64::BITS as usize / NIBBLE_BITS;
/// The number of nibbles in a byte.
pub const NIBBLES_PER_BYTE: usize = u8::BITS as usize / NIBBLE_BITS;
const HIGH_BIT_SHIFT: usize = NIBBLE_BITS - 1;

pub(crate) type Word<const N: usize = NIBBLES> = [Cell; N];

/// Where a lane in capture mode assigns the hashes that it delegates to Hinoki, and
/// the personalization of all of them. [`binary::CapturedHashes`] reads the hashes
/// back from it.
#[cfg(feature = "unstable-hinoki")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BinaryCapture {
    // The column that receives a copy of each call's preimage nibbles.
    inputs: Column<Advice>,
    // The column that receives each call's eight digest words, from the call's first
    // input row.
    outputs: Column<Advice>,
    personalization: [u8; PERSONALIZATION_BYTES],
}

#[cfg(feature = "unstable-hinoki")]
impl BinaryCapture {
    /// The personalization of every captured call. The lane rejects a call with any
    /// other personalization, so the binary circuit takes it from the configuration
    /// rather than from the witness.
    pub fn personalization(&self) -> &[u8; PERSONALIZATION_BYTES] {
        &self.personalization
    }
}

/// Configuration of one lane of the BLAKE2b chip.
///
/// A lane is a set of advice columns that hashes in its own regions. Lanes share the
/// lookup table, so a circuit can add one with [`Blake2bConfig::second_lane`] to lay out
/// hashes side by side.
#[derive(Clone, Debug)]
pub struct Blake2bConfig {
    left: Column<Advice>,
    right: Column<Advice>,
    aux: Column<Advice>,
    nibble: Column<Advice>,
    high: Column<Advice>,
    carry: Column<Advice>,
    rotated: Column<Advice>,
    packed: Column<Advice>,
    #[cfg(feature = "unstable-hinoki")]
    binary_capture: Option<BinaryCapture>,
    truth_table: [TableColumn; 4],
    range: Selector,
    xor: Selector,
    add: Selector,
    rotate: Selector,
    pack: Selector,
}

impl Blake2bConfig {
    /// Configures the first lane and the XOR and range table that every lane shares.
    /// The chip assigns its constant nibbles through the constant column that the
    /// caller enables.
    pub fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self {
        let truth_table = core::array::from_fn(|_| meta.lookup_table_column());
        Self::configure_lane(meta, truth_table)
    }

    /// A separate set of advice columns that shares the XOR and range table.
    pub fn second_lane(&self, meta: &mut ConstraintSystem<pallas::Base>) -> Self {
        Self {
            #[cfg(feature = "unstable-hinoki")]
            binary_capture: self.binary_capture,
            ..Self::configure_lane(meta, self.truth_table)
        }
    }

    /// Configure this lane and its subsequent lanes to delegate hashes under
    /// `personalization` to Hinoki.
    ///
    /// In capture mode the gadget assigns the digest but does not constrain the
    /// BLAKE2b rounds, nor the 64-bit range of the digest words. A binary circuit
    /// does: [`binary::CapturedHashes`] finds the captured calls of a circuit, and
    /// [`binary::CapturedHash::bind`] adds each call's BLAKE2b to a
    /// [`BinaryCircuitBuilder`], bound to the call's preimage nibbles and to all eight
    /// of its digest words. Pass the resulting binary circuit to
    /// [`HinokiKey::from_circuit_with_separated_binary`] at keygen. The binding
    /// of 64 output bits to each digest word is what makes the word a
    /// [`CheckedWord`].
    ///
    /// Key generation requires exactly one binding under this personalization
    /// for each captured nibble and digest word. A capture from a longer message
    /// would bind additional input cells and is rejected.
    /// A key without the binary circuit, including a key for the native prover,
    /// cannot be built.
    /// [`MockProver`] checks only this relation, so it accepts any digest.
    ///
    /// [`BinaryCircuitBuilder`]: halo2_proofs::plonk::hinoki::BinaryCircuitBuilder
    /// [`HinokiKey::from_circuit_with_separated_binary`]:
    ///     halo2_proofs::plonk::hinoki::HinokiKey::from_circuit_with_separated_binary
    /// [`MockProver`]: halo2_proofs::dev::MockProver
    #[cfg(feature = "unstable-hinoki")]
    pub fn with_binary_capture(
        mut self,
        meta: &mut ConstraintSystem<pallas::Base>,
        personalization: &[u8; PERSONALIZATION_BYTES],
    ) -> Self {
        let [inputs, outputs] = core::array::from_fn(|_| meta.advice_column());
        for (column, width) in [(inputs, NIBBLE_BITS), (outputs, u64::BITS as usize)] {
            meta.enable_equality(column);
            meta.require_exact_binary_bindings(column, width, personalization);
        }
        self.binary_capture = Some(BinaryCapture {
            inputs,
            outputs,
            personalization: *personalization,
        });
        self
    }

    /// Return where a lane in capture mode assigns its hashes, which every lane made
    /// from it shares.
    #[cfg(feature = "unstable-hinoki")]
    pub fn binary_capture(&self) -> Option<BinaryCapture> {
        self.binary_capture
    }

    fn configure_lane(
        meta: &mut ConstraintSystem<pallas::Base>,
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
                q.clone() * (a + b + c + before - z - after * pallas::Base::from(RADIX)),
                q * allowed_carry,
            ]
        });
        meta.create_gate("one-bit cyclic left rotation", |meta| {
            let q = meta.query_selector(rotate);
            let [z, top, previous_top, out] = [nibble, high, aux, rotated]
                .map(|column| meta.query_advice(column, Rotation::cur()));
            [
                q * (z * pallas::Base::from(2) - top * pallas::Base::from(RADIX) + previous_top
                    - out),
            ]
        });
        meta.create_gate("pack nibbles into a word", |meta| {
            let q = meta.query_selector(pack);
            let before = meta.query_advice(packed, Rotation::cur());
            let after = meta.query_advice(packed, Rotation::next());
            let z = meta.query_advice(nibble, Rotation::cur());
            [q * (before * pallas::Base::from(RADIX) + z - after)]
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
            #[cfg(feature = "unstable-hinoki")]
            binary_capture: None,
            truth_table,
            range,
            xor,
            add,
            rotate,
            pack,
        }
    }

    /// Load the table of nibble XORs and high bits. Lanes share the table, so a
    /// circuit loads it once, through any lane.
    pub fn load_table(&self, layouter: &mut impl Layouter<pallas::Base>) -> Result<(), Error> {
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
                                || Value::known(pallas::Base::from(value)),
                            )?;
                        }
                    }
                }
                Ok(())
            },
        )
    }
}

/// Hashes in one region of a lane, which share the cells of the constant nibbles.
#[derive(Debug)]
pub struct Blake2bHasher<'r, 'a> {
    config: &'r Blake2bConfig,
    region: &'r mut Region<'a, pallas::Base>,
    row: usize,
    constants: [Cell; RADIX as usize],
}

impl<'r, 'a> Blake2bHasher<'r, 'a> {
    /// Start hashing in `region`, with the constant nibbles on its first rows.
    pub fn new(
        config: &'r Blake2bConfig,
        region: &'r mut Region<'a, pallas::Base>,
    ) -> Result<Self, Error> {
        let constants = (0..RADIX)
            .map(|i| {
                region.assign_advice_from_constant(
                    || "constant nibble",
                    config.nibble,
                    i as usize,
                    pallas::Base::from(i),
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

    pub(crate) fn constant_word<const N: usize>(&self, word: u64) -> Word<N> {
        const { assert!(N <= NIBBLES, "a 64-bit word has sixteen nibbles") };
        let width = (N * NIBBLE_BITS) as u32;
        assert!(
            word.checked_shr(width).unwrap_or(0) == 0,
            "the constant {word:#x} does not fit in {N} nibbles"
        );
        core::array::from_fn(|i| {
            let digit = (word >> (i * NIBBLE_BITS)) % RADIX;
            self.constants[digit as usize].clone()
        })
    }

    /// The `N` checked nibbles of a constant word, least significant first.
    ///
    /// `N` is at most sixteen, and `word` must fit in `N` nibbles.
    pub fn constant<const N: usize>(&self, word: u64) -> [CheckedNibble; N] {
        self.constant_word(word).map(CheckedNibble)
    }

    /// The nibbles of a constant byte of a preimage, such as a domain separator.
    pub fn constant_byte(&self, byte: u8) -> [CheckedNibble; NIBBLES_PER_BYTE] {
        self.constant(u64::from(byte))
    }

    /// Assign the range-checked nibbles of preimage bytes, low nibble first.
    pub fn assign_preimage(&mut self, preimage: &[Value<u8>]) -> Result<Vec<CheckedNibble>, Error> {
        Ok(self
            .assign_nibbles("preimage nibble", preimage)?
            .into_iter()
            .map(CheckedNibble)
            .collect())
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
                let value = byte.map(limb).map(pallas::Base::from);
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

    /// Re-encode radix-2^64 words as little-endian hash nibbles.
    pub fn encode_words<'w>(
        &mut self,
        words: impl IntoIterator<Item = &'w CheckedWord>,
    ) -> Result<Vec<CheckedNibble>, Error> {
        let mut encoding = Vec::new();
        for word in words {
            let bytes = word.value().map(|value| -> [u8; WORD_BYTES] {
                value.to_repr()[..WORD_BYTES].try_into().unwrap()
            });
            let nibbles = self.assign_nibbles("encoded nibble", &bytes.transpose_array())?;
            let packed = self.pack_word::<NIBBLES>(nibbles.as_slice().try_into().unwrap())?;
            self.region.constrain_equal(word.cell(), packed.cell())?;
            encoding.extend(nibbles.into_iter().map(CheckedNibble));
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
                || total.map(|n| pallas::Base::from(n % RADIX)),
            )?);
            self.row += 1;
            carry = self.region.witness(
                || "next carry",
                self.config.carry,
                self.row,
                || total.map(|n| pallas::Base::from(n / RADIX)),
            )?;
        }
        let sum = result.try_into().unwrap();
        // The final carry is the only assignment on this row. The next XOR
        // can start here because it uses disjoint columns.
        let mixed = self.xor_rotated_right(xor_word, &sum, rotation)?;
        Ok((sum, mixed))
    }

    pub(crate) fn xor_rotated_right<const N: usize>(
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
                || value.map(pallas::Base::from),
            )?);
            high.push(self.region.witness(
                || "high bit",
                self.config.high,
                row,
                || value.map(|z| pallas::Base::from(z >> HIGH_BIT_SHIFT)),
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
                // Subtract in the field, as the gate does. The difference is
                // negative when a test lies about the high bit of this nibble.
                let value = (digit(&xor[i]) * Value::known(2) + digit(previous))
                    .map(pallas::Base::from)
                    - (digit(&high[i]) * Value::known(RADIX)).map(pallas::Base::from);
                rotated.push(self.region.witness(
                    || "rotated nibble",
                    self.config.rotated,
                    row,
                    || value,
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

    pub(crate) fn mix<const N: usize>(
        &mut self,
        v: &mut [Word<N>],
        [a, b, c, d]: [usize; 4],
        x: &Word<N>,
        y: &Word<N>,
        rotations: [usize; 4],
    ) -> Result<(), Error> {
        let zero = self.constant_word(0);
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
        let mut v = Vec::from(&*h);
        v.extend(compression_iv(bytes, last).map(|word| self.constant_word(word)));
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

    /// Pack at most sixteen little-endian nibbles into the word that they encode.
    pub fn pack<const N: usize>(
        &mut self,
        word: &[CheckedNibble; N],
    ) -> Result<CheckedWord, Error> {
        // Sixteen nibbles keep the packed integer below 2^64, so it neither wraps
        // modulo the field nor exceeds a word.
        const { assert!(N <= NIBBLES, "a 64-bit word has sixteen nibbles") };
        self.pack_word(&word.clone().map(|nibble| nibble.0))
            .map(CheckedWord)
    }

    fn pack_word<const N: usize>(&mut self, word: &Word<N>) -> Result<Cell, Error> {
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
            let value = acc.value().copied() * Value::known(pallas::Base::from(RADIX))
                + limb.value().copied();
            self.row += 1;
            acc = self
                .region
                .witness(|| "packed word", self.config.packed, self.row, || value)?;
        }
        self.row += 1;
        Ok(acc)
    }

    /// Witness the digest of `preimage` and lay the call out for the binary circuit.
    #[cfg(feature = "unstable-hinoki")]
    fn capture_hash(
        &mut self,
        capture: BinaryCapture,
        preimage: &[CheckedNibble],
    ) -> Result<[CheckedWord; DIGEST_WORDS], Error> {
        let bytes = preimage
            .as_chunks::<NIBBLES_PER_BYTE>()
            .0
            .iter()
            .map(|[low, high]| {
                digit(low.cell())
                    .zip(digit(high.cell()))
                    .map(|(low, high)| (low | (high << NIBBLE_BITS)) as u8)
            })
            .collect::<Value<Vec<_>>>();
        let digest = bytes.map(|bytes| {
            let hash = blake2b_simd::Params::new()
                .personal(&capture.personalization)
                .hash(&bytes);
            core::array::from_fn::<_, DIGEST_WORDS, _>(|word| {
                u64::from_le_bytes(
                    hash.as_bytes()[word * WORD_BYTES..][..WORD_BYTES]
                        .try_into()
                        .unwrap(),
                )
            })
        });
        self.assign_capture(capture, preimage, digest)
    }

    /// Lay out one captured call, which claims that `digest` is the hash of `preimage`.
    ///
    /// From the call's first row, the input column holds a copy of each preimage
    /// nibble and the output column holds the eight digest words. The call takes the
    /// rows of the longer of the two and one more, so that the input cells of two
    /// calls in a region never touch. [`binary::CapturedHashes`] reads this layout
    /// back.
    #[cfg(feature = "unstable-hinoki")]
    fn assign_capture(
        &mut self,
        BinaryCapture {
            inputs, outputs, ..
        }: BinaryCapture,
        preimage: &[CheckedNibble],
        digest: Value<[u64; DIGEST_WORDS]>,
    ) -> Result<[CheckedWord; DIGEST_WORDS], Error> {
        let start = self.row;
        for (index, nibble) in preimage.iter().enumerate() {
            nibble.cell().copy_advice(
                || "binary BLAKE2b input nibble",
                self.region,
                inputs,
                start + index,
            )?;
        }
        self.row += preimage.len().max(DIGEST_WORDS) + 1;
        let words = (0..DIGEST_WORDS)
            .map(|word| {
                self.region
                    .witness(
                        || "binary BLAKE2b digest word",
                        outputs,
                        start + word,
                        || digest.map(|words| pallas::Base::from(words[word])),
                    )
                    // The binary circuit binds 64 bits to this word.
                    .map(CheckedWord)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(words.try_into().unwrap())
    }

    /// Hash the nibbles of `preimage` under `personalization`, and return the digest as
    /// eight 64-bit words. The preimage must contain a nonzero, even number of
    /// checked nibbles, in least-significant-first order within each byte.
    ///
    /// A lane in capture mode returns [`Error::Synthesis`] for a personalization other
    /// than the one it was configured with.
    pub fn hash(
        &mut self,
        personalization: &[u8; PERSONALIZATION_BYTES],
        preimage: &[CheckedNibble],
    ) -> Result<[CheckedWord; DIGEST_WORDS], Error> {
        if preimage.is_empty() || preimage.len() % NIBBLES_PER_BYTE != 0 {
            return Err(Error::Synthesis);
        }
        #[cfg(feature = "unstable-hinoki")]
        if let Some(capture) = self.config.binary_capture {
            if *personalization != capture.personalization {
                return Err(Error::Synthesis);
            }
            return self.capture_hash(capture, preimage);
        }

        let bytes = preimage.len() / NIBBLES_PER_BYTE;
        let word_count = bytes.div_ceil(BLOCK_BYTES) * BLOCK_WORDS;
        let mut message: Vec<Cell> = preimage.iter().map(|nibble| nibble.0.clone()).collect();
        message.resize(word_count * NIBBLES, self.constants[0].clone());
        let message = message.as_chunks::<NIBBLES>().0;
        let mut h = initial_state(personalization).map(|word| self.constant_word(word));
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
        // Each word packs sixteen nibbles from the XOR lookup.
        let words = h
            .iter()
            .map(|word| self.pack_word(word).map(CheckedWord))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(words.try_into().unwrap())
    }
}

fn digit(cell: &Cell) -> Value<u64> {
    cell.value().map(|value| u64::from(value.to_repr()[0]))
}

#[cfg(test)]
mod tests {
    use ff::Field;
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::MockProver,
        plonk::{Circuit, Instance},
    };

    use super::*;
    use crate::utilities::reduction::ReductionConfig;

    const PERSONALIZATION: &[u8; PERSONALIZATION_BYTES] = b"halo2:BLAKE2b-ok";
    // A partial block, an exact full block, and two blocks with a partial tail.
    const ONE_BLOCK: usize = 65;
    const EXACT_BLOCK: usize = BLOCK_BYTES;
    const TWO_BLOCKS: usize = BLOCK_BYTES + 41;
    const ROW_LOG: u32 = 15;

    struct HashCircuit {
        preimage: Vec<Value<u8>>,
        expose_digest: bool,
    }

    impl Circuit<pallas::Base> for HashCircuit {
        type Config = (Blake2bConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                preimage: vec![Value::unknown(); self.preimage.len()],
                expose_digest: self.expose_digest,
            }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let digest = meta.instance_column();
            meta.enable_equality(digest);
            (Blake2bConfig::configure(meta), digest)
        }

        fn synthesize(
            &self,
            (config, digest): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            config.load_table(&mut layouter)?;
            let words = layouter.assign_region(
                || "hash",
                |mut region| {
                    let mut hasher = Blake2bHasher::new(&config, &mut region)?;
                    let preimage = hasher.assign_preimage(&self.preimage)?;
                    hasher.hash(PERSONALIZATION, &preimage)
                },
            )?;
            if self.expose_digest {
                for (row, word) in words.iter().enumerate() {
                    layouter.constrain_instance(word.cell(), digest, row)?;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn hashes_like_blake2b() {
        for len in [ONE_BLOCK, EXACT_BLOCK, TWO_BLOCKS] {
            let preimage: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let expected = blake2b_simd::Params::new()
                .personal(PERSONALIZATION)
                .hash(&preimage);
            let mut words: Vec<pallas::Base> = expected
                .as_array()
                .as_chunks::<WORD_BYTES>()
                .0
                .iter()
                .map(|word| pallas::Base::from(u64::from_le_bytes(*word)))
                .collect();
            let circuit = HashCircuit {
                preimage: preimage.into_iter().map(Value::known).collect(),
                expose_digest: true,
            };
            MockProver::run(ROW_LOG, &circuit, vec![words.clone()])
                .unwrap()
                .assert_satisfied();

            words[0] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![words])
                .unwrap()
                .verify()
                .is_err());
        }
    }

    #[cfg(feature = "test-dependencies")]
    #[test]
    fn rejects_lies_about_hash_intermediates() {
        use crate::utilities::rigidity;

        let circuit = HashCircuit {
            preimage: (0..ONE_BLOCK)
                .map(|i| Value::known((i * 37 + 11) as u8))
                .collect(),
            expose_digest: false,
        };
        // Only the preimage, the circuit's private input, may change; every computed value is pinned.
        assert_eq!(
            rigidity::sweep(ROW_LOG, &circuit, &[vec![]], rigidity::LIES_PER_SITE),
            rigidity::expected(&[
                ("XOR", false),
                ("high bit", false),
                ("next carry", false),
                ("packed word", false),
                ("preimage nibble", true),
                ("rotated nibble", false),
                ("sum nibble", false),
            ]),
        );
    }

    /// Re-encodes range-checked words as nibbles, and packs the nibbles back into
    /// words that must equal the originals.
    struct EncodeCircuit {
        words: [u64; 2],
    }

    impl Circuit<pallas::Base> for EncodeCircuit {
        type Config = (Blake2bConfig, ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self { words: [0; 2] }
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let nibbles = meta.instance_column();
            meta.enable_equality(nibbles);
            (
                Blake2bConfig::configure(meta),
                ReductionConfig::configure(meta),
                nibbles,
            )
        }

        fn synthesize(
            &self,
            (config, reduction, nibbles): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            config.load_table(&mut layouter)?;
            let words = reduction.witness_words(&mut layouter, "word", Value::known(self.words))?;
            let (encoded, packed) = layouter.assign_region(
                || "encode and repack",
                |mut region| {
                    let mut hasher = Blake2bHasher::new(&config, &mut region)?;
                    let encoded = hasher.encode_words(&words)?;
                    let packed = encoded
                        .as_chunks::<NIBBLES>()
                        .0
                        .iter()
                        .map(|word| hasher.pack(word))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((encoded, packed))
                },
            )?;
            layouter.assign_region(
                || "repacked words",
                |mut region| {
                    for (word, packed) in words.iter().zip(&packed) {
                        region.constrain_equal(word.cell(), packed.cell())?;
                    }
                    Ok(())
                },
            )?;
            for (row, nibble) in encoded.iter().enumerate() {
                layouter.constrain_instance(nibble.cell().cell(), nibbles, row)?;
            }
            Ok(())
        }
    }

    #[test]
    fn encodes_words_as_nibbles_and_packs_them_back() {
        for words in [[0, u64::MAX], [0x0123_4567_89ab_cdef, 1 << 63]] {
            let mut expected: Vec<_> = words
                .iter()
                .flat_map(|word| (0..NIBBLES).map(move |i| (word >> (i * NIBBLE_BITS)) % RADIX))
                .map(pallas::Base::from)
                .collect();
            let circuit = EncodeCircuit { words };
            MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
                .unwrap()
                .assert_satisfied();

            expected[NIBBLES + 1] += pallas::Base::ONE;
            assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
                .unwrap()
                .verify()
                .is_err());
        }
    }

    /// Takes the nibbles of a constant that needs more nibbles than it asks for.
    struct WideConstant;

    impl Circuit<pallas::Base> for WideConstant {
        type Config = Blake2bConfig;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            Blake2bConfig::configure(meta)
        }

        fn synthesize(
            &self,
            config: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "constant",
                |mut region| {
                    let hasher = Blake2bHasher::new(&config, &mut region)?;
                    hasher.constant::<NIBBLES_PER_BYTE>(0x100);
                    Ok(())
                },
            )
        }
    }

    #[test]
    #[should_panic(expected = "does not fit in 2 nibbles")]
    fn rejects_a_constant_wider_than_its_nibbles() {
        let _ = MockProver::run(ROW_LOG, &WideConstant, vec![]);
    }

    #[cfg(feature = "unstable-hinoki")]
    #[test]
    fn capture_mode_hashes_only_under_its_personalization() {
        const PREIMAGE: &[u8] = b"captured";

        struct CaptureCircuit {
            personalization: [u8; PERSONALIZATION_BYTES],
        }

        impl Circuit<pallas::Base> for CaptureCircuit {
            type Config = (Blake2bConfig, Column<Instance>);
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self {
                    personalization: self.personalization,
                }
            }

            fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
                let (config, digest) = HashCircuit::configure(meta);
                (config.with_binary_capture(meta, PERSONALIZATION), digest)
            }

            fn synthesize(
                &self,
                (config, digest): Self::Config,
                mut layouter: impl Layouter<pallas::Base>,
            ) -> Result<(), Error> {
                config.load_table(&mut layouter)?;
                let words = layouter.assign_region(
                    || "captured hash",
                    |mut region| {
                        let mut hasher = Blake2bHasher::new(&config, &mut region)?;
                        let bytes: Vec<_> = PREIMAGE.iter().copied().map(Value::known).collect();
                        let preimage = hasher.assign_preimage(&bytes)?;
                        hasher.hash(&self.personalization, &preimage)
                    },
                )?;
                for (row, word) in words.iter().enumerate() {
                    layouter.constrain_instance(word.cell(), digest, row)?;
                }
                Ok(())
            }
        }

        let (config, _) = CaptureCircuit::configure(&mut ConstraintSystem::default());
        let capture = config.binary_capture().unwrap();
        assert_eq!(&capture.personalization, PERSONALIZATION);
        assert_eq!(
            config
                .second_lane(&mut ConstraintSystem::default())
                .binary_capture(),
            Some(capture)
        );

        // The lane witnesses the digest under its own personalization.
        let expected = blake2b_simd::Params::new()
            .personal(PERSONALIZATION)
            .hash(PREIMAGE);
        let words: Vec<_> = expected
            .as_array()
            .as_chunks::<WORD_BYTES>()
            .0
            .iter()
            .map(|word| pallas::Base::from(u64::from_le_bytes(*word)))
            .collect();
        let circuit = CaptureCircuit {
            personalization: *PERSONALIZATION,
        };
        MockProver::run(ROW_LOG, &circuit, vec![words])
            .unwrap()
            .assert_satisfied();

        // Another personalization would disagree with the binary circuit.
        let circuit = CaptureCircuit {
            personalization: *b"another personal",
        };
        assert!(matches!(
            MockProver::run(ROW_LOG, &circuit, vec![vec![]]),
            Err(Error::Synthesis)
        ));
    }
}
