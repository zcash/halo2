//! EXPERIMENT (Keccak GKR): the constraint `Keccak-f[1600](in) = out` over
//! the shared bit witness.
//!
//! A permutation has 1600 input bits and 1600 output bits. An output bit is
//! a committed slot. An input bit is a constant plus an XOR of committed
//! slots. So a sponge can XOR a message block into the state, and a later
//! permutation can read an earlier output, with no new slot. The circuit
//! commits no state between the rounds. One GKR in `proof/keccak.rs` proves
//! all permutations.
//!
//! Bit `64 * (x + 5 * y) + z` of a state is bit `z` of the lane `(x, y)`.
//! This is the bit order of FIPS 202: byte `k` of the state is the bits
//! `8 * k` to `8 * k + 7`, the lowest bit first.

use std::fmt;

use super::{BinaryCircuit, BinaryCircuitBuilder, BinaryWire, Wire};

/// The number of bits of a state.
pub(crate) const STATE_BITS: usize = 1600;
/// The number of lanes of a state.
pub(crate) const LANES: usize = 25;
/// The number of rounds of Keccak-f\[1600\].
pub(crate) const ROUNDS: usize = 24;
/// The rate of SHA3-256 in bits.
const SHA3_256_RATE: usize = 1088;

/// The round constants of the step iota.
pub(crate) const ROUND_CONSTANTS: [u64; ROUNDS] = [
    0x0000_0000_0000_0001,
    0x0000_0000_0000_8082,
    0x8000_0000_0000_808a,
    0x8000_0000_8000_8000,
    0x0000_0000_0000_808b,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8009,
    0x0000_0000_0000_008a,
    0x0000_0000_0000_0088,
    0x0000_0000_8000_8009,
    0x0000_0000_8000_000a,
    0x0000_0000_8000_808b,
    0x8000_0000_0000_008b,
    0x8000_0000_0000_8089,
    0x8000_0000_0000_8003,
    0x8000_0000_0000_8002,
    0x8000_0000_0000_0080,
    0x0000_0000_0000_800a,
    0x8000_0000_8000_000a,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8080,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8008,
];

/// The rotation of the step rho for the lane `x + 5 * y`.
pub(crate) const ROTATIONS: [u32; LANES] = [
    0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56, 14,
];

/// The linear part of a round: theta, then rho, then pi.
#[inline]
pub(crate) fn linear(state: &[u64; LANES]) -> [u64; LANES] {
    let mut parity = [0u64; 5];
    for (x, column) in parity.iter_mut().enumerate() {
        *column = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20];
    }
    let mut next = [0u64; LANES];
    for x in 0..5 {
        let mix = parity[(x + 4) % 5] ^ parity[(x + 1) % 5].rotate_left(1);
        for y in 0..5 {
            let lane = (state[x + 5 * y] ^ mix).rotate_left(ROTATIONS[x + 5 * y]);
            // The step pi moves the lane (x, y) to (y, 2x + 3y).
            next[y + 5 * ((2 * x + 3 * y) % 5)] = lane;
        }
    }
    next
}

/// The nonlinear part of a round: chi, then iota with the given constant.
#[inline]
pub(crate) fn chi_iota(state: &[u64; LANES], constant: u64) -> [u64; LANES] {
    let mut next = [0u64; LANES];
    for y in 0..5 {
        for x in 0..5 {
            next[x + 5 * y] =
                state[x + 5 * y] ^ (!state[(x + 1) % 5 + 5 * y] & state[(x + 2) % 5 + 5 * y]);
        }
    }
    next[0] ^= constant;
    next
}

/// The states that the GKR reads, and the output. State `i` is the input of
/// the step chi in round `i`: `w_0 = L(in)`, `w_i = L(chi(w_{i-1}) + rc_{i-1})`.
pub(crate) fn layers(input: &[u64; LANES]) -> ([[u64; LANES]; ROUNDS], [u64; LANES]) {
    let mut states = [[0u64; LANES]; ROUNDS];
    let mut state = *input;
    for (round, slot) in states.iter_mut().enumerate() {
        *slot = linear(&state);
        state = chi_iota(slot, ROUND_CONSTANTS[round]);
    }
    (states, state)
}

