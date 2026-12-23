use std::collections::BTreeMap;

use group::ff::{Field, PrimeFieldBits};

use super::{metadata, CellValue, InstanceValue, Value};
use crate::{
    plonk::{
        AdviceQuery, Any, Column, ColumnType, Expression, FixedQuery, Gate, InstanceQuery,
        VirtualCell,
    },
    poly::Rotation,
};

pub(crate) struct AnyQuery {
    /// Query index
    pub index: usize,
    /// Column type
    pub column_type: Any,
    /// Column index
    pub column_index: usize,
    /// Rotation of this query
    pub rotation: Rotation,
}

impl From<FixedQuery> for AnyQuery {
    fn from(query: FixedQuery) -> Self {
        Self {
            index: query.index,
            column_type: Any::Fixed,
            column_index: query.column_index,
            rotation: query.rotation,
        }
    }
}

impl From<AdviceQuery> for AnyQuery {
    fn from(query: AdviceQuery) -> Self {
        Self {
            index: query.index,
            column_type: Any::Advice,
            column_index: query.column_index,
            rotation: query.rotation,
        }
    }
}

impl From<InstanceQuery> for AnyQuery {
    fn from(query: InstanceQuery) -> Self {
        Self {
            index: query.index,
            column_type: Any::Instance,
            column_index: query.column_index,
            rotation: query.rotation,
        }
    }
}

pub(super) fn format_value<F: Field>(v: F) -> String {
    if v.is_zero_vartime() {
        "0".into()
    } else if v == F::ONE {
        "1".into()
    } else if v == -F::ONE {
        "-1".into()
    } else {
        // Format value as hex.
        let s = format!("{v:?}");
        // Remove leading zeroes.
        let s = s.strip_prefix("0x").unwrap();
        let s = s.trim_start_matches('0');
        format!("0x{s}")
    }
}

/// Renders a field element as its canonical decimal representation.
///
/// The bits of the canonical representative, most significant first, are accumulated
/// into base-$10^9$ limbs, so no big-integer dependency is needed.
pub(super) fn field_decimal<F: PrimeFieldBits>(value: &F) -> String {
    const RADIX: u64 = 1_000_000_000;
    let mut limbs = vec![0u32];
    for bit in value.to_le_bits().iter().by_vals().rev() {
        let mut carry = u64::from(bit);
        for limb in &mut limbs {
            let next = (*limb as u64) * 2 + carry;
            *limb = (next % RADIX) as u32;
            carry = next / RADIX;
        }
        if carry != 0 {
            limbs.push(carry as u32);
        }
    }
    let mut output = format!("{}", limbs.pop().unwrap());
    for limb in limbs.iter().rev() {
        output.push_str(&format!("{limb:09}"));
    }
    output
}

/// Returns the row that `rotation` reaches from `row`, in a circuit of `n` rows.
///
/// A row of a circuit and a rotation each fit in an `i32`, so their sum is computed
/// in an `i64`.
pub(super) fn rotated_row(n: u32, row: usize, rotation: Rotation) -> usize {
    (row as i64 + i64::from(rotation.0)).rem_euclid(i64::from(n)) as usize
}

pub(super) fn load<'a, F: Field, T: ColumnType, Q: Into<AnyQuery> + Copy>(
    n: u32,
    row: usize,
    queries: &'a [(Column<T>, Rotation)],
    cells: &'a [Vec<CellValue<F>>],
) -> impl Fn(Q) -> Value<F> + 'a {
    move |query| {
        let (column, at) = &queries[query.into().index];
        cells[column.index()][rotated_row(n, row, *at)].into()
    }
}

pub(super) fn load_instance<'a, F: Field, T: ColumnType, Q: Into<AnyQuery> + Copy>(
    n: u32,
    row: usize,
    queries: &'a [(Column<T>, Rotation)],
    cells: &'a [Vec<InstanceValue<F>>],
) -> impl Fn(Q) -> Value<F> + 'a {
    move |query| {
        let (column, at) = &queries[query.into().index];
        let cell = &cells[column.index()][rotated_row(n, row, *at)];
        Value::Real(cell.value())
    }
}

