//! Matches the regions that a circuit requests to the regions that a floor planner
//! placed.
//!
//! A match requires one complete translated assignment and selector signature,
//! supported by advice cell metadata, by the recorded order of regions and tables,
//! or by the namespaces that the region was requested in, where no other region
//! of that signature was requested in them.
//! A region with identical unanchored signatures to choose from, and an empty
//! region, are deliberately left unidentified. A region whose cells and selectors
//! no placed region has, under any name, is absent: a floor planner places each
//! region as it was requested.

use std::collections::BTreeSet;

use crate::{
    circuit::footprint::RegionFootprint,
    plonk::{Any, Column},
};

/// Physical events before selector compression, including regions used for tables.
pub(super) struct RegionPlacement {
    pub(super) name: String,
    /// The names of the namespaces that were open when the region was entered,
    /// outermost first.
    pub(super) namespaces: Vec<String>,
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

/// What a floor planner made of a region that a circuit requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    /// The region is matched to exactly one placed region.
    Placed(Placed),
    /// The region assigns no cell and enables no selector, or the placed regions
    /// that have its signature cannot be told apart, by their namespaces either.
    Unidentified,
    /// The region assigns a cell or enables a selector, and no placed region has
    /// its cells and its selectors. The name of a region is not part of what a
    /// floor planner places, and a circuit may name a region by a value.
    Absent,
}

impl Placement {
    /// Returns where the region was placed, if it is matched to a placed region.
    pub(super) fn placed(self) -> Option<Placed> {
        match self {
            Placement::Placed(placed) => Some(placed),
            Placement::Unidentified | Placement::Absent => None,
        }
    }
}

/// Returns what the floor planner made of each region in `regions`. `order` is the
/// name of each region and table in synthesis order, with the index of a region.
pub(super) fn placed<F>(
    regions: &[RegionFootprint<F>],
    order: &[(String, Option<usize>)],
    placements: &[RegionPlacement],
) -> Vec<Placement> {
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
            if region.cells.is_empty() && region.selectors.is_empty() {
                return Placement::Unidentified;
            }
            // The placed regions that have the cells and the selectors of this one,
            // and that the advice assignments of no other region were placed in.
            let shaped = || {
                placements.iter().enumerate().filter_map(|(i, placed)| {
                    let origin = translated_origin(region, placed)?;
                    let anchored = !placed.advice_origins.is_empty();
                    if anchored
                        && (placed.advice_origins.len() != 1
                            || !placed.advice_origins.contains(&(index, Some(origin))))
                    {
                        return None;
                    }
                    Some((i, origin, anchored))
                })
            };
            let candidates = shaped()
                .filter(|&(i, ..)| placements[i].name == region.name)
                .collect::<Vec<_>>();
            if candidates.is_empty() {
                return if shaped().next().is_some() {
                    Placement::Unidentified
                } else {
                    Placement::Absent
                };
            }
            if let [(placed, origin, anchored)] = candidates[..] {
                if anchored || (same_order && order[placed].1 == Some(index)) {
                    return Placement::Placed(Placed {
                        region: placed,
                        origin,
                    });
                }
            }
            // The namespaces that a region was requested in identify it where it is
            // the one region of its signature that was requested in them, and one
            // placed region of that signature was entered in them.
            let alone = regions
                .iter()
                .filter(|other| {
                    other.namespaces == region.namespaces
                        && other.name == region.name
                        && other.cells == region.cells
                        && other.selectors == region.selectors
                })
                .count()
                == 1;
            let mut within = candidates
                .iter()
                .filter(|&&(i, ..)| placements[i].namespaces == region.namespaces);
            match (alone, within.next(), within.next()) {
                (true, Some(&(placed, origin, _)), None) => Placement::Placed(Placed {
                    region: placed,
                    origin,
                }),
                _ => Placement::Unidentified,
            }
        })
        .collect()
}

