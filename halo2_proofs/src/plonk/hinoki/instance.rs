//! Public instance columns and the bounds used to pack their cells.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::circuit::layout::bits;

/// The exact public cells accepted by a key, in column and row order.
#[derive(Clone, Debug)]
pub struct InstanceShape {
    columns: Vec<Vec<InstanceValue>>,
}

impl InstanceShape {
    /// Declare each column by its cells. Use `Unsigned(0)` for a reserved zero row.
    pub fn new(columns: impl IntoIterator<Item = impl IntoIterator<Item = InstanceValue>>) -> Self {
        Self {
            columns: columns
                .into_iter()
                .map(|c| c.into_iter().collect())
                .collect(),
        }
    }

    pub(super) fn fits(&self, columns: usize, rows: usize) -> bool {
        self.columns.len() == columns && self.columns.iter().all(|c| c.len() <= rows)
    }

    /// The length of the longest column.
    pub(super) fn rows(&self) -> usize {
        self.columns.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Outside the declared prefix, the instance polynomial is padded with zeros.
    pub(super) fn width(&self, col: usize, row: usize) -> u8 {
        match self.columns[col].get(row) {
            None => 0,
            Some(InstanceValue::Unsigned(n)) => *n,
            Some(InstanceValue::Signed(0)) => 0,
            // A negative signed value has a large canonical field representative.
            Some(InstanceValue::Field | InstanceValue::Signed(_)) => Fp::NUM_BITS as u8,
        }
    }

    /// Check the same bounds that key generation uses to narrow the packed witness.
    pub fn accepts(&self, instance: &[&[Fp]]) -> bool {
        self.columns.len() == instance.len()
            && self.columns.iter().zip(instance).all(|(cells, values)| {
                cells.len() == values.len()
                    && cells.iter().zip(*values).all(|(cell, &v)| match cell {
                        InstanceValue::Field => true,
                        InstanceValue::Unsigned(n) => bits(v) <= *n,
                        InstanceValue::Signed(0) => v == Fp::from(0),
                        // For v = -m, test m - 1 so the negative endpoint is included.
                        InstanceValue::Signed(n) => bits(v) < *n || bits(-v - Fp::from(1)) < *n,
                    })
            })
    }

    pub(super) fn bind(&self, h: &mut blake3::Hasher) {
        h.update(b"BitZ instance shape v1");
        h.update(&(self.columns.len() as u64).to_le_bytes());
        for column in &self.columns {
            h.update(&(column.len() as u64).to_le_bytes());
            for cell in column {
                h.update(&match cell {
                    InstanceValue::Field => [0, 0],
                    InstanceValue::Unsigned(bits) => [1, *bits],
                    InstanceValue::Signed(bits) => [2, *bits],
                });
            }
        }
    }
}

/// The allowed field encodings of one public input.
#[derive(Clone, Copy, Debug)]
pub enum InstanceValue {
    /// Any Pallas base-field element.
    Field,
    /// A canonical unsigned integer of at most this many bits.
    Unsigned(u8),
    /// A signed integer of this many bits, with negatives encoded by field negation.
    /// For `n > 0` the range is `[-2^(n-1), 2^(n-1))`. Zero bits allow only zero.
    ///
    /// Use at most 254 bits if each accepted field element must represent a
    /// unique signed integer. `Signed(255)` accepts every Pallas base-field
    /// element, and some represent two distinct integers in range.
    Signed(u8),
}

#[cfg(test)]
mod tests {
    use super::*;
    use ff::Field;

    #[test]
    fn signed_bounds_are_asymmetric() {
        let zero = InstanceShape::new([[InstanceValue::Signed(0)]]);
        assert_eq!(zero.width(0, 0), 0);
        assert!(zero.accepts(&[&[Fp::ZERO]]));
        assert!(!zero.accepts(&[&[-Fp::ONE]]));

        for width in [1, 2, 8, 64, 128, 254] {
            let shape = InstanceShape::new([[InstanceValue::Signed(width)]]);
            let limit = Fp::from(2).pow_vartime([u64::from(width - 1)]);
            assert_eq!(shape.width(0, 0), Fp::NUM_BITS as u8);
            for value in [Fp::ZERO, limit - Fp::ONE, -Fp::ONE, -limit] {
                assert!(shape.accepts(&[&[value]]));
            }
            for value in [limit, -limit - Fp::ONE] {
                assert!(!shape.accepts(&[&[value]]));
            }
        }
    }

    #[test]
    fn lengths_and_unsigned_bounds() {
        use InstanceValue::{Field, Unsigned};
        let shape = InstanceShape::new([vec![Unsigned(0), Field], vec![Unsigned(4)]]);
        let public = [Fp::ZERO, -Fp::ONE];
        assert!(shape.accepts(&[&public, &[Fp::from(15)]]));
        assert!(!shape.accepts(&[&public, &[Fp::from(16)]]));
        assert!(!shape.accepts(&[&[Fp::ONE, Fp::ZERO], &[Fp::ZERO]]));
        assert!(!shape.accepts(&[&public, &[]]));
        assert!(!shape.accepts(&[&public]));
        assert_eq!(shape.width(1, 1), 0);
    }
}
