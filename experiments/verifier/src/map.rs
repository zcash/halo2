//! The place of each value in the bytes of a proof of the clear profile.
//!
//! The order is the order of `Proof::to_bytes` (`proof/codec.rs`), of
//! `Lift::verify` and `Opening::verify_core` (`pcs/deferred.rs`), of
//! `reduce_forest` (`pcs/gkr.rs`) and of `closed::run` (`pcs/beep/closed.rs`).

use std::fmt;

use halo2_proofs::plonk::bitz::recursion_api::KeyLayout;

/// The phase of the verifier core that reads a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// The root and the binding values of the commitment.
    Commitment,
    /// The batch of the Pallas equations.
    PallasBatch,
    /// The product sumcheck of the Pallas relation.
    PallasGates,
    /// The Pallas bit sumcheck and the values after it.
    PallasBits,
    /// The binary gate sumcheck.
    BinaryGates,
    /// The sumcheck of the product rows over GF(2^128).
    GfRows,
    /// The GKR proof of the exponent rows over GF(2^128).
    GfExp,
    /// The GKR proof of the Keccak permutations.
    Keccak,
    /// The fold sums of the lift.
    Lift,
    /// The product trees of the lift.
    Gkr,
    /// The ring switch.
    RingSwitch,
    /// The BEEP opening.
    Beep,
    /// A length in front of a stream.
    Frame,
}

/// A run of proof bytes with one meaning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub name: String,
    pub part: Part,
    pub start: usize,
    pub len: usize,
}

/// A key that the map and the circuit do not cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    /// The product sumcheck has the factored form.
    Factored,
    /// The key has lookups.
    Lookups,
    /// The key has no binary gate proof.
    NoBinary,
    /// The profile has no split (`defer`).
    NoSplit,
    /// The profile lacks one of `noweights`, `gkrcoef`, `cap`, `hints`, or
    /// it has no step transcript (`rtx` or `sha3t`).
    NotRecursionProfile,
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Factored => "the factored product sumcheck is not covered",
            Self::Lookups => "lookups are not covered",
            Self::NoBinary => "the inner statement has no binary gate proof",
            Self::NoSplit => "the inner profile has no core and settle split",
            Self::NotRecursionProfile => "the inner profile is not the recursion profile",
        })
    }
}

impl std::error::Error for MapError {}

/// The logarithm of the length of a sumcheck over `len` terms (`arity`).
pub fn arity(len: usize) -> usize {
    len.next_power_of_two().ilog2() as usize
}

/// The grid of the lift: rows and columns, as logarithms.
pub fn lift_grid(layout: &KeyLayout) -> (usize, usize) {
    layout
        .sparse
        .as_ref()
        .map_or((layout.rows_log, layout.columns_log), |lift| {
            (lift.rows_log, lift.columns_log)
        })
}

/// The number of bits of a fold sum of the lift that can be set. A sum
/// is at most the sum of one digit of 86 bits for each row of the lift
/// grid (`Lift::verify`), so it is below `2^(86 + rows_log)`.
pub fn fold_sum_bits(layout: &KeyLayout) -> usize {
    (86 + lift_grid(layout).0).min(128)
}

/// The bytes of a work nonce of the opening exchange.
pub fn exchange_nonce_bytes(layout: &KeyLayout) -> usize {
    if layout.compact_work {
        2
    } else {
        8
    }
}

/// Check that the circuit covers the key.
pub fn check(layout: &KeyLayout) -> Result<(), MapError> {
    let beep = &layout.beep;
    if layout.factored {
        Err(MapError::Factored)
    } else if layout.lookups != 0 {
        Err(MapError::Lookups)
    } else if !layout.binary {
        Err(MapError::NoBinary)
    } else if !layout.defers {
        Err(MapError::NoSplit)
    } else if !(beep.no_weights
        && beep.gkr_coefficients
        && beep.cap_log.is_some()
        && (beep.chained_transcript || beep.sha3_transcript)
        && beep.hint_openings)
    {
        Err(MapError::NotRecursionProfile)
    } else {
        Ok(())
    }
}

/// The lengths of the two streams of the opening: the product reduction
/// and the ring switch with BEEP.
pub fn stream_lengths(layout: &KeyLayout) -> Result<[usize; 2], MapError> {
    let map = proof_map(layout)?;
    let find = |name: &str| {
        map.iter()
            .position(|segment| segment.name == name)
            .expect("the map has both stream lengths")
    };
    let (first, second) = (find("reduction length"), find("opening length"));
    let end = map.last().map_or(0, |segment| segment.start + segment.len);
    Ok([
        map[second].start - map[first].start - 4,
        end - map[second].start - 4,
    ])
}

