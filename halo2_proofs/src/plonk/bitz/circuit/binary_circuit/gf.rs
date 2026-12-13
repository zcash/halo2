//! EXPERIMENT (GF rows): products of elements of GF(2^128) over the shared
//! bit witness.
//!
//! A word is a group of 128 contiguous committed slots. It is one element of
//! GF(2^128) in the representation of `binary_field.rs`: the polynomial basis
//! modulo X^128 + X^7 + X^2 + X + 1. Slot `start + i` holds the coefficient
//! of X^i. A row states `a * b = c`. Each of `a`, `b` and `c` is a linear
//! form: a public constant plus words times public constants. One sumcheck
//! in `proof/gf_rows.rs` proves all rows.

use std::{fmt, ops::Range};

use super::Owner;

use super::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
use crate::plonk::bitz::binary_field::F128;

/// EXPERIMENT (exponent rows): the rows `word = base^exponent`.
pub(crate) mod exp;

/// The number of slots of a word.
pub(crate) const WORD_BITS: usize = 128;

/// Multiply two elements of GF(2^128).
///
/// Bit `i` of an integer is the coefficient of X^i. The reduction polynomial
/// is X^128 + X^7 + X^2 + X + 1. The product rows use this representation.
pub fn gf128_mul(left: u128, right: u128) -> u128 {
    (F128::from_bits(left) * F128::from_bits(right)).bits()
}

/// A failure of a GF row operation of the builder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfRowError {
    /// A word or a wire belongs to another builder, or its index is not valid.
    ForeignWire,
    /// A word needs exactly 128 wires.
    WordWidth,
    /// A wire of a word is not an allocated slot.
    NotASlot,
    /// The slots of a word are not contiguous in increasing order.
    NotContiguous,
    /// The circuit has no room for more slots.
    TooManySlots,
    /// The circuit has no room for more rows, words or terms.
    TooManyRows,
    /// EXPERIMENT (exponent rows): an exponent needs 1 to 128 bits.
    ExponentWidth,
}

impl fmt::Display for GfRowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ForeignWire => "GF word belongs to another builder",
            Self::WordWidth => "GF word needs 128 wires",
            Self::NotASlot => "GF word wire is not an allocated slot",
            Self::NotContiguous => "GF word slots must be contiguous",
            Self::TooManySlots => "too many binary slots",
            Self::TooManyRows => "too many GF rows",
            Self::ExponentWidth => "an exponent needs 1 to 128 bits",
        })
    }
}

impl std::error::Error for GfRowError {}

/// A committed element of GF(2^128): 128 contiguous slots of one builder.
#[derive(Clone, Debug)]
pub struct GfWord {
    start: u32,
    owner: Owner,
}

/// A linear form over words with public constant coefficients in GF(2^128).
///
/// The value is `constant + sum(coefficient * word)`. A form allocates no
/// slot and no row. A constant form can be used with any builder.
#[derive(Clone, Debug, Default)]
pub struct GfLinear {
    constant: u128,
    terms: Vec<(u32, u128)>,
    owner: Option<Owner>,
}

impl GfLinear {
    /// The constant form. Bit `i` of `value` is the coefficient of X^i.
    pub fn constant(value: u128) -> Self {
        Self {
            constant: value,
            ..Self::default()
        }
    }

    /// The form that is equal to one word.
    pub fn word(word: &GfWord) -> Self {
        Self {
            constant: 0,
            terms: vec![(word.start, 1)],
            owner: Some(word.owner.clone()),
        }
    }

    /// Multiply the form by a public constant.
    pub fn scale(mut self, constant: u128) -> Self {
        self.constant = gf128_mul(self.constant, constant);
        for (_, coefficient) in &mut self.terms {
            *coefficient = gf128_mul(*coefficient, constant);
        }
        self.terms.retain(|&(_, coefficient)| coefficient != 0);
        self
    }

    /// Add another form. In characteristic two this is also the difference.
    pub fn plus(mut self, rhs: &Self) -> Result<Self, GfRowError> {
        if let (Some(left), Some(right)) = (&self.owner, &rhs.owner) {
            if left != right {
                return Err(GfRowError::ForeignWire);
            }
        }
        self.constant ^= rhs.constant;
        self.terms.extend_from_slice(&rhs.terms);
        self.owner = self.owner.or_else(|| rhs.owner.clone());
        Ok(self)
    }

