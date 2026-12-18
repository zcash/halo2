//! EXPERIMENT: a statement with hashes only (a "merge proof") in Hinoki.
//! M parts. Each part: leaf = H(leaf block), a BLAKE3 path of depth D with a
//! secret position, one nullifier hash. Then a 64-bit sum and one credential hash.
//! The Pallas side holds only the public cells (roots, nullifiers, credential).
//!
//! EXPERIMENT (benchmarks of 12 December): the option `hash=sha3` builds the
//! same statement with SHA3-256 in place of BLAKE3. Each hash is then
//! `SHA3-256(0x01 | 64 bytes)`: one Keccak permutation, which the Keccak GKR
//! proves. This is the node hash of `experiments/recursion/src/sha3.rs`.
//! The default is `hash=blake3`.
//! The option `hash=blake2b` uses a copy of the binary BLAKE2b gadget of
//! upstream (`bitz_gadgets`). That gadget is BLAKE2b-512 with a
//! personalization. Each hash is then the first 256 bits of
//! `BLAKE2b-512(64 bytes)`: one compression. BLAKE2b-256 has the
//! same compression and another constant in its start value, so the cost in
//! the circuit is the same. The value is not the value of BLAKE2b-256.

mod bitz_gadgets;

use std::{fmt, time::Instant};

use ff::PrimeField;
use bitz_gadgets::{
    blake2b::{hash as blake2b_512, PERSONALIZATION_BYTES},
    derive_key_block,
};
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{
            BinaryCircuitBuilder, BinaryWire, Fp64Key, Fp64Proof, KeccakError, Key, OpeningProfile,
            Proof,
        },
        Advice, Circuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;
use sha3::{Digest as _, Sha3_256};

const CTX: &str = "experiment merge proof v1";
type Word = [BinaryWire; 32];
type Digest = [Word; 8];
type Block = [Word; 16];

/// The tag byte of a SHA3 node hash, as in `experiments/recursion/src/sha3.rs`.
const NODE_TAG: u8 = 1;
/// The rate of SHA3-256 in bytes.
const SHA3_RATE_BYTES: usize = 136;
/// The personalization of `hash=blake2b`.
const BLAKE2B_PERSONAL: &[u8; PERSONALIZATION_BYTES] = b"hashonly_merge_1";

/// The hash of the statement. The option `hash=` selects it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatementHash {
    /// BLAKE3 `derive_key` of one block, from bit gates.
    Blake3,
    /// SHA3-256 of a tag byte and one block, by the Keccak GKR.
    Sha3,
    /// The first 256 bits of personalized BLAKE2b-512 of one block, from bit gates.
    Blake2b,
}

impl StatementHash {
    fn name(self) -> &'static str {
        match self {
            Self::Blake3 => "blake3",
            Self::Sha3 => "sha3",
            Self::Blake2b => "blake2b",
        }
    }
}

/// A failure of the option `hash=`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OptionError {
    /// The value names no hash of the program.
    UnknownHash(String),
}

impl fmt::Display for OptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownHash(value) => write!(f, "hash={value}: use blake3, sha3 or blake2b"),
        }
    }
}

impl std::error::Error for OptionError {}

fn parse_hash(value: &str) -> Result<StatementHash, OptionError> {
    match value {
        "blake3" => Ok(StatementHash::Blake3),
        "sha3" => Ok(StatementHash::Sha3),
        "blake2b" => Ok(StatementHash::Blake2b),
        other => Err(OptionError::UnknownHash(other.into())),
    }
}

/// A failure of a hash gadget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HashError {
    /// The BLAKE3 gadget refused a block: a wire of another builder, or no room.
    Blake3Builder,
    /// The builder refused a Keccak permutation.
    Keccak(KeccakError),
    /// The BLAKE2b gadget refused a block: a wire of another builder, or no room.
    Blake2bBuilder,
}

impl fmt::Display for HashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blake3Builder => f.write_str("the BLAKE3 gadget refused a block"),
            Self::Keccak(error) => write!(f, "{error}"),
            Self::Blake2bBuilder => f.write_str("the BLAKE2b gadget refused a block"),
        }
    }
}

impl std::error::Error for HashError {}

impl From<KeccakError> for HashError {
    fn from(error: KeccakError) -> Self {
        Self::Keccak(error)
    }
}

