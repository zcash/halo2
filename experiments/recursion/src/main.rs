//! EXPERIMENT: a statement with the work of a Hinoki verifier, built from
//! the gadgets of this crate. The parts and their sizes come from the
//! command line. The inputs satisfy the statement.
//!
//! This is not a verifier of a real proof. The checks are not wired to the
//! bytes of an inner proof: each part has its own pseudo-random inputs.
//!
//! Arguments, each `name=value`:
//! - `compressions=N`: a transcript of exchange rounds (absorb two field
//!   elements, check a work nonce, squeeze a challenge) until the part has
//!   at least N BLAKE3 compressions.
//! - `rounds=N`: exactly N such rounds. `round_bytes=B`: each round absorbs
//!   B more bytes.
//! - `nodes=N`: a chain of N Merkle node hashes.
//! - `hash_l=`, `hash_n=`, `hash_t=`: the same choice for one role: the
//!   Merkle leaves, the Merkle nodes, and the transcript with the long hash.
//! - `hash=blake3|sha3`: the hash of the transcript, of the long hash and of
//!   the Merkle trees. `blake3` is bit gates. `sha3` is Keccak by GKR: the
//!   transcript is one sponge (`native::Sponge`), a round is one permutation.
//! - `transcript=running|chained`: the format of the transcript. `running`
//!   is the native format without switches. `chained` is the format of the
//!   switch `rtx`.
//! - `challenges=N`: N more challenges squeezed one after the other.
//! - `works=N`: N more work checks of 2 bits, one after the other.
//! - `capped=AxLxDxC,...`: A openings of rows of L bytes in one real Merkle
//!   tree of depth D, with full paths below a cap of `2^C` nodes. The cap
//!   is hashed to the root one time.
//! - `blocks=N`: one derive-key hash of N input blocks of 64 bytes.
//! - `openings=AxLxD,...`: A Merkle openings with a leaf of L bytes and depth D.
//! - `rounds2=N`: N quadratic sumcheck round checks.
//! - `rounds3=N`: N GKR round checks, with a layer end after each 20 rounds.
//! - `folds=AxL`: A folds of an opened row of L lanes with one fold basis.
//! - `products=N`: N more products in GF(2^128).
//! - `permutations=N`: N Keccak-f[1600] permutations by GKR, each with 1600
//!   input bits of its own.
//! - `additions=0|1`: BLAKE3 additions as bit gates (0) or as word additions (1).
//! - `fraction=F`: multiply each count by F.
//! - `ladder=...`, `runs=N` (0 builds the circuit and stops), `grinding=N`.
use std::time::Instant;

use halo2_proofs::plonk::bitz::{
    gf128_mul, keccak_f1600, recursion_api::NativeTranscript, GfLinear,
};
use pasta_curves::pallas::Base as Fp;
use recursion::{
    field,
    merkle::{self, HashKind},
    native::{self, sample, sample_bytes},
    sha3::{self, Sponge},
    statement::{Public, Statement},
    sumcheck,
    transcript::{ChainedTranscript, Challenger, Transcript},
    Circuit, GadgetError,
};

/// The counts of a circuit at one point of its construction.
#[derive(Clone, Copy, Default)]
struct Counts {
    bits: usize,
    rows: usize,
    compressions: usize,
    permutations: usize,
}

impl Counts {
    fn of(circuit: &Circuit) -> Self {
        Self {
            bits: circuit.builder.bit_count(),
            rows: circuit.builder.gf_row_count(),
            compressions: circuit.compressions,
            permutations: circuit.builder.keccak_count(),
        }
    }

    /// Print what a part added since `before`.
    fn report(self, name: &str, units: usize, before: Self) {
        println!(
            "part={name} units={units} bits={} gf_rows={} compressions={} permutations={}",
            self.bits - before.bits,
            self.rows - before.rows,
            self.compressions - before.compressions,
            self.permutations - before.permutations
        );
    }
}

fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the structure for the calling process.
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init().ru_maxrss as u64
    }
}

