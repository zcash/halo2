//! EXPERIMENT (Keccak claims): the Keccak verifier as a core and claims.
//!
//! `KeccakProof::verify` does two kinds of public work. Neither depends on
//! the witness.
//!
//! 1. At the end of each layer it evaluates the weights of the layer at
//!    the point of the sumcheck: `P~(r_z, x, r_y)` for the five `x`, with
//!    `P = L^T eq(p, .)`, and the weight `<P, rc>` of the round constant.
//!    `L` is the linear part of a Keccak round. It is one fixed matrix,
//!    the same for each circuit. So each layer leaves one equation on the
//!    multilinear extension of `L` at challenge points:
//!
//!    `value = sum_x lanes[x] * P~(r_z, x, r_y) + scale * <P, rc>`.
//!
//!    The core does not evaluate it. It returns the equation as a
//!    `LayerClaim`. Nothing new is in the proof for it: each term of the
//!    equation is a challenge or a function of the proof messages.
//! 2. At the end it writes the output claim and the input claim as weights
//!    on the committed bits (`project`). The verifier needs these weights
//!    only at the point of the bit sumcheck of the opening, and their
//!    constant. Both are values of fixed polynomials of the circuit at
//!    challenge points. The core takes them from the proof, in one sum
//!    with the values of the bit gates and of the product rows.
//!    `KeccakPoint::project` computes them (settle).
//!
//! The last layer of the GKR (round 23) has the weights `eq(p, .)` with no
//! matrix. The core evaluates them with a closed form.

#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;

// The projection into the rows of a claim has only tests as users.
#[cfg_attr(not(test), allow(unused_imports))]
use super::{
    arity, constant_weight, eq_table, fold_weights, layer_end, layers, next_claim, project,
    project_into, proof_bytes, pullback, state_eq, BinaryCircuit, Blake3Transcript, Claim, Gf,
    KeccakProof, ProductSum, Shape, Source, SumClaimGf, DENSE_ROUNDS, DOMAIN, LANES, ROTATIONS,
    ROUNDS, ROUND_CONSTANTS, SLICES, STATE_BITS, STATE_VARIABLES,
};
use crate::plonk::bitz::{
    circuit::binary_circuit::keccak::linear,
    counters::{self, Phase},
    proof::binary_sumcheck::{
        deferred::{SplitEq, StateTable},
        BitSums,
    },
};

/// The number of cells of the state cube: 2^12. A cell with `x >= 5` or
/// `y >= 5` holds zero.
pub(in crate::plonk::bitz::proof) const CUBE: usize = 1 << STATE_VARIABLES;

/// One open equation on the linear layer `L` of Keccak:
///
/// `value = sum_x lanes[x] * P~(dense_z, x, dense_y) + scale * <P, rc>`
///
/// with `P = L^T eq(point, .)`, `scale` the product of the coordinates of
/// `dense`, and `rc` the constant of `round`.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct LayerClaim {
    /// The round of the constant. The claim of a fold has no constant.
    pub(in crate::plonk::bitz::proof) round: Option<usize>,
    /// The point `p` on the state cube: 6 coordinates of z, 3 of x, 3 of y.
    pub(in crate::plonk::bitz::proof) point: Vec<Gf>,
    /// The point of the sumcheck: 6 coordinates of z, then 3 of y.
    pub(in crate::plonk::bitz::proof) dense: Vec<Gf>,
    /// The coefficient of each x.
    pub(in crate::plonk::bitz::proof) lanes: [Gf; SLICES],
    pub(in crate::plonk::bitz::proof) value: Gf,
}

impl LayerClaim {
    /// The weight of the round constant in the value: the product of the
    /// challenges of the nine rounds of z and y.
    pub(in crate::plonk::bitz::proof) fn scale(&self) -> Gf {
        self.dense.iter().fold(Gf::ONE, |all, &x| all * x)
    }

    /// The claim has the sizes of a claim.
    pub(in crate::plonk::bitz::proof) fn fits(&self) -> bool {
        self.point.len() == STATE_VARIABLES
            && self.dense.len() == DENSE_ROUNDS
            && self.round.is_none_or(|round| round + 1 < ROUNDS)
    }

