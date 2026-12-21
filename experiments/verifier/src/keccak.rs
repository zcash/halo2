//! EXPERIMENT (Keccak claims): the Keccak part of the verifier core as a
//! circuit part. `core::verify` calls it after the product-row sumcheck,
//! in the same transcript.
//!
//! `keccak_core` runs the steps of `KeccakProof::verify_core` of the
//! backend (`proof/keccak/deferred.rs`) on wires. Inputs: the transcript
//! of the core at the place where the Keccak proof starts, and the bytes
//! of the Keccak proof. Outputs: the two points, the challenge `eta`, the
//! 23 open equations on the linear layer, and the part of the
//! permutations in the target of the claim on the witness bits.
//!
//! The format of the Keccak proof for `nu` variables of the permutation
//! index (`N = 2^nu` permutations after the padding):
//!
//! - a work nonce of 2 bytes, then the point: `nu + 12` challenges;
//! - the output claim: 16 bytes;
//! - for each of the 24 layers, from round 23 down to round 0:
//!   - `nu` rounds of degree 2: two coefficients (32 bytes), a work nonce,
//!     one challenge. The constant coefficient follows from the claim;
//!   - 9 rounds of degree 3: three coefficients (48 bytes), a work nonce,
//!     one challenge. The linear coefficient follows from the claim;
//!   - five values (80 bytes), a work nonce, three challenges;
//! - a work nonce and the challenge `eta`.
//!
//! The transcript absorbs a nonce as 8 bytes. A work check is 10 zero
//! bits. Each challenge is 16 bytes.
//!
//! The circuit does one check of its own: the end of the layer of round
//! 23, which has no matrix. The checks at the end of the other 23 layers
//! are the open equations that go out.

use recursion::GadgetError;

use crate::dual::{Gf, Reader, Tx, V};

/// The domain text of the Keccak proof.
pub const DOMAIN: &[u8] = b"Keccak-f[1600] GKR v1";
const ROUNDS: usize = 24;
/// The variables of the state cube: 6 of z, 3 of x, 3 of y.
const STATE_VARIABLES: usize = 12;
/// The rounds that bind z and y.
const DENSE_ROUNDS: usize = 9;
/// The values of x with a lane.
const SLICES: usize = 5;
/// The constant of round 23.
const LAST_CONSTANT: u64 = 0x8000_0000_8000_8008;

/// One open equation on the linear layer `L` of Keccak:
/// `value = sum_x lanes[x] * P~(dense_z, x, dense_y) + scale * <P, rc>`
/// with `P = L^T eq(point, .)`.
#[derive(Clone, Debug)]
pub struct Layer {
    /// The round of the constant `rc`.
    pub round: usize,
    /// The point on the state cube: z, then x, then y.
    pub point: Vec<Gf>,
    /// The point of the sumcheck: z, then y.
    pub dense: Vec<Gf>,
    /// The coefficient of each x.
    pub lanes: Vec<Gf>,
    pub value: Gf,
}

/// What the Keccak part of the core gives.
#[derive(Clone, Debug)]
pub struct KeccakOut {
    /// The point of the claim on the output bits: the permutation index,
    /// then the state cube.
    pub output: [Vec<Gf>; 2],
    /// The point of the claim on the input bits.
    pub input: [Vec<Gf>; 2],
    /// The challenge that joins the two claims.
    pub eta: Gf,
    /// The open equations, from round 22 down to round 0.
    pub layers: Vec<Layer>,
    /// `eta * (output value + eta * input value)`: the part of the
    /// permutations in the target of the claim on the witness bits.
    pub target: Gf,
}

impl KeccakOut {
    /// Each value of the claim, in the order of `KeccakClaimValues`: the
    /// output point, the input point, `eta`, then each equation (point,
    /// sumcheck point, coefficients, value).
    pub fn claim(&self) -> Vec<&Gf> {
        let mut values: Vec<&Gf> = self.output.iter().chain(&self.input).flatten().collect();
        values.push(&self.eta);
        for layer in &self.layers {
            values.extend(&layer.point);
            values.extend(&layer.dense);
            values.extend(&layer.lanes);
            values.push(&layer.value);
        }
        values
    }
}

/// Read one element of GF(2^128) and absorb it.
fn sent(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    v.part("keccak rounds");
    let (value, bytes) = proof.gf(v)?;
    tx.absorb(v, &bytes)?;
    v.part("keccak transcript");
    Ok(value)
}

/// One challenge block: check the work nonce, then draw `count` challenges.
fn challenges(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    count: usize,
) -> Result<Vec<Gf>, GadgetError> {
    v.part("keccak rounds");
    tx.short_circuit_work(v, "keccak work", &proof.take(2)?)?;
    let fields = tx.fields(v, count)?;
    v.part("keccak transcript");
    Ok(fields)
}

/// eq(point, index) for one index.
fn eq_index(v: &mut V, point: &[Gf], index: usize) -> Result<Gf, GadgetError> {
    let mut all = v.constant(1);
    for (i, at) in point.iter().enumerate() {
        let factor = if index >> i & 1 == 1 {
            at.clone()
        } else {
            v.plus_one(at)?
        };
        all = v.mul(&all, &factor)?;
    }
    Ok(all)
}

