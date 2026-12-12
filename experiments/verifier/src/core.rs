//! The verifier core of the clear profile over wires: the steps of
//! `Key::core` (`proof/deferred.rs`) and of `Opening::verify_core`
//! (`pcs/deferred.rs`), in their order.
//!
//! This file has the four transcripts and each check over GF(2^128). The
//! Pallas checks and the row images of the lift are in `pallas.rs`. They
//! read the bytes that this file collects in `PallasTrace`.

use halo2_proofs::plonk::bitz::recursion_api::KeyLayout;
use recursion::{GadgetError, WORD_BITS};

use crate::{
    beep::{self, PackedClaim},
    dual::{Bytes, Gf, Reader, Tx, V},
    exps::{self, ExpOut},
    keccak::{self, KeccakOut},
    lift, map,
};

/// The number of slices of the ring switch, as a logarithm (`PACKING_LOG`).
const PACKING_LOG: usize = 7;
/// The number of integer folds of the lift (`ARITHMETIC_FOLDS`).
pub const FOLDS: usize = 3;
/// The logarithm of the fold lanes of the product trees (`FOLD_LOG`).
const FOLD_LOG: usize = 2;

/// One round of a sumcheck over the Pallas field: the two coefficients
/// (32 bytes each) and the 64 challenge bytes.
pub struct PallasRound {
    pub coefficients: [Bytes; 2],
    pub challenge: Bytes,
}

/// The bytes of the Pallas side of the circuit transcript. Each
/// challenge is 64 bytes that the verifier reduces modulo the field.
pub struct PallasTrace {
    /// The public inputs of the inner statement: 32 bytes for each cell.
    pub instance: Vec<Vec<Bytes>>,
    /// The batch point of the equations.
    pub tau: Vec<Bytes>,
    pub linear: Bytes,
    pub product_rounds: Vec<PallasRound>,
    pub product_values: [Bytes; 2],
    pub eta: Bytes,
    pub bit_rounds: Vec<PallasRound>,
    /// The values of `deferp`: the constant and the bit weight.
    pub claimed: Option<[Bytes; 2]>,
    pub evaluation: Bytes,
}

/// The claim on the gate matrix that the core leaves open
/// (`GateClaim` in `proof/binary/deferred.rs`).
pub struct GateClaim {
    pub z: Vec<Gf>,
    pub rho: Vec<Gf>,
    pub eta: Gf,
    /// The point of the ring-switch sumcheck.
    pub point: Vec<Gf>,
    /// The batch challenge of the binary claim.
    pub scale: Gf,
    /// The value of all bit weights at the point, as the proof claims it.
    /// The claim value is this value plus the weight of the lift.
    pub weight: Gf,
    /// The constant of the gate projection, as the proof claims it. For a
    /// key with product rows or Keccak permutations it is the sum of the
    /// constants of the gates, of the rows and of the permutations.
    pub constant: Gf,
    /// The challenges of the product-row sumcheck, for a key with rows.
    pub rows: Option<RowPoint>,
    /// The challenges of the Keccak proof and its open equations, for a
    /// key with Keccak permutations.
    pub keccak: Option<KeccakOut>,
    /// The challenges of the proof of the exponent rows, for a key with
    /// exponent rows.
    pub exps: Option<ExpOut>,
}

/// The challenges of the product-row sumcheck (`RowPoint` in
/// `proof/gf_rows/deferred.rs`).
#[derive(Clone)]
pub struct RowPoint {
    /// The batch point of the rows.
    pub tau: Vec<Gf>,
    /// The point of the row sumcheck.
    pub r: Vec<Gf>,
    /// The challenge that joins the three terminal claims.
    pub eta: Gf,
}

/// The values of the lift that the Pallas side must check.
pub struct LiftTrace {
    /// The fold sums: `FOLDS` lists of one sum (16 bytes) for each column.
    pub sums: Vec<Vec<Bytes>>,
    /// The end point of the product trees: columns, fold lanes, rows.
    pub point: Vec<Gf>,
}

