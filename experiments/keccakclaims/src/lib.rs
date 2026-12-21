//! EXPERIMENT (Keccak claims): measure the verifier, its core and its
//! settle step for a key with Keccak permutations.
//!
//! `permutations` builds a statement of N permutations. The binary `outer`
//! runs the outer statement of `experiments/verifier` with the `sha3`
//! profile. Both use `rowclaims::steps` for the steps of the split.

/// The Keccak part of the verifier core as a circuit part.
pub mod circuit;

use ff::PrimeField;
use halo2_proofs::plonk::bitz::{keccak_f1600, BinaryCircuit, BinaryCircuitBuilder, BinaryWire};
use pasta_curves::pallas::Base as Fp;
use rowclaims::Cells;

const STATE_BITS: usize = 1600;

/// A deterministic lane for each index and each variant of the witness.
fn sample(variant: u64, index: u64) -> u64 {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&index.to_le_bytes());
    bytes[8..].copy_from_slice(&variant.to_le_bytes());
    let digest = blake3::hash(&bytes);
    u64::from_le_bytes(digest.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// A statement with Keccak permutations.
pub struct Statement {
    pub binary: BinaryCircuit,
    pub inputs: Vec<bool>,
    pub cells: Cells,
    pub instance: Vec<Fp>,
}

/// `count` permutations. With `chained`, each permutation reads the output
/// of the one before and 1,088 fresh bits (a sponge). Without it, each has
/// 1,600 input bits of its own. The low 128 bits of the last output are
/// public. `variant` selects the witness.
pub fn permutations(count: usize, chained: bool, variant: u64) -> Statement {
    let mut b = BinaryCircuitBuilder::new();
    let mut inputs = Vec::new();
    let mut state = [0u64; 25];
    let mut wires: Vec<BinaryWire> = (0..STATE_BITS)
        .map(|_| BinaryWire::constant(false))
        .collect();
    for index in 0..count {
        let fresh = if chained { 1088 } else { STATE_BITS };
        if !chained {
            state = [0; 25];
        }
        for bit in 0..fresh {
            let value = (sample(variant, 25 * index as u64 + bit as u64 / 64) >> (bit % 64)) & 1;
            inputs.push(value != 0);
            let wire = b.input().expect("input");
            state[bit / 64] ^= value << (bit % 64);
            wires[bit] = if chained {
                wires[bit].clone().xor(&wire).expect("xor")
            } else {
                wire
            };
        }
        wires = b.keccak_f1600(&wires).expect("permutation");
        keccak_f1600(&mut state);
    }
    let value = u128::from(state[0]) | (u128::from(state[1]) << 64);
    b.bind((0, 0), &wires[..128]).expect("bind");
    let instance = vec![Fp::from_u128(value)];
    Statement {
        binary: b.build(),
        inputs,
        cells: Cells {
            values: instance.clone(),
        },
        instance,
    }
}
