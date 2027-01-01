use std::{collections::BTreeMap, marker::PhantomData};

use ff::PrimeField;
use pasta_curves::{Fp, Fq};

use super::MockProver;
use crate::{
    circuit::{floor_planner::V1, CellAnnotation, Layouter, SimpleFloorPlanner, Value, ValueType},
    dev::{
        AdviceSite, Lie, LieKind, LieOutcome, Replacements, SiteGroup, SweepOutcome,
        TracingFloorPlanner,
    },
    plonk::{Advice, Assigned, Circuit, Column, ConstraintSystem, Error, FloorPlanner, Selector},
    poly::Rotation,
};

const K: u32 = 4;

/// A private input, its double in a region of its own, and a copy of the double.
/// The gate that holds the double to the input is only enabled if `enabled`.
struct Doubling<P> {
    input: Value<Fp>,
    enabled: bool,
    _planner: PhantomData<P>,
}

impl<P> Doubling<P> {
    fn new(enabled: bool) -> Self {
        Doubling {
            input: Value::known(Fp::from(3)),
            enabled,
            _planner: PhantomData,
        }
    }
}

impl<P: FloorPlanner> Circuit<Fp> for Doubling<P> {
    type Config = (Column<Advice>, Column<Advice>, Selector);
    type FloorPlanner = P;

