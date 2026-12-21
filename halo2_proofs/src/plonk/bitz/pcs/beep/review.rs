//! EXPERIMENT (review of the query bounds with a third level): the error
//! of each round of the opening, from the numbers of `Policy::security`.
//!
//! The round errors are the ones that the code comments and `PIOP.md`
//! name (BEEP, Theorem 4.6), in bits, with the proof of work of the round
//! added:
//!
//! - samples out of the domain of a fold: `(|F| L)^3 e / (b + 1)^2`, with
//!   `e = (2^log / |F|)^samples`;
//! - fold challenge: `(b + 1 + 2 L) / |F|`, with `fold_work`;
//! - batching challenge: `L / |F|`, with `batch_work`;
//! - binding samples of a new level: `L^2 e / 2`;
//! - queries: the chance that all distinct positions are in one agreement
//!   set, with `query_work`.
//!
//! The test prints the rounds and three numbers: the worst round, the
//! query stages together, and the sum of all rounds (a union bound).

use super::{Policy, Prep, FIELD_BITS};

/// The rounds of a policy: a label and the error in bits, with its work.
fn rounds(policy: &Policy) -> Vec<(String, f64)> {
    let log2 = |x: usize| (x as f64).log2();
    let field = FIELD_BITS as f64;
    let mut rounds = Vec::new();
    let mut log = policy.packed_log;
    let first = policy.security(&policy.params(0, log), 0);
    rounds.push((
        "first binding samples".into(),
        (first.binding_samples(log) * (FIELD_BITS - log)) as f64 - 2.0 * log2(first.list) + 1.0,
    ));
    rounds.push((
        "first batch".into(),
        field - log2(first.list) + first.batch_work as f64,
    ));
    for (level, geometry) in policy.levels().iter().enumerate() {
        let security = policy.security(&policy.params(level, log), level);
        for fold in 0..geometry.lanes_log {
            log -= 1;
            let samples = security.fold_samples(log);
            rounds.push((
                format!("level {level} fold {fold} samples ({samples})"),
                (samples * (FIELD_BITS - log)) as f64 - 3.0 * (field + log2(security.list))
                    + 2.0 * log2(security.bad_positions + 1),
            ));
            rounds.push((
                format!("level {level} fold {fold} fold challenge"),
                field - log2(security.bad_positions + 1 + 2 * security.list)
                    + security.fold_work as f64,
            ));
            rounds.push((
                format!("level {level} fold {fold} batch"),
                field - log2(security.list) + security.batch_work as f64,
            ));
        }
        let agreement = security.positions - security.bad_positions;
        let queries: f64 = (0..security.queries)
            .map(|i| -((agreement - i) as f64 / (security.positions - i) as f64).log2())
            .sum();
        let next = (level + 1 < policy.level_count)
            .then(|| policy.security(&policy.params(level + 1, log), level + 1));
        if let Some(next) = &next {
            let samples = next.binding_samples(log);
            rounds.push((
                format!("level {} binding samples ({samples})", level + 1),
                (samples * (FIELD_BITS - log)) as f64 - 2.0 * log2(next.list) + 1.0,
            ));
        }
        rounds.push((
            format!("level {level} queries ({})", security.queries),
            queries + policy.query_work as f64,
        ));
        if let Some(next) = &next {
            rounds.push((
                format!("level {} batch", level + 1),
                field - log2(next.list) + next.batch_work as f64,
            ));
        }
    }
    rounds
}

/// The bits of the sum of the errors of some rounds.
fn union(rounds: &[(String, f64)], keep: impl Fn(&str) -> bool) -> f64 {
    let sum: f64 = rounds
        .iter()
        .filter(|(label, _)| keep(label))
        .map(|(_, bits)| 2f64.powf(100.0 - bits))
        .sum();
    100.0 - sum.log2()
}

fn summary(name: &str, policy: &Policy) -> (usize, f64, f64, f64) {
    let rounds = rounds(policy);
    for (label, bits) in &rounds {
        println!("REVIEW {name}: {label}: {bits:.3} bits");
    }
    let worst = rounds
        .iter()
        .map(|(_, bits)| *bits)
        .fold(f64::INFINITY, f64::min);
    let queries = union(&rounds, |label| label.contains("queries"));
    let all = union(&rounds, |_| true);
    println!(
        "REVIEW {name}: rounds={} worst={worst:.3} query_stages={queries:.3} all_rounds={all:.3} views={}",
        rounds.len(),
        policy.view_count()
    );
    (rounds.len(), worst, queries, all)
}

fn third(fold: u8, slack: u8) -> Prep {
    Prep {
        third: Some((fold, 8)),
        third_slack_log: Some(slack),
        ..Prep::default()
    }
}

/// The profile `beep-mask-pallas-compact:6-8~14-14+third=3/8~14` at a
/// message of `2^18` words, with 18 bits of query work.
#[test]
fn review_round_errors_of_three_levels() {
    let request = Policy::compact_request(18, [6, 8], 18, 3, 170_000, Some([14, 14]));
    let policy = request.build(third(3, 14)).unwrap();
    let mut log = policy.packed_log;
    let mut numbers = Vec::new();
    for (level, geometry) in policy.levels().iter().enumerate() {
        let security = policy.security(&policy.params(level, log), level);
        log -= geometry.lanes_log;
        numbers.push((
            security.positions,
            security.positions - security.bad_positions,
            security.list,
            security.queries,
            security.fold_work,
            security.batch_work,
        ));
    }
    // The numbers of the reviewer's own model (`beep_bounds.py`).
    assert_eq!(
        numbers,
        [
            (1 << 20, 131_136, 6748, 38, 20, 13),
            (1 << 19, 32_800, 6148, 28, 19, 13),
            (1 << 16, 4100, 2562, 28, 17, 12),
        ]
    );
    let (count, worst, queries, all) = summary("6-8~14-14+third=3/8~14 at 2^18", &policy);
    assert_eq!(count, 39);
    // Each round has 128 bits or more with its proof of work.
    assert!(worst >= 128.0 && worst < 128.1, "{worst}");
    // The three query stages together have 128 bits or more.
    assert!(queries > 128.8 && queries < 128.9, "{queries}");
    // The sum of all rounds does not: about 123.8 bits.
    assert!(all > 123.8 && all < 123.85, "{all}");

    // The other third level of the report: `third=4/8~14`.
    let wide = request.build(third(4, 14)).unwrap();
    let (count, worst, queries, all) = summary("6-8~14-14+third=4/8~14 at 2^18", &wide);
    assert_eq!(count, 42);
    assert!(worst >= 128.0 && queries >= 128.0);
    assert!(all > 123.65 && all < 123.7, "{all}");

    // The form of upstream with two levels, at the size of upstream's
    // test: the sum of all rounds is about 124.2 bits there too.
    let two = Policy::compact_request(15, [6, 8], 18, 3, 30_000, Some([14, 10]))
        .build(Prep::default())
        .unwrap();
    let (count, worst, queries, all) = summary("6-8~14-10 at 2^15 (upstream)", &two);
    assert_eq!(count, 27);
    assert!(worst >= 128.0 && queries >= 128.0);
    assert!(all > 124.2 && all < 124.25, "{all}");
}