    /// Evaluate the weights of the layer and compare. This is the public
    /// work that the core does not do.
    pub(in crate::plonk::bitz::proof) fn holds(&self) -> bool {
        self.fits() && self.true_value() == self.value
    }

    /// The value of the equation at the points of this claim, for a claim
    /// with the sizes of a claim.
    fn true_value(&self) -> Gf {
        let weights = pullback(&state_eq(&self.point));
        let folded = fold_weights(&weights, &self.dense);
        let mut value = folded
            .iter()
            .zip(&self.lanes)
            .fold(Gf::ZERO, |sum, (&weight, &lane)| sum + weight * lane);
        if let Some(round) = self.round {
            value += self.scale() * constant_weight(&weights, round);
        }
        value
    }

    fn fields(&self) -> impl Iterator<Item = Gf> + '_ {
        self.point
            .iter()
            .chain(&self.dense)
            .chain(&self.lanes)
            .chain([&self.value])
            .copied()
    }
}

/// The challenges of one Keccak proof, and its open equations.
#[derive(Clone)]
pub(in crate::plonk::bitz::proof) struct KeccakPoint {
    /// The point of the claim on the output bits: the permutation index,
    /// then the state cube.
    pub(in crate::plonk::bitz::proof) output: [Vec<Gf>; 2],
    /// The point of the claim on the input bits.
    pub(in crate::plonk::bitz::proof) input: [Vec<Gf>; 2],
    /// The challenge that joins the two claims.
    pub(in crate::plonk::bitz::proof) eta: Gf,
    /// The open equations on the linear layer.
    pub(in crate::plonk::bitz::proof) layers: Vec<LayerClaim>,
}

impl KeccakPoint {
    /// The number of field elements of the point and of its equations.
    pub(in crate::plonk::bitz::proof) fn field_elements(&self) -> usize {
        let points = self.output.iter().chain(&self.input);
        points.map(Vec::len).sum::<usize>()
            + 1
            + self.layers.iter().map(layer_fields).sum::<usize>()
    }

    /// All field elements, in a fixed order. A fold absorbs them.
    pub(in crate::plonk::bitz::proof) fn fields(&self) -> Vec<Gf> {
        let mut fields: Vec<_> = self
            .output
            .iter()
            .chain(&self.input)
            .flatten()
            .copied()
            .collect();
        fields.push(self.eta);
        for layer in &self.layers {
            // 0 is a claim without a constant.
            fields.push(Gf::from_bits(
                layer.round.map_or(0, |round| round as u128 + 1),
            ));
            fields.extend(layer.fields());
        }
        fields
    }

    /// Each open equation on the linear layer holds. The point of a proof
    /// has one equation for each round from 22 down to 0, in this order.
    /// The point of a fold has one equation with no round constant.
    pub(in crate::plonk::bitz::proof) fn layers_hold(&self, folded: bool) -> bool {
        let _scope = counters::enter(Phase::KeccakLayers);
        self.has_shape(folded) && self.layers.iter().all(LayerClaim::holds)
    }

    /// The point has the equations of a proof, or the one of a fold.
    pub(in crate::plonk::bitz::proof) fn has_shape(&self, folded: bool) -> bool {
        let rounds = self.layers.iter().map(|layer| layer.round);
        if folded {
            rounds.eq([None])
        } else {
            rounds.eq((0..ROUNDS - 1).rev().map(Some))
        }
    }

    /// Add the weights of the two claims at this point to a claim on the
    /// witness bits, and their public constant to its target. This is the
    /// public work that the core does not do.
    #[cfg(test)]
    pub(in crate::plonk::bitz::proof) fn project(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        claim: &mut SumClaimGf,
    ) -> Option<()> {
        let at = |[tau, point]: &[Vec<Gf>; 2]| Claim {
            tau: tau.clone(),
            point: point.clone(),
            value: Gf::ZERO,
        };
        project(
            relation,
            start,
            shape,
            &at(&self.output),
            &at(&self.input),
            self.eta,
            claim,
        )
    }
}