    fn without_witnesses(&self) -> Self {
        Doubling {
            input: Value::unknown(),
            enabled: self.enabled,
            _planner: PhantomData,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let (input, double, selector) =
            (meta.advice_column(), meta.advice_column(), meta.selector());
        meta.enable_equality(input);
        meta.enable_equality(double);
        meta.create_gate("double", |meta| {
            let q = meta.query_selector(selector);
            let input = meta.query_advice(input, Rotation::cur());
            let double = meta.query_advice(double, Rotation::cur());
            [q * (input * Fp::from(2) - double)]
        });
        (input, double, selector)
    }

    fn synthesize(
        &self,
        (input, double, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        let input_cell = layouter.namespace(|| "private").assign_region(
            || "input",
            |mut region| region.assign_advice(|| "input", input, 0, || self.input),
        )?;
        let twice = layouter.assign_region(
            || "doubling",
            |mut region| {
                if self.enabled {
                    selector.enable(&mut region, 1)?;
                }
                let input = input_cell.copy_advice(|| "input copy", &mut region, input, 1)?;
                let twice = input.value().map(|value| value.double());
                region.assign_advice(|| "double", double, 1, || twice)
            },
        )?;
        layouter.assign_region(
            || "use",
            |mut region| twice.copy_advice(|| "double copy", &mut region, input, 0),
        )?;
        Ok(())
    }
}

fn sites<P: FloorPlanner>(enabled: bool) -> Vec<AdviceSite> {
    MockProver::advice_sites(K, &Doubling::<P>::new(enabled), vec![]).unwrap()
}

/// Returns another field element than `value`: one for zero, and otherwise its
/// predecessor.
fn another(value: &Fp) -> Fp {
    if *value == Fp::from(0) {
        Fp::from(1)
    } else {
        *value - Fp::from(1)
    }
}

fn accepts_lie<P: FloorPlanner>(enabled: bool, site: &AdviceSite, kind: LieKind) -> bool {
    let lie = match kind {
        LieKind::Followed => Lie::followed(site, another),
        LieKind::Overridden => Lie::overridden(site, another),
    };
    let circuit = Doubling::<P>::new(enabled);
    let prover = MockProver::run_with_lies(K, &circuit, vec![], &[lie]).unwrap();
    assert!(prover.lied());
    prover.verify().is_ok()
}

fn lists_computed_cells<P: FloorPlanner>() {
    let sites = sites::<P>(true);
    let described: Vec<_> = sites
        .iter()
        .map(|site| {
            (
                site.namespaces(),
                site.region(),
                site.region_name(),
                site.column().index(),
                site.offset(),
                site.annotation(),
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            (&["private".to_owned()][..], 0, "input", 0, 0, "input"),
            (&[][..], 1, "doubling", 1, 1, "double"),
        ],
    );
}

fn finds_a_value_that_no_gate_holds<P: FloorPlanner>() {
    for enabled in [true, false] {
        let sites = sites::<P>(enabled);
        let named = |name| sites.iter().find(|site| site.annotation() == name).unwrap();
        let (input, double) = (named("input"), named("double"));
        // The input is private, and the circuit computes its double from the lie.
        assert!(accepts_lie::<P>(enabled, input, LieKind::Followed));
        // Only the gate holds the double to the input.
        assert_eq!(
            accepts_lie::<P>(enabled, double, LieKind::Followed),
            !enabled
        );
        // Each cell has a copy, which the circuit makes of the value that it
        // computed, so a lie that only the cell holds is rejected either way.
        assert!(!accepts_lie::<P>(enabled, input, LieKind::Overridden));
        assert!(!accepts_lie::<P>(enabled, double, LieKind::Overridden));
    }
}

#[test]
fn lists_computed_cells_single_pass() {
    lists_computed_cells::<SimpleFloorPlanner>();
}

#[test]
fn lists_computed_cells_v1() {
    lists_computed_cells::<V1>();
}

#[test]
fn finds_a_value_that_no_gate_holds_single_pass() {
    finds_a_value_that_no_gate_holds::<SimpleFloorPlanner>();
}

#[test]
fn finds_a_value_that_no_gate_holds_v1() {
    finds_a_value_that_no_gate_holds::<V1>();
}

#[test]
fn an_honest_run_replaces_nothing() {
    for enabled in [true, false] {
        let circuit = Doubling::<SimpleFloorPlanner>::new(enabled);
        assert_eq!(
            MockProver::run(K, &circuit, vec![]).unwrap().verify(),
            Ok(())
        );
    }
}

#[test]
fn lists_computed_cells_traced() {
    lists_computed_cells::<TracingFloorPlanner<V1>>();
}

#[test]
fn finds_a_value_that_no_gate_holds_traced() {
    finds_a_value_that_no_gate_holds::<TracingFloorPlanner<V1>>();
}

/// A value that is not a field element, and that a gate holds to be even.
#[derive(Clone, Copy, Debug)]
struct Even(u64);

impl From<&Even> for Assigned<Fp> {
    fn from(even: &Even) -> Self {
        Fp::from(even.0).into()
    }
}

/// Names the cell of an [`Even`], and the type of its value.
struct EvenCell {
    names_type: bool,
}

impl CellAnnotation for EvenCell {
    fn as_str(&self) -> &str {
        "even"
    }

    fn cell_type(&self) -> Option<&str> {
        self.names_type.then_some("Even")
    }
}

/// An even value, which the gate is only enabled for if `enabled`. The circuit
/// names the type of the value if `names_type`.
struct Evenness {
    enabled: bool,
    names_type: bool,
}

impl Evenness {
    fn gated(enabled: bool) -> Self {
        Evenness {
            enabled,
            names_type: true,
        }
    }
}

impl Circuit<Fp> for Evenness {
    type Config = (Column<Advice>, Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Evenness {
            enabled: self.enabled,
            names_type: self.names_type,
        }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        let (even, half, selector) = (meta.advice_column(), meta.advice_column(), meta.selector());
        meta.create_gate("even", |meta| {
            let q = meta.query_selector(selector);
            let even = meta.query_advice(even, Rotation::cur());
            let half = meta.query_advice(half, Rotation::cur());
            [q * (half * Fp::from(2) - even)]
        });
        (even, half, selector)
    }

    fn synthesize(
        &self,
        (even, half, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "even",
            |mut region| {
                if self.enabled {
                    selector.enable(&mut region, 0)?;
                }
                let value = region.assign_advice(
                    || EvenCell {
                        names_type: self.names_type,
                    },
                    even,
                    0,
                    || Value::known(Even(6)),
                )?;
                let halved = value.value().map(|even| Fp::from(even.0 / 2));
                region.assign_advice(|| "half", half, 0, || halved)
            },
        )?;
        Ok(())
    }
}

#[test]
fn a_lie_that_is_followed_replaces_a_value_of_its_type() {
    let circuit = Evenness::gated(true);
    let sites = MockProver::advice_sites(K, &circuit, vec![]).unwrap();
    let even = &sites[0];
    assert_eq!(even.annotation(), "even");
    assert_eq!(even.value_type, ValueType::of::<Even>());

    // Another even value is a private input like the first, and the half follows it.
    let another_even = Lie::followed(even, |even: &Even| Even(even.0 + 2));
    let prover = MockProver::run_with_lies(K, &circuit, vec![], &[another_even]).unwrap();
    assert!(prover.lied());
    assert_eq!(prover.verify(), Ok(()));

    // An odd value is one that the gate rejects, whatever the half is.
    let lie = |enabled| {
        let odd = Lie::followed(even, |even: &Even| Even(even.0 + 1));
        let prover =
            MockProver::run_with_lies(K, &Evenness::gated(enabled), vec![], &[odd]).unwrap();
        assert!(prover.lied());
        prover.verify().is_ok()
    };
    assert!(!lie(true));
    assert!(lie(false));
}

#[test]
#[should_panic(expected = "a lie that is followed replaces a value of the type")]
fn a_lie_that_is_followed_refuses_another_type() {
    let sites = MockProver::advice_sites(K, &Evenness::gated(true), vec![]).unwrap();
    // The circuit computes an `Even` for this cell.
    let _ = Lie::followed(&sites[0], another);
}

#[test]
fn an_overridden_lie_replaces_the_field_element_of_any_type() {
    for enabled in [true, false] {
        let circuit = Evenness::gated(enabled);
        for site in MockProver::advice_sites(K, &circuit, vec![]).unwrap() {
            // The cell of an `Even` holds a field element.
            let lie = Lie::overridden(&site, another);
            let prover = MockProver::run_with_lies(K, &circuit, vec![], &[lie]).unwrap();
            assert!(prover.lied());
            // Nothing but the gate reads either cell.
            assert_eq!(prover.verify().is_ok(), !enabled);
        }
    }
}

#[test]
fn lies_about_several_cells_are_told_together() {
    let circuit = Evenness::gated(true);
    let sites = MockProver::advice_sites(K, &circuit, vec![]).unwrap();
    let accepts = |lies: &[Lie]| {
        let prover = MockProver::run_with_lies(K, &circuit, vec![], lies).unwrap();
        assert!(prover.lied());
        prover.verify().is_ok()
    };
    // Each lie says what replaces the value of its own cell.
    let step = 3;
    let even = Lie::overridden(&sites[0], move |even: &Fp| *even + Fp::from(2 * step));
    let half = Lie::overridden(&sites[1], move |half: &Fp| *half + Fp::from(step));

    // The gate rejects either lie alone, and accepts the two together.
    assert!(!accepts(&[even.clone()]));
    assert!(!accepts(&[half.clone()]));
    assert!(accepts(&[even, half]));
}

#[test]
fn a_lie_about_an_element_of_another_field_is_not_told() {
    let circuit = Evenness::gated(true);
    let sites = MockProver::advice_sites(K, &circuit, vec![]).unwrap();
    let lies = [
        Lie::overridden(&sites[0], another),
        Lie::overridden(&sites[1], |half: &Fq| *half + Fq::from(1)),
    ];
    let prover = MockProver::run_with_lies(K, &circuit, vec![], &lies).unwrap();
    assert!(!prover.lied());
}

/// The sweep finds a gadget that does not enable its selector. A check of the
/// honest witness does not, because that witness still satisfies the circuit.
#[test]
fn the_sweep_finds_a_selector_that_is_not_enabled() {
    let sweep = |enabled| {
        let circuit = Doubling::<SimpleFloorPlanner>::new(enabled);
        MockProver::sweep_lies(K, &circuit, vec![], &Replacements::for_field::<Fp>(), 1)
            .unwrap()
            .cells
    };
    // Each cell has a copy, which rejects a lie that only the cell holds.
    let expected = |double| {
        BTreeMap::from([
            (
                SiteGroup::new(["private"], "input", "input"),
                SweepOutcome {
                    // The input is private and nothing is exposed.
                    followed: LieOutcome::Accepted,
                    overridden: LieOutcome::Rejected,
                },
            ),
            (
                SiteGroup::new([""; 0], "doubling", "double"),
                SweepOutcome {
                    followed: double,
                    overridden: LieOutcome::Rejected,
                },
            ),
        ])
    };
    assert_eq!(sweep(true), expected(LieOutcome::Rejected));
    assert_eq!(sweep(false), expected(LieOutcome::Accepted));
}

fn sweep_evenness(names_type: bool, replacements: &Replacements) -> SweepOutcome {
    let circuit = Evenness {
        enabled: true,
        names_type,
    };
    let swept = MockProver::sweep_lies(K, &circuit, vec![], replacements, 1)
        .unwrap()
        .cells;
    assert_eq!(
        swept[&SiteGroup::new([""; 0], "even", "half")],
        SweepOutcome {
            followed: LieOutcome::Rejected,
            overridden: LieOutcome::Rejected,
        },
    );
    swept[&SiteGroup::new([""; 0], "even", "even")]
}

/// The circuit names the type, and the sweep is told what replaces a value of that
/// name.
#[test]
fn the_sweep_replaces_a_value_of_a_type_that_the_circuit_names() {
    let replacements =
        Replacements::for_field::<Fp>().for_value("Even", |even: &Even| Even(even.0 + 1));
    assert_eq!(
        sweep_evenness(true, &replacements),
        SweepOutcome {
            followed: LieOutcome::Rejected,
            overridden: LieOutcome::Rejected,
        },
    );
}

#[test]
#[should_panic(
    expected = "nothing replaces the value \"even\" of the region \"even\", which is of the \
                type halo2_proofs::dev::tests::lies::Even: the circuit names the type \"Even\", \
                so say what replaces a value of that name and that type with \
                `Replacements::for_value`"
)]
fn the_sweep_stops_at_a_named_type_that_nothing_replaces() {
    sweep_evenness(true, &Replacements::for_field::<Fp>());
}

/// A name says which values a replacement is for, and not what type they are of.
#[test]
#[should_panic(expected = "so say what replaces a value of that name and that type")]
fn the_sweep_stops_at_a_replacement_of_another_type_of_the_name() {
    let replacements = Replacements::for_field::<Fp>().for_value("Even", |even: &u64| even + 1);
    sweep_evenness(true, &replacements);
}

#[test]
#[should_panic(
    expected = "the circuit does not name the type, so name it in the annotation of the value"
)]
fn the_sweep_stops_at_a_type_that_the_circuit_does_not_name() {
    let replacements =
        Replacements::for_field::<Fp>().for_value("Even", |even: &Even| Even(even.0 + 1));
    sweep_evenness(false, &replacements);
}

