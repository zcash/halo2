//! Sinsemilla and scalar multiplication over complete point addition.
//!
//! The chip adds with [`CompleteAddChip`] alone, for circuits that may not rely on the
//! incomplete additions of the Sinsemilla and ECC chips. It witnesses each Sinsemilla
//! generator and each multiple of a base that a bit of the scalar selects, binds the
//! witnessed point with a lookup or a gate, and adds it to an accumulator.

use super::{CompleteAddChip, CompleteAddConfig, EccPoint};
use crate::utilities::rigidity::{self, Witness};
use ff::PrimeField;
use group::{Curve, CurveAffine as _, Group};
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Fixed, Selector, TableColumn},
    poly::Rotation,
};
use pasta_curves::{arithmetic::CurveAffine as _, pallas};
use sinsemilla::{K, SINSEMILLA_S};

type Cell = AssignedCell<pallas::Base, pallas::Base>;

// Complete addition reads the coordinates of two points and five hints.
const COORDINATES: usize = 4;
const HINTS: usize = 5;

/// Configuration of the complete-addition Sinsemilla and scalar-multiplication chip.
#[derive(Clone, Debug)]
pub struct CompleteCurveConfig {
    add: CompleteAddConfig,
    generator_table: [TableColumn; 4],
    pack_columns: [Column<Advice>; K],
    pack: Selector,
    lookup: Selector,
    select_variable: Selector,
    bit: Column<Advice>,
    point: [Column<Advice>; 2],
    base: [Column<Fixed>; 2],
    select: Selector,
}

impl CompleteCurveConfig {
    /// Configures the chip over one advice column per bit of a Sinsemilla symbol, which
    /// the caller equality-enables. Complete addition uses the first nine.
    pub fn configure(
        meta: &mut ConstraintSystem<pallas::Base>,
        advices: [Column<Advice>; K],
    ) -> Self {
        let add = CompleteAddChip::configure(meta, std::array::from_fn(|i| advices[i]));
        let generator_table = std::array::from_fn(|_| meta.lookup_table_column());
        let bit = advices[0];
        let point = [advices[1], advices[2]];
        let base: [Column<Fixed>; 2] = std::array::from_fn(|_| meta.fixed_column());
        let select = meta.selector();
        meta.create_gate("select a fixed doubling or identity", |meta| {
            let q = meta.query_selector(select);
            let bit = meta.query_advice(bit, Rotation::cur());
            point
                .into_iter()
                .zip(base)
                .map(|(result, base)| {
                    let result = meta.query_advice(result, Rotation::cur());
                    q.clone() * (result - bit.clone() * meta.query_fixed(base))
                })
                .collect::<Vec<_>>()
        });
        let pack = meta.selector();
        let lookup = meta.complex_selector();
        meta.create_gate("pack Sinsemilla symbol", |meta| {
            let q = meta.query_selector(pack);
            let word = meta.query_advice(advices[0], Rotation::next());
            let sum = advices
                .into_iter()
                .enumerate()
                .fold(word, |acc, (bit, col)| {
                    acc - meta.query_advice(col, Rotation::cur()) * pallas::Base::from(1 << bit)
                });
            [q * sum]
        });
        meta.lookup_with_key(|meta| {
            let q = meta.query_selector(lookup);
            let [tag, index, x, y] = generator_table;
            let [word, x_p, y_p] = [bit, point[0], point[1]]
                .map(|c| q.clone() * meta.query_advice(c, Rotation::cur()));
            vec![
                (q, tag, true),
                (word, index, true),
                (x_p, x, false),
                (y_p, y, false),
            ]
        });
        let select_variable = meta.selector();
        meta.create_gate("select variable point or identity", |meta| {
            let q = meta.query_selector(select_variable);
            let bit = meta.query_advice(bit, Rotation::cur());
            point
                .into_iter()
                .zip([advices[3], advices[4]])
                .map(|(result, base)| {
                    q.clone()
                        * (meta.query_advice(result, Rotation::cur())
                            - bit.clone() * meta.query_advice(base, Rotation::cur()))
                })
                .collect::<Vec<_>>()
        });
        Self {
            add,
            generator_table,
            pack_columns: advices,
            pack,
            lookup,
            select_variable,
            bit,
            point,
            base,
            select,
        }
    }

