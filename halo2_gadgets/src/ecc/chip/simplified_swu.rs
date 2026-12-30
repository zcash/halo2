//! The simplified SWU map to iso-Pallas and its isogeny to Pallas.
//!
//! For $u \neq 0$ the map has two candidates, $x_1$ and $x_2 = Z u^2 x_1$, and iso-Pallas's
//! equation has a square right-hand side at exactly one of them. The [group hash into
//! Pallas] takes that one. For $u = 0$ it takes $B / (Z A)$.
//!
//! [group hash into Pallas]: https://zips.z.cash/protocol/protocol.pdf#concretegrouphashpallasandvesta

use ff::{Field, PrimeField};
use halo2_proofs::{
    circuit::{AssignedCell, Layouter, Region},
    plonk::{Advice, Column, ConstraintSystem, Constraints, Error, Expression, Selector},
    poly::Rotation,
};
use pasta_curves::pallas::{self, Base};

use super::NonIdentityEccPoint;
use crate::utilities::{
    bool_check,
    reduction::{CanonicalWords, ReductionConfig},
    rigidity::Witness,
    ternary, Gadget,
};

type Cell = AssignedCell<Base, Base>;

/// The coefficients of iso-Pallas's equation, `y^2 = x^3 + A x + B`.
const ISO_A: Base = Base::from_raw([
    0x92bb_4b0b_657a_014b,
    0xb741_3458_1a27_a59f,
    0x49be_2d72_5837_0742,
    0x1835_4a2e_b0ea_8c9c,
]);
const ISO_B: Base = Base::from_raw([1265, 0, 0, 0]);
/// The map's nonsquare.
const Z: Base = pallas::Point::Z;
/// The coefficients of the isogeny, highest degree first: the numerator and denominator of
/// the x-coordinate, then those of the factor that multiplies y. The denominators are monic.
const ISOGENY: [Base; 13] = pallas::Point::ISOGENY_CONSTANTS;

/// Configuration of the map, one row for each use.
#[derive(Clone, Debug)]
pub struct SimplifiedSwuConfig {
    /// The field element to map.
    u: Column<Advice>,
    /// `Z u^2`.
    ratio: Column<Advice>,
    /// The first candidate.
    x1: Column<Advice>,
    /// Whether the result is from the second candidate.
    second: Column<Advice>,
    /// The candidate taken.
    x: Column<Advice>,
    /// A root of the right-hand side at `x`.
    root: Column<Advice>,
    /// The isogeny's image of the candidate.
    image: [Column<Advice>; 2],
    /// Whether `u` is zero.
    zero: Column<Advice>,
    selector: Selector,
}

/// Evaluate a polynomial with the coefficients `leading` and then `rest`, highest degree
/// first.
fn horner(leading: Expression<Base>, x: &Expression<Base>, rest: &[Base]) -> Expression<Base> {
    rest.iter().fold(leading, |value, &coefficient| {
        value * x.clone() + Expression::Constant(coefficient)
    })
}

/// The right-hand side of iso-Pallas's equation.
fn right_side(x: Base) -> Base {
    (x.square() + ISO_A) * x + ISO_B
}

/// The numerator and denominator of the isogeny's x-coordinate at `x`, and those of the
/// factor that multiplies y.
fn isogeny(x: Base) -> [Base; 4] {
    let evaluate = |leading: Base, rest: &[Base]| {
        rest.iter()
            .fold(leading, |value, coefficient| value * x + coefficient)
    };
    [
        evaluate(ISOGENY[0], &ISOGENY[1..4]),
        evaluate(Base::ONE, &ISOGENY[4..6]),
        evaluate(ISOGENY[6], &ISOGENY[7..10]),
        evaluate(Base::ONE, &ISOGENY[10..13]),
    ]
}

/// The first candidate, from the ratio of the second to it.
fn first_candidate(ratio: Base) -> Option<Base> {
    let sum = ratio.square() + ratio;
    Option::from(sum.invert())
        .map(|inverse: Base| -ISO_B * (Base::ONE + inverse) * ISO_A.invert().unwrap())
}

/// The first candidate for `u = 0`, `B / (Z A)`.
fn first_candidate_at_zero() -> Base {
    ISO_B * (Z * ISO_A).invert().unwrap()
}

