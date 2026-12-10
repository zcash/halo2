//! Synthetic linear-function rank checks for the BEEP opening schedule.
//! The executable has no witness, transcript hashing, commitment or prover.

#[allow(dead_code)]
#[path = "../../src/plonk/bitz/binary_field.rs"]
mod binary_field;

use binary_field::{dot, equality_table, interpolate, ProductSum, F128 as F};
use std::collections::BTreeSet;

#[cfg(not(any(recovery_counts, full_geometry)))]
const DATA_WORDS: usize = 544;
#[cfg(recovery_counts)]
const DATA_WORDS: usize = 2300;
#[cfg(full_geometry)]
const DATA_WORDS: usize = 33427;
#[cfg(not(any(recovery_counts, full_geometry)))]
const INITIAL_LOG: usize = 10;
#[cfg(recovery_counts)]
const INITIAL_LOG: usize = 12;
#[cfg(full_geometry)]
const INITIAL_LOG: usize = 16;
#[cfg(not(any(recovery_counts, full_geometry)))]
const FOLDS: [usize; 2] = [3, 3];
#[cfg(any(recovery_counts, full_geometry))]
const FOLDS: [usize; 2] = [4, 4];
#[cfg(not(any(recovery_counts, full_geometry)))]
const QUERIES: [usize; 2] = [6, 5];
#[cfg(all(any(recovery_counts, full_geometry), not(wide_switch)))]
const QUERIES: [usize; 2] = [39, 34];
#[cfg(all(full_geometry, wide_switch))]
const QUERIES: [usize; 2] = [39, 30];
#[cfg(not(any(recovery_counts, full_geometry)))]
const DEEP_SAMPLES: [[usize; 4]; 2] = [[3; 4]; 2];
#[cfg(any(recovery_counts, full_geometry))]
const DEEP_SAMPLES: [[usize; 4]; 2] = [[6, 6, 6, 5], [5; 4]];
#[cfg(not(any(recovery_counts, full_geometry)))]
const INV_RATE_LOGS: [usize; 2] = [3, 4];
#[cfg(all(any(recovery_counts, full_geometry), not(wide_switch)))]
const INV_RATE_LOGS: [usize; 2] = [6, 7];
#[cfg(all(full_geometry, wide_switch))]
const INV_RATE_LOGS: [usize; 2] = [6, 8];
const BINDING_SAMPLES: usize = 2;
#[cfg(not(any(recovery_counts, full_geometry)))]
const MAX_MASKS: usize = 192;
#[cfg(recovery_counts)]
const MAX_MASKS: usize = 1536;
#[cfg(full_geometry)]
const MAX_MASKS: usize = 2048;

struct Coins(u64);

impl Coins {
    fn word(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        n ^ (n >> 31)
    }

    fn field(&mut self) -> F {
        F::from_bits((u128::from(self.word()) << 64) | u128::from(self.word()))
    }
}

/// The same normalized subspace basis as Hinoki's commitment evaluator.
struct Basis {
    normalizers: Vec<F>,
    inverses: Vec<F>,
}

impl Basis {
    fn new(log: usize) -> Self {
        let mut normalizers = Vec::with_capacity(log);
        for i in 0..log {
            let mut value = F::from_bits(1 << i);
            for &norm in &normalizers {
                value *= value + norm;
            }
            normalizers.push(value);
        }
        let inverses = normalizers.iter().map(|v| v.inverse()).collect();
        Self {
            normalizers,
            inverses,
        }
    }

    fn at(&self, log: usize, mut point: F) -> Vec<F> {
        let mut values = Vec::with_capacity(1 << log);
        values.push(F::ONE);
        for i in 0..log {
            let normalized = point * self.inverses[i];
            for j in 0..values.len() {
                values.push(values[j] * normalized);
            }
            point *= point + self.normalizers[i];
        }
        values
    }

