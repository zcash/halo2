//! Integer row folds and their product encoding in the binary field.

use std::sync::LazyLock;

use maybe_rayon::prelude::*;

use super::super::{equality_table, Packed, Shape, SumClaimGf, F, FOLD_LOG, OPENING_RADIX};

pub(super) fn row_images<const N: usize>(powers: &Powers, weights: &[Vec<u128>; N]) -> [Vec<F>; N] {
    weights.each_ref().map(|rows| {
        rows.into_par_iter()
            .map(|&value| {
                if N == 2 {
                    powers.word_image(u64::try_from(value).expect("two-coordinate row exponent"))
                } else {
                    powers.row_image(value)
                }
            })
            .collect()
    })
}

pub(super) fn row_claim(
    shape: Shape,
    images: &[Vec<F>],
    point: &[F],
    target: F,
) -> Option<SumClaimGf> {
    // The terminal leaf is 1 + (g^u - 1) b. The same bit appears in all
    // three folds, so the fold coordinates join the public row weights.
    let (column_point, rest) = point.split_at(shape.columns_log);
    let (fold_point, row_point) = rest.split_at(FOLD_LOG);
    let fold_weights = equality_table(fold_point);
    let rows = equality_table(row_point)
        .into_iter()
        .enumerate()
        .map(|(row, weight)| {
            let coefficient = images
                .iter()
                .zip(&fold_weights)
                .fold(F::ZERO, |sum, (values, &alpha)| {
                    sum + alpha * (values[row] + F::ONE)
                });
            weight * coefficient
        })
        .collect();
    let cols = equality_table(column_point);
    SumClaimGf::new(shape, vec![(rows, cols)], target + F::ONE)
}

/// Sum the row exponents for each column, visiting the witness bits once for
/// all of the integer lifts.
pub(super) fn integer_folds_prefix<const N: usize>(
    witness: &Packed,
    shape: Shape,
    weights: &[Vec<u128>; N],
    columns: usize,
) -> Vec<[u128; N]> {
    let words = shape.rows() / 64;
    if crate::multicore::current_num_threads() == 1 && columns >= 16 {
        const NIBBLE_BITS: usize = 4;
        const NIBBLES: usize = u64::BITS as usize / NIBBLE_BITS;
        const ENTRIES: usize = 1 << NIBBLE_BITS;
        let mut sums = vec![[0; N]; columns];
        let mut tables = [[[0; N]; ENTRIES]; NIBBLES];
        for word in 0..words {
            for (nibble, table) in tables.iter_mut().enumerate() {
                let first_row = word * u64::BITS as usize + nibble * NIBBLE_BITS;
                for i in 0..NIBBLE_BITS {
                    let addend = weights.each_ref().map(|v| v[first_row + i]);
                    for mask in 0..1 << i {
                        table[mask | (1 << i)] =
                            std::array::from_fn(|fold| table[mask][fold] + addend[fold]);
                    }
                }
            }
            for (column, sum) in sums.iter_mut().enumerate() {
                let mut selected = witness.words[column * words + word];
                for table in &tables {
                    let mask = selected as usize & (ENTRIES - 1);
                    for (sum, &addend) in sum.iter_mut().zip(&table[mask]) {
                        *sum += addend;
                    }
                    selected >>= NIBBLE_BITS;
                }
            }
        }
        return sums;
    }
    (0..columns)
        .into_par_iter()
        .map(|column| {
            let mut sums = [0; N];
            for (word, &bits) in witness.words[column * words..][..words].iter().enumerate() {
                let offset = word * 64;
                let mut bits = bits;
                while bits != 0 {
                    let row = offset + bits.trailing_zeros() as usize;
                    for (sum, weights) in sums.iter_mut().zip(weights) {
                        *sum += weights[row];
                    }
                    bits &= bits - 1;
                }
            }
            sums
        })
        .collect()
}

/// Decompose a Pallas residue in the radix used by the integer BitZ folds.
/// Their exact integer row sums can be recombined with these radix powers.
pub(super) struct Powers([[F; 256]; 16]);

const ROW_POWER_WINDOW: usize = 12;
const ROW_IMAGE_BITS: usize = OPENING_RADIX.trailing_zeros() as usize;
const ROW_POWER_WINDOWS: usize = ROW_IMAGE_BITS.div_ceil(ROW_POWER_WINDOW);

// A row exponent is a single limb. Use wider windows for these frequent
// powers and keep the byte table for full-width exponents.
static ROW_POWERS: LazyLock<[Vec<F>; ROW_POWER_WINDOWS]> = LazyLock::new(|| {
    let mut base = F::from_bits(2);
    std::array::from_fn(|window| {
        let width = (ROW_IMAGE_BITS - window * ROW_POWER_WINDOW).min(ROW_POWER_WINDOW);
        let mut value = F::ONE;
        let table = (0..1 << width)
            .map(|_| {
                let entry = value;
                value *= base;
                entry
            })
            .collect();
        base = value;
        table
    })
});

impl Powers {
    pub(super) fn new() -> Self {
        // X generates the multiplicative group of this polynomial field.
        // The test below checks all nine prime factors of its order.
        let mut power = F::from_bits(2);
        Self(std::array::from_fn(|_| {
            let mut element = F::ONE;
            std::array::from_fn(|i| {
                let current = element;
                element *= power;
                if i == 255 {
                    power = element;
                }
                current
            })
        }))
    }

    pub(super) fn row_image(&self, exponent: u128) -> F {
        if exponent >= OPENING_RADIX {
            return self.at(exponent);
        }
        let tables = &*ROW_POWERS;
        let mask = (1 << ROW_POWER_WINDOW) - 1;
        let [a, b, c, d, e, f, g, h] = std::array::from_fn(|i| {
            tables[i][((exponent >> (ROW_POWER_WINDOW * i)) & mask) as usize]
        });
        ((a * b) * (c * d)) * ((e * f) * (g * h))
    }

    pub(super) fn word_image(&self, exponent: u64) -> F {
        let tables = &*ROW_POWERS;
        let mask = (1 << ROW_POWER_WINDOW) - 1;
        let [a, b, c, d, e, f] = std::array::from_fn(|i| {
            tables[i][((exponent >> (ROW_POWER_WINDOW * i)) & mask) as usize]
        });
        ((a * b) * (c * d)) * (e * f)
    }

    pub(super) fn at(&self, exponent: u128) -> F {
        exponent
            .to_le_bytes()
            .iter()
            .zip(&self.0)
            .rev()
            .skip_while(|(&byte, _)| byte == 0)
            .fold(F::ONE, |total, (&byte, table)| total * table[byte as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_image_generator() {
        let generator = F::from_bits(2);
        let powers = Powers::new();
        for prime in [3, 5, 17, 257, 641, 65537, 274177, 6700417, 67280421310721] {
            let x = u128::MAX / prime;
            assert_ne!(generator.pow(x), F::ONE);
            assert_eq!(powers.at(x), generator.pow(x));
        }
        for exponent in [
            0,
            1,
            1 << ROW_POWER_WINDOW,
            OPENING_RADIX - 1,
            OPENING_RADIX,
        ] {
            assert_eq!(powers.row_image(exponent), generator.pow(exponent));
        }
        assert_eq!(powers.at(0), F::ONE);
        assert_eq!(powers.at(u128::MAX), F::ONE);
    }
}