impl SimplifiedSwuConfig {
    /// Configures the map over nine advice columns, which the caller equality-enables.
    pub fn configure(
        meta: &mut ConstraintSystem<Base>,
        [u, ratio, x1, second, x, root, image_x, image_y, zero]: [Column<Advice>; 9],
    ) -> Self {
        let config = Self {
            u,
            ratio,
            x1,
            second,
            x,
            root,
            image: [image_x, image_y],
            zero,
            selector: meta.selector(),
        };
        let constant = Expression::Constant;
        let one = || constant(Base::ONE);

        meta.create_gate("simplified SWU candidate and isogeny", |meta| {
            let q = meta.query_selector(config.selector);
            let [u, ratio, x1, second, x, image_x, zero] = [u, ratio, x1, second, x, image_x, zero]
                .map(|column| meta.query_advice(column, Rotation::cur()));
            let sum = ratio.clone() * ratio.clone() + ratio.clone();
            Constraints::with_selector(
                q,
                [
                    ("ratio", u.square() * constant(Z) - ratio.clone()),
                    ("zero is a bit", bool_check(zero.clone())),
                    ("zero only for u = 0", zero.clone() * ratio.clone()),
                    // Both candidates are on iso-Pallas for u = 0, since B is a square.
                    ("first candidate for zero", zero.clone() * second.clone()),
                    // x1 = -(B / A) (1 + 1 / sum), or B / (Z A) if `zero`. The first has no
                    // solution if sum = 0, which is only for u = 0, since -1 / Z is not a
                    // square. So `zero` is set for u = 0.
                    (
                        "x1",
                        x1.clone() * sum.clone() * constant(ISO_A)
                            + (sum + one()) * constant(ISO_B)
                            + zero * (x1.clone() * constant(Z * ISO_A) - constant(ISO_B.double())),
                    ),
                    ("second is a bit", bool_check(second.clone())),
                    (
                        "candidate",
                        ternary(second, ratio * x1.clone(), x1) - x.clone(),
                    ),
                    // The denominator is zero only at the x-coordinate of the kernel, where
                    // the numerator is not.
                    (
                        "isogeny x",
                        image_x * horner(one(), &x, &ISOGENY[4..6])
                            - horner(constant(ISOGENY[0]), &x, &ISOGENY[1..4]),
                    ),
                ],
            )
        });
        let equation = |x: &Expression<Base>| horner(one(), x, &[Base::ZERO, ISO_A, ISO_B]);
        meta.create_gate("simplified SWU point", |meta| {
            let q = meta.query_selector(config.selector);
            let [x, y, image_y] =
                [x, root, image_y].map(|column| meta.query_advice(column, Rotation::cur()));
            Constraints::with_selector(
                q,
                [
                    ("on iso-Pallas", y.clone().square() - equation(&x)),
                    (
                        "isogeny y",
                        image_y * horner(one(), &x, &ISOGENY[10..13])
                            - y * horner(constant(ISOGENY[6]), &x, &ISOGENY[7..10]),
                    ),
                ],
            )
        });
        config
    }

    /// Map `u` to Pallas as the group hash does, with the isogeny applied. The group hash
    /// adds the maps of two field elements.
    pub fn map_to_curve(
        &self,
        mut layouter: impl Layouter<Base>,
        reduction: &ReductionConfig,
        u: &CanonicalWords<Base>,
    ) -> Result<NonIdentityEccPoint, Error> {
        let mut layouter = layouter.namespace(|| Gadget::new("ecc.simplified_swu.map_to_curve"));
        let sign = reduction.limb_bits(layouter.namespace(|| "sign of u"), &u[..1])?;
        let u = reduction.base_from_words(layouter.namespace(|| "u"), u)?;
        let (y, point) = layouter.assign_region(
            || "simplified SWU point",
            |mut region| {
                let (x, [root, image_x]) = self.assign(&mut region, &u)?;
                let image_y = region.witness(
                    || "isogeny y",
                    self.image[1],
                    0,
                    || {
                        x.value().zip(root.value()).map(|(&x, y)| {
                            let [.., numerator, denominator] = isogeny(x);
                            *y * numerator * denominator.invert().unwrap_or(Base::ZERO)
                        })
                    },
                )?;
                // An isogeny takes a point other than the kernel's to one that is not the
                // identity.
                let point =
                    NonIdentityEccPoint::from_coordinates_unchecked(image_x.into(), image_y.into());
                Ok((root, point))
            },
        )?;
        let words = reduction.base_words(layouter.namespace(|| "canonical y"), &y)?;
        let parity = reduction.limb_bits(layouter.namespace(|| "sign of y"), &words[..1])?;
        layouter.assign_region(
            || "y has the sign of u",
            |mut region| region.constrain_equal(parity[0].cell(), sign[0].cell()),
        )?;
        Ok(point)
    }