    /// Add `coefficient * word` to the form.
    pub fn plus_word(self, coefficient: u128, word: &GfWord) -> Result<Self, GfRowError> {
        self.plus(&Self::word(word).scale(coefficient))
    }

    /// Join the terms of the same word. Remove the terms with coefficient zero.
    fn normalized(&self) -> Vec<(u32, u128)> {
        let mut terms = self.terms.clone();
        terms.sort_unstable_by_key(|&(word, _)| word);
        let mut joined: Vec<(u32, u128)> = Vec::with_capacity(terms.len());
        for (word, coefficient) in terms {
            match joined.last_mut() {
                Some((last, sum)) if *last == word => *sum ^= coefficient,
                _ => joined.push((word, coefficient)),
            }
        }
        joined.retain(|&(_, coefficient)| coefficient != 0);
        joined
    }
}

impl From<&GfWord> for GfLinear {
    fn from(word: &GfWord) -> Self {
        Self::word(word)
    }
}

/// A stored linear form: a constant and a range of the term arena.
#[derive(Clone, Debug)]
pub(crate) struct Form {
    pub(in crate::plonk::bitz) constant: F128,
    terms: Range<u32>,
}

/// The row `a * b = c`.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    /// The forms `a`, `b` and `c`.
    pub(crate) forms: [Form; 3],
    /// The start slot of the allocated output word. Then `c` is this word
    /// plus the other terms of the form, and evaluation sets this word.
    output: Option<u32>,
    /// The row is evaluated before the gate with this index.
    before_gate: usize,
    /// The row is evaluated before the word addition with this index.
    before_addition: usize,
}

/// All product rows of a circuit.
#[derive(Clone, Debug, Default)]
pub(crate) struct Rows {
    pub(crate) rows: Vec<Row>,
    /// The start slot of each word that a row uses.
    pub(crate) words: Vec<u32>,
    /// The term arena: the index of a word and its coefficient.
    term_words: Vec<u32>,
    term_coefficients: Vec<F128>,
}

impl Rows {
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The terms of a form, as (index into `words`, coefficient).
    pub(in crate::plonk::bitz) fn terms(
        &self,
        form: &Form,
    ) -> impl Iterator<Item = (usize, F128)> + '_ {
        let range = form.terms.start as usize..form.terms.end as usize;
        self.term_words[range.clone()]
            .iter()
            .zip(&self.term_coefficients[range])
            .map(|(&word, &coefficient)| (word as usize, coefficient))
    }

    /// Evaluate a form on the values of the words.
    pub(in crate::plonk::bitz) fn evaluate(
        &self,
        form: &Form,
        value: impl Fn(usize) -> F128,
    ) -> F128 {
        self.terms(form)
            .fold(form.constant, |sum, (word, coefficient)| {
                sum + coefficient * value(word)
            })
    }

    /// Tell if the row at `index` runs before the given gate and addition.
    pub(super) fn ready(&self, index: usize, gate: usize, addition: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| row.before_gate <= gate && row.before_addition <= addition)
    }

    /// Set the output word of the row at `index` from the earlier bits.
    pub(super) fn assign(&self, index: usize, bits: &mut [bool]) {
        let row = &self.rows[index];
        let Some(output) = row.output else {
            return;
        };
        let read = |word: usize| {
            let start = self.words[word] as usize;
            let value = bits[start..start + WORD_BITS]
                .iter()
                .enumerate()
                .fold(0u128, |value, (i, &bit)| value | (u128::from(bit) << i));
            F128::from_bits(value)
        };
        let [a, b, c] = &row.forms;
        // The output word is the first term of `c`. Its slots are still zero.
        let value = self.evaluate(a, read) * self.evaluate(b, read) + self.evaluate(c, read);
        for (i, bit) in bits[output as usize..][..WORD_BITS].iter_mut().enumerate() {
            *bit = (value.bits() >> i) & 1 != 0;
        }
    }

    pub(super) fn absorb(&self, hash: &mut blake3::Hasher) {
        hash.update(b"bitz-gf-rows-v1");
        hash.update(&(self.rows.len() as u64).to_le_bytes());
        for row in &self.rows {
            for form in &row.forms {
                hash.update(&form.constant.to_bytes());
                hash.update(&(form.terms.len() as u64).to_le_bytes());
                for (word, coefficient) in self.terms(form) {
                    hash.update(&self.words[word].to_le_bytes());
                    hash.update(&coefficient.to_bytes());
                }
            }
            hash.update(&row.output.map_or(u64::MAX, u64::from).to_le_bytes());
            hash.update(&(row.before_gate as u64).to_le_bytes());
            hash.update(&(row.before_addition as u64).to_le_bytes());
        }
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.rows.shrink_to_fit();
        self.words.shrink_to_fit();
        self.term_words.shrink_to_fit();
        self.term_coefficients.shrink_to_fit();
    }
}

