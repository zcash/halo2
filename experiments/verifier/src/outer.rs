//! The Pallas side of the outer statement, and the outer statement itself.
//!
//! The Pallas side is a halo2 circuit with one gate: a sum of products of
//! shifted cells, linear cells and a constant. A cell can be bound to bit
//! wires of the binary circuit, copied to another cell, or made public.

use ff::{Field, PrimeField};
use halo2_proofs::{
    circuit::{Layouter, SimpleFloorPlanner, Value},
    plonk::{
        bitz::{BinaryCircuit, BinaryWire, CircuitCounts, Key, OpeningProfile, Proof},
        Advice, Circuit as PlonkCircuit, Column, ConstraintSystem, Error, Fixed, Instance,
    },
    poly::Rotation,
};
use pasta_curves::pallas::Base as Fp;
use recursion::GadgetError;

use crate::dual::{bit, V};

/// A cell of the Pallas side: the advice column and the row.
pub type Cell = (usize, usize);

/// The products of one gate row.
pub const PRODUCTS: usize = 4;
/// The linear cells of one gate row.
pub const LINEAR: usize = 4;
const ADVICE: usize = 2 * PRODUCTS + LINEAR;
const FIXED: usize = 3 * PRODUCTS + LINEAR + 1;

/// A value of the Pallas field in a cell.
#[derive(Clone, Copy, Debug)]
pub struct Pv {
    pub cell: Cell,
    pub value: Fp,
}

/// One product of a gate row: `scale * (left + left_shift) * (right + right_shift)`.
#[derive(Clone, Copy, Debug)]
pub struct Product {
    pub scale: Fp,
    pub left: Pv,
    pub left_shift: Fp,
    pub right: Pv,
    pub right_shift: Fp,
}

impl Product {
    /// `left * right`.
    pub fn of(left: Pv, right: Pv) -> Self {
        Self {
            scale: Fp::ONE,
            left,
            left_shift: Fp::ZERO,
            right,
            right_shift: Fp::ZERO,
        }
    }

    /// `left * (1 - right)`.
    pub fn of_complement(left: Pv, right: Pv) -> Self {
        Self {
            scale: -Fp::ONE,
            left,
            left_shift: Fp::ZERO,
            right,
            right_shift: -Fp::ONE,
        }
    }

    fn value(&self) -> Fp {
        self.scale * (self.left.value + self.left_shift) * (self.right.value + self.right_shift)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    /// The cells of the products (left, right for each one), then the
    /// linear cells.
    values: [Fp; ADVICE],
    /// For each product: the scale and the two shifts. Then the
    /// coefficient of each linear cell. Then the constant.
    fixed: [Fp; FIXED],
}

impl Row {
    fn empty() -> Self {
        Self {
            values: [Fp::ZERO; ADVICE],
            fixed: [Fp::ZERO; FIXED],
        }
    }

    fn holds(&self) -> bool {
        let mut sum = self.fixed[FIXED - 1];
        for k in 0..PRODUCTS {
            let [scale, left, right] = [0, 1, 2].map(|i| self.fixed[3 * k + i]);
            sum += scale * (self.values[2 * k] + left) * (self.values[2 * k + 1] + right);
        }
        for l in 0..LINEAR {
            sum += self.fixed[3 * PRODUCTS + l] * self.values[2 * PRODUCTS + l];
        }
        sum == Fp::ZERO
    }
}

/// The Pallas side under construction, and the halo2 circuit of it.
///
/// One gate row is `sum_k s_k (a_k + p_k)(b_k + q_k) + sum_l g_l c_l + k = 0`
/// with `PRODUCTS` products and `LINEAR` linear cells. The key is compiled
/// with the elimination of linear advice: a cell that a row defines as a
/// linear form without a constant gets no slot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pallas {
    rows: Vec<Row>,
    copies: Vec<(Cell, Cell)>,
    public: Vec<Cell>,
    /// The cells that are bound to bits: the cell, the first slot and the width.
    bindings: Vec<(Cell, usize, usize)>,
}

impl Pallas {
    /// EXPERIMENT (engineering pass): give back the spare capacity of the
    /// vectors. The rows grow one at a time while the circuit is built, so
    /// the capacity of the rows doubles: a note step holds 19,003 rows in
    /// room for 32,768 (13 MiB of spare room), and the witness keeps them
    /// through the whole prover. The values do not change.
    pub fn shrink_to_fit(&mut self) {
        self.rows.shrink_to_fit();
        self.copies.shrink_to_fit();
        self.public.shrink_to_fit();
        self.bindings.shrink_to_fit();
    }