    // The masked binding and the first DEEP round use one evaluation
    // point in each lane, with separate z^lane scaling.
    fn interleaved(&self, log: usize, lanes_log: usize, z: F) -> Vec<F> {
        let point = (0..lanes_log).fold(z, |v, _| v * v);
        let powers: Vec<_> = std::iter::successors(Some(F::ONE), |&v| Some(v * z))
            .take(1 << lanes_log)
            .collect();
        self.at(log - lanes_log, point)
            .into_iter()
            .flat_map(|w| powers.iter().map(move |&p| w * p))
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
enum Design {
    DensePartners,
    PrefixOnly,
    SpreadSlots,
    ThreePerGroup,
    SparseMixer,
    LaneAwareMixer,
    Toeplitz,
    IndependentMixing,
}

impl Design {
    fn build(self, masks: usize, rng: &mut Coins) -> Layout {
        let n = 1 << INITIAL_LOG;
        let mut layout = Layout {
            message_log: INITIAL_LOG,
            data: Vec::new(),
            masks: Vec::new(),
        };
        if matches!(self, Self::DensePartners) {
            // Use the next tier to preserve the same logical input.
            layout.message_log += 1;
            let capacity = n;
            layout.data = (capacity - DATA_WORDS..capacity).map(|i| 2 * i).collect();
            for i in 0..capacity {
                layout.add_mask(2 * i + 1);
            }
            for i in 0..capacity - DATA_WORDS {
                layout.add_mask(2 * i);
            }
            return layout;
        }
        if matches!(self, Self::ThreePerGroup) {
            let groups = DATA_WORDS.div_ceil(3);
            let prefix = n - 4 * groups;
            for i in 0..prefix {
                layout.add_mask(i);
            }
            for group in 0..groups {
                let base = prefix + 4 * group;
                let anchor = base + 3;
                let data_len = (DATA_WORDS - 3 * group).min(3);
                let mut column = vec![(anchor, F::ONE)];
                for i in 0..data_len {
                    layout.data.push(base + i);
                    column.push((base + i, rng.field()));
                }
                layout.masks.push(column);
            }
            return layout;
        }
        if matches!(self, Self::SpreadSlots) {
            let mut occupied = vec![false; n];
            for i in 0..masks {
                let index = i * n / masks;
                layout.add_mask(index);
                occupied[index] = true;
            }
            layout.data = (0..n)
                .rev()
                .filter(|&i| !occupied[i])
                .take(DATA_WORDS)
                .collect();
            layout.data.reverse();
            return layout;
        }
        layout.data = (n - DATA_WORDS..n).collect();
        assert!(masks <= n - DATA_WORDS);
        if matches!(self, Self::SparseMixer | Self::LaneAwareMixer) {
            for anchor in 0..masks {
                layout.add_mask(anchor);
            }
            if matches!(self, Self::LaneAwareMixer) {
                let lanes = 1 << FOLDS.iter().sum::<usize>();
                for lane in 0..lanes {
                    // Boolean fold challenges select this lane in every
                    // group. Give each selected word its own pad and exclude
                    // the anchors that would also be selected by that fold.
                    let mut available: Vec<_> =
                        (0..masks).filter(|anchor| anchor % lanes != lane).collect();
                    let start = n - DATA_WORDS;
                    let first = start + (lane + lanes - start % lanes) % lanes;
                    for (i, index) in (first..n).step_by(lanes).enumerate() {
                        let j = i + rng.word() as usize % (available.len() - i);
                        available.swap(i, j);
                        let scale = loop {
                            let scale = rng.field();
                            if scale != F::ZERO {
                                break scale;
                            }
                        };
                        layout.masks[available[i]].push((index, scale));
                    }
                }
                return layout;
            }
            let mut coordinates = layout.data.clone();
            for i in (1..coordinates.len()).rev() {
                let j = rng.word() as usize % (i + 1);
                coordinates.swap(i, j);
            }
            for (i, index) in coordinates.into_iter().enumerate() {
                layout.masks[i % masks].push((index, rng.field()));
            }
            return layout;
        }
        let diagonals: Vec<_> = if matches!(self, Self::Toeplitz) {
            (0..DATA_WORDS + masks - 1).map(|_| rng.field()).collect()
        } else {
            Vec::new()
        };
        for mask in 0..masks {
            let mut column = vec![(mask, F::ONE)];
            if matches!(self, Self::Toeplitz | Self::IndependentMixing) {
                for (i, &index) in layout.data.iter().enumerate() {
                    let coefficient = if matches!(self, Self::Toeplitz) {
                        diagonals[DATA_WORDS - 1 - i + mask]
                    } else {
                        rng.field()
                    };
                    column.push((index, coefficient));
                }
            }
            layout.masks.push(column);
        }
        layout
    }
}

/// Encode logical inputs at `data`, with a small number of systematic
/// random coefficients. Each mask column begins at its own reserved slot.
struct Layout {
    message_log: usize,
    data: Vec<usize>,
    masks: Vec<Vec<(usize, F)>>,
}

impl Layout {
    fn add_mask(&mut self, slot: usize) {
        self.masks.push(vec![(slot, F::ONE)]);
    }

    fn opening_weights(&self, logical: &[F]) -> Vec<F> {
        let mut physical = vec![F::ZERO; 1 << self.message_log];
        for (&position, &weight) in self.data.iter().zip(logical) {
            physical[position] = weight;
        }
        for column in &self.masks {
            let correction = restrict(&physical, column);
            physical[column[0].0] += correction;
        }
        assert!(self
            .masks
            .iter()
            .all(|col| restrict(&physical, col) == F::ZERO));
        physical
    }

    fn check_encoding(&self, logical: &[F], weights: &[F]) {
        let mut coins = Coins(0x5482);
        let data: Vec<_> = self.data.iter().map(|_| coins.field()).collect();
        let mut message = vec![F::ZERO; 1 << self.message_log];
        for (&position, &word) in self.data.iter().zip(&data) {
            message[position] = word;
        }
        for column in &self.masks {
            let pad = coins.field();
            for &(position, scale) in column {
                message[position] += scale * pad;
            }
        }
        assert_eq!(dot(&data, logical), dot(&message, weights));
    }
}

fn restrict(row: &[F], coordinates: &[(usize, F)]) -> F {
    if let [(i, scale)] = coordinates {
        return row[*i] * *scale;
    }
    let mut sum = ProductSum::default();
    for &(index, scale) in coordinates {
        sum.add(row[index], scale);
    }
    sum.sum()
}

struct RowSpace {
    rows: Vec<Option<Vec<F>>>,
    rank: usize,
}

impl RowSpace {
    fn new(columns: usize) -> Self {
        Self {
            rows: vec![None; columns],
            rank: 0,
        }
    }

    fn add(&mut self, mut row: Vec<F>) {
        for i in 0..row.len() {
            let entry = row[i];
            if entry == F::ZERO {
                continue;
            }
            if let Some(base) = &self.rows[i] {
                for (value, &coefficient) in row[i + 1..].iter_mut().zip(&base[i + 1..]) {
                    *value += entry * coefficient;
                }
                row[i] = F::ZERO;
            } else {
                let scale = entry.inverse();
                for value in &mut row[i..] {
                    *value *= scale;
                }
                self.rows[i] = Some(row);
                self.rank += 1;
                break;
            }
        }
    }
}

#[cfg(not(full_geometry))]
struct Hiding<'a> {
    layout: &'a Layout,
    random: RowSpace,
    joint: RowSpace,
    target_rank: usize,
    first_gap: Option<&'static str>,
}

#[cfg(not(full_geometry))]
impl<'a> Hiding<'a> {
    fn new(layout: &'a Layout, q: &[F]) -> Self {
        let masks = layout.masks.len();
        let random = RowSpace::new(masks);
        let mut joint = RowSpace::new(masks + q.len());
        let mut target = vec![F::ZERO; masks];
        target.extend_from_slice(q);
        joint.add(target);
        let target_rank = joint.rank;
        Self {
            layout,
            random,
            joint,
            target_rank,
            first_gap: None,
        }
    }