impl BinaryCircuit {
    /// Number of GF(2^128) product rows.
    pub fn gf_row_count(&self) -> usize {
        self.gf_rows.rows.len()
    }

    /// Number of bit gates with a product (AND gates).
    pub fn and_gate_count(&self) -> usize {
        self.products.len()
    }

    /// Number of word additions that the Pallas relation checks.
    pub fn word_addition_count(&self) -> usize {
        self.additions.len()
    }

    /// Tell if the evaluated bits satisfy each GF(2^128) product row.
    /// `bits` is the output of [`Self::evaluate`].
    pub fn gf_rows_satisfied(&self, bits: &[bool]) -> bool {
        let rows = &self.gf_rows;
        let read = |word: usize| {
            let start = rows.words[word] as usize;
            let value = bits[start..start + WORD_BITS]
                .iter()
                .enumerate()
                .fold(0u128, |value, (i, &bit)| value | (u128::from(bit) << i));
            F128::from_bits(value)
        };
        rows.rows.iter().all(|row| {
            let [a, b, c] = row.forms.each_ref().map(|form| rows.evaluate(form, read));
            a * b == c
        })
    }
}

impl BinaryCircuitBuilder {
    fn gf_owned(&self, owner: Option<&Owner>) -> Result<(), GfRowError> {
        match owner {
            Some(owner) if owner != &self.owner => Err(GfRowError::ForeignWire),
            _ => Ok(()),
        }
    }

    fn gf_allocate(&mut self) -> Result<GfWord, GfRowError> {
        let start = self.slot().map_err(|_| GfRowError::TooManySlots)?;
        for _ in 1..WORD_BITS {
            self.slot().map_err(|_| GfRowError::TooManySlots)?;
        }
        Ok(GfWord {
            start,
            owner: self.owner.clone(),
        })
    }

