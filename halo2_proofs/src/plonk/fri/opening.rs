//! Batched FRI opening protocol with eight-way folds.
//!
//! The prover combines claims about multiple polynomial evaluations into one
//! composition polynomial. Each fold reduces a group of eight evaluations
//! to one. The prover sends the final polynomial in coefficient form.
//!
//! Each query authenticates one row from each input table. The verifier uses
//! those rows to compute one composition evaluation and reads the rest of
//! its group from each folding layer’s Merkle tree.

use super::{
    composition_at, eval_polynomial, fold_pair, hash_leaf, query_positions, BatchCommitment,
    CommittedBatch, Digest, Domain, Entropy, EvaluationClaim, Fp, FriParameters, Lde,
    MerkleOpening, MerkleTree, OpeningProof, Transcript,
};
use ff::Field;

#[path = "opening_encoding.rs"]
mod opening_encoding;

pub(super) const FOLD_LOG: u32 = 3;
pub(super) const ARITY: usize = 1 << FOLD_LOG;

#[derive(Clone, Debug)]
struct FoldOpening {
    root: Digest,
    // The committed row contains eight values. The proof carries the values
    // that the verifier cannot derive from the previous layer.
    opening: MerkleOpening,
}

#[derive(Clone, Debug)]
pub(super) struct Openings {
    tables: Vec<MerkleOpening>,
    layers: Vec<FoldOpening>,
}

impl Openings {
    /// The folding mask hides the composition layers. Only the input table
    /// openings carry salts.
    pub(super) fn salts_only_tables(&self) -> bool {
        self.tables.iter().all(MerkleOpening::is_salted)
            && self
                .layers
                .iter()
                .flat_map(|layer| &layer.opening.leaves)
                .all(|leaf| leaf.salt.is_none())
    }

    pub(super) fn payload_bytes(&self) -> usize {
        self.tables
            .iter()
            .map(MerkleOpening::payload_bytes)
            .sum::<usize>()
            + self
                .layers
                .iter()
                .map(|layer| layer.root.len() + layer.opening.payload_bytes())
                .sum::<usize>()
    }
}

pub(super) fn prove(
    lde: &Lde,
    batches: &[&CommittedBatch],
    composition: Vec<Fp>,
    transcript: Transcript,
    entropy: Entropy<'_>,
) -> Option<OpeningProof> {
    prove_with(lde, batches, composition, transcript, entropy, fold)
}

/// Run the opening with the given fold of each layer. A test passes its own
/// to commit a layer that is not the fold of the one before it.
fn prove_with(
    lde: &Lde,
    batches: &[&CommittedBatch],
    composition: Vec<Fp>,
    mut transcript: Transcript,
    mut entropy: Entropy<'_>,
    mut fold: impl FnMut(Domain, &[Fp], Fp) -> (Vec<Fp>, Domain),
) -> Option<OpeningProof> {
    let domain = lde.domain;
    let mut layer_domain = domain;
    let mut values = composition;
    let mut committed = Vec::with_capacity(lde.params.fold_rounds as usize);
    for _ in 0..lde.params.fold_rounds {
        let groups = values.len() / ARITY;
        let tree = MerkleTree::new(groups, &mut entropy, |hasher, index, salt| {
            hash_leaf(
                hasher,
                (0..ARITY).map(|slot| &values[index + slot * groups]),
                salt,
            )
        });
        transcript.absorb(&tree.root());
        let challenge = transcript.challenge(b"fold octet");
        let (folded, next_domain) = fold(layer_domain, &values, challenge);
        committed.push((values, tree));
        values = folded;
        layer_domain = next_domain;
    }
    let final_polynomial = layer_domain.interpolate(&values, lde.params.final_len());
    drop(values);
    let (query_nonce, indices) = transcript.prove_queries(lde.params, domain, &final_polynomial)?;
    let positions = query_positions(&indices, domain.len());
    let tables = batches
        .iter()
        .map(|batch| {
            batch.tree.open(&positions, |position| {
                let x = domain.point(position);
                batch
                    .coefficients()
                    .iter()
                    .map(|column| eval_polynomial(column, x))
                    .collect()
            })
        })
        .collect();
    let layers = committed
        .into_iter()
        .map(|(values, tree)| {
            let groups = values.len() / ARITY;
            let positions = query_positions(&indices, values.len());
            let group_positions = query_positions(&indices, groups);
            let opening = tree.open(&group_positions, |index| {
                (0..ARITY)
                    .map(|slot| index + slot * groups)
                    .filter(|position| positions.binary_search(position).is_err())
                    .map(|position| values[position])
                    .collect()
            });
            FoldOpening {
                root: tree.root(),
                opening,
            }
        })
        .collect();
    Some(OpeningProof {
        final_polynomial,
        query_nonce,
        openings: Openings { tables, layers },
    })
}