    /// The number of gate rows.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// The public values, in the order of the instance column.
    pub fn instance(&self) -> Vec<Fp> {
        self.public
            .iter()
            .map(|&(column, row)| self.rows[row].values[column])
            .collect()
    }

    /// Add one row: the products, the linear terms and the constant sum
    /// to zero. With `define`, the row has one more linear cell with the
    /// coefficient minus one: the new cell holds the sum.
    fn row(
        &mut self,
        products: &[Product],
        linear: &[(Fp, Pv)],
        constant: Fp,
        define: bool,
    ) -> Option<Pv> {
        assert!(products.len() <= PRODUCTS, "too many products for one row");
        assert!(
            linear.len() + usize::from(define) <= LINEAR,
            "too many linear cells for one row"
        );
        let index = self.rows.len();
        let mut row = Row::empty();
        let mut sum = constant;
        for (k, product) in products.iter().enumerate() {
            row.values[2 * k] = product.left.value;
            row.values[2 * k + 1] = product.right.value;
            row.fixed[3 * k] = product.scale;
            row.fixed[3 * k + 1] = product.left_shift;
            row.fixed[3 * k + 2] = product.right_shift;
            self.copies.push(((2 * k, index), product.left.cell));
            self.copies.push(((2 * k + 1, index), product.right.cell));
            sum += product.value();
        }
        for (l, &(coefficient, cell)) in linear.iter().enumerate() {
            row.values[2 * PRODUCTS + l] = cell.value;
            row.fixed[3 * PRODUCTS + l] = coefficient;
            self.copies.push(((2 * PRODUCTS + l, index), cell.cell));
            sum += coefficient * cell.value;
        }
        row.fixed[FIXED - 1] = constant;
        let defined = define.then(|| {
            row.values[ADVICE - 1] = sum;
            row.fixed[FIXED - 2] = -Fp::ONE;
            Pv {
                cell: (ADVICE - 1, index),
                value: sum,
            }
        });
        self.rows.push(row);
        defined
    }

    /// Require `sum products + sum linear + constant = 0`.
    pub fn constrain(&mut self, products: &[Product], linear: &[(Fp, Pv)], constant: Fp) {
        self.row(products, linear, constant, false);
    }

    /// A new cell with the value `sum products + sum linear + constant`.
    pub fn define(&mut self, products: &[Product], linear: &[(Fp, Pv)], constant: Fp) -> Pv {
        self.row(products, linear, constant, true)
            .expect("the row defines a cell")
    }

    /// The sum of any number of products, with `PRODUCTS` products for
    /// each row. An empty list gives a constant zero.
    pub fn sum(&mut self, products: &[Product]) -> Pv {
        let mut sum: Option<Pv> = None;
        for chunk in products.chunks(PRODUCTS) {
            let carried: Vec<(Fp, Pv)> = sum.iter().map(|&cell| (Fp::ONE, cell)).collect();
            sum = Some(self.define(chunk, &carried, Fp::ZERO));
        }
        sum.unwrap_or_else(|| self.constant(Fp::ZERO))
    }

    /// A free cell. A binding or a copy gives it a meaning.
    pub fn free(&mut self, value: Fp) -> Pv {
        let row = self.rows.len();
        let mut values = Row::empty();
        values.values[2 * PRODUCTS] = value;
        self.rows.push(values);
        Pv {
            cell: (2 * PRODUCTS, row),
            value,
        }
    }

    /// A cell with a public constant.
    pub fn constant(&mut self, value: Fp) -> Pv {
        self.define(&[], &[], value)
    }

    /// `x * y`.
    pub fn mul(&mut self, x: Pv, y: Pv) -> Pv {
        self.define(&[Product::of(x, y)], &[], Fp::ZERO)
    }

    /// `p x + q y + k` for public constants `p`, `q` and `k`.
    pub fn linear(&mut self, p: Fp, x: Pv, q: Fp, y: Pv, k: Fp) -> Pv {
        self.define(&[], &[(p, x), (q, y)], k)
    }

    /// `x + y`.
    pub fn add(&mut self, x: Pv, y: Pv) -> Pv {
        self.linear(Fp::ONE, x, Fp::ONE, y, Fp::ZERO)
    }

    /// `x - y`.
    pub fn sub(&mut self, x: Pv, y: Pv) -> Pv {
        self.linear(Fp::ONE, x, -Fp::ONE, y, Fp::ZERO)
    }

