//! A sweep of lies over the advice cells that a circuit computes.
//!
//! [`MockProver::run_with_lies`] tells the lies that it is given.
//! [`MockProver::sweep_lies`] tells one lie at a time, of both kinds, about
//! every group of cells that a circuit assigns alike, and returns what the
//! constraints made of the lies about each group, so that a test can hold the
//! whole of a circuit to what it expects.

use std::{
    any,
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    panic::{self, AssertUnwindSafe},
    slice,
    sync::Arc,
};

use ff::Field;
use pasta_curves::arithmetic::VartimeField;

use super::{AdviceSite, Lie, LieKind, MockProver};
use crate::{
    circuit::{footprint::ReplacedAdvice, Replace, ValueType},
    multicore,
    plonk::{Assigned, Circuit, Error},
};

/// What [`MockProver::sweep_lies`] replaces the values that a circuit computes
/// with.
#[derive(Clone, Debug)]
pub struct Replacements {
    /// A [`Replace<V>`] for a field element, and for an [`Assigned`] one.
    of_field: HashMap<ValueType, Arc<dyn any::Any + Send + Sync>>,
    /// A [`Replace<V>`] for each name that a circuit gives to a type, and each
    /// type `V` of that name.
    named: HashMap<(String, ValueType), Arc<dyn any::Any + Send + Sync>>,
}

impl Replacements {
    /// Returns what replaces an element of `F`, as a field element and as an
    /// [`Assigned`].
    ///
    /// Zero becomes one, and any other value its predecessor. The replacement of
    /// an integer below a power of two is below it too, so a range check alone
    /// accepts it, and a bit becomes the other bit.
    pub fn for_field<F: Field>() -> Self {
        fn element<F: Field>(honest: &F) -> F {
            if *honest == F::ZERO {
                F::ONE
            } else {
                *honest - F::ONE
            }
        }
        let of_element: Replace<F> = Arc::new(element::<F>);
        let of_assigned: Replace<Assigned<F>> =
            Arc::new(|honest| Assigned::Trivial(element(&honest.evaluate())));
        Replacements {
            of_field: HashMap::from([
                (
                    ValueType::of::<F>(),
                    Arc::new(of_element) as Arc<dyn any::Any + Send + Sync>,
                ),
                (ValueType::of::<Assigned<F>>(), Arc::new(of_assigned)),
            ]),
            named: HashMap::new(),
        }
    }

    /// Replaces a value of the type `V` that a circuit names `name` with what
    /// `replace` returns for it.
    ///
    /// A circuit names the type of the value of a cell with
    /// [`CellAnnotation::cell_type`](crate::circuit::CellAnnotation::cell_type),
    /// and that of a value that a region assigns across several cells with
    /// [`CompositeAnnotation::value_type`](crate::circuit::CompositeAnnotation::value_type).
    /// One name may be that of several types, such as arrays of several lengths,
    /// each of which is replaced only by what is given for it.
    ///
    /// The value of a cell whose type the circuit does not name, or names as
    /// nothing that these replace, is replaced only if it is a field element, and
    /// [`MockProver::sweep_lies`] panics at any other. A value across several cells
    /// is replaced only by its name.
    pub fn for_value<V: 'static>(
        mut self,
        name: impl Into<String>,
        replace: impl Fn(&V) -> V + Send + Sync + 'static,
    ) -> Self {
        let replace: Replace<V> = Arc::new(replace);
        self.named
            .insert((name.into(), ValueType::of::<V>()), Arc::new(replace));
        self
    }

    /// Returns the lie of `kind` that these tell about `site`, in a circuit over
    /// the field that `field` is.
    ///
    /// # Panics
    ///
    /// Panics if these replace no value of the type that the lie replaces.
    fn lie(&self, site: &AdviceSite, kind: LieKind, field: ValueType) -> Lie {
        assert!(
            self.of_field.contains_key(&field),
            "the replacements replace no element of the field of the circuit, {field:?}",
        );
        let replace = match kind {
            LieKind::Overridden => &self.of_field[&field],
            LieKind::Followed => site
                .type_name
                .as_ref()
                .and_then(|name| self.named.get(&(name.clone(), site.value_type)))
                // A value across several cells is replaced only by its name.
                .or_else(|| {
                    self.of_field
                        .get(&site.value_type)
                        .filter(|_| !site.composite)
                })
                .unwrap_or_else(|| panic!("{}", Unreplaced(site))),
        };
        Lie {
            replaced: ReplacedAdvice {
                region: site.region,
                column: site.column,
                offset: site.offset,
                composite: site.composite,
            },
            kind,
            replace: replace.clone(),
        }
    }
}

/// Says that nothing replaces the value of a site, and what would.
struct Unreplaced<'a>(&'a AdviceSite);