    fn view(&mut self, label: &'static str, row: &[F], fold: &[F]) {
        let physical: Vec<_> = row
            .iter()
            .flat_map(|&a| fold.iter().map(move |&b| a * b))
            .collect();
        assert_eq!(physical.len(), 1 << self.layout.message_log);
        let mut restricted: Vec<_> = self
            .layout
            .masks
            .iter()
            .map(|col| restrict(&physical, col))
            .collect();
        self.random.add(restricted.clone());
        restricted.extend(self.layout.data.iter().map(|&i| physical[i]));
        self.joint.add(restricted);
        if self.gap() > 0 && self.first_gap.is_none() {
            self.first_gap = Some(label);
        }
    }

    fn gap(&self) -> usize {
        self.joint.rank - self.target_rank - self.random.rank
    }

    fn rank(&self) -> usize {
        self.random.rank
    }
}

/// At full length, eliminate the mask projection only. Replay each dependency
/// on the data coordinates to check whether it reveals anything beyond q.
#[cfg(full_geometry)]
struct Hiding<'a> {
    layout: &'a Layout,
    pivots: Vec<Option<(usize, Vec<F>)>>,
    observations: Vec<Observation>,
    leaked: RowSpace,
    target_rank: usize,
    mask_rank: usize,
    first_gap: Option<&'static str>,
}

