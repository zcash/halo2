//! EXPERIMENT (masked last proof): tests of the masked product rows.
//!
//! No test here shows zero knowledge. The test of the pads is a sanity
//! check: it shows that each sent value of the block has a pad of its own.

use super::*;
use crate::plonk::bitz::{
    binary_field::dot,
    pcs::{CircuitMasks, Exchange, MaskedCircuit},
    proof::gf_rows::masked,
};

pub(in crate::plonk::bitz::proof) const LADDERS: [&str; 5] = [
    "beep-mask-gkr:6-8",
    "beep-mask-folds:6-8",
    "beep-mask-pallas-bits:6-8",
    "beep-mask-pallas:6-8",
    "beep-mask-pallas-compact:6-8",
];

/// One block alone: a circuit, its witness on a small grid, and pad words.
pub(in crate::plonk::bitz::proof) struct Block {
    pub(in crate::plonk::bitz::proof) circuit: BinaryCircuit,
    pub(in crate::plonk::bitz::proof) start: usize,
    pub(in crate::plonk::bitz::proof) shape: Shape,
    pub(in crate::plonk::bitz::proof) witness: Packed,
}

/// The pad words of a block.
pub(in crate::plonk::bitz::proof) trait PadLayout: Copy {
    fn words(self) -> usize;
    /// Set the product word of each triple.
    fn prepare(self, words: &mut [Gf]);
}

impl PadLayout for CircuitMasks {
    fn words(self) -> usize {
        CircuitMasks::words(self)
    }

    fn prepare(self, words: &mut [Gf]) {
        CircuitMasks::prepare(self, words);
    }
}

/// The function of a block: `masked::reduce` of the rows, of the exponent
/// rows or of the permutations.
pub(in crate::plonk::bitz::proof) type Reduce<L> = fn(
    &mut Exchange<'_>,
    &MaskedCircuit<'_>,
    &Shape,
    L,
    Option<(&Packed, &[Gf])>,
    &mut SumClaimGf,
) -> Option<Vec<Gf>>;

/// What one side has at the end: the sent bytes (prover), the claim on the
/// bits and the weights of the pad words.
pub(in crate::plonk::bitz::proof) struct Outcome {
    pub(in crate::plonk::bitz::proof) bytes: Vec<u8>,
    pub(in crate::plonk::bitz::proof) claim: SumClaimGf,
    pub(in crate::plonk::bitz::proof) weights: Vec<Gf>,
}

impl Block {
    pub(in crate::plonk::bitz::proof) fn new(
        circuit: BinaryCircuit,
        inputs: &[bool],
        start: usize,
        shape: Shape,
    ) -> Self {
        let bits = circuit.evaluate(inputs).unwrap();
        let mut witness = Packed::new(1 << shape.log_bits());
        for (i, _) in bits.iter().enumerate().filter(|(_, &bit)| bit) {
            witness.words[(start + i) / 64] |= 1 << ((start + i) % 64);
        }
        Self {
            circuit,
            start,
            shape,
            witness,
        }
    }

    fn zero_claim(&self) -> SumClaimGf {
        let shape = self.shape;
        let terms = (0..shape.columns())
            .map(|column| {
                let mut unit = vec![Gf::ZERO; shape.columns()];
                unit[column] = Gf::ONE;
                (vec![Gf::ZERO; shape.rows()], unit)
            })
            .collect();
        SumClaimGf::new(shape, terms, Gf::ZERO).unwrap()
    }

    /// Pad words from a seed, with the products of the triples.
    pub(in crate::plonk::bitz::proof) fn pads<L: PadLayout>(layout: L, seed: u64) -> Vec<Gf> {
        let mut pads: Vec<_> = (0..layout.words() as u64)
            .map(|i| Gf::from_bits(sample((seed << 32) + i)))
            .collect();
        layout.prepare(&mut pads);
        pads
    }