struct Arguments {
    hash_l: HashKind,
    hash_n: HashKind,
    hash_t: HashKind,
    rounds: usize,
    round_bytes: usize,
    nodes: usize,
    compressions: usize,
    chained: bool,
    challenges: usize,
    works: usize,
    blocks: usize,
    openings: Vec<(usize, usize, usize)>,
    capped: Vec<(usize, usize, usize, usize)>,
    rounds2: usize,
    rounds3: usize,
    folds: (usize, usize),
    products: usize,
    permutations: usize,
    additions: bool,
    ladder: String,
    runs: usize,
    grinding: usize,
}

fn arguments() -> Arguments {
    let mut a = Arguments {
        hash_l: HashKind::Blake3,
        hash_n: HashKind::Blake3,
        hash_t: HashKind::Blake3,
        rounds: 0,
        round_bytes: 0,
        nodes: 0,
        compressions: 0,
        chained: false,
        challenges: 0,
        works: 0,
        blocks: 0,
        openings: Vec::new(),
        capped: Vec::new(),
        rounds2: 0,
        rounds3: 0,
        folds: (0, 16),
        products: 0,
        permutations: 0,
        additions: false,
        ladder: "beep:6-8".into(),
        runs: 6,
        grinding: 18,
    };
    let mut fraction = 1.0f64;
    let triple = |text: &str| {
        let parts: Vec<usize> = text
            .split('x')
            .map(|n| n.parse().expect("a number"))
            .collect();
        (parts[0], parts[1], parts[2])
    };
    for argument in std::env::args().skip(1) {
        let (name, value) = argument.split_once('=').expect("arguments are name=value");
        let number = || value.parse::<usize>().expect("a number");
        match name {
            "hash" | "hash_l" | "hash_n" | "hash_t" => {
                let kind = match value {
                    "blake3" => HashKind::Blake3,
                    "sha3" => HashKind::Sha3,
                    _ => panic!("a hash is blake3 or sha3"),
                };
                if name != "hash_n" && name != "hash_t" {
                    a.hash_l = kind;
                }
                if name != "hash_l" && name != "hash_t" {
                    a.hash_n = kind;
                }
                if name != "hash_l" && name != "hash_n" {
                    a.hash_t = kind;
                }
            }
            "rounds" => a.rounds = number(),
            "round_bytes" => a.round_bytes = number(),
            "nodes" => a.nodes = number(),
            "compressions" => a.compressions = number(),
            "challenges" => a.challenges = number(),
            "works" => a.works = number(),
            "transcript" => {
                a.chained = match value {
                    "chained" => true,
                    "running" => false,
                    _ => panic!("transcript=running or transcript=chained"),
                }
            }
            "capped" => {
                a.capped = value
                    .split(',')
                    .map(|text| {
                        let parts: Vec<usize> = text
                            .split('x')
                            .map(|n| n.parse().expect("a number"))
                            .collect();
                        (parts[0], parts[1], parts[2], parts[3])
                    })
                    .collect();
            }
            "blocks" => a.blocks = number(),
            "openings" => a.openings = value.split(',').map(triple).collect(),
            "rounds2" => a.rounds2 = number(),
            "rounds3" => a.rounds3 = number(),
            "folds" => {
                let (count, lanes) = value.split_once('x').expect("folds=AxL");
                a.folds = (
                    count.parse().expect("a number"),
                    lanes.parse().expect("a number"),
                );
            }
            "products" => a.products = number(),
            "permutations" => a.permutations = number(),
            "additions" => a.additions = number() != 0,
            "fraction" => fraction = value.parse().expect("a fraction"),
            "ladder" => a.ladder = value.into(),
            "runs" => a.runs = number(),
            "grinding" => a.grinding = number(),
            _ => panic!("unknown argument {name}"),
        }
    }
    let scale = |count: &mut usize| *count = (*count as f64 * fraction).round() as usize;
    scale(&mut a.compressions);
    scale(&mut a.rounds);
    scale(&mut a.nodes);
    scale(&mut a.challenges);
    scale(&mut a.works);
    scale(&mut a.blocks);
    scale(&mut a.rounds2);
    scale(&mut a.rounds3);
    scale(&mut a.folds.0);
    scale(&mut a.products);
    scale(&mut a.permutations);
    for opening in &mut a.openings {
        scale(&mut opening.0);
    }
    for opening in &mut a.capped {
        scale(&mut opening.0);
    }
    println!(
        "workload fraction={fraction} hash_l={:?} hash_n={:?} hash_t={:?} transcript={} compressions={} rounds={} round_bytes={} challenges={} works={} blocks={} openings={:?} capped={:?} nodes={} rounds2={} rounds3={} folds={:?} products={} permutations={} additions={}",
        a.hash_l,
        a.hash_n,
        a.hash_t,
        if a.chained { "chained" } else { "running" },
        a.compressions, a.rounds, a.round_bytes, a.challenges, a.works, a.blocks, a.openings, a.capped, a.nodes, a.rounds2, a.rounds3, a.folds, a.products, a.permutations, a.additions
    );
    assert!(
        a.hash_t == HashKind::Blake3 || a.compressions == 0,
        "with hash_t=sha3 give rounds=N, not compressions=N"
    );
    assert!(
        a.hash_t == HashKind::Blake3 || (!a.chained && a.works == 0),
        "transcript=chained and works=N are BLAKE3 parts"
    );
    a
}