struct B {
    b: BinaryCircuitBuilder,
    vals: Vec<bool>,
    kind: StatementHash,
    /// The number of hash calls of the statement.
    hashes: usize,
    compressions: usize,
    permutations: usize,
}

fn bits_of(bytes: &[u8]) -> Vec<bool> {
    bytes.iter().flat_map(|byte| (0..8).map(move |i| byte >> i & 1 == 1)).collect()
}

impl B {
    fn input_word(&mut self, bytes: &[u8]) -> Word {
        let bits = bits_of(bytes);
        std::array::from_fn(|i| {
            self.vals.push(bits[i]);
            self.b.input().expect("input")
        })
    }
    fn input_digest(&mut self, bytes: &[u8; 32]) -> Digest {
        std::array::from_fn(|w| self.input_word(&bytes[4 * w..4 * w + 4]))
    }
    fn hash(&mut self, block: &Block) -> Result<Digest, HashError> {
        self.hashes += 1;
        match self.kind {
            StatementHash::Blake3 => {
                self.compressions += 1;
                derive_key_block(&mut self.b, CTX, block).map_err(|_| HashError::Blake3Builder)
            }
            StatementHash::Sha3 => {
                // The bits of a block are in byte order, the lowest bit of a
                // byte first. The SHA3 gadget reads a message in this order.
                let mut message: Vec<BinaryWire> =
                    (0..8).map(|i| BinaryWire::constant(NODE_TAG >> i & 1 == 1)).collect();
                message.extend(block.iter().flatten().cloned());
                self.permutations += message.len() / 8 / SHA3_RATE_BYTES + 1;
                let digest = self.b.sha3_256(&message)?;
                // `sha3_256` returns 256 wires: 8 words of 32 wires.
                Ok(std::array::from_fn(|w| std::array::from_fn(|i| digest[32 * w + i].clone())))
            }
            StatementHash::Blake2b => {
                // A message of 64 bytes is one compression of BLAKE2b.
                self.compressions += 1;
                let message: Vec<BinaryWire> = block.iter().flatten().cloned().collect();
                let digest = blake2b_512(&mut self.b, BLAKE2B_PERSONAL, &message)
                    .map_err(|_| HashError::Blake2bBuilder)?;
                // The first four words of 64 bits: 8 words of 32 wires, in byte order.
                Ok(std::array::from_fn(|w| {
                    std::array::from_fn(|i| digest[w / 2][32 * (w % 2) + i].clone())
                }))
            }
        }
    }
}

fn zero_word() -> Word {
    std::array::from_fn(|_| BinaryWire::constant(false))
}

/// The reference value of the hash of one block. The SHA3 reference is the
/// `sha3` crate, which shares no code with the gadget.
fn native_block(kind: StatementHash, block: &[u8; 64]) -> [u8; 32] {
    match kind {
        StatementHash::Blake3 => blake3::derive_key(CTX, block),
        StatementHash::Sha3 => {
            let mut hasher = Sha3_256::new();
            hasher.update([NODE_TAG]);
            hasher.update(block);
            hasher.finalize().into()
        }
        StatementHash::Blake2b => {
            let digest = blake2b_simd::Params::new().personal(BLAKE2B_PERSONAL).hash(block);
            let mut first = [0u8; 32];
            first.copy_from_slice(&digest.as_bytes()[..32]);
            first
        }
    }
}

fn native(kind: StatementHash, left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(left);
    block[32..].copy_from_slice(right);
    native_block(kind, &block)
}

fn block_of(left: &Digest, right: &Digest) -> Block {
    std::array::from_fn(|i| if i < 8 { left[i].clone() } else { right[i - 8].clone() })
}

/// The Pallas side: one advice column, each cell copied to an instance row.
#[derive(Clone, Default)]
struct Cells {
    values: Vec<Fp>,
    rows: Vec<usize>,
}

