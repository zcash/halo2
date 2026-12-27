//! Personalized BLAKE2b-512 over the bits of a segment.
//!
//! [`Blake2bConfig::hash`] opens the segment of a hash and makes cells of its
//! digest. This module holds the gates.
//!
//! [`Blake2bConfig::hash`]: super::Blake2bConfig::hash

use core::array;

use halo2_proofs::{
    circuit::binary::{input, output, BinaryWire, Segment},
    plonk::Error,
};

use crate::utilities::binary_arx::{constant_word, mix, try_word, Word};

use super::{
    compression_iv, initial_state, BLAKE2B_ROTATIONS, BLOCK_BYTES, BLOCK_WORDS, DIGEST_WORDS,
    MIX_COLUMNS, PERSONALIZATION_BYTES, ROUNDS, SIGMA,
};

const WORD_BITS: usize = u64::BITS as usize;
const BLOCK_BITS: usize = BLOCK_BYTES * u8::BITS as usize;

/// The number of additions of three words that [`hash`] builds for a message of
/// `message_bytes` bytes: one in each round for each word that holds a byte of the
/// message. A mix adds a word of padding as an addition of two words.
pub fn three_operand_additions(message_bytes: usize) -> usize {
    message_bytes.div_ceil(WORD_BITS / u8::BITS as usize) * ROUNDS
}

/// Hash a byte-aligned message with unkeyed, personalized BLAKE2b-512.
///
/// Input bits are least significant first within each byte. The eight digest
/// words are returned in digest order, with bits least significant first
/// within each word.
///
/// # Errors
///
/// Returns an error for an incomplete input byte, or for bits of a different
/// binary circuit.
pub fn hash(
    segment: &mut Segment<'_>,
    personalization: &[u8; PERSONALIZATION_BYTES],
    message: &[BinaryWire],
) -> Result<[[BinaryWire; WORD_BITS]; DIGEST_WORDS], Error> {
    if !message.len().is_multiple_of(u8::BITS as usize) {
        return Err(Error::BinaryCircuit(
            "BLAKE2b input must contain whole bytes",
        ));
    }
    segment.nest(
        "BLAKE2b-512",
        input(|| "message", message),
        |hash, message| {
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
                h = compress(hash, &h, &block, iv)?;
            }
            Ok(output(|| "digest", h))
        },
    )
}

/// The chaining value after `block`, from the chaining value `h` before it.
fn compress(
    segment: &mut Segment<'_>,
    h: &[Word<WORD_BITS>; DIGEST_WORDS],
    block: &[Word<WORD_BITS>; BLOCK_WORDS],
    iv: [u64; DIGEST_WORDS],
) -> Result<[Word<WORD_BITS>; DIGEST_WORDS], Error> {
    segment.nest(
        "BLAKE2b compression",
        (input(|| "h", h), input(|| "m", block)),
        |compression, (h, block)| {
            let mut state: [Word<WORD_BITS>; BLOCK_WORDS] = array::from_fn(|i| {
                if i < DIGEST_WORDS {
                    h[i].clone()
                } else {
                    constant_word(iv[i - DIGEST_WORDS])
                }
            });
            for round in 0..ROUNDS {
                let scheduled = SIGMA[round % SIGMA.len()].map(|word| block[word].clone());
                state = compression.nest(
                    "BLAKE2b round",
                    (input(|| "v", state), input(|| "scheduled m", &scheduled)),
                    |round, (mut state, scheduled)| {
                        for (positions, [x, y]) in
                            MIX_COLUMNS.into_iter().zip(scheduled.as_chunks::<2>().0)
                        {
                            mix(round, &mut state, positions, x, y, BLAKE2B_ROTATIONS)?;
                        }
                        Ok(output(|| "v'", state))
                    },
                )?;
            }
            let mut next = h.clone();
            for (i, word) in next.iter_mut().enumerate() {
                *word = try_word(|bit| {
                    word[bit]
                        .clone()
                        .xor(&state[i][bit])?
                        .xor(&state[i + DIGEST_WORDS][bit])
                })?;
            }
            Ok(output(|| "h'", next))
        },
    )
}

#[cfg(test)]
mod tests {
    use halo2_proofs::circuit::binary::{BinaryCircuitBuilder, SegmentOutput, WordAdditions};
    use proptest::prelude::*;

    use super::*;

