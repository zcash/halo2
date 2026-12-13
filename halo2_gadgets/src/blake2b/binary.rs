//! Personalized BLAKE2b-512 over binary wires, and its binding to the hashes that a
//! lane in capture mode delegates.

use core::array;
use std::collections::BTreeMap;

use halo2_proofs::plonk::{
    hinoki::{advice_column_index, BinaryCircuitBuilder, BinaryWire, CellAddress, CircuitLayout},
    Circuit,
};
use pasta_curves::pallas;

use crate::utilities::binary_arx::{commit_word, constant_word, mix, try_word, Word};

use super::{
    compression_iv, initial_state, BinaryCapture, BLAKE2B_ROTATIONS, BLOCK_BYTES, BLOCK_WORDS,
    DIGEST_WORDS, MIX_COLUMNS, NIBBLES_PER_BYTE, NIBBLE_BITS, PERSONALIZATION_BYTES, ROUNDS, SIGMA,
};

const WORD_BITS: usize = u64::BITS as usize;
const BLOCK_BITS: usize = BLOCK_BYTES * u8::BITS as usize;

/// Hash a byte-aligned message with unkeyed, personalized BLAKE2b-512.
///
/// Input bits are least significant first within each byte. The eight digest
/// words are returned in digest order, with contiguous committed bits in
/// least-significant-first order within each word.
///
/// # Errors
///
/// Returns an error for an incomplete input byte, wires from a different
/// builder, or if the builder reaches its capacity.
pub fn hash(
    circuit: &mut BinaryCircuitBuilder,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], &'static str> {
    if !message.len().is_multiple_of(u8::BITS as usize) {
        return Err("BLAKE2b input must contain whole bytes");
    }

    if circuit.folds_constants() {
        for wire in message {
            circuit.validate(wire)?;
        }
    }
    let mut h = initial_state(personalization).map(constant_word::<WORD_BITS>);
    // BLAKE2b compresses one final block even when the message is empty.
    let blocks = message.len().div_ceil(BLOCK_BITS).max(1);
    for index in 0..blocks {
        let end = ((index + 1) * BLOCK_BITS).min(message.len());
        let bits = &message[index * BLOCK_BITS..end];
        let block: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|word| {
            array::from_fn(|bit| {
                bits.get(word * WORD_BITS + bit)
                    .cloned()
                    .unwrap_or_default()
            })
        });
        let iv = compression_iv(end / u8::BITS as usize, index + 1 == blocks);
        let mut state: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|i| {
            if i < DIGEST_WORDS {
                h[i].clone()
            } else {
                constant_word(iv[i - DIGEST_WORDS])
            }
        });
        for round in 0..ROUNDS {
            let order = SIGMA[round % SIGMA.len()];
            for (positions, [x, y]) in MIX_COLUMNS.into_iter().zip(order.as_chunks::<2>().0) {
                mix(
                    circuit,
                    &mut state,
                    positions,
                    &block[*x],
                    &block[*y],
                    BLAKE2B_ROTATIONS,
                )?;
            }
        }
        for (i, word) in h.iter_mut().enumerate() {
            *word = try_word(|bit| {
                word[bit]
                    .clone()
                    .xor(&state[i][bit])?
                    .xor(&state[i + DIGEST_WORDS][bit])
            })?;
        }
    }
    let mut digest = array::from_fn(|_| constant_word(0));
    for (output, word) in digest.iter_mut().zip(h) {
        *output = commit_word(circuit, word)?;
    }
    Ok(digest)
}

/// The bits of a message, least significant first within each byte. This is the
/// order of the inputs that [`CapturedHash::bind`] allocates.
pub fn message_bits(message: &[u8]) -> impl Iterator<Item = bool> + '_ {
    message
        .iter()
        .flat_map(|byte| (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0))
}

/// A hash that a lane in capture mode delegated: the cells that hold the nibbles of
/// its preimage and the words of its digest.
///
/// Only [`CapturedHashes`] constructs this type, from the cells that the lane
/// assigned, so that a circuit cannot bind a hash to any other cells.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapturedHash {
    preimage: Vec<CellAddress>,
    digest: [CellAddress; DIGEST_WORDS],
    personalization: [u8; PERSONALIZATION_BYTES],
}

