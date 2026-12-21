//! The Pallas side of the verifier core and the lift.
//!
//! - The Pallas checks of `Key::pallas_core` (`proof/deferred.rs`): the
//!   public inputs at the batch point, the product sumcheck, the bit
//!   sumcheck and its end check. The arithmetic is in the Pallas relation
//!   of the outer circuit. Each value is a cell bound to bit wires.
//! - The lift (`Key::opening` in `proof.rs`, `Lift::verify` and
//!   `Lift::weight` in `pcs/deferred.rs`): the row weights and their
//!   digits, the bounds of the fold sums, the recomposition, the row
//!   images and the weight of the lift at the ring-switch point.

use ff::{Field, FromUniformBytes, PrimeField};
use halo2_proofs::plonk::bitz::{recursion_api::KeyLayout, BinaryWire};
use pasta_curves::pallas::Base as Fp;
use recursion::GadgetError;

use crate::{
    core::{Core, PallasRound, FOLDS},
    dual::{bit, Bytes, Gf, RowWeight, V},
    lift, map,
    outer::{Product, Pv},
};

/// The bits of a digit of a row weight (`OPENING_RADIX` is `2^86`).
const DIGIT_BITS: usize = 86;

/// The claim on the Pallas matrix work that the core leaves open
/// (`PallasClaim` in `proof/deferred.rs`), for a key without lookups.
pub struct PallasClaim {
    pub tau: Vec<Pv>,
    pub products: Vec<Pv>,
    pub eta: Pv,
    pub bits: Vec<Pv>,
    /// The batched constants of the equations, as the proof claims them.
    pub constant: Pv,
    /// The value of the bit weights at the point, as the proof claims it.
    pub weight: Pv,
}

/// The canonical form of the Pallas modulus, the lowest byte first.
fn modulus() -> [u8; 32] {
    let mut modulus = (-Fp::ONE).to_repr();
    modulus[0] += 1;
    modulus
}

/// The integer of bits `range` of a byte string, as a field element.
fn integer(bytes: &[u8], range: std::ops::Range<usize>) -> Fp {
    range.rev().fold(Fp::ZERO, |value, i| {
        value.double() + Fp::from(u64::from(bytes[i / 8] >> (i % 8) & 1))
    })
}

/// The bits of a row weight of the lift: the wires and their native
/// value, the lowest byte first.
pub struct RowBits {
    pub wires: Vec<BinaryWire>,
    pub repr: [u8; 32],
}

