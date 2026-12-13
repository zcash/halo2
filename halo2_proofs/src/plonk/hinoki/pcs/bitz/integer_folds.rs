//! Integer row folds and their product encoding in the binary field.

use std::{sync::LazyLock, time::Instant};

use ff::{Field, PrimeField};
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;

use super::super::{
    dot, equality_table, gkr, Exchange, Packed, RowExponents, Shape, SumClaimGf, ARITHMETIC_FOLDS,
    F, FOLD_LANES, FOLD_LOG, OPENING_RADIX,
};

pub(in crate::plonk::hinoki::pcs) fn recompose(
    folds: &[Vec<u128>; ARITHMETIC_FOLDS],
    columns: &[Fp],
) -> Fp {
    let radix = Fp::from_u128(OPENING_RADIX);
    columns
        .iter()
        .enumerate()
        .fold(Fp::ZERO, |sum, (i, &weight)| {
            let value = folds
                .iter()
                .rev()
                .fold(Fp::ZERO, |sum, f| sum * radix + Fp::from_u128(f[i]));
            sum + weight * value
        })
}

pub(in crate::plonk::hinoki::pcs) fn integer_reduction(
    exchange: &mut Exchange<'_>,
    shape: Shape,
    weights: &RowExponents,
    witness: Option<&Packed>,
    gkr_masks: Option<(gkr::MaskLayout, Option<&[F]>)>,
) -> Option<(SumClaimGf, [Vec<u128>; ARITHMETIC_FOLDS])> {
    let start = Instant::now();
    let exp = Powers::new();
    let column_sums = witness.map(|witness| integer_folds(witness, shape, weights));
    let folds: [Vec<u128>; ARITHMETIC_FOLDS] = weights
        .iter()
        .enumerate()
        .map(|(fold, rows)| {
            let bound = rows.iter().sum::<u128>();
            (0..shape.columns())
                .map(|column| {
                    let value = exchange
                        .message(|| column_sums.as_ref().unwrap()[column][fold].to_le_bytes())?;
                    let value = u128::from_le_bytes(value);
                    (value <= bound).then_some(value)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let point = exchange.challenge(shape.columns_log + FOLD_LOG)?;
    let mut roots: Vec<_> = folds.iter().flatten().map(|&value| exp.at(value)).collect();
    // The padded fourth lane is the constant-one product tree.
    roots.resize(FOLD_LANES * shape.columns(), F::ONE);
    let target = dot(&roots, &equality_table(&point));
    let images = row_images(&exp, weights);
    let folds_done = Instant::now();
    let (point, target, mask_weights) =
        gkr::reduce(exchange, shape, &images, witness, point, target, gkr_masks)?;
    if witness.is_some() && std::env::var_os("HALO2_BITZ_OPENING_TIMINGS").is_some() {
        eprintln!(
            "bitz_integer folds_ms={:.3} product_reduction_ms={:.3}",
            (folds_done - start).as_secs_f64() * 1e3,
            folds_done.elapsed().as_secs_f64() * 1e3
        );
    }

    let mut claim = row_claim(shape, &images, &point, target)?;
    claim.mask_weights = mask_weights;
    Some((claim, folds))
}

pub(in crate::plonk::hinoki::pcs) fn row_images<const N: usize>(
    powers: &Powers,
    weights: &[Vec<u128>; N],
) -> [Vec<F>; N] {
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

pub(in crate::plonk::hinoki::pcs) fn row_claim(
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
pub(in crate::plonk::hinoki::pcs) fn integer_folds<const N: usize>(
    witness: &Packed,
    shape: Shape,
    weights: &[Vec<u128>; N],
) -> Vec<[u128; N]> {
    integer_folds_prefix(witness, shape, weights, shape.columns())
}

pub(in crate::plonk::hinoki::pcs) fn integer_folds_prefix<const N: usize>(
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
pub(in crate::plonk::hinoki) fn digits(value: Fp) -> [u128; ARITHMETIC_FOLDS] {
    let repr = value.to_repr();
    let lo = u128::from_le_bytes(repr[..16].try_into().unwrap());
    let hi = u128::from_le_bytes(repr[16..].try_into().unwrap());
    let bits = OPENING_RADIX.trailing_zeros();
    let mask = OPENING_RADIX - 1;
    [
        lo & mask,
        ((lo >> bits) | (hi << (128 - bits))) & mask,
        hi >> (2 * bits - 128),
    ]
}

pub(in crate::plonk::hinoki::pcs) struct Powers([[F; 256]; 16]);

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
    pub(in crate::plonk::hinoki::pcs) fn new() -> Self {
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

    pub(in crate::plonk::hinoki::pcs) fn row_image(&self, exponent: u128) -> F {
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

    pub(in crate::plonk::hinoki::pcs) fn word_image(&self, exponent: u64) -> F {
        let tables = &*ROW_POWERS;
        let mask = (1 << ROW_POWER_WINDOW) - 1;
        let [a, b, c, d, e, f] = std::array::from_fn(|i| {
            tables[i][((exponent >> (ROW_POWER_WINDOW * i)) & mask) as usize]
        });
        ((a * b) * (c * d)) * (e * f)
    }

    pub(in crate::plonk::hinoki::pcs) fn at(&self, exponent: u128) -> F {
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
