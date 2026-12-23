//! Matches the regions that a circuit requests to the regions that a floor planner
//! placed.
//!
//! A match requires one complete translated assignment and selector signature,
//! supported by advice cell metadata or the recorded order of regions and tables.
//! Identical unanchored signatures, empty regions, and custom planners whose
//! physical events do not match are deliberately left unmatched.

use std::collections::BTreeSet;

use crate::{
    circuit::footprint::RegionFootprint,
    plonk::{Any, Column},
};

/// Physical events before selector compression, including regions used for tables.
pub(super) struct RegionPlacement {
    pub(super) name: String,
    pub(super) cells: BTreeSet<(Column<Any>, usize)>,
    pub(super) selectors: BTreeSet<(usize, usize)>,
    /// Logical region indices and origins supplied with advice assignments. An invalid
    /// translation is retained as `None`, rather than silently dropping its evidence.
    pub(super) advice_origins: BTreeSet<(usize, Option<usize>)>,
}

/// Where a floor planner placed a region that a circuit requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placed {
    /// The index of the region among the regions that the floor planner placed.
    pub(super) region: usize,
    /// The row of the region's offset zero.
    pub(super) origin: usize,
}

/// Returns where each region was placed, for the regions in `regions` that are
/// matched to exactly one of `placements`. `order` is the name of each region and
/// table in synthesis order, with the index of a region.
pub(super) fn placed<F>(
    regions: &[RegionFootprint<F>],
    order: &[(String, Option<usize>)],
    placements: &[RegionPlacement],
) -> Vec<Option<Placed>> {
    // Order is supporting evidence, not a way to disambiguate identical signatures.
    // In particular, tables must not shift the indices of later logical regions.
    let same_order = order.len() == placements.len()
        && order
            .iter()
            .zip(placements)
            .all(|((name, _), placed)| name == &placed.name);
    regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            let mut candidates = placements.iter().enumerate().filter_map(|(i, placed)| {
                let origin = translated_origin(region, placed)?;
                let anchored = !placed.advice_origins.is_empty();
                if anchored
                    && (placed.advice_origins.len() != 1
                        || !placed.advice_origins.contains(&(index, Some(origin))))
                {
                    return None;
                }
                Some((i, origin, anchored))
            });
            let (region, origin, anchored) = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            (anchored || (same_order && order[region].1 == Some(index)))
                .then_some(Placed { region, origin })
        })
        .collect()
}

/// Require one translation of the complete assignment and raw-selector signatures.
/// The earliest assigned row is not the origin when a region has leading holes.
fn translated_origin<F>(region: &RegionFootprint<F>, placed: &RegionPlacement) -> Option<usize> {
    if region.name != placed.name
        || region.cells.len() != placed.cells.len()
        || region.selectors.len() != placed.selectors.len()
    {
        return None;
    }
    let origin = if let Some(&(column, offset)) = region.cells.iter().next() {
        let &(physical_column, row) = placed.cells.iter().next()?;
        if column != physical_column {
            return None;
        }
        row.checked_sub(offset)?
    } else {
        let &(selector, offset) = region.selectors.iter().next()?;
        let &(physical_selector, row) = placed.selectors.iter().next()?;
        if selector != physical_selector {
            return None;
        }
        row.checked_sub(offset)?
    };
    let cells_match = region.cells.iter().all(|&(column, offset)| {
        origin
            .checked_add(offset)
            .is_some_and(|row| placed.cells.contains(&(column, row)))
    });
    let selectors_match = region.selectors.iter().all(|&(selector, offset)| {
        origin
            .checked_add(offset)
            .is_some_and(|row| placed.selectors.contains(&(selector, row)))
    });
    (cells_match && selectors_match).then_some(origin)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pasta_curves::Fp;

    use crate::plonk::ConstraintSystem;

    use super::*;

    fn at(region: usize, origin: usize) -> Option<Placed> {
        Some(Placed { region, origin })
    }

    #[test]
    fn placement_matching_preserves_holes_tables_and_raw_selectors() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let fixed = cs.fixed_column();
        let selector = cs.selector();
        let regions = vec![
            RegionFootprint::<Fp> {
                name: "fixed only".into(),
                cells: BTreeSet::from([(fixed.into(), 3)]),
                selectors: BTreeSet::new(),
                fixed: BTreeMap::new(),
                references: BTreeSet::new(),
            },
            RegionFootprint {
                name: "selector only".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::from([(selector.0, 4)]),
                fixed: BTreeMap::new(),
                references: BTreeSet::new(),
            },
        ];
        let order = vec![
            ("table".into(), None),
            ("fixed only".into(), Some(0)),
            ("selector only".into(), Some(1)),
        ];
        let mut placements = vec![
            RegionPlacement {
                name: "table".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "fixed only".into(),
                cells: BTreeSet::from([(fixed.into(), 13)]),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "selector only".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::from([(selector.0, 24)]),
                advice_origins: BTreeSet::new(),
            },
        ];
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![at(1, 10), at(2, 20)]
        );
        // No guessed pairing after an unrecorded physical region is inserted.
        placements.insert(
            0,
            RegionPlacement {
                name: "planner region".into(),
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
        );
        assert_eq!(placed(&regions, &order, &placements), vec![None, None]);
    }

    #[test]
    fn ambiguous_placement_is_unknown_until_advice_metadata_disambiguates_it() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let advice = cs.advice_column();
        let selector = cs.selector();
        let regions = (0..2)
            .map(|_| RegionFootprint::<Fp> {
                name: "repeated".into(),
                cells: BTreeSet::from([(advice.into(), 2)]),
                selectors: BTreeSet::from([(selector.0, 3)]),
                fixed: BTreeMap::new(),
                references: BTreeSet::new(),
            })
            .collect::<Vec<_>>();
        let order = vec![("repeated".into(), Some(0)), ("repeated".into(), Some(1))];
        let mut placements = [7, 12].map(|origin| RegionPlacement {
            name: "repeated".into(),
            cells: BTreeSet::from([(advice.into(), origin + 2)]),
            selectors: BTreeSet::from([(selector.0, origin + 3)]),
            advice_origins: BTreeSet::new(),
        });
        assert_eq!(placed(&regions, &order, &placements), vec![None, None]);
        for (index, placed) in placements.iter_mut().enumerate() {
            placed.advice_origins.insert((index, Some([7, 12][index])));
        }
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![at(0, 7), at(1, 12)]
        );
        // Even matching advice metadata cannot excuse a mismatched raw selector.
        placements[0].selectors = BTreeSet::from([(selector.0, 11)]);
        assert_eq!(placed(&regions, &order, &placements), vec![None, at(1, 12)]);
    }
}