#[cfg(full_geometry)]
struct Observation {
    row: Vec<F>,
    fold: Vec<F>,
    elimination: Vec<(usize, F)>,
    inverse: F,
}

#[cfg(full_geometry)]
impl<'a> Hiding<'a> {
    fn new(layout: &'a Layout, q: &[F]) -> Self {
        let mut leaked = RowSpace::new(q.len());
        leaked.add(q.to_vec());
        let target_rank = leaked.rank;
        Self {
            layout,
            pivots: vec![None; layout.masks.len()],
            observations: Vec::new(),
            leaked,
            target_rank,
            mask_rank: 0,
            first_gap: None,
        }
    }

    fn view(&mut self, label: &'static str, row: &[F], fold: &[F]) {
        let physical: Vec<_> = row
            .iter()
            .flat_map(|&a| fold.iter().map(move |&b| a * b))
            .collect();
        assert_eq!(physical.len(), 1 << self.layout.message_log);
        let mut projected: Vec<_> = self
            .layout
            .masks
            .iter()
            .map(|col| restrict(&physical, col))
            .collect();
        let at = self.observations.len();
        let mut observation = Observation {
            row: row.to_vec(),
            fold: fold.to_vec(),
            elimination: Vec::new(),
            inverse: F::ONE,
        };
        for i in 0..projected.len() {
            let entry = projected[i];
            if entry == F::ZERO {
                continue;
            }
            if let Some((prior, basis)) = &self.pivots[i] {
                for (value, &coefficient) in projected[i + 1..].iter_mut().zip(&basis[i + 1..]) {
                    *value += entry * coefficient;
                }
                projected[i] = F::ZERO;
                observation.elimination.push((*prior, entry));
            } else {
                observation.inverse = entry.inverse();
                for value in &mut projected[i..] {
                    *value *= observation.inverse;
                }
                self.pivots[i] = Some((at, projected));
                self.mask_rank += 1;
                self.observations.push(observation);
                return;
            }
        }
        self.observations.push(observation);
        self.check_dependency();
        if self.gap() != 0 && self.first_gap.is_none() {
            self.first_gap = Some(label);
        }
    }

    fn check_dependency(&mut self) {
        // Each pivot was normalized after adding prior normalized pivots.
        // Expand the resulting zero row back into the original observations.
        let mut factors = vec![F::ZERO; self.observations.len()];
        *factors.last_mut().unwrap() = F::ONE;
        let mut residual = vec![F::ZERO; self.layout.data.len()];
        for index in (0..factors.len()).rev() {
            let observation = &self.observations[index];
            let factor = factors[index] * observation.inverse;
            if factor == F::ZERO {
                continue;
            }
            for &(prior, coefficient) in &observation.elimination {
                factors[prior] += factor * coefficient;
            }
            let scaled: Vec<_> = observation
                .fold
                .iter()
                .map(|&value| value * factor)
                .collect();
            let log = scaled.len().trailing_zeros();
            let mask = scaled.len() - 1;
            for (value, &slot) in residual.iter_mut().zip(&self.layout.data) {
                *value += observation.row[slot >> log] * scaled[slot & mask];
            }
        }
        self.leaked.add(residual);
    }