    /// Require `x = y`.
    pub fn equal(&mut self, x: Pv, y: Pv) {
        self.copies.push((x.cell, y.cell));
    }

    /// Require `x * y = z`.
    pub fn check_mul(&mut self, x: Pv, y: Pv, z: Pv) {
        self.constrain(&[Product::of(x, y)], &[(-Fp::ONE, z)], Fp::ZERO);
    }

    /// Make a cell public: the next row of the instance column.
    pub fn publish(&mut self, x: Pv) {
        self.public.push(x.cell);
    }

    /// Tell if the values satisfy each gate row, each copy and each
    /// binding. `bits` is the evaluated witness of the binary circuit.
    pub fn satisfied(&self, bits: &[bool]) -> bool {
        let gates = self.rows.iter().all(Row::holds);
        let value = |(column, row): Cell| self.rows[row].values[column];
        let copies = self
            .copies
            .iter()
            .all(|&(left, right)| value(left) == value(right));
        let bindings = self.bindings.iter().all(|&(cell, start, width)| {
            let mut repr = [0u8; 32];
            for (i, &bit) in bits[start..start + width].iter().enumerate() {
                repr[i / 8] |= u8::from(bit) << (i % 8);
            }
            // A binding has less than 255 bits: the integer is below the modulus.
            Option::<Fp>::from(Fp::from_repr(repr)) == Some(value(cell))
        });
        gates && copies && bindings
    }

    fn without_values(&self) -> Self {
        let mut clear = self.clone();
        for row in &mut clear.rows {
            row.values = [Fp::ZERO; ADVICE];
        }
        clear
    }
}

/// The columns of the Pallas side.
#[derive(Clone, Debug)]
pub struct Config {
    advice: [Column<Advice>; ADVICE],
    fixed: [Column<Fixed>; FIXED],
    instance: Column<Instance>,
}

impl PlonkCircuit<Fp> for Pallas {
    type Config = Config;
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        self.without_values()
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let advice = [(); ADVICE].map(|_| meta.advice_column());
        let fixed = [(); FIXED].map(|_| meta.fixed_column());
        let instance = meta.instance_column();
        for column in advice {
            meta.enable_equality(column);
        }
        meta.enable_equality(instance);
        meta.create_gate("arithmetic", |meta| {
            let cells = advice.map(|column| meta.query_advice(column, Rotation::cur()));
            let fixed = fixed.map(|column| meta.query_fixed(column));
            let mut sum = fixed[FIXED - 1].clone();
            for k in 0..PRODUCTS {
                let left = cells[2 * k].clone() + fixed[3 * k + 1].clone();
                let right = cells[2 * k + 1].clone() + fixed[3 * k + 2].clone();
                sum = sum + fixed[3 * k].clone() * left * right;
            }
            for l in 0..LINEAR {
                sum = sum + fixed[3 * PRODUCTS + l].clone() * cells[2 * PRODUCTS + l].clone();
            }
            vec![sum]
        });
        Config {
            advice,
            fixed,
            instance,
        }
    }

    fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
        let cells = layouter.assign_region(
            || "arithmetic",
            |mut region| {
                let mut cells = Vec::with_capacity(self.rows.len());
                for (index, row) in self.rows.iter().enumerate() {
                    for (column, value) in config.fixed.iter().zip(row.fixed) {
                        region.assign_fixed(|| "fixed", *column, index, || Value::known(value))?;
                    }
                    let mut assigned = Vec::with_capacity(ADVICE);
                    for (column, value) in config.advice.iter().zip(row.values) {
                        let cell = region.assign_advice(
                            || "advice",
                            *column,
                            index,
                            || Value::known(value),
                        )?;
                        assigned.push(cell.cell());
                    }
                    cells.push(assigned);
                }
                for &((left_column, left_row), (right_column, right_row)) in &self.copies {
                    region.constrain_equal(
                        cells[left_row][left_column],
                        cells[right_row][right_column],
                    )?;
                }
                Ok(cells)
            },
        )?;
        for (index, &(column, row)) in self.public.iter().enumerate() {
            layouter.constrain_instance(cells[row][column], config.instance, index)?;
        }
        Ok(())
    }
}

impl V {
    /// A Pallas cell that holds the integer of committed bit wires, the
    /// lowest bit first. At most 254 bits: the integer is below the modulus.
    pub fn bound(&mut self, wires: &[BinaryWire], value: Fp) -> Result<Pv, GadgetError> {
        let cell = self.pallas.free(value);
        self.bind(cell, wires)?;
        Ok(cell)
    }