/// Apply Keccak-f\[1600\] to a state of 25 lanes. Lane `x + 5 * y` holds the
/// bits `64 * (x + 5 * y)` and up, the lowest bit first.
pub fn keccak_f1600(state: &mut [u64; LANES]) {
    *state = layers(state).1;
}

/// A failure of a Keccak operation of the builder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeccakError {
    /// A wire belongs to another builder, or its index is not valid.
    ForeignWire,
    /// A state needs exactly 1600 wires.
    StateWidth,
    /// A wire of an enforced output is not an allocated slot.
    NotASlot,
    /// The slots of an enforced output are not contiguous in increasing order.
    NotContiguous,
    /// The circuit has no room for more slots or gates.
    TooManySlots,
    /// The circuit has no room for more permutations or input terms.
    TooManyPermutations,
    /// A message is not a whole number of bytes.
    MessageLength,
}

impl fmt::Display for KeccakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ForeignWire => "Keccak wire belongs to another builder",
            Self::StateWidth => "Keccak state needs 1600 wires",
            Self::NotASlot => "Keccak output wire is not an allocated slot",
            Self::NotContiguous => "Keccak output slots must be contiguous",
            Self::TooManySlots => "too many binary slots",
            Self::TooManyPermutations => "too many Keccak permutations",
            Self::MessageLength => "SHA3 message is not a whole number of bytes",
        })
    }
}

impl std::error::Error for KeccakError {}

/// The place of a permutation in the order of witness generation.
#[derive(Clone, Copy, Debug)]
struct Schedule {
    /// Witness generation sets the output slots. Without, the output slots
    /// exist already and the proof checks them.
    assigns: bool,
    before_gate: usize,
    before_addition: usize,
    before_row: usize,
}

/// All Keccak permutations of a circuit.
#[derive(Clone, Debug, Default)]
pub(crate) struct Permutations {
    /// The first of the 1600 contiguous output slots of each permutation.
    pub(crate) outputs: Vec<u32>,
    /// Input bit `i` of permutation `j` is its constant bit plus the slots
    /// `terms[starts[1600 * j + i]..starts[1600 * j + i + 1]]`.
    starts: Vec<u32>,
    terms: Vec<u32>,
    /// The constant part of the input, 25 lanes for each permutation.
    constants: Vec<u64>,
    schedule: Vec<Schedule>,
}

