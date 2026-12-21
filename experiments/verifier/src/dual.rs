//! Values that are a wire of the circuit and a native value at the same time.
//!
//! Each operation adds its constraints to the circuit and computes the
//! native value. A check adds its constraint and compares the native
//! values. A failed comparison is recorded with its label. It does not
//! stop the build: the constraint in the circuit is what rejects a false
//! witness. The record tells a test which check a false witness breaks.

use halo2_proofs::plonk::bitz::{
    gf128_mul,
    recursion_api::{circuit_check_work, circuit_grind, BeepLayout, NativeTranscript},
    BinaryWire, GfLinear, GfWord,
};
use recursion::{
    constant_bytes,
    field::word_from_bits,
    merkle::HashKind,
    sha3::Sponge,
    transcript::{ChainedTranscript, CIRCUIT_WORK_BITS},
    Circuit, GadgetError, WORD_BITS,
};

/// The hash of each role of the inner proof: the Merkle leaves, the
/// Merkle nodes and the transcripts (switches `sha3l`, `sha3n`, `sha3t`).
/// BLAKE3 is the hash from bit gates. SHA3 is the Keccak permutation by GKR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hashes {
    pub leaves: HashKind,
    pub nodes: HashKind,
    pub transcript: HashKind,
}

impl Hashes {
    /// BLAKE3 in each role: the profile with the switch `rtx`.
    pub const BLAKE3: Self = Self {
        leaves: HashKind::Blake3,
        nodes: HashKind::Blake3,
        transcript: HashKind::Blake3,
    };

    /// The hashes of the profile of an inner key.
    pub fn of(layout: &BeepLayout) -> Self {
        let kind = |sha3: bool| {
            if sha3 {
                HashKind::Sha3
            } else {
                HashKind::Blake3
            }
        };
        Self {
            leaves: kind(layout.sha3_leaves),
            nodes: kind(layout.sha3_nodes),
            transcript: kind(layout.sha3_transcript),
        }
    }
}

/// Convert a failure of the bit builder. The builder reports text only.
pub fn bit<T>(result: Result<T, &'static str>) -> Result<T, GadgetError> {
    result.map_err(|_| GadgetError::Builder)
}

/// An element of GF(2^128): a linear form over words, and its value.
#[derive(Clone, Debug)]
pub struct Gf {
    pub form: GfLinear,
    pub value: u128,
    /// The word, when the form is one committed word.
    word: Option<GfWord>,
    /// The form is a public constant.
    constant: bool,
}

/// Bytes: eight wires for each byte, the lowest bit first, and the values.
#[derive(Clone, Debug, Default)]
pub struct Bytes {
    pub wires: Vec<BinaryWire>,
    pub value: Vec<u8>,
    /// For input bytes: the place of the first bit in the input list.
    input: Option<usize>,
}

impl Bytes {
    /// Bytes from their wires and their values.
    pub fn new(wires: Vec<BinaryWire>, value: Vec<u8>) -> Self {
        Self {
            wires,
            value,
            input: None,
        }
    }

    /// Constant bytes. They cost no input.
    pub fn constant(bytes: &[u8]) -> Self {
        Self {
            wires: constant_bytes(bytes),
            value: bytes.to_vec(),
            input: None,
        }
    }

    /// The bytes `start..start + len`.
    pub fn slice(&self, start: usize, len: usize) -> Self {
        Self {
            wires: self.wires[8 * start..8 * (start + len)].to_vec(),
            value: self.value[start..start + len].to_vec(),
            input: self.input.map(|input| input + 8 * start),
        }
    }

    pub fn len(&self) -> usize {
        self.value.len()
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    /// Join two byte strings.
    /// EXPERIMENT (engineering pass): append the bytes of `other` in place.
    /// The result is `self.concat(other)`. A loop of `concat` copies the
    /// bytes so far in each step, so its cost grows with the square of the
    /// length. This adds no gate and allocates no slot.
    pub fn append(&mut self, other: &Self) {
        self.wires.extend_from_slice(&other.wires);
        self.value.extend_from_slice(&other.value);
        self.input = None;
    }

    pub fn concat(&self, other: &Self) -> Self {
        Self {
            wires: [&self.wires[..], &other.wires[..]].concat(),
            value: [&self.value[..], &other.value[..]].concat(),
            input: None,
        }
    }
}

/// The sizes of a circuit under construction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bits: usize,
    pub rows: usize,
    pub compressions: usize,
    /// Keccak permutations.
    pub permutations: usize,
}