impl KeccakPoint {
    /// EXPERIMENT (prover memory): `project` into any place for the
    /// weights of the bits. Return the public constant.
    pub(in crate::plonk::bitz::proof) fn project_into<S: BitSums + ?Sized>(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        sums: &mut S,
    ) -> Option<Gf> {
        let at = |[tau, point]: &[Vec<Gf>; 2]| Claim {
            tau: tau.clone(),
            point: point.clone(),
            value: Gf::ZERO,
        };
        project_into(
            relation,
            start,
            &at(&self.output),
            &at(&self.input),
            self.eta,
            sums,
        )
    }
}

fn layer_fields(layer: &LayerClaim) -> usize {
    layer.point.len() + layer.dense.len() + SLICES + 1
}

/// The coefficient of each `x` in the last claim of a layer: the claim is
/// `sum_x weights[x] * lanes[x]`. See `layer_end`.
fn lane_values(slices: &[Gf; SLICES]) -> [Gf; SLICES] {
    std::array::from_fn(|x| {
        let (b, c) = (slices[(x + 1) % SLICES], slices[(x + 2) % SLICES]);
        slices[x] + c + b * c
    })
}

/// eq(point, index) for one index.
fn eq_index(point: &[Gf], index: usize) -> Gf {
    point.iter().enumerate().fold(Gf::ONE, |all, (i, &at)| {
        all * if index >> i & 1 == 1 {
            at
        } else {
            at + Gf::ONE
        }
    })
}

/// The weights of the last layer (round 23) with no table of the state.
/// The weights are `P = eq(point, .)` on the cells with a lane. Return
/// `P~(dense_z, x, dense_y)` for each x, and `<P, rc_23>`. The values are
/// the values of `fold_weights` and `constant_weight`.
fn last_layer(point: &[Gf], dense: &[Gf]) -> ([Gf; SLICES], Gf) {
    let (z, lanes) = point.split_at(6);
    let (x, y) = (eq_table(&lanes[..3]), eq_table(&lanes[3..]));
    // In this field, eq(a, b) is the product of a_i + b_i + 1.
    let depth = z
        .iter()
        .zip(dense)
        .fold(Gf::ONE, |all, (&a, &b)| all * (a + b + Gf::ONE));
    let rows = eq_table(&dense[6..]);
    let rows = (0..5).fold(Gf::ZERO, |sum, i| sum + y[i] * rows[i]);
    let common = depth * rows;
    let constant = (0..64)
        .filter(|bit| (ROUND_CONSTANTS[ROUNDS - 1] >> bit) & 1 != 0)
        .fold(Gf::ZERO, |sum, bit| sum + eq_index(z, bit));
    (
        std::array::from_fn(|i| common * x[i]),
        constant * x[0] * y[0],
    )
}

/// The index of a cell on the state cube: z, then x, then y. The state
/// tables of this file have the index `64 * (x + 5 * y) + z`.
fn cube_index(cell: usize) -> usize {
    let (lane, z) = (cell / 64, cell % 64);
    z + 64 * (lane % 5) + 512 * (lane / 5)
}

/// Write a state table to the cells of a cube.
fn to_cube(state: &[Gf], cube: &mut [Gf]) {
    for (cell, &value) in state.iter().enumerate() {
        cube[cube_index(cell)] = value;
    }
}

/// The linear part of a round on a state of field elements: `L(state)`.
/// It is `linear` of the circuit with sums in the place of XORs.
fn push_forward(state: &[Gf]) -> Vec<Gf> {
    let mut parity = vec![Gf::ZERO; 5 * 64];
    for lane in 0..LANES {
        for z in 0..64 {
            parity[64 * (lane % 5) + z] += state[64 * lane + z];
        }
    }
    let mut next = vec![Gf::ZERO; STATE_BITS];
    for x in 0..5 {
        for y in 0..5 {
            let rotation = ROTATIONS[x + 5 * y] as usize;
            let target = 64 * (y + 5 * ((2 * x + 3 * y) % 5));
            for z in 0..64 {
                let value = state[64 * (x + 5 * y) + z]
                    + parity[64 * ((x + 4) % 5) + z]
                    + parity[64 * ((x + 1) % 5) + (z + 63) % 64];
                next[target + (z + rotation) % 64] = value;
            }
        }
    }
    next
}

