//! EXPERIMENT (second level): the check of a fold of claims over wires.
//!
//! The steps are the steps of `check_fold` in
//! `proof/binary/deferred.rs`, in their order: the transcript of the
//! fold, the sumcheck over the bits, and the two sumchecks of each side
//! (the bit gates, then the product rows, then the Keccak permutations).
//! For a key with permutations the check then reduces the open equations
//! on the linear layer of Keccak to one (`check_layers`). The check reads
//! no entry of a matrix but the cells of the round constants of Keccak.
//! Its result is the one claim that stays open.

use halo2_proofs::plonk::bitz::recursion_api::KeyLayout;
use recursion::GadgetError;

use crate::{
    core::RowPoint,
    dual::{Bytes, Gf, Reader, Tx, V},
    exps::{self, ExpOut},
    keccak::KeccakOut,
    map,
};

/// The variables of the state cube of Keccak: 6 of z, 3 of x, 3 of y.
const STATE: usize = 12;
/// The values of x and of y with a lane.
const SLICES: usize = 5;
/// The rotation of the step rho of Keccak for the lane `x + 5 * y`.
const ROTATIONS: [usize; 25] = [
    0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56, 14,
];
/// The round constants of Keccak.
const ROUND_CONSTANTS: [u64; 24] = [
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

/// The domain of the transcript of a fold (`Key::fold_transcript`).
pub const DOMAIN: &str = "Halo2 BitZ deferred claim fold v1";
/// The work bits of one challenge (`Io::WORK_BITS`).
const WORK_BITS: usize = 2;

/// The sizes of the matrices of a key, as logarithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    /// The bits of the opening grid.
    pub bits: usize,
    pub gates: usize,
    pub products: usize,
    /// The product rows, for a key with rows.
    pub rows: Option<usize>,
    /// The cube of the permutation index and of the state, for a key
    /// with Keccak permutations.
    pub keccak: Option<usize>,
    /// The index of the exponent rows, for a key with exponent rows.
    pub exps: Option<usize>,
}

impl Sizes {
    /// The sizes of a key.
    pub fn of(layout: &KeyLayout) -> Self {
        Self {
            bits: layout.rows_log + layout.columns_log,
            gates: map::arity(layout.gates),
            products: map::arity(layout.gate_products),
            rows: layout.gf_rows.then(|| map::arity(layout.gf_row_count)),
            keccak: (layout.keccak_count > 0).then(|| STATE + map::arity(layout.keccak_count)),
            exps: (layout.gf_exp_count > 0).then(|| map::arity(layout.gf_exp_count)),
        }
    }
}

/// The Keccak point of the claim of a fold (`KeccakPoint::folded`): the
/// two points, the challenge of the Keccak side, and one open equation
/// on the linear layer with no round constant.
#[derive(Clone)]
pub struct FoldedKeccak {
    /// The point of the output bits: the permutation index, then the state.
    pub output: [Vec<Gf>; 2],
    /// The point of the input bits.
    pub input: [Vec<Gf>; 2],
    pub eta: Gf,
    /// The point of the equation on the rows of the matrix.
    pub point: Vec<Gf>,
    /// The point of the equation on the columns: z, then y.
    pub dense: Vec<Gf>,
    /// The coefficient of each x.
    pub lanes: Vec<Gf>,
    pub value: Gf,
}

/// The point of the exponent rows of a claim (`ExpPoint`): the batch
/// point of the rows, the point of the leaves (the row index, then the
/// bit index) and the challenge.
#[derive(Clone)]
pub struct ExpPoint {
    pub tau: Vec<Gf>,
    pub leaf: Vec<Gf>,
    pub eta: Gf,
}

impl From<&ExpOut> for ExpPoint {
    fn from(out: &ExpOut) -> Self {
        Self {
            tau: out.tau.clone(),
            leaf: out.leaf.clone(),
            eta: out.eta.clone(),
        }
    }
}

impl ExpPoint {
    /// The words of the point: tau, the leaf point, eta.
    pub fn words(&self) -> Vec<&Gf> {
        self.tau
            .iter()
            .chain(&self.leaf)
            .chain([&self.eta])
            .collect()
    }
}

/// One open equation on the linear layer of Keccak (`LayerClaim`).
struct Equation<'a> {
    /// The round of the constant. The equation of a fold has none.
    round: Option<usize>,
    point: &'a [Gf],
    dense: &'a [Gf],
    lanes: &'a [Gf],
    value: &'a Gf,
}

/// The claim of one proof on the gate matrix (`GateClaim`).
#[derive(Clone)]
pub struct ProofClaim {
    pub z: Vec<Gf>,
    pub rho: Vec<Gf>,
    pub eta: Gf,
    pub point: Vec<Gf>,
    pub scale: Gf,
    pub value: Gf,
    pub constant: Gf,
    pub rows: Option<RowPoint>,
    pub keccak: Option<KeccakOut>,
    pub exps: Option<ExpPoint>,
}

/// The claim of a fold (`FoldedClaim`). The point has one coordinate
/// more than the bits.
#[derive(Clone)]
pub struct FoldedClaim {
    pub z: Vec<Gf>,
    pub rho: Vec<Gf>,
    pub eta: Gf,
    pub point: Vec<Gf>,
    pub value: Gf,
    pub rows: Option<RowPoint>,
    pub keccak: Option<FoldedKeccak>,
    pub exps: Option<ExpPoint>,
}