/// The result of the core.
pub struct Core {
    pub pallas: PallasTrace,
    pub gates: GateClaim,
    pub lift: LiftTrace,
    /// The digest of the circuit transcript that starts the opening.
    pub context: Bytes,
    /// The native values of the claim that BEEP opens.
    pub opening: OpeningInputs,
}

/// The inputs of the BEEP opening. A circuit for the opening part alone
/// takes them as private inputs.
#[derive(Clone, Debug)]
pub struct OpeningInputs {
    pub context: Vec<u8>,
    pub point: Vec<u128>,
    pub batch_point: Vec<u128>,
    pub target: u128,
}

/// The start of an opening exchange (`Opening::exchange` in `pcs.rs`).
fn exchange(
    v: &mut V,
    layout: &KeyLayout,
    domain: &str,
    context: &Bytes,
    root: &Bytes,
    binding: &Bytes,
) -> Result<Tx, GadgetError> {
    let mut tx = Tx::new(v, domain)?;
    tx.absorb(v, context)?;
    tx.absorb(v, root)?;
    tx.absorb(v, binding)?;
    tx.absorb_constant(v, &[layout.rows_log as u8, layout.columns_log as u8])?;
    tx.absorb_constant(v, &layout.beep.frame)?;
    if layout.compact_work {
        tx.absorb_constant(v, b"compact opening work v1")?;
    }
    if let Some(lift) = &layout.sparse {
        tx.absorb_constant(v, b"sparse lift v1")?;
        tx.absorb_constant(v, &lift.frame)?;
    }
    Ok(tx)
}

/// A work nonce of the opening exchange as 8 bytes. A compact nonce has
/// 2 bytes in the proof. The transcript absorbs 8 bytes.
fn exchange_nonce(layout: &KeyLayout, proof: &mut Reader) -> Result<Bytes, GadgetError> {
    if layout.compact_work {
        Ok(proof.take(2)?.concat(&Bytes::constant(&[0; 6])))
    } else {
        proof.take(8)
    }
}

/// Read one element of GF(2^128) and absorb it.
fn sent(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    let (value, bytes) = proof.gf(v)?;
    tx.absorb(v, &bytes)?;
    Ok(value)
}

/// A quadratic round: `c0 + x * (claim + (x + 1) * c2)`. Two rows.
fn quadratic(v: &mut V, claim: &Gf, c0: &Gf, c2: &Gf, x: &Gf) -> Result<Gf, GadgetError> {
    let x_one = v.plus_one(x)?;
    let high = v.mul(&x_one, c2)?;
    let inner = v.add(claim, &high)?;
    v.mul_add(x, &inner, c0)
}