/// The weight `<L^T eq(point, .), rc>` of each round constant, with no
/// table of the state. A constant has bits on the lane (0, 0) only, at 7
/// positions in all rounds. The weight of one position is the sum of 11
/// cells of `eq(point, .)`. The values are the values of `constant_weight`
/// on `pullback(state_eq(point))`.
pub(in crate::plonk::bitz::proof) fn constant_weights(point: &[Gf]) -> [Gf; ROUNDS] {
    let depth = eq_table(&point[..6]);
    let (x, y) = (eq_table(&point[6..9]), eq_table(&point[9..]));
    // The lane (u, v) of the pullback reads the lane (v, 2 (u - v)), at
    // the position rotated by its offset. See `pullback`.
    let lane = |u: usize, v: usize| x[v] * y[(2 * (u + 5 - v)) % 5];
    let own = lane(0, 0);
    let next: [Gf; 5] = std::array::from_fn(|v| lane(1, v));
    let before: [Gf; 5] = std::array::from_fn(|v| lane(4, v));
    let rotation = |u: usize, v: usize| ROTATIONS[u + 5 * v] as usize;
    let used = ROUND_CONSTANTS
        .iter()
        .fold(0, |all, constant| all | constant);
    let mut bits = [Gf::ZERO; 64];
    for (z, bit) in bits.iter_mut().enumerate() {
        if (used >> z) & 1 == 0 {
            continue;
        }
        let mut sum = ProductSum::default();
        sum.add(own, depth[(z + rotation(0, 0)) % 64]);
        for v in 0..5 {
            sum.add(next[v], depth[(z + rotation(1, v)) % 64]);
            sum.add(before[v], depth[(z + 1 + rotation(4, v)) % 64]);
        }
        *bit = sum.sum();
    }
    ROUND_CONSTANTS.map(|constant| {
        (0..64)
            .filter(|z| (constant >> z) & 1 != 0)
            .fold(Gf::ZERO, |sum, z| sum + bits[z])
    })
}

/// The row of the matrix `L` at a point of the rows, on the state cube:
/// `L~(point, .)`.
pub(in crate::plonk::bitz::proof) fn matrix_row(point: &[Gf]) -> Vec<Gf> {
    let mut row = vec![Gf::ZERO; CUBE];
    to_cube(&pullback(&state_eq(point)), &mut row);
    row
}

impl LayerClaim {
    /// The claim that a fold leaves open: the value of the matrix `L` at
    /// the point `rows` of its rows and the point `columns` of its columns
    /// (z, then x, then y).
    pub(in crate::plonk::bitz::proof) fn at(rows: Vec<Gf>, columns: &[Gf], value: Gf) -> Self {
        let lanes = eq_table(&columns[6..9]);
        let mut dense = columns[..6].to_vec();
        dense.extend_from_slice(&columns[9..]);
        Self {
            round: None,
            point: rows,
            dense,
            lanes: std::array::from_fn(|x| lanes[x]),
            value,
        }
    }

    /// The vector `w` of the columns: `eq(dense_z, z) lanes[x] eq(dense_y, y)`.
    fn column_state(&self) -> Vec<Gf> {
        let depth = eq_table(&self.dense[..6]);
        let rows = eq_table(&self.dense[6..]);
        let mut state = Vec::with_capacity(STATE_BITS);
        for &row in &rows[..5] {
            for &lane in &self.lanes {
                let lane = lane * row;
                state.extend(depth.iter().map(|&z| lane * z));
            }
        }
        state
    }