/// EXPERIMENT (trim checks): the form of a row weight of the lift in the
/// circuit. The report `experiment-trim-step-checks.md` has the review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowWeight {
    /// 255 bits and a comparison with the modulus: 254 AND gates. The
    /// bits are the canonical form. This is the form of the native
    /// verifier.
    Canonical,
    /// 254 bits and no comparison. An integer below `2^254` is below the
    /// modulus, so the bits are the canonical form. The circuit rejects a
    /// proof with a row weight of `2^254` or more. The native verifier
    /// accepts such a proof. A row weight has this size with a
    /// probability of about `2^-129`.
    Short,
}

/// Choices of the circuit that a measurement can turn off. Each choice
/// but `sum_bounds` and `row_weight` keeps the accepted set of the
/// circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// The bits of all bindings of Pallas cells are in one region of slots.
    pub one_region: bool,
    /// A root of the lift has the exponent bits that its bound allows.
    pub short_roots: bool,
    /// A window word of a power is 128 gates with one product each.
    pub gate_windows: bool,
    /// The weights of the public cells share the products of their
    /// common high bits. The number of products then depends on the
    /// places of the public cells. A step of a line turns this off: the
    /// sizes of its circuit must not depend on these places.
    pub shared_weights: bool,
    /// EXPERIMENT (exponent rows): a power of the generator is one
    /// exponent row. The windows are not used. The proof of the circuit
    /// then holds a GKR, which the circuit of a next level verifies
    /// (`src/exps.rs`). Off by default: the measurements of the earlier
    /// reports use the windows.
    pub exp_rows: bool,
    /// EXPERIMENT (in-place cells): the key is compiled so that a bound
    /// cell reads its bound bits in place. This changes the key digest.
    pub in_place: bool,
    /// The circuit compares each fold sum of the lift with the sum of
    /// the digits of all rows (`value <= bound` in `Lift::verify`). On by
    /// default. EXPERIMENT (trim checks): without it, the circuit keeps
    /// the check that a sum is below `2^(86 + rows_log)`. The GKR then
    /// fixes the sum, because that range is below the order of the
    /// generator.
    pub sum_bounds: bool,
    /// EXPERIMENT (trim checks): the form of a row weight of the lift.
    pub row_weight: RowWeight,
    /// EXPERIMENT (prover memory): the bit builder stores no circuit
    /// (`BinaryCircuitBuilder::slots_only`). The build gives the input
    /// values and the Pallas rows of the full build, and the witness has
    /// no binary circuit. For a prover that holds the key of the circuit.
    /// Off by default: a key is compiled from a full build.
    pub slots_only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            one_region: true,
            short_roots: true,
            gate_windows: true,
            shared_weights: true,
            exp_rows: false,
            in_place: false,
            sum_bounds: true,
            row_weight: RowWeight::Canonical,
            slots_only: false,
        }
    }
}

/// A condition for the checks of a part of the circuit: a bit as a word
/// of GF(2^128) and as a Pallas cell. The value is one when the checks
/// must hold.
#[derive(Clone, Debug)]
pub struct Condition {
    pub word: Gf,
    pub cell: crate::outer::Pv,
}

/// The verifier circuit under construction.
pub struct V {
    pub circuit: Circuit,
    /// The labels of the checks whose native values do not agree.
    pub failures: Vec<String>,
    /// What each part added: name and counts.
    pub parts: Vec<(String, Counts)>,
    /// The Pallas side of the outer statement.
    pub pallas: crate::outer::Pallas,
    /// For tests of a prover that cheats: replace each work nonce of the
    /// proof by a nonce that passes its work check. The circuit does not
    /// change. Only the input values change.
    pub regrind: bool,
    /// The private inputs that no proof byte holds: a name, the place of
    /// the first bit in the input list and the number of bits.
    pub auxiliary: Vec<(String, usize, usize)>,
    /// The hash of each role of the inner proof.
    pub hashes: Hashes,
    /// The bindings of Pallas cells to bit wires. `Witness::new` gives
    /// them their slots.
    pub pending: Vec<(crate::outer::Pv, Vec<BinaryWire>)>,
    /// The bits that Pallas cells read, by source: a name and the sum of
    /// the widths of its bindings. `source` names the next bindings.
    pub bound_bits: Vec<(&'static str, usize)>,
    pub source: &'static str,
    pub options: Options,
    /// The condition of the checks, for a step of a line: with a
    /// condition, each check holds when the condition is zero.
    pub condition: Option<Condition>,
    /// The digest of the child key as wires. Without it the digest is a
    /// constant of the circuit.
    pub key_digest: Option<Bytes>,
    mark: Counts,
    /// EXPERIMENT (engineering pass): the time of the last part mark, for
    /// the trace of the build (`HALO2_FULL_BITZ_TRACE`).
    part_clock: std::time::Instant,
}

impl Default for V {
    fn default() -> Self {
        Self::new()
    }
}

impl V {
    /// A new circuit with the given choices, for an inner proof with
    /// BLAKE3 in each role.
    pub fn with_options(options: Options) -> Self {
        Self {
            options,
            ..Self::new()
        }
    }