impl Circuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;
    fn without_witnesses(&self) -> Self {
        Self { values: vec![Fp::zero(); self.values.len()], rows: self.rows.clone() }
    }
    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        // EXPERIMENT (typed limbs): the binary circuit binds each cell of this column, and
        // the binding gives the cell its range. Key generation refuses a cell with no
        // binding.
        meta.require_binary_binding(advice);
        (advice, instance)
    }
    fn synthesize(&self, (advice, instance): Self::Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "public cells",
            |mut region| {
                (0..self.values.len())
                    .map(|row| {
                        region
                            .assign_advice(|| "limb", advice, row, || Value::known(self.values[row]))
                            .map(|c| c.cell())
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        for (cell, &row) in cells.into_iter().zip(&self.rows) {
            layouter.constrain_instance(cell, instance, row)?;
        }
        Ok(())
    }
}

fn limb(bytes: &[u8]) -> Fp {
    let mut v = 0u128;
    for (i, b) in bytes.iter().enumerate() {
        v |= u128::from(*b) << (8 * i);
    }
    Fp::from_u128(v)
}

fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    }
}

/// EXPERIMENT (upstream merge 3): the key of a run. Argument 6 selects it:
/// `native` (the default), `akita` (the masked Akita bridge on the usual
/// layout) or `akita-sep` (the Akita bridge with separated binary columns).
enum AnyKey {
    Native(Key),
    Akita(Fp64Key),
}

impl AnyKey {
    fn prove(&self, cells: &Cells, instance: &[Fp], inputs: &[bool]) -> Vec<u8> {
        match self {
            Self::Native(key) => {
                key.prove_circuit_with_binary(cells, &[instance], inputs).expect("prove").to_bytes()
            }
            Self::Akita(key) => {
                key.prove_circuit_with_binary(cells, &[instance], inputs).expect("prove").to_bytes()
            }
        }
    }

    fn verify(&self, instance: &[Fp], bytes: &[u8]) -> bool {
        match self {
            Self::Native(key) => {
                Proof::from_bytes(key, bytes).is_some_and(|proof| key.verify(&[instance], &proof))
            }
            Self::Akita(key) => Fp64Proof::from_bytes(key, bytes)
                .is_some_and(|proof| key.verify(&[instance], &proof)),
        }
    }
}

