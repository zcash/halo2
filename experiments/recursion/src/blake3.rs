//! BLAKE3 over binary wires: the compression function and the hash modes.
//!
//! The structure follows the reference implementation: a chunk state, a
//! stack of subtree chaining values, and an output node. All lengths are
//! fixed when the circuit is built, so the tree shape is static.

use halo2_proofs::plonk::bitz::{BinaryCircuitBuilder, BinaryWire};

use crate::{bit, Circuit, GadgetError};

/// A 32-bit word, the lowest bit first.
pub type Word = [BinaryWire; 32];
/// A chaining value: eight words.
pub type Cv = [Word; 8];

pub const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
const PERMUTATION: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
/// The four columns, then the four diagonals.
const MIX: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
];
const ROUNDS: usize = 7;
const ROTATIONS: [usize; 4] = [16, 12, 8, 7];

pub const BLOCK_BYTES: usize = 64;
pub const CHUNK_BYTES: usize = 1024;
const BLOCK_BITS: usize = 8 * BLOCK_BYTES;

pub const CHUNK_START: u32 = 1 << 0;
pub const CHUNK_END: u32 = 1 << 1;
pub const PARENT: u32 = 1 << 2;
pub const ROOT: u32 = 1 << 3;
pub const KEYED_HASH: u32 = 1 << 4;
pub const DERIVE_KEY_MATERIAL: u32 = 1 << 6;

/// A word of constant bits.
pub fn constant_word(value: u32) -> Word {
    std::array::from_fn(|i| BinaryWire::constant((value >> i) & 1 != 0))
}

/// A chaining value of constant words.
pub fn constant_cv(words: [u32; 8]) -> Cv {
    words.map(constant_word)
}

/// Group bits into 32-bit words. The length must be a multiple of 32.
pub fn words_of(bits: &[BinaryWire]) -> Result<Vec<Word>, GadgetError> {
    if !bits.len().is_multiple_of(32) {
        return Err(GadgetError::Length);
    }
    Ok(bits
        .chunks_exact(32)
        .map(|chunk| std::array::from_fn(|i| chunk[i].clone()))
        .collect())
}

fn xor_rotated(a: &Word, b: &Word, amount: usize) -> Result<Word, GadgetError> {
    let mut word: Word = std::array::from_fn(|_| BinaryWire::default());
    for (i, output) in word.iter_mut().enumerate() {
        let source = (i + amount) % 32;
        *output = bit(a[source].clone().xor(&b[source]))?;
    }
    Ok(word)
}

fn is_zero(word: &Word) -> bool {
    word.iter().all(|bit| bit.constant_value() == Some(false))
}