    /// A new circuit for an inner proof with BLAKE3 in each role. BLAKE3
    /// uses bit gates for its additions.
    pub fn new() -> Self {
        Self::with_hashes(Hashes::BLAKE3)
    }

    /// A new circuit for an inner proof of the given profile.
    pub fn for_profile(layout: &BeepLayout) -> Self {
        Self::with_hashes(Hashes::of(layout))
    }

    /// A new circuit for an inner proof of the given profile, with the
    /// given choices.
    pub fn for_profile_with(layout: &BeepLayout, options: Options) -> Self {
        let mut v = Self {
            options,
            ..Self::for_profile(layout)
        };
        // EXPERIMENT (prover memory): the builder is empty here, so the
        // mode holds for the whole circuit.
        if options.slots_only {
            v.circuit.builder = std::mem::take(&mut v.circuit.builder).slots_only();
        }
        v
    }

    /// A new circuit for an inner proof with the given hashes.
    pub fn with_hashes(hashes: Hashes) -> Self {
        Self {
            circuit: Circuit::new(false),
            failures: Vec::new(),
            parts: Vec::new(),
            pallas: crate::outer::Pallas::default(),
            regrind: false,
            auxiliary: Vec::new(),
            hashes,
            pending: Vec::new(),
            bound_bits: Vec::new(),
            source: "other",
            options: Options::default(),
            condition: None,
            key_digest: None,
            mark: Counts::default(),
            part_clock: std::time::Instant::now(),
        }
    }

    /// The sizes so far.
    pub fn counts(&self) -> Counts {
        Counts {
            bits: self.circuit.builder.bit_count(),
            rows: self.circuit.builder.gf_row_count(),
            compressions: self.circuit.compressions,
            permutations: self.circuit.builder.keccak_count(),
        }
    }

    /// Close a part: record what the circuit gained since the last call.
    pub fn part(&mut self, name: &str) {
        let now = self.counts();
        let gain = Counts {
            bits: now.bits - self.mark.bits,
            rows: now.rows - self.mark.rows,
            compressions: now.compressions - self.mark.compressions,
            permutations: now.permutations - self.mark.permutations,
        };
        match self.parts.iter_mut().find(|(part, _)| part == name) {
            Some((_, counts)) => {
                counts.bits += gain.bits;
                counts.rows += gain.rows;
                counts.compressions += gain.compressions;
                counts.permutations += gain.permutations;
            }
            None => self.parts.push((name.into(), gain)),
        }
        self.mark = now;
        if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
            let elapsed = self.part_clock.elapsed().as_secs_f64() * 1e3;
            eprintln!("build_part {name} ms={elapsed:.1}");
        }
        self.part_clock = std::time::Instant::now();
    }

    fn fail(&mut self, label: &str) {
        self.failures.push(label.into());
    }

    /// Give input bytes new values. The wires do not change.
    fn replace_input(&mut self, bytes: &Bytes, value: &[u8]) -> Result<(), GadgetError> {
        let start = bytes.input.ok_or(GadgetError::Shape)?;
        if value.len() != bytes.len() {
            return Err(GadgetError::Length);
        }
        for (i, input) in self.circuit.inputs[start..start + 8 * value.len()]
            .iter_mut()
            .enumerate()
        {
            *input = value[i / 8] >> (i % 8) & 1 == 1;
        }
        Ok(())
    }

