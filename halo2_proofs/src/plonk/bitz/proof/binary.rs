//! Batch binary gates and project their terminal claims onto the shared witness.

use maybe_rayon::prelude::*;

use crate::multicore::TheBestReduce;
use crate::plonk::bitz::{
    binary_field::{equality_table as eq_table, F128 as Gf},
    circuit::{
        binary::{Affine, Wire},
        relation::Packed,
    },
    pcs::{Shape, SumClaimGf},
    transcript::Blake3Transcript,
    BinaryCircuit,
};

use super::{
    codec::{read_rounds, take, write_rounds},
    sumcheck::{
        absorb, arity, check_work, combine, grind, prove_dot, replay, Round, SumcheckField,
    },
};

pub(super) struct BinaryProof {
    batch_nonce: u64,
    linear: Gf,
    products: Vec<Round<Gf>>,
    product_values: [Gf; 2],
    combine_nonce: u64,
}

impl BinaryProof {
    pub(super) fn prove(
        relation: &BinaryCircuit,
        start: usize,
        packed: &Packed,
        shape: &Shape,
        transcript: &mut Blake3Transcript,
    ) -> Result<(Self, SumClaimGf), &'static str> {
        let batch_nonce = grind(transcript);
        let weights = batch_weights(relation, transcript);
        let end = start
            .checked_add(relation.bits)
            .ok_or("binary witness overflow")?;
        if end > (1usize << shape.log_bits()) {
            return Err("binary opening shape mismatch");
        }
        let bits: Vec<_> = (start..end).map(|index| packed.bit(index)).collect();
        let derived = relation.derived_values(&bits);
        let linear = (&relation.gates)
            .into_par_iter()
            .zip(&weights)
            .filter_map(|(gate, &weight)| {
                (gate.linear.evaluate(&bits, &derived) ^ bits[gate.output as usize])
                    .then_some(weight)
            })
            .the_best_reduce(|| Gf::ZERO, |a, b| a + b)
            .unwrap_or(Gf::ZERO);
        absorb(transcript, linear);

        let (mut left, mut right): (Vec<_>, Vec<_>) = (&relation.products)
            .into_par_iter()
            .map(|&i| {
                let [a, b] = relation.gates[i].product.as_ref().expect("product gate");
                let a = if a.evaluate(&bits, &derived) {
                    Gf::ONE
                } else {
                    Gf::ZERO
                };
                let b = if b.evaluate(&bits, &derived) {
                    weights[i]
                } else {
                    Gf::ZERO
                };
                (a, b)
            })
            .unzip();
        if left.is_empty() {
            left.push(Gf::ZERO);
            right.push(Gf::ZERO);
        }
        let (products, point, product_values) = prove_dot(left, right, linear, transcript)?;
        product_values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        let combine_nonce = grind(transcript);
        let eta = Gf::challenge(transcript);
        let target = combine(linear, product_values, eta);
        let claim = project(relation, start, shape, &weights, &point, eta, target)
            .ok_or("binary opening shape mismatch")?;

        Ok((
            Self {
                batch_nonce,
                linear,
                products,
                product_values,
                combine_nonce,
            },
            claim,
        ))
    }

    pub(super) fn verify(
        &self,
        relation: &BinaryCircuit,
        start: usize,
        shape: &Shape,
        transcript: &mut Blake3Transcript,
    ) -> Option<SumClaimGf> {
        check_work(transcript, self.batch_nonce)?;
        let weights = batch_weights(relation, transcript);
        absorb(transcript, self.linear);
        let (claim, point) = replay(
            &self.products,
            arity(relation.products.len()),
            self.linear,
            transcript,
        )?;
        let [left, right] = self.product_values;
        if left * right != claim
            || (relation.products.is_empty() && self.product_values != [Gf::ZERO; 2])
        {
            return None;
        }
        self.product_values
            .iter()
            .for_each(|&value| absorb(transcript, value));
        check_work(transcript, self.combine_nonce)?;
        let eta = Gf::challenge(transcript);
        let target = combine(self.linear, self.product_values, eta);
        project(relation, start, shape, &weights, &point, eta, target)
    }

    pub(super) fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.batch_nonce.to_le_bytes());
        bytes.extend_from_slice(&self.linear.to_bytes());
        write_rounds(bytes, &self.products);
        for value in self.product_values {
            bytes.extend_from_slice(&value.to_bytes());
        }
        bytes.extend_from_slice(&self.combine_nonce.to_le_bytes());
    }

    pub(super) fn read(bytes: &mut &[u8], relation: &BinaryCircuit) -> Option<Self> {
        let batch_nonce = u64::from_le_bytes(take(bytes)?);
        let linear = Gf::from_bytes(take(bytes)?);
        let products = read_rounds(bytes, arity(relation.products.len()))?;
        let product_values = [Gf::from_bytes(take(bytes)?), Gf::from_bytes(take(bytes)?)];
        let combine_nonce = u64::from_le_bytes(take(bytes)?);
        Some(Self {
            batch_nonce,
            linear,
            products,
            product_values,
            combine_nonce,
        })
    }
}