    /// Coordinate and hint columns of the complete-addition gate.
    pub fn addition_columns(&self) -> ([Column<Advice>; COORDINATES], [Column<Advice>; HINTS]) {
        (
            std::array::from_fn(|coordinate| self.pack_columns[coordinate]),
            std::array::from_fn(|hint| self.pack_columns[COORDINATES + hint]),
        )
    }

    /// Load the table of Sinsemilla generators.
    pub fn load(&self, layouter: &mut impl Layouter<pallas::Base>) -> Result<(), Error> {
        layouter.assign_table(
            || "Sinsemilla generators",
            |mut table| {
                let mut assign = |row, values: [pallas::Base; 4]| -> Result<(), Error> {
                    for (column, value) in self.generator_table.into_iter().zip(values) {
                        table.assign_cell(
                            || "generator table entry",
                            column,
                            row,
                            || Value::known(value),
                        )?;
                    }
                    Ok(())
                };
                assign(0, [pallas::Base::zero(); 4])?;
                for (index, (x, y)) in SINSEMILLA_S.iter().enumerate() {
                    assign(
                        index + 1,
                        [
                            pallas::Base::one(),
                            pallas::Base::from(index as u64),
                            *x,
                            *y,
                        ],
                    )?;
                }
                Ok(())
            },
        )
    }

    /// Hash the message bits from the initial point `q` of a Sinsemilla domain,
    /// evaluating the two additions of every step completely. The caller constrains the
    /// message cells to be bits.
    pub fn sinsemilla_hash(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        q: pallas::Affine,
        message: &[Cell],
    ) -> Result<EccPoint, Error> {
        let mut acc = self
            .chip()
            .witness_point_from_constant(layouter.namespace(|| "Sinsemilla Q"), q)?;
        for bits in message.chunks(K) {
            let index = layouter.assign_region(
                || "Sinsemilla symbol",
                |mut region| {
                    self.pack.enable(&mut region, 0)?;
                    let mut value = Value::known(pallas::Base::zero());
                    for (i, column) in self.pack_columns.iter().copied().enumerate() {
                        if let Some(bit) = bits.get(i) {
                            bit.copy_advice(|| "message bit", &mut region, column, 0)?;
                            value =
                                value + bit.value().map(|bit| *bit * pallas::Base::from(1 << i));
                        } else {
                            region.assign_advice_from_constant(
                                || "padding bit",
                                column,
                                0,
                                pallas::Base::zero(),
                            )?;
                        }
                    }
                    region.witness(|| "symbol", self.bit, 1, || value)
                },
            )?;
            let generator = self.point(
                layouter.namespace(|| "Sinsemilla generator"),
                rigidity::point(
                    "Sinsemilla generator",
                    index.value().map(|value| {
                        let repr = value.to_repr();
                        let index = usize::from(u16::from_le_bytes(repr[..2].try_into().unwrap()));
                        let (x, y) = SINSEMILLA_S[index];
                        pallas::Affine::from_xy(x, y).unwrap()
                    }),
                ),
            )?;
            layouter.assign_region(
                || "bind Sinsemilla generator lookup",
                |mut region| {
                    self.lookup.enable(&mut region, 0)?;
                    index.copy_advice(|| "symbol", &mut region, self.bit, 0)?;
                    for (cell, column) in [generator.x(), generator.y()].iter().zip(self.point) {
                        cell.copy_advice(|| "generator coordinate", &mut region, column, 0)?;
                    }
                    Ok(())
                },
            )?;
            let sum = self.add(
                layouter.namespace(|| "add Sinsemilla generator"),
                &acc,
                &generator,
            )?;
            acc = self.add(layouter.namespace(|| "add prior accumulator"), &sum, &acc)?;
        }
        Ok(acc)
    }

    /// Blind a Sinsemilla hash with `[randomness] r`, by a complete addition.
    pub fn blind(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        hash: &EccPoint,
        r: pallas::Affine,
        randomness: &[Cell],
    ) -> Result<EccPoint, Error> {
        let blind = self.multiply(layouter.namespace(|| "Sinsemilla blinding"), r, randomness)?;
        self.add(
            layouter.namespace(|| "blind Sinsemilla commitment"),
            hash,
            &blind,
        )
    }