impl Permutations {
    pub(crate) fn len(&self) -> usize {
        self.outputs.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    /// The slots of input bit `bit` of the permutation `index`.
    #[inline]
    pub(in crate::plonk::bitz) fn terms(&self, index: usize, bit: usize) -> &[u32] {
        let at = STATE_BITS * index + bit;
        &self.terms[self.starts[at] as usize..self.starts[at + 1] as usize]
    }

    /// The constant part of the input of the permutation `index`.
    #[inline]
    pub(in crate::plonk::bitz) fn constants(&self, index: usize) -> &[u64] {
        &self.constants[LANES * index..LANES * (index + 1)]
    }

    /// Evaluate the input of the permutation `index` on slot values.
    pub(in crate::plonk::bitz) fn input(
        &self,
        index: usize,
        slot: impl Fn(u32) -> bool,
    ) -> [u64; LANES] {
        let mut state = [0u64; LANES];
        state.copy_from_slice(self.constants(index));
        let starts = &self.starts[STATE_BITS * index..=STATE_BITS * (index + 1)];
        for (bit, range) in starts.windows(2).enumerate() {
            let value = self.terms[range[0] as usize..range[1] as usize]
                .iter()
                .fold(false, |value, &term| value ^ slot(term));
            state[bit / 64] ^= u64::from(value) << (bit % 64);
        }
        state
    }

    /// Tell if the permutation at `index` runs before the given gate, word
    /// addition and product row.
    pub(super) fn ready(&self, index: usize, gate: usize, addition: usize, row: usize) -> bool {
        self.schedule.get(index).is_some_and(|at| {
            at.before_gate <= gate && at.before_addition <= addition && at.before_row <= row
        })
    }

    /// Set the output slots of the permutation at `index` from the earlier
    /// bits. An enforced permutation sets nothing.
    pub(super) fn assign(&self, index: usize, bits: &mut [bool]) {
        if !self.schedule[index].assigns {
            return;
        }
        let mut state = self.input(index, |slot| bits[slot as usize]);
        keccak_f1600(&mut state);
        let output = self.outputs[index] as usize;
        for (bit, target) in bits[output..output + STATE_BITS].iter_mut().enumerate() {
            *target = (state[bit / 64] >> (bit % 64)) & 1 != 0;
        }
    }

    pub(super) fn absorb(&self, hash: &mut blake3::Hasher) {
        hash.update(b"bitz-keccak-f1600-v1");
        hash.update(&(self.len() as u64).to_le_bytes());
        for (output, at) in self.outputs.iter().zip(&self.schedule) {
            hash.update(&output.to_le_bytes());
            hash.update(&[u8::from(at.assigns)]);
            for value in [at.before_gate, at.before_addition, at.before_row] {
                hash.update(&(value as u64).to_le_bytes());
            }
        }
        for list in [&self.starts, &self.terms] {
            hash.update(&(list.len() as u64).to_le_bytes());
            for value in list {
                hash.update(&value.to_le_bytes());
            }
        }
        for value in &self.constants {
            hash.update(&value.to_le_bytes());
        }
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.outputs.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.terms.shrink_to_fit();
        self.constants.shrink_to_fit();
        self.schedule.shrink_to_fit();
    }
}

impl BinaryCircuit {
    /// Number of Keccak-f\[1600\] permutations.
    pub fn keccak_count(&self) -> usize {
        self.keccak.len()
    }
}

impl BinaryCircuitBuilder {
    /// Number of Keccak-f\[1600\] permutations so far.
    pub fn keccak_count(&self) -> usize {
        self.counts().permutations()
    }

    /// Store a permutation. A wire with a derived form gets a committed slot
    /// first, because the proof reads slots only. Without `output`, allocate
    /// the 1600 output slots, which witness generation then sets.
    fn keccak_store(
        &mut self,
        input: &[BinaryWire],
        output: Option<u32>,
    ) -> Result<u32, KeccakError> {
        if input.len() != STATE_BITS {
            return Err(KeccakError::StateWidth);
        }
        if u32::try_from(self.keccak_count() + 1).is_err() {
            return Err(KeccakError::TooManyPermutations);
        }
        for wire in input {
            self.validate(wire).map_err(|_| KeccakError::ForeignWire)?;
        }
        let mut forms = Vec::with_capacity(STATE_BITS);
        for wire in input {
            let derived = wire
                .value
                .wires
                .iter()
                .any(|part| matches!(part, Wire::Derived(_)));
            forms.push(if derived {
                self.assign(wire.clone(), None)
                    .map_err(|_| KeccakError::TooManySlots)?
            } else {
                wire.clone()
            });
        }
        // The gates above run before the permutation.
        let schedule = Schedule {
            assigns: output.is_none(),
            before_gate: self.circuit.gates.len(),
            before_addition: self.circuit.additions.len(),
            before_row: self.circuit.gf_rows.rows.len(),
        };
        let output = match output {
            Some(first) => first,
            None => {
                let first = self.slot().map_err(|_| KeccakError::TooManySlots)?;
                for _ in 1..STATE_BITS {
                    self.slot().map_err(|_| KeccakError::TooManySlots)?;
                }
                first
            }
        };
        // EXPERIMENT (prover memory): a builder with slots only made the
        // slots above. It counts the permutation and stores no index.
        if let Some(counts) = &mut self.slots_only {
            counts.permutations += 1;
            return Ok(output);
        }
        let keccak = &mut self.circuit.keccak;
        if keccak.starts.is_empty() {
            keccak.starts.push(0);
        }
        let mut constants = [0u64; LANES];
        for (bit, wire) in forms.iter().enumerate() {
            constants[bit / 64] |= u64::from(wire.value.constant) << (bit % 64);
            for part in &wire.value.wires {
                if let Wire::Witness(slot) = part {
                    keccak.terms.push(*slot);
                }
            }
            let end =
                u32::try_from(keccak.terms.len()).map_err(|_| KeccakError::TooManyPermutations)?;
            keccak.starts.push(end);
        }
        keccak.constants.extend_from_slice(&constants);
        keccak.outputs.push(output);
        keccak.schedule.push(schedule);
        Ok(output)
    }