pub(super) fn verify(
    params: FriParameters,
    commitments: &[BatchCommitment],
    claims: &[&[EvaluationClaim]],
    proof: &OpeningProof,
    mut transcript: Transcript,
) -> bool {
    let openings = &proof.openings;
    if openings.tables.len() != commitments.len()
        || openings.layers.len() != params.fold_rounds as usize
    {
        return false;
    }
    let mut domain = params.domain();
    let mix = transcript.challenge(b"mix");
    let challenges: Vec<_> = openings
        .layers
        .iter()
        .map(|layer| {
            transcript.absorb(&layer.root);
            transcript.challenge(b"fold octet")
        })
        .collect();
    let Some(indices) = transcript.verify_queries(params, domain, proof) else {
        return false;
    };
    let mut positions = query_positions(&indices, domain.len());
    for (batch, opening) in commitments.iter().zip(&openings.tables) {
        if opening
            .leaves
            .iter()
            .any(|leaf| leaf.values.len() != batch.width)
            || !opening.verify(batch.root.0, domain.log_size, &positions)
        {
            return false;
        }
    }

    let mut values: Vec<_> = positions
        .iter()
        .enumerate()
        .map(|(leaf, &position)| {
            let row = openings
                .tables
                .iter()
                .flat_map(|table| table.leaves[leaf].values.iter().copied());
            composition_at(row, domain.point(position), claims, mix)
        })
        .collect();
    for (layer, challenge) in openings.layers.iter().zip(challenges) {
        let groups = domain.len() / ARITY;
        let group_positions = query_positions(&indices, groups);
        let mut known = vec![[None; ARITY]; group_positions.len()];
        for (&position, value) in positions.iter().zip(values) {
            let group = group_positions.binary_search(&(position % groups)).unwrap();
            known[group][position / groups] = Some(value);
        }
        let inverse_step = domain.omega.pow_vartime([groups as u64]).invert().unwrap();
        let mut known = known.into_iter();
        values = Vec::with_capacity(group_positions.len());
        if !layer.opening.verify_with(
            layer.root,
            domain.log_size - FOLD_LOG,
            &group_positions,
            |index, state, leaf| {
                let mut missing = leaf.values.iter().copied();
                let mut row = [Fp::ZERO; ARITY];
                for (value, expected) in row.iter_mut().zip(known.next().unwrap()) {
                    *value = match expected {
                        Some(value) => value,
                        None => missing.next()?,
                    };
                }
                if missing.next().is_some() {
                    return None;
                }
                let inverse_x = domain.point(index).invert().unwrap();
                values.push(fold_row(row, inverse_x, inverse_step, challenge));
                Some(hash_leaf(state, &row, leaf.salt.as_ref()))
            },
        ) {
            return false;
        }
        positions = group_positions;
        for _ in 0..FOLD_LOG {
            domain = domain.squared();
        }
    }
    positions.into_iter().zip(values).all(|(position, value)| {
        value == eval_polynomial(&proof.final_polynomial, domain.point(position))
    })
}

// With challenges b, b² and b⁴, three binary projections give
// sum_j b^j f_j(Y) for f(X) = sum_j X^j f_j(X^8).
fn fold(mut domain: Domain, values: &[Fp], mut challenge: Fp) -> (Vec<Fp>, Domain) {
    let mut folded = domain.fold(values, challenge);
    domain = domain.squared();
    for _ in 1..FOLD_LOG {
        challenge = challenge.square();
        folded = domain.fold(&folded, challenge);
        domain = domain.squared();
    }
    (folded, domain)
}

