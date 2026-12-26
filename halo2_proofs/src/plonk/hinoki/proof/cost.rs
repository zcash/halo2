//! The cost of a circuit, as a function of the key that is compiled from it.
//!
//! A key commits to one grid of witness bits: the digits of the advice of the
//! arithmetic circuit, the bits of the binary circuit, and the bits that bridge
//! the two. The grid and the codeword domain of its opening are powers of two,
//! so the work of the prover and the size of a proof change in steps, when a
//! circuit outgrows either. [`CircuitCost`] gives what the circuit uses of each.
//!
//! Every part of a proof but one has a length that the key fixes. The opening
//! queries rows of two codewords, and sends one Merkle multiproof for the rows
//! of each. The rows are drawn by the transcript, and the number of siblings in
//! a multiproof depends on how many subtrees the drawn rows share, so the length
//! of a proof varies between proofs of one key within bounds that the key fixes.

use crate::plonk::hinoki::pcs::{Binding, Policy, QueriedRows, Root};

use super::{reductions::fp64_bit_sumcheck, HinokiKey};

/// The length of the prefix that frames each stream of a proof.
const STREAM_PREFIX: usize = size_of::<u32>();

/// Measures the circuit of a key to determine its costs, and explain what
/// contributes to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CircuitCost {
    /// The arithmetic circuit.
    pub arithmetic: ArithmeticCost,
    /// The binary circuit.
    pub binary: BinaryCost,
    /// The commitment to the witness.
    pub commitment: CommitmentCost,
    /// The length of each part of a proof.
    pub proof_size: ProofSize,
}

/// What the arithmetic circuit of a key contributes to its cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArithmeticCost {
    /// The number of advice cells that the circuit assigns.
    pub advice_cells: usize,
    /// The number of instance columns.
    pub instance_columns: usize,
    /// The length of an instance column.
    pub instance_rows: usize,
    /// The number of witness values that the relation commits to, each as the
    /// digits of its width.
    pub slots: usize,
    /// The number of linear equations of the relation.
    pub equations: usize,
    /// The number of products of the relation.
    pub products: usize,
    /// The number of columns of the commitment grid that hold digits of the
    /// arithmetic circuit. The digit bridge sends folds for each.
    pub columns: usize,
}

/// What the binary circuit of a key contributes to its cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BinaryCost {
    /// The number of segments of the circuit.
    pub segments: usize,
    /// The number of bits that the circuit commits to: its inputs and the
    /// outputs of its gates.
    pub bits: usize,
    /// The number of input bits.
    pub inputs: usize,
    /// The number of gates.
    pub gates: usize,
    /// The number of gates that are products of two affine forms. The sumcheck
    /// of the circuit has a round for each bit of this number.
    pub products: usize,
    /// The number of affine forms that the circuit derives without committing
    /// to them.
    pub derived: usize,
    /// The number of additions that the circuit states over whole words.
    pub word_additions: usize,
}

/// What a key commits to, and the room that it has for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitmentCost {
    /// The number of bits of witness: the digits of the arithmetic circuit and
    /// the bits of the binary circuit.
    pub witness_bits: usize,
    /// The number of bits of the commitment grid: its rows times its columns.
    /// It is a power of two, of at least `2^20` bits.
    pub grid_bits: usize,
    /// The number of rows of the commitment grid.
    pub grid_rows: usize,
    /// The number of 128-bit words that the opening commits to: the witness, the
    /// bits that bridge it to the arithmetic circuit, and the masks of every
    /// reduction.
    pub committed_words: usize,
    /// The number of words of padding that the opening adds to the committed
    /// words.
    pub pad_words: usize,
    /// The number of 128-bit words of the codeword domain. It is a power of two
    /// that holds the commitment grid, and the committed words with their
    /// padding.
    pub packed_words: usize,
}

impl CommitmentCost {
    /// The number of words that the opening can commit to besides those of this
    /// key before the codeword domain doubles.
    pub fn free_words(&self) -> usize {
        self.packed_words - self.pad_words - self.committed_words
    }
}