/// The AND of two wires. A constant operand costs no gate.
fn and(v: &mut V, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, GadgetError> {
    match (a.constant_value(), b.constant_value()) {
        (Some(false), _) | (_, Some(false)) => Ok(BinaryWire::constant(false)),
        (Some(true), _) => Ok(b.clone()),
        (_, Some(true)) => Ok(a.clone()),
        _ => bit(v.circuit.builder.and(a, b)),
    }
}

/// Require the integer of 255 bit wires, the lowest bit first, to be
/// below the Pallas modulus. `holds` is the native result.
///
/// `less` tells if the bits so far are below the same bits of the
/// modulus. At a modulus bit one: `less = not x or less`. At a modulus
/// bit zero: `less = not x and less`. One AND gate for each bit.
pub fn check_canonical(
    v: &mut V,
    label: &str,
    wires: &[BinaryWire],
    holds: bool,
) -> Result<(), GadgetError> {
    if wires.len() != Fp::NUM_BITS as usize {
        return Err(GadgetError::Length);
    }
    let modulus = modulus();
    let one = BinaryWire::constant(true);
    let mut less = BinaryWire::constant(false);
    for (i, x) in wires.iter().enumerate() {
        less = if modulus[i / 8] >> (i % 8) & 1 == 1 {
            let not_less = bit(v.circuit.builder.xor(&less, &one))?;
            let product = and(v, x, &not_less)?;
            bit(v.circuit.builder.xor(&product, &one))?
        } else {
            let not_x = bit(v.circuit.builder.xor(x, &one))?;
            and(v, &not_x, &less)?
        };
    }
    let failed = bit(v.circuit.builder.xor(&less, &one))?;
    v.check_zero(label, &[failed], holds);
    Ok(())
}

impl V {
    /// The field element of 32 bytes in canonical form: bit 255 is zero
    /// and the other 255 bits are an integer below the modulus.
    ///
    /// Two cells hold the low 128 bits and the next 127 bits. The value
    /// is `low + 2^128 high`. A comparison on the bit wires checks that
    /// the integer is below the modulus.
    pub fn field(&mut self, bytes: &Bytes, label: &str) -> Result<Pv, GadgetError> {
        if bytes.len() != 32 {
            return Err(GadgetError::Length);
        }
        self.check_zero(label, &bytes.wires[255..], bytes.value[31] >> 7 == 0);
        let mut repr = [0u8; 32];
        repr.copy_from_slice(&bytes.value);
        repr[31] &= 0x7f;
        let canonical = bool::from(Fp::from_repr(repr).is_some());
        check_canonical(self, label, &bytes.wires[..255], canonical)?;
        let outer = std::mem::replace(&mut self.source, "field elements of the proof");
        let low = self.bound(&bytes.wires[..128], integer(&bytes.value, 0..128))?;
        let high = self.bound(&bytes.wires[128..255], integer(&bytes.value, 128..255))?;
        self.source = outer;
        let shift = Fp::from(2).pow([128]);
        Ok(self
            .pallas
            .define(&[], &[(Fp::ONE, low), (shift, high)], Fp::ZERO))
    }

    /// A challenge of the Pallas side: 64 bytes, reduced modulo the field
    /// (`sample` in `proof/sumcheck.rs`). Three cells of 171, 171 and 170
    /// bits, joined by one linear row.
    pub fn challenge(&mut self, bytes: &Bytes) -> Result<Pv, GadgetError> {
        if bytes.len() != 64 {
            return Err(GadgetError::Length);
        }
        let shift = Fp::from(2).pow([171]);
        let outer = std::mem::replace(&mut self.source, "challenges of 64 bytes");
        let low = self.bound(&bytes.wires[..171], integer(&bytes.value, 0..171))?;
        let middle = self.bound(&bytes.wires[171..342], integer(&bytes.value, 171..342))?;
        let high = self.bound(&bytes.wires[342..], integer(&bytes.value, 342..512))?;
        self.source = outer;
        let value = self.pallas.define(
            &[],
            &[(Fp::ONE, low), (shift, middle), (shift.square(), high)],
            Fp::ZERO,
        );
        let mut wide = [0u8; 64];
        wide.copy_from_slice(&bytes.value);
        debug_assert_eq!(value.value, Fp::from_uniform_bytes(&wide));
        Ok(value)
    }

    /// The bits of the canonical form of `left * right`, as new input
    /// wires. Three cells hold the digits of 86, 86 and 83 bits, and one
    /// row checks `left * right = sum of the digits with their radix`.
    /// The product itself has no cell.
    ///
    /// The row check alone does not fix the bits: it holds for more than
    /// one integer of 255 bits with the same residue. The circuit must
    /// leave one integer for each row. The digits give the row images of
    /// the lift, no transcript holds them, and the weight of the lift at
    /// the ring-switch point must be a function of the proof bytes. So
    /// each form of `RowWeight` makes the bits unique.
    ///
    /// - `Canonical`: 255 wires and a comparison with the modulus.
    /// - `Short`: 254 wires. The last digit has 82 bits.
    pub fn product_bits(&mut self, left: Pv, right: Pv) -> Result<RowBits, GadgetError> {
        let mut repr = (left.value * right.value).to_repr();
        let form = self.options.row_weight;
        let width = match form {
            RowWeight::Short => 254,
            RowWeight::Canonical => 255,
        };
        if form == RowWeight::Short && repr[31] >> 6 & 1 == 1 {
            // The wires hold the low 254 bits. The row below then fails.
            self.failures.push("row weight is below 2^254".into());
            repr[31] &= 0x3f;
        }
        self.auxiliary.push((
            "bits of a row weight".into(),
            self.circuit.inputs.len(),
            width,
        ));
        let mut wires = Vec::with_capacity(width);
        for i in 0..width {
            wires.push(self.circuit.input_bit(repr[i / 8] >> (i % 8) & 1 == 1)?);
        }
        if form == RowWeight::Canonical {
            check_canonical(self, "row weight is canonical", &wires, true)?;
        }
        let mut digits = Vec::with_capacity(FOLDS);
        let outer = std::mem::replace(&mut self.source, "digits of the row weights");
        for fold in 0..FOLDS {
            let start = fold * DIGIT_BITS;
            let end = (start + DIGIT_BITS).min(width);
            let cell = self.bound(&wires[start..end], integer(repr.as_ref(), start..end))?;
            digits.push((-Fp::from(2).pow([start as u64]), cell));
        }
        self.source = outer;
        self.pallas
            .constrain(&[Product::of(left, right)], &digits, Fp::ZERO);
        Ok(RowBits { wires, repr })
    }

    /// Require two cells to be equal.
    pub fn p_equal(&mut self, label: &str, x: Pv, y: Pv) {
        if x.value != y.value {
            self.failures.push(label.into());
        }
        match self.condition.as_ref().map(|condition| condition.cell) {
            // condition * x - condition * y = 0
            Some(on) => self.pallas.constrain(
                &[
                    Product::of(on, x),
                    Product {
                        scale: -Fp::ONE,
                        ..Product::of(on, y)
                    },
                ],
                &[],
                Fp::ZERO,
            ),
            None => self.pallas.equal(x, y),
        }
    }

    /// Require a cell to be zero.
    pub fn p_zero(&mut self, label: &str, x: Pv) {
        if x.value != Fp::ZERO {
            self.failures.push(label.into());
        }
        match self.condition.as_ref().map(|condition| condition.cell) {
            Some(on) => self.pallas.constrain(&[Product::of(on, x)], &[], Fp::ZERO),
            None => self.pallas.constrain(&[], &[(Fp::ONE, x)], Fp::ZERO),
        }
    }

    /// Require `x * y = z`.
    pub fn p_check_mul(&mut self, label: &str, x: Pv, y: Pv, z: Pv) {
        if x.value * y.value != z.value {
            self.failures.push(label.into());
        }
        match self.condition.is_some() {
            true => {
                let product = self.pallas.mul(x, y);
                self.p_equal_silent(product, z);
            }
            false => self.pallas.check_mul(x, y, z),
        }
    }

    /// `p_equal` without a native comparison.
    fn p_equal_silent(&mut self, x: Pv, y: Pv) {
        let failures = self.failures.len();
        self.p_equal("", x, y);
        self.failures.truncate(failures);
    }
}

/// The values `eq(point, i)` over the Pallas field, in the order of
/// `eq_table` in `proof/sumcheck.rs`. Each entry is a product: the low
/// half is `entry * (1 - at)`, so no entry is a difference of two cells.
fn eq_table(v: &mut V, point: &[Pv]) -> Vec<Pv> {
    let mut table: Vec<Pv> = Vec::with_capacity(1 << point.len());
    for (i, &at) in point.iter().enumerate() {
        if i == 0 {
            let low = v.pallas.define(&[], &[(-Fp::ONE, at)], Fp::ONE);
            table = vec![low, at];
            continue;
        }
        let half = table.len();
        for j in 0..half {
            let high = v.pallas.mul(table[j], at);
            table[j] = v
                .pallas
                .define(&[Product::of_complement(table[j], at)], &[], Fp::ZERO);
            table.push(high);
        }
    }
    if table.is_empty() {
        table.push(v.pallas.constant(Fp::ONE));
    }
    table
}

/// `eq(point, index)` for each index of a list (`eq_index` in
/// `proof/deferred.rs`). The factors are multiplied from the highest
/// coordinate down, so two indices share the product of their common
/// high bits.
fn eq_indices(v: &mut V, point: &[Pv], indices: &[usize]) -> Vec<Pv> {
    let mut known: std::collections::HashMap<(usize, usize), Pv> = std::collections::HashMap::new();
    let mut weights = Vec::with_capacity(indices.len());
    for &index in indices {
        let mut all: Option<Pv> = None;
        for i in (0..point.len()).rev() {
            let at = point[i];
            let set = index >> i & 1 == 1;
            let key = (i, index >> i);
            all = Some(match known.get(&key).filter(|_| v.options.shared_weights) {
                Some(&cell) => cell,
                None => {
                    let cell = match (all, set) {
                        (None, true) => at,
                        (None, false) => v.pallas.define(&[], &[(-Fp::ONE, at)], Fp::ONE),
                        (Some(all), true) => v.pallas.mul(all, at),
                        (Some(all), false) => {
                            v.pallas
                                .define(&[Product::of_complement(all, at)], &[], Fp::ZERO)
                        }
                    };
                    known.insert(key, cell);
                    cell
                }
            });
        }
        weights.push(all.unwrap_or_else(|| v.pallas.constant(Fp::ONE)));
    }
    weights
}

/// The rounds of `replay` over the Pallas field:
/// `claim = c0 + x * (claim - 2 c0 + c2 * (x - 1))`. Two rows for each round.
fn replay(
    v: &mut V,
    rounds: &[PallasRound],
    mut claim: Pv,
    label: &str,
) -> Result<(Pv, Vec<Pv>), GadgetError> {
    let mut point = Vec::with_capacity(rounds.len());
    for round in rounds {
        let c0 = v.field(&round.coefficients[0], label)?;
        let c2 = v.field(&round.coefficients[1], label)?;
        let x = v.challenge(&round.challenge)?;
        let shifted = Product {
            right_shift: -Fp::ONE,
            ..Product::of(c2, x)
        };
        let inner = v.pallas.define(
            &[shifted],
            &[(Fp::ONE, claim), (-Fp::from(2), c0)],
            Fp::ZERO,
        );
        claim = v
            .pallas
            .define(&[Product::of(x, inner)], &[(Fp::ONE, c0)], Fp::ZERO);
        point.push(x);
    }
    Ok((claim, point))
}

/// The sum of two integers of bit wires, the lowest bit first. The result
/// has one bit more than the longer input. One AND gate for each bit.
fn add_integers(
    v: &mut V,
    a: &[BinaryWire],
    b: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    let len = a.len().max(b.len());
    let zero = BinaryWire::default();
    let mut carry = BinaryWire::default();
    let mut sum = Vec::with_capacity(len + 1);
    let builder = &mut v.circuit.builder;
    for i in 0..len {
        let x = a.get(i).unwrap_or(&zero);
        let y = b.get(i).unwrap_or(&zero);
        let xy = bit(builder.xor(x, y))?;
        let digit = bit(builder.xor(&xy, &carry))?;
        sum.push(bit(builder.derive(digit))?);
        // The next carry is the majority: carry + (x + carry)(y + carry).
        let left = bit(builder.xor(x, &carry))?;
        let right = bit(builder.xor(y, &carry))?;
        let product = bit(builder.and(&left, &right))?;
        let next = bit(builder.xor(&carry, &product))?;
        carry = bit(builder.derive(next))?;
    }
    sum.push(carry);
    Ok(sum)
}

/// Require `value <= bound` for two integers of bit wires. The borrow of
/// `bound - value` is zero. One AND gate for each bit.
fn check_at_most(
    v: &mut V,
    label: &str,
    value: &[BinaryWire],
    bound: &[BinaryWire],
    holds: bool,
) -> Result<(), GadgetError> {
    let len = value.len().max(bound.len());
    let zero = BinaryWire::default();
    let one = BinaryWire::constant(true);
    let mut borrow = BinaryWire::default();
    let builder = &mut v.circuit.builder;
    for i in 0..len {
        let x = bound.get(i).unwrap_or(&zero);
        let y = value.get(i).unwrap_or(&zero);
        // The next borrow is the majority of (not x, y, borrow).
        let not_x = bit(builder.xor(x, &one))?;
        let left = bit(builder.xor(&not_x, &borrow))?;
        let right = bit(builder.xor(y, &borrow))?;
        let product = bit(builder.and(&left, &right))?;
        let next = bit(builder.xor(&borrow, &product))?;
        borrow = bit(builder.derive(next))?;
    }
    v.check_zero(label, &[borrow], holds);
    Ok(())
}

/// The result of the Pallas side and of the lift.
pub struct Outcome {
    pub claim: PallasClaim,
    /// The value of the open gate claim: the bit weight of the proof plus
    /// the weight of the lift at the ring-switch point.
    pub gate_value: Gf,
}

/// Check the Pallas side of the core and the lift. `instance` holds the
/// cells of the public inputs of the inner statement.
pub fn verify(
    v: &mut V,
    layout: &KeyLayout,
    core: &Core,
    instance: &[Vec<Pv>],
) -> Result<Outcome, GadgetError> {
    let trace = &core.pallas;
    let claimed = trace.claimed.as_ref().ok_or(GadgetError::Shape)?;
    // The steps of `pallas_core`.
    let mut tau = Vec::with_capacity(trace.tau.len());
    for bytes in &trace.tau {
        tau.push(v.challenge(bytes)?);
    }
    let equations: Vec<usize> = layout.public.iter().map(|public| public.0).collect();
    let weights = eq_indices(v, &tau, &equations);
    let mut terms = Vec::with_capacity(weights.len());
    for (&(_, column, row), weight) in layout.public.iter().zip(weights) {
        let cell = *instance
            .get(column)
            .and_then(|cells| cells.get(row))
            .ok_or(GadgetError::Shape)?;
        terms.push(Product::of(weight, cell));
    }
    let public = v.pallas.sum(&terms);
    let constant = v.field(&claimed[0], "pallas constant is canonical")?;
    let weight = v.field(&claimed[1], "pallas weight is canonical")?;
    let linear = v.field(&trace.linear, "pallas linear is canonical")?;
    // initial = -(constant - public) - linear
    let initial = v.pallas.define(
        &[],
        &[(Fp::ONE, public), (-Fp::ONE, constant), (-Fp::ONE, linear)],
        Fp::ZERO,
    );
    let (claim, products) = replay(v, &trace.product_rounds, initial, "pallas product round")?;
    let values = [
        v.field(&trace.product_values[0], "pallas product value")?,
        v.field(&trace.product_values[1], "pallas product value")?,
    ];
    v.p_check_mul("pallas product end", values[0], values[1], claim);
    if layout.products == 0 {
        v.p_zero("pallas no product", values[0]);
        v.p_zero("pallas no product", values[1]);
    }
    let eta = v.challenge(&trace.eta)?;
    // claim = linear + eta * (values[0] + eta * values[1])
    let inner = v.pallas.define(
        &[Product::of(eta, values[1])],
        &[(Fp::ONE, values[0])],
        Fp::ZERO,
    );
    let claim = v
        .pallas
        .define(&[Product::of(eta, inner)], &[(Fp::ONE, linear)], Fp::ZERO);
    let (claim, bits) = replay(v, &trace.bit_rounds, claim, "pallas bit round")?;
    let evaluation = v.field(&trace.evaluation, "witness evaluation is canonical")?;
    v.p_check_mul("pallas bit sumcheck end", weight, evaluation, claim);
    v.part("pallas core");

    // The row weights and the column weights of the lift (`Key::opening`).
    let (rows_log, columns_log) = map::lift_grid(layout);
    if bits.len() < rows_log + columns_log {
        return Err(GadgetError::Shape);
    }
    let (r, rest) = bits.split_at(rows_log);
    let (c, outside) = rest.split_at(columns_log);
    // A row weight is the product of one entry of each of two half
    // tables. The three digits of the product are cells (`digits` in
    // `pcs.rs`). The weight itself has no cell.
    let half = rows_log / 2;
    let low_rows = eq_table(v, &r[..half]);
    let high_rows = eq_table(v, &r[half..]);
    let mut digits: Vec<Vec<(Vec<BinaryWire>, u128)>> = vec![Vec::new(); FOLDS];
    for row in 0..1usize << rows_log {
        let left = low_rows[row & ((1 << half) - 1)];
        let right = high_rows[row >> half];
        let RowBits { wires, repr } = v.product_bits(left, right)?;
        for (fold, digit) in digits.iter_mut().enumerate() {
            let start = fold * DIGIT_BITS;
            let end = (start + DIGIT_BITS).min(wires.len());
            let value = (start..end).fold(0u128, |value, i| {
                value | (u128::from(repr[i / 8] >> (i % 8) & 1) << (i - start))
            });
            digit.push((wires[start..end].to_vec(), value));
        }
    }
    // A column weight is the product of one entry of each of two half
    // tables. The high table holds the factor of the other coordinates.
    let column_half = columns_log / 2;
    let low_columns = eq_table(v, &c[..column_half]);
    let mut high_columns = eq_table(v, &c[column_half..]);
    if let Some((&first, others)) = outside.split_first() {
        let mut zero = v.pallas.define(&[], &[(-Fp::ONE, first)], Fp::ONE);
        for &at in others {
            zero = v
                .pallas
                .define(&[Product::of_complement(zero, at)], &[], Fp::ZERO);
        }
        for weight in &mut high_columns {
            *weight = v.pallas.mul(*weight, zero);
        }
    }
    v.part("pallas lift");

    // The bound of each fold sum: the sum of the digits of all rows. The
    // binary side checks that the bits above `sum_bits` are zero.
    //
    // EXPERIMENT (trim checks): without `sum_bounds` the circuit has no
    // comparison. A digit has at most 86 bits, so the true sum of a
    // column is below `2^sum_bits`. The sent sum is below `2^sum_bits`
    // too. The GKR proves that the two are equal modulo `2^128 - 1`, the
    // order of the generator. With `sum_bits <= 127` both are below the
    // order, so they are equal.
    let sum_bits = map::fold_sum_bits(layout);
    if !v.options.sum_bounds && sum_bits > 127 {
        return Err(GadgetError::LiftRows);
    }
    let low_bits = |sum: &Bytes| {
        let value = u128::from_le_bytes(sum.value[..].try_into().expect("16 bytes"));
        value & (u128::MAX >> (128 - sum_bits))
    };
    let compared = if v.options.sum_bounds {
        digits.as_slice()
    } else {
        &[]
    };
    for (digit, sums) in compared.iter().zip(&core.lift.sums) {
        let mut level: Vec<Vec<BinaryWire>> =
            digit.iter().map(|(wires, _)| wires.clone()).collect();
        while level.len() > 1 {
            let mut next = Vec::with_capacity(level.len().div_ceil(2));
            for pair in level.chunks(2) {
                next.push(match pair {
                    [a, b] => add_integers(v, a, b)?,
                    _ => pair[0].clone(),
                });
            }
            level = next;
        }
        let bound = level.pop().ok_or(GadgetError::Shape)?;
        let bound_value: u128 = digit.iter().map(|(_, value)| *value).sum();
        for sum in sums {
            check_at_most(
                v,
                "fold sum bound",
                &sum.wires[..sum_bits],
                &bound,
                low_bits(sum) <= bound_value,
            )?;
        }
    }
    v.part("lift bounds");

    // The recomposition of the fold sums (`Lift::verify`): the sum over
    // the columns of `weight * (sum_0 + radix sum_1 + radix^2 sum_2)`.
    let radix = Fp::from_u128(1 << DIGIT_BITS);
    let mut joined = Vec::with_capacity(1 << columns_log);
    v.source = "fold sums";
    for column in 0..1usize << columns_log {
        let mut terms = Vec::with_capacity(FOLDS);
        for (fold, sums) in core.lift.sums.iter().enumerate() {
            let sum = sums.get(column).ok_or(GadgetError::Shape)?;
            let cell = v.bound(&sum.wires[..sum_bits], Fp::from_u128(low_bits(sum)))?;
            terms.push((radix.pow([fold as u64]), cell));
        }
        joined.push(v.pallas.define(&[], &terms, Fp::ZERO));
    }
    v.source = "other";
    let mut outer = Vec::with_capacity(low_columns.len());
    for (i, &low) in low_columns.iter().enumerate() {
        let products: Vec<Product> = high_columns
            .iter()
            .enumerate()
            .map(|(j, &high)| Product::of(high, joined[i | j << column_half]))
            .collect();
        let inner = v.pallas.sum(&products);
        outer.push(Product::of(low, inner));
    }
    let recomposed = v.pallas.sum(&outer);
    v.p_equal("lift recomposition", recomposed, evaluation);
    v.part("pallas lift");

    // The row images `g^digit` (`row_images`).
    let mut images: Vec<Vec<Gf>> = Vec::with_capacity(FOLDS);
    for digit in &digits {
        let mut fold = Vec::with_capacity(digit.len());
        for (wires, value) in digit {
            fold.push(lift::power(v, wires, *value)?);
        }
        images.push(fold);
    }
    v.part("lift images");

    // The weight of the lift at the ring-switch point (`Lift::weight`).
    let (column_point, rest) = core.lift.point.split_at(columns_log);
    let (fold_point, row_point) = rest.split_at(2);
    let (low, high) = core.gates.point.split_at(rows_log);
    let mut pairs = vec![v.constant(1)];
    for (a, b) in row_point.iter().zip(low) {
        let one = v.mul(a, b)?;
        let sum = v.add(a, b)?;
        let sum = v.add(&sum, &one)?;
        let zero = v.plus_one(&sum)?;
        for i in 0..pairs.len() {
            let set = v.mul(&pairs[i], &one)?;
            pairs[i] = v.mul(&pairs[i], &zero)?;
            pairs.push(set);
        }
    }
    let alphas = v.eq_table(fold_point)?;
    let mut row_sum = v.constant(0);
    for (values, alpha) in images.iter().zip(&alphas) {
        let mut all = v.constant(0);
        for (pair, value) in pairs.iter().zip(values) {
            let shifted = v.plus_one(value)?;
            let term = v.mul(pair, &shifted)?;
            all = v.add(&all, &term)?;
        }
        let term = v.mul(alpha, &all)?;
        row_sum = v.add(&row_sum, &term)?;
    }
    let column_weights = v.eq_table(column_point)?;
    let column_sum = match &layout.sparse {
        Some(sparse) => {
            let mut sum = v.constant(0);
            for (&block, weight) in sparse.blocks.iter().zip(&column_weights) {
                let mut at = weight.clone();
                for (i, x) in high.iter().enumerate() {
                    let factor = if block >> i & 1 == 1 {
                        x.clone()
                    } else {
                        v.plus_one(x)?
                    };
                    at = v.mul(&at, &factor)?;
                }
                sum = v.add(&sum, &at)?;
            }
            sum
        }
        None => {
            if high.len() != column_point.len() {
                return Err(GadgetError::Shape);
            }
            let mut all = v.constant(1);
            for (a, b) in column_point.iter().zip(high) {
                let sum = v.add(a, b)?;
                let factor = v.plus_one(&sum)?;
                all = v.mul(&all, &factor)?;
            }
            all
        }
    };
    let lift_weight = v.mul(&row_sum, &column_sum)?;
    let gate_value = v.add(&core.gates.weight, &lift_weight)?;
    v.part("lift weight");

    Ok(Outcome {
        claim: PallasClaim {
            tau,
            products,
            eta,
            bits,
            constant,
            weight,
        },
        gate_value,
    })
}