    /// Private input bytes.
    pub fn input_bytes(&mut self, bytes: &[u8]) -> Result<Bytes, GadgetError> {
        let input = Some(self.circuit.inputs.len());
        Ok(Bytes {
            wires: self.circuit.input_bytes(bytes)?,
            value: bytes.to_vec(),
            input,
        })
    }

    /// A private input word that no proof byte holds.
    pub fn auxiliary_word(&mut self, name: &str, value: u128) -> Result<Gf, GadgetError> {
        self.auxiliary
            .push((name.into(), self.circuit.inputs.len(), WORD_BITS));
        self.input_word(value)
    }

    /// A private input word.
    pub fn input_word(&mut self, value: u128) -> Result<Gf, GadgetError> {
        let word = self.circuit.input_word(value)?;
        Ok(Gf {
            form: GfLinear::word(&word),
            value,
            word: Some(word),
            constant: false,
        })
    }

    /// A public constant.
    pub fn constant(&self, value: u128) -> Gf {
        Gf {
            form: GfLinear::constant(value),
            value,
            word: None,
            constant: true,
        }
    }

    /// The word of 16 bytes. Contiguous slots are used as they are. Other
    /// wires get 128 new slots.
    pub fn word(&mut self, bytes: &Bytes) -> Result<Gf, GadgetError> {
        if bytes.len() != WORD_BITS / 8 {
            return Err(GadgetError::Length);
        }
        let value = u128::from_le_bytes(bytes.value[..].try_into().expect("16 bytes"));
        self.word_of_wires(&bytes.wires, value)
    }

    /// The word of at most 128 wires, the lowest bit first.
    pub fn word_of_wires(&mut self, wires: &[BinaryWire], value: u128) -> Result<Gf, GadgetError> {
        let word = match self.circuit.builder.gf_word(wires) {
            Ok(word) => word,
            Err(_) => word_from_bits(&mut self.circuit, wires)?,
        };
        Ok(Gf {
            form: GfLinear::word(&word),
            value,
            word: Some(word),
            constant: false,
        })
    }

    /// The 16 bytes of an element. A form that is not one word gets a word.
    pub fn bytes(&mut self, x: &Gf) -> Result<Bytes, GadgetError> {
        let value = x.value.to_le_bytes().to_vec();
        if x.constant {
            return Ok(Bytes::constant(&value));
        }
        let word = match &x.word {
            Some(word) => word.clone(),
            None => self.circuit.builder.gf_assign(&x.form)?,
        };
        Ok(Bytes {
            wires: self.circuit.builder.gf_bits(&word)?,
            value,
            input: None,
        })
    }

    /// The same element as one committed word.
    pub fn committed(&mut self, x: &Gf) -> Result<Gf, GadgetError> {
        if x.word.is_some() {
            return Ok(x.clone());
        }
        let word = self.circuit.builder.gf_assign(&x.form)?;
        Ok(Gf {
            form: GfLinear::word(&word),
            value: x.value,
            word: Some(word),
            constant: false,
        })
    }

    pub fn add(&self, a: &Gf, b: &Gf) -> Result<Gf, GadgetError> {
        Ok(Gf {
            form: a.form.clone().plus(&b.form)?,
            value: a.value ^ b.value,
            word: None,
            constant: a.constant && b.constant,
        })
    }

    /// `a + 1`.
    pub fn plus_one(&self, a: &Gf) -> Result<Gf, GadgetError> {
        self.add(a, &self.constant(1))
    }

    /// The product by a public constant. It costs nothing.
    pub fn scale(&self, a: &Gf, constant: u128) -> Gf {
        Gf {
            form: a.form.clone().scale(constant),
            value: gf128_mul(a.value, constant),
            word: None,
            constant: a.constant,
        }
    }

    /// The product. One row, unless a factor is a public constant.
    pub fn mul(&mut self, a: &Gf, b: &Gf) -> Result<Gf, GadgetError> {
        if a.constant {
            return Ok(self.scale(b, a.value));
        }
        if b.constant {
            return Ok(self.scale(a, b.value));
        }
        let word = self.circuit.builder.gf_mul(&a.form, &b.form)?;
        Ok(Gf {
            form: GfLinear::word(&word),
            value: gf128_mul(a.value, b.value),
            word: Some(word),
            constant: false,
        })
    }