/// Run the core on the proof bytes. `instance` holds the public inputs of
/// the inner statement, 32 bytes for each cell.
pub fn verify(
    v: &mut V,
    layout: &KeyLayout,
    instance: &[Vec<Bytes>],
    proof: &Bytes,
) -> Result<Core, GadgetError> {
    let [reduction_len, opening_len] =
        map::stream_lengths(layout).map_err(|_| GadgetError::Shape)?;
    let mut proof = Reader::borrowed(proof);
    let root = proof.take(32)?;
    let binding = proof.take(32)?;

    // The circuit transcript (`Key::transcript`).
    let mut tx = Tx::new(v, recursion::transcript::CIRCUIT_DOMAIN)?;
    tx.absorb_constant(v, &layout.domain)?;
    // The digest of the child key: a constant, or wires for a step of a
    // line (the step makes them public).
    match v.key_digest.clone() {
        Some(digest) => tx.absorb(v, &digest)?,
        None => tx.absorb_constant(v, &layout.digest)?,
    }
    tx.absorb_constant(v, &(layout.rows_log as u64).to_le_bytes())?;
    if instance.len() != layout.instance_columns {
        return Err(GadgetError::Shape);
    }
    for column in instance {
        tx.absorb_constant(v, &(column.len() as u64).to_le_bytes())?;
        for value in column {
            tx.absorb(v, value)?;
        }
    }
    tx.absorb(v, &root)?;
    tx.absorb_constant(v, &layout.beep.frame)?;
    if let Some(lift) = &layout.sparse {
        tx.absorb_constant(v, b"sparse lift v1")?;
        tx.absorb_constant(v, &lift.frame)?;
    }
    tx.absorb(v, &binding)?;
    tx.circuit_work(v, "batch work", &proof.take(8)?)?;

    // The Pallas side (`Key::pallas_core`): the transcript only.
    let pallas_round = |v: &mut V, tx: &mut Tx, proof: &mut Reader, label: &str| {
        let coefficients = [proof.take(32)?, proof.take(32)?];
        tx.absorb(v, &coefficients[0])?;
        tx.absorb(v, &coefficients[1])?;
        tx.circuit_work(v, label, &proof.take(8)?)?;
        Ok::<_, GadgetError>(PallasRound {
            coefficients,
            challenge: tx.sample(v, 64)?,
        })
    };
    let mut tau = Vec::new();
    for _ in 0..map::arity(layout.equations) {
        tau.push(tx.sample(v, 64)?);
    }
    let linear = proof.take(32)?;
    tx.absorb(v, &linear)?;
    let mut product_rounds = Vec::new();
    for _ in 0..map::arity(layout.products) {
        product_rounds.push(pallas_round(v, &mut tx, &mut proof, "pallas product work")?);
    }
    let product_values = [proof.take(32)?, proof.take(32)?];
    tx.absorb(v, &product_values[0])?;
    tx.absorb(v, &product_values[1])?;
    tx.circuit_work(v, "pallas combine work", &proof.take(8)?)?;
    let pallas_eta = tx.sample(v, 64)?;
    let mut bit_rounds = Vec::new();
    for _ in 0..layout.bit_log {
        bit_rounds.push(pallas_round(v, &mut tx, &mut proof, "pallas bit work")?);
    }
    let claimed = if layout.defers_pallas {
        let values = [proof.take(32)?, proof.take(32)?];
        Some(values)
    } else {
        None
    };
    let pallas_evaluation = proof.take(32)?;
    if let Some(values) = &claimed {
        tx.absorb(v, &values[0])?;
        tx.absorb(v, &values[1])?;
    }
    tx.absorb(v, &pallas_evaluation)?;
    v.part("transcript");

    // The binary gate sumcheck (`BinaryProof::verify_core`).
    tx.circuit_work(v, "binary batch work", &proof.take(8)?)?;
    let z = tx.fields(v, map::arity(layout.gates))?;
    let (gate_linear, bytes) = proof.gf(v)?;
    tx.absorb(v, &bytes)?;
    let mut gate_claim = gate_linear.clone();
    let mut rho = Vec::new();
    for _ in 0..map::arity(layout.gate_products) {
        let c0 = sent(v, &mut tx, &mut proof)?;
        let c2 = sent(v, &mut tx, &mut proof)?;
        tx.circuit_work(v, "binary round work", &proof.take(8)?)?;
        let x = tx.field(v)?;
        v.part("transcript");
        gate_claim = quadratic(v, &gate_claim, &c0, &c2, &x)?;
        v.part("gate sumcheck");
        rho.push(x);
    }
    let left = sent(v, &mut tx, &mut proof)?;
    let right = sent(v, &mut tx, &mut proof)?;
    v.check_mul("binary product end", &left, &right, &gate_claim)?;
    if layout.gate_products == 0 {
        let zero = v.constant(0);
        v.check_eq("binary no product", &left, &zero)?;
        v.check_eq("binary no product", &right, &zero)?;
    }
    tx.circuit_work(v, "binary combine work", &proof.take(8)?)?;
    let gate_eta = tx.field(v)?;
    let (constant, _) = proof.gf(v)?;
    v.part("transcript");
    // target = linear + eta * (left + eta * right) + constant
    let inner = v.mul_add(&gate_eta, &right, &left)?;
    let combined = v.mul_add(&gate_eta, &inner, &gate_linear)?;
    let mut binary_target = v.add(&combined, &constant)?;
    v.part("gate sumcheck");

    // The product-row sumcheck (`GfRowsProof::verify_core`). Its terminal
    // values join the target of the bit gates. The constant of the proof
    // is the sum of the constants of the gates and of the rows.
    let rows = if layout.gf_rows {
        let rounds = map::arity(layout.gf_row_count);
        tx.absorb_constant(v, b"GF word rows v1")?;
        tx.circuit_work(v, "rows batch work", &proof.take(8)?)?;
        let tau = tx.fields(v, rounds)?;
        let linear = sent(v, &mut tx, &mut proof)?;
        let mut claim = linear.clone();
        let mut r = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            let c0 = sent(v, &mut tx, &mut proof)?;
            let c2 = sent(v, &mut tx, &mut proof)?;
            tx.circuit_work(v, "rows round work", &proof.take(8)?)?;
            let x = tx.field(v)?;
            v.part("transcript");
            claim = quadratic(v, &claim, &c0, &c2, &x)?;
            v.part("row sumcheck");
            r.push(x);
        }
        let left = sent(v, &mut tx, &mut proof)?;
        let right = sent(v, &mut tx, &mut proof)?;
        v.check_mul("rows product end", &left, &right, &claim)?;
        tx.circuit_work(v, "rows combine work", &proof.take(8)?)?;
        let eta = tx.field(v)?;
        v.part("transcript");
        // target = eta * (linear + eta * (left + eta * right))
        let inner = v.mul_add(&eta, &right, &left)?;
        let combined = v.mul_add(&eta, &inner, &linear)?;
        let target = v.mul(&eta, &combined)?;
        binary_target = v.add(&binary_target, &target)?;
        v.part("row sumcheck");
        Some(RowPoint { tau, r, eta })
    } else {
        None
    };

    // The GKR of the exponent rows (`GfExpProof::verify_core`), in the
    // same transcript. Its two end claims join the target of the bit
    // gates. The rows have no constant.
    let exps = if layout.gf_exp_count > 0 {
        v.part("transcript");
        let out = exps::exp_core(v, &mut tx, &mut proof, layout.gf_exp_count)?;
        binary_target = v.add(&binary_target, &out.target)?;
        Some(out)
    } else {
        None
    };

    // The Keccak proof (`KeccakProof::verify_core`), in the same
    // transcript. The part of the permutations joins the target of the
    // bit gates. The constant of the proof holds their constant.
    let keccak = if layout.keccak_count > 0 {
        v.part("transcript");
        let out = keccak::keccak_core(v, &mut tx, &mut proof, map::arity(layout.keccak_count))?;
        binary_target = v.add(&binary_target, &out.target)?;
        Some(out)
    } else {
        None
    };

    // The digest that starts the opening (`Key::opening`).
    let context = tx.sample(v, 32)?;
    v.part("transcript");

    // The product reduction (`Lift::verify`).
    let length = proof.take(4)?;
    v.check_bytes(
        "reduction length",
        &length,
        &Bytes::constant(&(reduction_len as u32).to_le_bytes()),
    )?;
    let mut reduction = Reader::new(proof.take(reduction_len)?);
    let mut tx = exchange(
        v,
        layout,
        "Halo2 BitZ product reduction v2",
        &context,
        &root,
        &binding,
    )?;
    let (rows_log, columns_log) = map::lift_grid(layout);
    let mut sums = Vec::with_capacity(FOLDS);
    for _ in 0..FOLDS {
        let mut fold = Vec::with_capacity(1 << columns_log);
        for _ in 0..1usize << columns_log {
            let sum = reduction.take(16)?;
            tx.absorb(v, &sum)?;
            fold.push(sum);
        }
        sums.push(fold);
    }
    let nonce = exchange_nonce(layout, &mut reduction)?;
    let mut point = tx.challenge(v, "lift point work", &nonce, columns_log + FOLD_LOG)?;
    v.part("transcript");
    // The roots `g^sum`. The fourth lane is the constant one.
    // A sum that the core accepts is below `2^sum_bits` (the bound of
    // `Lift::verify`). So the higher bits are zero, and the exponent has
    // `sum_bits` bits.
    let sum_bits = if v.options.short_roots {
        map::fold_sum_bits(layout)
    } else {
        128
    };
    let mut roots = Vec::with_capacity(4 << columns_log);
    for sum in sums.iter().flatten() {
        let exponent = u128::from_le_bytes(sum.value[..].try_into().expect("16 bytes"));
        let low = exponent & (u128::MAX >> (128 - sum_bits));
        v.check_zero(
            "fold sum high bits",
            &sum.wires[map::fold_sum_bits(layout)..],
            exponent >> (map::fold_sum_bits(layout) - 1) >> 1 == 0,
        );
        roots.push(lift::power(v, &sum.wires[..sum_bits], low)?);
    }
    roots.resize(4 << columns_log, v.constant(1));
    let weights = v.eq_table(&point)?;
    let mut claim = v.dot(&roots, &weights)?;
    v.part("lift");
    // The product trees (`reduce_forest` in `pcs/gkr.rs`, coefficient form).
    for _ in 0..rows_log {
        for i in (0..point.len()).rev() {
            let linear = sent(v, &mut tx, &mut reduction)?;
            let high = sent(v, &mut tx, &mut reduction)?;
            let nonce = exchange_nonce(layout, &mut reduction)?;
            let x = tx.challenge(v, "gkr round work", &nonce, 1)?.remove(0);
            v.part("transcript");
            // claim + (x + y) * linear + (x^2 + y) * high
            let y = &point[i];
            let first = v.add(&x, y)?;
            let square = v.mul(&x, &x)?;
            let second = v.add(&square, y)?;
            let partial = v.mul_add(&first, &linear, &claim)?;
            claim = v.mul_add(&second, &high, &partial)?;
            point[i] = x;
            v.part("gkr");
        }
        let left = sent(v, &mut tx, &mut reduction)?;
        let right = sent(v, &mut tx, &mut reduction)?;
        v.check_mul("gkr layer end", &left, &right, &claim)?;
        let nonce = exchange_nonce(layout, &mut reduction)?;
        let next = tx.challenge(v, "gkr layer work", &nonce, 1)?.remove(0);
        v.part("transcript");
        let sum = v.add(&left, &right)?;
        claim = v.mul_add(&next, &sum, &left)?;
        point.push(next);
        v.part("gkr");
    }
    if reduction.remaining() != 0 {
        return Err(GadgetError::Shape);
    }
    let lift_point = point;
    let lift_target = v.plus_one(&claim)?;
    let link = tx.sample(v, 32)?;
    v.part("transcript");

    // The ring switch (`Opening::verify_core`).
    let length = proof.take(4)?;
    v.check_bytes(
        "opening length",
        &length,
        &Bytes::constant(&(opening_len as u32).to_le_bytes()),
    )?;
    let mut opening = Reader::new(proof.take(opening_len)?);
    if proof.remaining() != 0 {
        return Err(GadgetError::Shape);
    }
    let mut tx = exchange(
        v,
        layout,
        "Halo2 BitZ ring switch v1",
        &context,
        &root,
        &binding,
    )?;
    tx.absorb(v, &link)?;
    tx.absorb_gf(v, &lift_target)?;
    tx.absorb_gf(v, &binary_target)?;
    let beta = tx.field(v)?;
    v.part("transcript");
    let mut target = v.mul_add(&beta, &binary_target, &lift_target)?;
    v.part("ring switch");
    let mut point = Vec::with_capacity(layout.rows_log + layout.columns_log);
    for _ in 0..layout.rows_log + layout.columns_log {
        let c0 = sent(v, &mut tx, &mut opening)?;
        let c2 = sent(v, &mut tx, &mut opening)?;
        let nonce = exchange_nonce(layout, &mut opening)?;
        let x = tx
            .challenge(v, "ring switch round work", &nonce, 1)?
            .remove(0);
        v.part("transcript");
        target = quadratic(v, &target, &c0, &c2, &x)?;
        point.push(x);
        v.part("ring switch");
    }
    let weight = sent(v, &mut tx, &mut opening)?;
    let evaluation = sent(v, &mut tx, &mut opening)?;
    v.check_mul("ring switch end", &evaluation, &weight, &target)?;
    let mut slices = Vec::with_capacity(1 << PACKING_LOG);
    for _ in 0..1usize << PACKING_LOG {
        slices.push(sent(v, &mut tx, &mut opening)?);
    }
    let nonce = exchange_nonce(layout, &mut opening)?;
    let batch_point = tx.challenge(v, "slice batch work", &nonce, PACKING_LOG)?;
    let opening_context = tx.sample(v, 32)?;
    v.part("transcript");
    // The value of the 128 lanes at the lane point: bit `i` of each
    // slice, as a word, has the weight eq(lane point, i).
    let (lane_point, packed_point) = point.split_at(PACKING_LOG);
    let lanes = beep::transpose(v, &slices)?;
    let lane_weights = v.eq_table(lane_point)?;
    let reconstructed = v.dot(&lanes, &lane_weights)?;
    v.check_eq("ring switch lanes", &evaluation, &reconstructed)?;
    let batch = v.eq_table(&batch_point)?;
    let packed_target = v.dot(&slices, &batch)?;
    v.part("ring switch");

    let opening_inputs = OpeningInputs {
        context: opening_context.value.clone(),
        point: packed_point.iter().map(|x| x.value).collect(),
        batch_point: batch_point.iter().map(|x| x.value).collect(),
        target: packed_target.value,
    };
    beep::verify(
        v,
        &layout.beep,
        PackedClaim {
            root,
            binding,
            context: opening_context,
            point: packed_point.to_vec(),
            batch,
            target: packed_target,
        },
        &mut opening,
    )?;
    if opening.remaining() != 0 {
        return Err(GadgetError::Shape);
    }
    debug_assert_eq!(lift_point.len(), columns_log + FOLD_LOG + rows_log);
    debug_assert_eq!(slices.len(), WORD_BITS);
    Ok(Core {
        pallas: PallasTrace {
            instance: instance.to_vec(),
            tau,
            linear,
            product_rounds,
            product_values,
            eta: pallas_eta,
            bit_rounds,
            claimed,
            evaluation: pallas_evaluation,
        },
        gates: GateClaim {
            z,
            rho,
            eta: gate_eta,
            point,
            scale: beta,
            weight,
            constant,
            rows,
            keccak,
            exps,
        },
        lift: LiftTrace {
            sums,
            point: lift_point,
        },
        context,
        opening: opening_inputs,
    })
}

