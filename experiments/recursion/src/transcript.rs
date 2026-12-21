//! The transcript of the verifier over wires, with the byte format of
//! `Blake3Transcript` (`halo2_proofs/src/plonk/bitz/transcript.rs`).
//!
//! The native transcript is one running BLAKE3 hasher in the derive-key
//! mode. A squeeze finalizes the hash of all earlier bytes and absorbs the
//! squeezed bytes again. So the cost of a squeeze grows with the logarithm
//! of the number of absorbed chunks.

use halo2_proofs::plonk::bitz::{BinaryWire, GfWord};

use crate::{
    blake3::{
        compress, constant_cv, Cv, Hasher, Word, BLOCK_BYTES, CHUNK_END, CHUNK_START, KEYED_HASH,
        ROOT,
    },
    constant_bytes, Circuit, GadgetError, WORD_BITS,
};

/// The domain of the circuit transcript (`Blake3Transcript::new`).
pub const CIRCUIT_DOMAIN: &str = "Halo2 BitZ circuit proof v1";
/// The domain of the work of the opening transcripts (`transcript.rs`).
pub const OPENING_WORK_DOMAIN: &str = "Halo2 BitZ opening proof of work v1";
/// The domain of the work of the circuit transcript (`proof/sumcheck.rs`).
pub const CIRCUIT_WORK_DOMAIN: &str = "zcash/halo2-blake3-bitz/work/v1";
/// The work bits of each challenge of the circuit transcript.
pub const CIRCUIT_WORK_BITS: usize = 10;

/// A transcript over wires.
#[derive(Clone)]
pub struct Transcript {
    hasher: Hasher,
}

impl Transcript {
    /// A transcript with the given domain string.
    pub fn with_domain(domain: &str) -> Self {
        Self {
            hasher: Hasher::new_derive_key(domain),
        }
    }

    /// The transcript of the circuit proof.
    pub fn new() -> Self {
        Self::with_domain(CIRCUIT_DOMAIN)
    }

    /// Absorb a message: the tag 0, the length (8 bytes), then the bytes.
    pub fn absorb(
        &mut self,
        circuit: &mut Circuit,
        bits: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if !bits.len().is_multiple_of(8) {
            return Err(GadgetError::Length);
        }
        let mut header = vec![0u8];
        header.extend_from_slice(&((bits.len() / 8) as u64).to_le_bytes());
        self.hasher.update(circuit, &constant_bytes(&header))?;
        self.hasher.update(circuit, bits)
    }

    /// Absorb a word of GF(2^128) as its 16 bytes.
    pub fn absorb_word(&mut self, circuit: &mut Circuit, word: &GfWord) -> Result<(), GadgetError> {
        let bits = circuit.builder.gf_bits(word)?;
        self.absorb(circuit, &bits)
    }

    /// Squeeze bytes (`fill_sampling_bytes`): the tag 1 and the length are
    /// absorbed, the output is read, then the output is absorbed.
    pub fn sample(
        &mut self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        let mut header = vec![1u8];
        header.extend_from_slice(&(bytes as u64).to_le_bytes());
        self.hasher.update(circuit, &constant_bytes(&header))?;
        let output = self.hasher.finalize(circuit, bytes)?;
        self.hasher.update(circuit, &output)?;
        Ok(output)
    }

    /// Squeeze one element of GF(2^128) (`field`). The 16 output bytes are
    /// 128 contiguous slots: bit `i` is the coefficient of X^i. A product
    /// row can use the word directly.
    pub fn field(&mut self, circuit: &mut Circuit) -> Result<GfWord, GadgetError> {
        let bits = self.sample(circuit, WORD_BITS / 8)?;
        Ok(circuit.builder.gf_word(&bits)?)
    }

    /// Squeeze a query position below `1 << log_positions`, as the native
    /// `positions` does for one sample: the low bits of a field element.
    /// Return the bits, the lowest first.
    pub fn index(
        &mut self,
        circuit: &mut Circuit,
        log_positions: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        if log_positions > WORD_BITS {
            return Err(GadgetError::Length);
        }
        let bits = self.sample(circuit, WORD_BITS / 8)?;
        Ok(bits[..log_positions].to_vec())
    }

    /// The 32-byte hash of the transcript so far (`finalize`). Nothing is absorbed.
    pub fn digest(&self, circuit: &mut Circuit) -> Result<Vec<BinaryWire>, GadgetError> {
        self.hasher.finalize(circuit, 32)
    }