fn fold_row(
    mut row: [Fp; ARITY],
    mut inverse_x: Fp,
    mut inverse_step: Fp,
    mut challenge: Fp,
) -> Fp {
    for log in (0..FOLD_LOG).rev() {
        let half = 1 << log;
        let mut x = inverse_x;
        let (low, high) = row[..2 * half].split_at_mut(half);
        for (low, &high) in low.iter_mut().zip(high.iter()) {
            *low = fold_pair(*low, high, x, challenge);
            x *= inverse_step;
        }
        inverse_x = inverse_x.square();
        inverse_step = inverse_step.square();
        challenge = challenge.square();
    }
    row[0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plonk::fri::{
        open_batch, open_batch_salted, prove_openings, verify, verify_batch, verify_openings,
        CommittedPolynomial, OpeningRequest, PolynomialClaims, SALT_BYTES,
    };

    #[test]
    fn octet_fold_matches_coefficient_reduction() {
        let params = FriParameters::new(6, 2, 24).unwrap();
        let lde = Lde::new(params);
        let coefficients: Vec<_> = (1..=64).map(Fp::from).collect();
        let values = lde.evaluate(&coefficients);
        let challenge = Fp::from(27);
        let expected: Vec<_> = coefficients
            .as_chunks::<ARITY>()
            .0
            .iter()
            .map(|chunk| eval_polynomial(chunk, challenge))
            .collect();
        let (folded, end_domain) = fold(lde.domain, &values, challenge);
        assert_eq!(end_domain.interpolate(&folded, expected.len()), expected);
        let groups = folded.len();
        let step = lde
            .domain
            .omega
            .pow_vartime([groups as u64])
            .invert()
            .unwrap();
        for (i, &expected) in folded.iter().enumerate() {
            let row = core::array::from_fn(|slot| values[i + slot * groups]);
            let x = lde.domain.point(i);
            assert_eq!(
                fold_row(row, x.invert().unwrap(), step, challenge),
                expected
            );
        }
    }

    /// Commit under `wide`, which shares the evaluation domain of `params`,
    /// and open the claim with the composition that the verifier computes,
    /// whether or not it is a polynomial below the verifier's bound.
    fn cheating_prover_convinces(
        params: FriParameters,
        wide: FriParameters,
        coefficients: Vec<Fp>,
        claim: EvaluationClaim,
    ) -> bool {
        cheating_prover_convinces_with(params, wide, coefficients, claim, fold)
    }

    /// The same prover with its own fold of each layer.
    fn cheating_prover_convinces_with(
        params: FriParameters,
        wide: FriParameters,
        coefficients: Vec<Fp>,
        claim: EvaluationClaim,
        fold: impl FnMut(Domain, &[Fp], Fp) -> (Vec<Fp>, Domain),
    ) -> bool {
        let lde = Lde::new(params);
        let wide = Lde::new(wide);
        let evaluations = wide.evaluate(&coefficients);
        let batch = CommittedBatch::new(&wide, vec![coefficients], &mut None).unwrap();
        let claims = [claim];
        let statements = [claims.as_slice()];
        let mut transcript = Transcript::new(&[], params, &[batch.commitment()], &statements);
        let mix = transcript.challenge(b"mix");
        let composition = evaluations
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                composition_at(
                    [value].into_iter(),
                    lde.domain.point(index),
                    &statements,
                    mix,
                )
            })
            .collect();
        let proof = prove_with(&lde, &[&batch], composition, transcript, None, fold).unwrap();
        verify(params, batch.commitment().root, &claims, &proof)
    }

    /// Parameters with one, two and three folds. The last bound is not a
    /// power of two, as in the recovery profile.
    fn fold_profiles() -> [FriParameters; 4] {
        let folds = |fold_rounds, degree_log| FriParameters {
            fold_rounds,
            ..FriParameters::new(degree_log, 2, 24).unwrap()
        };
        let uneven = FriParameters {
            degree_bound: 3 << 9,
            ..folds(3, 11)
        };
        assert!(uneven.has_exact_degree_bound());
        [folds(1, 4), folds(2, 6), folds(3, 9), uneven]
    }

    #[test]
    fn rejects_an_opening_above_the_degree_bound() {
        for params in fold_profiles() {
            let bound = params.degree_bound() as u64;
            // The prover uses the same evaluation domain with a larger
            // degree bound.
            let wide = FriParameters {
                degree_bound: 2 * params.degree_bound,
                ..params
            };
            assert!(wide.has_exact_degree_bound());
            let accepts = |count| {
                let coefficients: Vec<_> = (1..=count).map(Fp::from).collect();
                let claim = EvaluationClaim {
                    point: Fp::ZERO,
                    value: coefficients[0],
                };
                cheating_prover_convinces(params, wide, coefficients, claim)
            };
            assert!(accepts(bound), "{params:?}");
            // One coefficient, one octet, one coefficient of the final
            // polynomial and a whole bound too many.
            let factor = params.folding_factor() as u64;
            for excess in [1, ARITY as u64, factor, bound] {
                assert!(!accepts(bound + excess), "{params:?} {excess}");
            }
        }
    }

    #[test]
    fn rejects_a_false_claim_under_each_number_of_folds() {
        for params in fold_profiles() {
            let coefficients: Vec<_> = (1..=params.degree_bound() as u64)
                .map(|i| Fp::from(i * i + 3))
                .collect();
            let point = Fp::from(3);
            let value = eval_polynomial(&coefficients, point);
            let convinces = |value| {
                let claim = EvaluationClaim { point, value };
                cheating_prover_convinces(params, params, coefficients.clone(), claim)
            };
            assert!(convinces(value), "{params:?}");
            assert!(!convinces(value + Fp::ONE), "{params:?}");
        }
    }

    /// A query follows its value through every layer, so a prover cannot
    /// commit a layer, or send a final polynomial, that is another word of
    /// the right degree.
    #[test]
    fn rejects_a_layer_that_is_not_the_fold_of_the_one_before() {
        for params in fold_profiles() {
            let coefficients: Vec<_> = (1..=params.degree_bound() as u64)
                .map(|i| Fp::from(i * i + 3))
                .collect();
            let point = Fp::from(3);
            let claim = EvaluationClaim {
                point,
                value: eval_polynomial(&coefficients, point),
            };
            for replaced in 0..params.fold_rounds {
                let mut round = 0;
                let other_fold = |domain: Domain, values: &[Fp], challenge| {
                    let (mut folded, next) = fold(domain, values, challenge);
                    if round == replaced {
                        // Below the bound that the folds leave at this layer.
                        let len = params.degree_bound() >> (FOLD_LOG * (round + 1));
                        let other: Vec<_> = (1..=len as u64).map(|i| Fp::from(7 * i + 1)).collect();
                        folded = (0..next.len())
                            .map(|index| eval_polynomial(&other, next.point(index)))
                            .collect();
                    }
                    round += 1;
                    (folded, next)
                };
                assert!(
                    !cheating_prover_convinces_with(
                        params,
                        params,
                        coefficients.clone(),
                        claim,
                        other_fold
                    ),
                    "{params:?} {replaced}"
                );
            }
        }
    }

    #[test]
    fn authenticates_each_additional_fold() {
        let params = FriParameters {
            fold_rounds: 3,
            ..FriParameters::new(9, 2, 24).unwrap()
        };
        assert_eq!(FriParameters::from_bytes(params.to_bytes()), Some(params));
        let coefficients = (1..=512).map(Fp::from).collect();
        let polynomial = CommittedPolynomial::new(params, coefficients).unwrap();
        let root = polynomial.commitment();
        let (claims, proof) = polynomial.open(&[Fp::ONE]).unwrap();

        assert_eq!(proof.openings.layers.len(), 3);
        assert_eq!(proof.final_polynomial.len(), 1);
        assert!(verify(params, root, &claims, &proof));
        for layer in 1..3 {
            let mut tampered = proof.clone();
            tampered.openings.layers[layer].root[0] ^= 1;
            assert!(!verify(params, root, &claims, &tampered));
        }
        let mut incomplete = proof;
        incomplete.openings.layers.pop();
        assert!(!verify(params, root, &claims, &incomplete));
    }

    #[test]
    fn exact_octet_bound_pins_terminal_length() {
        let params = FriParameters {
            degree_bound: 56,
            ..FriParameters::new(6, 2, 24).unwrap()
        };
        let coefficients: Vec<_> = (1..=56).map(Fp::from).collect();
        let polynomial = CommittedPolynomial::new(params, coefficients.clone()).unwrap();
        let (claims, mut proof) = polynomial.open(&[Fp::ONE]).unwrap();
        let root = polynomial.commitment();
        assert_eq!(proof.final_polynomial.len(), 7);
        assert!(verify(params, root, &claims, &proof));

        proof.final_polynomial.push(Fp::ZERO);
        assert!(!verify(params, root, &claims, &proof));
        let mut over_bound = coefficients;
        over_bound.push(Fp::ONE);
        assert!(CommittedPolynomial::new(params, over_bound).is_none());
    }

    #[test]
    fn authenticates_reconstructed_octets_and_checks_their_shape() {
        // More queries than input rows exercise merging many queries
        // into the same committed octet.
        let params = FriParameters::new(4, 2, 128).unwrap();
        let polynomial =
            CommittedPolynomial::new(params, (1..=16).map(Fp::from).collect()).unwrap();
        let root = polynomial.commitment();
        let (claims, mut proof) = polynomial.open(&[Fp::ZERO, Fp::ONE]).unwrap();
        assert!(verify(params, root, &claims, &proof));

        proof.openings.tables[0].leaves[0].values[0] += Fp::ONE;
        assert!(!verify(params, root, &claims, &proof));

        proof.openings.tables[0].leaves[0].values[0] -= Fp::ONE;
        proof.openings.layers[0].opening.leaves[0]
            .values
            .push(Fp::ZERO);
        assert!(!verify(params, root, &claims, &proof));
    }

    #[test]
    fn batches_distinct_polynomials_and_point_sets() {
        let params = FriParameters::new(3, 2, 8).unwrap();
        let first = CommittedPolynomial::new(params, vec![Fp::from(4), Fp::from(5)]).unwrap();
        let second = CommittedPolynomial::new(params, vec![Fp::from(8), Fp::from(2)]).unwrap();
        let requests = [
            OpeningRequest {
                polynomial: &first,
                points: &[Fp::ZERO, Fp::ONE],
            },
            OpeningRequest {
                polynomial: &second,
                points: &[Fp::from(2)],
            },
        ];

        let (claims, mut proof) = open_batch(&requests).unwrap();
        assert_eq!(claims[0][0].value, Fp::from(4));
        assert_eq!(claims[0][1].value, Fp::from(9));
        assert_eq!(claims[1][0].value, Fp::from(12));
        let statement = [
            PolynomialClaims {
                commitment: first.commitment(),
                evaluations: &claims[0],
            },
            PolynomialClaims {
                commitment: second.commitment(),
                evaluations: &claims[1],
            },
        ];
        assert!(verify_batch(params, &statement, &proof));
        assert!(!verify_batch(params, &[statement[1], statement[0]], &proof,));

        let wrong_value = [EvaluationClaim {
            point: claims[1][0].point,
            value: claims[1][0].value + Fp::ONE,
        }];
        let wrong_statement = [
            statement[0],
            PolynomialClaims {
                evaluations: &wrong_value,
                ..statement[1]
            },
        ];
        assert!(!verify_batch(params, &wrong_statement, &proof));

        proof.openings.tables.pop();
        assert!(!verify_batch(params, &statement, &proof));
    }

    #[test]
    fn packed_rows_authenticate_ordered_columns_and_salts() {
        // More queries than leaves ensures the opening reuses some leaves.
        let params = FriParameters::new(3, 2, 64).unwrap();
        let mut salt_count = 0_u64;
        let lde = Lde::new(params);
        let batch = CommittedBatch::new(
            &lde,
            vec![
                vec![Fp::from(4), Fp::from(5)],
                vec![Fp::from(8), Fp::from(5)],
            ],
            &mut Some(&mut |blocks| {
                for block in blocks.as_chunks_mut::<SALT_BYTES>().0 {
                    block[..8].copy_from_slice(&salt_count.to_le_bytes());
                    salt_count += 1;
                }
            }),
        )
        .unwrap();
        assert_eq!(salt_count as usize, params.domain().len());

        let single = CommittedPolynomial::new(params, vec![Fp::from(3)]).unwrap();
        let points: [&[Fp]; 3] = [&[Fp::ZERO, Fp::ONE], &[Fp::from(2)], &[Fp::ONE]];
        let (claims, mut proof) =
            prove_openings(&lde, &[&batch, &single.0], &points, &[], None).unwrap();
        assert_eq!(claims[0][1].value, Fp::from(9));
        assert_eq!(claims[1][0].value, Fp::from(18));
        assert_eq!(claims[2][0].value, Fp::from(3));
        let commitments = [batch.commitment(), single.0.commitment()];
        let claims: Vec<_> = claims.iter().map(Vec::as_slice).collect();
        assert_eq!(proof.openings.tables.len(), 2);
        assert!(verify_openings(params, &commitments, &claims, &[], &proof));

        proof.openings.tables[0].leaves[0].values.swap(0, 1);
        assert!(!verify_openings(params, &commitments, &claims, &[], &proof));
    }

    /// The opening of an input tree, or of the composition tree after them.
    fn pick(proof: &mut OpeningProof, tree: usize) -> &mut MerkleOpening {
        let openings = &mut proof.openings;
        if tree < openings.tables.len() {
            &mut openings.tables[tree]
        } else {
            &mut openings.layers[0].opening
        }
    }

    /// The transcript and the trees bind every part of an opening, so no
    /// single edit of a valid proof leaves it valid.
    #[test]
    fn rejects_every_single_edit_of_an_opening() {
        let params = FriParameters::new(4, 2, 12)
            .unwrap()
            .with_query_grinding(4)
            .unwrap();
        let lde = Lde::new(params);
        let column = |seed: u64| (1..=16).map(|i| Fp::from(seed * i * i + i)).collect();
        let mut salt = 0_u8;
        let mut salts = |output: &mut [u8]| {
            for byte in output {
                salt = salt.wrapping_mul(29).wrapping_add(3);
                *byte = salt;
            }
        };
        let mut entropy: Entropy<'_> = Some(&mut salts);
        let pair = CommittedBatch::new(&lde, vec![column(1), column(2)], &mut entropy).unwrap();
        let single = CommittedBatch::new(&lde, vec![column(3)], &mut entropy).unwrap();
        let points: [&[Fp]; 3] = [&[Fp::ZERO, Fp::ONE], &[Fp::from(2)], &[Fp::ONE]];
        let (claims, proof) =
            prove_openings(&lde, &[&pair, &single], &points, b"context", None).unwrap();
        let commitments = [pair.commitment(), single.commitment()];
        let claims: Vec<_> = claims.iter().map(Vec::as_slice).collect();
        let accepts = |proof: &OpeningProof| {
            verify_openings(params, &commitments, &claims, b"context", proof)
        };
        assert!(accepts(&proof));
        assert!(proof.salts_only_tables());

        let mut edits = 0;
        let mut rejects = |edit: &dyn Fn(&mut OpeningProof)| {
            let mut edited = proof.clone();
            edit(&mut edited);
            assert!(!accepts(&edited), "edit {edits}");
            edits += 1;
        };
        let other = [0x5a; blake3::OUT_LEN];
        for i in 0..proof.final_polynomial.len() {
            rejects(&|proof| proof.final_polynomial[i] += Fp::ONE);
        }
        rejects(&|proof| {
            proof.final_polynomial.pop();
        });
        rejects(&|proof| proof.final_polynomial.push(Fp::ZERO));
        rejects(&|proof| proof.query_nonce = None);
        rejects(&|proof| proof.query_nonce = proof.query_nonce.map(|nonce| nonce ^ 1));
        rejects(&|proof| proof.openings.layers[0].root = other);
        rejects(&|proof| {
            proof.openings.tables.pop();
        });
        rejects(&|proof| proof.openings.tables.swap(0, 1));

        // The two input trees, then the tree of the composition.
        let trees = proof.openings.tables.len() + 1;
        for tree in 0..trees {
            let opening = pick(&mut proof.clone(), tree).clone();
            for (leaf, opened) in opening.leaves.iter().enumerate() {
                for value in 0..opened.values.len() {
                    rejects(&|proof| pick(proof, tree).leaves[leaf].values[value] += Fp::ONE);
                }
                rejects(&|proof| pick(proof, tree).leaves[leaf].values.push(Fp::ZERO));
                rejects(&|proof| {
                    pick(proof, tree).leaves[leaf].values.pop();
                });
                // A salt that changes, appears or goes away.
                rejects(&|proof| {
                    let salt = &mut pick(proof, tree).leaves[leaf].salt;
                    *salt = match *salt {
                        Some(_) => None,
                        None => Some(other),
                    };
                });
                if opened.salt.is_some() {
                    rejects(&|proof| pick(proof, tree).leaves[leaf].salt = Some(other));
                }
            }
            for sibling in 0..opening.siblings.len() {
                rejects(&|proof| pick(proof, tree).siblings[sibling] = other);
            }
            rejects(&|proof| {
                pick(proof, tree).siblings.pop();
            });
            rejects(&|proof| pick(proof, tree).siblings.push(other));
            rejects(&|proof| {
                pick(proof, tree).leaves.pop();
            });
            rejects(&|proof| pick(proof, tree).leaves.swap(0, 1));
        }
        assert!(edits > 200, "{edits}");
    }

    #[test]
    fn binds_an_opening_to_its_context() {
        let params = FriParameters::new(3, 2, 8).unwrap();
        let lde = Lde::new(params);
        let polynomial = CommittedPolynomial::new(params, vec![Fp::from(4), Fp::from(5)]).unwrap();
        let points: [&[Fp]; 1] = [&[Fp::ONE]];
        let (claims, proof) =
            prove_openings(&lde, &[&polynomial.0], &points, b"statement", None).unwrap();
        let commitments = [polynomial.0.commitment()];
        let claims = [claims[0].as_slice()];
        let accepts =
            |context: &[u8]| verify_openings(params, &commitments, &claims, context, &proof);
        assert!(accepts(b"statement"));

        // Neither another statement nor the standalone transcript accepts it.
        assert!(!accepts(b"another statement"));
        assert!(!verify(params, polynomial.commitment(), claims[0], &proof));
    }

    #[test]
    fn verifies_salted_input_and_composition_leaves() {
        let params = FriParameters::new(3, 2, 8).unwrap();
        let coefficients = vec![Fp::from(4), Fp::from(5)];
        let salted =
            CommittedPolynomial::new_salted(params, coefficients.clone(), || [7; 64]).unwrap();
        let plain = CommittedPolynomial::new(params, coefficients).unwrap();
        assert_ne!(salted.commitment(), plain.commitment());
        let (claims, mut proof) = open_batch_salted(
            &[OpeningRequest {
                polynomial: &salted,
                points: &[Fp::ONE],
            }],
            || [11; 64],
        )
        .unwrap();
        assert!(verify(params, salted.commitment(), &claims[0], &proof));

        assert!(proof.openings.tables[0].is_salted());
        assert!(proof.openings.layers[0].opening.is_salted());
        assert!(!proof.salts_only_tables());
        proof.openings.layers[0].opening.leaves[0].salt = None;
        assert!(!verify(params, salted.commitment(), &claims[0], &proof));
    }

    #[test]
    fn checks_openings_at_the_minimum_degree_bound() {
        // One octet is the least bound that the fold can test. A lower bound
        // would pass every polynomial with up to eight coefficients.
        assert!(FriParameters::new(2, 2, 1).is_none());
        assert!(FriParameters::new(3, 0, 1).is_none());
        let params = FriParameters::new(3, 1, 1).unwrap();
        let coefficients = vec![Fp::from(2), Fp::from(3)];
        let committed = CommittedPolynomial::new(params, coefficients.clone()).unwrap();
        let (claims, mut proof) = committed.open(&[Fp::ONE]).unwrap();
        assert_eq!(claims[0].value, Fp::from(5));
        assert!(verify(params, committed.commitment(), &claims, &proof));

        proof.openings.tables[0].siblings.pop().unwrap();
        assert!(!verify(params, committed.commitment(), &claims, &proof));
        assert!(committed.open(&[params.domain().point(0)]).is_none());

        // The fold then leaves a single coefficient. It still rejects a
        // false value and a ninth coefficient.
        let params = FriParameters::new(3, 1, 64).unwrap();
        assert!(cheating_prover_convinces(
            params,
            params,
            coefficients.clone(),
            claims[0]
        ));
        let false_claim = EvaluationClaim {
            point: Fp::ONE,
            value: Fp::from(6),
        };
        assert!(!cheating_prover_convinces(
            params,
            params,
            coefficients,
            false_claim
        ));
        let wide = FriParameters {
            degree_bound: 16,
            ..params
        };
        let coefficients: Vec<_> = (1..=9).map(Fp::from).collect();
        let claim = EvaluationClaim {
            point: Fp::ZERO,
            value: coefficients[0],
        };
        assert!(!cheating_prover_convinces(
            params,
            wide,
            coefficients,
            claim
        ));
    }
}