/// The length in bytes of each part of a proof for a key.
///
/// The parts are in the order in which a proof encodes them, and their lengths
/// include the framing of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofSize {
    /// The root of the witness commitment, the binding samples of the opening,
    /// and the nonce of the proof.
    pub header: usize,
    /// The reduction of the gates and lookups of the arithmetic circuit. It
    /// grows with the number of rounds of its sumcheck, the number of distinct
    /// gate and lookup messages, and the number of products that it sacrifices.
    pub arithmetic: usize,
    /// The sumcheck that the committed digits are bits. It grows with the
    /// logarithm of [`CommitmentCost::grid_bits`].
    pub bits: usize,
    /// The reduction of the digit bridge to the commitment. It grows with
    /// [`ArithmeticCost::columns`] and with the logarithm of
    /// [`CommitmentCost::grid_bits`].
    pub reduction: usize,
    /// The sumcheck of the binary circuit and the switch to the packed claim.
    /// The sumcheck grows with the logarithm of [`BinaryCost::products`], and
    /// the switch with that of [`CommitmentCost::grid_bits`].
    pub binary: usize,
    /// The folds, nonces, and final table of the opening. It grows with the
    /// logarithm of [`CommitmentCost::packed_words`] and with the number of
    /// queries.
    pub opening: usize,
    /// The salts of the rows that the opening queries, one for each.
    pub salts: usize,
    /// The rows that the opening queries in each of its two codewords. The
    /// siblings of their multiproofs are the only part of a proof whose length
    /// the key does not fix.
    pub queries: [QueriedRows; 2],
}

impl ProofSize {
    /// The length of the parts whose length the key fixes.
    pub fn fixed(&self) -> usize {
        self.header
            + self.arithmetic
            + self.bits
            + self.reduction
            + self.binary
            + self.opening
            + self.salts
    }

    /// The length of the shortest proof for the key.
    pub fn min(&self) -> usize {
        self.fixed()
            + self
                .queries
                .iter()
                .map(QueriedRows::min_bytes)
                .sum::<usize>()
    }

    /// The length of the longest proof for the key.
    pub fn max(&self) -> usize {
        self.fixed()
            + self
                .queries
                .iter()
                .map(QueriedRows::max_bytes)
                .sum::<usize>()
    }
}

impl CircuitCost {
    /// Measures the circuit that `key` is compiled from.
    pub fn measure(key: &HinokiKey) -> Self {
        let relation = &key.relation;
        let binary = &relation.binary;
        let (reduction, binary_proof) = key.binary_masks.proof_lengths(
            key.opening,
            binary.gates.len(),
            relation.compact_opening_work(),
        );
        let (opening, queries) = key.beep.proof_len();
        Self {
            arithmetic: ArithmeticCost {
                advice_cells: key.assigned_advice,
                instance_columns: relation.instance_columns,
                instance_rows: relation.instance_rows,
                slots: relation.slots.len(),
                equations: relation.equations.len(),
                products: relation.products.len(),
                columns: key.opening.active_columns(),
            },
            binary: BinaryCost {
                segments: key.segments.len(),
                bits: binary.bits,
                inputs: binary.inputs.len(),
                gates: binary.gates.len(),
                products: binary.products.len(),
                derived: binary.derived.len(),
                word_additions: binary.additions.len(),
            },
            commitment: CommitmentCost {
                witness_bits: relation.bits,
                grid_bits: 1 << key.shape.log_bits(),
                grid_rows: 1 << key.shape.log_rows(),
                committed_words: key.beep.data_words(),
                pad_words: Policy::PAD_WORDS,
                packed_words: key.beep.packed_words(),
            },
            proof_size: ProofSize {
                header: size_of::<Root>() + size_of::<Binding>() + size_of::<u64>(),
                arithmetic: STREAM_PREFIX + key.pallas.proof_len(),
                bits: fp64_bit_sumcheck::Proof::encoded_len(key.shape.log_bits()),
                reduction: STREAM_PREFIX + reduction,
                binary: STREAM_PREFIX + binary_proof,
                opening,
                salts: queries.iter().map(QueriedRows::salt_bytes).sum(),
                queries,
            },
        }
    }
}