    /// `a * b + d`. One row, unless a factor is a public constant.
    pub fn mul_add(&mut self, a: &Gf, b: &Gf, d: &Gf) -> Result<Gf, GadgetError> {
        if a.constant || b.constant {
            let product = self.mul(a, b)?;
            return self.add(&product, d);
        }
        let word = self.circuit.builder.gf_mul_add(&a.form, &b.form, &d.form)?;
        Ok(Gf {
            form: GfLinear::word(&word),
            value: gf128_mul(a.value, b.value) ^ d.value,
            word: Some(word),
            constant: false,
        })
    }

    /// The sum of the products of the pairs.
    pub fn dot(&mut self, a: &[Gf], b: &[Gf]) -> Result<Gf, GadgetError> {
        if a.len() != b.len() {
            return Err(GadgetError::Shape);
        }
        let mut sum = self.constant(0);
        for (x, y) in a.iter().zip(b) {
            let product = self.mul(x, y)?;
            sum = self.add(&sum, &product)?;
        }
        Ok(sum)
    }

    /// The values `eq(point, j)` in the order of the native `equality_table`.
    pub fn eq_table(&mut self, point: &[Gf]) -> Result<Vec<Gf>, GadgetError> {
        let mut weights = vec![self.constant(1)];
        for x in point {
            for i in 0..weights.len() {
                let high = self.mul(&weights[i], x)?;
                weights[i] = self.add(&weights[i], &high)?;
                weights.push(high);
            }
        }
        Ok(weights)
    }

    /// Require `a = b`. One row and no slot.
    pub fn check_eq(&mut self, label: &str, a: &Gf, b: &Gf) -> Result<(), GadgetError> {
        if a.value != b.value {
            self.fail(label);
        }
        match &self.condition {
            // (a + b) * condition = 0
            Some(condition) => Ok(self.circuit.builder.gf_enforce(
                &a.form.clone().plus(&b.form)?,
                &condition.word.form,
                &GfLinear::constant(0),
            )?),
            None => self.circuit.assert_equal_words(&a.form, &b.form),
        }
    }

    /// Require `a * b = c`. One row and no slot.
    pub fn check_mul(&mut self, label: &str, a: &Gf, b: &Gf, c: &Gf) -> Result<(), GadgetError> {
        if gf128_mul(a.value, b.value) != c.value {
            self.fail(label);
        }
        match self.condition.clone() {
            // (a * b + c) * condition = 0. The product is one more word.
            Some(condition) => {
                let product = self.circuit.builder.gf_mul(&a.form, &b.form)?;
                Ok(self.circuit.builder.gf_enforce(
                    &GfLinear::word(&product).plus(&c.form)?,
                    &condition.word.form,
                    &GfLinear::constant(0),
                )?)
            }
            None => Ok(self.circuit.builder.gf_enforce(&a.form, &b.form, &c.form)?),
        }
    }

    /// Require two byte strings to be equal.
    pub fn check_bytes(&mut self, label: &str, a: &Bytes, b: &Bytes) -> Result<(), GadgetError> {
        if a.value != b.value {
            self.fail(label);
        }
        self.circuit.assert_equal(&a.wires, &b.wires)
    }

    /// Require each wire to be zero. `holds` is the native result.
    pub fn check_zero(&mut self, label: &str, wires: &[BinaryWire], holds: bool) {
        if !holds {
            self.fail(label);
        }
        self.circuit.assert_zero(wires);
    }
}

/// The transcript over wires in the format of the inner profile.
enum Gadget {
    /// The chained BLAKE3 state (switch `rtx`). It holds the wires of a
    /// block and of an output, so it is in a box.
    Chained(Box<ChainedTranscript>),
    /// One Keccak sponge (switch `sha3t`).
    Sponge(Sponge),
}

/// A transcript of the inner proof over wires, with the native transcript
/// beside it. The format is the format of the inner profile: the chained
/// BLAKE3 state (switch `rtx`) or one Keccak sponge (switch `sha3t`).
pub struct Tx {
    gadget: Gadget,
    native: NativeTranscript,
}

impl Tx {
    pub fn new(v: &mut V, domain: &str) -> Result<Self, GadgetError> {
        Ok(match v.hashes.transcript {
            HashKind::Blake3 => Self {
                gadget: Gadget::Chained(Box::new(ChainedTranscript::with_domain(domain))),
                native: NativeTranscript::chained(domain),
            },
            HashKind::Sha3 => Self {
                gadget: Gadget::Sponge(Sponge::new(&mut v.circuit, domain.as_bytes())?),
                native: NativeTranscript::sponge(domain),
            },
        })
    }

