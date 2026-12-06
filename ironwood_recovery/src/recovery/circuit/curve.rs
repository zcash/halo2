//! Complete point operations for commitments reconstructed during recovery.

use alloc::vec::Vec;

use super::{
    witness::{self, Witness},
    Cell, Fp,
};
use ff::PrimeField;
use group::{Curve, CurveAffine as _, Group};
use halo2_gadgets::{
    ecc::{
        chip::{CircuitVersion, EccChip, EccConfig, FixedPoint as _},
        Point,
    },
    sinsemilla::{CommitDomains, HashDomains},
    utilities::lookup_range_check::{LookupRangeCheck, PallasLookupRangeCheckConfig},
};
use halo2_proofs::{
    circuit::{Layouter, Value},
    plonk::{Advice, Column, ConstraintSystem, Error, Fixed, Selector, TableColumn},
    poly::Rotation,
};
use orchard::constants::{OrchardCommitDomains, OrchardFixedBases};
use pasta_curves::{arithmetic::CurveAffine as _, pallas};
use sinsemilla::{K, SINSEMILLA_S};

pub(super) type CurvePoint = Point<pallas::Affine, EccChip<OrchardFixedBases>>;

#[derive(Clone)]
pub(super) struct CompleteCurve {
    ecc: EccConfig<OrchardFixedBases>,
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

impl CompleteCurve {
    pub(super) fn configure(meta: &mut ConstraintSystem<Fp>) -> Self {
        let advices = core::array::from_fn(|_| meta.advice_column());
        for column in advices {
            meta.enable_equality(column);
        }
        let ecc_fixed = core::array::from_fn(|_| meta.fixed_column());
        let generator_table = core::array::from_fn(|_| meta.lookup_table_column());
        let range = PallasLookupRangeCheckConfig::configure(meta, advices[9], generator_table[1]);
        let ecc = EccChip::<OrchardFixedBases>::configure(meta, advices, ecc_fixed, range);
        let bit = advices[0];
        let point = [advices[1], advices[2]];
        let base = [ecc_fixed[0], ecc_fixed[1]];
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
                .collect::<alloc::vec::Vec<_>>()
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
                    acc - meta.query_advice(col, Rotation::cur()) * Fp::from(1 << bit)
                });
            [q * sum]
        });
        meta.lookup(|meta| {
            let q = meta.query_selector(lookup);
            [q.clone()]
                .into_iter()
                .chain(
                    [bit, point[0], point[1]]
                        .map(|c| q.clone() * meta.query_advice(c, Rotation::cur())),
                )
                .zip(generator_table)
                .collect::<Vec<_>>()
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
            ecc,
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
    pub(super) fn addition_columns(&self) -> ([Column<Advice>; 4], [Column<Advice>; 5]) {
        (
            core::array::from_fn(|coordinate| self.pack_columns[coordinate]),
            core::array::from_fn(|hint| self.pack_columns[4 + hint]),
        )
    }

    pub(super) fn load(&self, layouter: &mut impl Layouter<Fp>) -> Result<(), Error> {
        layouter.assign_table(
            || "Sinsemilla generators",
            |mut table| {
                let mut assign = |row, values: [Fp; 4]| -> Result<(), Error> {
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
                assign(0, [Fp::zero(); 4])?;
                for (index, (x, y)) in SINSEMILLA_S.iter().enumerate() {
                    assign(index + 1, [Fp::one(), Fp::from(index as u64), *x, *y])?;
                }
                Ok(())
            },
        )
    }

    /// Evaluate the two additions of every Sinsemilla step completely.
    pub(super) fn sinsemilla_hash(
        &self,
        mut layouter: impl Layouter<Fp>,
        domain: &OrchardCommitDomains,
        message: &[Cell],
    ) -> Result<CurvePoint, Error> {
        let chip = EccChip::construct(self.ecc.clone(), CircuitVersion::AnchoredBase);
        let mut acc = CurvePoint::new_from_constant(
            chip.clone(),
            layouter.namespace(|| "Sinsemilla Q"),
            domain.hash_domain().Q(),
        )?;
        for bits in message.chunks(K) {
            let index = layouter.assign_region(
                || "Sinsemilla symbol",
                |mut region| {
                    self.pack.enable(&mut region, 0)?;
                    let mut value = Value::known(Fp::zero());
                    for (i, column) in self.pack_columns.iter().copied().enumerate() {
                        if let Some(bit) = bits.get(i) {
                            bit.copy_advice(|| "message bit", &mut region, column, 0)?;
                            value = value + bit.value().map(|bit| *bit * Fp::from(1 << i));
                        } else {
                            region.assign_advice_from_constant(
                                || "padding bit",
                                column,
                                0,
                                Fp::zero(),
                            )?;
                        }
                    }
                    region.witness(|| "symbol", self.bit, 1, || value)
                },
            )?;
            let generator = CurvePoint::new(
                chip.clone(),
                layouter.namespace(|| "Sinsemilla generator"),
                witness::point(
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
                    for (cell, column) in [generator.inner().x(), generator.inner().y()]
                        .iter()
                        .zip(self.point)
                    {
                        cell.copy_advice(|| "generator coordinate", &mut region, column, 0)?;
                    }
                    Ok(())
                },
            )?;
            acc = acc
                .add(
                    layouter.namespace(|| "add Sinsemilla generator"),
                    &generator,
                )?
                .add(layouter.namespace(|| "add prior accumulator"), &acc)?;
        }
        Ok(acc)
    }

    /// Blind a previously computed Sinsemilla hash with a complete addition.
    pub(super) fn blind_sinsemilla(
        &self,
        mut layouter: impl Layouter<Fp>,
        domain: &OrchardCommitDomains,
        hash: &CurvePoint,
        randomness: &[Cell],
    ) -> Result<CurvePoint, Error> {
        let blind = self.multiply(
            layouter.namespace(|| "Sinsemilla blinding"),
            domain.r().generator(),
            randomness,
        )?;
        hash.add(layouter.namespace(|| "blind Sinsemilla commitment"), &blind)
    }

    pub(super) fn sinsemilla_commit(
        &self,
        mut layouter: impl Layouter<Fp>,
        domain: OrchardCommitDomains,
        message: &[Cell],
        randomness: &[Cell],
    ) -> Result<CurvePoint, Error> {
        let hash =
            self.sinsemilla_hash(layouter.namespace(|| "Sinsemilla hash"), &domain, message)?;
        self.blind_sinsemilla(layouter, &domain, &hash, randomness)
    }

    pub(super) fn point(
        &self,
        layouter: impl Layouter<Fp>,
        value: Value<pallas::Affine>,
    ) -> Result<CurvePoint, Error> {
        CurvePoint::new(
            EccChip::construct(self.ecc.clone(), CircuitVersion::AnchoredBase),
            layouter,
            value,
        )
    }

    /// Complete double-and-add using the already constrained binary scalar.
    pub(super) fn multiply_variable(
        &self,
        mut layouter: impl Layouter<Fp>,
        base: &CurvePoint,
        bits: &[Cell],
    ) -> Result<CurvePoint, Error> {
        let chip = EccChip::construct(self.ecc.clone(), CircuitVersion::AnchoredBase);
        let mut acc = CurvePoint::new_from_constant(
            chip.clone(),
            layouter.namespace(|| "identity"),
            pallas::Affine::identity(),
        )?;
        for bit in bits.iter().rev() {
            let selected = self.point(
                layouter.namespace(|| "select variable base"),
                witness::point(
                    "selected variable base",
                    bit.value().zip(base.inner().point()).map(|(bit, base)| {
                        if *bit == Fp::one() {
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
                        [selected.inner().x(), selected.inner().y()]
                            .iter()
                            .zip(self.point)
                            .zip(
                                [base.inner().x(), base.inner().y()]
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
            acc = acc
                .add(layouter.namespace(|| "double"), &acc)?
                .add(layouter.namespace(|| "add"), &selected)?;
        }
        Ok(acc)
    }

    /// Multiply a fixed generator by the bound little-endian scalar bits.
    pub(super) fn multiply(
        &self,
        mut layouter: impl Layouter<Fp>,
        generator: pallas::Affine,
        bits: &[Cell],
    ) -> Result<CurvePoint, Error> {
        let chip = EccChip::construct(self.ecc.clone(), CircuitVersion::AnchoredBase);
        let mut acc = CurvePoint::new_from_constant(
            chip.clone(),
            layouter.namespace(|| "identity"),
            pallas::Affine::identity(),
        )?;
        let mut power = pallas::Point::from(generator);
        for bit in bits {
            let base = power.to_affine();
            let point = CurvePoint::new(
                chip.clone(),
                layouter.namespace(|| "selected fixed point"),
                witness::point(
                    "selected fixed point",
                    bit.value().map(|bit| {
                        if *bit == Fp::one() {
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
                    for ((cell, column), (value, base)) in [point.inner().x(), point.inner().y()]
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
            acc = acc.add(layouter.namespace(|| "complete scalar addition"), &point)?;
            power = power.double();
        }
        Ok(acc)
    }
}