/// The majority of three bits: the carry of their sum.
fn carry(
    builder: &mut BinaryCircuitBuilder,
    a: &BinaryWire,
    b: &BinaryWire,
    c: &BinaryWire,
) -> Result<BinaryWire, GadgetError> {
    let fixed = |x: bool, y: bool, remaining: &BinaryWire| {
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
    // In characteristic two, (a+b)(a+c)+a is the majority ab+ac+bc.
    let left = bit(a.clone().xor(b))?;
    let right = bit(a.clone().xor(c))?;
    bit(builder.assign(a.clone(), Some([left, right])))
}

fn add(builder: &mut BinaryCircuitBuilder, a: &Word, b: &Word) -> Result<Word, GadgetError> {
    if is_zero(a) {
        return Ok(b.clone());
    }
    if is_zero(b) {
        return Ok(a.clone());
    }
    if builder.use_word_addition(2) {
        return bit(builder.add_words(&[a, b]));
    }
    let mut carry_in = BinaryWire::default();
    let mut word: Word = std::array::from_fn(|_| BinaryWire::default());
    for i in 0..32 {
        let sum = bit(bit(a[i].clone().xor(&b[i]))?.xor(&carry_in))?;
        if i + 1 < 32 {
            carry_in = carry(builder, &carry_in, &a[i], &b[i])?;
        }
        word[i] = bit(builder.derive(sum))?;
    }
    Ok(word)
}

fn add_three(
    builder: &mut BinaryCircuitBuilder,
    a: &Word,
    b: &Word,
    c: &Word,
) -> Result<Word, GadgetError> {
    if is_zero(a) {
        return add(builder, b, c);
    }
    if is_zero(b) {
        return add(builder, a, c);
    }
    if is_zero(c) {
        return add(builder, a, b);
    }
    if builder.use_word_addition(3) {
        return bit(builder.add_words(&[a, b, c]));
    }
    // Carry-save addition writes a+b+c as parity + 2*majority.
    let mut parity: Word = std::array::from_fn(|_| BinaryWire::default());
    let mut shifted: Word = std::array::from_fn(|_| BinaryWire::default());
    for i in 0..32 {
        parity[i] = bit(bit(a[i].clone().xor(&b[i]))?.xor(&c[i]))?;
        if i > 0 {
            shifted[i] = carry(builder, &a[i - 1], &b[i - 1], &c[i - 1])?;
        }
    }
    add(builder, &parity, &shifted)
}

fn mix(
    builder: &mut BinaryCircuitBuilder,
    state: &mut [Word; 16],
    [a, b, c, d]: [usize; 4],
    x: &Word,
    y: &Word,
) -> Result<(), GadgetError> {
    state[a] = add_three(builder, &state[a], &state[b], x)?;
    state[d] = xor_rotated(&state[d], &state[a], ROTATIONS[0])?;
    state[c] = add(builder, &state[c], &state[d])?;
    state[b] = xor_rotated(&state[b], &state[c], ROTATIONS[1])?;
    state[a] = add_three(builder, &state[a], &state[b], y)?;
    state[d] = xor_rotated(&state[d], &state[a], ROTATIONS[2])?;
    state[c] = add(builder, &state[c], &state[d])?;
    state[b] = xor_rotated(&state[b], &state[c], ROTATIONS[3])?;
    Ok(())
}

/// The BLAKE3 compression function.
///
/// `cv` and `block` can hold wires or constants. The counter, the block
/// length and the flags are constants. The function gives the first
/// `out_words` words of the 16-word output, each in new committed slots:
/// word `i` holds the output bytes `4 * i` to `4 * i + 3`, the lowest bit first.
pub fn compress(
    circuit: &mut Circuit,
    cv: &Cv,
    block: &[Word; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
    out_words: usize,
) -> Result<Vec<Word>, GadgetError> {
    if out_words > 16 {
        return Err(GadgetError::Length);
    }
    circuit.compressions += 1;
    let builder = &mut circuit.builder;
    let parameters = [counter as u32, (counter >> 32) as u32, block_len, flags];
    let mut state: [Word; 16] = std::array::from_fn(|i| match i {
        0..8 => cv[i].clone(),
        8..12 => constant_word(IV[i - 8]),
        _ => constant_word(parameters[i - 12]),
    });
    let mut schedule: [usize; 16] = std::array::from_fn(|i| i);
    for _ in 0..ROUNDS {
        for (positions, pair) in MIX.into_iter().zip(schedule.chunks_exact(2)) {
            mix(
                builder,
                &mut state,
                positions,
                &block[pair[0]],
                &block[pair[1]],
            )?;
        }
        schedule = PERMUTATION.map(|i| schedule[i]);
    }
    let mut output = Vec::with_capacity(out_words);
    for i in 0..out_words {
        let word = if i < 8 {
            xor_rotated(&state[i], &state[i + 8], 0)?
        } else {
            xor_rotated(&state[i], &cv[i - 8], 0)?
        };
        let mut committed: Word = std::array::from_fn(|_| BinaryWire::default());
        for (slot, wire) in committed.iter_mut().zip(word) {
            *slot = bit(builder.assign(wire, None))?;
        }
        output.push(committed);
    }
    Ok(output)
}

/// A node of the hash tree before its compression: the last block of a
/// chunk, or a parent of two subtrees.
struct Node {
    cv: Cv,
    block: [Word; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
}

impl Node {
    fn chaining_value(&self, circuit: &mut Circuit) -> Result<Cv, GadgetError> {
        let words = compress(
            circuit,
            &self.cv,
            &self.block,
            self.counter,
            self.block_len,
            self.flags,
            8,
        )?;
        words.try_into().map_err(|_| GadgetError::Length)
    }

    /// The first `bytes` output bytes of the root, as bits.
    fn root_output(
        &self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        let mut bits = Vec::with_capacity(8 * bytes);
        for (block, start) in (0..bytes).step_by(BLOCK_BYTES).enumerate() {
            let take = (bytes - start).min(BLOCK_BYTES);
            let words = compress(
                circuit,
                &self.cv,
                &self.block,
                block as u64,
                self.block_len,
                self.flags | ROOT,
                take.div_ceil(4),
            )?;
            bits.extend(words.into_iter().flatten().take(8 * take));
        }
        Ok(bits)
    }
}

/// An incremental BLAKE3 hasher over wires, in one of the three modes.
#[derive(Clone)]
pub struct Hasher {
    key: Cv,
    mode: u32,
    stack: Vec<Cv>,
    chunk_cv: Cv,
    chunk_counter: u64,
    blocks_compressed: usize,
    /// The bits of the block that is not compressed yet: at most 512.
    buffer: Vec<BinaryWire>,
}

impl Hasher {
    fn with_key(key: Cv, mode: u32) -> Self {
        Self {
            chunk_cv: key.clone(),
            key,
            mode,
            stack: Vec::new(),
            chunk_counter: 0,
            blocks_compressed: 0,
            buffer: Vec::new(),
        }
    }

    /// The plain hash mode.
    pub fn new() -> Self {
        Self::with_key(constant_cv(IV), 0)
    }

    /// The keyed mode. The key is a chaining value of wires or constants.
    pub fn new_keyed(key: Cv) -> Self {
        Self::with_key(key, KEYED_HASH)
    }

    /// The derive-key mode with a constant context string. The key of the
    /// material is the hash of the context. It is a constant of the circuit.
    pub fn new_derive_key(context: &str) -> Self {
        let key = ::blake3::hazmat::hash_derive_key_context(context);
        let words = std::array::from_fn(|i| {
            u32::from_le_bytes(key[4 * i..4 * i + 4].try_into().expect("four bytes"))
        });
        Self::with_key(constant_cv(words), DERIVE_KEY_MATERIAL)
    }

    fn chunk_bytes(&self) -> usize {
        self.blocks_compressed * BLOCK_BYTES + self.buffer.len() / 8
    }

    fn start_flag(&self) -> u32 {
        if self.blocks_compressed == 0 {
            CHUNK_START
        } else {
            0
        }
    }

    fn block(&self) -> [Word; 16] {
        std::array::from_fn(|word| {
            std::array::from_fn(|i| self.buffer.get(32 * word + i).cloned().unwrap_or_default())
        })
    }

    fn chunk_output(&self) -> Node {
        Node {
            cv: self.chunk_cv.clone(),
            block: self.block(),
            counter: self.chunk_counter,
            block_len: (self.buffer.len() / 8) as u32,
            flags: self.mode | self.start_flag() | CHUNK_END,
        }
    }

    fn parent(&self, left: &Cv, right: &Cv) -> Node {
        Node {
            cv: self.key.clone(),
            block: std::array::from_fn(|i| {
                if i < 8 {
                    left[i].clone()
                } else {
                    right[i - 8].clone()
                }
            }),
            counter: 0,
            block_len: BLOCK_BYTES as u32,
            flags: self.mode | PARENT,
        }
    }

    /// Absorb bits. The length must be a whole number of bytes.
    pub fn update(
        &mut self,
        circuit: &mut Circuit,
        mut bits: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if !bits.len().is_multiple_of(8) {
            return Err(GadgetError::Length);
        }
        while !bits.is_empty() {
            if self.chunk_bytes() == CHUNK_BYTES {
                // More input follows this chunk: close it and join the
                // complete subtrees.
                let mut cv = self.chunk_output().chaining_value(circuit)?;
                let mut total = self.chunk_counter + 1;
                while total & 1 == 0 {
                    let left = self.stack.pop().ok_or(GadgetError::Shape)?;
                    cv = self.parent(&left, &cv).chaining_value(circuit)?;
                    total >>= 1;
                }
                self.stack.push(cv);
                self.chunk_counter += 1;
                self.chunk_cv = self.key.clone();
                self.blocks_compressed = 0;
                self.buffer.clear();
            } else if self.buffer.len() == BLOCK_BITS {
                // More input follows this block in the same chunk.
                let cv = compress(
                    circuit,
                    &self.chunk_cv,
                    &self.block(),
                    self.chunk_counter,
                    BLOCK_BYTES as u32,
                    self.mode | self.start_flag(),
                    8,
                )?;
                self.chunk_cv = cv.try_into().map_err(|_| GadgetError::Length)?;
                self.blocks_compressed += 1;
                self.buffer.clear();
            }
            let take = (BLOCK_BITS - self.buffer.len()).min(bits.len());
            self.buffer.extend_from_slice(&bits[..take]);
            bits = &bits[take..];
        }
        Ok(())
    }

    /// The first `bytes` bytes of the output, as bits in new committed slots.
    /// The hasher does not change: more input can follow.
    pub fn finalize(
        &self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        let mut node = self.chunk_output();
        for left in self.stack.iter().rev() {
            let right = node.chaining_value(circuit)?;
            node = self.parent(left, &right);
        }
        node.root_output(circuit, bytes)
    }

    /// The number of compressions that `finalize` adds for one output block.
    pub fn finalize_cost(&self) -> usize {
        1 + self.stack.len()
    }
}

impl Default for Hasher {
    fn default() -> Self {
        Self::new()
    }
}

/// Hash a message of fixed length in the derive-key mode.
pub fn derive_key(
    circuit: &mut Circuit,
    context: &str,
    message: &[BinaryWire],
    out_bytes: usize,
) -> Result<Vec<BinaryWire>, GadgetError> {
    let mut hasher = Hasher::new_derive_key(context);
    hasher.update(circuit, message)?;
    hasher.finalize(circuit, out_bytes)
}