    fn gap(&self) -> usize {
        self.leaked.rank - self.target_rank
    }

    fn rank(&self) -> usize {
        self.mask_rank
    }
}

fn mix_weights(weights: &mut [F], rows: &[Vec<F>], coins: &mut Coins) {
    let scale = coins.field();
    for weight in weights.iter_mut() {
        *weight *= scale;
    }
    for row in rows {
        let coefficient = coins.field();
        for (weight, &value) in weights.iter_mut().zip(row) {
            *weight += coefficient * value;
        }
    }
}

fn evaluate(
    layout: &Layout,
    logical: &[F],
    coins: &mut Coins,
    forced_folds: &[(usize, F)],
) -> (usize, usize, &'static str) {
    let mut disclosure = Hiding::new(layout, logical);
    let mut weights = layout.opening_weights(logical);
    layout.check_encoding(logical, &weights);
    let basis = Basis::new(layout.message_log);
    let mut log = layout.message_log;
    let mut folded = Vec::new();
    let mut fold = vec![F::ONE];
    let pins: Vec<_> = (0..BINDING_SAMPLES)
        .map(|_| basis.interleaved(log, FOLDS[0], coins.field()))
        .collect();
    for row in &pins {
        disclosure.view("initial binding", row, &fold);
    }
    mix_weights(&mut weights, &pins, coins);

    for (level, width_log) in FOLDS.into_iter().enumerate() {
        let level_log = log;
        let level_fold = fold.clone();
        for round in 0..width_log {
            let evaders: Vec<_> = (0..DEEP_SAMPLES[level][round])
                .map(|_| {
                    let point = coins.field();
                    if folded.is_empty() {
                        basis.interleaved(log - 1, width_log - 1, point)
                    } else {
                        basis.at(log - 1, point)
                    }
                })
                .collect();
            for row in &evaders {
                for half in 0..2 {
                    let mut halves = vec![F::ZERO; 1 << log];
                    for (i, &w) in row.iter().enumerate() {
                        halves[2 * i + half] = w;
                    }
                    disclosure.view("DEEP evaluations", &halves, &fold);
                }
            }
            let mut constant = vec![F::ZERO; 1 << log];
            let mut quadratic = vec![F::ZERO; 1 << log];
            for i in 0..weights.len() / 2 {
                constant[2 * i] = weights[2 * i];
                let delta = weights[2 * i] + weights[2 * i + 1];
                quadratic[2 * i] = delta;
                quadratic[2 * i + 1] = delta;
            }
            disclosure.view("sumcheck coefficients", &constant, &fold);
            disclosure.view("sumcheck coefficients", &quadratic, &fold);
            let sample = coins.field();
            let at = forced_folds
                .iter()
                .find_map(|&(index, at)| (folded.len() == index).then_some(at))
                .unwrap_or(sample);
            folded.push(at);
            fold = equality_table(&folded);
            for i in 0..weights.len() / 2 {
                weights[i] = interpolate(weights[2 * i], weights[2 * i + 1], at);
            }
            weights.truncate(weights.len() / 2);
            mix_weights(&mut weights, &evaders, coins);
            log -= 1;
        }

        let pins: Vec<_> = if level == 0 {
            let pins: Vec<_> = (0..BINDING_SAMPLES)
                .map(|_| basis.at(log, coins.field()))
                .collect();
            for row in &pins {
                disclosure.view("folded commitment binding", row, &fold);
            }
            pins
        } else {
            for i in 0..1 << log {
                let mut selector = vec![F::ZERO; 1 << log];
                selector[i] = F::ONE;
                disclosure.view("terminal message", &selector, &fold);
            }
            Vec::new()
        };
        let rows = 1 << (level_log - width_log + INV_RATE_LOGS[level]);
        let mut positions = BTreeSet::new();
        while positions.len() < QUERIES[level] {
            positions.insert(coins.word() as usize % rows);
        }
        let mut folded_queries = Vec::with_capacity(QUERIES[level]);
        let omitted = (level != 0).then(|| {
            let width = 1 << width_log;
            (0..width)
                .find(|&lane| {
                    fold[lane * level_fold.len()..(lane + 1) * level_fold.len()]
                        .iter()
                        .any(|&value| value != F::ZERO)
                })
                .unwrap()
        });
        for position in positions {
            let row = basis.at(log, F::from_bits(position as u128));
            for lane in 0..1 << width_log {
                if Some(lane) == omitted {
                    continue;
                }
                let mut lane_fold = vec![F::ZERO; (1 << width_log) * level_fold.len()];
                let start = lane * level_fold.len();
                lane_fold[start..start + level_fold.len()].copy_from_slice(&level_fold);
                disclosure.view("queried rows", &row, &lane_fold);
            }
            folded_queries.push(row);
        }
        if level == 0 {
            let mut rows = pins;
            rows.append(&mut folded_queries);
            mix_weights(&mut weights, &rows, coins);
        }
    }
    #[cfg(full_geometry)]
    assert_eq!(
        disclosure.observations.len(),
        if cfg!(wide_switch) { 1436 } else { 1496 },
    );
    (
        disclosure.rank(),
        disclosure.gap(),
        disclosure.first_gap.unwrap_or("none"),
    )
}