    pub fn absorb(&mut self, v: &mut V, bytes: &Bytes) -> Result<(), GadgetError> {
        // The native transcripts ignore an empty message.
        if bytes.is_empty() {
            return Ok(());
        }
        self.native.absorb(&bytes.value);
        match &mut self.gadget {
            Gadget::Chained(gadget) => gadget.absorb(&mut v.circuit, &bytes.wires),
            Gadget::Sponge(gadget) => gadget.absorb(&mut v.circuit, &bytes.wires),
        }
    }

    /// Absorb public constant bytes.
    pub fn absorb_constant(&mut self, v: &mut V, bytes: &[u8]) -> Result<(), GadgetError> {
        self.absorb(v, &Bytes::constant(bytes))
    }

    /// Absorb the 16 bytes of an element.
    pub fn absorb_gf(&mut self, v: &mut V, x: &Gf) -> Result<(), GadgetError> {
        let bytes = v.bytes(x)?;
        self.absorb(v, &bytes)
    }

    fn wires(&mut self, v: &mut V, len: usize) -> Result<Vec<BinaryWire>, GadgetError> {
        match &mut self.gadget {
            Gadget::Chained(gadget) => gadget.sample(&mut v.circuit, len),
            Gadget::Sponge(gadget) => gadget.squeeze(&mut v.circuit, len),
        }
    }

    /// Squeeze challenge bytes.
    pub fn sample(&mut self, v: &mut V, len: usize) -> Result<Bytes, GadgetError> {
        let mut value = vec![0; len];
        self.native.fill(&mut value);
        Ok(Bytes {
            wires: self.wires(v, len)?,
            value,
            input: None,
        })
    }

    /// Squeeze one element of GF(2^128): 16 challenge bytes.
    pub fn field(&mut self, v: &mut V) -> Result<Gf, GadgetError> {
        let value = self.native.field();
        let word = match &mut self.gadget {
            Gadget::Chained(gadget) => gadget.field(&mut v.circuit)?,
            Gadget::Sponge(gadget) => {
                // The 16 bytes are output slots of one permutation.
                let bits = gadget.squeeze(&mut v.circuit, WORD_BITS / 8)?;
                return v.word_of_wires(&bits, value);
            }
        };
        Ok(Gf {
            form: GfLinear::word(&word),
            value,
            word: Some(word),
            constant: false,
        })
    }

    pub fn fields(&mut self, v: &mut V, count: usize) -> Result<Vec<Gf>, GadgetError> {
        (0..count).map(|_| self.field(v)).collect()
    }

    /// Squeeze a query position below `1 << log`: its bit wires and its
    /// value. Both formats draw 4 bytes and keep the low bits.
    pub fn position(
        &mut self,
        v: &mut V,
        log: usize,
    ) -> Result<(Vec<BinaryWire>, usize), GadgetError> {
        if log > 32 {
            return Err(GadgetError::Length);
        }
        let value = self.native.position() & ((1 << log) - 1);
        let wires = match &mut self.gadget {
            Gadget::Chained(gadget) => gadget.index(&mut v.circuit, log)?,
            Gadget::Sponge(gadget) => {
                let mut bits = gadget.squeeze(&mut v.circuit, 4)?;
                bits.truncate(log);
                bits
            }
        };
        Ok((wires, value))
    }

    fn gadget_work(&mut self, v: &mut V, nonce: &Bytes, bits: usize) -> Result<(), GadgetError> {
        match &mut self.gadget {
            Gadget::Chained(gadget) => gadget.check_work(&mut v.circuit, &nonce.wires, bits),
            Gadget::Sponge(gadget) => gadget.check_work(&mut v.circuit, &nonce.wires, bits),
        }
    }

    /// Check a work nonce of 8 bytes. The nonce and the bit count end the step.
    pub fn work(
        &mut self,
        v: &mut V,
        label: &str,
        nonce: &Bytes,
        bits: usize,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 8 {
            return Err(GadgetError::Length);
        }
        let value = u64::from_le_bytes(nonce.value[..].try_into().expect("8 bytes"));
        if v.regrind {
            let found = self.native.grind(bits as u32);
            v.replace_input(nonce, &found.to_le_bytes())?;
        } else if !self.native.check_work(value, bits as u32) {
            v.fail(label);
        }
        self.gadget_work(v, nonce, bits)
    }