    /// Check a work nonce of an opening transcript (`check_work` in
    /// `transcript.rs`), then absorb the nonce. The nonce is 64 wires.
    /// The work hash is over the digest, the bit count and the nonce. Its
    /// first 8 bytes, as a little-endian integer, have `work_bits` leading zeros.
    pub fn check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        work_bits: usize,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 64 || work_bits > 64 {
            return Err(GadgetError::Length);
        }
        let digest = self.digest(circuit)?;
        let mut work = Hasher::new_derive_key(OPENING_WORK_DOMAIN);
        work.update(circuit, &digest)?;
        work.update(circuit, &constant_bytes(&(work_bits as u32).to_le_bytes()))?;
        work.update(circuit, nonce)?;
        let hash = work.finalize(circuit, 8)?;
        circuit.assert_zero(&hash[64 - work_bits..]);
        self.absorb(circuit, nonce)
    }

    /// Check a work nonce of the circuit transcript (`check_work` in
    /// `proof/sumcheck.rs`), then absorb the nonce. A 32-byte seed is
    /// squeezed. The work hash is over the seed and the nonce. Its first
    /// 4 bytes, as a little-endian integer, have 10 leading zeros.
    pub fn circuit_check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if nonce.len() != 64 {
            return Err(GadgetError::Length);
        }
        let seed = self.sample(circuit, 32)?;
        let mut work = Hasher::new_derive_key(CIRCUIT_WORK_DOMAIN);
        work.update(circuit, &seed)?;
        work.update(circuit, nonce)?;
        let hash = work.finalize(circuit, 4)?;
        circuit.assert_zero(&hash[32 - CIRCUIT_WORK_BITS..]);
        self.absorb(circuit, nonce)
    }

    /// A block of challenges of the opening exchange (`Exchange::challenge`
    /// in `pcs.rs`): a work nonce of `ilog2(3 * coordinates - 1) + 1` bits,
    /// then the field elements. With compact work the proof holds a 16-bit
    /// nonce: give its 16 wires and 48 constant zero wires.
    pub fn exchange_challenge(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        coordinates: usize,
    ) -> Result<Vec<GfWord>, GadgetError> {
        if coordinates == 0 {
            return Err(GadgetError::Shape);
        }
        let work_bits = (3 * coordinates - 1).ilog2() as usize + 1;
        self.check_work(circuit, nonce, work_bits)?;
        (0..coordinates).map(|_| self.field(circuit)).collect()
    }
}

impl Default for Transcript {
    fn default() -> Self {
        Self::new()
    }
}

/// The material of the first state of a chained transcript.
pub const CHAINED_MATERIAL: &[u8] = b"chained transcript v1";
/// Each compression of a chained transcript is a whole keyed hash of one block.
const CHAINED_FLAGS: u32 = KEYED_HASH | CHUNK_START | CHUNK_END | ROOT;
const BLOCK_BITS: usize = 8 * BLOCK_BYTES;
const STATE_BITS: usize = 256;
/// A work check absorbs the nonce (8 bytes) and the bit count (1 byte).
const WORK_BITS_ABSORBED: usize = 72;

/// EXPERIMENT (recursion transcript): the chained transcript of the switch
/// `rtx` over wires (`Chain` in `transcript.rs` of the native code).
///
/// The state has 32 bytes. Each compression is one BLAKE3 keyed hash of at
/// most 64 bytes with the state as the key. A step is the list of the bytes
/// between two outputs. A block that is not the last block of its step
/// gives the next state as its 32-byte hash. The last block gives 32
/// challenge bytes, then the next state, then more challenge bytes.
/// A message has no tag and no length.
#[derive(Clone)]
pub struct ChainedTranscript {
    state: Cv,
    /// The bits of the open block of the open step: at most 512.
    block: Vec<BinaryWire>,
    /// The challenge bytes of the last step. `None` while a step is open.
    output: Option<ChainedOutput>,
}

#[derive(Clone)]
struct ChainedOutput {
    /// The key and the block of the last compression of the step.
    key: Cv,
    block: [Word; 16],
    block_len: u32,
    /// The challenge bits: output bytes 0 to 31, then the bytes from 64.
    bits: Vec<BinaryWire>,
    read: usize,
}

fn block_words(bits: &[BinaryWire]) -> [Word; 16] {
    std::array::from_fn(|word| {
        std::array::from_fn(|i| bits.get(32 * word + i).cloned().unwrap_or_default())
    })
}

impl ChainedTranscript {
    /// A transcript with the given domain string. The first state is a constant.
    pub fn with_domain(domain: &str) -> Self {
        let key = ::blake3::derive_key(domain, CHAINED_MATERIAL);
        let words = std::array::from_fn(|i| {
            u32::from_le_bytes(key[4 * i..4 * i + 4].try_into().expect("four bytes"))
        });
        Self {
            state: constant_cv(words),
            block: Vec::new(),
            output: None,
        }
    }