    /// Allocate 1600 slots that hold `Keccak-f[1600](input)`.
    ///
    /// Wire `64 * (x + 5 * y) + z` is bit `z` of the lane `(x, y)`. An input
    /// wire can be a constant, a slot or an XOR of them. The permutation
    /// costs 1600 witness bits and no bit gate.
    pub fn keccak_f1600(&mut self, input: &[BinaryWire]) -> Result<Vec<BinaryWire>, KeccakError> {
        let first = self.keccak_store(input, None)?;
        Ok((0..STATE_BITS as u32)
            .map(|bit| self.wire(first + bit))
            .collect())
    }

    /// Add the constraint `Keccak-f[1600](input) = output` on existing
    /// wires. `output` is 1600 contiguous allocated slots. The constraint
    /// allocates no output slot. The prover fails when the witness does not
    /// satisfy it.
    pub fn keccak_f1600_enforce(
        &mut self,
        input: &[BinaryWire],
        output: &[BinaryWire],
    ) -> Result<(), KeccakError> {
        if output.len() != STATE_BITS {
            return Err(KeccakError::StateWidth);
        }
        let slot = |wire: &BinaryWire| {
            self.validate(wire).map_err(|_| KeccakError::ForeignWire)?;
            self.wire_index(wire).map_err(|_| KeccakError::NotASlot)
        };
        let first = slot(&output[0])?;
        for (offset, wire) in output.iter().enumerate() {
            if slot(wire)? != first + offset {
                return Err(KeccakError::NotContiguous);
            }
        }
        // A valid slot index fits `u32`.
        self.keccak_store(input, Some(first as u32)).map(|_| ())
    }

    /// The SHA3-256 digest of a message of whole bytes: 256 wires.
    ///
    /// Each byte is eight wires, the lowest bit first. The length is fixed
    /// when the circuit is built. A message of `n` bytes costs
    /// `n / 136 + 1` permutations. The digest wires are committed slots.
    pub fn sha3_256(&mut self, message: &[BinaryWire]) -> Result<Vec<BinaryWire>, KeccakError> {
        if !message.len().is_multiple_of(8) {
            return Err(KeccakError::MessageLength);
        }
        // The padding of FIPS 202: the suffix 01, then 10*1 to a whole block.
        let blocks = message.len() / SHA3_256_RATE + 1;
        let mut padded = message.to_vec();
        padded.resize(blocks * SHA3_256_RATE, BinaryWire::constant(false));
        // In bytes: 0x06 after the message and 0x80 at the end of the block.
        padded[message.len() + 1] = BinaryWire::constant(true);
        padded[message.len() + 2] = BinaryWire::constant(true);
        *padded.last_mut().expect("at least one block") = BinaryWire::constant(true);
        let mut state = vec![BinaryWire::constant(false); STATE_BITS];
        for block in padded.chunks(SHA3_256_RATE) {
            for (bit, wire) in state.iter_mut().zip(block) {
                *bit = bit
                    .clone()
                    .xor(wire)
                    .map_err(|_| KeccakError::ForeignWire)?;
            }
            state = self.keccak_f1600(&state)?;
        }
        state.truncate(256);
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_bits(state: &[u64; LANES]) -> impl Iterator<Item = bool> + '_ {
        (0..STATE_BITS).map(|bit| (state[bit / 64] >> (bit % 64)) & 1 != 0)
    }