    /// Check a work nonce of 2 bytes. The transcript absorbs 8 bytes:
    /// the nonce and six zero bytes.
    pub fn short_work(
        &mut self,
        v: &mut V,
        label: &str,
        nonce: &Bytes,
        bits: usize,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 2 {
            return Err(GadgetError::Length);
        }
        let value = u16::from_le_bytes(nonce.value[..].try_into().expect("2 bytes"));
        if v.regrind {
            let found = self.native.grind(bits as u32);
            let found = u16::try_from(found).map_err(|_| GadgetError::Shape)?;
            v.replace_input(nonce, &found.to_le_bytes())?;
        } else if !self.native.check_work(u64::from(value), bits as u32) {
            v.fail(label);
        }
        let wide = nonce.concat(&Bytes::constant(&[0; 6]));
        self.gadget_work(v, &wide, bits)
    }

    /// Check a work nonce of the circuit transcript: 10 bits.
    pub fn circuit_work(
        &mut self,
        v: &mut V,
        label: &str,
        nonce: &Bytes,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 8 {
            return Err(GadgetError::Length);
        }
        let value = u64::from_le_bytes(nonce.value[..].try_into().expect("8 bytes"));
        if v.regrind {
            let found = circuit_grind(&mut self.native);
            v.replace_input(nonce, &found.to_le_bytes())?;
        } else if !circuit_check_work(&mut self.native, value) {
            v.fail(label);
        }
        self.gadget_work(v, nonce, CIRCUIT_WORK_BITS)
    }

    /// Check a work nonce of the circuit transcript that has 2 bytes in
    /// the proof (the Keccak proof). The transcript absorbs 8 bytes: the
    /// nonce and six zero bytes.
    pub fn short_circuit_work(
        &mut self,
        v: &mut V,
        label: &str,
        nonce: &Bytes,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 2 {
            return Err(GadgetError::Length);
        }
        let value = u16::from_le_bytes(nonce.value[..].try_into().expect("2 bytes"));
        if v.regrind {
            let found = circuit_grind(&mut self.native);
            let found = u16::try_from(found).map_err(|_| GadgetError::Shape)?;
            v.replace_input(nonce, &found.to_le_bytes())?;
        } else if !circuit_check_work(&mut self.native, u64::from(value)) {
            v.fail(label);
        }
        let wide = nonce.concat(&Bytes::constant(&[0; 6]));
        self.gadget_work(v, &wide, CIRCUIT_WORK_BITS)
    }

    /// A block of challenges of the opening exchange, after its work nonce
    /// (`Exchange::challenge` in `pcs.rs`).
    pub fn challenge(
        &mut self,
        v: &mut V,
        label: &str,
        nonce: &Bytes,
        coordinates: usize,
    ) -> Result<Vec<Gf>, GadgetError> {
        if coordinates == 0 {
            return Err(GadgetError::Shape);
        }
        let bits = (3 * coordinates - 1).ilog2() as usize + 1;
        self.work(v, label, nonce, bits)?;
        self.fields(v, coordinates)
    }
}

/// A reader of the proof bytes, in order.
pub struct Reader<'a> {
    bytes: std::borrow::Cow<'a, Bytes>,
    at: usize,
}

impl Reader<'static> {
    pub fn new(bytes: Bytes) -> Self {
        Self {
            bytes: std::borrow::Cow::Owned(bytes),
            at: 0,
        }
    }
}

impl<'a> Reader<'a> {
    /// EXPERIMENT (prover memory): a reader of bytes that the caller
    /// keeps. It makes no copy of the wires.
    pub fn borrowed(bytes: &'a Bytes) -> Self {
        Self {
            bytes: std::borrow::Cow::Borrowed(bytes),
            at: 0,
        }
    }

    /// The number of bytes that are not read yet.
    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    /// The next `len` bytes.
    pub fn take(&mut self, len: usize) -> Result<Bytes, GadgetError> {
        if self.remaining() < len {
            return Err(GadgetError::Length);
        }
        let bytes = self.bytes.slice(self.at, len);
        self.at += len;
        Ok(bytes)
    }

    /// The next element of GF(2^128), with its bytes.
    pub fn gf(&mut self, v: &mut V) -> Result<(Gf, Bytes), GadgetError> {
        let bytes = self.take(16)?;
        Ok((v.word(&bytes)?, bytes))
    }
}