#[test]
#[should_panic(expected = "the replacements replace no element of the field of the circuit")]
fn the_sweep_stops_at_replacements_for_another_field() {
    sweep_evenness(true, &Replacements::for_field::<Fq>());
}

/// How the witness generation of [`Halving`] takes an odd value.
#[derive(Clone, Copy)]
enum Odd {
    Panics,
    Fails,
}

/// An even value and its half, which a gate holds to each other. The witness
/// generation refuses to halve an odd value.
struct Halving {
    odd: Odd,
}

impl Circuit<Fp> for Halving {
    type Config = (Column<Advice>, Column<Advice>, Selector);
    type FloorPlanner = SimpleFloorPlanner;

    fn without_witnesses(&self) -> Self {
        Halving { odd: self.odd }
    }

    fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
        Evenness::configure(meta)
    }

    fn synthesize(
        &self,
        (even, half, selector): Self::Config,
        mut layouter: impl Layouter<Fp>,
    ) -> Result<(), Error> {
        layouter.assign_region(
            || "halving",
            |mut region| {
                selector.enable(&mut region, 0)?;
                let value =
                    region.assign_advice(|| "even", even, 0, || Value::known(Fp::from(6)))?;
                let is_odd = |value: &&Fp| bool::from(value.is_odd());
                match self.odd {
                    Odd::Panics => value.value().assert_if_known(|value| !is_odd(value)),
                    Odd::Fails => value.value().error_if_known_and(is_odd)?,
                }
                let halved = value.value().map(|even| *even * Fp::TWO_INV);
                region.assign_advice(|| "half", half, 0, || halved)
            },
        )?;
        Ok(())
    }
}

/// A lie that the witness generation cannot go on from says nothing of the
/// constraints, and a lie that only the cell holds does not need it to.
#[test]
fn the_sweep_reports_a_lie_that_the_circuit_cannot_follow() {
    for odd in [Odd::Panics, Odd::Fails] {
        let replacements = Replacements::for_field::<Fp>();
        let swept = MockProver::sweep_lies(K, &Halving { odd }, vec![], &replacements, 1)
            .unwrap()
            .cells;
        assert_eq!(
            swept,
            BTreeMap::from([
                (
                    SiteGroup::new([""; 0], "halving", "even"),
                    SweepOutcome {
                        followed: LieOutcome::NotFollowed,
                        overridden: LieOutcome::Rejected,
                    },
                ),
                (
                    SiteGroup::new([""; 0], "halving", "half"),
                    SweepOutcome {
                        followed: LieOutcome::Rejected,
                        overridden: LieOutcome::Rejected,
                    },
                ),
            ]),
        );
    }
}
