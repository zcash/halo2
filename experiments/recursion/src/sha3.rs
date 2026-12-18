//! SHA3 by GKR: the hash gadgets of a verifier circuit over the Keccak
//! permutation of Hinoki (`keccak_f1600` of the binary builder).
//!
//! A permutation costs 1600 witness bits and no bit gate. A hash costs
//! nothing else: the padding and the XOR of a message block are constants
//! and linear forms.
//!
//! - `sha3_256`: the real SHA3-256.
//! - Merkle hashes: SHA3-256 of one tag byte and the data. A node is one
//!   permutation. A leaf of 128 bytes is one, a leaf of 256 bytes is two.
//! - `Sponge`: a transcript as one sponge with the rate of SHAKE256. The
//!   native Hinoki transcript is BLAKE3: this is the transcript that a SHA3
//!   version of the prover would use. `native::Sponge` is its definition.

use halo2_proofs::plonk::bitz::{BinaryWire, GfWord};

use crate::{bit, constant_bytes, Circuit, GadgetError, WORD_BITS};

/// The rate of SHA3-256 and of SHAKE256 in bytes.
pub const RATE_BYTES: usize = 136;
const RATE_BITS: usize = 8 * RATE_BYTES;
const STATE_BITS: usize = 1600;
const HASH_BITS: usize = 256;

/// The tag byte of a Merkle leaf, of a node and of a salted leaf.
pub const LEAF_TAG: u8 = 0;
pub const NODE_TAG: u8 = 1;
pub const SALTED_LEAF_TAG: u8 = 2;
/// The padding byte of the sponge: the suffix of SHAKE, then the first
/// padding bit.
pub const SPONGE_SUFFIX: u8 = 0x1f;
/// A work check absorbs the nonce (8 bytes) and the bit count (1 byte).
pub const WORK_BYTES: usize = 9;

/// The number of permutations of SHA3-256 for a message of `bytes` bytes.
pub const fn sha3_permutations(bytes: usize) -> usize {
    bytes / RATE_BYTES + 1
}

/// The SHA3-256 digest of a message of whole bytes: 256 committed wires.
pub fn sha3_256(
    circuit: &mut Circuit,
    message: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    Ok(circuit.builder.sha3_256(message)?)
}

fn tagged(
    circuit: &mut Circuit,
    tag: u8,
    parts: &[&[BinaryWire]],
) -> Result<Vec<BinaryWire>, GadgetError> {
    let mut message = constant_bytes(&[tag]);
    for part in parts {
        message.extend_from_slice(part);
    }
    sha3_256(circuit, &message)
}

/// The leaf hash of an opened row without salt.
pub fn leaf_hash(
    circuit: &mut Circuit,
    row: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    tagged(circuit, LEAF_TAG, &[row])
}

/// The leaf hash of an opened row with its 32-byte salt.
pub fn salted_leaf_hash(
    circuit: &mut Circuit,
    salt: &[BinaryWire],
    row: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if salt.len() != HASH_BITS {
        return Err(GadgetError::Length);
    }
    tagged(circuit, SALTED_LEAF_TAG, &[salt, row])
}

/// The hash of two child hashes: one permutation.
pub fn node_hash(
    circuit: &mut Circuit,
    left: &[BinaryWire],
    right: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if left.len() != HASH_BITS || right.len() != HASH_BITS {
        return Err(GadgetError::Length);
    }
    tagged(circuit, NODE_TAG, &[left, right])
}

/// A transcript over wires as one sponge. See `native::Sponge`.
#[derive(Clone)]
pub struct Sponge {
    state: Vec<BinaryWire>,
    /// The bytes of the current block that hold absorbed data.
    absorbed: usize,
    /// The bytes of the current block that a squeeze can still read.
    available: usize,
}

impl Sponge {
    /// A sponge that has absorbed the domain bytes.
    pub fn new(circuit: &mut Circuit, domain: &[u8]) -> Result<Self, GadgetError> {
        let mut sponge = Self {
            state: vec![BinaryWire::constant(false); STATE_BITS],
            absorbed: 0,
            available: 0,
        };
        sponge.absorb(circuit, &constant_bytes(domain))?;
        Ok(sponge)
    }

    fn permute(&mut self, circuit: &mut Circuit) -> Result<(), GadgetError> {
        self.state = circuit.builder.keccak_f1600(&self.state)?;
        self.absorbed = 0;
        Ok(())
    }