    /// The transcript of the circuit proof.
    pub fn new() -> Self {
        Self::with_domain(CIRCUIT_DOMAIN)
    }

    /// Move the open block into the state. More bytes of the step follow.
    fn settle(&mut self, circuit: &mut Circuit) -> Result<(), GadgetError> {
        let state = compress(
            circuit,
            &self.state,
            &block_words(&self.block),
            0,
            (self.block.len() / 8) as u32,
            CHAINED_FLAGS,
            8,
        )?;
        self.state = state.try_into().map_err(|_| GadgetError::Length)?;
        self.block.clear();
        Ok(())
    }

    /// Absorb the bytes of a message. The transcript adds no tag and no length.
    pub fn absorb(
        &mut self,
        circuit: &mut Circuit,
        mut bits: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if !bits.len().is_multiple_of(8) {
            return Err(GadgetError::Length);
        }
        if bits.is_empty() {
            return Ok(());
        }
        self.output = None;
        while !bits.is_empty() {
            if self.block.len() == BLOCK_BITS {
                self.settle(circuit)?;
            }
            let take = (BLOCK_BITS - self.block.len()).min(bits.len());
            self.block.extend_from_slice(&bits[..take]);
            bits = &bits[take..];
        }
        Ok(())
    }

    /// Absorb a word of GF(2^128) as its 16 bytes.
    pub fn absorb_word(&mut self, circuit: &mut Circuit, word: &GfWord) -> Result<(), GadgetError> {
        let bits = circuit.builder.gf_bits(word)?;
        self.absorb(circuit, &bits)
    }

    /// Close the step: one compression gives 32 challenge bytes and the next state.
    fn close(&mut self, circuit: &mut Circuit) -> Result<(), GadgetError> {
        let block = block_words(&self.block);
        let block_len = (self.block.len() / 8) as u32;
        let words = compress(
            circuit,
            &self.state,
            &block,
            0,
            block_len,
            CHAINED_FLAGS,
            16,
        )?;
        let mut words = words.into_iter();
        let bits = words.by_ref().take(8).flatten().collect();
        let state: Vec<Word> = words.collect();
        let key = std::mem::replace(
            &mut self.state,
            state.try_into().map_err(|_| GadgetError::Length)?,
        );
        self.block.clear();
        self.output = Some(ChainedOutput {
            key,
            block,
            block_len,
            bits,
            read: 0,
        });
        Ok(())
    }

    /// Squeeze challenge bytes. The first squeeze after an absorbed byte
    /// closes the step. More bytes than 32 cost one compression for each
    /// 64 bytes.
    pub fn sample(
        &mut self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        if self.output.is_none() {
            self.close(circuit)?;
        }
        let output = self.output.as_mut().ok_or(GadgetError::Shape)?;
        let end = output.read + 8 * bytes;
        while output.bits.len() < end {
            let counter = ((output.bits.len() - STATE_BITS) / BLOCK_BITS + 1) as u64;
            let words = compress(
                circuit,
                &output.key,
                &output.block,
                counter,
                output.block_len,
                CHAINED_FLAGS,
                16,
            )?;
            output.bits.extend(words.into_iter().flatten());
        }
        let bits = output.bits[output.read..end].to_vec();
        output.read = end;
        Ok(bits)
    }

    /// Squeeze one element of GF(2^128): 16 challenge bytes. The bits are
    /// in committed slots, so a product row can use the word.
    pub fn field(&mut self, circuit: &mut Circuit) -> Result<GfWord, GadgetError> {
        let bits = self.sample(circuit, WORD_BITS / 8)?;
        // A word needs 128 slots in one run. Two halves of an output can
        // come from two compressions.
        match circuit.builder.gf_word(&bits) {
            Ok(word) => Ok(word),
            Err(_) => {
                let mut slots = Vec::with_capacity(WORD_BITS);
                for wire in bits {
                    slots.push(crate::bit(circuit.builder.assign(wire, None))?);
                }
                Ok(circuit.builder.gf_word(&slots)?)
            }
        }
    }

    /// Squeeze a query position below `1 << log_positions`: the low bits
    /// of 4 challenge bytes (`position` in the native code).
    pub fn index(
        &mut self,
        circuit: &mut Circuit,
        log_positions: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        if log_positions > 32 {
            return Err(GadgetError::Length);
        }
        let bits = self.sample(circuit, 4)?;
        Ok(bits[..log_positions].to_vec())
    }