    /// The vector `w` of the columns on the state cube.
    pub(in crate::plonk::bitz::proof) fn column_table(&self) -> Vec<Gf> {
        let mut table = vec![Gf::ZERO; CUBE];
        to_cube(&self.column_state(), &mut table);
        table
    }

    /// The value of the vector `w` at a point of the cube (z, x, y).
    pub(in crate::plonk::bitz::proof) fn column_value(&self, point: &[Gf]) -> Gf {
        // In this field, eq(a, b) is the product of a_i + b_i + 1.
        let depth = self.dense[..6]
            .iter()
            .zip(point)
            .fold(Gf::ONE, |all, (&x, &y)| all * (x + y + Gf::ONE));
        let at = eq_table(&point[6..9]);
        let lanes = self
            .lanes
            .iter()
            .zip(&at)
            .fold(Gf::ZERO, |sum, (&lane, &at)| sum + lane * at);
        // The vector is zero at y >= 5.
        let (own, at) = (eq_table(&self.dense[6..]), eq_table(&point[9..]));
        let rows = (0..5).fold(Gf::ZERO, |sum, y| sum + own[y] * at[y]);
        depth * lanes * rows
    }

    /// The table of the rows on the state cube: `L w + scale * L(rc)`.
    /// The claim is `value = sum_s eq(point, s) * table[s]`.
    pub(in crate::plonk::bitz::proof) fn row_table(&self) -> Vec<Gf> {
        let mut state = push_forward(&self.column_state());
        if let Some(round) = self.round {
            let scale = self.scale();
            let mut constant = [0u64; LANES];
            constant[0] = ROUND_CONSTANTS[round];
            for (lane, bits) in linear(&constant).into_iter().enumerate() {
                for z in (0..64).filter(|z| (bits >> z) & 1 != 0) {
                    state[64 * lane + z] += scale;
                }
            }
        }
        let mut table = vec![Gf::ZERO; CUBE];
        to_cube(&state, &mut table);
        table
    }
}

/// The forms of the permutations at a point of the bits. `bits` gives a
/// value to each bit of the opening grid, and `constant` is the value of
/// the constant one. There are two tables on the cube of the permutation
/// index (high bits) and of the state (low bits): the value of each output
/// bit, and the value of each bit of `L(input)`.
///
/// EXPERIMENT (prover memory): a table holds the 1600 values of each
/// permutation of the circuit. The cube of 2^12 cells for each of the
/// 2^log permutations had about three times that size.
///
/// EXPERIMENT (engineering pass): this names one of the two tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plonk::bitz::proof) enum StateForm {
    /// The value of each output bit.
    Outputs,
    /// The value of each bit of `L(input)`.
    Inputs,
}

/// EXPERIMENT (engineering pass): one table of the forms, with the values
/// of the base (its `state_forms` made both tables at once). The fold
/// prover makes a table at each pass and drops it after, so the two tables (2 x 97 MiB on a note step) do not live through the
/// sumchecks of the other sides. Each permutation is its own work, so the
/// permutations run on the threads of the pool and write their own rows.
pub(in crate::plonk::bitz::proof) fn state_form(
    relation: &BinaryCircuit,
    start: usize,
    bits: &SplitEq,
    constant: Gf,
    form: StateForm,
) -> StateTable {
    let keccak = &relation.keccak;
    let cubes = 1 << arity(keccak.len());
    let mut states = vec![Gf::ZERO; STATE_BITS * keccak.len()];
    let fill = |(index, row): (usize, &mut [Gf])| match form {
        StateForm::Outputs => bits.fill(start + keccak.outputs[index] as usize, row),
        StateForm::Inputs => {
            let constants = keccak.constants(index);
            let mut state = vec![Gf::ZERO; STATE_BITS];
            for (bit, value) in state.iter_mut().enumerate() {
                let fixed = (constants[bit / 64] >> (bit % 64)) & 1 != 0;
                let mut sum = ProductSum::default();
                for &slot in keccak.terms(index, bit) {
                    bits.add(&mut sum, start + slot as usize);
                }
                *value = sum.sum() + if fixed { constant } else { Gf::ZERO };
            }
            row.copy_from_slice(&push_forward(&state));
        }
    };
    #[cfg(feature = "multicore")]
    states
        .par_chunks_exact_mut(STATE_BITS)
        .enumerate()
        .for_each(fill);
    #[cfg(not(feature = "multicore"))]
    states
        .chunks_exact_mut(STATE_BITS)
        .enumerate()
        .for_each(fill);
    // A permutation above the count has the input zero and a fixed output.
    let tail = match form {
        StateForm::Outputs => {
            let zero = layers(&[0; LANES]).1;
            (0..STATE_BITS)
                .map(|cell| {
                    if (zero[cell / 64] >> (cell % 64)) & 1 != 0 {
                        constant
                    } else {
                        Gf::ZERO
                    }
                })
                .collect()
        }
        StateForm::Inputs => Vec::new(),
    };
    StateTable {
        states,
        tail,
        cubes,
    }
}

