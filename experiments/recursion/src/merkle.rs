//! A Merkle opening with a fixed shape, as in `pcs/commitment.rs`.
//!
//! The native verifier checks one multiproof for all queried positions: the
//! positions are sorted and distinct, and the paths share siblings. This
//! gadget checks one path for one position. The position is a list of wires.

use halo2_proofs::plonk::bitz::BinaryWire;

use crate::{bit, blake3::derive_key, sha3, Circuit, GadgetError};

/// The hash of a Merkle tree: BLAKE3 from bit gates, as the native
/// verifier, or SHA3-256 by GKR (`sha3.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashKind {
    Blake3,
    Sha3,
}

pub const NODE_DOMAIN: &str = "Halo2 BitZ codeword Merkle node v1";
pub const LEAF_DOMAIN: &str = "Halo2 BitZ codeword Merkle leaf v1";
pub const SALTED_LEAF_DOMAIN: &str = "Halo2 BitZ salted codeword Merkle leaf v1";
const HASH_BITS: usize = 256;

/// The leaf hash of an opened row without salt: 16 bytes for each lane.
pub fn leaf_hash(
    circuit: &mut Circuit,
    row: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    derive_key(circuit, LEAF_DOMAIN, row, 32)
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
    let message = [salt, row].concat();
    derive_key(circuit, SALTED_LEAF_DOMAIN, &message, 32)
}

/// The hash of two child hashes.
pub fn node_hash(
    circuit: &mut Circuit,
    left: &[BinaryWire],
    right: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if left.len() != HASH_BITS || right.len() != HASH_BITS {
        return Err(GadgetError::Length);
    }
    derive_key(circuit, NODE_DOMAIN, &[left, right].concat(), 32)
}

/// The root of the path from a leaf hash. `position[k]` is bit `k` of the
/// leaf index. `siblings[k]` is the sibling hash at level `k` from the leaves.
/// Each level costs 256 AND gates for the order of the two children and one
/// compression.
pub fn path_root(
    circuit: &mut Circuit,
    leaf: &[BinaryWire],
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
) -> Result<Vec<BinaryWire>, GadgetError> {
    path_root_with(HashKind::Blake3, circuit, leaf, position, siblings)
}

/// `path_root` with the node hash of the given kind. With SHA3 a level
/// costs 256 AND gates and one permutation.
pub fn path_root_with(
    kind: HashKind,
    circuit: &mut Circuit,
    leaf: &[BinaryWire],
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if position.len() != siblings.len() {
        return Err(GadgetError::Shape);
    }
    let mut current = leaf.to_vec();
    for (side, sibling) in position.iter().zip(siblings) {
        if sibling.len() != HASH_BITS || current.len() != HASH_BITS {
            return Err(GadgetError::Length);
        }
        let mut left = Vec::with_capacity(HASH_BITS);
        let mut right = Vec::with_capacity(HASH_BITS);
        for (a, b) in current.iter().zip(sibling) {
            // With side = 1 the current hash is the right child.
            let difference = bit(circuit.builder.xor(a, b))?;
            let swap = bit(circuit.builder.and(side, &difference))?;
            left.push(bit(circuit.builder.xor(a, &swap))?);
            right.push(bit(circuit.builder.xor(b, &swap))?);
        }
        current = match kind {
            HashKind::Blake3 => node_hash(circuit, &left, &right)?,
            HashKind::Sha3 => sha3::node_hash(circuit, &left, &right)?,
        };
    }
    Ok(current)
}

/// Check the opening of one row: the leaf hash of the row, the path, and
/// the equality with the root.
pub fn open_row(
    circuit: &mut Circuit,
    row: &[BinaryWire],
    salt: Option<&[BinaryWire]>,
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
    root: &[BinaryWire],
) -> Result<(), GadgetError> {
    open_row_with(
        HashKind::Blake3,
        circuit,
        row,
        salt,
        position,
        siblings,
        root,
    )
}

/// `open_row` with the hashes of the given kind.
pub fn open_row_with(
    kind: HashKind,
    circuit: &mut Circuit,
    row: &[BinaryWire],
    salt: Option<&[BinaryWire]>,
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
    root: &[BinaryWire],
) -> Result<(), GadgetError> {
    let leaf = leaf_hash_with(kind, circuit, row, salt)?;
    let computed = path_root_with(kind, circuit, &leaf, position, siblings)?;
    circuit.assert_equal(&computed, root)
}

/// The leaf hash of a row with the hash of the given kind.
pub fn leaf_hash_with(
    kind: HashKind,
    circuit: &mut Circuit,
    row: &[BinaryWire],
    salt: Option<&[BinaryWire]>,
) -> Result<Vec<BinaryWire>, GadgetError> {
    match (kind, salt) {
        (HashKind::Blake3, Some(salt)) => salted_leaf_hash(circuit, salt, row),
        (HashKind::Blake3, None) => leaf_hash(circuit, row),
        (HashKind::Sha3, Some(salt)) => sha3::salted_leaf_hash(circuit, salt, row),
        (HashKind::Sha3, None) => sha3::leaf_hash(circuit, row),
    }
}