/// Require one translation of the complete assignment and raw-selector signatures.
/// The earliest assigned row is not the origin when a region has leading holes.
fn translated_origin<F>(region: &RegionFootprint<F>, placed: &RegionPlacement) -> Option<usize> {
    if region.cells.len() != placed.cells.len() || region.selectors.len() != placed.selectors.len()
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

    fn at(region: usize, origin: usize) -> Placement {
        Placement::Placed(Placed { region, origin })
    }

    #[test]
    fn placement_matching_preserves_holes_tables_and_raw_selectors() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let fixed = cs.fixed_column();
        let selector = cs.selector();
        let regions = vec![
            RegionFootprint::<Fp> {
                name: "fixed only".into(),
                namespaces: vec![],
                cells: BTreeSet::from([(fixed.into(), 3)]),
                selectors: BTreeSet::new(),
                fixed: BTreeMap::new(),
                references: BTreeSet::new(),
            },
            RegionFootprint {
                name: "selector only".into(),
                namespaces: vec![],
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
                namespaces: vec![],
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "fixed only".into(),
                namespaces: vec![],
                cells: BTreeSet::from([(fixed.into(), 13)]),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
            RegionPlacement {
                name: "selector only".into(),
                namespaces: vec![],
                cells: BTreeSet::new(),
                selectors: BTreeSet::from([(selector.0, 24)]),
                advice_origins: BTreeSet::new(),
            },
        ];
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![at(1, 10), at(2, 20)]
        );
        // The order of the regions is no evidence once an unrecorded physical region
        // is inserted. Each region is the one of its name, and is identified by it.
        placements.insert(
            0,
            RegionPlacement {
                name: "planner region".into(),
                namespaces: vec![],
                cells: BTreeSet::new(),
                selectors: BTreeSet::new(),
                advice_origins: BTreeSet::new(),
            },
        );
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![at(2, 10), at(3, 20)]
        );
    }

    #[test]
    fn ambiguous_placement_is_unknown_until_advice_metadata_disambiguates_it() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let advice = cs.advice_column();
        let selector = cs.selector();
        let regions = (0..2)
            .map(|_| RegionFootprint::<Fp> {
                name: "repeated".into(),
                namespaces: vec![],
                cells: BTreeSet::from([(advice.into(), 2)]),
                selectors: BTreeSet::from([(selector.0, 3)]),
                fixed: BTreeMap::new(),
                references: BTreeSet::new(),
            })
            .collect::<Vec<_>>();
        let order = vec![("repeated".into(), Some(0)), ("repeated".into(), Some(1))];
        let mut placements = [7, 12].map(|origin| RegionPlacement {
            name: "repeated".into(),
            namespaces: vec![],
            cells: BTreeSet::from([(advice.into(), origin + 2)]),
            selectors: BTreeSet::from([(selector.0, origin + 3)]),
            advice_origins: BTreeSet::new(),
        });
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![Placement::Unidentified; 2]
        );
        for (index, placed) in placements.iter_mut().enumerate() {
            placed.advice_origins.insert((index, Some([7, 12][index])));
        }
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![at(0, 7), at(1, 12)]
        );
        // Even matching advice metadata cannot excuse a mismatched raw selector.
        placements[0].selectors = BTreeSet::from([(selector.0, 11)]);
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![Placement::Absent, at(1, 12)]
        );
    }

    #[test]
    fn namespaces_identify_regions_of_one_signature() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let fixed = cs.fixed_column();
        let region = |namespace: &str| RegionFootprint::<Fp> {
            name: "repeated".into(),
            namespaces: vec!["outer".into(), namespace.into()],
            cells: BTreeSet::from([(fixed.into(), 0)]),
            selectors: BTreeSet::new(),
            fixed: BTreeMap::new(),
            references: BTreeSet::new(),
        };
        let placement = |namespace: &str, row| RegionPlacement {
            name: "repeated".into(),
            namespaces: vec!["outer".into(), namespace.into()],
            cells: BTreeSet::from([(fixed.into(), row)]),
            selectors: BTreeSet::new(),
            advice_origins: BTreeSet::new(),
        };
        let order = vec![("repeated".into(), Some(0)), ("repeated".into(), Some(1))];
        // A floor planner may place the regions in any order.
        assert_eq!(
            placed(
                &[region("first"), region("second")],
                &order,
                &[placement("second", 4), placement("first", 9)],
            ),
            vec![at(1, 9), at(0, 4)]
        );
        // Regions of one signature that were requested in the same namespaces, or
        // placed in them, are not told apart.
        assert_eq!(
            placed(
                &[region("first"), region("first")],
                &order,
                &[placement("first", 4), placement("first", 9)],
            ),
            vec![Placement::Unidentified; 2]
        );
        assert_eq!(
            placed(
                &[region("first"), region("second")],
                &order,
                &[placement("first", 4), placement("first", 9)],
            ),
            vec![Placement::Unidentified; 2]
        );
    }

    #[test]
    fn a_region_that_assigns_nothing_and_enables_nothing_is_unidentified() {
        let regions = vec![RegionFootprint::<Fp> {
            name: "empty".into(),
            namespaces: vec![],
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            fixed: BTreeMap::new(),
            references: BTreeSet::new(),
        }];
        let order = vec![("empty".into(), Some(0))];
        let placements = [RegionPlacement {
            name: "empty".into(),
            namespaces: vec![],
            cells: BTreeSet::new(),
            selectors: BTreeSet::new(),
            advice_origins: BTreeSet::new(),
        }];
        assert_eq!(
            placed(&regions, &order, &placements),
            vec![Placement::Unidentified]
        );
        assert_eq!(placed(&regions, &order, &[]), vec![Placement::Unidentified]);
    }
}
