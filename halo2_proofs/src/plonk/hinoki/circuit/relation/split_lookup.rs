use super::{table_index, BitProduct, Compiler, LookupKind, Poly, Step, Value, Var};
use ff::Field;
use pasta_curves::pallas::Base as Fp;
use std::collections::BTreeMap;

const INDEX_BITS: usize = 10;
pub(in crate::plonk::hinoki) const SIDE_BITS: usize = 3;
pub(in crate::plonk::hinoki) const SIDE_SUBSETS: usize = 1 << SIDE_BITS;
pub(in crate::plonk::hinoki) const HIGH_BITS: usize = INDEX_BITS - 2 * SIDE_BITS;
pub(in crate::plonk::hinoki) const HIGH_SUBSETS: usize = 1 << HIGH_BITS;
/// The lowest six coordinates pick the two subsets.
pub(in crate::plonk::hinoki) const SELECTION_LOG: usize = 2 * SIDE_BITS;

/// Two coordinate equations per query share one fixed coefficient matrix.
pub(in crate::plonk::hinoki) struct SplitSelection {
    pub(in crate::plonk::hinoki) rows: Vec<SelectionRow>,
    pub(in crate::plonk::hinoki) coefficients: Box<[[[Fp; HIGH_SUBSETS]; 2]]>,
}

pub(in crate::plonk::hinoki) struct SelectionRow {
    /// The x equation has an even index. The y equation follows it.
    pub(in crate::plonk::hinoki) equation: usize,
    pub(in crate::plonk::hinoki) low: [Option<Var>; SIDE_SUBSETS],
    pub(in crate::plonk::hinoki) middle: [Option<Var>; SIDE_SUBSETS],
    pub(in crate::plonk::hinoki) high: [Option<Var>; HIGH_SUBSETS],
}

impl SplitSelection {
    pub(in crate::plonk::hinoki) fn absorb(&self, h: &mut impl crate::plonk::hinoki::DigestInput) {
        h.update(&(self.rows.len() as u64).to_le_bytes());
        for coordinates in &self.coefficients {
            for coefficient in coordinates.iter().flatten() {
                h.update(&ff::PrimeField::to_repr(coefficient));
            }
        }
        for row in &self.rows {
            h.update(&(row.equation as u64).to_le_bytes());
            for slot in row.low.iter().chain(&row.middle).chain(&row.high) {
                match slot {
                    Some(slot) => h.update(&[1]).update(&slot.to_le_bytes()),
                    None => h.update(&[0]),
                };
            }
        }
    }

    #[cfg(test)]
    pub(super) fn evaluate(&self, equations: &mut [Fp], witness: &[Fp]) {
        let value = |slot: Option<Var>| slot.map_or(Fp::ZERO, |slot| witness[slot as usize]);
        // Each Boolean-index indicator is a linear form in subset monomials.
        let indicator = |mask: usize, slots: &[Option<Var>; SIDE_SUBSETS]| {
            slots
                .iter()
                .enumerate()
                .filter(|&(superset, _)| mask & superset == mask)
                .map(|(superset, &slot)| {
                    let value = value(slot);
                    if (superset ^ mask).count_ones() % 2 == 0 {
                        value
                    } else {
                        -value
                    }
                })
                .sum::<Fp>()
        };
        for row in &self.rows {
            for (index, coordinates) in self.coefficients.iter().enumerate() {
                let low_middle = indicator(index & (SIDE_SUBSETS - 1), &row.low)
                    * indicator(index >> SIDE_BITS, &row.middle);
                for (coordinate, coefficients) in coordinates.iter().enumerate() {
                    let mut coefficients = coefficients.map(|coefficient| [coefficient]);
                    monomial_coefficients(&mut coefficients, HIGH_BITS);
                    let high: Fp = coefficients
                        .iter()
                        .zip(row.high)
                        .map(|(&[coefficient], slot)| coefficient * value(slot))
                        .sum();
                    equations[row.equation + coordinate] += low_middle * high;
                }
            }
        }
    }
}

/// Convert Boolean evaluations along the lowest coordinates to monomial coefficients.
pub(in crate::plonk::hinoki) fn monomial_coefficients<const N: usize>(
    coefficients: &mut [[Fp; N]],
    bits: usize,
) {
    for bit in 0..bits {
        for mask in 0..coefficients.len() {
            if mask & (1 << bit) != 0 {
                let low = coefficients[mask ^ (1 << bit)];
                for (coefficient, low) in coefficients[mask].iter_mut().zip(low) {
                    *coefficient -= low;
                }
            }
        }
    }
}

/// Each subset product is a bit. A constant one is carried by the unit slot.
fn selection_slots<const N: usize>(
    subsets: &[Value],
    unit: Var,
) -> Result<[Option<Var>; N], &'static str> {
    if subsets.len() != N {
        return Err("wrong indexed lookup subset count");
    }
    let mut slots = [None; N];
    for (slot, &subset) in slots.iter_mut().zip(subsets) {
        *slot = match subset {
            Value::Var(var) => Some(var),
            Value::Constant(value) if value == Fp::ZERO => None,
            Value::Constant(value) if value == Fp::ONE => Some(unit),
            Value::Constant(_) => return Err("indexed lookup subset is not a bit"),
        };
    }
    Ok(slots)
}