    const MAX_MESSAGE_BYTES: usize = 2 * BLOCK_BYTES + 1;
    // Each case tests several message lengths and two personalizations.
    const HASH_CASES: u32 = 2;

    fn byte_bits(byte: u8) -> impl Iterator<Item = bool> {
        (0..u8::BITS).map(move |bit| byte >> bit & 1 != 0)
    }

    /// The number of bits of the circuit that hashes a message of `bytes` bytes with
    /// `three_operand` additions of three words as word additions.
    fn hash_bits(bytes: usize, three_operand: usize) -> usize {
        let mut builder = BinaryCircuitBuilder::new();
        builder.open_segment(
            0,
            WordAdditions {
                two_operand: 0,
                three_operand,
            },
        );
        let message: Vec<_> = (0..bytes * u8::BITS as usize)
            .map(|_| builder.input().unwrap())
            .collect();
        let digest = hash(
            &mut Segment::new(&mut builder),
            b"halo2:BLAKE2b-ok",
            &message,
        )
        .unwrap();
        let digest: Vec<_> = digest.iter().flatten().cloned().collect();
        builder
            .output_bits(&SegmentOutput::new(|| "digest".into(), &digest))
            .unwrap();
        builder.build().bit_count()
    }

    #[test]
    fn a_hash_builds_the_three_operand_additions_of_its_message() {
        for bytes in [1, 8, 9, 33, 65, BLOCK_BYTES, BLOCK_BYTES + 1, 169] {
            let additions = three_operand_additions(bytes);
            let unbounded = hash_bits(bytes, usize::MAX);
            assert_eq!(hash_bits(bytes, additions), unbounded, "{bytes} bytes");
            assert_ne!(hash_bits(bytes, additions - 1), unbounded, "{bytes} bytes");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(HASH_CASES))]

        #[test]
        fn personalized_hash_matches_native_for_block_boundaries(
            bytes in prop::collection::vec(any::<u8>(), MAX_MESSAGE_BYTES),
            alternate_personalization in any::<[u8; PERSONALIZATION_BYTES]>(),
        ) {
            let lengths = [0, 33, 65, 97, BLOCK_BYTES - 1, BLOCK_BYTES, BLOCK_BYTES + 1, MAX_MESSAGE_BYTES];
            let all = WordAdditions { two_operand: usize::MAX, three_operand: usize::MAX };
            for length in lengths {
                for personalization in [*b"halo2:BLAKE2b-ok", alternate_personalization] {
                    let inputs: Vec<_> = bytes[..length].iter().copied().flat_map(byte_bits).collect();
                    for word_additions in [WordAdditions::default(), all] {
                        let mut builder = BinaryCircuitBuilder::new();
                        builder.open_segment(0, word_additions);
                        let message: Vec<_> = inputs.iter().map(|_| builder.input().unwrap()).collect();
                        let digest = hash(&mut Segment::new(&mut builder), &personalization, &message).unwrap();
                        let digest: Vec<_> = digest.iter().flatten().cloned().collect();
                        let slots = builder
                            .output_bits(&SegmentOutput::new(|| "digest".into(), &digest))
                            .unwrap()
                            .slots();
                        let circuit = builder.build();
                        let bits = circuit.evaluate(&inputs).unwrap();
                        let expected = blake2b_simd::Params::new().personal(&personalization).hash(&bytes[..length]);
                        let expected: Vec<_> = expected.as_bytes().iter().copied().flat_map(byte_bits).collect();
                        prop_assert_eq!(&bits[slots], &expected[..]);
                        prop_assert_eq!(circuit.input_count(), inputs.len());
                    }
                }
            }
        }
    }
}

/// Lanes in binary mode, in circuits that claim digests as public inputs.
#[cfg(test)]
mod gadget_tests {
    use ff::Field;
    use halo2_proofs::{
        circuit::{binary::WordAdditions, Layouter, SimpleFloorPlanner, Value},
        dev::MockProver,
        plonk::{Circuit, Column, ConstraintSystem, Instance},
        poly::commitment::Params,
    };
    use pasta_curves::{pallas, vesta};

    use super::*;
    use crate::blake2b::{Blake2bConfig, Blake2bHasher, CheckedNibble, BLOCK_BYTES};

    const PERSONALIZATION: &[u8; PERSONALIZATION_BYTES] = b"halo2:BLAKE2b-ok";
    const ROW_LOG: u32 = 13;
    const LANES: usize = 2;