    /// Commit to the message bits in the Sinsemilla domain with initial point `q` and
    /// blinding base `r`.
    pub fn sinsemilla_commit(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        q: pallas::Affine,
        r: pallas::Affine,
        message: &[Cell],
        randomness: &[Cell],
    ) -> Result<EccPoint, Error> {
        let hash = self.sinsemilla_hash(layouter.namespace(|| "Sinsemilla hash"), q, message)?;
        self.blind(layouter, &hash, r, randomness)
    }

    fn chip(&self) -> CompleteAddChip {
        CompleteAddChip::construct(self.add.clone())
    }

    /// Witness a point, which may be the identity.
    pub fn point(
        &self,
        layouter: impl Layouter<pallas::Base>,
        value: Value<pallas::Affine>,
    ) -> Result<EccPoint, Error> {
        self.chip().witness_point(layouter, value)
    }

    /// Add two points with complete addition.
    pub fn add(
        &self,
        layouter: impl Layouter<pallas::Base>,
        a: &EccPoint,
        b: &EccPoint,
    ) -> Result<EccPoint, Error> {
        self.chip().add(layouter, a, b)
    }

    fn identity(&self, layouter: impl Layouter<pallas::Base>) -> Result<EccPoint, Error> {
        self.chip()
            .witness_point_from_constant(layouter, pallas::Affine::identity())
    }

    /// Complete double-and-add using the already constrained binary scalar.
    pub fn multiply_variable(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        base: &EccPoint,
        bits: &[Cell],
    ) -> Result<EccPoint, Error> {
        let mut acc = self.identity(layouter.namespace(|| "identity"))?;
        for bit in bits.iter().rev() {
            let selected = self.point(
                layouter.namespace(|| "select variable base"),
                rigidity::point(
                    "selected variable base",
                    bit.value().zip(base.point()).map(|(bit, base)| {
                        if *bit == pallas::Base::one() {
                            base
                        } else {
                            pallas::Affine::identity()
                        }
                    }),
                ),
            )?;
            layouter.assign_region(
                || "bind selected point",
                |mut region| {
                    self.select_variable.enable(&mut region, 0)?;
                    bit.copy_advice(|| "bit", &mut region, self.bit, 0)?;
                    for ((selected, out_col), (base, base_col)) in
                        [selected.x(), selected.y()].iter().zip(self.point).zip(
                            [base.x(), base.y()]
                                .iter()
                                .zip([self.pack_columns[3], self.pack_columns[4]]),
                        )
                    {
                        selected.copy_advice(|| "selected coordinate", &mut region, out_col, 0)?;
                        base.copy_advice(|| "base coordinate", &mut region, base_col, 0)?;
                    }
                    Ok(())
                },
            )?;
            let doubled = self.add(layouter.namespace(|| "double"), &acc, &acc)?;
            acc = self.add(layouter.namespace(|| "add"), &doubled, &selected)?;
        }
        Ok(acc)
    }

    /// Multiply a fixed generator by the bound little-endian scalar bits.
    pub fn multiply(
        &self,
        mut layouter: impl Layouter<pallas::Base>,
        generator: pallas::Affine,
        bits: &[Cell],
    ) -> Result<EccPoint, Error> {
        let mut acc = self.identity(layouter.namespace(|| "identity"))?;
        let mut power = pallas::Point::from(generator);
        for bit in bits {
            let base = power.to_affine();
            let point = self.point(
                layouter.namespace(|| "selected fixed point"),
                rigidity::point(
                    "selected fixed point",
                    bit.value().map(|bit| {
                        if *bit == pallas::Base::one() {
                            base
                        } else {
                            pallas::Affine::identity()
                        }
                    }),
                ),
            )?;
            layouter.assign_region(
                || "bind the selected fixed point",
                |mut region| {
                    self.select.enable(&mut region, 0)?;
                    bit.copy_advice(|| "scalar bit", &mut region, self.bit, 0)?;
                    let xy = base.coordinates().unwrap();
                    let coordinates = [*xy.x(), *xy.y()];
                    for ((cell, column), (value, base)) in [point.x(), point.y()]
                        .iter()
                        .zip(self.point)
                        .zip(coordinates.into_iter().zip(self.base))
                    {
                        region.assign_fixed(
                            || "fixed base coordinate",
                            base,
                            0,
                            || Value::known(value),
                        )?;
                        cell.copy_advice(|| "selected coordinate", &mut region, column, 0)?;
                    }
                    Ok(())
                },
            )?;
            acc = self.add(
                layouter.namespace(|| "complete scalar addition"),
                &acc,
                &point,
            )?;
            power = power.double();
        }
        Ok(acc)
    }
}