fn batch_weights(relation: &BinaryCircuit, transcript: &mut Blake3Transcript) -> Vec<Gf> {
    let point: Vec<_> = (0..arity(relation.gates.len()))
        .map(|_| Gf::challenge(transcript))
        .collect();
    eq_table(&point)
}

fn accumulate(coefficients: &mut [Gf], derived: &mut [Gf], affine: &Affine, weight: Gf) -> Gf {
    for &wire in &affine.wires {
        match wire {
            Wire::Witness(slot) => coefficients[slot as usize] += weight,
            Wire::Derived(index) => derived[index as usize] += weight,
        }
    }
    if affine.constant {
        weight
    } else {
        Gf::ZERO
    }
}

fn project(
    relation: &BinaryCircuit,
    start: usize,
    shape: &Shape,
    weights: &[Gf],
    point: &[Gf],
    eta: Gf,
    mut target: Gf,
) -> Option<SumClaimGf> {
    let mut coefficients = vec![Gf::ZERO; relation.bits];
    let mut derived = vec![Gf::ZERO; relation.derived.len()];
    for (gate, &weight) in relation.gates.iter().zip(weights) {
        coefficients[gate.output as usize] += weight;
        target += accumulate(&mut coefficients, &mut derived, &gate.linear, weight);
    }
    // Bind both terminal product evaluations, including the right gate weight.
    let eta_squared = eta * eta;
    for (&i, weight) in relation.products.iter().zip(eq_table(point)) {
        let [left, right] = relation.gates[i].product.as_ref().expect("product gate");
        target += accumulate(&mut coefficients, &mut derived, left, eta * weight);
        target += accumulate(
            &mut coefficients,
            &mut derived,
            right,
            eta_squared * weight * weights[i],
        );
    }
    // Substitute each derived definition once in reverse construction order.
    for (i, affine) in relation.derived.iter().enumerate().rev() {
        let weight = derived[i];
        target += accumulate(&mut coefficients, &mut derived, affine, weight);
    }

    // Project the contiguous binary slice into one factored term per column.
    let rows = shape.rows();
    let end = start.checked_add(coefficients.len())?;
    if end > (1usize << shape.log_bits()) {
        return None;
    }
    let mut terms = Vec::new();
    for column in start / rows..end.div_ceil(rows) {
        let base = column * rows;
        let lo = start.max(base);
        let hi = end.min(base + rows);
        let mut row_weights = vec![Gf::ZERO; rows];
        row_weights[lo - base..hi - base].copy_from_slice(&coefficients[lo - start..hi - start]);
        let mut column_weights = vec![Gf::ZERO; shape.columns()];
        *column_weights.get_mut(column)? = Gf::ONE;
        terms.push((row_weights, column_weights));
    }
    SumClaimGf::new(*shape, terms, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::bitz::BinaryCircuitBuilder;

    #[test]
    fn input_only_and_affine_gates_have_checked_zero_products() {
        for affine in [false, true] {
            let mut builder = BinaryCircuitBuilder::new();
            let input = builder.input().unwrap();
            if affine {
                builder.assign(input, None).unwrap();
            }
            let circuit = builder.build();
            let start = 3;
            let shape = Shape::new(7, 0).unwrap();
            let mut witness = Packed::new(128);
            for (index, value) in circuit.evaluate(&[true]).unwrap().into_iter().enumerate() {
                if value {
                    witness.words[0] |= 1 << (start + index);
                }
            }
            let mut prover = Blake3Transcript::new();
            let (mut proof, _) =
                BinaryProof::prove(&circuit, start, &witness, &shape, &mut prover).unwrap();
            assert!(proof.products.is_empty());
            assert_eq!(proof.product_values, [Gf::ZERO; 2]);
            assert!(proof
                .verify(&circuit, start, &shape, &mut Blake3Transcript::new(),)
                .is_some());
            proof.product_values[0] = Gf::ONE;
            assert!(proof
                .verify(&circuit, start, &shape, &mut Blake3Transcript::new(),)
                .is_none());
            assert!(BinaryProof::prove(
                &circuit,
                128,
                &witness,
                &shape,
                &mut Blake3Transcript::new(),
            )
            .is_err());
        }
    }
}