/// The two points of a Keccak claim (the output bits, the input bits)
/// and its challenge. A point is the permutation index, then the state.
type KeccakPoints<'a> = (&'a [Vec<Gf>; 2], &'a [Vec<Gf>; 2], &'a Gf);

/// One input of a fold.
#[derive(Clone)]
pub enum Input {
    Proof(ProofClaim),
    Folded(FoldedClaim),
}

/// One equation `scale * L'(point) = value` of an input. Without a point
/// it is the equation of the constant.
struct Entry {
    point: Option<Vec<Gf>>,
    scale: Gf,
    value: Gf,
}

impl Input {
    fn gates(&self) -> (&[Gf], &[Gf], &Gf) {
        match self {
            Self::Proof(claim) => (&claim.z, &claim.rho, &claim.eta),
            Self::Folded(claim) => (&claim.z, &claim.rho, &claim.eta),
        }
    }

    fn rows(&self) -> Option<&RowPoint> {
        match self {
            Self::Proof(claim) => claim.rows.as_ref(),
            Self::Folded(claim) => claim.rows.as_ref(),
        }
    }

    /// The Keccak point: the two points (the permutation index, then the
    /// state) of the output bits and of the input bits, and the challenge.
    fn keccak(&self) -> Option<KeccakPoints<'_>> {
        match self {
            Self::Proof(claim) => claim
                .keccak
                .as_ref()
                .map(|point| (&point.output, &point.input, &point.eta)),
            Self::Folded(claim) => claim
                .keccak
                .as_ref()
                .map(|point| (&point.output, &point.input, &point.eta)),
        }
    }

    /// The point of the exponent rows.
    fn exps(&self) -> Option<&ExpPoint> {
        match self {
            Self::Proof(claim) => claim.exps.as_ref(),
            Self::Folded(claim) => claim.exps.as_ref(),
        }
    }

    /// The open equations of the input on the linear layer of Keccak.
    fn equations(&self) -> Vec<Equation<'_>> {
        match self {
            Self::Proof(claim) => claim
                .keccak
                .iter()
                .flat_map(|point| &point.layers)
                .map(|layer| Equation {
                    round: Some(layer.round),
                    point: &layer.point,
                    dense: &layer.dense,
                    lanes: &layer.lanes,
                    value: &layer.value,
                })
                .collect(),
            Self::Folded(claim) => claim
                .keccak
                .iter()
                .map(|point| Equation {
                    round: None,
                    point: &point.point,
                    dense: &point.dense,
                    lanes: &point.lanes,
                    value: &point.value,
                })
                .collect(),
        }
    }

    fn entries(&self, v: &V, sizes: &Sizes) -> Result<Vec<Entry>, GadgetError> {
        match self {
            Self::Proof(claim) => {
                if claim.point.len() != sizes.bits {
                    return Err(GadgetError::Shape);
                }
                let mut point = claim.point.clone();
                point.push(v.constant(0));
                Ok(vec![
                    Entry {
                        point: Some(point),
                        scale: claim.scale.clone(),
                        value: claim.value.clone(),
                    },
                    Entry {
                        point: None,
                        scale: v.constant(1),
                        value: claim.constant.clone(),
                    },
                ])
            }
            Self::Folded(claim) => {
                if claim.point.len() != sizes.bits + 1 {
                    return Err(GadgetError::Shape);
                }
                Ok(vec![Entry {
                    point: Some(claim.point.clone()),
                    scale: v.constant(1),
                    value: claim.value.clone(),
                }])
            }
        }
    }

    /// All bytes of the input (`FoldInput::bytes`): its kind, the key and
    /// each field element.
    fn bytes(&self, v: &mut V, key: &Bytes) -> Result<Bytes, GadgetError> {
        let (z, rho, eta) = self.gates();
        let (kind, fields): (u8, Vec<&Gf>) = match self {
            Self::Proof(claim) => (
                0,
                claim
                    .point
                    .iter()
                    .chain([&claim.scale, &claim.value, &claim.constant])
                    .collect(),
            ),
            Self::Folded(claim) => (1, claim.point.iter().chain([&claim.value]).collect()),
        };
        let mut bytes = Bytes::constant(&[kind]).concat(key);
        let rows = self.rows();
        let row_fields = rows
            .iter()
            .flat_map(|rows| rows.tau.iter().chain(&rows.r).chain([&rows.eta]));
        for field in z
            .iter()
            .chain(rho)
            .chain([eta])
            .chain(fields)
            .chain(row_fields)
        {
            bytes.append(&v.bytes(field)?);
        }
        // The Keccak point (`KeccakPoint::fields`): the two points, the
        // challenge, and each equation after the number of its round
        // plus one. Zero is an equation without a round constant.
        if let Some((output, input, eta)) = self.keccak() {
            for field in output.iter().chain(input).flatten().chain([eta]) {
                bytes.append(&v.bytes(field)?);
            }
            for equation in self.equations() {
                let round = equation.round.map_or(0, |round| round as u128 + 1);
                bytes.append(&Bytes::constant(&round.to_le_bytes()));
                let fields = equation.point.iter().chain(equation.dense);
                for field in fields.chain(equation.lanes).chain([equation.value]) {
                    bytes.append(&v.bytes(field)?);
                }
            }
        }
        // The point of the exponent rows.
        if let Some(exps) = self.exps() {
            for field in exps.words() {
                bytes.append(&v.bytes(field)?);
            }
        }
        Ok(bytes)
    }
}

/// Read one field element of the fold proof and absorb it (`Io::field`).
fn field(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    let (value, bytes) = proof.gf(v)?;
    tx.absorb(v, &bytes)?;
    Ok(value)
}