#[cfg(test)]
mod tests {
    use ff::{Field, FromUniformBytes, PrimeFieldBits};
    use halo2_proofs::{
        circuit::SimpleFloorPlanner,
        dev::MockProver,
        plonk::{Circuit, Instance},
    };
    use sinsemilla::CommitDomain;

    use super::*;

    const ROW_LOG: u32 = 12;
    /// A message that ends in a partial Sinsemilla symbol.
    const MESSAGE_BITS: usize = 2 * K + K / 2;
    const SCALAR_BITS: usize = 255;
    const DOMAIN: &str = "halo2:test-CompleteCurve";

    fn bits<F: PrimeFieldBits>(value: F, len: usize) -> Vec<bool> {
        value.to_le_bits().into_iter().take(len).collect()
    }

    /// A full-width scalar that the seed determines.
    fn scalar(seed: u8) -> pallas::Scalar {
        pallas::Scalar::from_uniform_bytes(&[seed; 64])
    }

    /// Commits to a message, and multiplies a variable base by a scalar.
    struct CurveCircuit {
        message: Vec<bool>,
        randomness: Vec<bool>,
        base: pallas::Affine,
        scalar: Vec<bool>,
    }

    impl Circuit<pallas::Base> for CurveCircuit {
        type Config = (CompleteCurveConfig, Column<Advice>, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            unimplemented!("the tests only run the mock prover")
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let outputs = meta.instance_column();
            meta.enable_equality(outputs);
            let advices = std::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            (
                CompleteCurveConfig::configure(meta, advices),
                advices[0],
                outputs,
            )
        }

        fn synthesize(
            &self,
            (config, column, outputs): Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            config.load(&mut layouter)?;
            let mut assign = |name: &'static str, bits: &[bool]| {
                layouter.assign_region(
                    || name,
                    |mut region| {
                        bits.iter()
                            .enumerate()
                            .map(|(row, bit)| {
                                region.assign_advice(
                                    || name,
                                    column,
                                    row,
                                    || Value::known(pallas::Base::from(u64::from(*bit))),
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()
                    },
                )
            };
            let message = assign("message", &self.message)?;
            let randomness = assign("randomness", &self.randomness)?;
            let scalar = assign("scalar", &self.scalar)?;

            let domain = CommitDomain::new(DOMAIN);
            let commitment = config.sinsemilla_commit(
                layouter.namespace(|| "commit"),
                domain.Q().to_affine(),
                domain.R().to_affine(),
                &message,
                &randomness,
            )?;
            let base = config.point(layouter.namespace(|| "base"), Value::known(self.base))?;
            let product =
                config.multiply_variable(layouter.namespace(|| "multiply"), &base, &scalar)?;
            for (row, cell) in [commitment.x(), commitment.y(), product.x(), product.y()]
                .iter()
                .enumerate()
            {
                layouter.constrain_instance(cell.cell(), outputs, row)?;
            }
            Ok(())
        }
    }

    #[test]
    fn commits_and_multiplies_like_the_primitives() {
        let message: Vec<bool> = (0..MESSAGE_BITS).map(|i| (i * 7 + 3) % 5 < 2).collect();
        let rcm = scalar(1);
        let multiplier = scalar(2);
        let base = (pallas::Point::generator() * scalar(3)).to_affine();

        let domain = CommitDomain::new(DOMAIN);
        let commitment = domain
            .commit(message.iter().copied(), &rcm)
            .unwrap()
            .to_affine();
        let product = (base * multiplier).to_affine();
        let coordinates = |point: pallas::Affine| {
            let xy = point.coordinates().unwrap();
            [*xy.x(), *xy.y()]
        };
        let mut expected: Vec<pallas::Base> = coordinates(commitment)
            .into_iter()
            .chain(coordinates(product))
            .collect();

        let circuit = CurveCircuit {
            message,
            randomness: bits(rcm, SCALAR_BITS),
            base,
            scalar: bits(multiplier, SCALAR_BITS),
        };
        MockProver::run(ROW_LOG, &circuit, vec![expected.clone()])
            .unwrap()
            .assert_satisfied();

        expected[2] += pallas::Base::ONE;
        assert!(MockProver::run(ROW_LOG, &circuit, vec![expected])
            .unwrap()
            .verify()
            .is_err());
    }
}