    /// Run the prover with a witness and pads, or the verifier with bytes.
    pub(in crate::plonk::bitz::proof) fn run<L: PadLayout>(
        &self,
        reduce: Reduce<L>,
        layout: L,
        prover: Option<(&Packed, &[Gf])>,
        proof: Option<&[u8]>,
    ) -> Option<Outcome> {
        let mut exchange = Exchange::for_test("masked block test", proof);
        let circuit = MaskedCircuit {
            relation: &self.circuit,
            start: self.start,
            separated: None,
            operands: None,
            witness: prover.map(|(witness, _)| witness),
        };
        let mut claim = self.zero_claim();
        let weights = reduce(
            &mut exchange,
            &circuit,
            &self.shape,
            layout,
            prover,
            &mut claim,
        )?;
        let bytes = if proof.is_some() {
            assert!(exchange.is_at_end());
            Vec::new()
        } else {
            exchange.sent()
        };
        Some(Outcome {
            bytes,
            claim,
            weights,
        })
    }

    /// Tell if the claim holds on the bits of a witness and on pad words:
    /// this is the check that the opening makes against the commitment.
    pub(in crate::plonk::bitz::proof) fn holds(
        &self,
        outcome: &mut Outcome,
        witness: &Packed,
        pads: &[Gf],
    ) -> bool {
        let rows = self.shape.rows();
        let (columns, target) = outcome.claim.unit_columns();
        let mut sum = dot(&outcome.weights, pads);
        for (column, weights) in columns.iter().enumerate() {
            for (row, &weight) in weights.as_ref().unwrap().iter().enumerate() {
                if witness.bit(column * rows + row) {
                    sum += weight;
                }
            }
        }
        sum == *target
    }

    /// The honest run and the run of the verifier on its bytes agree, and
    /// the claim holds. A changed bit of the committed witness or a
    /// changed committed pad word breaks the claim.
    pub(in crate::plonk::bitz::proof) fn check_honest<L: PadLayout>(
        &self,
        reduce: Reduce<L>,
        layout: L,
        bits: &[usize],
    ) {
        let pads = Self::pads(layout, 1);
        let mut proved = self
            .run(reduce, layout, Some((&self.witness, &pads)), None)
            .unwrap();
        let mut verified = self.run(reduce, layout, None, Some(&proved.bytes)).unwrap();
        assert_eq!(proved.weights.len(), layout.words());
        assert!(proved.weights == verified.weights);
        assert!(self.holds(&mut proved, &self.witness, &pads));
        assert!(self.holds(&mut verified, &self.witness, &pads));
        for &bit in bits {
            let mut changed = Packed {
                words: self.witness.words.clone(),
            };
            changed.words[(self.start + bit) / 64] ^= 1 << ((self.start + bit) % 64);
            assert!(!self.holds(&mut verified, &changed, &pads), "bit {bit}");
        }
        for word in 0..layout.words() {
            let mut changed = pads.clone();
            changed[word] += Gf::ONE;
            assert!(
                !self.holds(&mut verified, &self.witness, &changed),
                "pad word {word}"
            );
        }
        // A changed sent byte gives another claim, or no claim.
        // EXPERIMENT (published proof size): the last 8 bytes are the work
        // nonce of the batch of the checks. Another valid nonce there gives
        // another combination of the same true checks, so the claim holds.
        // The test does not change these bytes.
        let end = proved.bytes.len() - 8;
        for at in (0..end).step_by(5.max(proved.bytes.len() / 300)) {
            let mut bytes = proved.bytes.clone();
            bytes[at] ^= 1;
            let accepted = self
                .run(reduce, layout, None, Some(&bytes))
                .is_some_and(|mut outcome| self.holds(&mut outcome, &self.witness, &pads));
            assert!(!accepted, "byte {at}");
        }
        // Bytes that are too short give no claim.
        let short = &proved.bytes[..proved.bytes.len() - 1];
        assert!(self.run(reduce, layout, None, Some(short)).is_none());
    }