fn main() {
    // EXPERIMENT: `--real-parts=N` gives all-zero inputs to the parts after the first N.
    // The circuit does not change. Only the witness values change.
    let mut real_parts = usize::MAX;
    // EXPERIMENT (benchmarks of 12 December): `hash=blake3` (the default), `hash=sha3`
    // or `hash=blake2b`.
    let mut kind = StatementHash::Blake3;
    let args: Vec<String> = std::env::args()
        .filter(|arg| {
            if let Some(count) = arg.strip_prefix("--real-parts=") {
                real_parts = count.parse().unwrap();
                false
            } else if let Some(value) = arg.strip_prefix("hash=") {
                kind = parse_hash(value).unwrap_or_else(|error| panic!("{error}"));
                false
            } else {
                true
            }
        })
        .collect();
    let m: usize = args.get(1).map_or(8, |s| s.parse().unwrap());
    let depth: usize = args.get(2).map_or(30, |s| s.parse().unwrap());
    let ladder: &str = args.get(3).map_or("beep-mask-pallas-compact:6-8", |s| s.as_str());
    let limb_bits: usize = args.get(4).map_or(128, |s| s.parse().unwrap());
    let row_log: Option<usize> = args.get(5).and_then(|s| s.parse().ok());
    let mode: &str = args.get(6).map_or("native", |s| s.as_str());
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }

    let mut c = B {
        b: BinaryCircuitBuilder::new(),
        vals: Vec::new(),
        kind,
        hashes: 0,
        compressions: 0,
        permutations: 0,
    };
    // Public values, as (digest wires, digest bytes, instance row base).
    let mut public: Vec<(Digest, [u8; 32], usize)> = Vec::new();
    let limbs = 256 / limb_bits;
    let mut sum_bits: Vec<BinaryWire> = (0..64).map(|_| BinaryWire::constant(false)).collect();
    let mut sum_value: u64 = 0;

    for part in 0..m {
        // Leaf block: value (8 bytes), then 56 bytes of blind and keys.
        let real = part < real_parts;
        let value: u64 = if real { 1_000 + part as u64 } else { 0 };
        let mut leaf = [0u8; 64];
        leaf[..8].copy_from_slice(&value.to_le_bytes());
        for (i, b) in leaf[8..].iter_mut().enumerate() {
            *b = if real { (part * 31 + i * 7 + 3) as u8 } else { 0 };
        }
        let leaf_wires: Block = std::array::from_fn(|w| c.input_word(&leaf[4 * w..4 * w + 4]));
        let mut cur_bytes = native_block(kind, &leaf);
        let mut cur = c.hash(&leaf_wires).expect("leaf hash");

        // The path, with a secret position bit at each level.
        for level in 0..depth {
            let sib_bytes: [u8; 32] =
                std::array::from_fn(|i| if real { (part * 13 + level * 5 + i) as u8 } else { 0 });
            let right_side = real && (part >> (level % 8)) & 1 == 1;
            let sib = c.input_digest(&sib_bytes);
            c.vals.push(right_side);
            let s = c.b.input().unwrap();
            let mut left: Digest = cur.clone();
            let mut right: Digest = sib.clone();
            for w in 0..8 {
                for i in 0..32 {
                    let diff = c.b.xor(&cur[w][i], &sib[w][i]).unwrap();
                    let d = c.b.and(&s, &diff).unwrap();
                    left[w][i] = c.b.xor(&cur[w][i], &d).unwrap();
                    right[w][i] = c.b.xor(&sib[w][i], &d).unwrap();
                }
            }
            cur = c.hash(&block_of(&left, &right)).expect("node hash");
            cur_bytes = if right_side {
                native(kind, &sib_bytes, &cur_bytes)
            } else {
                native(kind, &cur_bytes, &sib_bytes)
            };
        }
        // The test paths are not from one tree, so each root has its own public rows.
        public.push((cur, cur_bytes, limbs * (2 + m + part)));

        // Nullifier of the part: H(second half of the leaf block || round constant).
        let round: [u8; 32] = [0x5a; 32];
        let round_wires: Digest = std::array::from_fn(|_| {
            std::array::from_fn(|i| BinaryWire::constant(0x5a5a5a5au32 >> i & 1 == 1))
        });
        let key: Digest = std::array::from_fn(|w| leaf_wires[8 + w].clone());
        let key_bytes: [u8; 32] = leaf[32..].try_into().unwrap();
        let nf = c.hash(&block_of(&key, &round_wires)).expect("nullifier hash");
        public.push((nf, native(kind, &key_bytes, &round), limbs * (2 + part)));

        // Add the value to the sum (ripple carry, one AND for each bit).
        let mut carry = BinaryWire::constant(false);
        let mut next = Vec::with_capacity(64);
        for i in 0..64 {
            let a = &sum_bits[i];
            let b = &leaf_wires[i / 32][i % 32];
            let ab = c.b.xor(a, b).unwrap();
            next.push(c.b.xor(&ab, &carry).unwrap());
            let ac = c.b.xor(a, &carry).unwrap();
            let bc = c.b.xor(b, &carry).unwrap();
            let t = c.b.and(&ac, &bc).unwrap();
            carry = c.b.xor(&carry, &t).unwrap();
        }
        sum_bits = next;
        sum_value += value;
    }

    // Credential: H(sum (8 bytes) || zeros (24) || secret (32)).
    let secret: [u8; 32] = [0x77; 32];
    let secret_wires = c.input_digest(&secret);
    let mut left: Digest = std::array::from_fn(|_| zero_word());
    for i in 0..64 {
        left[i / 32][i % 32] = sum_bits[i].clone();
    }
    let mut left_bytes = [0u8; 32];
    left_bytes[..8].copy_from_slice(&sum_value.to_le_bytes());
    let cred = c.hash(&block_of(&left, &secret_wires)).expect("credential hash");
    public.push((cred, native(kind, &left_bytes, &secret), limbs));

    // Bind every public digest to advice cells, and list the instance values.
    let mut values = Vec::new();
    let mut rows = Vec::new();
    let instance_len = limbs * (2 + 2 * m);
    let mut instance = vec![Fp::zero(); instance_len];
    for (digest, bytes, base) in &public {
        let flat: Vec<BinaryWire> = digest.iter().flatten().cloned().collect();
        for l in 0..limbs {
            let cell = values.len();
            c.b.bind((0, cell), &flat[l * limb_bits..(l + 1) * limb_bits]).expect("bind");
            let v = limb(&bytes[l * limb_bits / 8..(l + 1) * limb_bits / 8]);
            values.push(v);
            rows.push(base + l);
            instance[base + l] = v;
        }
    }
    let cells = Cells { values, rows };
    let inputs = std::mem::take(&mut c.vals);
    let compressions = c.compressions;
    let (hashes, permutations) = (c.hashes, c.permutations);
    let bit_count = c.b.bit_count();
    let binary = c.b.build();
    println!(
        "parts={m} depth={depth} hash={} hashes={hashes} compressions={compressions} permutations={permutations} binary_bits={bit_count} inputs={} public_cells={} real_parts={} input_ones={}",
        kind.name(),
        inputs.len(),
        cells.values.len(),
        real_parts.min(m),
        inputs.iter().filter(|&&bit| bit).count()
    );

    let mut k = 4;
    while (1usize << k) < cells.values.len() + 16 {
        k += 1;
    }
    let start = Instant::now();
    let profile = OpeningProfile { ladder, row_log, recursive_k: 3, query_grinding: 18, final_log: 0 };
    let domain = b"experiment merge proof";
    let key = match mode {
        "native" => AnyKey::Native(
            Key::from_circuit_with_binary(k, &cells.without_witnesses(), domain, None, binary, profile)
                .expect("compile"),
        ),
        "akita" => AnyKey::Akita(
            Fp64Key::from_hinoki(
                Key::from_circuit_with_binary(k, &cells.without_witnesses(), domain, None, binary, profile)
                    .expect("compile"),
            )
            .expect("compile the Akita bridge"),
        ),
        "akita-sep" => AnyKey::Akita(
            Fp64Key::from_circuit_with_separated_binary(
                k,
                &cells.without_witnesses(),
                domain,
                None,
                binary,
                profile,
            )
            .expect("compile the Akita bridge with separated binary columns"),
        ),
        other => panic!("unknown key mode {other}"),
    };
    if let AnyKey::Akita(key) = &key {
        let (arithmetic, total) = key.opening_columns();
        println!("akita packed_words={} arithmetic_columns={arithmetic}/{total}", key.packed_words());
    }
    println!("key_ms={:.1}", start.elapsed().as_secs_f64() * 1e3);

    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut size = 0;
    // EXPERIMENT (upstream merge 4): `HASHONLY_RUNS` sets the number of proofs (2 or more).
    // `HASHONLY_SKIP_VERIFY` skips each verification. With the two variables, the
    // difference of two runs under `/usr/bin/time -l` gives the retired instructions
    // of one proof. This count does not depend on the load of the machine.
    let runs: usize = std::env::var("HASHONLY_RUNS").map_or(6, |text| text.parse().expect("number of runs"));
    assert!(runs >= 2, "the first run is not counted");
    let skip_verify = std::env::var_os("HASHONLY_SKIP_VERIFY").is_some();
    for run in 0..runs {
        let start = Instant::now();
        let proof = key.prove(&cells, &instance, &inputs);
        let p = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        assert!(skip_verify || key.verify(&instance, &proof), "verify");
        let v = start.elapsed().as_secs_f64() * 1e3;
        if run == 0 && !skip_verify {
            let mut wrong = instance.clone();
            wrong[limbs] += Fp::one();
            assert!(!key.verify(&wrong, &proof), "a wrong credential must fail");
            // EXPERIMENT (upstream merge 3): write the first proof to a file, or
            // verify a proof that another build wrote.
            if let Some(path) = std::env::var_os("HASHONLY_PROOF_OUT") {
                std::fs::write(path, &proof).expect("write the proof");
            }
            if let Some(path) = std::env::var_os("HASHONLY_PROOF_IN") {
                let other = std::fs::read(path).expect("read the proof");
                println!("foreign proof bytes={} accepted={}", other.len(), key.verify(&instance, &other));
            }
        } else if run != 0 {
            prove.push(p);
            verify.push(v);
        }
        size = proof.len();
        // EXPERIMENT: the digest shows if a change of the prover changes the proof bytes.
        let digest = blake3::hash(&proof).to_hex();
        println!("run={run} bytes={} prove_ms={p:.1} verify_ms={v:.1} proof_blake3={}", proof.len(), &digest[..16]);
    }
    prove.sort_by(|a, b| a.partial_cmp(b).unwrap());
    verify.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "RESULT parts={m} depth={depth} ladder={ladder} mode={mode} compressions={compressions} binary_bits={bit_count} bytes={size} prove_ms_median={:.1} verify_ms_median={:.1} peak_rss_mb={:.0} hash={} hashes={hashes} permutations={permutations}",
        prove[prove.len() / 2],
        verify[verify.len() / 2],
        peak_rss() as f64 / 1048576.0,
        kind.name()
    );
}