/// The map of a proof of the key.
pub fn proof_map(layout: &KeyLayout) -> Result<Vec<Segment>, MapError> {
    check(layout)?;
    let mut map: Vec<Segment> = Vec::new();
    let mut add = |name: String, part: Part, len: usize| {
        let start = map.last().map_or(0, |segment| segment.start + segment.len);
        map.push(Segment {
            name,
            part,
            start,
            len,
        });
    };
    let nonce = exchange_nonce_bytes(layout);
    add("root".into(), Part::Commitment, 32);
    add("binding values".into(), Part::Commitment, 32);
    add("batch nonce".into(), Part::PallasBatch, 8);
    add("pallas linear".into(), Part::PallasGates, 32);
    add(
        "pallas product rounds".into(),
        Part::PallasGates,
        72 * arity(layout.products),
    );
    add("pallas product values".into(), Part::PallasGates, 64);
    add("pallas combine nonce".into(), Part::PallasGates, 8);
    add(
        "pallas bit rounds".into(),
        Part::PallasBits,
        72 * layout.bit_log,
    );
    if layout.defers_pallas {
        add("pallas claimed values".into(), Part::PallasBits, 64);
    }
    add("witness evaluation".into(), Part::PallasBits, 32);
    add("binary batch nonce".into(), Part::BinaryGates, 8);
    add("binary linear".into(), Part::BinaryGates, 16);
    add(
        "binary product rounds".into(),
        Part::BinaryGates,
        40 * arity(layout.gate_products),
    );
    add("binary product values".into(), Part::BinaryGates, 32);
    add("binary combine nonce".into(), Part::BinaryGates, 8);
    add("gate constant".into(), Part::BinaryGates, 16);
    if layout.gf_rows {
        // The product-row sumcheck (`GfRowsProof::write`).
        add("rows batch nonce".into(), Part::GfRows, 8);
        add("rows linear".into(), Part::GfRows, 16);
        add(
            "rows rounds".into(),
            Part::GfRows,
            40 * arity(layout.gf_row_count),
        );
        add("rows product values".into(), Part::GfRows, 32);
        add("rows combine nonce".into(), Part::GfRows, 8);
    }
    if layout.gf_exp_count > 0 {
        // The GKR of the exponent rows (`GfExpProof::write`): 7 layers of
        // product trees. Layer `d` has `n + d` rounds of two coefficients
        // and a nonce, then two values and a nonce.
        let rows = arity(layout.gf_exp_count);
        add("exps batch nonce".into(), Part::GfExp, 8);
        add("exps root".into(), Part::GfExp, 16);
        for depth in 0..crate::exps::TREE {
            add(
                format!("exps layer {depth}"),
                Part::GfExp,
                40 * (rows + depth) + 40,
            );
        }
        add("exps combine nonce".into(), Part::GfExp, 8);
    }
    if layout.keccak_count > 0 {
        // The Keccak proof (`proof_bytes` in `proof/keccak.rs`). A work
        // nonce has 2 bytes. A layer has `nu` rounds of 2 coefficients, 9
        // rounds of 3 coefficients and 5 values, each with a nonce.
        let nu = arity(layout.keccak_count);
        add("keccak point nonce".into(), Part::Keccak, 2);
        add("keccak output claim".into(), Part::Keccak, 16);
        for round in (0..24).rev() {
            add(
                format!("keccak layer {round}"),
                Part::Keccak,
                34 * nu + 9 * 50 + 82,
            );
        }
        add("keccak combine nonce".into(), Part::Keccak, 2);
    }

    // The product reduction (T2).
    let (rows_log, columns_log) = lift_grid(layout);
    add("reduction length".into(), Part::Frame, 4);
    add("fold sums".into(), Part::Lift, (3 * 16) << columns_log);
    add("lift point nonce".into(), Part::Lift, nonce);
    for depth in 0..rows_log {
        let rounds = columns_log + 2 + depth;
        add(
            format!("gkr layer {depth} rounds"),
            Part::Gkr,
            rounds * (32 + nonce),
        );
        add(format!("gkr layer {depth} end"), Part::Gkr, 32 + nonce);
    }

    // The ring switch (T3).
    add("opening length".into(), Part::Frame, 4);
    add(
        "bit sumcheck rounds".into(),
        Part::RingSwitch,
        (layout.rows_log + layout.columns_log) * (32 + nonce),
    );
    add("bit weight".into(), Part::RingSwitch, 16);
    add("packed evaluation".into(), Part::RingSwitch, 16);
    add("slices".into(), Part::RingSwitch, 128 * 16);
    add("slice batch nonce".into(), Part::RingSwitch, nonce);

    // BEEP (T4).
    let beep = &layout.beep;
    add("beep batch nonce".into(), Part::Beep, 8);
    let last = beep.levels.len() - 1;
    for (index, level) in beep.levels.iter().enumerate() {
        for (fold, &samples) in level.fold_samples.iter().enumerate() {
            add(
                format!("beep level {index} fold {fold}"),
                Part::Beep,
                32 * samples + 32 + 8 + 8,
            );
        }
        let lanes = 1usize << level.lanes_log;
        let cap_log = beep.cap_log.unwrap_or(0).min(level.positions_log);
        if index == last {
            add("beep last message".into(), Part::Beep, 16 << beep.final_log);
            add(format!("beep level {index} query nonce"), Part::Beep, 8);
            add(
                format!("beep level {index} rows"),
                Part::Beep,
                level.queries * (lanes - 1) * 16,
            );
        } else {
            add(format!("beep level {} root", index + 1), Part::Beep, 32);
            add(
                format!("beep level {} pin claims", index + 1),
                Part::Beep,
                16 * beep.levels[index + 1].binding_samples,
            );
            add(format!("beep level {index} query nonce"), Part::Beep, 8);
            add(
                format!("beep level {index} rows"),
                Part::Beep,
                level.queries * lanes * 16,
            );
        }
        if cap_log > 0 {
            add(format!("beep level {index} cap"), Part::Beep, 32 << cap_log);
        }
        add(
            format!("beep level {index} paths"),
            Part::Beep,
            32 * level.queries * (level.positions_log - cap_log),
        );
        if index != last {
            add(format!("beep level {index} batch nonce"), Part::Beep, 8);
        }
    }
    Ok(map)
}