fn cell_value<'a, F: Field, Q: Into<AnyQuery> + Copy>(
    virtual_cells: &'a [VirtualCell],
    load: impl Fn(Q) -> Value<F> + 'a,
) -> impl Fn(Q) -> BTreeMap<metadata::VirtualCell, String> + 'a {
    move |query| {
        let AnyQuery {
            column_type,
            column_index,
            rotation,
            ..
        } = query.into();
        virtual_cells
            .iter()
            .find(|c| {
                c.column.column_type() == &column_type
                    && c.column.index() == column_index
                    && c.rotation == rotation
            })
            // None indicates a selector, which we don't bother showing.
            .map(|cell| {
                (
                    cell.clone().into(),
                    match load(query) {
                        Value::Real(v) => format_value(v),
                        // A fixed zero can mask this cell while another term makes the
                        // constraint fail. Keep the cell in the renderer's layout without
                        // inventing a numeric value for it.
                        Value::Poison => "poison".into(),
                    },
                )
            })
            .into_iter()
            .collect()
    }
}

pub(super) fn cell_values<'a, F: Field>(
    gate: &Gate<F>,
    poly: &Expression<F>,
    load_fixed: impl Fn(FixedQuery) -> Value<F> + 'a,
    load_advice: impl Fn(AdviceQuery) -> Value<F> + 'a,
    load_instance: impl Fn(InstanceQuery) -> Value<F> + 'a,
) -> Vec<(metadata::VirtualCell, String)> {
    let virtual_cells = gate.queried_cells();
    let cell_values = poly.evaluate(
        &|_| BTreeMap::default(),
        &|_| panic!("virtual selectors are removed during optimization"),
        &cell_value(virtual_cells, load_fixed),
        &cell_value(virtual_cells, load_advice),
        &cell_value(virtual_cells, load_instance),
        &|a| a,
        &|mut a, mut b| {
            a.append(&mut b);
            a
        },
        &|mut a, mut b| {
            a.append(&mut b);
            a
        },
        &|a, _| a,
    );
    cell_values.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use pasta_curves::Fp;

    use self::{big::Big, little::Little};
    use super::{field_decimal, rotated_row};
    use crate::poly::Rotation;

    #[test]
    fn rotations_wrap_in_every_circuit_size() {
        // `MockProver::run` accepts a circuit of up to `2^30` rows.
        for k in 0..=30 {
            let n = 1u32 << k;
            let last = (n - 1) as usize;
            for row in [0, last / 2, last] {
                for rotation in [i32::MIN, -(n as i32), -1, 0, 1, n as i32, i32::MAX] {
                    let expected = (row as i128 + i128::from(rotation)).rem_euclid(i128::from(n));
                    assert_eq!(
                        rotated_row(n, row, Rotation(rotation)) as i128,
                        expected,
                        "k = {k}, row = {row}, rotation = {rotation}"
                    );
                }
            }
        }
        assert_eq!(rotated_row(1 << 30, (1 << 30) - 1, Rotation(1)), 0);
        assert_eq!(rotated_row(1 << 30, 0, Rotation(-1)), (1 << 30) - 1);
    }

    // The derived items of a field are declared beside it, so each needs a module.
    mod little {
        use ff::PrimeField;

        #[derive(PrimeField)]
        #[PrimeFieldModulus = "65537"]
        #[PrimeFieldGenerator = "3"]
        #[PrimeFieldReprEndianness = "little"]
        pub(super) struct Little([u64; 1]);
    }

    mod big {
        use ff::PrimeField;

        #[derive(PrimeField)]
        #[PrimeFieldModulus = "65537"]
        #[PrimeFieldGenerator = "3"]
        #[PrimeFieldReprEndianness = "big"]
        pub(super) struct Big([u64; 1]);
    }

    #[test]
    fn decimals_do_not_depend_on_the_order_of_the_representation() {
        for (value, decimal) in [(0, "0"), (5, "5"), (7, "7"), (65536, "65536")] {
            assert_eq!(field_decimal(&Little::from(value)), decimal);
            assert_eq!(field_decimal(&Big::from(value)), decimal);
        }
        assert_eq!(field_decimal(&-Little::from(1)), "65536");
        assert_eq!(field_decimal(&-Big::from(1)), "65536");
    }

    #[test]
    fn decimals_span_several_limbs() {
        assert_eq!(field_decimal(&Fp::from(1_000_000_000)), "1000000000");
        assert_eq!(field_decimal(&Fp::from(u64::MAX)), "18446744073709551615");
        assert_eq!(
            field_decimal(&-Fp::from(1)),
            "28948022309329048855892746252171976963363056481941560715954676764349967630336"
        );
    }
}