impl KeccakPoint {
    /// The number of variables of the two tables of `forms`. `None` for a
    /// circuit without permutations.
    pub(in crate::plonk::bitz::proof) fn variables(relation: &BinaryCircuit) -> Option<usize> {
        let keccak = &relation.keccak;
        (!keccak.is_empty()).then(|| STATE_VARIABLES + arity(keccak.len()))
    }

    /// The point has the sizes of a point of this circuit.
    pub(in crate::plonk::bitz::proof) fn fits(&self, relation: &BinaryCircuit) -> bool {
        let log = arity(relation.keccak.len());
        [&self.output, &self.input]
            .iter()
            .all(|[tau, point]| tau.len() == log && point.len() == STATE_VARIABLES)
            && !self.layers.is_empty()
            && self.layers.iter().all(LayerClaim::fits)
    }

    /// The points of the input claim and of the output claim on the cube
    /// of `forms`: the state first, then the permutation index.
    pub(in crate::plonk::bitz::proof) fn cube_points(&self) -> [Vec<Gf>; 2] {
        [&self.input, &self.output].map(|[tau, point]| {
            let mut all = point.clone();
            all.extend_from_slice(tau);
            all
        })
    }

    /// EXPERIMENT (random start claim): the point of a fold with the
    /// coordinates that `many` gives, for the permutations of `relation`.
    /// Its one open equation on the linear layer has its true value.
    pub(in crate::plonk::bitz::proof) fn folded_at(
        relation: &BinaryCircuit,
        many: &mut impl FnMut(usize) -> Vec<Gf>,
    ) -> Self {
        let log = arity(relation.keccak.len());
        let output = [many(log), many(STATE_VARIABLES)];
        let input = [many(log), many(STATE_VARIABLES)];
        let eta = many(1)[0];
        let lanes = many(SLICES);
        let mut layer = LayerClaim {
            round: None,
            point: many(STATE_VARIABLES),
            dense: many(DENSE_ROUNDS),
            lanes: std::array::from_fn(|lane| lanes[lane]),
            value: Gf::ZERO,
        };
        layer.value = layer.true_value();
        Self {
            output,
            input,
            eta,
            layers: vec![layer],
        }
    }

    /// The point of a fold: the two points on the cube of `forms`, the
    /// challenge and the one open equation.
    pub(in crate::plonk::bitz::proof) fn folded(
        input: &[Gf],
        output: &[Gf],
        eta: Gf,
        layer: LayerClaim,
    ) -> Self {
        let split = |point: &[Gf]| {
            let (state, tau) = point.split_at(STATE_VARIABLES);
            [tau.to_vec(), state.to_vec()]
        };
        Self {
            output: split(output),
            input: split(input),
            eta,
            layers: vec![layer],
        }
    }
}

impl KeccakProof {
    /// The constant of the projection. Only the prover sets it. The proof
    /// bytes hold it in one sum with the constant of the bit gates.
    pub(in crate::plonk::bitz::proof) fn constant(&self) -> Gf {
        self.constant
    }