fn logical_weights(shape: &str, coins: &mut Coins) -> Vec<F> {
    match shape {
        "dense" => (0..DATA_WORDS).map(|_| coins.field()).collect(),
        "sparse" => (0..DATA_WORDS)
            .map(|i| if i < 5 { coins.field() } else { F::ZERO })
            .collect(),
        "adjacent" => (0..DATA_WORDS)
            .map(|i| {
                if i == 255 || i == 256 {
                    F::ONE
                } else {
                    F::ZERO
                }
            })
            .collect(),
        "single" => (0..DATA_WORDS)
            .map(|i| if i == 0 { F::ONE } else { F::ZERO })
            .collect(),
        "equality" => {
            let point: Vec<_> = (0..15).map(|_| coins.field()).collect();
            let mut weights = equality_table(&point);
            weights.truncate(DATA_WORDS);
            weights.resize_with(DATA_WORDS, || coins.field());
            weights
        }
        "zero" => vec![F::ZERO; DATA_WORDS],
        _ => unreachable!(),
    }
}

fn main() {
    println!("design,seed,weights,edge,words,masks,mask_rank,uncovered_rank,first_gap");
    #[cfg(full_geometry)]
    run_full_geometry();
    #[cfg(recovery_counts)]
    run_recovery_counts();
    #[cfg(not(any(recovery_counts, full_geometry)))]
    run_toy_counts();
}