impl CapturedHash {
    /// The length of the preimage in bytes.
    pub fn message_bytes(&self) -> usize {
        self.preimage.len() / NIBBLES_PER_BYTE
    }

    /// The personalization of the hash.
    pub fn personalization(&self) -> &[u8; PERSONALIZATION_BYTES] {
        &self.personalization
    }

    /// Add this hash to `circuit`, bound to the captured cells.
    ///
    /// The message becomes the next inputs of the circuit, in the order of
    /// [`message_bits`]. Each preimage nibble is bound to its four input bits, and
    /// each digest word to the 64 bits that the circuit computes for it. The circuit
    /// gains no other input, so the captured preimage determines the digest.
    ///
    /// # Errors
    ///
    /// Returns an error if the builder reaches its capacity or rejects a binding.
    pub fn bind(&self, circuit: &mut BinaryCircuitBuilder) -> Result<(), &'static str> {
        let message = (0..self.preimage.len() * NIBBLE_BITS)
            .map(|_| circuit.input())
            .collect::<Result<Vec<_>, _>>()?;
        for (&cell, bits) in self.preimage.iter().zip(message.chunks_exact(NIBBLE_BITS)) {
            circuit.bind(cell, bits)?;
        }
        let digest = hash(circuit, &self.personalization, &message)?;
        for (&cell, word) in self.digest.iter().zip(&digest) {
            circuit.bind(cell, word)?;
        }
        Ok(())
    }
}

/// Finds the hashes that the capture lanes of a circuit delegated, from the addresses
/// of the circuit's advice cells.
///
/// The lanes made from one configuration share their capture columns, so one
/// collector finds the hashes of all of them.
#[derive(Clone, Debug)]
pub struct CapturedHashes {
    capture: BinaryCapture,
    // The rows that each region assigns in the input and in the output column.
    regions: BTreeMap<usize, [Vec<usize>; 2]>,
}

impl CapturedHashes {
    /// Start collecting the hashes of the lanes that share `capture`.
    pub fn new(capture: BinaryCapture) -> Self {
        Self {
            capture,
            regions: BTreeMap::new(),
        }
    }

    /// Record one advice cell of the region with index `region`, as
    /// [`CircuitLayout::from_circuit`] visits it. Cells outside the capture columns
    /// are ignored.
    pub fn visit(&mut self, region: usize, (column, row): CellAddress) {
        let columns = [self.capture.inputs, self.capture.outputs].map(advice_column_index);
        if let Some(side) = columns.iter().position(|&captured| captured == column) {
            self.regions.entry(region).or_default()[side].push(row);
        }
    }

    /// The captured hashes, by region and then by row. With a floor planner that
    /// lays regions out in the order in which the circuit assigns them, such as
    /// `SimpleFloorPlanner`, this is the order in which the circuit hashes.
    ///
    /// # Errors
    ///
    /// Returns an error if the recorded cells are not whole calls: a cell that is
    /// assigned twice, a preimage with an incomplete byte, or a preimage and a digest
    /// that do not start at the same row.
    pub fn finish(self) -> Result<Vec<CapturedHash>, &'static str> {
        let [inputs, outputs] =
            [self.capture.inputs, self.capture.outputs].map(advice_column_index);
        let mut hashes = Vec::new();
        for [mut preimages, mut digests] in self.regions.into_values() {
            preimages.sort_unstable();
            digests.sort_unstable();
            if [&preimages, &digests]
                .iter()
                .any(|rows| rows.windows(2).any(|pair| pair[0] == pair[1]))
            {
                return Err("a captured BLAKE2b cell is assigned twice");
            }
            let mut digests = digests.into_iter();
            // A call skips a row after its cells, so each run of rows is one preimage.
            for rows in preimages.chunk_by(|a, b| a + 1 == *b) {
                if !rows.len().is_multiple_of(NIBBLES_PER_BYTE) {
                    return Err("a captured BLAKE2b preimage has an incomplete byte");
                }
                let start = rows[0];
                let digest = array::from_fn(|word| (outputs, start + word));
                if digest.iter().any(|&(_, row)| digests.next() != Some(row)) {
                    return Err("a captured BLAKE2b preimage has no digest beside it");
                }
                hashes.push(CapturedHash {
                    preimage: rows.iter().map(|&row| (inputs, row)).collect(),
                    digest,
                    personalization: self.capture.personalization,
                });
            }
            if digests.next().is_some() {
                return Err("a captured BLAKE2b digest has no preimage beside it");
            }
        }
        Ok(hashes)
    }

    /// Find the hashes that `circuit` captures, by one static synthesis.
    ///
    /// # Errors
    ///
    /// Returns an error if synthesis fails, or as [`Self::finish`] does.
    pub fn from_circuit<C: Circuit<pallas::Base>>(
        k: u32,
        circuit: &C,
        capture: BinaryCapture,
    ) -> Result<Vec<CapturedHash>, String> {
        let mut hashes = Self::new(capture);
        CircuitLayout::from_circuit(k, circuit, |region, _, cell| hashes.visit(region, cell))
            .map_err(|error| format!("captured BLAKE2b layout: {error:?}"))?;
        hashes.finish().map_err(String::from)
    }
}