    /// A sanity check of the pads. This is not a test of zero knowledge.
    ///
    /// `sent` gives, for each field element that the prover sends, its
    /// offset in the bytes and the pad word that masks it. With the witness
    /// and the transcript fixed, a change of this pad word alone changes
    /// this sent value and no byte before it. So each sent value has a pad
    /// word that enters it first. The list must cover each field element of
    /// the bytes: the other bytes are the work nonces.
    pub(in crate::plonk::bitz::proof) fn check_pads<L: PadLayout>(
        &self,
        reduce: Reduce<L>,
        layout: L,
        sent: &[(usize, usize)],
        nonces: usize,
    ) {
        let pads = Self::pads(layout, 2);
        let run = |pads: &[Gf]| {
            self.run(reduce, layout, Some((&self.witness, pads)), None)
                .unwrap()
                .bytes
        };
        let base = run(&pads);
        assert_eq!(base.len(), 16 * sent.len() + 8 * nonces);
        let mut words = std::collections::HashSet::new();
        for &(offset, word) in sent {
            assert!(words.insert(word), "pad word {word} masks two values");
            let mut changed = pads.clone();
            changed[word] += Gf::from_bits(sample(77));
            // The products of the triples follow the changed word.
            layout.prepare(&mut changed);
            let other = run(&changed);
            assert!(base[..offset] == other[..offset], "pad word {word}");
            assert!(
                base[offset..offset + 16] != other[offset..offset + 16],
                "pad word {word}"
            );
        }
        // The same pads give the same bytes: the block draws no randomness.
        assert!(base == run(&pads));
    }

    /// EXPERIMENT (review of the published proof size): the bytes of this
    /// block fit the witness of `other`. This is a check of the argument
    /// for zero knowledge of one block, with ideal pads. It is not a proof.
    ///
    /// `sent` is the list of `check_pads` for a batched layout. Its last
    /// two entries are the two values of the batch. The function takes the
    /// bytes of an honest run on the witness of `self`. Then it finds pad
    /// words for the witness of `other` with which the prover sends the
    /// same bytes:
    ///
    /// - A value before the batch is a clear value plus its pad word. The
    ///   function adds the difference of the two sent values to this word.
    ///   A later value depends on the challenges, so the function repeats
    ///   the run until each value is equal.
    /// - A value of the batch is affine in its free word (`a_0` or `b_0`).
    ///   The function measures the slope with a second run.
    ///
    /// At the end the two runs have the same bytes, each work nonce
    /// included. The claim of the verifier holds on each witness with its
    /// own pad words, and on no mixed pair.
    pub(in crate::plonk::bitz::proof) fn check_bytes_fit_another_witness<L: PadLayout>(
        &self,
        other: &Self,
        reduce: Reduce<L>,
        layout: L,
        sent: &[(usize, usize)],
    ) {
        assert!(self.witness.words != other.witness.words);
        let pads = Self::pads(layout, 9);
        let target = self
            .run(reduce, layout, Some((&self.witness, &pads)), None)
            .unwrap()
            .bytes;
        let field = |bytes: &[u8], offset: usize| {
            Gf::from_bytes(bytes[offset..offset + 16].try_into().unwrap())
        };
        let run = |pads: &[Gf]| {
            other
                .run(reduce, layout, Some((&other.witness, pads)), None)
                .unwrap()
                .bytes
        };
        let (values, batch) = sent.split_at(sent.len() - 2);
        let mut fitted = pads.clone();
        let mut passes = 0;
        let bytes = loop {
            layout.prepare(&mut fitted);
            let bytes = run(&fitted);
            assert_eq!(bytes.len(), target.len());
            let mut moved = false;
            for &(offset, word) in values {
                let difference = field(&bytes, offset) + field(&target, offset);
                if difference != Gf::ZERO {
                    fitted[word] += difference;
                    moved = true;
                }
            }
            if !moved {
                break bytes;
            }
            passes += 1;
            assert!(passes <= 2 * sent.len(), "the pad words do not settle");
        };
        // Each byte before the batch is equal, so the point is the same.
        let start = batch[0].0;
        assert!(bytes[..start] == target[..start]);
        assert!(bytes != target, "the free words of the batch matter");
        for &(offset, word) in batch {
            let mut probe = fitted.clone();
            probe[word] += Gf::ONE;
            layout.prepare(&mut probe);
            let slope = field(&run(&probe), offset) + field(&bytes, offset);
            assert!(slope != Gf::ZERO, "the free word {word} has a weight");
            let difference = field(&bytes, offset) + field(&target, offset);
            fitted[word] += difference * slope.inverse();
        }
        layout.prepare(&mut fitted);
        assert!(run(&fitted) == target, "the two witnesses give the bytes");
        eprintln!(
            "REVIEW fit: {} sent values, {} bytes, {passes} passes",
            sent.len(),
            target.len()
        );
        let mut verified = self.run(reduce, layout, None, Some(&target)).unwrap();
        assert!(self.holds(&mut verified, &self.witness, &pads));
        assert!(self.holds(&mut verified, &other.witness, &fitted));
        assert!(!self.holds(&mut verified, &other.witness, &pads));
        assert!(!self.holds(&mut verified, &self.witness, &fitted));
    }
}