    fn gf_store(&mut self, form: &GfLinear, output: Option<u32>) -> Result<Form, GfRowError> {
        self.gf_owned(form.owner.as_ref())?;
        let rows = &mut self.circuit.gf_rows;
        let start = rows.term_words.len();
        // The output word is the first term of its form.
        let terms = output.map(|word| (word, 1)).into_iter();
        for (slot, coefficient) in terms.chain(form.normalized()) {
            let next = rows.words.len();
            let word = match self.gf_words.entry(slot) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let word = u32::try_from(next).map_err(|_| GfRowError::TooManyRows)?;
                    rows.words.push(slot);
                    *entry.insert(word)
                }
            };
            rows.term_words.push(word);
            rows.term_coefficients.push(F128::from_bits(coefficient));
        }
        let end = rows.term_words.len();
        let index = |x: usize| u32::try_from(x).map_err(|_| GfRowError::TooManyRows);
        Ok(Form {
            constant: F128::from_bits(form.constant),
            terms: index(start)?..index(end)?,
        })
    }

    fn gf_row(
        &mut self,
        a: &GfLinear,
        b: &GfLinear,
        c: &GfLinear,
        output: Option<u32>,
    ) -> Result<(), GfRowError> {
        // EXPERIMENT (prover memory): a builder with slots only checks
        // the owner of each form and counts the row.
        if self.slots_only.is_some() {
            for form in [a, b, c] {
                self.gf_owned(form.owner.as_ref())?;
            }
            if let Some(counts) = &mut self.slots_only {
                counts.gf_rows += 1;
            }
            return Ok(());
        }
        let forms = [
            self.gf_store(a, None)?,
            self.gf_store(b, None)?,
            self.gf_store(c, output)?,
        ];
        self.circuit.gf_rows.rows.push(Row {
            forms,
            output,
            before_gate: self.circuit.gates.len(),
            before_addition: self.circuit.additions.len(),
        });
        Ok(())
    }

    /// Number of GF(2^128) product rows so far.
    pub fn gf_row_count(&self) -> usize {
        self.counts().gf_rows()
    }

    /// Allocate a word of 128 input bits, supplied in slot order with the
    /// other inputs. Input bit `i` of the word is the coefficient of X^i.
    pub fn gf_input(&mut self) -> Result<GfWord, GfRowError> {
        let word = self.gf_allocate()?;
        // EXPERIMENT (prover memory): a builder with slots only counts
        // the input bits.
        match &mut self.slots_only {
            Some(counts) => counts.inputs += WORD_BITS,
            None => self
                .circuit
                .inputs
                .extend(word.start..word.start + WORD_BITS as u32),
        }
        Ok(word)
    }

    /// View 128 contiguous allocated slots as a word. Wire `i` is the
    /// coefficient of X^i. Constants and affine forms are not slots: give
    /// them slots with `assign` first.
    pub fn gf_word(&self, wires: &[BinaryWire]) -> Result<GfWord, GfRowError> {
        if wires.len() != WORD_BITS {
            return Err(GfRowError::WordWidth);
        }
        let slot = |wire: &BinaryWire| {
            self.validate(wire).map_err(|_| GfRowError::ForeignWire)?;
            self.wire_index(wire).map_err(|_| GfRowError::NotASlot)
        };
        let start = slot(&wires[0])?;
        for (offset, wire) in wires.iter().enumerate() {
            if slot(wire)? != start + offset {
                return Err(GfRowError::NotContiguous);
            }
        }
        Ok(GfWord {
            // A valid slot index fits `u32`.
            start: start as u32,
            owner: self.owner.clone(),
        })
    }

    /// The 128 wires of a word. Wire `i` is the coefficient of X^i.
    pub fn gf_bits(&self, word: &GfWord) -> Result<Vec<BinaryWire>, GfRowError> {
        self.gf_owned(Some(&word.owner))?;
        Ok((0..WORD_BITS as u32)
            .map(|i| self.wire(word.start + i))
            .collect())
    }

    /// Allocate the word `a * b + d` and add the row `a * b = word + d`.
    ///
    /// The product is in GF(2^128) = GF(2)\[X\] / (X^128 + X^7 + X^2 + X + 1),
    /// the field of `binary_field.rs`. Bit `i` of a word is the coefficient
    /// of X^i. The row costs 128 witness bits and no bit gate.
    pub fn gf_mul_add(
        &mut self,
        a: &GfLinear,
        b: &GfLinear,
        d: &GfLinear,
    ) -> Result<GfWord, GfRowError> {
        for form in [a, b, d] {
            self.gf_owned(form.owner.as_ref())?;
        }
        let word = self.gf_allocate()?;
        self.gf_row(a, b, d, Some(word.start))?;
        Ok(word)
    }

    /// Allocate the word `a * b` in GF(2^128). See [`Self::gf_mul_add`].
    pub fn gf_mul(&mut self, a: &GfLinear, b: &GfLinear) -> Result<GfWord, GfRowError> {
        self.gf_mul_add(a, b, &GfLinear::default())
    }

    /// Allocate a word that is equal to a linear form.
    ///
    /// Use it when bit gates or a cell binding need the bits of the form.
    /// A later product can use the form itself at no cost.
    pub fn gf_assign(&mut self, form: &GfLinear) -> Result<GfWord, GfRowError> {
        self.gf_mul_add(form, &GfLinear::constant(1), &GfLinear::default())
    }

    /// Add the row `a * b = c` in GF(2^128) on existing words. The row
    /// allocates no slot. The prover fails when the inputs do not satisfy it.
    pub fn gf_enforce(
        &mut self,
        a: &GfLinear,
        b: &GfLinear,
        c: &GfLinear,
    ) -> Result<(), GfRowError> {
        for form in [a, b, c] {
            self.gf_owned(form.owner.as_ref())?;
        }
        self.gf_row(a, b, c, None)
    }

    /// Add the linear relation `form = 0` between words, with public
    /// constant coefficients in GF(2^128). For `c = k1 * a + k2 * b + k3`,
    /// give the form `k1 * a + k2 * b + k3 + c`.
    pub fn gf_enforce_zero(&mut self, form: &GfLinear) -> Result<(), GfRowError> {
        self.gf_enforce(form, &GfLinear::constant(1), &GfLinear::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_bits(value: u128) -> impl Iterator<Item = bool> {
        (0..WORD_BITS).map(move |i| (value >> i) & 1 != 0)
    }

    fn read(bits: &[bool], word: &GfWord) -> u128 {
        bits[word.start as usize..][..WORD_BITS]
            .iter()
            .enumerate()
            .fold(0, |value, (i, &bit)| value | (u128::from(bit) << i))
    }

    #[test]
    fn rows_use_the_field_of_the_commitment() {
        // X^127 * X = X^128 = X^7 + X^2 + X + 1.
        assert_eq!(gf128_mul(1 << 127, 2), 0x87);
        assert_eq!(gf128_mul(3, 3), 5);
    }

    #[test]
    fn products_and_linear_forms_evaluate_in_construction_order() {
        let (x, y, k) = (
            0x0123_4567_89ab_cdef_1122_3344_5566_7788u128,
            0xfedc_ba98_7654_3210_8877_6655_4433_2211u128,
            0x9d,
        );
        let mut builder = BinaryCircuit::builder();
        let a = builder.gf_input().unwrap();
        let b = builder.gf_input().unwrap();
        let product = builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
        // A bit gate reads the product. A later row reads the gate output.
        let bits = builder.gf_bits(&product).unwrap();
        let masked: Vec<_> = bits
            .iter()
            .map(|bit| builder.and(bit, &bits[0]).unwrap())
            .collect();
        let masked = builder.gf_word(&masked).unwrap();
        let form = GfLinear::word(&masked)
            .plus_word(k, &a)
            .unwrap()
            .plus(&GfLinear::constant(7))
            .unwrap();
        let chained = builder
            .gf_mul_add(&form, &(&product).into(), &(&b).into())
            .unwrap();
        let copy = builder.gf_assign(&form).unwrap();
        let circuit = builder.build();
        assert_eq!(circuit.gf_row_count(), 3);
        assert_eq!(circuit.bit_count(), 6 * WORD_BITS);

        let inputs: Vec<_> = word_bits(x).chain(word_bits(y)).collect();
        let bits = circuit.evaluate(&inputs).unwrap();
        let xy = gf128_mul(x, y);
        assert_eq!(read(&bits, &product), xy);
        let masked_value = if xy & 1 != 0 { xy } else { 0 };
        let form_value = masked_value ^ gf128_mul(k, x) ^ 7;
        assert_eq!(read(&bits, &masked), masked_value);
        assert_eq!(read(&bits, &chained), gf128_mul(form_value, xy) ^ y);
        assert_eq!(read(&bits, &copy), form_value);
    }

    /// A word addition between two rows: the rows and the addition have
    /// the same gate index, so only the creation order schedules them.
    #[test]
    fn rows_and_word_additions_evaluate_in_construction_order() {
        const HALF: usize = 64;
        let (x, y, z) = (
            0x0123_4567_89ab_cdef_1122_3344_5566_7788u128,
            0xfedc_ba98_7654_3210_8877_6655_4433_2211u128,
            0x0f0f_1234_5678_9abcu64,
        );
        let mut builder = BinaryCircuit::builder();
        let a = builder.gf_input().unwrap();
        let b = builder.gf_input().unwrap();
        let addend: [BinaryWire; HALF] = std::array::from_fn(|_| builder.input().unwrap());
        let product = builder.gf_mul(&(&a).into(), &(&b).into()).unwrap();
        let low: [BinaryWire; HALF] = builder.gf_bits(&product).unwrap()[..HALF]
            .to_vec()
            .try_into()
            .unwrap();
        // The sum has 64 bits and one carry bit. Then 63 input bits fill the word.
        let sum = builder.add_words(&[&low, &addend]).unwrap();
        let first = builder.wire_index(&sum[0]).unwrap() as u32;
        let mut wires: Vec<_> = (0..=HALF as u32).map(|i| builder.wire(first + i)).collect();
        wires.extend((0..HALF - 1).map(|_| builder.input().unwrap()));
        let word = builder.gf_word(&wires).unwrap();
        let last = builder.gf_mul(&(&word).into(), &(&b).into()).unwrap();
        let circuit = builder.build();
        assert!(circuit.gates.is_empty());

        let inputs: Vec<_> = word_bits(x)
            .chain(word_bits(y))
            .chain(word_bits(u128::from(z)).take(HALF))
            .chain([false; HALF - 1])
            .collect();
        let bits = circuit.evaluate(&inputs).unwrap();
        let xy = gf128_mul(x, y);
        // The low 65 bits of the word are the sum with its carry.
        let sum_value = u128::from(xy as u64) + u128::from(z);
        assert_eq!(read(&bits, &word), sum_value);
        assert_eq!(read(&bits, &last), gf128_mul(sum_value, y));
    }

    #[test]
    fn words_are_checked_and_forms_join_their_terms() {
        let mut builder = BinaryCircuit::builder();
        let a = builder.gf_input().unwrap();
        let bits = builder.gf_bits(&a).unwrap();
        assert_eq!(builder.gf_word(&bits).unwrap().start, a.start);
        assert_eq!(builder.gf_word(&bits[1..]), Err(GfRowError::WordWidth));
        let mut swapped = bits.clone();
        swapped.swap(3, 4);
        assert_eq!(builder.gf_word(&swapped), Err(GfRowError::NotContiguous));
        let mut affine = bits.clone();
        affine[5] = builder.xor(&bits[5], &bits[6]).unwrap();
        assert_eq!(builder.gf_word(&affine), Err(GfRowError::NotASlot));

        let mut other = BinaryCircuit::builder();
        let foreign = other.gf_input().unwrap();
        let foreign_bits = other.gf_bits(&foreign).unwrap();
        assert_eq!(builder.gf_word(&foreign_bits), Err(GfRowError::ForeignWire));
        assert!(builder.gf_bits(&foreign).is_err());
        assert!(builder.gf_mul(&(&a).into(), &(&foreign).into()).is_err());
        assert!(GfLinear::word(&a).plus(&GfLinear::word(&foreign)).is_err());
        assert_eq!(builder.bit_count(), WORD_BITS);
        assert_eq!(builder.circuit.gf_rows.rows.len(), 0);

        // 2 * a + 3 * a = a. The sum a + a has no term.
        let form = GfLinear::word(&a).scale(2).plus_word(3, &a).unwrap();
        assert_eq!(form.normalized(), [(a.start, 1)]);
        let zero = GfLinear::word(&a).plus_word(1, &a).unwrap();
        assert!(zero.normalized().is_empty());
        builder.gf_enforce_zero(&zero).unwrap();
        assert_eq!(builder.circuit.gf_rows.words.len(), 0);
    }

    impl PartialEq for GfWord {
        fn eq(&self, other: &Self) -> bool {
            self.start == other.start && self.owner == other.owner
        }
    }

    #[test]
    fn the_digest_binds_the_rows() {
        let digest = |circuit: &BinaryCircuit| {
            let mut hash = blake3::Hasher::new();
            circuit.absorb(&mut hash);
            hash.finalize()
        };
        let build = |constant: u128, rows: bool| {
            let mut builder = BinaryCircuit::builder();
            let a = builder.gf_input().unwrap();
            let b = builder.gf_input().unwrap();
            let c = builder.gf_input().unwrap();
            if rows {
                let c = GfLinear::word(&c)
                    .plus(&GfLinear::constant(constant))
                    .unwrap();
                builder.gf_enforce(&(&a).into(), &(&b).into(), &c).unwrap();
            }
            builder.build()
        };
        assert_ne!(digest(&build(0, false)), digest(&build(0, true)));
        assert_ne!(digest(&build(0, true)), digest(&build(1, true)));
    }
}