/// Publish the value of a form as a public word.
fn publish(
    circuit: &mut Circuit,
    public: &mut Public,
    form: &GfLinear,
    value: u128,
) -> Result<(), GadgetError> {
    let word = circuit.builder.gf_assign(form)?;
    let bits = circuit.builder.gf_bits(&word)?;
    public.publish(circuit, &bits, value)
}

/// The leaf hash of a row with the hash of the given kind.
fn native_leaf(kind: HashKind, row: &[u8]) -> [u8; 32] {
    match kind {
        HashKind::Blake3 => blake3::derive_key(merkle::LEAF_DOMAIN, row),
        HashKind::Sha3 => native::sha3_tagged(sha3::LEAF_TAG, &[row]),
    }
}

fn build(a: &Arguments) -> Result<(Circuit, Public), GadgetError> {
    let mut circuit = Circuit::new(a.additions);
    let mut public = Public::default();
    let mut next = 0u64;
    let mut fresh = || {
        next += 1;
        sample(next)
    };

    // Part 1: the transcript. Each step is one round of the opening
    // exchange. The challenges feed the round checks of part 3.
    const DOMAIN: &str = "recursion experiment workload";
    let sha3 = a.hash_t == HashKind::Sha3;
    let (mut native, mut transcript): (_, Box<dyn Challenger>) = if a.chained {
        (
            NativeTranscript::chained(DOMAIN),
            Box::new(ChainedTranscript::with_domain(DOMAIN)),
        )
    } else {
        (
            NativeTranscript::with_domain(DOMAIN),
            Box::new(Transcript::with_domain(DOMAIN)),
        )
    };
    let mut native_sponge = native::Sponge::new(DOMAIN.as_bytes());
    let mut sponge = Sponge::new(&mut circuit, DOMAIN.as_bytes())?;
    let mut rounds: Vec<([GfLinear; 3], [u128; 3])> = Vec::new();
    let before = Counts::of(&circuit);
    while rounds.len() < a.rounds || circuit.compressions - before.compressions < a.compressions {
        let sent = [fresh(), fresh()];
        let more = sample_bytes(u64::MAX / 2 + rounds.len() as u64, a.round_bytes);
        let mut words = Vec::new();
        for value in sent {
            let word = circuit.input_word(value)?;
            if sha3 {
                native_sponge.absorb(&value.to_le_bytes());
                sponge.absorb_word(&mut circuit, &word)?;
            } else {
                native.absorb(&value.to_le_bytes());
                transcript.absorb_word(&mut circuit, &word)?;
            }
            words.push(GfLinear::word(&word));
        }
        if !more.is_empty() {
            let wires = circuit.input_bytes(&more)?;
            if sha3 {
                native_sponge.absorb(&more);
                sponge.absorb(&mut circuit, &wires)?;
            } else {
                native.absorb(&more);
                transcript.absorb(&mut circuit, &wires)?;
            }
        }
        // One challenge has two work bits (`Exchange::challenge`).
        let (x, challenge) = if sha3 {
            let (nonce, x) = native_sponge.grind(2, 1);
            let wires = circuit.input_bytes(&nonce.to_le_bytes())?;
            (
                x[0],
                sponge.challenge(&mut circuit, &wires, 2, 1)?.remove(0),
            )
        } else {
            let nonce = native.grind(2);
            let x = native.field();
            let wires = circuit.input_bytes(&nonce.to_le_bytes())?;
            let challenge = transcript
                .exchange_challenge(&mut circuit, &wires, 1)?
                .remove(0);
            (x, challenge)
        };
        rounds.push((
            [words.remove(0), words.remove(0), GfLinear::word(&challenge)],
            [sent[0], sent[1], x],
        ));
    }
    Counts::of(&circuit).report("transcript_rounds", rounds.len(), before);

    let before = Counts::of(&circuit);
    for _ in 0..a.challenges {
        let (x, challenge) = if sha3 {
            (native_sponge.field(), sponge.field(&mut circuit)?)
        } else {
            (native.field(), transcript.field(&mut circuit)?)
        };
        rounds.push((
            [
                GfLinear::constant(1),
                GfLinear::constant(2),
                GfLinear::word(&challenge),
            ],
            [1, 2, x],
        ));
    }
    Counts::of(&circuit).report("challenges", a.challenges, before);

    let before = Counts::of(&circuit);
    for _ in 0..a.works {
        let nonce = native.grind(2);
        let wires = circuit.input_bytes(&nonce.to_le_bytes())?;
        transcript.check_work(&mut circuit, &wires, 2)?;
    }
    Counts::of(&circuit).report("works", a.works, before);
    if a.compressions + a.rounds + a.challenges + a.works > 0 {
        // The last state of the transcript is public.
        let (value, word) = if sha3 {
            (native_sponge.field(), sponge.field(&mut circuit)?)
        } else {
            (native.field(), transcript.field(&mut circuit)?)
        };
        let bits = circuit.builder.gf_bits(&word)?;
        public.publish(&mut circuit, &bits, value)?;
    }

    // One long hash: each compression has a block of input wires.
    if a.blocks > 0 {
        const CONTEXT: &str = "recursion experiment blocks";
        let before = Counts::of(&circuit);
        let message = sample_bytes(u64::MAX, 64 * a.blocks);
        let wires = circuit.input_bytes(&message)?;
        let (digest, output) = if sha3 {
            (
                native::sha3_256(&message),
                sha3::sha3_256(&mut circuit, &wires)?,
            )
        } else {
            (
                blake3::derive_key(CONTEXT, &message),
                recursion::blake3::derive_key(&mut circuit, CONTEXT, &wires, 32)?,
            )
        };
        let value = u128::from_le_bytes(digest[..16].try_into().expect("16 bytes"));
        public.publish(&mut circuit, &output[..128], value)?;
        Counts::of(&circuit).report("blocks", a.blocks, before);
    }

    // Part 2: the Merkle openings. Each has its own row, path and root.
    for &(count, leaf_bytes, depth) in &a.openings {
        let before = Counts::of(&circuit);
        for i in 0..count {
            let seed = (depth * 1_000_000 + leaf_bytes * 1_000 + i) as u64;
            let row = sample_bytes(seed, leaf_bytes);
            let position = (sample(seed) as usize) & ((1 << depth) - 1);
            let siblings: Vec<[u8; 32]> = (0..depth as u64)
                .map(|level| {
                    sample_bytes(seed ^ ((level + 1) << 40), 32)
                        .try_into()
                        .expect("32 bytes")
                })
                .collect();
            let leaf = native_leaf(a.hash_l, &row);
            let root = native::path_root_with(a.hash_n, leaf, position, &siblings);
            let row = circuit.input_bytes(&row)?;
            let position_bits = (0..depth)
                .map(|level| circuit.input_bit((position >> level) & 1 != 0))
                .collect::<Result<Vec<_>, _>>()?;
            let siblings = siblings
                .iter()
                .map(|sibling| circuit.input_bytes(sibling))
                .collect::<Result<Vec<_>, _>>()?;
            let root = circuit.input_bytes(&root)?;
            let leaf = merkle::leaf_hash_with(a.hash_l, &mut circuit, &row, None)?;
            let computed =
                merkle::path_root_with(a.hash_n, &mut circuit, &leaf, &position_bits, &siblings)?;
            circuit.assert_equal(&computed, &root)?;
        }
        circuit.flush_zeros()?;
        Counts::of(&circuit).report(&format!("openings_{leaf_bytes}x{depth}"), count, before);
    }

    // A chain of Merkle node hashes: each node has the hash before it and
    // a new sibling. The position is fixed.
    if a.nodes > 0 {
        let before = Counts::of(&circuit);
        let leaf: [u8; 32] = sample_bytes(u64::MAX / 3, 32).try_into().expect("32 bytes");
        let siblings: Vec<[u8; 32]> = (0..a.nodes as u64)
            .map(|i| {
                sample_bytes(u64::MAX / 3 - 1 - i, 32)
                    .try_into()
                    .expect("32 bytes")
            })
            .collect();
        let root = native::path_root_with(a.hash_n, leaf, 0, &siblings);
        let mut current = circuit.input_bytes(&leaf)?;
        for sibling in &siblings {
            let sibling = circuit.input_bytes(sibling)?;
            current = merkle::node_hash_with(a.hash_n, &mut circuit, &current, &sibling)?;
        }
        let value = u128::from_le_bytes(root[..16].try_into().expect("16 bytes"));
        public.publish(&mut circuit, &current[..128], value)?;
        Counts::of(&circuit).report("nodes", a.nodes, before);
    }

    // Part 2b: openings in one real tree, with full paths below a cap.
    for &(count, leaf_bytes, depth, cap_log) in &a.capped {
        let before = Counts::of(&circuit);
        let seed = ((depth * 1_000 + leaf_bytes) as u64) << 32;
        let row = |position: usize| sample_bytes(seed + position as u64, leaf_bytes);
        let tree = native::Tree::with_nodes(a.hash_n, depth, |position| {
            native_leaf(a.hash_l, &row(position))
        });
        // The cap and the root are inputs. The cap hashes to the root.
        let cap = tree
            .cap(cap_log)
            .iter()
            .map(|node| circuit.input_bytes(node))
            .collect::<Result<Vec<_>, _>>()?;
        let root = circuit.input_bytes(&tree.root())?;
        let computed = merkle::cap_root_with(a.hash_n, &mut circuit, &cap)?;
        circuit.assert_equal(&computed, &root)?;
        for i in 0..count {
            // A position can repeat, as in the proof with a fixed shape.
            let position = (sample(seed + (1 << 31) + i as u64) as usize) & ((1 << depth) - 1);
            let row = circuit.input_bytes(&row(position))?;
            let position_bits = (0..depth)
                .map(|level| circuit.input_bit((position >> level) & 1 != 0))
                .collect::<Result<Vec<_>, _>>()?;
            let siblings = tree
                .path(position, depth - cap_log)
                .iter()
                .map(|sibling| circuit.input_bytes(sibling))
                .collect::<Result<Vec<_>, _>>()?;
            merkle::open_row_below_cap_with(
                a.hash_l,
                a.hash_n,
                &mut circuit,
                &row,
                None,
                &position_bits,
                &siblings,
                &cap,
            )?;
        }
        circuit.flush_zeros()?;
        Counts::of(&circuit).report(
            &format!("capped_{leaf_bytes}x{depth}x{cap_log}"),
            count,
            before,
        );
    }

    // Part 3: the round checks. Without a transcript part, the sent values
    // and the challenges are input words.
    let mut round =
        |circuit: &mut Circuit, i: usize| -> Result<([GfLinear; 3], [u128; 3]), GadgetError> {
            if rounds.is_empty() {
                let values = [fresh(), fresh(), fresh()];
                let mut forms = Vec::new();
                for value in values {
                    forms.push(GfLinear::word(&circuit.input_word(value)?));
                }
                Ok((forms.try_into().map_err(|_| GadgetError::Shape)?, values))
            } else {
                Ok(rounds[i % rounds.len()].clone())
            }
        };
    let before = Counts::of(&circuit);
    let mut claim_value = sample(u64::MAX);
    let mut claim = GfLinear::constant(claim_value);
    for i in 0..a.rounds2 {
        let ([c0, c2, x], [v0, v2, vx]) = round(&mut circuit, i)?;
        claim = sumcheck::quadratic_round(&mut circuit, &claim, &c0, &c2, &x)?;
        claim_value = v0 ^ gf128_mul(vx, claim_value ^ gf128_mul(vx ^ 1, v2));
    }
    Counts::of(&circuit).report("rounds2", a.rounds2, before);

    let before = Counts::of(&circuit);
    let mut y_value = sample(u64::MAX - 1);
    let mut y = GfLinear::constant(y_value);
    for i in 0..a.rounds3 {
        let ([endpoint, high, x], [ve, vh, vx]) = round(&mut circuit, i)?;
        let inverse_value = native::inverse(y_value);
        let inverse = GfLinear::word(&circuit.input_word(inverse_value)?);
        claim = sumcheck::gkr_round(&mut circuit, &claim, &endpoint, &high, &x, &y, &inverse)?;
        let prior = gf128_mul(vx, inverse_value);
        claim_value = gf128_mul(prior, claim_value ^ gf128_mul(1 ^ y_value, ve))
            ^ gf128_mul(1 ^ vx, ve ^ gf128_mul(vx, vh));
        (y, y_value) = (x.clone(), vx);
        if i % 20 == 19 && claim_value != 0 {
            // The end of a layer: two children with the claim as product.
            let left_value = sample(u64::MAX - 2 - i as u64);
            let right_value = gf128_mul(claim_value, native::inverse(left_value));
            let left = GfLinear::word(&circuit.input_word(left_value)?);
            let right = GfLinear::word(&circuit.input_word(right_value)?);
            claim = sumcheck::gkr_layer_end(&mut circuit, &claim, &left, &right, &x)?;
            claim_value = gf128_mul(1 ^ vx, left_value) ^ gf128_mul(vx, right_value);
        }
    }
    Counts::of(&circuit).report("rounds3", a.rounds3, before);
    if a.rounds2 + a.rounds3 > 0 {
        publish(&mut circuit, &mut public, &claim, claim_value)?;
    }

    // Part 4: folds of opened rows with one fold basis.
    let (folds, lanes) = a.folds;
    if folds > 0 {
        let before = Counts::of(&circuit);
        let point_values: Vec<u128> = (0..lanes.ilog2()).map(|_| fresh()).collect();
        let mut point = Vec::new();
        for &value in &point_values {
            point.push(GfLinear::word(&circuit.input_word(value)?));
        }
        let basis = field::eq_table(&mut circuit, &point)?;
        let basis_values = halo2_proofs::plonk::bitz::recursion_api::equality_table(&point_values);
        Counts::of(&circuit).report("fold_basis", 1, before);
        let before = Counts::of(&circuit);
        let mut sum = GfLinear::default();
        let mut sum_value = 0;
        for _ in 0..folds {
            let mut row = Vec::new();
            for weight in &basis_values {
                let value = fresh();
                row.push(GfLinear::word(&circuit.input_word(value)?));
                sum_value ^= gf128_mul(value, *weight);
            }
            sum = sum.plus(&field::fold_row(&mut circuit, &row, &basis)?)?;
        }
        Counts::of(&circuit).report(&format!("folds_{lanes}"), folds, before);
        publish(&mut circuit, &mut public, &sum, sum_value)?;
    }

    // Part 5: more products. Each step is `acc = acc * (acc + w) + r` with
    // one of 16 input words `w`: 128 witness bits for each product.
    if a.products > 0 {
        let before = Counts::of(&circuit);
        let mut pool = Vec::new();
        for _ in 0..16 {
            let value = fresh();
            pool.push((GfLinear::word(&circuit.input_word(value)?), value));
        }
        let (r, r_value) = pool[0].clone();
        let (mut acc, mut acc_value) = pool[1].clone();
        for i in 0..a.products {
            let (word, value) = &pool[i % pool.len()];
            acc = field::mul_add(&mut circuit, &acc, &acc.clone().plus(word)?, &r)?;
            acc_value = gf128_mul(acc_value, acc_value ^ value) ^ r_value;
        }
        Counts::of(&circuit).report("products", a.products, before);
        publish(&mut circuit, &mut public, &acc, acc_value)?;
    }

    // Part 6: Keccak permutations by GKR. Each has its own input bits.
    if a.permutations > 0 {
        let before = Counts::of(&circuit);
        let mut last = (Vec::new(), 0);
        for i in 0..a.permutations {
            let bytes = sample_bytes(u64::MAX - 7 - i as u64, 200);
            let wires = circuit.input_bytes(&bytes)?;
            let output = circuit.builder.keccak_f1600(&wires)?;
            let mut state: [u64; 25] = std::array::from_fn(|lane| {
                u64::from_le_bytes(bytes[8 * lane..][..8].try_into().expect("8 bytes"))
            });
            keccak_f1600(&mut state);
            last = (output, u128::from(state[0]) | (u128::from(state[1]) << 64));
        }
        Counts::of(&circuit).report("permutations", a.permutations, before);
        public.publish(&mut circuit, &last.0[..128], last.1)?;
    }
    Ok((circuit, public))
}