/// Some rows on words that cross the columns of a small grid.
fn rows_block(start: usize) -> Block {
    let mut builder = BinaryCircuitBuilder::new();
    let a = builder.gf_input().unwrap();
    let b = builder.gf_input().unwrap();
    let form = GfLinear::word(&a).plus_word(0x1b, &b).unwrap();
    let c = builder
        .gf_mul_add(&form, &(&b).into(), &GfLinear::constant(5))
        .unwrap();
    let mut word = builder.gf_mul(&(&c).into(), &(&c).into()).unwrap();
    for _ in 0..3 {
        word = builder
            .gf_mul_add(&(&word).into(), &GfLinear::constant(3), &(&a).into())
            .unwrap();
    }
    let circuit = builder.build();
    assert_eq!(circuit.gf_row_count(), 5);
    let inputs: Vec<_> = [sample(41), sample(42)]
        .into_iter()
        .flat_map(|word| (0..WORD_BITS).map(move |i| (word >> i) & 1 != 0))
        .collect();
    Block::new(circuit, &inputs, start, Shape::new(7, 3).unwrap())
}

/// The sent field elements of the row block with `rounds` rounds: the
/// offset of each one and its pad word. The bytes also hold `rounds + 4`
/// work nonces of 8 bytes.
fn rows_sent(rounds: usize) -> Vec<(usize, usize)> {
    // The nonce of tau, then `linear`.
    let mut sent = vec![(8, 0)];
    for round in 0..rounds {
        // Two coefficients, then the nonce of the challenge.
        sent.push((24 + 40 * round, 1 + 2 * round));
        sent.push((40 + 40 * round, 2 + 2 * round));
    }
    let end = 24 + 40 * rounds;
    let triple = 1 + 2 * rounds;
    // `left` and `right` have the pads `a` and `b`. After the nonce of the
    // triple check, `d` and `e` have the pads of the second triple.
    sent.extend([
        (end, triple),
        (end + 16, triple + 1),
        (end + 40, triple + 3),
        (end + 56, triple + 4),
    ]);
    sent
}

#[test]
fn the_masked_row_claim_holds_on_the_bits_and_the_pads() {
    for start in [0, 3, 127] {
        let block = rows_block(start);
        let layout = masked::layout(&block.circuit);
        assert_eq!(layout.words(), 7 + 2 * 3);
        block.check_honest(masked::reduce, layout, &[0, 5, 128, 300, 511, 640]);
    }
}

/// EXPERIMENT (published proof size): the batched form of the one product.
#[test]
fn the_batched_row_claim_holds_on_the_bits_and_the_pads() {
    for start in [0, 127] {
        let block = rows_block(start);
        let layout = masked::layout(&block.circuit).batched();
        // `linear`, two words for each round, one triple, and the batch:
        // two free words and two values of `C`.
        assert_eq!(layout.words(), 1 + 2 * 3 + 3 + 4);
        block.check_honest(masked::reduce, layout, &[0, 5, 128, 300, 511, 640]);
    }
}