impl fmt::Display for Unreplaced<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let site = self.0;
        write!(
            f,
            "nothing replaces the value \"{}\" of the region \"{}\", which is of the type {:?}: ",
            site.annotation, site.region_name, site.value_type,
        )?;
        match &site.type_name {
            Some(name) => write!(
                f,
                "the circuit names the type \"{name}\", so say what replaces a value of that \
                 name and that type with `Replacements::for_value`",
            ),
            None => write!(
                f,
                "the circuit does not name the type, so name it in the annotation of the value",
            ),
        }
    }
}

impl<F: VartimeField + Ord> MockProver<F> {
    /// Lies about advice cells of every group of a circuit, and returns each group
    /// with what the constraints made of the lies about it.
    ///
    /// A group is the cells of [`Self::advice_sites`] that share the namespaces of
    /// their region, its name, and their annotation, as the rows of a gadget do.
    /// The lies replace the first and the last cell of each group, and others
    /// between them that follow no period of a gadget's rows, up to
    /// `lies_per_group`. Each cell is lied about in both kinds, as
    /// [`Lie::followed`] and [`Lie::overridden`] are, with what `replacements`
    /// gives for its value.
    ///
    /// The values that regions assign across several cells are grouped likewise,
    /// apart from the cells, if the circuit names their type. Each is replaced as
    /// [`Lie::followed`] replaces it. The cells of every such value are cells of
    /// the sweep too, whether or not the circuit names the type of the value.
    ///
    /// A circuit under this sweep should expose nothing, so that a lie that is
    /// followed about one of its private inputs is accepted, and one about a
    /// computed value can only be rejected by a constraint, never by a public
    /// input that no longer follows it.
    ///
    /// Returns the errors that [`Self::run`] does for the circuit as it is.
    ///
    /// # Panics
    ///
    /// Panics as [`Self::assert_satisfied`] does if the circuit is not satisfied
    /// when no lie is told.
    ///
    /// Panics if `replacements` replaces no element of the field of the circuit, or
    /// no value of the type of a cell or of a value that is lied about. The value
    /// of a cell that is not a field element, and a value across several cells
    /// whose type the circuit names, are replaced only if `replacements` says what
    /// replaces a value of that name and that type.
    ///
    /// A panic of the circuit under a lie is caught, and is an outcome of the
    /// sweep. The panic hook still runs, so each one is printed.
    pub fn sweep_lies<ConcreteCircuit: Circuit<F> + Sync>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: Vec<Vec<F>>,
        replacements: &Replacements,
        lies_per_group: usize,
    ) -> Result<SweptLies, Error> {
        let honest = Self::run_replacing(k, circuit, instance.clone(), vec![], true)?;
        honest.assert_satisfied();
        let sites = honest.advice_sites.unwrap_or_default();

        let mut groups = BTreeMap::<(bool, SiteGroup), Vec<&AdviceSite>>::new();
        for site in &sites {
            // The cells of a value whose type the circuit does not name are lied
            // about, and the value is not.
            if !site.composite || site.type_name.is_some() {
                let group = (site.composite, SiteGroup::of(site));
                groups.entry(group).or_default().push(site);
            }
        }
        let mut lies: Vec<_> = groups
            .iter()
            .flat_map(|(group, sites)| {
                sample(sites.len(), lies_per_group)
                    .into_iter()
                    .map(move |index| (group, sites[index]))
            })
            // Every lie is made before any is told, so that a value that nothing
            // replaces stops the sweep before it starts.
            .map(|(group, site)| {
                let lie = |kind| replacements.lie(site, kind, ValueType::of::<F>());
                // Each cell of a value across several cells is a site of its own
                // for a lie that only a cell holds.
                let overridden = (!site.composite).then(|| lie(LieKind::Overridden));
                let lies = (lie(LieKind::Followed), overridden);
                (group, lies, SweepOutcome::REJECTED)
            })
            .collect();

        let instance = &instance;
        let chunk = lies.len().div_ceil(multicore::current_num_threads()).max(1);
        multicore::scope(|scope| {
            for lies in lies.chunks_mut(chunk) {
                scope.spawn(move |_| {
                    for (_, (followed, overridden), outcome) in lies {
                        let lie = |lie: &Lie| Self::lie_outcome(k, circuit, instance, lie);
                        *outcome = SweepOutcome {
                            followed: lie(followed),
                            overridden: overridden.as_ref().map_or(LieOutcome::Rejected, lie),
                        };
                    }
                });
            }
        });

        let mut swept = SweptLies::default();
        for ((composite, group), _, outcome) in lies {
            if *composite {
                let of_group = swept
                    .composites
                    .entry(group.clone())
                    .or_insert(outcome.followed);
                *of_group = of_group.or(outcome.followed);
            } else {
                let of_group = swept.cells.entry(group.clone()).or_insert(outcome);
                *of_group = SweepOutcome {
                    followed: of_group.followed.or(outcome.followed),
                    overridden: of_group.overridden.or(outcome.overridden),
                };
            }
        }
        Ok(swept)
    }

    /// Tells one lie, and returns what the constraints made of it.
    fn lie_outcome<ConcreteCircuit: Circuit<F>>(
        k: u32,
        circuit: &ConcreteCircuit,
        instance: &[Vec<F>],
        lie: &Lie,
    ) -> LieOutcome {
        // Nothing that a run leaves behind is read after it panics.
        let run = panic::catch_unwind(AssertUnwindSafe(|| {
            Self::run_with_lies(k, circuit, instance.to_vec(), slice::from_ref(lie))
        }));
        match run {
            Ok(Ok(prover)) if prover.verify().is_ok() => LieOutcome::Accepted,
            Ok(Ok(_)) => LieOutcome::Rejected,
            Ok(Err(_)) | Err(_) => LieOutcome::NotFollowed,
        }
    }
}