/// A lane in capture mode, and the binary circuit that its hashes are bound to.
#[cfg(test)]
mod capture_tests {
    use ff::Field;
    use halo2_proofs::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        dev::MockProver,
        plonk::{
            hinoki::{BinaryCircuit, Fp64Key, Fp64Proof, Key, OpeningProfile, Proof},
            keygen_vk, Column, ConstraintSystem, Error, Instance,
        },
        poly::commitment::Params,
    };
    use pasta_curves::vesta;

    use super::*;
    use crate::blake2b::{Blake2bConfig, Blake2bHasher};

    const PERSONALIZATION: &[u8; PERSONALIZATION_BYTES] = b"halo2:BLAKE2b-ok";
    const DOMAIN: &[u8] = b"halo2_gadgets captured BLAKE2b test";
    const ROW_LOG: u32 = 9;
    const PROFILE: OpeningProfile<'static> = OpeningProfile {
        ladder: "beep:6-8",
        row_log: None,
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    /// The separated layout requires a masked profile.
    const SEPARATED_PROFILE: OpeningProfile<'static> = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };
    const LANES: usize = 2;
    /// Three bytes whose six nibbles all differ.
    const MESSAGE: [u8; 3] = [0x21, 0x43, 0x65];

    fn digest_words(message: &[u8]) -> [u64; DIGEST_WORDS] {
        let hash = blake2b_simd::Params::new()
            .personal(PERSONALIZATION)
            .hash(message);
        array::from_fn(|word| {
            u64::from_le_bytes(hash.as_bytes()[word * 8..][..8].try_into().unwrap())
        })
    }

    /// The binary inputs of a prover who gives the binary circuit these preimages, one
    /// per call.
    fn binary_inputs<'a>(preimages: impl IntoIterator<Item = &'a Vec<u8>>) -> Vec<bool> {
        preimages
            .into_iter()
            .flat_map(|preimage| message_bits(preimage))
            .collect()
    }

    /// A test circuit, which claims digests as its public inputs.
    trait Claims: Circuit<pallas::Base> {
        fn instance(&self) -> Vec<pallas::Base>;
    }

    /// Hashes the messages of each region in capture mode, in one of two lanes, and
    /// exposes every digest.
    #[derive(Clone)]
    struct Captured {
        /// The lane of each region and the messages that it hashes.
        regions: Vec<(usize, Vec<Vec<u8>>)>,
        /// A call, counted across the regions, and the digest that it claims in
        /// place of the hash of its preimage.
        forged: Option<(usize, [u64; DIGEST_WORDS])>,
    }

    impl Captured {
        fn one(message: &[u8]) -> Self {
            Self {
                regions: vec![(0, vec![message.to_vec()])],
                forged: None,
            }
        }

        fn messages(&self) -> impl Iterator<Item = &Vec<u8>> {
            self.regions.iter().flat_map(|(_, messages)| messages)
        }

        /// The binary inputs of a prover who hashes the captured preimages.
        fn inputs(&self) -> Vec<bool> {
            binary_inputs(self.messages())
        }
    }

    impl Claims for Captured {
        /// The digests that the circuit claims, as its public inputs.
        fn instance(&self) -> Vec<pallas::Base> {
            self.messages()
                .enumerate()
                .flat_map(|(call, message)| match self.forged {
                    Some((forged, digest)) if forged == call => digest,
                    _ => digest_words(message),
                })
                .map(pallas::Base::from)
                .collect()
        }
    }

    impl Circuit<pallas::Base> for Captured {
        type Config = ([Blake2bConfig; LANES], Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let digests = meta.instance_column();
            meta.enable_equality(digests);
            let first = Blake2bConfig::configure(meta).with_binary_capture(meta, PERSONALIZATION);
            let second = first.second_lane(meta);
            ([first, second], digests)
        }

        fn synthesize(
            &self,
            (lanes, digests): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            lanes[0].load_table(&mut layouter)?;
            let capture = lanes[0].binary_capture().unwrap();
            let mut calls = 0;
            for (lane, messages) in &self.regions {
                let words =
                    layouter.assign_region(
                        || "captured hashes",
                        |mut region| {
                            let mut hasher = Blake2bHasher::new(&lanes[*lane], &mut region)?;
                            // Assign every preimage first, so that the calls follow one
                            // another with nothing but their own rows between them.
                            let preimages = messages
                                .iter()
                                .map(|message| {
                                    let bytes: Vec<_> =
                                        message.iter().copied().map(Value::known).collect();
                                    hasher.assign_preimage(&bytes)
                                })
                                .collect::<Result<Vec<_>, _>>()?;
                            let mut words = Vec::new();
                            for (call, preimage) in (calls..).zip(&preimages) {
                                words.extend(match self.forged {
                                    Some((forged, digest)) if forged == call => hasher
                                        .assign_capture(capture, preimage, Value::known(digest))?,
                                    _ => hasher.hash(PERSONALIZATION, preimage)?,
                                });
                            }
                            Ok(words)
                        },
                    )?;
                for (word, row) in words.iter().zip(calls * DIGEST_WORDS..) {
                    layouter.constrain_instance(word.cell(), digests, row)?;
                }
                calls += messages.len();
            }
            Ok(())
        }
    }

    /// Derives keys from one secret in several calls, as Orchard derives `ask`, `nk`
    /// and `rivk` from `sk`: each call hashes the same nibble cells of the secret,
    /// followed by a constant byte of its own.
    #[derive(Clone)]
    struct Derived {
        secret: Vec<u8>,
        domains: Vec<u8>,
        /// A call and the digest that it claims in place of the hash of its preimage.
        forged: Option<(usize, [u64; DIGEST_WORDS])>,
    }

    impl Derived {
        fn preimages(&self) -> Vec<Vec<u8>> {
            self.domains
                .iter()
                .map(|&domain| self.secret.iter().copied().chain([domain]).collect())
                .collect()
        }
    }

    impl Claims for Derived {
        fn instance(&self) -> Vec<pallas::Base> {
            self.preimages()
                .iter()
                .enumerate()
                .flat_map(|(call, preimage)| match self.forged {
                    Some((forged, digest)) if forged == call => digest,
                    _ => digest_words(preimage),
                })
                .map(pallas::Base::from)
                .collect()
        }
    }

    impl Circuit<pallas::Base> for Derived {
        type Config = <Captured as Circuit<pallas::Base>>::Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            self.clone()
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            Captured::configure(meta)
        }

        fn synthesize(
            &self,
            (lanes, digests): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            lanes[0].load_table(&mut layouter)?;
            let capture = lanes[0].binary_capture().unwrap();
            let words = layouter.assign_region(
                || "derived hashes",
                |mut region| {
                    let mut hasher = Blake2bHasher::new(&lanes[0], &mut region)?;
                    let secret: Vec<_> = self.secret.iter().copied().map(Value::known).collect();
                    let secret = hasher.assign_preimage(&secret)?;
                    let mut words = Vec::new();
                    for (call, &domain) in self.domains.iter().enumerate() {
                        let mut preimage = secret.clone();
                        preimage.extend(hasher.constant_byte(domain));
                        words.extend(match self.forged {
                            Some((forged, digest)) if forged == call => {
                                hasher.assign_capture(capture, &preimage, Value::known(digest))?
                            }
                            _ => hasher.hash(PERSONALIZATION, &preimage)?,
                        });
                    }
                    Ok(words)
                },
            )?;
            for (row, word) in words.iter().enumerate() {
                layouter.constrain_instance(word.cell(), digests, row)?;
            }
            Ok(())
        }
    }

    /// The hashes that a circuit captures. Every test circuit configures its columns
    /// as [`Captured`] does.
    fn captured(circuit: &impl Circuit<pallas::Base>) -> Vec<CapturedHash> {
        let (lanes, _) = Captured::configure(&mut ConstraintSystem::default());
        let capture = lanes[0].binary_capture().unwrap();
        CapturedHashes::from_circuit(ROW_LOG, circuit, capture).unwrap()
    }

    /// The ways that a key can compile the bindings of the binary circuit.
    #[derive(Clone, Copy, Debug)]
    enum Layout {
        /// A field equation for each binding, over the binary trace.
        Native,
        /// As `Native`, after eliminating linear advice.
        Reduced,
        /// Bit equalities in the binary opening of a masked fp64 key.
        Separated,
    }

    const LAYOUTS: [Layout; 3] = [Layout::Native, Layout::Reduced, Layout::Separated];

    /// Bind the hashes in a plain binary circuit for the native layout, and in one
    /// that folds constants and checks additions as words for the others.
    fn bind(layout: Layout, hashes: &[CapturedHash]) -> BinaryCircuit {
        let mut builder = match layout {
            Layout::Native => BinaryCircuitBuilder::new(),
            Layout::Reduced | Layout::Separated => BinaryCircuitBuilder::new()
                .with_constant_folding()
                .with_word_additions(usize::MAX, usize::MAX),
        };
        for hash in hashes {
            hash.bind(&mut builder).unwrap();
        }
        builder.build()
    }

    enum AnyKey {
        Plain(Box<Key>),
        Separated(Box<Fp64Key>),
    }

    enum AnyProof {
        Plain(Proof),
        Separated(Fp64Proof),
    }

    fn key(
        layout: Layout,
        circuit: &impl Circuit<pallas::Base>,
        hashes: &[CapturedHash],
    ) -> Result<AnyKey, String> {
        let binary = bind(layout, hashes);
        match layout {
            Layout::Native => {
                Key::from_circuit_with_binary(ROW_LOG, circuit, DOMAIN, None, binary, PROFILE)
                    .map(|key| AnyKey::Plain(Box::new(key)))
            }
            Layout::Reduced => Key::from_circuit_with_linear_advice_elimination(
                ROW_LOG, circuit, DOMAIN, None, binary, PROFILE,
            )
            .map(|key| AnyKey::Plain(Box::new(key))),
            Layout::Separated => Fp64Key::from_circuit_with_separated_binary(
                ROW_LOG,
                circuit,
                DOMAIN,
                None,
                binary,
                SEPARATED_PROFILE,
            )
            .map(|key| AnyKey::Separated(Box::new(key))),
        }
    }

    impl AnyKey {
        fn prove(
            &self,
            circuit: &impl Circuit<pallas::Base>,
            instance: &[pallas::Base],
            inputs: &[bool],
        ) -> Option<AnyProof> {
            match self {
                Self::Plain(key) => key
                    .prove_circuit_with_binary(circuit, &[instance], inputs)
                    .ok()
                    .map(AnyProof::Plain),
                Self::Separated(key) => key
                    .prove_circuit_with_binary(circuit, &[instance], inputs)
                    .ok()
                    .map(AnyProof::Separated),
            }
        }

        fn verify(&self, instance: &[pallas::Base], proof: &AnyProof) -> bool {
            match (self, proof) {
                (Self::Plain(key), AnyProof::Plain(proof)) => key.verify(&[instance], proof),
                (Self::Separated(key), AnyProof::Separated(proof)) => {
                    key.verify(&[instance], proof)
                }
                _ => unreachable!("a proof from the same key"),
            }
        }
    }

    /// Whether a prover with these binary inputs convinces the verifier of the
    /// digests that the circuit claims.
    fn accepts(key: &AnyKey, circuit: &impl Claims, inputs: &[bool]) -> bool {
        let instance = circuit.instance();
        key.prove(circuit, &instance, inputs)
            .is_some_and(|proof| key.verify(&instance, &proof))
    }

    #[test]
    fn finds_and_binds_every_captured_hash() {
        // Preimages shorter than a digest, as long, and longer, in both lanes and
        // in several regions.
        let circuit = Captured {
            regions: vec![
                (0, vec![vec![1], vec![2, 3, 4, 5], vec![6, 7, 8, 9, 10]]),
                (1, vec![vec![11, 12, 13]]),
                (0, vec![vec![14, 15]]),
            ],
            forged: None,
        };
        let hashes = captured(&circuit);
        let lengths: Vec<_> = hashes.iter().map(CapturedHash::message_bytes).collect();
        assert_eq!(lengths, [1, 4, 5, 3, 2]);
        assert!(hashes
            .iter()
            .all(|hash| hash.personalization() == PERSONALIZATION));

        let inputs = circuit.inputs();
        let instance = circuit.instance();
        for layout in LAYOUTS {
            // Every input of the binary circuit is a bit of a captured preimage.
            assert_eq!(bind(layout, &hashes).input_count(), inputs.len());
            let key = key(layout, &circuit, &hashes).unwrap();
            let proof = key.prove(&circuit, &instance, &inputs).unwrap();
            assert!(key.verify(&instance, &proof), "{layout:?}");
            // The proof is of these digests, and of no other for any call.
            for call in 0..hashes.len() {
                let mut other = instance.clone();
                other[call * DIGEST_WORDS + call] += pallas::Base::ONE;
                assert!(!key.verify(&other, &proof), "{layout:?} call {call}");
            }
        }
    }

    #[test]
    fn keys_require_every_captured_hash_bound() {
        let circuit = Captured {
            regions: vec![(0, vec![b"abc".to_vec(), b"de".to_vec()])],
            forged: None,
        };

        // Without the binary circuit, nothing would check the digests.
        let params = Params::<vesta::Affine>::new(ROW_LOG);
        assert!(matches!(
            keygen_vk(&params, &circuit),
            Err(Error::BinaryBindingRequired)
        ));
        assert!(Key::from_circuit(ROW_LOG, &circuit, DOMAIN, PROFILE).is_err());

        let hashes = captured(&circuit);
        for layout in LAYOUTS {
            for omitted in 0..hashes.len() {
                let mut bound = hashes.clone();
                bound.remove(omitted);
                assert!(
                    key(layout, &circuit, &bound).is_err(),
                    "{layout:?} without {omitted}"
                );
            }
            assert!(key(layout, &circuit, &hashes).is_ok(), "{layout:?}");
        }
    }

    #[test]
    fn rejects_a_digest_that_is_not_the_hash_of_the_captured_preimage() {
        let honest = Captured::one(&MESSAGE);
        // This relation alone accepts any digest, so only the binding can reject one.
        let forge = |digest| {
            let forged = Captured {
                forged: Some((0, digest)),
                ..honest.clone()
            };
            MockProver::run(ROW_LOG, &forged, vec![forged.instance()])
                .unwrap()
                .assert_satisfied();
            forged
        };
        // Digests that differ from the hash in one word.
        let words: Vec<_> = (0..DIGEST_WORDS)
            .map(|word| {
                let mut digest = digest_words(&MESSAGE);
                digest[word] ^= 1;
                forge(digest)
            })
            .collect();
        // The hashes of preimages that differ from the captured one in one nibble,
        // with circuits that do hash those preimages.
        let nibbles: Vec<_> = (0..MESSAGE.len() * NIBBLES_PER_BYTE)
            .map(|nibble| {
                let mut other = MESSAGE;
                other[nibble / NIBBLES_PER_BYTE] ^=
                    1 << (NIBBLE_BITS * (nibble % NIBBLES_PER_BYTE));
                (forge(digest_words(&other)), Captured::one(&other))
            })
            .collect();

        for layout in LAYOUTS {
            let key = key(layout, &honest, &captured(&honest)).unwrap();
            assert!(accepts(&key, &honest, &honest.inputs()), "{layout:?}");
            for (word, forged) in words.iter().enumerate() {
                assert!(
                    !accepts(&key, forged, &honest.inputs()),
                    "{layout:?} word {word}"
                );
            }
            for (nibble, (forged, other)) in nibbles.iter().enumerate() {
                // The prover may give the binary circuit either preimage.
                for inputs in [honest.inputs(), other.inputs()] {
                    assert!(
                        !accepts(&key, forged, &inputs),
                        "{layout:?} nibble {nibble}"
                    );
                }
                // The key does accept that digest for the preimage that it hashes.
                assert!(
                    accepts(&key, other, &other.inputs()),
                    "{layout:?} nibble {nibble}"
                );
            }
        }
    }

    #[test]
    fn a_hash_bound_to_other_cells_rejects_the_honest_witness() {
        let circuit = Captured::one(&MESSAGE);
        let hashes = captured(&circuit);
        let misbind: [fn(&mut CapturedHash); 2] = [
            |hash| hash.digest.swap(0, 1),
            |hash| hash.preimage.swap(0, 1),
        ];
        for layout in LAYOUTS {
            for misbind in misbind {
                let mut misbound = hashes.clone();
                misbind(&mut misbound[0]);
                let key = key(layout, &circuit, &misbound).unwrap();
                assert!(!accepts(&key, &circuit, &circuit.inputs()), "{layout:?}");
            }
        }
    }

    #[test]
    fn binds_shared_preimage_cells_and_constant_bytes() {
        const DOMAINS: [u8; 3] = [0x06, 0x07, 0x08];
        let honest = Derived {
            secret: MESSAGE.to_vec(),
            domains: DOMAINS.to_vec(),
            forged: None,
        };
        let preimages = honest.preimages();
        // A prover who gives one call another preimage and claims its hash, which
        // this relation alone accepts.
        let forge = |call: usize, other: Vec<u8>| {
            let forged = Derived {
                forged: Some((call, digest_words(&other))),
                ..honest.clone()
            };
            MockProver::run(ROW_LOG, &forged, vec![forged.instance()])
                .unwrap()
                .assert_satisfied();
            let mut given = preimages.clone();
            given[call] = other;
            (forged, binary_inputs(&given))
        };
        let mut forgeries = Vec::new();
        for (call, preimage) in preimages.iter().enumerate() {
            // A nibble of the secret, whose cells every call shares.
            for nibble in [0, 3, 5] {
                let mut other = preimage.clone();
                other[nibble / NIBBLES_PER_BYTE] ^=
                    1 << (NIBBLE_BITS * (nibble % NIBBLES_PER_BYTE));
                forgeries.push((format!("call {call}, nibble {nibble}"), forge(call, other)));
            }
            // The constant byte: the next call's, or one that no call uses.
            for domain in [DOMAINS[(call + 1) % DOMAINS.len()], 0x86] {
                let mut other = preimage.clone();
                *other.last_mut().unwrap() = domain;
                forgeries.push((
                    format!("call {call}, domain {domain:#04x}"),
                    forge(call, other),
                ));
            }
        }

        for layout in LAYOUTS {
            let key = key(layout, &honest, &captured(&honest)).unwrap();
            assert!(
                accepts(&key, &honest, &binary_inputs(&preimages)),
                "{layout:?}"
            );
            for (name, (forged, inputs)) in &forgeries {
                assert!(!accepts(&key, forged, inputs), "{layout:?} accepts {name}");
            }
        }
    }

    #[test]
    fn finds_whole_calls_only() {
        let mut meta = ConstraintSystem::default();
        let capture = Blake2bConfig::configure(&mut meta)
            .with_binary_capture(&mut meta, PERSONALIZATION)
            .binary_capture()
            .unwrap();
        let [inputs, outputs] = [capture.inputs, capture.outputs].map(advice_column_index);
        let find = |cells: &[(usize, CellAddress)]| {
            let mut hashes = CapturedHashes::new(capture);
            for &(region, cell) in cells {
                hashes.visit(region, cell);
            }
            hashes.finish().map(|hashes| {
                hashes
                    .iter()
                    .map(CapturedHash::message_bytes)
                    .collect::<Vec<_>>()
            })
        };
        // The cells of a call with `nibbles` preimage nibbles from row `start`.
        let call = |region: usize, start: usize, nibbles: usize| {
            let preimage = (start..start + nibbles).map(move |row| (region, (inputs, row)));
            let digest = (start..start + DIGEST_WORDS).map(move |row| (region, (outputs, row)));
            preimage.chain(digest).collect::<Vec<_>>()
        };

        // Regions come in their order, whose rows may touch, and other columns
        // do not matter.
        let mut cells = call(7, 20, 2);
        cells.extend(call(3, 10, 10));
        cells.push((3, (outputs + 1, 10)));
        assert_eq!(find(&cells), Ok(vec![5, 1]));
        // Two calls in a region, the first shorter than its digest.
        assert_eq!(
            find(&[call(0, 16, 2), call(0, 25, 12)].concat()),
            Ok(vec![1, 6])
        );
        assert_eq!(find(&[]), Ok(vec![]));

        let mut incomplete_byte = call(0, 16, 4);
        incomplete_byte.push((0, (inputs, 20)));
        let mut missing_word = call(0, 16, 4);
        missing_word.pop();
        let mut extra_word = call(0, 16, 4);
        extra_word.push((0, (outputs, 24)));
        let mut twice = call(0, 16, 4);
        twice.push((0, (inputs, 16)));
        let digest_only = call(0, 16, 0);
        let mut late_digest = call(0, 16, 4);
        late_digest.retain(|&(_, (column, _))| column == inputs);
        late_digest.extend(call(0, 17, 0));
        // Calls that do not skip a row read as one preimage with two digests.
        let touching = [call(0, 16, 8), call(0, 24, 8)].concat();
        for cells in [
            incomplete_byte,
            missing_word,
            extra_word,
            twice,
            digest_only,
            late_digest,
            touching,
        ] {
            assert!(find(&cells).is_err(), "{cells:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const MAX_MESSAGE_BYTES: usize = 2 * BLOCK_BYTES + 1;
    // Each case tests several message lengths and two personalizations.
    const HASH_CASES: u32 = 2;

    fn byte_bits(byte: u8) -> impl Iterator<Item = bool> {
        (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(HASH_CASES))]

        #[test]
        fn personalized_hash_matches_native_for_block_boundaries(
            bytes in prop::collection::vec(any::<u8>(), MAX_MESSAGE_BYTES),
            alternate_personalization in any::<[u8; PERSONALIZATION_BYTES]>(),
        ) {
            let lengths = [0, 33, 65, 97, BLOCK_BYTES - 1, BLOCK_BYTES, BLOCK_BYTES + 1, MAX_MESSAGE_BYTES];
            for length in lengths {
                for personalization in [*b"halo2:BLAKE2b-ok", alternate_personalization] {
                    let inputs: Vec<_> = bytes[..length].iter().copied().flat_map(byte_bits).collect();
                    for mut builder in [
                        BinaryCircuitBuilder::new(),
                        BinaryCircuitBuilder::new().with_constant_folding(),
                        BinaryCircuitBuilder::new().with_constant_folding()
                            .with_word_additions(usize::MAX, usize::MAX),
                    ] {
                        let message: Vec<_> = inputs.iter().map(|_| builder.input().unwrap()).collect();
                        let digest = hash(&mut builder, &personalization, &message).unwrap();
                        let digest_slots: Vec<_> = digest.iter().flatten().map(|bit| builder.wire_index(bit).unwrap()).collect();
                        let circuit = builder.build();
                        let bits = circuit.evaluate(&inputs).unwrap();
                        let actual: Vec<_> = digest_slots.into_iter().map(|slot| bits[slot]).collect();
                        let expected = blake2b_simd::Params::new().personal(&personalization).hash(&bytes[..length]);
                        let expected: Vec<_> = expected.as_bytes().iter().copied().flat_map(byte_bits).collect();
                        prop_assert_eq!(actual, expected);
                        prop_assert_eq!(circuit.input_count(), inputs.len());
                    }
                }
            }
        }
    }
}