#[cfg(not(any(recovery_counts, full_geometry)))]
fn run_toy_counts() {
    let tests = [
        (Design::DensePartners, MAX_MASKS),
        (Design::PrefixOnly, MAX_MASKS),
        (Design::SpreadSlots, MAX_MASKS),
        (Design::ThreePerGroup, MAX_MASKS),
        (Design::SparseMixer, MAX_MASKS),
        (Design::Toeplitz, 96),
        (Design::Toeplitz, 144),
        (Design::Toeplitz, MAX_MASKS),
        (Design::IndependentMixing, MAX_MASKS),
    ];
    for (design, masks) in tests {
        for seed in 1..=4 {
            let mut mask_coins = Coins(seed as u64 * 0xf21 + 0x5532);
            let layout = design.build(masks, &mut mask_coins);
            for shape in ["dense", "sparse", "adjacent", "single", "zero"] {
                let logical = logical_weights(shape, &mut Coins(0x18cf + seed));
                let (mask_rank, uncovered, first) =
                    evaluate(&layout, &logical, &mut Coins(0x123b + seed * 0x831), &[]);
                println!(
                    "{design:?},{seed},{shape},none,{},{},{mask_rank},{uncovered},{first}",
                    1 << layout.message_log,
                    layout.masks.len()
                );
                if matches!(design, Design::DensePartners | Design::IndependentMixing) {
                    assert_eq!(uncovered, 0, "{design:?} {shape}");
                }
                if matches!(design, Design::PrefixOnly) {
                    assert!(uncovered > 0, "prefix-only negative control");
                }
            }
        }
    }
    // Deterministic exceptional folds are useful diagnostics for the
    // compact candidates, including the values excluded by dense masking.
    for design in [
        Design::DensePartners,
        Design::ThreePerGroup,
        Design::Toeplitz,
        Design::IndependentMixing,
    ] {
        let layout = design.build(MAX_MASKS, &mut Coins(0x36bd));
        let logical = logical_weights("sparse", &mut Coins(0x18cf));
        for (label, index, challenge) in [
            ("first-zero", 0, F::ZERO),
            ("first-one", 0, F::ONE),
            ("second-zero", 1, F::ZERO),
        ] {
            let (mask_rank, uncovered, first) =
                evaluate(&layout, &logical, &mut Coins(0x123b), &[(index, challenge)]);
            println!(
                "{design:?},0,sparse,{label},{},{},{mask_rank},{uncovered},{first}",
                1 << layout.message_log,
                layout.masks.len()
            );
        }
    }
}

#[cfg(recovery_counts)]
fn run_recovery_counts() {
    for design in [
        Design::PrefixOnly,
        Design::ThreePerGroup,
        Design::Toeplitz,
        Design::SparseMixer,
    ] {
        let layout = design.build(MAX_MASKS, &mut Coins(0x1212_834b));
        for shape in ["dense", "single"] {
            let logical = logical_weights(shape, &mut Coins(0xacdd));
            let (rank, gap, first) = evaluate(&layout, &logical, &mut Coins(0x876e), &[]);
            println!(
                "{design:?},1,{shape},none,{},{},{rank},{gap},{first}",
                1 << layout.message_log,
                layout.masks.len()
            );
        }
    }
}

#[cfg(full_geometry)]
fn run_full_geometry() {
    for (design, masks) in [
        (Design::SparseMixer, MAX_MASKS),
        (Design::SparseMixer, 1536),
        (Design::LaneAwareMixer, MAX_MASKS),
        (Design::LaneAwareMixer, 1536),
    ] {
        for (seed, shape) in [
            (1, "dense"),
            (2, "single"),
            (3, "adjacent"),
            (4, "equality"),
        ] {
            let layout = design.build(masks, &mut Coins(0xa8f1 + masks as u64 + seed));
            let logical = logical_weights(shape, &mut Coins(0xabc + seed));
            let (rank, gap, first) = evaluate(&layout, &logical, &mut Coins(0x876e + seed), &[]);
            println!(
                "{design:?},{seed},{shape},none,{},{masks},{rank},{gap},{first}",
                1 << layout.message_log,
            );
        }
    }
    let logical = logical_weights("equality", &mut Coins(0xabc + 4));
    let all_one: Vec<_> = (0..FOLDS.iter().sum())
        .map(|round| (round, F::ONE))
        .collect();
    let first_one: Vec<_> = (0..FOLDS.iter().sum())
        .map(|round| (round, if round == 0 { F::ONE } else { F::ZERO }))
        .collect();
    for design in [Design::SparseMixer, Design::LaneAwareMixer] {
        let layout = design.build(MAX_MASKS, &mut Coins(0xa8f1 + MAX_MASKS as u64 + 4));
        for (edge, forced) in [
            ("first-zero", &[(0, F::ZERO)][..]),
            ("all-one", all_one.as_slice()),
            ("first-one-rest-zero", first_one.as_slice()),
        ] {
            let (rank, gap, first) = evaluate(&layout, &logical, &mut Coins(0x876e + 4), forced);
            println!(
                "{design:?},4,equality,{edge},{},{MAX_MASKS},{rank},{gap},{first}",
                1 << layout.message_log,
            );
        }
    }
}