impl Compiler {
    pub(super) fn split_lookup(
        &mut self,
        kind: LookupKind,
        table: &[[Fp; 4]],
        inputs: Vec<[Value; 4]>,
    ) -> Result<(), &'static str> {
        if inputs.is_empty() {
            return Ok(());
        }
        let unit = self.assign(Poly::value(Value::Constant(Fp::ONE)), 1)?;
        let offset = usize::from(matches!(kind, LookupKind::Tagged));
        let mut rows = Vec::with_capacity(inputs.len());
        let mut outputs = Vec::with_capacity(inputs.len());
        let mut products = BTreeMap::new();
        for row in inputs {
            let [low, middle, high] = self.lookup_subsets(kind, row, &mut products)?;
            outputs.push([row[offset + 1], row[offset + 2]]);
            rows.push(SelectionRow {
                equation: 0,
                low: selection_slots(&low, unit)?,
                middle: selection_slots(&middle, unit)?,
                high: selection_slots(&high, unit)?,
            });
        }
        // An even/odd pair shares every batching coordinate except the
        // first. This lets all queries use one mix of the two coordinates.
        if !self.relation.equations.len().is_multiple_of(2) {
            self.emit(Poly::default())?;
        }
        for (row, coordinates) in rows.iter_mut().zip(outputs) {
            row.equation = self.relation.equations.len();
            for coordinate in coordinates {
                self.emit(Poly::value(coordinate).scale(-Fp::ONE))?;
            }
        }
        let coefficients = (0..1 << SELECTION_LOG)
            .map(|lower| {
                std::array::from_fn(|coordinate| {
                    std::array::from_fn(|upper| {
                        table[offset + lower + (upper << SELECTION_LOG)][offset + 1 + coordinate]
                    })
                })
            })
            .collect();
        self.relation
            .selections
            .push(SplitSelection { rows, coefficients });
        Ok(())
    }

    fn lookup_subsets(
        &mut self,
        kind: LookupKind,
        row: [Value; 4],
        products: &mut BTreeMap<(Var, Var), Var>,
    ) -> Result<[Vec<Value>; 3], &'static str> {
        let tagged = matches!(kind, LookupKind::Tagged);
        let index = self.bounded_lookup_value(row[usize::from(tagged)], INDEX_BITS)?;
        let enable = if tagged {
            let flag = self.bounded_lookup_value(row[0], 1)?;
            if flag != Value::Constant(Fp::ONE) {
                let disabled =
                    Poly::value(Value::Constant(Fp::ONE)).add(Poly::value(flag).scale(-Fp::ONE));
                let disabled_index = self.multiply(disabled, Poly::value(index))?;
                self.emit(disabled_index)?;
            }
            self.bit(flag, 0)
        } else {
            Value::Constant(Fp::ONE)
        };
        let bits: [_; INDEX_BITS] = std::array::from_fn(|i| self.bit(index, i));
        let (low, rest) = bits.split_at(SIDE_BITS);
        let (middle, high) = rest.split_at(SIDE_BITS);
        Ok([
            self.subset_products(low, enable, products)?,
            self.subset_products(middle, Value::Constant(Fp::ONE), products)?,
            self.subset_products(high, Value::Constant(Fp::ONE), products)?,
        ])
    }

    fn bounded_lookup_value(&mut self, value: Value, bits: usize) -> Result<Value, &'static str> {
        match value {
            Value::Constant(c) => {
                if table_index(c).is_none_or(|index| index >= 1 << bits) {
                    return Err("constant outside indexed lookup");
                }
                Ok(value)
            }
            Value::Var(var) if self.relation.slots[var as usize].width as usize > bits => {
                self.assign(Poly::value(value), bits).map(Value::Var)
            }
            Value::Var(_) => Ok(value),
        }
    }

    fn subset_products(
        &mut self,
        bits: &[Value],
        empty: Value,
        products: &mut BTreeMap<(Var, Var), Var>,
    ) -> Result<Vec<Value>, &'static str> {
        let mut subsets = Vec::with_capacity(1 << bits.len());
        subsets.push(empty);
        for mask in 1..1 << bits.len() {
            let a = subsets[mask & (mask - 1)];
            let b = bits[mask.trailing_zeros() as usize];
            let product = match (a, b) {
                (Value::Constant(c), value) | (value, Value::Constant(c)) => {
                    if c == Fp::ZERO {
                        Value::Constant(c)
                    } else if c == Fp::ONE {
                        value
                    } else {
                        return Err("indexed lookup bit is not Boolean");
                    }
                }
                (Value::Var(left), Value::Var(right)) if left == right => a,
                (Value::Var(left), Value::Var(right)) => {
                    let key = (left.min(right), left.max(right));
                    let output = if let Some(&product) = products.get(&key) {
                        product
                    } else {
                        // The product equation and its sumcheck weights
                        // assume both operands are single committed bits.
                        if [left, right]
                            .iter()
                            .any(|&operand| self.relation.slots[operand as usize].width != 1)
                        {
                            return Err("indexed lookup product operand is not a bit");
                        }
                        let output = self.allocate(1);
                        self.relation.steps.push(Step::BitProduct {
                            output,
                            left,
                            right,
                        });
                        let equation = self.relation.equations.len();
                        self.emit(Poly::default())?;
                        self.relation.bit_products.push(BitProduct {
                            equation,
                            output,
                            left,
                            right,
                        });
                        products.insert(key, output);
                        output
                    };
                    Value::Var(output)
                }
            };
            subsets.push(product);
        }
        Ok(subsets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_slots_accept_only_bits() {
        let unit = 7;
        let subsets = [
            Value::Var(3),
            Value::Constant(Fp::ZERO),
            Value::Constant(Fp::ONE),
        ];
        assert_eq!(
            selection_slots::<3>(&subsets, unit),
            Ok([Some(3), None, Some(unit)])
        );
        assert!(selection_slots::<2>(&subsets, unit).is_err());
        assert!(selection_slots::<1>(&[Value::Constant(Fp::from(2))], unit).is_err());
    }
}