fn main() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", "1");
    }
    let a = arguments();
    let start = Instant::now();
    let (mut circuit, mut public) = build(&a).expect("build");
    if public.values().is_empty() {
        // The Pallas side needs one cell.
        publish(&mut circuit, &mut public, &GfLinear::constant(7), 7).expect("publish");
    }
    let (bits, rows, compressions, permutations) = (
        circuit.builder.bit_count(),
        circuit.builder.gf_row_count(),
        circuit.compressions,
        circuit.builder.keccak_count(),
    );
    println!(
        "circuit before_zero_rows binary_bits={bits} gf_rows={rows} compressions={compressions} inputs={} build_ms={:.1} limit_bits={} of_limit={:.3}",
        circuit.inputs.len(),
        start.elapsed().as_secs_f64() * 1e3,
        1usize << 25,
        bits as f64 / (1usize << 25) as f64
    );
    if a.runs == 0 {
        let (binary, _) = circuit.finish().expect("finish");
        println!(
            "circuit binary_bits={} gf_rows={} and_gates={} word_additions={}",
            binary.bit_count(),
            binary.gf_row_count(),
            binary.and_gate_count(),
            binary.word_addition_count()
        );
        return;
    }
    let start = Instant::now();
    let statement = Statement::compile(circuit, &public, &a.ladder, a.grinding).expect("compile");
    let counts = statement.counts;
    println!(
        "circuit binary_bits={} gf_rows={} and_gates={} word_additions={} key_ms={:.1}",
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.word_additions,
        start.elapsed().as_secs_f64() * 1e3
    );

    let mut prove = Vec::new();
    let mut verify = Vec::new();
    let mut size = 0;
    for run in 0..a.runs {
        let start = Instant::now();
        let proof = statement.prove().expect("prove");
        let p = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        assert!(statement.verify(&statement.instance, &proof), "verify");
        let v = start.elapsed().as_secs_f64() * 1e3;
        if run == 0 {
            for cell in 0..statement.instance.len() {
                let mut wrong = statement.instance.clone();
                wrong[cell] += Fp::from(1);
                assert!(
                    !statement.verify(&wrong, &proof),
                    "a wrong public word must fail"
                );
            }
        }
        if run > 0 || a.runs == 1 {
            prove.push(p);
            verify.push(v);
        }
        size = proof.len();
        println!(
            "run={run} bytes={} prove_ms={p:.1} verify_ms={v:.1}",
            proof.len()
        );
    }
    prove.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    verify.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    println!(
        "RESULT workload ladder={} additions={} binary_bits={} gf_rows={} and_gates={} word_additions={} compressions={compressions} bytes={size} prove_ms_median={:.1} verify_ms_median={:.1} peak_rss_mb={:.0} permutations={permutations}",
        a.ladder,
        u8::from(a.additions),
        counts.bits,
        counts.gf_rows,
        counts.and_gates,
        counts.word_additions,
        prove[prove.len() / 2],
        verify[verify.len() / 2],
        peak_rss() as f64 / 1048576.0
    );
}