/// The hash of two child hashes with the hash of the given kind.
pub fn node_hash_with(
    kind: HashKind,
    circuit: &mut Circuit,
    left: &[BinaryWire],
    right: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    match kind {
        HashKind::Blake3 => node_hash(circuit, left, right),
        HashKind::Sha3 => sha3::node_hash(circuit, left, right),
    }
}

/// `cap_root` with the node hash of the given kind.
pub fn cap_root_with(
    kind: HashKind,
    circuit: &mut Circuit,
    cap: &[Vec<BinaryWire>],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if !cap.len().is_power_of_two() {
        return Err(GadgetError::Shape);
    }
    let mut level = cap.to_vec();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2);
        for pair in level.chunks_exact(2) {
            next.push(node_hash_with(kind, circuit, &pair[0], &pair[1])?);
        }
        level = next;
    }
    level.pop().ok_or(GadgetError::Shape)
}

/// `open_row_below_cap` with a hash kind for the leaf and one for the nodes.
#[allow(clippy::too_many_arguments)]
pub fn open_row_below_cap_with(
    leaf: HashKind,
    node: HashKind,
    circuit: &mut Circuit,
    row: &[BinaryWire],
    salt: Option<&[BinaryWire]>,
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
    cap: &[Vec<BinaryWire>],
) -> Result<(), GadgetError> {
    let (low, high) = position
        .split_at_checked(siblings.len())
        .ok_or(GadgetError::Shape)?;
    let leaf = leaf_hash_with(leaf, circuit, row, salt)?;
    let computed = path_root_with(node, circuit, &leaf, low, siblings)?;
    let node = select_hash(circuit, cap, high)?;
    circuit.assert_equal(&computed, &node)
}

/// EXPERIMENT (recursion transcript): the root of a cap of `2^c` nodes
/// (`verify_paths` in `pcs/commitment.rs`). The cost is `2^c - 1` compressions.
pub fn cap_root(
    circuit: &mut Circuit,
    cap: &[Vec<BinaryWire>],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if !cap.len().is_power_of_two() {
        return Err(GadgetError::Shape);
    }
    let mut level = cap.to_vec();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2);
        for pair in level.chunks_exact(2) {
            next.push(node_hash(circuit, &pair[0], &pair[1])?);
        }
        level = next;
    }
    level.pop().ok_or(GadgetError::Shape)
}

/// Select `hashes[index]`. `index[k]` is bit `k` of the index. The cost is
/// 256 AND gates for each hash but one.
pub fn select_hash(
    circuit: &mut Circuit,
    hashes: &[Vec<BinaryWire>],
    index: &[BinaryWire],
) -> Result<Vec<BinaryWire>, GadgetError> {
    if hashes.len() != 1 << index.len() || hashes.iter().any(|hash| hash.len() != HASH_BITS) {
        return Err(GadgetError::Shape);
    }
    let mut level = hashes.to_vec();
    for side in index {
        let mut next = Vec::with_capacity(level.len() / 2);
        for pair in level.chunks_exact(2) {
            let mut selected = Vec::with_capacity(HASH_BITS);
            for (a, b) in pair[0].iter().zip(&pair[1]) {
                let difference = bit(circuit.builder.xor(a, b))?;
                let change = bit(circuit.builder.and(side, &difference))?;
                selected.push(bit(circuit.builder.xor(a, &change))?);
            }
            next.push(selected);
        }
        level = next;
    }
    level.pop().ok_or(GadgetError::Shape)
}

/// Check the opening of one row below a cap: the leaf hash of the row, a
/// path of `siblings.len()` levels, and the equality with the cap node that
/// the high bits of the position select. `position` has all bits of the
/// leaf index. The caller checks the cap against the root with `cap_root`,
/// one time for each tree.
pub fn open_row_below_cap(
    circuit: &mut Circuit,
    row: &[BinaryWire],
    salt: Option<&[BinaryWire]>,
    position: &[BinaryWire],
    siblings: &[Vec<BinaryWire>],
    cap: &[Vec<BinaryWire>],
) -> Result<(), GadgetError> {
    let (low, high) = position
        .split_at_checked(siblings.len())
        .ok_or(GadgetError::Shape)?;
    let leaf = match salt {
        Some(salt) => salted_leaf_hash(circuit, salt, row)?,
        None => leaf_hash(circuit, row)?,
    };
    let computed = path_root(circuit, &leaf, low, siblings)?;
    let node = select_hash(circuit, cap, high)?;
    circuit.assert_equal(&computed, &node)
}