/// What [`MockProver::sweep_lies`] found of a circuit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SweptLies {
    /// Each group of cells, with what the constraints made of the lies of each
    /// kind about them.
    pub cells: BTreeMap<SiteGroup, SweepOutcome>,
    /// Each group of values that a region assigns across several cells, and whose
    /// type the circuit names, with what the constraints made of their
    /// replacements.
    pub composites: BTreeMap<SiteGroup, LieOutcome>,
}

/// The advice cells of a circuit that share the namespaces of their region, its
/// name, and their annotation, or the values assigned across several cells that
/// share them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SiteGroup {
    namespaces: Vec<String>,
    region_name: String,
    annotation: String,
}

impl SiteGroup {
    /// Returns the group of the cells that a region named `region_name` assigns
    /// with `annotation`, in the namespaces named `namespaces`, outermost first.
    pub fn new<N: Into<String>>(
        namespaces: impl IntoIterator<Item = N>,
        region_name: impl Into<String>,
        annotation: impl Into<String>,
    ) -> Self {
        SiteGroup {
            namespaces: namespaces.into_iter().map(Into::into).collect(),
            region_name: region_name.into(),
            annotation: annotation.into(),
        }
    }

    fn of(site: &AdviceSite) -> Self {
        Self::new(site.namespaces(), site.region_name(), site.annotation())
    }
}

/// What the constraints of a circuit made of the lies of each kind about a group
/// of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweepOutcome {
    /// The outcome of the lies that the circuit went on with. See
    /// [`Lie::followed`].
    pub followed: LieOutcome,
    /// The outcome of the lies that only a cell held. See
    /// [`Lie::overridden`].
    pub overridden: LieOutcome,
}

impl SweepOutcome {
    const REJECTED: Self = SweepOutcome {
        followed: LieOutcome::Rejected,
        overridden: LieOutcome::Rejected,
    };
}

/// What the constraints of a circuit made of the lies of one kind about a group of
/// cells, or of values assigned across several cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LieOutcome {
    /// The constraints rejected every lie.
    Rejected,
    /// The constraints accepted a lie.
    Accepted,
    /// The circuit could not be synthesized with a lie: its witness generation
    /// panicked or returned an error, as it can when it cannot go on from the
    /// replacement. No constraint was checked against that lie, so it shows
    /// nothing of the constraints.
    NotFollowed,
}

impl LieOutcome {
    /// Returns the outcome of a group that has both of these. An accepted lie
    /// comes before one that was not followed, and that before a rejected lie.
    fn or(self, other: Self) -> Self {
        let rank = |outcome: &Self| match outcome {
            LieOutcome::Accepted => 0,
            LieOutcome::NotFollowed => 1,
            LieOutcome::Rejected => 2,
        };
        if rank(&other) < rank(&self) {
            other
        } else {
            self
        }
    }
}

/// Picks up to `count` of `len` cells, which is at least one: the first, the last,
/// and others between them that follow no period.
fn sample(len: usize, count: usize) -> BTreeSet<usize> {
    let mut picked = BTreeSet::from([0, len - 1]);
    let mut state = len as u64;
    while picked.len() < count.min(len) {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        picked.insert((state >> 33) as usize % len);
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::sample;

    #[test]
    fn a_sample_has_the_ends_and_no_more_than_asked() {
        assert_eq!(sample(1, 24).into_iter().collect::<Vec<_>>(), [0]);
        assert_eq!(sample(3, 24).into_iter().collect::<Vec<_>>(), [0, 1, 2]);
        let picked = sample(1000, 24);
        assert_eq!(picked.len(), 24);
        assert!(picked.contains(&0) && picked.contains(&999));
        // A group has its ends even when fewer cells are asked for.
        assert_eq!(sample(1000, 1).into_iter().collect::<Vec<_>>(), [0, 999]);
    }
}