/// One challenge, after its work nonce of 2 bytes (`Io::challenge`).
fn challenge(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Gf, GadgetError> {
    tx.short_work(v, "fold work", &proof.take(2)?, WORK_BITS)?;
    tx.field(v)
}

/// The powers `x, x^2, ...` of a challenge.
fn powers(v: &mut V, x: &Gf, count: usize) -> Result<Vec<Gf>, GadgetError> {
    let mut all = Vec::with_capacity(count);
    for i in 0..count {
        all.push(match i {
            0 => x.clone(),
            _ => v.mul(&all[i - 1], x)?,
        });
    }
    Ok(all)
}

/// eq(a, b) for two points.
fn eq_at(v: &mut V, a: &[Gf], b: &[Gf]) -> Result<Gf, GadgetError> {
    let mut all = v.constant(1);
    for (x, y) in a.iter().zip(b) {
        let sum = v.add(x, y)?;
        let factor = v.plus_one(&sum)?;
        all = v.mul(&all, &factor)?;
    }
    Ok(all)
}

/// The verifier of one sumcheck: the point and the last claim (`check_sum`).
fn check_sum(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    variables: usize,
    mut claim: Gf,
) -> Result<(Vec<Gf>, Gf), GadgetError> {
    let mut point = Vec::with_capacity(variables);
    for _ in 0..variables {
        let constant = field(v, tx, proof)?;
        let quadratic = field(v, tx, proof)?;
        let x = challenge(v, tx, proof)?;
        v.part("fold transcript");
        // claim = constant + x * (claim + (x + 1) * quadratic)
        let x_one = v.plus_one(&x)?;
        let high = v.mul(&x_one, &quadratic)?;
        let inner = v.add(&claim, &high)?;
        claim = v.mul_add(&x, &inner, &constant)?;
        point.push(x);
        v.part("fold checks");
    }
    Ok((point, claim))
}

/// The result of one side: the two points and the three values.
type SideEnd = (Vec<Gf>, Vec<Gf>, [Gf; 3]);

/// The claim of one input on one side of the fold (`SidePoint`).
struct SidePoint {
    scale: Gf,
    eta: Gf,
    first: Vec<Gf>,
    second: Vec<Gf>,
}

/// The checks of the two sumchecks of one side (`check_side`). Return the
/// two points and the three values.
fn check_side(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    [first, second]: [usize; 2],
    points: &[SidePoint],
    claim: Gf,
    output_sum: &Gf,
) -> Result<SideEnd, GadgetError> {
    let (first_point, last) = check_sum(v, tx, proof, first, claim)?;
    let left_value = field(v, tx, proof)?;
    let mut first_eq = Vec::with_capacity(points.len());
    let mut left_weight = v.constant(0);
    for point in points {
        let at = eq_at(v, &point.first, &first_point)?;
        let scaled = v.mul(&point.scale, &point.eta)?;
        let term = v.mul(&scaled, &at)?;
        left_weight = v.add(&left_weight, &term)?;
        first_eq.push(at);
    }
    let right_sum = v.mul_add(&left_value, &left_weight, &last)?;
    let omega = challenge(v, tx, proof)?;
    let start = v.mul_add(&omega, &right_sum, output_sum)?;
    let (second_point, last) = check_sum(v, tx, proof, second, start)?;
    let output_value = field(v, tx, proof)?;
    let right_value = field(v, tx, proof)?;
    v.part("fold transcript");
    let mut output_weight = v.constant(0);
    let mut right_weight = v.constant(0);
    for (point, first_eq) in points.iter().zip(&first_eq) {
        let eq = eq_at(v, &point.second, &second_point)?;
        let at = v.mul(&point.scale, &eq)?;
        output_weight = v.add(&output_weight, &at)?;
        let square = v.mul(&point.eta, &point.eta)?;
        let scaled = v.mul(&at, &square)?;
        let term = v.mul(&scaled, first_eq)?;
        right_weight = v.add(&right_weight, &term)?;
    }
    // last = output_value * output_weight + omega * right_value * right_weight
    let right = v.mul(&right_value, &right_weight)?;
    let right = v.mul(&omega, &right)?;
    let expected = v.mul_add(&output_value, &output_weight, &right)?;
    v.check_eq("fold side end", &last, &expected)?;
    v.part("fold checks");
    Ok((
        first_point,
        second_point,
        [output_value, left_value, right_value],
    ))
}

/// `linear + eta * (a + eta * b)` (`combine`).
fn combine(v: &mut V, linear: &Gf, a: &Gf, b: &Gf, eta: &Gf) -> Result<Gf, GadgetError> {
    let inner = v.mul_add(eta, b, a)?;
    v.mul_add(eta, &inner, linear)
}

/// The weight `<L^T eq(point, .), rc>` of each round constant of Keccak
/// (`constant_weights` in `proof/keccak/deferred.rs`). A constant has
/// bits on the lane (0, 0) only, at 7 positions in all rounds. The weight
/// of one position is the sum of 11 cells of `eq(point, .)`.
fn constant_weights(v: &mut V, point: &[Gf]) -> Result<Vec<Gf>, GadgetError> {
    let depth = v.eq_table(&point[..6])?;
    let x = v.eq_table(&point[6..9])?;
    let y = v.eq_table(&point[9..])?;
    // The lane (u, w) of the transposed layer reads the lane
    // (w, 2 (u - w)), at the position rotated by its offset.
    let lane = |v: &mut V, u: usize, w: usize| v.mul(&x[w], &y[(2 * (u + 5 - w)) % 5]);
    let own = lane(v, 0, 0)?;
    let mut next = Vec::with_capacity(SLICES);
    let mut before = Vec::with_capacity(SLICES);
    for w in 0..SLICES {
        next.push(lane(v, 1, w)?);
        before.push(lane(v, 4, w)?);
    }
    let rotation = |u: usize, w: usize| ROTATIONS[u + 5 * w];
    let used = ROUND_CONSTANTS
        .iter()
        .fold(0, |all, constant| all | constant);
    let mut bits = vec![v.constant(0); 64];
    for (z, bit) in bits.iter_mut().enumerate() {
        if (used >> z) & 1 == 0 {
            continue;
        }
        let mut sum = v.mul(&own, &depth[(z + rotation(0, 0)) % 64])?;
        for w in 0..SLICES {
            let term = v.mul(&next[w], &depth[(z + rotation(1, w)) % 64])?;
            sum = v.add(&sum, &term)?;
            let term = v.mul(&before[w], &depth[(z + 1 + rotation(4, w)) % 64])?;
            sum = v.add(&sum, &term)?;
        }
        *bit = sum;
    }
    let mut weights = Vec::with_capacity(ROUND_CONSTANTS.len());
    for constant in ROUND_CONSTANTS {
        let mut sum = v.constant(0);
        for bit in (0..64).filter(|z| (constant >> z) & 1 != 0) {
            sum = v.add(&sum, &bits[bit])?;
        }
        weights.push(sum);
    }
    Ok(weights)
}

/// The one equation that the reduction of `check_layers` leaves open:
/// the point of the rows, the point of the columns as (z, y), the
/// coefficient of each x, and the value.
struct OpenEquation {
    point: Vec<Gf>,
    dense: Vec<Gf>,
    lanes: Vec<Gf>,
    value: Gf,
}

/// Reduce the open equations on the linear layer `L` of Keccak to one
/// (`check_layers` in `proof/binary/deferred.rs`). Equation `m` is
/// `value_m = sum_s eq(point_m, s) T_m(s)` with the row table
/// `T_m = L w_m + scale_m L(rc)`.
///
/// 1. A sumcheck over the rows. The prover sends the value of each row
///    table at the end point.
/// 2. The check takes the part of the round constant out of each value.
/// 3. A sumcheck over the columns. The prover sends the value of the
///    matrix at the two points. That value is the one open equation.
fn check_layers(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    claims: &[Equation<'_>],
) -> Result<OpenEquation, GadgetError> {
    let shape = |claim: &Equation<'_>| {
        claim.point.len() == STATE && claim.dense.len() == STATE - 3 && claim.lanes.len() == SLICES
    };
    if claims.is_empty() || !claims.iter().all(shape) {
        return Err(GadgetError::Shape);
    }
    let x = challenge(v, tx, proof)?;
    v.part("fold transcript");
    let lambda = powers(v, &x, claims.len())?;
    let mut sum = v.constant(0);
    for (claim, lambda) in claims.iter().zip(&lambda) {
        let term = v.mul(lambda, claim.value)?;
        sum = v.add(&sum, &term)?;
    }
    v.part("fold checks");
    let (rows, last) = check_sum(v, tx, proof, STATE, sum)?;
    let mut values = Vec::with_capacity(claims.len());
    for _ in claims {
        values.push(field(v, tx, proof)?);
    }
    v.part("fold transcript");
    let mut expected = v.constant(0);
    for ((claim, lambda), value) in claims.iter().zip(&lambda).zip(&values) {
        let eq = eq_at(v, claim.point, &rows)?;
        let scaled = v.mul(lambda, &eq)?;
        let term = v.mul(&scaled, value)?;
        expected = v.add(&expected, &term)?;
    }
    v.check_eq("fold layer rows end", &last, &expected)?;
    let constants = constant_weights(v, &rows)?;
    v.part("fold checks");
    let x = challenge(v, tx, proof)?;
    v.part("fold transcript");
    let nu = powers(v, &x, claims.len())?;
    let mut sum = v.constant(0);
    for ((claim, nu), value) in claims.iter().zip(&nu).zip(&values) {
        let mut term = value.clone();
        if let Some(round) = claim.round {
            // The weight of the round constant in the value: the product
            // of the nine coordinates of the sumcheck point.
            let mut scale = claim.dense[0].clone();
            for x in &claim.dense[1..] {
                scale = v.mul(&scale, x)?;
            }
            let constant = v.mul(&scale, constants.get(round).ok_or(GadgetError::Shape)?)?;
            term = v.add(&term, &constant)?;
        }
        let term = v.mul(nu, &term)?;
        sum = v.add(&sum, &term)?;
    }
    v.part("fold checks");
    let (columns, last) = check_sum(v, tx, proof, STATE, sum)?;
    let value = field(v, tx, proof)?;
    v.part("fold transcript");
    // The value of each column vector `eq(dense_z, z) lanes[x] eq(dense_y, y)`
    // at the point of the columns (`LayerClaim::column_value`). The
    // vector is zero at y >= 5.
    let at_x = v.eq_table(&columns[6..9])?;
    let at_y = v.eq_table(&columns[9..])?;
    let mut weight = v.constant(0);
    for (claim, nu) in claims.iter().zip(&nu) {
        let depth = eq_at(v, &claim.dense[..6], &columns[..6])?;
        let lanes = v.dot(claim.lanes, &at_x[..SLICES])?;
        let own = v.eq_table(&claim.dense[6..])?;
        let rows = v.dot(&own[..SLICES], &at_y[..SLICES])?;
        let all = v.mul(&depth, &lanes)?;
        let all = v.mul(&all, &rows)?;
        let term = v.mul(nu, &all)?;
        weight = v.add(&weight, &term)?;
    }
    let expected = v.mul(&value, &weight)?;
    v.check_eq("fold layer columns end", &last, &expected)?;
    v.part("fold checks");
    // `LayerClaim::at`: the columns give the sumcheck point (z, y) and
    // the coefficient eq(columns_x, x) of each x.
    let mut dense = columns[..6].to_vec();
    dense.extend_from_slice(&columns[9..]);
    Ok(OpenEquation {
        point: rows,
        dense,
        lanes: at_x[..SLICES].to_vec(),
        value,
    })
}

/// Check a fold of `inputs` for the key with the digest `key` (32 bytes,
/// wires or constants). `proof` holds the bytes of the fold proof. Return
/// the claim of the fold.
pub fn check_fold(
    v: &mut V,
    sizes: &Sizes,
    key: &Bytes,
    inputs: &[Input],
    proof: &mut Reader,
) -> Result<FoldedClaim, GadgetError> {
    let shape = |input: &Input| {
        let (z, rho, _) = input.gates();
        z.len() == sizes.gates
            && rho.len() == sizes.products
            && input.rows().map(|rows| (rows.tau.len(), rows.r.len()))
                == sizes.rows.map(|rows| (rows, rows))
            && input.keccak().map(|(output, input, _)| {
                [&output[0], &output[1], &input[0], &input[1]].map(Vec::len)
            }) == sizes
                .keccak
                .map(|cube| [cube - STATE, STATE, cube - STATE, STATE])
            && input
                .exps()
                .map(|point| (point.tau.len(), point.leaf.len()))
                == sizes.exps.map(|rows| (rows, rows + exps::TREE))
            && input.equations().len()
                == match (sizes.keccak, input) {
                    (None, _) => 0,
                    (Some(_), Input::Proof(_)) => ROUND_CONSTANTS.len() - 1,
                    (Some(_), Input::Folded(_)) => 1,
                }
    };
    if inputs.is_empty() || key.len() != 32 || !inputs.iter().all(shape) {
        return Err(GadgetError::Shape);
    }
    // The transcript absorbs the key, the sizes and each input in full
    // (`Io::new`).
    let mut tx = Tx::new(v, DOMAIN)?;
    tx.absorb(v, key)?;
    tx.absorb_constant(
        v,
        &[sizes.bits as u8, sizes.gates as u8, sizes.products as u8],
    )?;
    if let Some(rows) = sizes.rows {
        tx.absorb_constant(v, &[rows as u8])?;
    }
    if let Some(cube) = sizes.keccak {
        tx.absorb_constant(v, b"keccak")?;
        tx.absorb_constant(v, &[cube as u8])?;
    }
    if let Some(rows) = sizes.exps {
        tx.absorb_constant(v, b"exps")?;
        tx.absorb_constant(v, &[rows as u8])?;
    }
    tx.absorb_constant(v, &(inputs.len() as u64).to_le_bytes())?;
    let mut entries = Vec::with_capacity(inputs.len());
    for input in inputs {
        let bytes = input.bytes(v, key)?;
        tx.absorb(v, &bytes)?;
        entries.push(input.entries(v, sizes)?);
    }

    // The bits.
    let x = challenge(v, &mut tx, proof)?;
    v.part("fold transcript");
    let lambda = powers(v, &x, entries.iter().map(Vec::len).sum())?;
    let mut sum = v.constant(0);
    for (entry, lambda) in entries.iter().flatten().zip(&lambda) {
        let term = v.mul(lambda, &entry.value)?;
        sum = v.add(&sum, &term)?;
    }
    v.part("fold checks");
    let (point, last) = check_sum(v, &mut tx, proof, sizes.bits + 1, sum)?;
    let mut weights = Vec::with_capacity(inputs.len());
    for _ in inputs {
        weights.push(field(v, &mut tx, proof)?);
    }
    v.part("fold transcript");
    let (y, low) = point.split_last().ok_or(GadgetError::Shape)?;
    // The weight of the constant: eq of the point with the index `2^bits`.
    let mut constant = y.clone();
    for x in low {
        let factor = v.plus_one(x)?;
        constant = v.mul(&constant, &factor)?;
    }
    let mut lambda = lambda.iter();
    let mut expected = v.constant(0);
    for (entries, weight) in entries.iter().zip(&weights) {
        let mut at = v.constant(0);
        for entry in entries {
            let eq = match &entry.point {
                Some(point_of_entry) => eq_at(v, point_of_entry, &point)?,
                None => constant.clone(),
            };
            let scaled = v.mul(lambda.next().ok_or(GadgetError::Shape)?, &entry.scale)?;
            let term = v.mul(&scaled, &eq)?;
            at = v.add(&at, &term)?;
        }
        let term = v.mul(&at, weight)?;
        expected = v.add(&expected, &term)?;
    }
    v.check_eq("fold bit sumcheck end", &last, &expected)?;
    v.part("fold checks");
    let x = challenge(v, &mut tx, proof)?;
    v.part("fold transcript");
    let nu = powers(v, &x, inputs.len())?;
    let mut sum = v.constant(0);
    for (nu, weight) in nu.iter().zip(&weights) {
        let term = v.mul(nu, weight)?;
        sum = v.add(&sum, &term)?;
    }
    v.part("fold checks");
    let output_sum = field(v, &mut tx, proof)?;
    let row_sum = match sizes.rows {
        Some(_) => Some(field(v, &mut tx, proof)?),
        None => None,
    };
    // The sum of the Keccak parts of the inputs.
    let keccak_sum = match sizes.keccak {
        Some(_) => Some(field(v, &mut tx, proof)?),
        None => None,
    };

    // The sum of the parts of the exponent rows of the inputs.
    let exp_sum = match sizes.exps {
        Some(_) => Some(field(v, &mut tx, proof)?),
        None => None,
    };

    // The products, then the gates.
    let mut claim = v.add(&sum, &output_sum)?;
    if let Some(row_sum) = &row_sum {
        claim = v.add(&claim, row_sum)?;
    }
    if let Some(keccak_sum) = &keccak_sum {
        claim = v.add(&claim, keccak_sum)?;
    }
    if let Some(exp_sum) = &exp_sum {
        claim = v.add(&claim, exp_sum)?;
    }
    let gate_points: Vec<SidePoint> = inputs
        .iter()
        .zip(&nu)
        .map(|(input, nu)| {
            let (z, rho, eta) = input.gates();
            SidePoint {
                scale: nu.clone(),
                eta: eta.clone(),
                first: rho.to_vec(),
                second: z.to_vec(),
            }
        })
        .collect();
    let (product_point, gate_point, [output_value, left_value, right_value]) = check_side(
        v,
        &mut tx,
        proof,
        [sizes.products, sizes.gates],
        &gate_points,
        claim,
        &output_sum,
    )?;
    let eta = challenge(v, &mut tx, proof)?;
    v.part("fold transcript");
    let mut value = combine(v, &output_value, &left_value, &right_value, &eta)?;
    v.part("fold checks");

    // The product rows: the index at `r`, then the index at `tau`.
    let rows = match (sizes.rows, row_sum) {
        (Some(rows), Some(row_sum)) => {
            let output_sum = field(v, &mut tx, proof)?;
            let mut row_points = Vec::with_capacity(inputs.len());
            for (input, nu) in inputs.iter().zip(&nu) {
                let point = input.rows().ok_or(GadgetError::Shape)?;
                row_points.push(SidePoint {
                    scale: v.mul(nu, &point.eta)?,
                    eta: point.eta.clone(),
                    first: point.r.clone(),
                    second: point.tau.clone(),
                });
            }
            let start = v.add(&row_sum, &output_sum)?;
            let (r, tau, [linear, left, right]) = check_side(
                v,
                &mut tx,
                proof,
                [rows, rows],
                &row_points,
                start,
                &output_sum,
            )?;
            let eta = challenge(v, &mut tx, proof)?;
            v.part("fold transcript");
            let joined = combine(v, &linear, &left, &right, &eta)?;
            value = v.mul_add(&eta, &joined, &value)?;
            v.part("fold checks");
            Some(RowPoint { tau, r, eta })
        }
        _ => None,
    };
    // The permutations: the cube at the input point, then at the output
    // point. The third matrix of this side is zero. Then the open
    // equations on the linear layer.
    let keccak = match (sizes.keccak, keccak_sum) {
        (Some(cube), Some(keccak_sum)) => {
            let output_sum = field(v, &mut tx, proof)?;
            let mut points = Vec::with_capacity(inputs.len());
            for (input, nu) in inputs.iter().zip(&nu) {
                let (output, input, eta) = input.keccak().ok_or(GadgetError::Shape)?;
                // The points on the cube: the state first, then the index.
                let on_cube = |[tau, state]: &[Vec<Gf>; 2]| [&state[..], &tau[..]].concat();
                points.push(SidePoint {
                    scale: v.mul(nu, eta)?,
                    eta: eta.clone(),
                    first: on_cube(input),
                    second: on_cube(output),
                });
            }
            let start = v.add(&keccak_sum, &output_sum)?;
            let (input_point, output_point, [outputs, inputs_value, none]) =
                check_side(v, &mut tx, proof, [cube, cube], &points, start, &output_sum)?;
            let eta = challenge(v, &mut tx, proof)?;
            v.part("fold transcript");
            let joined = combine(v, &outputs, &inputs_value, &none, &eta)?;
            value = v.mul_add(&eta, &joined, &value)?;
            v.part("fold checks");
            let equations: Vec<Equation<'_>> =
                inputs.iter().flat_map(|input| input.equations()).collect();
            let open = check_layers(v, &mut tx, proof, &equations)?;
            let split = |point: &[Gf]| [point[STATE..].to_vec(), point[..STATE].to_vec()];
            Some(FoldedKeccak {
                output: split(&output_point),
                input: split(&input_point),
                eta,
                point: open.point,
                dense: open.dense,
                lanes: open.lanes,
                value: open.value,
            })
        }
        _ => None,
    };
    // The exponent rows: the leaf index, then the row index. The words
    // have the weight eta and the exponent bits the weight eta^2. The
    // third matrix of this side is zero.
    let exps = match (sizes.exps, exp_sum) {
        (Some(rows), Some(exp_sum)) => {
            let output_sum = field(v, &mut tx, proof)?;
            let mut points = Vec::with_capacity(inputs.len());
            for (input, nu) in inputs.iter().zip(&nu) {
                let point = input.exps().ok_or(GadgetError::Shape)?;
                points.push(SidePoint {
                    scale: v.mul(nu, &point.eta)?,
                    eta: point.eta.clone(),
                    first: point.leaf.clone(),
                    second: point.tau.clone(),
                });
            }
            let start = v.add(&exp_sum, &output_sum)?;
            let (leaf, tau, [words, leaves, none]) = check_side(
                v,
                &mut tx,
                proof,
                [rows + exps::TREE, rows],
                &points,
                start,
                &output_sum,
            )?;
            let eta = challenge(v, &mut tx, proof)?;
            v.part("fold transcript");
            let joined = combine(v, &words, &leaves, &none, &eta)?;
            value = v.mul_add(&eta, &joined, &value)?;
            v.part("fold checks");
            Some(ExpPoint { tau, leaf, eta })
        }
        _ => None,
    };
    if proof.remaining() != 0 {
        return Err(GadgetError::Shape);
    }
    Ok(FoldedClaim {
        z: gate_point,
        rho: product_point,
        eta,
        point,
        value,
        rows,
        keccak,
        exps,
    })
}

/// Private input words.
fn input_words(v: &mut V, values: &[u128]) -> Result<Vec<Gf>, GadgetError> {
    values.iter().map(|&value| v.input_word(value)).collect()
}

/// The claim of a proof as private input words.
pub fn input_proof_claim(
    v: &mut V,
    values: &halo2_proofs::plonk::bitz::recursion_api::GateClaimValues,
    rows: Option<&halo2_proofs::plonk::bitz::recursion_api::RowClaimValues>,
    keccak: Option<&halo2_proofs::plonk::bitz::recursion_api::KeccakClaimValues>,
    exps: Option<&halo2_proofs::plonk::bitz::recursion_api::ExpClaimValues>,
) -> Result<ProofClaim, GadgetError> {
    Ok(ProofClaim {
        z: input_words(v, &values.z)?,
        rho: input_words(v, &values.rho)?,
        eta: v.input_word(values.eta)?,
        point: input_words(v, &values.point)?,
        scale: v.input_word(values.scale)?,
        value: v.input_word(values.value)?,
        constant: v.input_word(values.constant)?,
        rows: match rows {
            Some(rows) => Some(RowPoint {
                tau: input_words(v, &rows.tau)?,
                r: input_words(v, &rows.r)?,
                eta: v.input_word(rows.eta)?,
            }),
            None => None,
        },
        keccak: match keccak {
            Some(keccak) => {
                let output = [
                    input_words(v, &keccak.output[0])?,
                    input_words(v, &keccak.output[1])?,
                ];
                let input = [
                    input_words(v, &keccak.input[0])?,
                    input_words(v, &keccak.input[1])?,
                ];
                let eta = v.input_word(keccak.eta)?;
                let mut layers = Vec::with_capacity(keccak.layers.len());
                for layer in &keccak.layers {
                    layers.push(crate::keccak::Layer {
                        round: layer.round,
                        point: input_words(v, &layer.point)?,
                        dense: input_words(v, &layer.dense)?,
                        lanes: input_words(v, &layer.lanes)?,
                        value: v.input_word(layer.value)?,
                    });
                }
                Some(KeccakOut {
                    output,
                    input,
                    eta,
                    layers,
                    // The target is not a part of the claim.
                    target: v.constant(0),
                })
            }
            None => None,
        },
        exps: input_exps(v, exps)?,
    })
}

/// The point of the exponent rows as private input words.
fn input_exps(
    v: &mut V,
    exps: Option<&halo2_proofs::plonk::bitz::recursion_api::ExpClaimValues>,
) -> Result<Option<ExpPoint>, GadgetError> {
    Ok(match exps {
        Some(exps) => Some(ExpPoint {
            tau: input_words(v, &exps.tau)?,
            leaf: input_words(v, &exps.leaf)?,
            eta: v.input_word(exps.eta)?,
        }),
        None => None,
    })
}

/// The claim of a fold as private input words.
pub fn input_folded_claim(
    v: &mut V,
    values: &halo2_proofs::plonk::bitz::recursion_api::FoldedClaimValues,
) -> Result<FoldedClaim, GadgetError> {
    Ok(FoldedClaim {
        z: input_words(v, &values.z)?,
        rho: input_words(v, &values.rho)?,
        eta: v.input_word(values.eta)?,
        point: input_words(v, &values.point)?,
        value: v.input_word(values.value)?,
        rows: match &values.rows {
            Some((tau, r, eta)) => Some(RowPoint {
                tau: input_words(v, tau)?,
                r: input_words(v, r)?,
                eta: v.input_word(*eta)?,
            }),
            None => None,
        },
        keccak: match &values.keccak {
            Some(keccak) => Some(FoldedKeccak {
                output: [
                    input_words(v, &keccak.output[0])?,
                    input_words(v, &keccak.output[1])?,
                ],
                input: [
                    input_words(v, &keccak.input[0])?,
                    input_words(v, &keccak.input[1])?,
                ],
                eta: v.input_word(keccak.eta)?,
                point: input_words(v, &keccak.point)?,
                dense: input_words(v, &keccak.dense)?,
                lanes: input_words(v, &keccak.lanes)?,
                value: v.input_word(keccak.value)?,
            }),
            None => None,
        },
        exps: input_exps(v, values.exps.as_ref())?,
    })
}

impl FoldedKeccak {
    /// The words of the point: the output point, the input point, the
    /// challenge, then the equation (point, sumcheck point, coefficients,
    /// value).
    pub fn words(&self) -> Vec<&Gf> {
        let points = self.output.iter().chain(&self.input).flatten();
        points
            .chain([&self.eta])
            .chain(&self.point)
            .chain(&self.dense)
            .chain(&self.lanes)
            .chain([&self.value])
            .collect()
    }
}

impl FoldedClaim {
    /// The words of the claim in the order of the public values: z, rho,
    /// eta, the point, the value, then the row point (tau, r, eta), then
    /// the Keccak point, then the point of the exponent rows.
    pub fn words(&self) -> Vec<&Gf> {
        let rows = self.rows.iter();
        let keccak = self.keccak.iter();
        let exps = self.exps.iter();
        self.z
            .iter()
            .chain(&self.rho)
            .chain([&self.eta])
            .chain(&self.point)
            .chain([&self.value])
            .chain(rows.flat_map(|rows| rows.tau.iter().chain(&rows.r).chain([&rows.eta])))
            .chain(keccak.flat_map(FoldedKeccak::words))
            .chain(exps.flat_map(ExpPoint::words))
            .collect()
    }

    /// A claim from words in the order of [`FoldedClaim::words`].
    pub fn from_words(sizes: &Sizes, words: &[Gf]) -> Option<Self> {
        if words.len() != folded_len(sizes) {
            return None;
        }
        let mut words = words.iter().cloned();
        let mut take = |count: usize| words.by_ref().take(count).collect::<Vec<Gf>>();
        let z = take(sizes.gates);
        let rho = take(sizes.products);
        let eta = take(1).pop()?;
        let point = take(sizes.bits + 1);
        let value = take(1).pop()?;
        let rows = match sizes.rows {
            Some(rows) => Some(RowPoint {
                tau: take(rows),
                r: take(rows),
                eta: take(1).pop()?,
            }),
            None => None,
        };
        let keccak = match sizes.keccak {
            Some(cube) => Some(FoldedKeccak {
                output: [take(cube - STATE), take(STATE)],
                input: [take(cube - STATE), take(STATE)],
                eta: take(1).pop()?,
                point: take(STATE),
                dense: take(STATE - 3),
                lanes: take(SLICES),
                value: take(1).pop()?,
            }),
            None => None,
        };
        let exps = match sizes.exps {
            Some(rows) => Some(ExpPoint {
                tau: take(rows),
                leaf: take(rows + exps::TREE),
                eta: take(1).pop()?,
            }),
            None => None,
        };
        Some(Self {
            z,
            rho,
            eta,
            point,
            value,
            rows,
            keccak,
            exps,
        })
    }
}

impl ProofClaim {
    /// The words of the claim: z, rho, eta, the point, the scale, the
    /// value, the constant, then the row point, then the Keccak point,
    /// then the point of the exponent rows.
    pub fn words(&self) -> Vec<&Gf> {
        let rows = self.rows.iter();
        let keccak = self.keccak.iter();
        let exps = self.exps.iter();
        self.z
            .iter()
            .chain(&self.rho)
            .chain([&self.eta])
            .chain(&self.point)
            .chain([&self.scale, &self.value, &self.constant])
            .chain(rows.flat_map(|rows| rows.tau.iter().chain(&rows.r).chain([&rows.eta])))
            .chain(keccak.flat_map(KeccakOut::claim))
            .chain(exps.flat_map(ExpPoint::words))
            .collect()
    }
}

/// The number of words of a folded claim.
pub fn folded_len(sizes: &Sizes) -> usize {
    sizes.gates
        + sizes.products
        + sizes.bits
        + 3
        + sizes.rows.map_or(0, |rows| 2 * rows + 1)
        + sizes
            .keccak
            .map_or(0, |cube| 2 * cube + 1 + 2 * STATE - 3 + SLICES + 1)
        + sizes.exps.map_or(0, |rows| 2 * rows + exps::TREE + 1)
}

/// A folded claim from words in the order of [`FoldedClaim::words`].
pub fn folded_values(
    sizes: &Sizes,
    words: &[u128],
) -> Option<halo2_proofs::plonk::bitz::recursion_api::FoldedClaimValues> {
    if words.len() != folded_len(sizes) {
        return None;
    }
    let mut words = words.iter().copied();
    let mut take = |count: usize| words.by_ref().take(count).collect::<Vec<u128>>();
    let z = take(sizes.gates);
    let rho = take(sizes.products);
    let eta = take(1)[0];
    let point = take(sizes.bits + 1);
    let value = take(1)[0];
    let rows = sizes.rows.map(|rows| {
        let tau = take(rows);
        let r = take(rows);
        (tau, r, take(1)[0])
    });
    let keccak = match sizes.keccak {
        Some(cube) => Some(
            halo2_proofs::plonk::bitz::recursion_api::FoldedKeccakValues {
                output: [take(cube - STATE), take(STATE)],
                input: [take(cube - STATE), take(STATE)],
                eta: take(1)[0],
                point: take(STATE),
                dense: take(STATE - 3),
                lanes: take(SLICES).try_into().ok()?,
                value: take(1)[0],
            },
        ),
        None => None,
    };
    let exps = sizes.exps.map(|rows| {
        let tau = take(rows);
        let leaf = take(rows + exps::TREE);
        halo2_proofs::plonk::bitz::recursion_api::ExpClaimValues {
            tau,
            leaf,
            eta: take(1)[0],
        }
    });
    Some(
        halo2_proofs::plonk::bitz::recursion_api::FoldedClaimValues {
            z,
            rho,
            eta,
            point,
            value,
            rows,
            keccak,
            exps,
        },
    )
}