    /// Check a work nonce. The nonce (64 wires) and the bit count end the
    /// step. The first 8 challenge bytes of the step, as a little-endian
    /// integer, have `work_bits` leading zeros. When the open block cannot
    /// hold the 9 bytes, the block closes first.
    pub fn check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        work_bits: usize,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 64 || work_bits > 64 {
            return Err(GadgetError::Length);
        }
        if self.block.len() + WORK_BITS_ABSORBED > BLOCK_BITS {
            self.settle(circuit)?;
        }
        self.absorb(circuit, nonce)?;
        self.absorb(circuit, &constant_bytes(&[work_bits as u8]))?;
        self.close(circuit)?;
        let word = self.sample(circuit, 8)?;
        circuit.assert_zero(&word[64 - work_bits..]);
        Ok(())
    }

    /// The work check of a challenge of the circuit transcript: 10 bits.
    pub fn circuit_check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        self.check_work(circuit, nonce, CIRCUIT_WORK_BITS)
    }

    /// A block of challenges of the opening exchange (`Exchange::challenge`
    /// in `pcs.rs`): a work nonce of `ilog2(3 * coordinates - 1) + 1` bits,
    /// then the field elements. With compact work the proof holds a 16-bit
    /// nonce: give its 16 wires and 48 constant zero wires.
    pub fn exchange_challenge(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        coordinates: usize,
    ) -> Result<Vec<GfWord>, GadgetError> {
        if coordinates == 0 {
            return Err(GadgetError::Shape);
        }
        let work_bits = (3 * coordinates - 1).ilog2() as usize + 1;
        self.check_work(circuit, nonce, work_bits)?;
        (0..coordinates).map(|_| self.field(circuit)).collect()
    }
}

impl Default for ChainedTranscript {
    fn default() -> Self {
        Self::new()
    }
}

/// The operations that the round gadgets and the workload need from a
/// transcript over wires. Both transcript formats give them.
pub trait Challenger {
    /// Absorb the bytes of a message.
    fn absorb(&mut self, circuit: &mut Circuit, bits: &[BinaryWire]) -> Result<(), GadgetError>;
    /// Absorb a word of GF(2^128) as its 16 bytes.
    fn absorb_word(&mut self, circuit: &mut Circuit, word: &GfWord) -> Result<(), GadgetError>;
    /// Squeeze challenge bytes.
    fn sample(
        &mut self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError>;
    /// Squeeze one element of GF(2^128).
    fn field(&mut self, circuit: &mut Circuit) -> Result<GfWord, GadgetError>;
    /// Squeeze a query position below `1 << log_positions`.
    fn index(
        &mut self,
        circuit: &mut Circuit,
        log_positions: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError>;
    /// Check a work nonce of an opening transcript.
    fn check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        work_bits: usize,
    ) -> Result<(), GadgetError>;
    /// Check a work nonce of the circuit transcript.
    fn circuit_check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
    ) -> Result<(), GadgetError>;
    /// A block of challenges of the opening exchange, after its work nonce.
    fn exchange_challenge(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        coordinates: usize,
    ) -> Result<Vec<GfWord>, GadgetError>;
}

macro_rules! challenger {
    ($name:ty) => {
        impl Challenger for $name {
            fn absorb(
                &mut self,
                circuit: &mut Circuit,
                bits: &[BinaryWire],
            ) -> Result<(), GadgetError> {
                <$name>::absorb(self, circuit, bits)
            }

            fn absorb_word(
                &mut self,
                circuit: &mut Circuit,
                word: &GfWord,
            ) -> Result<(), GadgetError> {
                <$name>::absorb_word(self, circuit, word)
            }

            fn sample(
                &mut self,
                circuit: &mut Circuit,
                bytes: usize,
            ) -> Result<Vec<BinaryWire>, GadgetError> {
                <$name>::sample(self, circuit, bytes)
            }

            fn field(&mut self, circuit: &mut Circuit) -> Result<GfWord, GadgetError> {
                <$name>::field(self, circuit)
            }

            fn index(
                &mut self,
                circuit: &mut Circuit,
                log_positions: usize,
            ) -> Result<Vec<BinaryWire>, GadgetError> {
                <$name>::index(self, circuit, log_positions)
            }

            fn check_work(
                &mut self,
                circuit: &mut Circuit,
                nonce: &[BinaryWire],
                work_bits: usize,
            ) -> Result<(), GadgetError> {
                <$name>::check_work(self, circuit, nonce, work_bits)
            }

            fn circuit_check_work(
                &mut self,
                circuit: &mut Circuit,
                nonce: &[BinaryWire],
            ) -> Result<(), GadgetError> {
                <$name>::circuit_check_work(self, circuit, nonce)
            }

            fn exchange_challenge(
                &mut self,
                circuit: &mut Circuit,
                nonce: &[BinaryWire],
                coordinates: usize,
            ) -> Result<Vec<GfWord>, GadgetError> {
                <$name>::exchange_challenge(self, circuit, nonce, coordinates)
            }
        }
    };
}

challenger!(Transcript);
challenger!(ChainedTranscript);
