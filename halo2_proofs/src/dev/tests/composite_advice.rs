use std::{cell::Cell, collections::BTreeMap};

use pasta_curves::Fp;

use super::MockProver;
use crate::{
    circuit::{CompositeAnnotation, CompositeCell, Layouter, SimpleFloorPlanner, Value},
    dev::{AdviceSite, Lie, LieOutcome, Replacements, SiteGroup, SweepOutcome, SweptLies},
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

    fn value_type(&self) -> Option<&str> {
        Some("Pair")
    }
}

/// How a circuit assigns the two cells of its pair.
#[derive(Clone, Copy)]
enum Assignment {
    /// One cell at a time.
    Separate,
    /// As one value, the number first.
    Composite,
    /// As one value, the double first, with an annotation that only names it.
    CompositeReversed,
}

/// A pair in two cells of a row, which a gate holds to each other. If `bound`,
/// the number is also held to that of an honest pair.
struct Pairing {
    pair: Value<Pair>,
    assignment: Assignment,
    bound: bool,
}

impl Circuit<Fp> for Pairing {
    type Config = (Column<Advice>, Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Pairing {
            pair: Value::unknown(),
            assignment: self.assignment,
            bound: self.bound,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let (number, double, selector) =
            (meta.advice_column(), meta.advice_column(), meta.selector());
        let constants = meta.fixed_column();
        meta.enable_constant(constants);
        meta.enable_equality(number);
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
                        let [number, _double] = region.assign_composite_advice(
                            || PairAnnotation,
                            pair,
                            [
                                (&|_| "number", number, 0, &|pair, _| Fp::from(pair.number)),
                                (&|_| "double", double, 0, &|pair, _| Fp::from(pair.double)),
                            ],
                        )?;
                        if self.bound {
                            region.constrain_constant(number.cell(), Fp::from(NUMBER))?;
                        }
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

const NUMBER: u64 = 3;

fn pairing(double: u64, assignment: Assignment) -> Pairing {
    Pairing {
        pair: Value::known(Pair {
            number: NUMBER,
            double,
        }),
        assignment,
        bound: false,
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
    // The value is listed before its cells.
    assert_eq!(order(Assignment::Composite), ["pair", "number", "double"]);
    assert_eq!(
        order(Assignment::CompositeReversed),
        ["pair", "double", "number"]
    );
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
        let bits = (0..8).map(|index| format!("bit {index}"));
        let expected: Vec<_> = std::iter::once("number".to_owned()).chain(bits).collect();
        assert_eq!(names, expected);
    }
}

/// Returns the site that `circuit` annotates with `name`.
fn site(circuit: &Pairing, name: &str) -> AdviceSite {
    let sites = MockProver::advice_sites(K, circuit, vec![]).unwrap();
    let mut named = sites.into_iter().filter(|site| site.annotation() == name);
    let site = named.next().unwrap();
    assert!(named.next().is_none());
    site
}

/// Returns whether the constraints of `circuit` accept `lie`.
fn accepts(circuit: &Pairing, lie: Lie) -> bool {
    let prover = MockProver::run_with_lies(K, circuit, vec![], &[lie]).unwrap();
    assert!(prover.lied());
    prover.verify().is_ok()
}

fn another(value: &Fp) -> Fp {
    *value + Fp::from(1)
}

fn another_pair(pair: &Pair) -> Pair {
    Pair {
        number: pair.number + 1,
        double: pair.double + 2,
    }
}

#[test]
fn the_cells_of_a_composite_follow_its_replacement_together() {
    let private = pairing(6, Assignment::Composite);
    // The gate holds the cells to each other, and a lie about one of them breaks it.
    for cell in ["number", "double"] {
        assert!(!accepts(
            &private,
            Lie::followed(&site(&private, cell), another)
        ));
        assert!(!accepts(
            &private,
            Lie::overridden(&site(&private, cell), another)
        ));
    }
    // Another pair is still a pair, and nothing holds this one to any other.
    let pair = site(&private, "pair");
    assert!(accepts(&private, Lie::followed(&pair, another_pair)));
    // A value that is no pair is what the test says it is.
    let offset = 3;
    let unpaired = Lie::followed(&pair, move |pair: &Pair| Pair {
        number: pair.number + offset,
        double: pair.double,
    });
    assert!(!accepts(&private, unpaired));

    let bound = Pairing {
        bound: true,
        ..pairing(6, Assignment::Composite)
    };
    assert!(!accepts(
        &bound,
        Lie::followed(&site(&bound, "pair"), another_pair)
    ));
}

#[test]
#[should_panic(expected = "a lie that is followed replaces a value of the type")]
fn a_lie_about_a_composite_replaces_a_value_of_its_type() {
    let circuit = pairing(6, Assignment::Composite);
    let _ = Lie::followed(&site(&circuit, "pair"), another);
}

#[test]
#[should_panic(expected = "a lie that only a cell holds is about one cell")]
fn no_lie_that_only_a_cell_holds_is_about_a_composite() {
    let circuit = pairing(6, Assignment::Composite);
    let _ = Lie::overridden(&site(&circuit, "pair"), another);
}

fn rejected_cells() -> BTreeMap<SiteGroup, SweepOutcome> {
    let rejected = SweepOutcome {
        followed: LieOutcome::Rejected,
        overridden: LieOutcome::Rejected,
    };
    BTreeMap::from([
        (SiteGroup::new([""; 0], "pairing", "number"), rejected),
        (SiteGroup::new([""; 0], "pairing", "double"), rejected),
    ])
}

#[test]
fn the_sweep_replaces_a_composite_of_a_type_that_the_circuit_names() {
    let replacements = Replacements::for_field::<Fp>().for_value("Pair", another_pair);
    let sweep =
        |circuit: &Pairing| MockProver::sweep_lies(K, circuit, vec![], &replacements, 1).unwrap();
    let expected = |pair| SweptLies {
        cells: rejected_cells(),
        composites: BTreeMap::from([(SiteGroup::new([""; 0], "pairing", "pair"), pair)]),
    };

    let private = pairing(6, Assignment::Composite);
    assert_eq!(sweep(&private), expected(LieOutcome::Accepted));
    let bound = Pairing {
        bound: true,
        ..pairing(6, Assignment::Composite)
    };
    assert_eq!(sweep(&bound), expected(LieOutcome::Rejected));
}

#[test]
fn the_sweep_lies_only_about_the_cells_of_a_composite_whose_type_is_not_named() {
    // The annotation of this pair does not name its type.
    let unnamed = pairing(6, Assignment::CompositeReversed);
    let replacements = Replacements::for_field::<Fp>().for_value("Pair", another_pair);
    let swept = MockProver::sweep_lies(K, &unnamed, vec![], &replacements, 1).unwrap();
    let expected = SweptLies {
        cells: rejected_cells(),
        composites: BTreeMap::new(),
    };
    assert_eq!(swept, expected);
}

#[test]
#[should_panic(
    expected = "nothing replaces the value \"pair\" of the region \"pairing\", which is of the \
                type halo2_proofs::dev::tests::composite_advice::Pair: the circuit names the \
                type \"Pair\", so say what replaces a value of that name and that type with \
                `Replacements::for_value`"
)]
fn the_sweep_stops_at_a_named_composite_that_nothing_replaces() {
    let circuit = pairing(6, Assignment::Composite);
    let _ = MockProver::sweep_lies(K, &circuit, vec![], &Replacements::for_field::<Fp>(), 1);
}