    fn digest_words(personalization: &[u8; PERSONALIZATION_BYTES], message: &[u8]) -> Vec<u64> {
        let hash = blake2b_simd::Params::new()
            .personal(personalization)
            .hash(message);
        hash.as_bytes()
            .as_chunks::<8>()
            .0
            .iter()
            .map(|word| u64::from_le_bytes(*word))
            .collect()
    }

    /// Hashes each message in one of two lanes, after the constant byte of the
    /// message if it has one, and exposes every digest. Every message shares
    /// the nibble cells of `secret`, as the keys that Orchard derives from one
    /// spending key do.
    #[derive(Clone)]
    pub(super) struct Hashed<const BINARY: bool> {
        pub(super) secret: Vec<u8>,
        /// The lane, the personalization, the constant last byte, and the bytes
        /// of its own of each message.
        pub(super) messages: Vec<(usize, [u8; PERSONALIZATION_BYTES], Option<u8>, Vec<u8>)>,
    }

    impl<const BINARY: bool> Hashed<BINARY> {
        pub(super) fn one(message: &[u8]) -> Self {
            Self {
                secret: vec![],
                messages: vec![(0, *PERSONALIZATION, None, message.to_vec())],
            }
        }

        /// The digests that the circuit computes, as its public inputs.
        pub(super) fn instance(&self) -> Vec<pallas::Base> {
            self.messages
                .iter()
                .flat_map(|(_, personalization, domain, own)| {
                    let message: Vec<u8> = self
                        .secret
                        .iter()
                        .chain(own)
                        .chain(domain)
                        .copied()
                        .collect();
                    digest_words(personalization, &message)
                })
                .map(pallas::Base::from)
                .collect()
        }
    }

    impl<const BINARY: bool> Circuit<pallas::Base> for Hashed<BINARY> {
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
            let mut first = Blake2bConfig::configure(meta);
            if BINARY {
                let all = WordAdditions {
                    two_operand: usize::MAX,
                    three_operand: usize::MAX,
                };
                first = first.with_binary_hash(meta, all);
            }
            let second = first.second_lane(meta);
            ([first, second], digests)
        }

        fn synthesize(
            &self,
            (lanes, digests): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            lanes[0].load_table(&mut layouter)?;
            let bytes = |bytes: &[u8]| bytes.iter().copied().map(Value::known).collect::<Vec<_>>();
            let preimages: Vec<Vec<CheckedNibble>> = layouter.assign_region(
                || "preimages",
                |mut region| {
                    let mut hasher = Blake2bHasher::new(&lanes[0], &mut region)?;
                    let secret = hasher.assign_preimage(&bytes(&self.secret))?;
                    self.messages
                        .iter()
                        .map(|(_, _, domain, own)| {
                            let mut preimage = secret.clone();
                            preimage.extend(hasher.assign_preimage(&bytes(own))?);
                            if let Some(domain) = domain {
                                preimage.extend(hasher.constant_byte(*domain));
                            }
                            Ok(preimage)
                        })
                        .collect()
                },
            )?;
            let mut row = 0;
            for (index, ((lane, personalization, _, _), preimage)) in
                self.messages.iter().zip(&preimages).enumerate()
            {
                let words = lanes[*lane].hash(
                    &mut layouter,
                    || format!("hash {index}"),
                    personalization,
                    preimage,
                )?;
                for word in &words {
                    layouter.constrain_instance(word.cell(), digests, row)?;
                    row += 1;
                }
            }
            Ok(())
        }
    }

    /// Messages shorter than a block, of a block, and longer, in both lanes
    /// and under two personalizations, with shared nibbles and constant bytes.
    pub(super) fn several<const BINARY: bool>() -> Hashed<BINARY> {
        let message = |len: usize| (0..len).map(|i| (i * 37 + 11) as u8).collect::<Vec<_>>();
        Hashed {
            secret: vec![0x21, 0x43, 0x65],
            messages: vec![
                (0, *PERSONALIZATION, Some(0x06), vec![]),
                (1, *PERSONALIZATION, Some(0x07), message(1)),
                (0, *b"another personal", Some(0x06), vec![]),
                (1, *PERSONALIZATION, None, message(BLOCK_BYTES - 3)),
                (0, *PERSONALIZATION, None, message(BLOCK_BYTES + 41)),
            ],
        }
    }

    #[test]
    fn a_lane_in_binary_mode_hashes_like_blake2b() {
        let circuit = several::<true>();
        let instance = circuit.instance();
        MockProver::run(ROW_LOG, &circuit, vec![instance.clone()])
            .unwrap()
            .assert_satisfied();
        // The digest cells hold what the gates compute, and nothing else.
        for word in 0..instance.len() {
            let mut other = instance.clone();
            other[word] += pallas::Base::ONE;
            let prover = MockProver::run(ROW_LOG, &circuit, vec![other]).unwrap();
            assert!(prover.verify().is_err(), "word {word}");
        }
    }

    #[test]
    fn both_modes_compute_the_same_digests() {
        let binary = several::<true>();
        let arithmetic = several::<false>();
        assert_eq!(binary.instance(), arithmetic.instance());
        MockProver::run(16, &arithmetic, vec![arithmetic.instance()])
            .unwrap()
            .assert_satisfied();
    }

    #[test]
    fn a_hash_needs_whole_bytes() {
        struct Odd;

        impl Circuit<pallas::Base> for Odd {
            type Config = <Hashed<true> as Circuit<pallas::Base>>::Config;
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
                Hashed::<true>::configure(meta)
            }

            fn synthesize(
                &self,
                (lanes, _): Self::Config,
                mut layouter: impl Layouter<pallas::Base>,
            ) -> Result<(), Error> {
                lanes[0].load_table(&mut layouter)?;
                let nibbles = layouter.assign_region(
                    || "preimage",
                    |mut region| {
                        Blake2bHasher::new(&lanes[0], &mut region)?
                            .assign_preimage(&[Value::known(7)])
                    },
                )?;
                for preimage in [&nibbles[..1], &[]] {
                    assert!(matches!(
                        lanes[0].hash(&mut layouter, || "odd", PERSONALIZATION, preimage),
                        Err(Error::Synthesis)
                    ));
                }
                Ok(())
            }
        }

        MockProver::run(ROW_LOG, &Odd, vec![vec![]]).unwrap();
    }

    #[test]
    fn a_backend_without_binary_circuits_rejects_a_lane_in_binary_mode() {
        let params = Params::<vesta::Affine>::new(ROW_LOG);
        assert!(matches!(
            halo2_proofs::plonk::keygen_vk(&params, &Hashed::<true>::one(b"abc")),
            Err(Error::BinaryCircuitUnsupported)
        ));
    }
}