    /// The steps of `verify` without the weights of the linear layer and
    /// without the projection. Return the challenges with the open
    /// equations, and the part of the permutations in the target of the
    /// claim on the witness bits, without their public constant.
    pub(in crate::plonk::bitz::proof) fn verify_core(
        &self,
        relation: &BinaryCircuit,
        transcript: &mut Blake3Transcript,
    ) -> Option<(KeccakPoint, Gf)> {
        core(&self.bytes, relation.keccak.len(), transcript)
    }

    /// The bytes of the messages.
    pub(in crate::plonk::bitz::proof) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// The core for the messages `bytes` of a proof of `count` permutations.
pub(in crate::plonk::bitz::proof) fn core(
    bytes: &[u8],
    count: usize,
    transcript: &mut Blake3Transcript,
) -> Option<(KeccakPoint, Gf)> {
    let log = arity(count);
    if bytes.len() != proof_bytes(count) {
        return None;
    }
    transcript.absorb_slice(DOMAIN);
    let mut source = Source { transcript, bytes };
    let mut point = source.challenges(log + STATE_VARIABLES)?;
    let tau = point.split_off(STATE_VARIABLES);
    let value = source.receive()?;
    let output = [tau.clone(), point.clone()];
    let mut current = Claim { tau, point, value };
    let mut layers = Vec::with_capacity(ROUNDS - 1);
    for round in (0..ROUNDS).rev() {
        // The claim without the weight of the round constant. The
        // rounds of the index add to it, and each round of z and y
        // multiplies it by its challenge.
        let mut sum = current.value;
        let mut instance = Vec::with_capacity(log);
        for &tau in &current.tau {
            let [linear, square] = [source.receive()?, source.receive()?];
            let at = source.challenge()?;
            let constant = sum + tau * (linear + square);
            sum = constant + at * (linear + at * square);
            instance.push(at);
        }
        let mut dense = Vec::with_capacity(DENSE_ROUNDS);
        for _ in 0..DENSE_ROUNDS {
            let [constant, square, cube] =
                [source.receive()?, source.receive()?, source.receive()?];
            let at = source.challenge()?;
            let linear = sum + square + cube;
            sum = constant + at * (linear + at * (square + at * cube));
            dense.push(at);
        }
        let mut slices = [Gf::ZERO; SLICES];
        for slice in &mut slices {
            *slice = source.receive()?;
        }
        let claim = LayerClaim {
            round: Some(round),
            point: current.point.clone(),
            dense: dense.clone(),
            lanes: lane_values(&slices),
            value: sum,
        };
        if round + 1 == ROUNDS {
            let (weights, constant) = last_layer(&claim.point, &dense);
            if sum + claim.scale() * constant != layer_end(&weights, &slices) {
                return None;
            }
        } else {
            layers.push(claim);
        }
        let lanes = source.challenges(3)?;
        current = next_claim(instance, &dense, &lanes, &slices);
    }
    let eta = source.challenge()?;
    if !source.bytes.is_empty() {
        return None;
    }
    let target = eta * (value + eta * current.value);
    Some((
        KeccakPoint {
            output,
            input: [current.tau, current.point],
            eta,
            layers,
        },
        target,
    ))
}

#[cfg(test)]
mod tests {
    use super::{super::layer_weights, *};

    fn field(seed: u128) -> Gf {
        Gf::from_bits(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835) | 1)
    }

    fn points(seed: u128) -> (Vec<Gf>, Vec<Gf>) {
        let point = (0..STATE_VARIABLES as u128)
            .map(|i| field(100 * seed + i))
            .collect();
        let dense = (0..DENSE_ROUNDS as u128)
            .map(|i| field(100 * seed + 50 + i))
            .collect();
        (point, dense)
    }