    /// Assign the candidate `x` at which the right-hand side is a square, with a root of it
    /// whose sign is that of `u`, and the isogeny's x-coordinate. Returns `x` and the last
    /// two cells.
    fn assign(&self, region: &mut Region<'_, Base>, u: &Cell) -> Result<(Cell, [Cell; 2]), Error> {
        let root = |x: Base| Option::<Base>::from(right_side(x).sqrt());
        self.selector.enable(region, 0)?;
        let u = u.copy_advice(|| "u", region, self.u, 0)?;
        let ratio = region.witness(
            || "SWU ratio",
            self.ratio,
            0,
            || u.value().map(|u| Z * u.square()),
        )?;
        region.witness(
            || "SWU zero",
            self.zero,
            0,
            || {
                u.value()
                    .map(|u| Base::from(u64::from(bool::from(u.is_zero()))))
            },
        )?;
        let x1 = region.witness(
            || "SWU first candidate",
            self.x1,
            0,
            || {
                ratio
                    .value()
                    .map(|&ratio| first_candidate(ratio).unwrap_or_else(first_candidate_at_zero))
            },
        )?;
        let second = region.witness(
            || "SWU choice",
            self.second,
            0,
            || {
                x1.value()
                    .map(|&x1| Base::from(u64::from(root(x1).is_none())))
            },
        )?;
        let x = region.witness(
            || "SWU candidate",
            self.x,
            0,
            || {
                let first = x1.value().zip(second.value());
                first.zip(ratio.value()).map(|((&x1, second), ratio)| {
                    if bool::from(second.is_zero()) {
                        x1
                    } else {
                        ratio * x1
                    }
                })
            },
        )?;
        let root = region.witness(
            || "SWU root",
            self.root,
            0,
            || {
                x.value().zip(u.value()).map(|(&x, u)| {
                    let root = root(x).unwrap_or(Base::ZERO);
                    if bool::from(root.is_odd() ^ u.is_odd()) {
                        -root
                    } else {
                        root
                    }
                })
            },
        )?;
        let image = region.witness(
            || "isogeny x",
            self.image[0],
            0,
            || {
                x.value().map(|&x| {
                    let [numerator, denominator, ..] = isogeny(x);
                    numerator * denominator.invert().unwrap_or(Base::ZERO)
                })
            },
        )?;
        Ok((x, [root, image]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utilities::reduction::le_words;
    use group::Curve;
    use halo2_proofs::{
        circuit::{SimpleFloorPlanner, Value},
        dev::MockProver,
        plonk::{Circuit, Instance},
    };
    use pasta_curves::arithmetic::{CurveAffine, CurveExt};

    const ROW_LOG: u32 = 10;
    const DOMAIN: &str = "z.cash:test";

    /// Maps `u` to the curve, with both coordinates public.
    struct Maps {
        u: Value<Base>,
    }

    impl Circuit<Base> for Maps {
        type Config = (SimplifiedSwuConfig, ReductionConfig, Column<Instance>);
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                u: Value::unknown(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<Base>) -> Self::Config {
            let instance = meta.instance_column();
            meta.enable_equality(instance);
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            let advices = core::array::from_fn(|_| meta.advice_column());
            for advice in advices {
                meta.enable_equality(advice);
            }
            let swu = SimplifiedSwuConfig::configure(meta, advices);
            (swu, ReductionConfig::configure(meta), instance)
        }

        fn synthesize(
            &self,
            (swu, reduction, instance): Self::Config,
            mut layouter: impl Layouter<Base>,
        ) -> Result<(), Error> {
            let words = reduction.witness_words(
                &mut layouter,
                "u limb",
                self.u.map(|u| le_words(u.to_repr())),
            )?;
            let words = reduction.require_base_words(layouter.namespace(|| "u"), &words)?;
            let point = swu.map_to_curve(layouter.namespace(|| "curve"), &reduction, &words)?;
            layouter.constrain_instance(point.x().cell(), instance, 0)?;
            layouter.constrain_instance(point.y().cell(), instance, 1)
        }
    }

    fn prover(u: Base, public: &[Base]) -> MockProver<Base> {
        let circuit = Maps { u: Value::known(u) };
        MockProver::run(ROW_LOG, &circuit, vec![public.to_vec()]).unwrap()
    }

    fn satisfied(u: Base, public: &[Base]) -> bool {
        prover(u, public).verify().is_ok()
    }

    /// The coordinates of the isogeny's image of a point of iso-Pallas.
    fn isogeny_image(x: Base, y: Base) -> [Base; 2] {
        let [xn, xd, yn, yd] = isogeny(x);
        [xn * xd.invert().unwrap(), y * yn * yd.invert().unwrap()]
    }

    /// The image for `u = 0`, from the point of iso-Pallas in Jacobian coordinates that
    /// `pasta_curves` tests its native map with.
    fn native_image_of_zero() -> [Base; 2] {
        let base = |high, low| {
            Base::from_u128(high) * Base::from_u128(1 << 64).square() + Base::from_u128(low)
        };
        let x = base(
            0x28c1a6a534f56c52e25295b339129a8a,
            0xf5f42525dea727f485ca3433519b096e,
        );
        let y = base(
            0x3bfc658bee6653c63c7d7f0927083fd3,
            0x15d29c270207b7c7084fa1ee6ac5ae8d,
        );
        let z = base(
            0x054b3ba10416dc104157b1318534a19d,
            0x5d115472da7d746f8a5f250cd8cdef36,
        );
        let inverse = z.invert().unwrap();
        isogeny_image(x * inverse.square(), y * inverse.square() * inverse)
    }

    /// The image of `u` on Pallas, from the gadget's native formulas.
    fn image(u: Base) -> pallas::Point {
        let ratio = Z * u.square();
        let x1 = first_candidate(ratio).unwrap();
        let (x, y) = match Option::<Base>::from(right_side(x1).sqrt()) {
            Some(y) => (x1, y),
            None => (ratio * x1, right_side(ratio * x1).sqrt().unwrap()),
        };
        let y = if bool::from(y.is_odd() ^ u.is_odd()) {
            -y
        } else {
            y
        };
        let [x, y] = isogeny_image(x, y);
        pallas::Affine::from_xy(x, y).unwrap().into()
    }

    /// The group hash's two field elements of `message`, which it maps and adds.
    #[cfg(feature = "unstable-binary-circuits")]
    #[test]
    fn matches_the_native_group_hash() {
        use crate::utilities::hash_to_field::integers;
        use ff::FromUniformBytes;

        for message in [&b""[..], b"a", b"a longer message", &[0xff; 40]] {
            let [first, second] = integers(DOMAIN, "pallas", message).map(|words| {
                let mut bytes = [0; 64];
                for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
                    *bytes = word.to_le_bytes();
                }
                Base::from_uniform_bytes(&bytes)
            });
            let expected = pallas::Point::hash_to_curve(DOMAIN)(message);
            assert_eq!(image(first) + image(second), expected);
            for u in [first, second] {
                let point = image(u).to_affine().coordinates().unwrap();
                let public = [*point.x(), *point.y()];
                assert!(satisfied(u, &public));
                // The negation has the wrong sign.
                assert!(!satisfied(u, &[public[0], -public[1]]));
            }
        }
    }

    #[test]
    fn zero_maps_to_the_native_image() {
        let [x, y] = native_image_of_zero();
        assert!(satisfied(Base::ZERO, &[x, y]));
        assert!(!satisfied(Base::ZERO, &[x, -y]));
    }

    #[cfg(feature = "test-dependencies")]
    #[test]
    fn every_witness_is_pinned() {
        use crate::utilities::rigidity;

        // One element for each candidate of the group hash.
        let on_first = |u: &Base| {
            let x1 = first_candidate(Z * u.square()).unwrap();
            bool::from(right_side(x1).sqrt().is_some())
        };
        let mut elements = (1..).map(Base::from);
        let first = elements.find(on_first).unwrap();
        let second = elements.find(|u| !on_first(u)).unwrap();
        let public = |u: Base| {
            let point = image(u).to_affine().coordinates().unwrap();
            (u, vec![*point.x(), *point.y()])
        };
        let zero = (Base::ZERO, native_image_of_zero().to_vec());
        for (u, public) in [public(first), public(second), zero] {
            let run = || prover(u, &public);
            let (prover, sites) = rigidity::sites(run);
            prover.assert_satisfied();
            let swu = sites
                .iter()
                .enumerate()
                .filter(|(_, site)| site.starts_with("SWU") || site.starts_with("isogeny"));
            for (index, _) in swu {
                assert!(rigidity::lie(index, run).0.verify().is_err(), "{index}");
            }
        }
    }

    /// The second candidate for `u = 0` is on iso-Pallas too. A prover that takes it, and
    /// follows the rules from there, gets another point.
    #[cfg(feature = "test-dependencies")]
    #[test]
    fn zero_takes_the_first_candidate() {
        use crate::utilities::rigidity;

        let root = right_side(Base::ZERO).sqrt().unwrap();
        let even = if bool::from(root.is_odd()) {
            -root
        } else {
            root
        };
        let other = isogeny_image(Base::ZERO, even);
        assert_ne!(other, native_image_of_zero());
        let run = || prover(Base::ZERO, &other);
        let (_, sites) = rigidity::sites(run);
        let choice = sites.iter().position(|site| site == "SWU choice").unwrap();
        assert!(rigidity::lie(choice, run).0.verify().is_err());
    }
}