/// The opening part alone: the BEEP opening of a claim whose values are
/// private inputs. `proof` holds all bytes of the inner proof. The circuit
/// takes the root, the binding values and the BEEP bytes as inputs.
/// Return the root.
pub fn verify_opening(
    v: &mut V,
    layout: &KeyLayout,
    proof: &[u8],
    inputs: &OpeningInputs,
) -> Result<Bytes, GadgetError> {
    let segments = map::proof_map(layout).map_err(|_| GadgetError::Shape)?;
    let start = segments
        .iter()
        .find(|segment| segment.name == "beep batch nonce")
        .ok_or(GadgetError::Shape)?
        .start;
    if proof.len() < start || inputs.batch_point.len() != PACKING_LOG {
        return Err(GadgetError::Shape);
    }
    let root = v.input_bytes(&proof[..32])?;
    let binding = v.input_bytes(&proof[32..64])?;
    let mut opening = Reader::new(v.input_bytes(&proof[start..])?);
    let context = v.input_bytes(&inputs.context)?;
    let mut point = Vec::with_capacity(inputs.point.len());
    for &value in &inputs.point {
        point.push(v.input_word(value)?);
    }
    let mut batch_point = Vec::with_capacity(PACKING_LOG);
    for &value in &inputs.batch_point {
        batch_point.push(v.input_word(value)?);
    }
    let batch = v.eq_table(&batch_point)?;
    let target = v.input_word(inputs.target)?;
    v.part("inputs");
    beep::verify(
        v,
        &layout.beep,
        PackedClaim {
            root: root.clone(),
            binding,
            context,
            point,
            batch,
            target,
        },
        &mut opening,
    )?;
    if opening.remaining() != 0 {
        return Err(GadgetError::Shape);
    }
    Ok(root)
}