    /// A true claim of a layer, as the core makes it.
    pub(in crate::plonk::bitz::proof) fn layer_claim(
        seed: u128,
        round: Option<usize>,
    ) -> LayerClaim {
        let (point, dense) = points(seed);
        let lanes = std::array::from_fn(|x| field(1000 * seed + x as u128));
        let weights = pullback(&state_eq(&point));
        let folded = fold_weights(&weights, &dense);
        let mut claim = LayerClaim {
            round,
            point,
            dense,
            lanes,
            value: Gf::ZERO,
        };
        claim.value = (0..SLICES).fold(Gf::ZERO, |sum, x| sum + folded[x] * lanes[x]);
        if let Some(round) = round {
            claim.value += claim.scale() * constant_weight(&weights, round);
        }
        claim
    }

    #[test]
    fn a_layer_claim_holds_and_a_changed_one_does_not() {
        for (seed, round) in [(1, Some(0)), (2, Some(22)), (3, None)] {
            let claim = layer_claim(seed, round);
            assert!(claim.holds());
            for change in 0..5 {
                let mut wrong = claim.clone();
                match change {
                    0 => wrong.value += Gf::ONE,
                    1 => wrong.point[7] += Gf::ONE,
                    2 => wrong.dense[8] += Gf::ONE,
                    3 => wrong.lanes[4] += Gf::ONE,
                    _ => wrong.round = Some(round.map_or(3, |round| (round + 1) % 23)),
                }
                assert!(!wrong.holds(), "seed {seed} change {change}");
            }
            // Round 23 has no matrix. It is not a claim.
            let mut wrong = claim.clone();
            wrong.round = Some(ROUNDS - 1);
            assert!(!wrong.holds());
        }
    }

    #[test]
    fn the_tables_of_a_fold_match_the_weights() {
        let (point, dense) = points(7);
        // `push_forward` is the transpose of `pullback`.
        let a: Vec<_> = (0..STATE_BITS as u128).map(|i| field(3 * i + 1)).collect();
        let b: Vec<_> = (0..STATE_BITS as u128).map(|i| field(5 * i + 2)).collect();
        let dot = |a: &[Gf], b: &[Gf]| a.iter().zip(b).fold(Gf::ZERO, |s, (&a, &b)| s + a * b);
        assert_eq!(dot(&b, &push_forward(&a)), dot(&pullback(&b), &a));
        // The weights of the round constants.
        let weights = pullback(&state_eq(&point));
        let constants = constant_weights(&point);
        for (round, &constant) in constants.iter().enumerate() {
            assert_eq!(constant, constant_weight(&weights, round), "{round}");
        }
        // The value of a claim is the sum of its row table at its point.
        let rows = eq_table(&point);
        for round in [Some(0), Some(13), None] {
            let claim = layer_claim(9, round);
            let table = claim.row_table();
            assert_eq!(dot(&table, &eq_table(&claim.point)), claim.value);
            // The value of the column vector at a point.
            let columns = claim.column_table();
            assert_eq!(dot(&columns, &rows), claim.column_value(&point));
            // The row of the matrix at a point, times the column vector.
            let mut plain = claim.clone();
            plain.round = None;
            plain.value = dot(&matrix_row(&plain.point), &columns);
            assert!(plain.holds());
        }
        // The claim of a fold is a value of the matrix at two points.
        let columns: Vec<_> = (0..STATE_VARIABLES as u128)
            .map(|i| field(900 + i))
            .collect();
        let value = dot(&matrix_row(&point), &eq_table(&columns));
        // The cells with no lane have no weight in the matrix.
        let claim = LayerClaim::at(point.clone(), &columns, value);
        assert!(claim.holds());
        let _ = dense;
    }

    #[test]
    fn the_last_layer_has_a_closed_form() {
        for seed in 0..3 {
            let point: Vec<_> = (0..STATE_VARIABLES as u128)
                .map(|i| field(100 * seed + i))
                .collect();
            let dense: Vec<_> = (0..DENSE_ROUNDS as u128)
                .map(|i| field(100 * seed + 50 + i))
                .collect();
            let weights = layer_weights(ROUNDS - 1, &point);
            let (folded, constant) = last_layer(&point, &dense);
            assert_eq!(folded, fold_weights(&weights, &dense));
            assert_eq!(constant, constant_weight(&weights, ROUNDS - 1));
        }
    }
}
