//! The Pallas side of a test statement and the proof of a finished circuit.
//!
//! The Pallas side holds one advice cell for each public word. Each cell is
//! bound to 128 bits of the binary circuit and copied to the instance.

use ff::PrimeField;
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{BinaryWire, Key, OpeningProfile, Proof},
        Advice, Circuit as PlonkCircuit, Column, ConstraintSystem, Error, Instance,
    },
};
use pasta_curves::pallas::Base as Fp;

use crate::{bit, Circuit, GadgetError, WORD_BITS};

/// One advice column. Each cell is copied to the instance row of its index.
#[derive(Clone, Default)]
pub struct Cells {
    values: Vec<Fp>,
}

impl PlonkCircuit<Fp> for Cells {
    type Config = (Column<Advice>, Column<Instance>);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Self {
            values: vec![Fp::zero(); self.values.len()],
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = meta.advice_column();
        let instance = meta.instance_column();
        meta.enable_equality(advice);
        meta.enable_equality(instance);
        (advice, instance)
    }

    fn synthesize(
        &self,
        (advice, instance): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "public cells",
            |mut region| {
                (0..self.values.len())
                    .map(|row| {
                        region
                            .assign_advice(
                                || "word",
                                advice,
                                row,
                                || Value::known(self.values[row]),
                            )
                            .map(|cell| cell.cell())
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
        )?;
        for (row, cell) in cells.into_iter().enumerate() {
            layouter.constrain_instance(cell, instance, row)?;
        }
        Ok(())
    }
}

/// The public words of a statement: each is 128 committed bits and a value.
#[derive(Default)]
pub struct Public {
    values: Vec<u128>,
}

impl Public {
    /// Bind 128 contiguous committed bits to the next public cell.
    pub fn publish(
        &mut self,
        circuit: &mut Circuit,
        bits: &[BinaryWire],
        value: u128,
    ) -> Result<(), GadgetError> {
        if bits.len() != WORD_BITS {
            return Err(GadgetError::Length);
        }
        bit(circuit.builder.bind((0, self.values.len()), bits))?;
        self.values.push(value);
        Ok(())
    }

    /// The public words.
    pub fn values(&self) -> &[u128] {
        &self.values
    }
}

/// The sizes of the binary circuit of a statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CircuitCounts {
    /// Witness bits of the binary circuit.
    pub bits: usize,
    /// Product rows over GF(2^128).
    pub gf_rows: usize,
    /// Bit gates with a product.
    pub and_gates: usize,
    /// Word additions in the Pallas relation.
    pub word_additions: usize,
}

/// A compiled statement with its witness.
pub struct Statement {
    pub key: Key,
    pub counts: CircuitCounts,
    cells: Cells,
    pub instance: Vec<Fp>,
    inputs: Vec<bool>,
}

/// A failure to build or to prove a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatementError {
    /// A gadget failed while the circuit was finished.
    Gadget(GadgetError),
    /// Hinoki refused the circuit or the witness. Hinoki reports text.
    Hinoki(String),
}

impl std::fmt::Display for StatementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gadget(error) => write!(f, "{error}"),
            Self::Hinoki(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StatementError {}

impl Statement {
    /// Compile a finished circuit with its public words.
    pub fn compile(
        circuit: Circuit,
        public: &Public,
        ladder: &str,
        query_grinding: usize,
    ) -> Result<Self, StatementError> {
        let (binary, inputs) = circuit.finish().map_err(StatementError::Gadget)?;
        let counts = CircuitCounts {
            bits: binary.bit_count(),
            gf_rows: binary.gf_row_count(),
            and_gates: binary.and_gate_count(),
            word_additions: binary.word_addition_count(),
        };
        let instance: Vec<_> = public
            .values
            .iter()
            .map(|&word| Fp::from_u128(word))
            .collect();
        let cells = Cells {
            values: instance.clone(),
        };
        let mut k = 4;
        while (1usize << k) < instance.len() + 16 {
            k += 1;
        }
        let key = Key::from_circuit_with_binary(
            k,
            &cells.without_witnesses(),
            b"experiment recursion gadgets",
            None,
            binary,
            OpeningProfile {
                ladder,
                row_log: None,
                recursive_k: 3,
                query_grinding,
                final_log: 0,
            },
        )
        .map_err(StatementError::Hinoki)?;
        Ok(Self {
            key,
            counts,
            cells,
            instance,
            inputs,
        })
    }

    /// Make a proof and give its bytes.
    pub fn prove(&self) -> Result<Vec<u8>, StatementError> {
        self.key
            .prove_circuit_with_binary(&self.cells, &[&self.instance], &self.inputs)
            .map(|proof| proof.to_bytes())
            .map_err(StatementError::Hinoki)
    }

    /// Decode and verify proof bytes against the given public words.
    pub fn verify(&self, instance: &[Fp], proof: &[u8]) -> bool {
        Proof::from_bytes(&self.key, proof)
            .is_some_and(|proof| self.key.verify(&[instance], &proof))
    }
}
