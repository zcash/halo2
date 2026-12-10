//! Shared add, rotate, and XOR operations for binary hash gadgets.

use core::array;

use halo2_proofs::plonk::bitz::{BinaryCircuitBuilder, BinaryWire, TanukiWordBuilder};

pub(crate) type Word<const N: usize> = [BinaryWire; N];

pub(crate) fn constant_word<const N: usize>(value: u64) -> Word<N> {
    array::from_fn(|bit| BinaryWire::constant(value >> bit & 1 != 0))
}

pub(crate) fn try_word<const N: usize>(
    mut bit: impl FnMut(usize) -> Result<BinaryWire, &'static str>,
) -> Result<Word<N>, &'static str> {
    let mut word = array::from_fn(|_| BinaryWire::default());
    for (i, output) in word.iter_mut().enumerate() {
        *output = bit(i)?;
    }
    Ok(word)
}

pub(crate) trait Arx<const N: usize> {
    fn add_words(
        &mut self,
        a: &Word<N>,
        b: &Word<N>,
        c: Option<&Word<N>>,
    ) -> Result<Word<N>, &'static str>;

    fn xor_bit(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str>;

    fn xor_for_addition(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str> {
        self.xor_bit(a, b)
    }

    fn commit_bit(&mut self, bit: BinaryWire) -> Result<BinaryWire, &'static str>;

    fn xor_rotated_right(
        &mut self,
        a: &Word<N>,
        b: &Word<N>,
        amount: usize,
        before_addition: bool,
    ) -> Result<Word<N>, &'static str> {
        try_word(|i| {
            let source = (i + amount) % N;
            if before_addition {
                self.xor_for_addition(&a[source], &b[source])
            } else {
                self.xor_bit(&a[source], &b[source])
            }
        })
    }

    fn commit_word(&mut self, mut word: Word<N>) -> Result<Word<N>, &'static str> {
        for bit in &mut word {
            *bit = self.commit_bit(core::mem::take(bit))?;
        }
        Ok(word)
    }
}

impl<const N: usize> Arx<N> for BinaryCircuitBuilder {
    fn add_words(
        &mut self,
        a: &Word<N>,
        b: &Word<N>,
        c: Option<&Word<N>>,
    ) -> Result<Word<N>, &'static str> {
        match c {
            Some(c) => add_three(self, a, b, c),
            None => add(self, a, b),
        }
    }

    fn xor_bit(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str> {
        a.clone().xor(b)
    }

    fn commit_bit(&mut self, bit: BinaryWire) -> Result<BinaryWire, &'static str> {
        self.assign(bit, None)
    }
}

impl<const N: usize> Arx<N> for TanukiWordBuilder {
    fn add_words(
        &mut self,
        a: &Word<N>,
        b: &Word<N>,
        c: Option<&Word<N>>,
    ) -> Result<Word<N>, &'static str> {
        self.add(a, b, c)
    }

    fn xor_bit(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str> {
        self.xor(a, b)
    }

    fn xor_for_addition(&mut self, a: &BinaryWire, b: &BinaryWire) -> Result<BinaryWire, &'static str> {
        TanukiWordBuilder::xor_for_addition(self, a, b)
    }

    fn commit_bit(&mut self, bit: BinaryWire) -> Result<BinaryWire, &'static str> {
        self.assign(&bit)
    }
}

fn is_zero<const N: usize>(word: &Word<N>) -> bool {
    word.iter().all(|bit| bit.constant_value() == Some(false))
}

fn carry(
    circuit: &mut BinaryCircuitBuilder,
    a: &BinaryWire,
    b: &BinaryWire,
    c: &BinaryWire,
) -> Result<BinaryWire, &'static str> {
    if circuit.folds_constants() {
        let fixed = |x, y, remaining: &BinaryWire| {
            if x == y {
                BinaryWire::constant(x)
            } else {
                remaining.clone()
            }
        };
        match (a.constant_value(), b.constant_value(), c.constant_value()) {
            (Some(x), Some(y), _) => return Ok(fixed(x, y, c)),
            (Some(x), _, Some(y)) => return Ok(fixed(x, y, b)),
            (_, Some(x), Some(y)) => return Ok(fixed(x, y, a)),
            _ => {}
        }
    }
    // In characteristic two, (a+b)(a+c)+a is the majority bit ab+ac+bc.
    circuit.assign(a.clone(), Some([a.clone().xor(b)?, a.clone().xor(c)?]))
}

fn add<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    a: &Word<N>,
    b: &Word<N>,
) -> Result<Word<N>, &'static str> {
    if circuit.folds_constants() {
        if is_zero(a) {
            return Ok(b.clone());
        }
        if is_zero(b) {
            return Ok(a.clone());
        }
    }
    if circuit.use_word_addition(2) {
        return circuit.add_words(&[a, b]);
    }
    let mut carry_in = BinaryWire::default();
    try_word(|i| {
        let sum = a[i].clone().xor(&b[i])?.xor(&carry_in)?;
        if i + 1 < N {
            carry_in = carry(circuit, &carry_in, &a[i], &b[i])?;
        }
        circuit.derive(sum)
    })
}

fn add_three<const N: usize>(
    circuit: &mut BinaryCircuitBuilder,
    a: &Word<N>,
    b: &Word<N>,
    c: &Word<N>,
) -> Result<Word<N>, &'static str> {
    if circuit.folds_constants() {
        if is_zero(a) {
            return add(circuit, b, c);
        }
        if is_zero(b) {
            return add(circuit, a, c);
        }
        if is_zero(c) {
            return add(circuit, a, b);
        }
    }
    if circuit.use_word_addition(3) {
        return circuit.add_words(&[a, b, c]);
    }
    // Carry-save addition writes a+b+c as parity + 2*majority.
    let parity = try_word::<N>(|i| a[i].clone().xor(&b[i])?.xor(&c[i]))?;
    let shifted = try_word(|i| {
        if i == 0 {
            Ok(BinaryWire::default())
        } else {
            carry(circuit, &a[i - 1], &b[i - 1], &c[i - 1])
        }
    })?;
    add(circuit, &parity, &shifted)
}

pub(crate) fn mix<const N: usize>(
    circuit: &mut impl Arx<N>,
    state: &mut [Word<N>],
    [a, b, c, d]: [usize; 4],
    x: &Word<N>,
    y: &Word<N>,
    rotations: [usize; 4],
) -> Result<(), &'static str> {
    state[a] = circuit.add_words(&state[a], &state[b], Some(x))?;
    state[d] = circuit.xor_rotated_right(&state[d], &state[a], rotations[0], true)?;
    state[c] = circuit.add_words(&state[c], &state[d], None)?;
    state[b] = circuit.xor_rotated_right(&state[b], &state[c], rotations[1], true)?;
    state[a] = circuit.add_words(&state[a], &state[b], Some(y))?;
    state[d] = circuit.xor_rotated_right(&state[d], &state[a], rotations[2], false)?;
    state[c] = circuit.add_words(&state[c], &state[d], None)?;
    state[b] = circuit.xor_rotated_right(&state[b], &state[c], rotations[3], false)?;
    Ok(())
}