#[test]
fn a_wrong_row_breaks_the_masked_row_claim() {
    let block = rows_block(3);
    let layout = masked::layout(&block.circuit);
    let pads = Block::pads(layout, 3);
    // Bit 300 is a bit of the first product. The prover uses this wrong
    // witness for the sumcheck and commits to it.
    for bit in [300, 400, 700] {
        let mut wrong = Packed {
            words: block.witness.words.clone(),
        };
        wrong.words[(3 + bit) / 64] ^= 1 << ((3 + bit) % 64);
        let proved = block
            .run(masked::reduce, layout, Some((&wrong, &pads)), None)
            .unwrap();
        let mut verified = block
            .run(masked::reduce, layout, None, Some(&proved.bytes))
            .unwrap();
        assert!(!block.holds(&mut verified, &wrong, &pads), "bit {bit}");
        assert!(!block.holds(&mut verified, &block.witness, &pads));
    }
}

#[test]
fn each_sent_value_of_the_masked_rows_has_a_pad_of_its_own() {
    let block = rows_block(0);
    let layout = masked::layout(&block.circuit);
    block.check_pads(masked::reduce, layout, &rows_sent(3), 3 + 4);
}

#[test]
fn masked_profiles_prove_product_rows() {
    // EXPERIMENT (published proof size): each profile also with the two
    // switches.
    let switched = LADDERS.map(|ladder| format!("{ladder}+shortwork+padbatch"));
    for ladder in LADDERS
        .into_iter()
        .chain(switched.iter().map(String::as_str))
    {
        let (statement, _) = chain(20, 10);
        let proven = statement.key(ladder).unwrap();
        assert!(!proven.key.has_gf_rows(), "{ladder}");
        let bytes = proven.round_trip();
        // The proof holds no clear row proof.
        let proof = Proof::from_bytes(&proven.key, &bytes).unwrap();
        assert!(proof.gf_rows.is_none() && proof.binary.is_none());
    }
    // One row: the sumcheck has no round.
    let mut s = Statement::new();
    let (x, y) = (sample(7), sample(8));
    let a = s.input(x);
    let b = s.input(y);
    let word = s.builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
    s.publish(&word, gf128_mul(x, y));
    s.key("beep-mask-gkr:6-8").unwrap().round_trip();
    // A key can change to a masked profile and back.
    let (statement, _) = chain(20, 10);
    let mut proven = statement.key("beep:6-8").unwrap();
    proven
        .key
        .select_opening_profile(profile("beep-mask-pallas:6-8"))
        .unwrap();
    proven.round_trip();
}

/// The prover knows a wrong product `c` for the row `a * b = c`.
#[test]
fn a_wrong_product_fails_in_the_verifier_of_a_masked_profile() {
    let build = |error: u128, ladder: &str| {
        let mut s = Statement::new();
        let (x, y) = (sample(31), sample(32));
        let a = s.input(x);
        let b = s.input(y);
        let mut word = a.clone();
        let mut value = x;
        for _ in 0..5 {
            word = s.builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
            value = gf128_mul(value, y);
        }
        let c = s.input(gf128_mul(x, y) ^ error);
        s.builder
            .gf_enforce(&(&a).into(), &(&b).into(), &(&c).into())
            .unwrap();
        s.publish(&word, value);
        s.key(ladder).unwrap()
    };
    for ladder in ["beep-mask-gkr:6-8", "beep-mask-pallas:6-8"] {
        build(0, ladder).round_trip();
        for error in [1, 1 << 127, sample(33)] {
            let wrong = build(error, ladder);
            // The honest prover code refuses the witness.
            assert_eq!(
                wrong.prove().err(),
                Some(GfRowsError::Unsatisfied.to_string())
            );
            // A prover without this check makes a proof. The verifier
            // rejects it.
            UNCHECKED_PROVER.set(true);
            // The opening of the honest prover refuses the false claim on
            // the bits. A second hook turns this check off.
            assert!(wrong.prove().is_err());
            UNCHECKED_BIT_CLAIM.set(true);
            let proof = wrong.prove();
            UNCHECKED_BIT_CLAIM.set(false);
            UNCHECKED_PROVER.set(false);
            let proof = proof.expect("the prover does not check the rows");
            assert!(!wrong.verify(&proof), "{ladder} error {error:#x}");
        }
    }
}