/// The Keccak part of the core. `log` is the number of variables of the
/// permutation index. The proof reader must hold `816 log + 12,788` bytes.
pub fn keccak_core(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    log: usize,
) -> Result<KeccakOut, GadgetError> {
    tx.absorb_constant(v, DOMAIN)?;
    v.part("keccak transcript");
    let mut point = challenges(v, tx, proof, log + STATE_VARIABLES)?;
    let mut tau = point.split_off(STATE_VARIABLES);
    let output_value = sent(v, tx, proof)?;
    let output = [tau.clone(), point.clone()];
    let mut value = output_value.clone();
    let mut layers = Vec::with_capacity(ROUNDS - 1);
    for round in (0..ROUNDS).rev() {
        let last = round + 1 == ROUNDS;
        // The equality tables of x and y of the point, for round 23.
        let tables = if last {
            Some((v.eq_table(&point[6..9])?, v.eq_table(&point[9..])?))
        } else {
            None
        };
        // The claim of the sumcheck. In round 23 it starts with the
        // weight of the round constant: the cells of the lane (0, 0).
        let mut sum = value.clone();
        if let Some((x, y)) = &tables {
            let mut bits = v.constant(0);
            for bit in (0..64).filter(|bit| (LAST_CONSTANT >> bit) & 1 != 0) {
                let cell = eq_index(v, &point[..6], bit)?;
                bits = v.add(&bits, &cell)?;
            }
            let lane = v.mul(&x[0], &y[0])?;
            sum = v.mul_add(&bits, &lane, &sum)?;
        }
        // The rounds of the permutation index: degree 2. The constant
        // coefficient follows from the claim. Three rows for each round.
        let mut instance = Vec::with_capacity(log);
        for tau in &tau {
            let linear = sent(v, tx, proof)?;
            let square = sent(v, tx, proof)?;
            let at = challenges(v, tx, proof, 1)?.remove(0);
            let both = v.add(&linear, &square)?;
            let constant = v.mul_add(tau, &both, &sum)?;
            let inner = v.mul_add(&at, &square, &linear)?;
            sum = v.mul_add(&at, &inner, &constant)?;
            instance.push(at);
        }
        // The rounds of z and y: degree 3. The linear coefficient follows
        // from the claim. Three rows for each round.
        let mut dense = Vec::with_capacity(DENSE_ROUNDS);
        for _ in 0..DENSE_ROUNDS {
            let constant = sent(v, tx, proof)?;
            let square = sent(v, tx, proof)?;
            let cube = sent(v, tx, proof)?;
            let at = challenges(v, tx, proof, 1)?.remove(0);
            let linear = v.add(&sum, &square)?;
            let linear = v.add(&linear, &cube)?;
            let high = v.mul_add(&at, &cube, &square)?;
            let inner = v.mul_add(&at, &high, &linear)?;
            sum = v.mul_add(&at, &inner, &constant)?;
            dense.push(at);
        }
        let slices = (0..SLICES)
            .map(|_| sent(v, tx, proof))
            .collect::<Result<Vec<_>, _>>()?;
        // The coefficient of each x: v_x + v_{x+2} + v_{x+1} v_{x+2}.
        let mut lanes = Vec::with_capacity(SLICES);
        for x in 0..SLICES {
            let (b, c) = (&slices[(x + 1) % SLICES], &slices[(x + 2) % SLICES]);
            let linear = v.add(&slices[x], c)?;
            lanes.push(v.mul_add(b, c, &linear)?);
        }
        if let Some((x, y)) = &tables {
            // Round 23: the weights are eq(point, .). Their value at the
            // point of z and y is a product of three sums.
            let mut depth = v.constant(1);
            for (a, b) in point[..6].iter().zip(&dense) {
                let factor = v.add(a, b)?;
                let factor = v.plus_one(&factor)?;
                depth = v.mul(&depth, &factor)?;
            }
            let rows = v.eq_table(&dense[6..])?;
            let rows = v.dot(&y[..5], &rows[..5])?;
            let common = v.mul(&depth, &rows)?;
            let inner = v.dot(&x[..5], &lanes)?;
            let expected = v.mul(&common, &inner)?;
            v.check_eq("keccak last layer", &sum, &expected)?;
        } else {
            layers.push(Layer {
                round,
                point: point.clone(),
                dense: dense.clone(),
                lanes,
                value: sum,
            });
        }
        // The next claim: the table below at the point of the index and
        // at (z, three new challenges for x, y).
        let sigma = challenges(v, tx, proof, 3)?;
        let at = v.eq_table(&sigma)?;
        value = v.dot(&slices, &at[..SLICES])?;
        point = dense[..6].to_vec();
        point.extend(sigma);
        point.extend_from_slice(&dense[6..]);
        tau = instance;
    }
    let eta = challenges(v, tx, proof, 1)?.remove(0);
    let inner = v.mul_add(&eta, &value, &output_value)?;
    let target = v.mul(&eta, &inner)?;
    v.part("keccak rounds");
    Ok(KeccakOut {
        output,
        input: [tau, point],
        eta,
        layers,
        target,
    })
}