    /// Bind a cell to bit wires, the lowest bit first. `Witness::new`
    /// copies the wires of all bindings to one region of slots and binds
    /// the cells there. So the Pallas side reads one region of the witness.
    pub fn bind(&mut self, cell: Pv, wires: &[BinaryWire]) -> Result<(), GadgetError> {
        if wires.is_empty() || wires.len() >= Fp::NUM_BITS as usize {
            return Err(GadgetError::Length);
        }
        for wire in wires {
            bit(self.circuit.builder.validate(wire))?;
        }
        match self
            .bound_bits
            .iter_mut()
            .find(|(source, _)| *source == self.source)
        {
            Some((_, bits)) => *bits += wires.len(),
            None => self.bound_bits.push((self.source, wires.len())),
        }
        self.pending.push((cell, wires.to_vec()));
        if !self.options.one_region {
            self.flush_bindings()?;
        }
        Ok(())
    }

    /// Copy the wires of each binding to new slots, in the order of the
    /// bindings, and bind the cells.
    fn flush_bindings(&mut self) -> Result<(), GadgetError> {
        for (cell, wires) in std::mem::take(&mut self.pending) {
            // Without the one region, slots in order are used as they are.
            let builder = &self.circuit.builder;
            let first = builder.wire_index(&wires[0]);
            let in_order = !self.options.one_region
                && first.is_ok_and(|first| {
                    wires
                        .iter()
                        .enumerate()
                        .all(|(i, wire)| builder.wire_index(wire) == Ok(first + i))
                });
            let mut slots = Vec::with_capacity(wires.len());
            for wire in wires {
                slots.push(if in_order {
                    wire
                } else {
                    bit(self.circuit.builder.assign(wire, None))?
                });
            }
            let start = bit(self.circuit.builder.wire_index(&slots[0]))?;
            bit(self.circuit.builder.bind(cell.cell, &slots))?;
            self.pallas.bindings.push((cell.cell, start, slots.len()));
        }
        Ok(())
    }
}

/// The sizes of the outer statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OuterCounts {
    pub bits: usize,
    pub gf_rows: usize,
    pub and_gates: usize,
    pub pallas_rows: usize,
    pub compressions: usize,
    /// Keccak permutations.
    pub permutations: usize,
}

/// A failure of the outer statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OuterError {
    /// A gadget failed while the circuit was finished.
    Gadget(GadgetError),
    /// Hinoki refused the circuit or the witness. Hinoki reports text.
    Hinoki(String),
    /// The witness has no binary circuit: `Witness::release_circuit` ran.
    CircuitReleased,
    /// The sizes of the built circuit are not the sizes of the binary
    /// circuit of the key: the witness is not a witness of this key.
    CircuitCounts,
}

impl std::fmt::Display for OuterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gadget(error) => write!(f, "{error}"),
            Self::Hinoki(error) => write!(f, "{error}"),
            Self::CircuitReleased => write!(f, "the witness has no binary circuit"),
            Self::CircuitCounts => {
                write!(
                    f,
                    "the built circuit has not the sizes of the circuit of the key"
                )
            }
        }
    }
}

impl std::error::Error for OuterError {}

/// A finished verifier circuit with its witness.
pub struct Witness {
    pub binary: BinaryCircuit,
    pub inputs: Vec<bool>,
    pub pallas: Pallas,
    pub counts: OuterCounts,
    /// The labels of the checks that the native values do not pass.
    pub failures: Vec<String>,
    /// The bits that Pallas cells read, by source.
    pub bound_bits: Vec<(&'static str, usize)>,
    /// The private inputs that no proof byte holds: a name, the place of
    /// the first bit in `inputs` and the number of bits.
    pub auxiliary: Vec<(String, usize, usize)>,
    /// EXPERIMENT (in-place cells): the compile mode of the key.
    pub in_place: bool,
    /// EXPERIMENT (prover memory): `binary` is empty (`release_circuit`,
    /// or a build with `Options::slots_only`).
    pub released: bool,
    /// EXPERIMENT (prover memory): the sizes of the built binary circuit.
    pub circuit_counts: CircuitCounts,
}

impl Witness {
    /// Finish the circuit of `v`.
    pub fn new(v: V) -> Result<Self, OuterError> {
        let mut v = v;
        v.flush_bindings().map_err(OuterError::Gadget)?;
        let V {
            circuit,
            failures,
            pallas,
            auxiliary,
            bound_bits,
            options,
            ..
        } = v;
        let compressions = circuit.compressions;
        // The last zero checks are gates and rows: finish, then count.
        let mut circuit = circuit;
        circuit.flush_zeros().map_err(OuterError::Gadget)?;
        let circuit_counts = circuit.builder.counts();
        let (binary, mut inputs) = circuit.finish().map_err(OuterError::Gadget)?;
        // EXPERIMENT (engineering pass): the witness keeps these vectors
        // through the prover; it needs no spare room in them.
        let mut pallas = pallas;
        pallas.shrink_to_fit();
        inputs.shrink_to_fit();
        let counts = OuterCounts {
            bits: circuit_counts.bits(),
            gf_rows: circuit_counts.gf_rows(),
            and_gates: circuit_counts.products(),
            pallas_rows: pallas.rows(),
            compressions,
            permutations: circuit_counts.permutations(),
        };
        Ok(Self {
            binary,
            inputs,
            pallas,
            counts,
            failures,
            bound_bits,
            auxiliary,
            in_place: options.in_place,
            // A builder with slots only stored no circuit.
            released: options.slots_only,
            circuit_counts,
        })
    }

