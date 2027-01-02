//! What the tests of the gadgets expect a sweep of lies to find.

use halo2_proofs::dev::{LieOutcome, SiteGroup, SweepOutcome, SweptLies};

/// The lies that a sweep tells about each group of cells or of values, at most.
pub(crate) const LIES_PER_SITE: usize = 24;

/// The groups of the regions of each namespace path: the names of the namespaces,
/// outermost first, and then each group as the name of its region, its annotation,
/// and the outcome of a lie that the circuit follows.
type Groups<'a> = [(&'a [&'a str], &'a [(&'a str, &'a str, LieOutcome)])];

/// What a test expects `MockProver::sweep_lies` to return.
///
/// The namespaces of a region are followed by its groups. `cells` gives each group
/// of cells as the name of the region, the annotation of the cells, and what the
/// constraints make of a lie about one that the circuit follows. They reject every
/// lie that only a cell holds.
///
/// `values` gives each group of values that a region assigns across several cells
/// as the name of the region, the annotation of the values, and what the
/// constraints make of another value.
pub(crate) fn expected(cells: &Groups<'_>, values: &Groups<'_>) -> SweptLies {
    let cells = cells.iter().flat_map(|&(namespaces, groups)| {
        groups
            .iter()
            .map(move |&(region_name, annotation, followed)| {
                (
                    SiteGroup::new(namespaces.iter().copied(), region_name, annotation),
                    SweepOutcome {
                        followed,
                        overridden: LieOutcome::Rejected,
                    },
                )
            })
    });
    let values = values.iter().flat_map(|&(namespaces, groups)| {
        groups
            .iter()
            .map(move |&(region_name, annotation, followed)| {
                (
                    SiteGroup::new(namespaces.iter().copied(), region_name, annotation),
                    followed,
                )
            })
    });
    SweptLies {
        cells: cells.collect(),
        composites: values.collect(),
    }
}
