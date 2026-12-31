use std::cell::Cell;

use pasta_curves::Fp;

use super::MockProver;
use crate::{
    circuit::{CompositeAnnotation, CompositeCell, Layouter, SimpleFloorPlanner, Value},
    plonk::{Advice, Circuit, Column, ConstraintSystem, Error, Expression, Selector},
    poly::Rotation,
};

const K: u32 = 4;

/// A number and its double.
#[derive(Clone, Copy)]
struct Pair {
    number: u64,
    double: u64,
}

struct PairAnnotation;

impl CompositeAnnotation for PairAnnotation {
    fn as_str(&self) -> &str {
        "pair"
    }
}

/// How a circuit assigns the two cells of its pair.
#[derive(Clone, Copy)]
enum Assignment {
    /// One cell at a time.
    Separate,
    /// As one value, the number first.
    Composite,
    /// As one value, the double first.
    CompositeReversed,
}

/// A pair in two cells of a row, which a gate holds to each other.
struct Pairing {
    pair: Value<Pair>,
    assignment: Assignment,
}

impl Circuit<Fp> for Pairing {
    type Config = (Column<Advice>, Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Pairing {
            pair: Value::unknown(),
            assignment: self.assignment,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let (number, double, selector) =
            (meta.advice_column(), meta.advice_column(), meta.selector());
        meta.create_gate("double", |meta| {
            let q = meta.query_selector(selector);
            let number = meta.query_advice(number, Rotation::cur());
            let double = meta.query_advice(double, Rotation::cur());
            [q * (number * Fp::from(2) - double)]
        });
        (number, double, selector)
    }

    fn synthesize(
        &self,
        (number, double, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "pairing",
            |mut region| {
                selector.enable(&mut region, 0)?;
                let asked = Cell::new(0);
                let pair = || {
                    asked.set(asked.get() + 1);
                    self.pair
                };
                match self.assignment {
                    Assignment::Separate => {
                        let pair = self.pair;
                        let of = |part: fn(&Pair) -> Fp| move || pair.as_ref().map(part);
                        region.assign_advice(|| "number", number, 0, of(|p| Fp::from(p.number)))?;
                        region.assign_advice(|| "double", double, 0, of(|p| Fp::from(p.double)))?;
                    }
                    Assignment::Composite => {
                        let [_number, _double] = region.assign_composite_advice(
                            || PairAnnotation,
                            pair,
                            [
                                (&|_| "number", number, 0, &|pair, _| Fp::from(pair.number)),
                                (&|_| "double", double, 0, &|pair, _| Fp::from(pair.double)),
                            ],
                        )?;
                    }
                    Assignment::CompositeReversed => {
                        region.assign_composite_advice(
                            || "pair",
                            pair,
                            [
                                (&|_| "double", double, 0, &|pair, _| Fp::from(pair.double)),
                                (&|_| "number", number, 0, &|pair, _| Fp::from(pair.number)),
                            ],
                        )?;
                    }
                }
                assert!(asked.get() <= 1);
                Ok(())
            },
        )
    }
}

fn pairing(double: u64, assignment: Assignment) -> Pairing {
    Pairing {
        pair: Value::known(Pair { number: 3, double }),
        assignment,
    }
}

#[test]
fn a_composite_assigns_what_separate_assignments_do() {
    use Assignment::{Composite, CompositeReversed, Separate};

    for assignment in [Separate, Composite, CompositeReversed] {
        let verify = |double| {
            MockProver::run(K, &pairing(double, assignment), vec![])
                .unwrap()
                .verify()
        };
        assert_eq!(verify(6), Ok(()));
        assert_eq!(
            verify(7),
            MockProver::run(K, &pairing(7, Separate), vec![])
                .unwrap()
                .verify()
        );
        assert!(verify(7).is_err());
    }
}

#[test]
fn a_composite_assigns_its_cells_in_the_order_given() {
    let order = |assignment| {
        let sites = MockProver::advice_sites(K, &pairing(6, assignment), vec![]).unwrap();
        let names: Vec<_> = sites
            .iter()
            .map(|site| site.annotation().to_owned())
            .collect();
        names
    };
    assert_eq!(order(Assignment::Separate), ["number", "double"]);
    assert_eq!(order(Assignment::Composite), ["number", "double"]);
    assert_eq!(order(Assignment::CompositeReversed), ["double", "number"]);
}

/// A number in a column of bits, least significant first, which a gate holds to
/// be bits.
struct Bits<const N: usize> {
    number: u64,
    /// Whether the bits are assigned from a slice of cells, not an array of them.
    from_slice: bool,
}

impl<const N: usize> Circuit<Fp> for Bits<N> {
    type Config = (Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Bits {
            number: 0,
            from_slice: self.from_slice,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let (bit, selector) = (meta.advice_column(), meta.selector());
        meta.create_gate("bit", |meta| {
            let q = meta.query_selector(selector);
            let bit = meta.query_advice(bit, Rotation::cur());
            [q * bit.clone() * (bit - Expression::Constant(Fp::one()))]
        });
        (bit, selector)
    }

    fn synthesize(
        &self,
        (bit, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "bits",
            |mut region| {
                for offset in 0..N {
                    selector.enable(&mut region, offset)?;
                }
                let name = |index| format!("bit {index}");
                let part = |number: &u64, index| Fp::from((number >> index) & 1);
                let cell = |offset| -> CompositeCell<'_, _, _, _> { (&name, bit, offset, &part) };
                let bits = if self.from_slice {
                    let cells: Vec<_> = (0..N).map(cell).collect();
                    region.assign_composite_advice_slice(
                        || "number",
                        || Value::known(self.number),
                        &cells,
                    )?
                } else {
                    let bits: [_; N] = region.assign_composite_advice(
                        || "number",
                        || Value::known(self.number),
                        std::array::from_fn(cell),
                    )?;
                    bits.into()
                };
                assert_eq!(bits.len(), N);
                for (index, bit) in bits.iter().enumerate() {
                    bit.value()
                        .assert_if_known(|bit| **bit == Fp::from((self.number >> index) & 1));
                }
                Ok(())
            },
        )
    }
}

#[test]
fn a_cell_of_a_composite_knows_its_index() {
    for from_slice in [false, true] {
        let circuit = Bits::<8> {
            number: 0b1011_0010,
            from_slice,
        };
        let prover = MockProver::run(K, &circuit, vec![]).unwrap();
        assert_eq!(prover.verify(), Ok(()));

        let sites = MockProver::advice_sites(K, &circuit, vec![]).unwrap();
        let names: Vec<_> = sites.iter().map(|site| site.annotation()).collect();
        let expected: Vec<_> = (0..8).map(|index| format!("bit {index}")).collect();
        assert_eq!(names, expected);
    }
}