    /// EXPERIMENT (prover memory): check that the built circuit has the
    /// sizes of the binary circuit of a key. A witness of a build with
    /// `Options::slots_only` has no circuit to compare, and no witness
    /// check (`satisfied`). This check finds a build that is not the
    /// build of the key. A wrong witness of the right circuit gives a
    /// proof that the next verifier refuses.
    pub fn check_key(&self, key: &Key) -> Result<(), OuterError> {
        if self.circuit_counts == key.binary_counts() {
            Ok(())
        } else {
            Err(OuterError::CircuitCounts)
        }
    }

    /// EXPERIMENT (prover memory): drop the binary circuit of this witness.
    /// The key holds the same circuit, and `Outer::prove` reads only the
    /// inputs and the Pallas rows. After this call `satisfied` is false
    /// and no key can be compiled from this witness.
    pub fn release_circuit(&mut self) {
        self.binary = BinaryCircuit::default();
        self.released = true;
    }

    /// Tell if the witness satisfies each product row of the binary
    /// circuit (the rows hold each equality check and each zero check),
    /// and each gate, copy and binding of the Pallas side.
    pub fn satisfied(&self) -> bool {
        !self.released
            && self.binary.evaluate(&self.inputs).is_ok_and(|bits| {
                self.binary.gf_rows_satisfied(&bits)
                    && self.binary.gf_exps_satisfied(&bits)
                    && self.pallas.satisfied(&bits)
            })
    }
}

/// The compiled outer statement.
pub struct Outer {
    pub key: Key,
    pub counts: OuterCounts,
}

impl Outer {
    /// Compile the circuit of a witness. The key does not hold the witness.
    pub fn compile(witness: &Witness, ladder: &str) -> Result<Self, OuterError> {
        if witness.released {
            return Err(OuterError::CircuitReleased);
        }
        let mut k = 4;
        while (1usize << k) < witness.pallas.rows() + 16 {
            k += 1;
        }
        let profile = OpeningProfile {
            ladder,
            row_log: None,
            recursive_k: 3,
            query_grinding: 18,
            final_log: 0,
        };
        let circuit = witness.pallas.without_values();
        let domain = b"experiment first recursion";
        let binary = witness.binary.clone();
        let key = if witness.in_place {
            Key::from_circuit_with_cells_in_place(k, &circuit, domain, None, binary, true, profile)
        } else {
            Key::from_circuit_with_linear_advice_elimination(
                k, &circuit, domain, None, binary, profile,
            )
        }
        .map_err(OuterError::Hinoki)?;
        Ok(Self {
            key,
            counts: witness.counts,
        })
    }

    /// Make a proof for a witness of the same circuit.
    pub fn prove(&self, witness: &Witness) -> Result<Vec<u8>, OuterError> {
        let instance = witness.pallas.instance();
        self.key
            .prove_circuit_with_binary(&witness.pallas, &[&instance], &witness.inputs)
            .map(|proof| proof.to_bytes())
            .map_err(OuterError::Hinoki)
    }

    /// Decode and verify proof bytes against public values.
    pub fn verify(&self, instance: &[Fp], proof: &[u8]) -> bool {
        Proof::from_bytes(&self.key, proof)
            .is_some_and(|proof| self.key.verify(&[instance], &proof))
    }
}