    fn xor(&mut self, circuit: &Circuit, at: usize, wire: &BinaryWire) -> Result<(), GadgetError> {
        self.state[at] = bit(circuit.builder.xor(&self.state[at], wire))?;
        Ok(())
    }

    /// Absorb whole bytes. A full block of 136 bytes costs one permutation.
    pub fn absorb(
        &mut self,
        circuit: &mut Circuit,
        bits: &[BinaryWire],
    ) -> Result<(), GadgetError> {
        if !bits.len().is_multiple_of(8) {
            return Err(GadgetError::Length);
        }
        // The rest of a squeezed block is not read after new input.
        self.available = 0;
        for byte in bits.chunks(8) {
            for (i, wire) in byte.iter().enumerate() {
                self.xor(circuit, 8 * self.absorbed + i, wire)?;
            }
            self.absorbed += 1;
            if self.absorbed == RATE_BYTES {
                self.permute(circuit)?;
            }
        }
        Ok(())
    }

    /// Absorb a word of GF(2^128) as its 16 bytes.
    pub fn absorb_word(&mut self, circuit: &mut Circuit, word: &GfWord) -> Result<(), GadgetError> {
        let bits = circuit.builder.gf_bits(word)?;
        self.absorb(circuit, &bits)
    }

    /// Pad the open block and permute. An output can read the new block.
    fn close(&mut self, circuit: &mut Circuit) -> Result<(), GadgetError> {
        let one = BinaryWire::constant(true);
        for i in (0..8).filter(|i| (SPONGE_SUFFIX >> i) & 1 != 0) {
            self.xor(circuit, 8 * self.absorbed + i, &one)?;
        }
        self.xor(circuit, RATE_BITS - 1, &one)?;
        self.permute(circuit)?;
        self.available = RATE_BYTES;
        Ok(())
    }

    /// Squeeze bytes. The first output after an absorb closes the block and
    /// costs one permutation. Later outputs read the same block. An output
    /// of at most 136 bytes does not cross two blocks.
    pub fn squeeze(
        &mut self,
        circuit: &mut Circuit,
        bytes: usize,
    ) -> Result<Vec<BinaryWire>, GadgetError> {
        if self.available < bytes.min(RATE_BYTES) {
            self.close(circuit)?;
        }
        let mut output = Vec::with_capacity(8 * bytes);
        while output.len() < 8 * bytes {
            if self.available == 0 {
                self.close(circuit)?;
            }
            let start = 8 * (RATE_BYTES - self.available);
            let take = self.available.min(bytes - output.len() / 8);
            output.extend_from_slice(&self.state[start..start + 8 * take]);
            self.available -= take;
        }
        Ok(output)
    }

    /// Squeeze one element of GF(2^128). The 16 bytes are 128 contiguous
    /// output slots of a permutation, so a product row can use the word.
    pub fn field(&mut self, circuit: &mut Circuit) -> Result<GfWord, GadgetError> {
        let bits = self.squeeze(circuit, WORD_BITS / 8)?;
        Ok(circuit.builder.gf_word(&bits)?)
    }

    /// Check a work nonce of 64 wires: absorb the nonce and the bit count,
    /// then read 8 bytes. As a little-endian integer they have `work_bits`
    /// leading zeros. When the open block cannot hold the 9 bytes and the
    /// padding byte, the block closes first.
    pub fn check_work(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        work_bits: usize,
    ) -> Result<(), GadgetError> {
        if nonce.len() != 64 || work_bits > 64 {
            return Err(GadgetError::Length);
        }
        if self.absorbed + WORK_BYTES >= RATE_BYTES {
            self.close(circuit)?;
        }
        self.absorb(circuit, nonce)?;
        self.absorb(circuit, &constant_bytes(&[work_bits as u8]))?;
        let work = self.squeeze(circuit, 8)?;
        circuit.assert_zero(&work[64 - work_bits..]);
        Ok(())
    }

    /// A block of challenges with a work check. With at most 8 elements
    /// this is one permutation, when the bytes absorbed since the last
    /// output and the 9 bytes of the work check fit one block.
    pub fn challenge(
        &mut self,
        circuit: &mut Circuit,
        nonce: &[BinaryWire],
        work_bits: usize,
        coordinates: usize,
    ) -> Result<Vec<GfWord>, GadgetError> {
        self.check_work(circuit, nonce, work_bits)?;
        (0..coordinates).map(|_| self.field(circuit)).collect()
    }
}