/// Proofs of lanes in binary mode.
#[cfg(all(test, feature = "unstable-hinoki"))]
mod proof_tests {
    use ff::Field;
    use halo2_proofs::plonk::hinoki::{HinokiKey, OpeningProfile};
    use pasta_curves::pallas;

    use super::gadget_tests::{several, Hashed};

    const DOMAIN: &[u8] = b"halo2_gadgets binary BLAKE2b test";
    const PROFILE: OpeningProfile<'static> = OpeningProfile {
        ladder: "beep-mask-pallas-compact:6-8",
        row_log: Some(16),
        recursive_k: 3,
        query_grinding: 0,
        final_log: 0,
    };

    #[test]
    fn hinoki_proves_the_digests_of_a_lane_in_binary_mode() {
        let circuit = several::<true>();
        let instance = circuit.instance();
        let key = HinokiKey::from_circuit(&circuit, DOMAIN, None, PROFILE).unwrap();
        let proof = key.prove_circuit(&circuit, &[&instance]).unwrap();
        assert!(key.verify(&[&instance], &proof));
        // The proof is of these digests, and of no other for any hash.
        for word in (0..instance.len()).step_by(9) {
            let mut other = instance.clone();
            other[word] += pallas::Base::ONE;
            assert!(!key.verify(&[&other], &proof), "word {word}");
            assert!(key.prove_circuit(&circuit, &[&other]).is_err());
        }
    }

    #[test]
    fn a_key_is_of_the_messages_that_its_circuit_hashes() {
        let key =
            HinokiKey::from_circuit(&Hashed::<true>::one(b"abc"), DOMAIN, None, PROFILE).unwrap();
        // The same shape with another message is the same circuit.
        let other = Hashed::<true>::one(b"abd");
        let instance = other.instance();
        let proof = key.prove_circuit(&other, &[&instance]).unwrap();
        assert!(key.verify(&[&instance], &proof));
        // A message of another length is another circuit.
        let longer = Hashed::<true>::one(b"abcd");
        assert!(key.prove_circuit(&longer, &[&longer.instance()]).is_err());
    }
}