    fn bytes_of(bits: &[bool]) -> Vec<u8> {
        bits.chunks(8)
            .map(|byte| {
                byte.iter()
                    .enumerate()
                    .fold(0, |value, (i, &bit)| value | (u8::from(bit) << i))
            })
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_permutation_of_the_zero_state_matches_the_known_answer() {
        // The first lanes of Keccak-f[1600](0), from the Keccak team's
        // test vector `KeccakF-1600-IntermediateValues.txt`.
        let mut state = [0u64; LANES];
        keccak_f1600(&mut state);
        assert_eq!(state[0], 0xf125_8f79_40e1_dde7);
        assert_eq!(state[1], 0x84d5_ccf9_33c0_478a);
        assert_eq!(state[24], 0xeaf1_ff7b_5cec_a249);
    }

    fn sha3_circuit(length: usize) -> (BinaryCircuit, Vec<usize>) {
        let mut builder = BinaryCircuit::builder();
        let message: Vec<_> = (0..8 * length).map(|_| builder.input().unwrap()).collect();
        let digest = builder.sha3_256(&message).unwrap();
        let slots = digest
            .iter()
            .map(|wire| builder.wire_index(wire).unwrap())
            .collect();
        (builder.build(), slots)
    }

    fn sha3_of(message: &[u8]) -> String {
        let (circuit, slots) = sha3_circuit(message.len());
        let inputs: Vec<_> = message
            .iter()
            .flat_map(|byte| (0..8).map(move |i| (byte >> i) & 1 != 0))
            .collect();
        let bits = circuit.evaluate(&inputs).unwrap();
        let digest: Vec<_> = slots.iter().map(|&slot| bits[slot]).collect();
        hex(&bytes_of(&digest))
    }

    #[test]
    fn sha3_256_matches_the_known_answers() {
        // FIPS 202 test vectors: the empty message and "abc".
        assert_eq!(
            sha3_of(b""),
            "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
        );
        assert_eq!(
            sha3_of(b"abc"),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        // 200 bytes of 0xa3: the long vector of the NIST examples.
        assert_eq!(
            sha3_of(&[0xa3; 200]),
            "79f38adec5c20307a98ef76e8324afbfd46cfd81b22e3973c65fa1bd9de31787"
        );
    }

    #[test]
    fn sha3_256_counts_one_permutation_for_each_started_block() {
        for (length, count) in [(0, 1), (135, 1), (136, 2), (271, 2), (272, 3)] {
            let (circuit, _) = sha3_circuit(length);
            assert_eq!(circuit.keccak_count(), count);
            assert_eq!(circuit.bit_count(), 8 * length + STATE_BITS * count);
            assert_eq!(circuit.and_gate_count(), 0);
        }
    }

    #[test]
    fn the_builder_checks_the_wires_of_a_permutation() {
        let mut builder = BinaryCircuit::builder();
        let state: Vec<_> = (0..STATE_BITS).map(|_| builder.input().unwrap()).collect();
        assert_eq!(
            builder.keccak_f1600(&state[1..]).unwrap_err(),
            KeccakError::StateWidth
        );
        let foreign = BinaryCircuit::builder().input().unwrap();
        let mut mixed = state.clone();
        mixed[7] = foreign;
        assert_eq!(
            builder.keccak_f1600(&mixed).unwrap_err(),
            KeccakError::ForeignWire
        );
        let output = builder.keccak_f1600(&state).unwrap();
        // An enforced output must be 1600 contiguous slots.
        let mut swapped = output.clone();
        swapped.swap(3, 4);
        assert_eq!(
            builder.keccak_f1600_enforce(&state, &swapped).unwrap_err(),
            KeccakError::NotContiguous
        );
        let mut form = output.clone();
        form[9] = form[9].clone().xor(&state[0]).unwrap();
        assert_eq!(
            builder.keccak_f1600_enforce(&state, &form).unwrap_err(),
            KeccakError::NotASlot
        );
        assert_eq!(
            builder.sha3_256(&state[..7]).unwrap_err(),
            KeccakError::MessageLength
        );
        assert_eq!(builder.keccak_count(), 1);
        builder.keccak_f1600_enforce(&state, &output).unwrap();
        assert_eq!(builder.keccak_count(), 2);
        assert_eq!(builder.bit_count(), 2 * STATE_BITS);
    }

    #[test]
    fn inputs_with_constants_xors_and_derived_wires_evaluate() {
        let mut builder = BinaryCircuit::builder();
        let a: Vec<_> = (0..STATE_BITS).map(|_| builder.input().unwrap()).collect();
        let b: Vec<_> = (0..64).map(|_| builder.input().unwrap()).collect();
        // Lane 0 is a XOR b. Lane 1 is the complement of a. Lane 2 is zero.
        // Bit 200 is a derived wire, which gets a slot.
        let mut state = a.clone();
        for (bit, wire) in b.iter().enumerate() {
            state[bit] = state[bit].clone().xor(wire).unwrap();
        }
        for wire in &mut state[64..128] {
            *wire = wire.clone().xor(&BinaryWire::constant(true)).unwrap();
        }
        for wire in &mut state[128..192] {
            *wire = BinaryWire::constant(false);
        }
        let parity = builder
            .derive(a[200].clone().xor(&a[201]).unwrap())
            .unwrap();
        state[200] = parity.xor(&b[3]).unwrap();
        let before = builder.bit_count();
        let output = builder.keccak_f1600(&state).unwrap();
        assert_eq!(builder.bit_count(), before + 1 + STATE_BITS);
        let first = builder.wire_index(&output[0]).unwrap();
        // A gate after the permutation reads an output bit.
        let gate = builder.and(&output[5], &a[0]).unwrap();
        let gate = builder.wire_index(&gate).unwrap();
        let circuit = builder.build();

        let mut seed = 0x243f_6a88_85a3_08d3u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut lanes = [0u64; LANES];
        lanes.iter_mut().for_each(|lane| *lane = next());
        let extra = next();
        let mut inputs: Vec<_> = state_bits(&lanes).collect();
        inputs.extend((0..64).map(|bit| (extra >> bit) & 1 != 0));
        let bits = circuit.evaluate(&inputs).unwrap();

        let mut expected = lanes;
        expected[0] ^= extra;
        expected[1] = !expected[1];
        expected[2] = 0;
        let bit = |lanes: &[u64; LANES], i: usize| (lanes[i / 64] >> (i % 64)) & 1;
        let derived = bit(&lanes, 200) ^ bit(&lanes, 201) ^ ((extra >> 3) & 1);
        expected[3] = (expected[3] & !(1 << 8)) | (derived << 8);
        keccak_f1600(&mut expected);
        assert!(state_bits(&expected).eq(bits[first..first + STATE_BITS].iter().copied()));
        assert_eq!(bits[gate], bits[first + 5] & inputs[0]);
    }

    #[test]
    fn the_digest_binds_the_permutations() {
        let digest = |circuit: &BinaryCircuit| {
            let mut hash = blake3::Hasher::new();
            circuit.absorb(&mut hash);
            hash.finalize()
        };
        let build = |flip: Option<usize>, enforce: bool| {
            let mut builder = BinaryCircuit::builder();
            let mut state: Vec<_> = (0..STATE_BITS).map(|_| builder.input().unwrap()).collect();
            let output: Vec<_> = (0..STATE_BITS).map(|_| builder.input().unwrap()).collect();
            if let Some(bit) = flip {
                state[bit] = state[bit].clone().xor(&BinaryWire::constant(true)).unwrap();
            }
            if enforce {
                builder.keccak_f1600_enforce(&state, &output).unwrap();
            }
            builder.build()
        };
        let plain = digest(&build(None, false));
        let enforced = digest(&build(None, true));
        assert_ne!(plain, enforced);
        assert_ne!(enforced, digest(&build(Some(77), true)));
        assert_eq!(enforced, digest(&build(None, true)));
    }
}
