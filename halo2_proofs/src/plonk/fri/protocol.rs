//! Field-only PLONK prover and verifier with FRI commitments.
//!
//! Use a trusted, synthesized fixture to obtain the verifier's circuit data.
//! The verifier takes that data and the public inputs, independently of the
//! prover's assignments. The opening layer reveals sampled values and this
//! module is for synthetic witnesses.

use core::ops::Range;
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::OnceLock,
};

use blake3::Hasher;
use chacha20::ChaCha20Rng;
use ff::{BatchInvert, Field, FromUniformBytes, PrimeField, WithSmallOrderMulGroup};
#[cfg(feature = "multicore")]
use maybe_rayon::prelude::*;
use pasta_curves::pallas::Base as Fp;
use rand::rngs::SysRng;
use rand_core::{Rng, SeedableRng, TryRng};

use crate::{
    arithmetic::{eval_polynomial, parallelize},
    dev::MockProver,
    plonk::Any,
    poly::{new_evaluator, Ast, EvaluationDomain, ExtendedLagrangeCoeff, Polynomial, Rotation},
};

use crate::plonk::fri::constraints::{
    ConstraintValue, Constraints, Degree, Expression, Reader, Sink, FIELD_BYTES,
};

use crate::plonk::fri::{
    draw_entropy, hash_xof, prove_openings, verify_openings, BatchCommitment, CommittedBatch,
    Entropy, EvaluationClaim, FriParameters, Lde, OpeningProof,
};

#[path = "proof_encoding.rs"]
mod proof_encoding;

/// Verifier data for a synthesized fixture.
#[derive(Debug)]
pub struct ReferenceKey {
    params: FriParameters,
    lookup_argument: LookupArgument,
    column_mask_len: usize,
    quotient_mask_len: usize,
    cs: Constraints,
    degree: usize,
    layout: Layout,
    domain: EvaluationDomain<Fp>,
    rows: usize,
    active_rows: usize,
    fixed: Vec<Vec<Fp>>,
    sigma: Vec<Vec<Fp>>,
    rotations: Vec<i32>,
    used_rotations: Option<Vec<Vec<i32>>>,
    binding: [u8; 64],
    permutation_mapping: Vec<Vec<(usize, usize)>>,
    static_coefficients: OnceLock<Vec<Vec<Fp>>>,
    quotient_limits: QuotientLimits,
    quotient_workspace: QuotientWorkspaces,
}

/// A PLONK proof with openings for advice, argument, and quotient polynomials.
#[derive(Clone, Debug)]
pub struct ReferenceProof {
    commitments: [Option<BatchCommitment>; 4],
    evaluations: Vec<Vec<EvaluationClaim>>,
    opening: OpeningProof,
}

impl ReferenceProof {
    /// Proof payload excluding framing and evaluation points derived by the
    /// verifier.
    pub fn payload_bytes(&self) -> usize {
        32 * self.commitments.iter().flatten().count()
            + 32 * self.evaluations.iter().map(Vec::len).sum::<usize>()
            + self.opening.payload_bytes()
    }
}

/// The lookup argument used by the FRI prover and verifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookupArgument {
    /// Permute input and table rows and check the permutation products.
    Permutation,
    /// Commit to multiplicities and check a logarithmic derivative sum.
    LogDerivative,
}

#[derive(Debug)]
struct Layout {
    fixed: Range<usize>,
    instances: Range<usize>,
    sigma: Range<usize>,
    boundary: Range<usize>,
    advice: Range<usize>,
    lookup_counts: Range<usize>,
    lookup_inputs: Range<usize>,
    lookup_tables: Range<usize>,
    copy_products: Range<usize>,
    lookup_products: Range<usize>,
}

impl Layout {
    fn new(cs: &Constraints, degree: usize, lookup_argument: LookupArgument) -> Self {
        let mut start = 0;
        let mut take = |count| {
            let range = start..start + count;
            start = range.end;
            range
        };
        let (counts, permuted) = match lookup_argument {
            LookupArgument::Permutation => (0, cs.lookups.len()),
            LookupArgument::LogDerivative => (cs.lookups.len(), 0),
        };
        Self {
            fixed: take(cs.num_fixed_columns),
            instances: take(cs.num_instance_columns),
            sigma: take(cs.copy_columns.len()),
            boundary: take(3), // First, last and active row indicators.
            advice: take(cs.num_advice_columns),
            lookup_counts: take(counts),
            lookup_inputs: take(permuted),
            lookup_tables: take(permuted),
            copy_products: take(cs.copy_columns.len().div_ceil(degree - 2)),
            lookup_products: take(cs.lookups.len()),
        }
    }

    fn column(&self, kind: Any, index: usize) -> usize {
        match kind {
            Any::Fixed => self.fixed.start + index,
            Any::Instance => self.instances.start + index,
            Any::Advice => self.advice.start + index,
        }
    }
}

#[derive(Default)]
struct QuotientWorkspaces([OnceLock<QuotientWorkspace>; 2]);

impl fmt::Debug for QuotientWorkspaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .each_ref()
            .map(|workspace| workspace.get().is_some())
            .fmt(f)
    }
}

/// Limits the working set of the masked quotient while retaining enough
/// points in each coset for parallel evaluation.
const MAX_MASKED_QUOTIENT_COSETS: usize = 4;

/// Limits on the memory of the quotient computation, in field elements.
#[derive(Clone, Copy, Debug)]
struct QuotientLimits {
    /// The most extended values of fixed columns that a key keeps between
    /// proofs. Above it the prover extends those columns again for each coset.
    cached_static_values: usize,
    /// The most extended values that one coset holds across all columns.
    /// Above it the prover takes smaller cosets, down to one point per row.
    coset_values: usize,
}

impl Default for QuotientLimits {
    fn default() -> Self {
        Self {
            cached_static_values: 1 << 24,
            coset_values: 1 << 26,
        }
    }
}

struct QuotientWorkspace {
    domain: EvaluationDomain<Fp>,
    coset_domain: EvaluationDomain<Fp>,
    /// The number of points in the subgroup of each coset. A polynomial with
    /// more coefficients is reduced to this many before its extension.
    period: usize,
    cosets: Vec<QuotientCoset>,
}

struct QuotientCoset {
    coefficient_scales: Vec<Fp>,
    static_columns: Vec<Option<Polynomial<Fp, ExtendedLagrangeCoeff>>>,
    coordinates: Polynomial<Fp, ExtendedLagrangeCoeff>,
}

impl QuotientCoset {
    fn extend(
        &self,
        domain: &EvaluationDomain<Fp>,
        coefficients: &[Fp],
        period: usize,
    ) -> Polynomial<Fp, ExtendedLagrangeCoeff> {
        let mut scaled = coefficients.to_vec();
        for (value, scale) in scaled.iter_mut().zip(&self.coefficient_scales) {
            *value *= scale;
        }
        if scaled.len() > period {
            // The evaluator's points are a subgroup of `period` points times
            // a cube root of unity, so X^period is one constant on them.
            let wrap = Fp::ZETA.pow_vartime([period as u64]);
            let (low, high) = scaled.split_at_mut(period);
            let mut factor = wrap;
            for chunk in high.chunks(period) {
                for (value, folded) in low.iter_mut().zip(chunk) {
                    *value += factor * folded;
                }
                factor *= wrap;
            }
        }
        scaled.resize(period, Fp::ZERO);
        domain.coeff_to_extended(domain.coeff_from_vec(scaled))
    }
}

struct LookupValues {
    inputs: Vec<Fp>,
    table: Vec<Fp>,
}

#[derive(Clone, Copy)]
struct Challenges<T = Fp> {
    theta: T,
    beta: T,
    gamma: T,
    y: T,
}

type QuotientExpression = Ast<fn(), Fp, ExtendedLagrangeCoeff>;

impl ConstraintValue for QuotientExpression {
    fn literal(value: Fp) -> Self {
        Self::ConstantTerm(value)
    }
}

/// The start of a key's encoding, and the version of what follows it.
const KEY_MAGIC: &[u8; 8] = b"H2FRIKEY";
const DESCRIPTION_MAGIC: &[u8; 8] = b"H2FRID01";
const KEY_VERSION: usize = 1;
const KEY_LOG_DERIVATIVE_VERSION: usize = 2;
const KEY_CONTEXT: &str = "Halo 2 PLONK key v2";

/// What the encoding of a key carries. The rest of a key follows from it.
struct KeyParts {
    row_log: u32,
    active_rows: usize,
    lookup_argument: LookupArgument,
    params: FriParameters,
    column_mask_len: usize,
    quotient_mask_len: usize,
    cs: Constraints,
    fixed: Vec<Vec<Fp>>,
    /// The cell that each cell of a copy column maps to, as a copy column
    /// and a row.
    permutation: Vec<Vec<(usize, usize)>>,
}

impl KeyParts {
    fn encode(&self, sink: &mut impl Sink) {
        sink.put(KEY_MAGIC);
        sink.put_u32(match self.lookup_argument {
            LookupArgument::Permutation => KEY_VERSION,
            LookupArgument::LogDerivative => KEY_LOG_DERIVATIVE_VERSION,
        });
        sink.put_u32(self.row_log as usize);
        sink.put_u32(self.active_rows);
        sink.put(&self.params.to_bytes());
        sink.put_u32(self.column_mask_len);
        sink.put_u32(self.quotient_mask_len);
        self.cs.encode(sink);
        for value in self.fixed.iter().flatten() {
            sink.put_field(value);
        }
        for &(column, row) in self.permutation.iter().flatten() {
            sink.put_u32(column);
            sink.put_u32(row);
        }
    }

    /// Read an encoding. Its length must be exactly what its counts imply.
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        if reader.take(KEY_MAGIC.len())? != KEY_MAGIC {
            return None;
        }
        let lookup_argument = match reader.u32()? {
            KEY_VERSION => LookupArgument::Permutation,
            KEY_LOG_DERIVATIVE_VERSION => LookupArgument::LogDerivative,
            _ => return None,
        };
        let row_log = u32::try_from(reader.u32()?).ok()?;
        let rows = 1_usize.checked_shl(row_log)?;
        let active_rows = reader.u32()?;
        let params = FriParameters::from_bytes(reader.take(16)?.try_into().ok()?)?;
        let column_mask_len = reader.u32()?;
        let quotient_mask_len = reader.u32()?;
        let cs = Constraints::decode(&mut reader)?;

        let cell_len = 2 * size_of::<u32>();
        let fixed_len = cs
            .num_fixed_columns
            .checked_mul(rows)?
            .checked_mul(FIELD_BYTES)?;
        let permutation_len = cs
            .copy_columns
            .len()
            .checked_mul(rows)?
            .checked_mul(cell_len)?;
        if reader.0.len() != fixed_len.checked_add(permutation_len)? {
            return None;
        }
        let fixed = (0..cs.num_fixed_columns)
            .map(|_| (0..rows).map(|_| reader.field()).collect())
            .collect::<Option<_>>()?;
        let permutation = (0..cs.copy_columns.len())
            .map(|_| {
                (0..rows)
                    .map(|_| Some((reader.u32()?, reader.u32()?)))
                    .collect()
            })
            .collect::<Option<_>>()?;
        Some(Self {
            row_log,
            active_rows,
            lookup_argument,
            params,
            column_mask_len,
            quotient_mask_len,
            cs,
            fixed,
            permutation,
        })
    }
}

/// Whether the mapping permutes the cells of the copy columns and leaves in
/// place every cell at or after the last active row. The copy argument is
/// sound only for such a mapping, because its product runs over active rows.
fn permutes_active_cells(mapping: &[Vec<(usize, usize)>], rows: usize, active_rows: usize) -> bool {
    let columns = mapping.len();
    let mut seen = vec![false; columns * rows];
    mapping.iter().enumerate().all(|(column, targets)| {
        targets.len() == rows
            && targets
                .iter()
                .enumerate()
                .all(|(row, &(to_column, to_row))| {
                    to_column < columns
                        && to_row < rows
                        && (row < active_rows || (to_column, to_row) == (column, row))
                        && !core::mem::replace(&mut seen[to_column * rows + to_row], true)
                })
    })
}

impl ReferenceKey {
    /// Read a key from its canonical encoding, without a circuit.
    ///
    /// The key is trusted configuration. Authenticate it against the
    /// intended circuit and parameters using [`Self::digest`]. That check
    /// comes after this one, so the constraints have to name every advice
    /// and instance column and reach the degree that the encoding declares,
    /// and a fixed or a copy column has to carry its rows. The length of the
    /// encoding then bounds the work of reading it and the size of the key.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        Self::assemble(KeyParts::decode(bytes)?)
    }

    /// The canonical encoding of this key.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.parts().encode(&mut bytes);
        bytes
    }

    /// A digest of the canonical encoding. Every proof binds it, and two keys
    /// with the same digest accept the same proofs.
    pub fn digest(&self) -> [u8; 64] {
        self.binding
    }

    /// Encode the constraint program and a fingerprint of the complete key.
    ///
    /// The fingerprint also binds the FRI profile, fixed columns, and copy
    /// permutation. This description can be pinned as a test fixture.
    pub fn circuit_description(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.put(DESCRIPTION_MAGIC);
        bytes.put(&self.digest());
        self.cs.encode(&mut bytes);
        bytes
    }

    #[cfg(test)]
    pub(crate) fn from_fixture_for_test(
        fixture: &MockProver<Fp>,
        params: FriParameters,
    ) -> Option<Self> {
        let rows = 1 << fixture.plonk_fixture().row_log();
        Self::from_fixture(fixture, params, rows, rows, LookupArgument::Permutation)
    }

    /// Build an experimental key from a synthesized circuit.
    ///
    /// The caller chooses the FRI parameters and the number of random
    /// coefficients for column masks and quotient chunk masks. Returns
    /// `None` if the degree bound or masks cannot cover the proof.
    pub fn from_fixture(
        fixture: &MockProver<Fp>,
        params: FriParameters,
        column_mask_len: usize,
        quotient_mask_len: usize,
        lookup_argument: LookupArgument,
    ) -> Option<Self> {
        let fixture = fixture.plonk_fixture();
        let row_log = fixture.row_log();
        Self::assemble(KeyParts {
            row_log,
            active_rows: fixture.active_rows(),
            lookup_argument,
            params,
            column_mask_len,
            quotient_mask_len,
            cs: Constraints::from_layout(&fixture.layout()),
            fixed: fixture.fixed().map(Iterator::collect).collect(),
            permutation: fixture.permutation().to_vec(),
        })
    }

    /// Check the parts of a key against one another and derive the rest.
    fn assemble(parts: KeyParts) -> Option<Self> {
        let rows = 1_usize.checked_shl(parts.row_log)?;
        let bound = parts.params.degree_bound();
        let cs = &parts.cs;
        // The evaluation domain of the constraints has to exist in the field.
        let degree_log = cs
            .degree
            .checked_sub(1)?
            .checked_next_power_of_two()?
            .ilog2();
        if !cs.is_consistent()
            || parts.row_log + degree_log > Fp::S
            || parts.active_rows == 0
            || parts.active_rows >= rows
            || bound.next_power_of_two() != 2 * rows
            || rows + parts.column_mask_len > bound
            || parts.quotient_mask_len >= bound
            || parts.fixed.len() != cs.num_fixed_columns
            || parts.fixed.iter().any(|column| column.len() != rows)
            || parts.permutation.len() != cs.copy_columns.len()
            || !permutes_active_cells(&parts.permutation, rows, parts.active_rows)
        {
            return None;
        }
        let mut hasher = Hasher::new_derive_key(KEY_CONTEXT);
        parts.encode(&mut hasher);
        let binding = hash_xof(&hasher);

        let KeyParts {
            row_log,
            active_rows,
            lookup_argument,
            params,
            column_mask_len,
            quotient_mask_len,
            cs,
            fixed,
            permutation,
        } = parts;
        let degree = cs.degree;
        let domain = EvaluationDomain::new(degree as u32, row_log);
        let layout = Layout::new(&cs, degree, lookup_argument);
        let omega_powers = powers(domain.get_omega(), rows);
        let delta_powers = powers(Fp::DELTA, cs.copy_columns.len());
        let sigma: Vec<Vec<_>> = permutation
            .iter()
            .map(|column| {
                column
                    .iter()
                    .map(|&(target_col, target_row)| {
                        delta_powers[target_col] * omega_powers[target_row]
                    })
                    .collect()
            })
            .collect();
        let rotations = cs
            .rotations()
            .into_iter()
            .chain([-1, 0, 1, active_rows as i32])
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut key = Self {
            params,
            lookup_argument,
            column_mask_len,
            quotient_mask_len,
            cs,
            degree,
            layout,
            domain,
            rows,
            active_rows,
            fixed,
            sigma,
            rotations,
            used_rotations: None,
            binding,
            permutation_mapping: permutation,
            static_coefficients: OnceLock::new(),
            quotient_limits: QuotientLimits::default(),
            quotient_workspace: QuotientWorkspaces::default(),
        };
        // The quotient has to fit the chunks that the verifier expects. Both
        // checks come before the opening schedule, which holds every column.
        if !key.masks_cover(params) || key.quotient_coefficient_bound() > key.quotient_proof_len() {
            return None;
        }
        if lookup_argument == LookupArgument::LogDerivative {
            key.used_rotations = Some(key.collect_used_rotations());
        }
        Some(key)
    }

    /// The parts that the encoding carries, copied out of the key.
    fn parts(&self) -> KeyParts {
        KeyParts {
            row_log: self.rows.ilog2(),
            active_rows: self.active_rows,
            lookup_argument: self.lookup_argument,
            params: self.params,
            column_mask_len: self.column_mask_len,
            quotient_mask_len: self.quotient_mask_len,
            cs: self.cs.clone(),
            fixed: self.fixed.clone(),
            permutation: self.permutation_mapping.clone(),
        }
    }

    fn matches_fixture(&self, fixture: &MockProver<Fp>) -> bool {
        // Compare the same static data that the transcript binds without
        // reconstructing and hashing another key for every proof.
        let fixture = fixture.plonk_fixture();
        self.rows == 1 << fixture.row_log()
            && self.active_rows == fixture.active_rows()
            && self.permutation_mapping == fixture.permutation()
            && self.fixed.len() == fixture.fixed().len()
            && self
                .fixed
                .iter()
                .zip(fixture.fixed())
                .all(|(expected, column)| expected.iter().copied().eq(column))
            && self.cs == Constraints::from_layout(&fixture.layout())
    }

    fn accepts_instances(&self, instances: &[Vec<Fp>]) -> bool {
        instances.len() == self.layout.instances.len()
            && instances
                .iter()
                .all(|column| column.len() <= self.active_rows)
    }

    fn known_rows(&self, instances: &[Vec<Fp>]) -> Option<Vec<Vec<Fp>>> {
        if !self.accepts_instances(instances) {
            return None;
        }
        let mut result = self.fixed.clone();
        for column in instances {
            let mut padded = column.clone();
            padded.resize(self.rows, Fp::ZERO);
            result.push(padded);
        }
        result.extend_from_slice(&self.sigma);
        let mut first = vec![Fp::ZERO; self.rows];
        first[0] = Fp::ONE;
        let mut last = vec![Fp::ZERO; self.rows];
        last[self.active_rows] = Fp::ONE;
        let mut active = vec![Fp::ZERO; self.rows];
        active[..self.active_rows].fill(Fp::ONE);
        result.extend([first, last, active]);
        Some(result)
    }

    fn known_polynomials(&self, rows: &[Vec<Fp>]) -> Vec<Cow<'_, [Fp]>> {
        if self.static_coefficients.get().is_none() {
            // Prepare outside the lock since interpolation uses the worker pool.
            #[cfg(feature = "multicore")]
            let columns = rows.par_iter();
            #[cfg(not(feature = "multicore"))]
            let columns = rows.iter();
            let constants = columns
                .enumerate()
                .map(|(index, column)| {
                    if self.layout.instances.contains(&index) {
                        Vec::new()
                    } else {
                        self.coefficients(column.clone())
                    }
                })
                .collect();
            let _ = self.static_coefficients.set(constants);
        }
        let mut polynomials: Vec<_> = self
            .static_coefficients
            .get()
            .unwrap()
            .iter()
            .map(|column| Cow::Borrowed(column.as_slice()))
            .collect();
        for index in self.layout.instances.clone() {
            polynomials[index] = Cow::Owned(self.coefficients(rows[index].clone()));
        }
        polynomials
    }

    // Match the uncompressed tuples before the verifier samples either
    // challenge. Duplicate table rows can share a single count.
    fn lookup_multiplicities(&self, rows: &[Vec<Fp>]) -> Option<Vec<Vec<Fp>>> {
        #[cfg(feature = "multicore")]
        let lookups = self.cs.lookups.par_iter();
        #[cfg(not(feature = "multicore"))]
        let lookups = self.cs.lookups.iter();
        lookups
            .map(|lookup| {
                let mut stack = Vec::new();
                let mut tuple = Vec::with_capacity(lookup.inputs.len());
                let mut evaluate = |row, expressions: &[Expression], tuple: &mut Vec<Fp>| {
                    tuple.clear();
                    tuple.extend(expressions.iter().map(|expression| {
                        self.evaluate_expression(&mut stack, expression, &|column, rotation| {
                            rows[column][shifted_index(row, rotation, 1, self.rows)]
                        })
                    }));
                };
                let mut table = BTreeMap::new();
                for row in 0..self.active_rows {
                    evaluate(row, &lookup.table, &mut tuple);
                    if !table.contains_key(&tuple) {
                        table.insert(tuple.clone(), row);
                    }
                }
                let mut counts = vec![0u64; self.rows];
                for row in 0..self.active_rows {
                    evaluate(row, &lookup.inputs, &mut tuple);
                    counts[*table.get(&tuple)?] += 1;
                }
                Some(counts.into_iter().map(Fp::from).collect())
            })
            .collect()
    }

    fn prepare_lookups(
        &self,
        rows: &[Vec<Fp>],
        theta: Fp,
    ) -> Option<(Vec<LookupValues>, Vec<Vec<Fp>>)> {
        #[cfg(feature = "multicore")]
        let lookups = self.cs.lookups.par_iter();
        #[cfg(not(feature = "multicore"))]
        let lookups = self.cs.lookups.iter();
        let prepared = lookups
            .map(|lookup| {
                let evaluate = |expressions: &[Expression]| {
                    let mut stack = Vec::new();
                    (0..self.active_rows)
                        .map(|row| {
                            self.compress(&mut stack, expressions, &theta, |column, rotation| {
                                rows[column][shifted_index(row, rotation, 1, self.rows)]
                            })
                        })
                        .collect::<Vec<_>>()
                };
                let inputs = evaluate(&lookup.inputs);
                let table = evaluate(&lookup.table);
                let permuted = if self.lookup_argument == LookupArgument::Permutation {
                    let (mut input_prime, mut table_prime) =
                        match_lookup_rows(inputs.clone(), table.iter().copied())?;
                    input_prime.resize(self.rows, Fp::ZERO);
                    table_prime.resize(self.rows, Fp::ZERO);
                    Some((input_prime, table_prime))
                } else {
                    None
                };
                Some((LookupValues { inputs, table }, permuted))
            })
            .collect::<Option<Vec<_>>>()?;
        let (values, permuted): (Vec<_>, Vec<_>) = prepared.into_iter().unzip();
        let (mut inputs, tables): (Vec<_>, Vec<_>) = permuted.into_iter().flatten().unzip();
        inputs.extend(tables);
        Some((values, inputs))
    }

    fn products(
        &self,
        rows: &[Vec<Fp>],
        lookup_values: &[LookupValues],
        beta: Fp,
        gamma: Fp,
    ) -> Option<Vec<Vec<Fp>>> {
        let omega_powers = powers(self.domain.get_omega(), self.active_rows);
        let beta_deltas: Vec<_> = powers(Fp::DELTA, self.cs.copy_columns.len())
            .into_iter()
            .map(|delta| beta * delta)
            .collect();
        let columns_per_product = self.degree - 2;
        #[cfg(feature = "multicore")]
        let copy_columns = self.cs.copy_columns.par_chunks(columns_per_product);
        #[cfg(not(feature = "multicore"))]
        let copy_columns = self.cs.copy_columns.chunks(columns_per_product);
        let mut products = copy_columns
            .enumerate()
            .map(|(chunk, columns)| {
                let first = chunk * columns_per_product;
                let fractions = omega_powers.iter().enumerate().map(|(row, &omega)| {
                    let mut numerator = Fp::ONE;
                    let mut denominator = Fp::ONE;
                    for (offset, &(kind, column)) in columns.iter().enumerate() {
                        let label = first + offset;
                        let cell = rows[self.layout.column(kind, column)][row];
                        numerator *= cell + beta_deltas[label] * omega + gamma;
                        denominator *=
                            cell + beta * rows[self.layout.sigma.start + label][row] + gamma;
                    }
                    (numerator, denominator)
                });
                grand_product(Fp::ONE, self.rows, fractions)
            })
            .collect::<Option<Vec<_>>>()?;
        // Each chunk extends the preceding product. Normalize the chunks
        // independently, then carry the terminal values through in order.
        let mut start = Fp::ONE;
        for product in &mut products {
            for value in &mut product[..=self.active_rows] {
                *value *= start;
            }
            start = product[self.active_rows];
        }

        #[cfg(feature = "multicore")]
        let lookups = lookup_values.par_iter();
        #[cfg(not(feature = "multicore"))]
        let lookups = lookup_values.iter();
        let lookup_products = lookups
            .enumerate()
            .map(|(index, lookup)| {
                if self.lookup_argument == LookupArgument::LogDerivative {
                    let counts = &rows[self.layout.lookup_counts.start + index];
                    return lookup_running_sum(self.rows, counts, lookup, beta);
                }
                let fractions = lookup.inputs.iter().zip(&lookup.table).enumerate().map(
                    |(row, (&input, &table))| {
                        let input_prime = rows[self.layout.lookup_inputs.start + index][row];
                        let table_prime = rows[self.layout.lookup_tables.start + index][row];
                        (
                            (input + beta) * (table + gamma),
                            (input_prime + beta) * (table_prime + gamma),
                        )
                    },
                );
                grand_product(Fp::ONE, self.rows, fractions)
            })
            .collect::<Option<Vec<_>>>()?;
        products.extend(lookup_products);
        Some(products)
    }

    fn evaluate_expression<T: ConstraintValue>(
        &self,
        stack: &mut Vec<T>,
        expression: &Expression,
        at: &impl Fn(usize, i32) -> T,
    ) -> T {
        expression.evaluate(stack, &|kind, column, rotation| {
            at(self.layout.column(kind, column), rotation)
        })
    }

    fn compress<T: ConstraintValue>(
        &self,
        stack: &mut Vec<T>,
        expressions: &[Expression],
        theta: &T,
        at: impl Fn(usize, i32) -> T,
    ) -> T {
        expressions
            .iter()
            .fold(T::literal(Fp::ZERO), |acc, expression| {
                acc * theta.clone() + self.evaluate_expression(stack, expression, &at)
            })
    }

    fn numerator(&self, x: Fp, challenges: Challenges, at: impl Fn(usize, i32) -> Fp) -> Fp {
        let mut acc = Fp::ZERO;
        self.constraints(x, &challenges, at, |term| acc = acc * challenges.y + term);
        acc
    }

    fn constraints<T: ConstraintValue>(
        &self,
        x: T,
        challenges: &Challenges<T>,
        at: impl Fn(usize, i32) -> T,
        mut emit: impl FnMut(T),
    ) {
        let mut stack = Vec::new();
        for gate in &self.cs.gates {
            emit(self.evaluate_expression(&mut stack, gate, &at));
        }

        let [l_first, l_last, l_active] =
            core::array::from_fn(|i| at(self.layout.boundary.start + i, 0));
        let chunks = self.layout.copy_products.clone();
        let one = T::literal(Fp::ONE);
        let beta = &challenges.beta;
        let gamma = &challenges.gamma;
        if !chunks.is_empty() {
            emit(l_first.clone() * (one.clone() - at(chunks.start, 0)));
            let z_last = at(chunks.end - 1, 0);
            emit(l_last.clone() * (z_last - one.clone()));
            for index in chunks.start + 1..chunks.end {
                emit(l_first.clone() * (at(index, 0) - at(index - 1, self.active_rows as i32)));
            }

            let beta_x = x * beta.clone();
            let mut delta = Fp::ONE;
            let columns_per_product = self.degree - 2;
            for (chunk, columns) in self.cs.copy_columns.chunks(columns_per_product).enumerate() {
                let product_index = chunks.start + chunk;
                let mut left = at(product_index, 1);
                let mut right = at(product_index, 0);
                for (offset, &(kind, column)) in columns.iter().enumerate() {
                    let index = chunk * columns_per_product + offset;
                    let value = at(self.layout.column(kind, column), 0);
                    left = left
                        * (value.clone()
                            + beta.clone() * at(self.layout.sigma.start + index, 0)
                            + gamma.clone());
                    right = right * (value + beta_x.clone() * delta + gamma.clone());
                    delta *= Fp::DELTA;
                }
                emit(l_active.clone() * (left - right));
            }
        }

        for (index, lookup) in self.cs.lookups.iter().enumerate() {
            let product_index = self.layout.lookup_products.start + index;
            let input = self.compress(&mut stack, &lookup.inputs, &challenges.theta, &at);
            let table = self.compress(&mut stack, &lookup.table, &challenges.theta, &at);
            let z = at(product_index, 0);
            if self.lookup_argument == LookupArgument::LogDerivative {
                let count = at(self.layout.lookup_counts.start + index, 0);
                let input = input + beta.clone();
                let table = table + beta.clone();
                // z_next - z = 1 / input - count / table. Clear both
                // denominators, and require the running sum to close at zero.
                let step = (at(product_index, 1) - z.clone()) * input.clone() * table.clone();
                emit(l_first.clone() * z.clone());
                emit(l_last.clone() * z);
                emit(l_active.clone() * (step - (table - count * input)));
                continue;
            }
            let input_index = self.layout.lookup_inputs.start + index;
            let table_index = self.layout.lookup_tables.start + index;
            let input_prime = at(input_index, 0);
            let table_prime = at(table_index, 0);
            emit(l_first.clone() * (one.clone() - z.clone()));
            emit(l_last.clone() * (z.clone() - one.clone()));
            let left = at(product_index, 1)
                * (input_prime.clone() + beta.clone())
                * (table_prime.clone() + gamma.clone());
            let right = z * (input + beta.clone()) * (table + gamma.clone());
            emit(l_active.clone() * (left - right));
            let difference = input_prime.clone() - table_prime;
            emit(l_first.clone() * difference.clone());
            emit(l_active.clone() * difference * (input_prime - at(input_index, -1)));
        }
    }

    fn coefficients(&self, rows: Vec<Fp>) -> Vec<Fp> {
        self.domain
            .lagrange_to_coeff(self.domain.lagrange_from_vec(rows))[..]
            .to_vec()
    }

    /// Upper bound the degree of the numerator before division by X^n - 1.
    /// A rotation leaves a polynomial's degree unchanged. Fixed columns,
    /// instances and row indicators retain their original degree when the
    /// advice and argument polynomials are masked.
    fn numerator_degree(&self, bound: usize) -> usize {
        let known_degree = self.rows - 1;
        let witness_degree = bound - 1;
        let expression_degree = |expression: &Expression| {
            let Degree(degree) = expression.evaluate(&mut Vec::new(), &|kind, _, _| {
                Degree(if kind == Any::Advice {
                    witness_degree
                } else {
                    known_degree
                })
            });
            degree
        };
        let gate_degree = self
            .cs
            .gates
            .iter()
            .map(expression_degree)
            .max()
            .unwrap_or(0);

        // The copy recurrence multiplies one grand product by the factors in
        // its largest chunk. The terminal check is linear in that product.
        let copy_degree = if self.cs.copy_columns.is_empty() {
            0
        } else {
            let chunk = self.cs.copy_columns.len().min(self.degree - 2);
            known_degree + witness_degree * (chunk + 1)
        };

        // The lookup recurrence contains a grand product times either the
        // two permuted columns or the two compressed lookup expressions.
        let lookup_degree = self
            .cs
            .lookups
            .iter()
            .map(|lookup| {
                let compressed_degree = |expressions: &[Expression]| {
                    expressions.iter().map(expression_degree).max().unwrap_or(0)
                };
                known_degree
                    + witness_degree
                    + (2 * witness_degree)
                        .max(compressed_degree(&lookup.inputs) + compressed_degree(&lookup.table))
            })
            .max()
            .unwrap_or(0);
        gate_degree.max(copy_degree).max(lookup_degree)
    }

    fn quotient_coefficient_bound(&self) -> usize {
        (self.numerator_degree(self.rows + self.column_mask_len) + 1)
            .saturating_sub(self.rows)
            .max(1)
    }

    fn quotient_proof_len(&self) -> usize {
        if self.column_mask_len == self.rows {
            // Keep the padded quotient layout of the earlier profiles.
            self.degree * self.params.degree_bound() - self.rows
        } else {
            self.quotient_coefficient_bound()
        }
    }

    fn quotient(
        &self,
        polynomials: &[Cow<'_, [Fp]>],
        challenges: Challenges,
        bound: usize,
    ) -> Vec<Fp> {
        let proof_len = self.quotient_proof_len();
        let mode = usize::from(bound != self.rows);
        let cache = &self.quotient_workspace.0[mode];
        if cache.get().is_none() {
            // Build outside the lock since the extension may itself use the
            // worker pool. Concurrent cold provers may build the same data.
            let quotient_len = self.quotient_coefficient_bound();
            debug_assert!(quotient_len <= proof_len);
            let domain_chunks = quotient_len.div_ceil(bound).max(1);
            let degree_log = bound.ilog2();
            let domain = EvaluationDomain::<Fp>::new(domain_chunks as u32 + 1, degree_log);
            // Evaluate the masked quotient on interleaved cosets. Each
            // coset is closed under circuit rotations, and only its witness
            // columns have to be extended at any one time.
            let mut coset_count = 1;
            if mode != 0 {
                coset_count = domain_chunks
                    .next_power_of_two()
                    .min(MAX_MASKED_QUOTIENT_COSETS);
                // A large circuit takes smaller cosets. One point for each
                // row is the fewest that the rotations leave in place.
                while polynomials.len() * (domain.extended_len() / coset_count)
                    > self.quotient_limits.coset_values
                    && domain.extended_len() / coset_count > self.rows
                {
                    coset_count *= 2;
                }
            }
            let period = (domain.extended_len() / coset_count).min(bound);
            let coset_domain = if period < bound {
                EvaluationDomain::new(2, period.ilog2())
            } else {
                EvaluationDomain::new(domain_chunks.div_ceil(coset_count) as u32 + 1, degree_log)
            };
            let cosets = (0..coset_count)
                .map(|index| {
                    // Evaluating f(offset * X) on the short domain
                    // produces f on this interleaved subset of the full domain.
                    let offset = domain.get_extended_omega().pow_vartime([index as u64]);
                    let coefficient_scales = if index == 0 {
                        Vec::new()
                    } else {
                        powers(offset, bound)
                    };
                    let mut coordinates = coset_domain.empty_extended();
                    let mut x = Fp::ZETA * offset;
                    let step = coset_domain.get_extended_omega();
                    for coordinate in coordinates.iter_mut() {
                        *coordinate = x;
                        x *= step;
                    }
                    let mut coset = QuotientCoset {
                        coefficient_scales,
                        static_columns: Vec::new(),
                        coordinates,
                    };
                    // Fixed columns, copy labels and row indicators belong to
                    // the key. Public instances and witness polynomials vary.
                    let columns = &polynomials[..self.layout.advice.start];
                    if columns.len() * domain.extended_len()
                        > self.quotient_limits.cached_static_values
                    {
                        return coset;
                    }
                    #[cfg(feature = "multicore")]
                    let columns = columns.par_iter();
                    #[cfg(not(feature = "multicore"))]
                    let columns = columns.iter();
                    coset.static_columns = columns
                        .enumerate()
                        .map(|(index, coefficients)| {
                            (!self.layout.instances.contains(&index))
                                .then(|| coset.extend(&coset_domain, coefficients, period))
                        })
                        .collect();
                    coset
                })
                .collect();
            let _ = cache.set(QuotientWorkspace {
                domain,
                coset_domain,
                period,
                cosets,
            });
        }
        let workspace = cache.get().unwrap();
        let domain = &workspace.domain;
        let size = domain.extended_len();
        let stride = size / self.rows;

        // The vanishing polynomial is still defined by the circuit rows
        // when masking raises the witness degree.
        let row_count = [self.rows as u64];
        let mut point_to_n = Fp::ZETA.pow_vartime(row_count);
        let step = domain.get_extended_omega().pow_vartime(row_count);
        let mut denominators: Vec<_> = (0..stride)
            .map(|_| {
                let denominator = point_to_n - Fp::ONE;
                point_to_n *= step;
                denominator
            })
            .collect();
        denominators.iter_mut().batch_invert();
        let mut evaluations = domain.empty_extended();
        let coset_count = workspace.cosets.len();
        for (coset_index, coset) in workspace.cosets.iter().enumerate() {
            #[cfg(feature = "multicore")]
            let columns = polynomials.par_iter();
            #[cfg(not(feature = "multicore"))]
            let columns = polynomials.iter();
            let columns: Vec<_> = columns
                .enumerate()
                .map(|(index, coefficients)| {
                    if let Some(Some(values)) = coset.static_columns.get(index) {
                        values.clone()
                    } else {
                        coset.extend(&workspace.coset_domain, coefficients, workspace.period)
                    }
                })
                .collect();
            let mut evaluator = new_evaluator((|| {}) as fn());
            let leaves: Vec<_> = columns
                .into_iter()
                .map(|column| evaluator.register_poly(column))
                .collect();
            let coordinate = evaluator.register_poly(coset.coordinates.clone());
            let symbolic = Challenges {
                theta: QuotientExpression::ConstantTerm(challenges.theta),
                beta: QuotientExpression::ConstantTerm(challenges.beta),
                gamma: QuotientExpression::ConstantTerm(challenges.gamma),
                y: QuotientExpression::ConstantTerm(challenges.y),
            };
            // Rotations are measured in circuit rows.
            let rotation_scale = (workspace.period / self.rows) as i32;
            let mut expressions = Vec::new();
            self.constraints(
                coordinate.into(),
                &symbolic,
                |index, rotation| {
                    leaves[index]
                        .with_rotation(Rotation(rotation.wrapping_mul(rotation_scale)))
                        .into()
                },
                |expression| expressions.push(expression),
            );
            let numerator = evaluator.evaluate(
                &QuotientExpression::distribute_powers(expressions, challenges.y),
                &workspace.coset_domain,
            );
            for (row, value) in numerator.iter().enumerate() {
                let index = row * coset_count + coset_index;
                evaluations[index] = *value * denominators[index % stride];
            }
        }
        let mut quotient = domain.extended_to_coeff(evaluations);
        // Preserve the proof's existing quotient chunk layout and mask draws.
        quotient.resize(proof_len, Fp::ZERO);
        quotient
    }
}

fn match_lookup_rows(
    mut input: Vec<Fp>,
    table: impl Iterator<Item = Fp>,
) -> Option<(Vec<Fp>, Vec<Fp>)> {
    input.sort_unstable();
    let mut counts = BTreeMap::<Fp, usize>::new();
    for value in table {
        *counts.entry(value).or_default() += 1;
    }

    let mut result = vec![None; input.len()];
    for (index, value) in input.iter().copied().enumerate() {
        if index == 0 || input[index - 1] != value {
            // A value the table lacks takes a spare entry below, and the
            // lookup constraints then fail on its row.
            if let Some(count) = counts.get_mut(&value) {
                *count -= 1;
                result[index] = Some(value);
            }
        }
    }
    let mut extras = counts
        .into_iter()
        .flat_map(|(value, count)| std::iter::repeat_n(value, count));
    let result = result
        .into_iter()
        .map(|value| value.or_else(|| extras.next()))
        .collect::<Option<Vec<_>>>()?;
    Some((input, result))
}

fn grand_product(
    initial: Fp,
    rows: usize,
    fractions: impl Iterator<Item = (Fp, Fp)>,
) -> Option<Vec<Fp>> {
    let (numerators, mut denominators): (Vec<_>, Vec<_>) = fractions.unzip();
    if denominators.contains(&Fp::ZERO) {
        return None;
    }
    denominators.iter_mut().batch_invert();
    let mut result = vec![Fp::ZERO; rows];
    let mut current = initial;
    result[0] = current;
    for ((numerator, inverse), row) in numerators
        .into_iter()
        .zip(denominators)
        .zip(&mut result[1..])
    {
        current *= numerator * inverse;
        *row = current;
    }
    Some(result)
}

fn lookup_running_sum(
    rows: usize,
    counts: &[Fp],
    lookup: &LookupValues,
    beta: Fp,
) -> Option<Vec<Fp>> {
    let (numerators, mut denominators): (Vec<_>, Vec<_>) = lookup
        .inputs
        .iter()
        .zip(&lookup.table)
        .zip(counts)
        .map(|((&input, &table), &count)| {
            let input = input + beta;
            let table = table + beta;
            (table - count * input, input * table)
        })
        .unzip();
    if denominators.contains(&Fp::ZERO) {
        return None;
    }
    denominators.iter_mut().batch_invert();
    let mut result = vec![Fp::ZERO; rows];
    let mut sum = Fp::ZERO;
    for ((numerator, inverse), next) in numerators
        .into_iter()
        .zip(denominators)
        .zip(&mut result[1..])
    {
        sum += numerator * inverse;
        *next = sum;
    }
    (sum == Fp::ZERO).then_some(result)
}

fn powers(base: Fp, count: usize) -> Vec<Fp> {
    let mut power = Fp::ONE;
    (0..count)
        .map(|_| {
            let next = power;
            power *= base;
            next
        })
        .collect()
}

fn shifted_index(index: usize, rotation: i32, stride: usize, size: usize) -> usize {
    debug_assert!(size.is_power_of_two());
    let shift = (rotation as usize).wrapping_mul(stride);
    index.wrapping_add(shift) & (size - 1)
}

impl ReferenceKey {
    /// Prove a synthetic fixture with fresh, private masking randomness.
    ///
    /// Rejects fixtures that [`MockProver::verify`] considers unsatisfied,
    /// including missing queried cells that the trace export fills with zero.
    ///
    /// The prover masks witness polynomials before commitment. A complete
    /// zero-knowledge argument remains to be established.
    pub fn prove_fixture(
        &self,
        fixture: &MockProver<Fp>,
        instances: &[Vec<Fp>],
    ) -> Option<ReferenceProof> {
        fixture.verify().ok()?;
        self.prove_checked_fixture(fixture, instances)
    }

    /// Prove a fixture without running [`MockProver::verify`] again.
    ///
    /// The caller must first check the exact fixture with
    /// [`MockProver::verify`]. This entry point is for measuring proof
    /// generation separately from the mock check; it can produce an invalid
    /// proof if given an unsatisfied fixture. Use [`Self::prove_fixture`] when
    /// the caller has not checked the fixture already.
    pub fn prove_checked_fixture(
        &self,
        fixture: &MockProver<Fp>,
        instances: &[Vec<Fp>],
    ) -> Option<ReferenceProof> {
        let mut seed = [0; 32];
        SysRng.try_fill_bytes(&mut seed).ok()?;
        let mut rng = ChaCha20Rng::from_seed(seed);
        self.prove(fixture, instances, &mut |output| {
            fill_entropy(&mut rng, output)
        })
    }

    fn prove(
        &self,
        fixture: &MockProver<Fp>,
        instances: &[Vec<Fp>],
        entropy_source: &mut dyn FnMut(&mut [u8]),
    ) -> Option<ReferenceProof> {
        self.prove_with(
            fixture,
            instances,
            entropy_source,
            Self::lookup_multiplicities,
            Self::products,
        )
    }

    /// Run the proving rounds with the given multiplicity columns and
    /// products. The honest prover derives both from the witness and refuses
    /// a witness that they cannot fit. A test passes its own to commit an
    /// argument that is false.
    fn prove_with(
        &self,
        fixture: &MockProver<Fp>,
        instances: &[Vec<Fp>],
        entropy_source: &mut dyn FnMut(&mut [u8]),
        multiplicities: impl Fn(&Self, &[Vec<Fp>]) -> Option<Vec<Vec<Fp>>>,
        products: impl Fn(&Self, &[Vec<Fp>], &[LookupValues], Fp, Fp) -> Option<Vec<Vec<Fp>>>,
    ) -> Option<ReferenceProof> {
        let params = self.params;
        let bound = params.degree_bound();
        let mut entropy: Entropy<'_> = Some(entropy_source);
        if !self.matches_fixture(fixture) {
            return None;
        }
        let fixture = fixture.plonk_fixture();
        let mut rows = self.known_rows(instances)?;
        if rows[self.layout.instances.clone()]
            .iter()
            .zip(fixture.instances())
            .any(|(values, fixture)| !values.iter().copied().eq(fixture))
        {
            return None;
        }

        let mut transcript = PlonkTranscript::new(self.binding, instances, bound);
        let lde = Lde::new(params);
        let mut polynomials = self.known_polynomials(&rows);
        rows.extend(fixture.advice().map(Iterator::collect));
        if self.lookup_argument == LookupArgument::LogDerivative {
            rows.extend(multiplicities(self, &rows)?);
        }
        let advice_batch =
            self.commit_columns(&lde, &rows[self.layout.advice.start..], &mut entropy)?;
        let advice_commitment = advice_batch.as_ref().map(CommittedBatch::commitment);
        transcript.commitment(advice_commitment);

        let theta = transcript.challenge(b"theta");
        let (lookup_values, lookup_pairs) = self.prepare_lookups(&rows, theta)?;
        let lookup_batch = self.commit_columns(&lde, &lookup_pairs, &mut entropy)?;
        let lookup_commitment = lookup_batch.as_ref().map(CommittedBatch::commitment);
        transcript.commitment(lookup_commitment);
        rows.extend(lookup_pairs);

        let beta = transcript.challenge(b"beta");
        let gamma = transcript.challenge(b"gamma");
        let products = products(self, &rows, &lookup_values, beta, gamma)?;
        drop(lookup_values);
        drop(rows);
        let product_batch = self.commit_columns(&lde, &products, &mut entropy)?;
        drop(products);
        let product_commitment = product_batch.as_ref().map(CommittedBatch::commitment);
        transcript.commitment(product_commitment);

        // The quotient and FRI openings use the same committed coefficients.
        for batch in [&advice_batch, &lookup_batch, &product_batch]
            .into_iter()
            .flatten()
        {
            polynomials.extend(
                batch
                    .coefficients()
                    .iter()
                    .map(|column| Cow::Borrowed(column.as_slice())),
            );
        }
        let y = transcript.challenge(b"constraints");
        let quotient = self.quotient(
            &polynomials,
            Challenges {
                theta,
                beta,
                gamma,
                y,
            },
            bound.next_power_of_two(),
        );
        drop(polynomials);
        let chunks = quotient.chunks(bound - self.quotient_mask_len);
        let chunk_count = chunks.len();
        let mut pending = Vec::with_capacity(chunk_count + 1);
        // Preserve the stream order of the chunk masks followed by the
        // fresh full-degree polynomial used in the FRI transcript.
        let masks = draw_masks(
            entropy
                .as_mut()
                .expect("the masked prover always has entropy"),
            (chunk_count - 1) * self.quotient_mask_len + bound,
        );
        let (boundary_masks, folding_mask) =
            masks.split_at((chunk_count - 1) * self.quotient_mask_len);
        let mut masks = boundary_masks.chunks_exact(self.quotient_mask_len);
        let mut preceding_mask = &[][..];
        for (index, chunk) in chunks.enumerate() {
            let mut coefficients = chunk.to_vec();
            coefficients.resize(coefficients.len().max(preceding_mask.len()), Fp::ZERO);
            for (coefficient, &mask) in coefficients.iter_mut().zip(preceding_mask) {
                *coefficient -= mask;
            }
            if index + 1 < chunk_count {
                // Shifting this mask by the chunk width cancels the next
                // chunk's low mask when reconstructing the quotient.
                preceding_mask = masks.next().unwrap();
                coefficients.extend_from_slice(preceding_mask);
            }
            pending.push(coefficients);
        }
        pending.push(folding_mask.to_vec());

        let quotient_batch = CommittedBatch::new(&lde, pending, &mut entropy)?;
        let quotient_commitment = Some(quotient_batch.commitment());
        transcript.commitment(quotient_commitment);
        let point = transcript.challenge(b"evaluation");
        let points = self.opening_points(point)?;
        let commitments = [
            advice_commitment,
            lookup_commitment,
            product_commitment,
            quotient_commitment,
        ];
        let requested_points: Vec<_> = points.iter().map(Vec::as_slice).collect();
        let batches = [
            advice_batch,
            lookup_batch,
            product_batch,
            Some(quotient_batch),
        ];
        let batches: Vec<_> = batches.iter().flatten().collect();
        // The folding mask has every coefficient up to the degree bound, so
        // the composition is uniform whatever the witness. Its tree needs no
        // salts, unlike the four trees above.
        let (evaluations, opening) = prove_openings(
            &lde,
            &batches,
            &requested_points,
            &transcript.opening_context(),
            None,
        )?;
        Some(ReferenceProof {
            commitments,
            evaluations,
            opening,
        })
    }

    /// Verify a reference proof given only the trusted circuit data and public inputs.
    pub fn verify(&self, instances: &[Vec<Fp>], proof: &ReferenceProof) -> bool {
        let params = self.params;
        let Some(known_rows) = self.known_rows(instances) else {
            return false;
        };
        let first_committed_column = self.layout.advice.start;
        let product_end = self.layout.lookup_products.end - first_committed_column;
        let chunk_width = params.degree_bound() - self.quotient_mask_len;
        let widths = self.proof_widths();
        let column_count: usize = widths.iter().sum();
        let quotient_end = column_count - 1;
        if !proof.opening.salts_only_tables()
            || proof.evaluations.len() != column_count
            || proof.commitments.iter().zip(widths).any(|(batch, width)| {
                batch.map(|batch| batch.width) != (width != 0).then_some(width)
            })
        {
            return false;
        }

        let (mut transcript, point, challenges) =
            self.verification_transcript(instances, proof.commitments);
        let Some(points) = self.opening_points(point) else {
            return false;
        };
        if proof
            .evaluations
            .iter()
            .zip(&points)
            .any(|(group, points)| {
                group.len() != points.len()
                    || group
                        .iter()
                        .zip(points)
                        .any(|(claim, point)| claim.point != *point)
            })
        {
            return false;
        }

        let known: Vec<Vec<_>> = known_rows
            .into_iter()
            .enumerate()
            .map(|(column, rows)| {
                let coefficients = self.coefficients(rows);
                self.points_at_rotations(point, self.rotations_for(column))
                    .map(|point| eval_polynomial(&coefficients, point))
                    .collect()
            })
            .collect();
        let numerator = self.numerator(point, challenges, |column, rotation| {
            let index = self.rotations_for(column).binary_search(&rotation).unwrap();
            if column < first_committed_column {
                known[column][index]
            } else {
                proof.evaluations[column - first_committed_column][index].value
            }
        });
        let point_to_n = point.pow_vartime([self.rows as u64]);
        let chunk_scale = point.pow_vartime([chunk_width as u64]);
        let at_point = self
            .rotations_for(self.layout.lookup_products.end)
            .binary_search(&0)
            .unwrap();
        let quotient = proof.evaluations[product_end..quotient_end]
            .iter()
            .rev()
            .fold(Fp::ZERO, |acc, chunk| {
                acc * chunk_scale + chunk[at_point].value
            });
        if numerator != quotient * (point_to_n - Fp::ONE) {
            return false;
        }
        let commitments: Vec<_> = proof.commitments.into_iter().flatten().collect();
        let claims: Vec<_> = proof.evaluations.iter().map(Vec::as_slice).collect();
        verify_openings(
            params,
            &commitments,
            &claims,
            &transcript.opening_context(),
            &proof.opening,
        )
    }

    fn proof_widths(&self) -> [usize; 4] {
        [
            self.layout.lookup_counts.end - self.layout.advice.start,
            self.layout.lookup_tables.end - self.layout.lookup_counts.end,
            self.layout.lookup_products.end - self.layout.lookup_tables.end,
            self.quotient_proof_len()
                .div_ceil(self.params.degree_bound() - self.quotient_mask_len)
                + 1,
        ]
    }

    fn verification_transcript(
        &self,
        instances: &[Vec<Fp>],
        commitments: [Option<BatchCommitment>; 4],
    ) -> (PlonkTranscript, Fp, Challenges) {
        let [advice, lookups, products, quotient] = commitments;
        let mut transcript =
            PlonkTranscript::new(self.binding, instances, self.params.degree_bound());
        transcript.commitment(advice);
        let theta = transcript.challenge(b"theta");
        transcript.commitment(lookups);
        let beta = transcript.challenge(b"beta");
        let gamma = transcript.challenge(b"gamma");
        transcript.commitment(products);
        let y = transcript.challenge(b"constraints");
        transcript.commitment(quotient);
        let point = transcript.challenge(b"evaluation");
        (
            transcript,
            point,
            Challenges {
                theta,
                beta,
                gamma,
                y,
            },
        )
    }

    /// A necessary budget guard for masked columns and the folding mask.
    ///
    /// A column is opened at each rotation of the evaluation point and at
    /// the input rows of every query. The quotient is opened there too, and it
    /// ties each of those values to the column at its own rotations. The
    /// folding mask also covers the opened combined-oracle values and the
    /// final polynomial. This budget alone does not establish zero knowledge.
    fn masks_cover(&self, params: FriParameters) -> bool {
        let rotations = self.rotations.len();
        let opened = params.queries().saturating_add(rotations);
        rotations.saturating_mul(opened) <= self.column_mask_len
            && opened <= self.quotient_mask_len
            && opened.saturating_add(params.folding_exposures()) <= params.degree_bound()
    }

    fn commit_columns(
        &self,
        lde: &Lde,
        columns: &[Vec<Fp>],
        entropy: &mut Entropy<'_>,
    ) -> Option<Option<CommittedBatch>> {
        if columns.is_empty() {
            return Some(None);
        }
        let masks = entropy
            .as_mut()
            .map(|source| draw_masks(*source, columns.len() * self.column_mask_len));
        #[cfg(feature = "multicore")]
        let columns = columns.par_iter();
        #[cfg(not(feature = "multicore"))]
        let columns = columns.iter();
        let pending = columns
            .enumerate()
            .map(|(index, column)| {
                let mut coefficients = self.coefficients(column.clone());
                if let Some(masks) = &masks {
                    // Add (X^n - 1) r(X) while preserving every assigned row.
                    let start = index * self.column_mask_len;
                    let mask = &masks[start..start + self.column_mask_len];
                    for (coefficient, mask) in coefficients.iter_mut().zip(mask) {
                        *coefficient -= mask;
                    }
                    coefficients.extend_from_slice(mask);
                }
                coefficients
            })
            .collect();
        drop(masks);
        Some(Some(CommittedBatch::new(lde, pending, entropy)?))
    }

    // Inspect the same queries the numerator evaluator uses. This keeps
    // the schedule a function of the authenticated circuit and key version.
    fn collect_used_rotations(&self) -> Vec<Vec<i32>> {
        let rotations = RefCell::new(vec![BTreeSet::new(); self.layout.lookup_products.end]);
        self.constraints(
            Fp::ONE,
            &Challenges {
                theta: Fp::ONE,
                beta: Fp::ONE,
                gamma: Fp::ONE,
                y: Fp::ONE,
            },
            |column, rotation| {
                rotations.borrow_mut()[column].insert(rotation);
                Fp::ZERO
            },
            |_| {},
        );
        rotations
            .into_inner()
            .into_iter()
            .map(|rotations| rotations.into_iter().collect())
            .collect()
    }

    fn rotations_for(&self, column: usize) -> &[i32] {
        match &self.used_rotations {
            // A quotient chunk or the folding mask only opens at x.
            Some(rotations) => rotations
                .get(column)
                .filter(|rotations| !rotations.is_empty())
                .map_or(&[0], Vec::as_slice),
            None => &self.rotations,
        }
    }

    fn points_at_rotations<'a>(
        &'a self,
        point: Fp,
        rotations: &'a [i32],
    ) -> impl Iterator<Item = Fp> + 'a {
        rotations
            .iter()
            .map(move |rotation| self.domain.rotate_omega(point, Rotation(*rotation)))
    }

    fn opening_points(&self, point: Fp) -> Option<Vec<Vec<Fp>>> {
        if point == Fp::ZERO || point.pow_vartime([self.rows as u64]) == Fp::ONE {
            return None;
        }
        let columns = self.proof_widths().into_iter().sum::<usize>();
        let mut openings: Vec<Vec<_>> = (self.layout.advice.start
            ..self.layout.advice.start + columns)
            .map(|column| {
                self.points_at_rotations(point, self.rotations_for(column))
                    .collect()
            })
            .collect();
        if self.lookup_argument == LookupArgument::LogDerivative {
            // The last column masks the composition. Give it no claims so
            // it enters the composition as a uniform, full-degree polynomial
            // multiplied by a scalar, even when other columns open at
            // different rotations.
            openings.last_mut().unwrap().clear();
        }
        Some(openings)
    }
}

struct PlonkTranscript(Hasher);

impl PlonkTranscript {
    fn new(binding: [u8; 64], instances: &[Vec<Fp>], bound: usize) -> Self {
        let mut state = Hasher::new_derive_key("Halo 2 PLONK transcript v3");
        state
            .update(&binding)
            .update(&(bound as u64).to_le_bytes())
            .update(&(instances.len() as u64).to_le_bytes());
        for column in instances {
            state.update(&(column.len() as u64).to_le_bytes());
            for value in column {
                state.update(value.to_repr().as_ref());
            }
        }
        Self(state)
    }

    fn commitment(&mut self, batch: Option<BatchCommitment>) {
        let width = batch.map_or(0, |batch| batch.width);
        self.0.update(&(width as u64).to_le_bytes());
        if let Some(batch) = batch {
            self.0.update(batch.root.as_bytes());
        }
    }

    fn challenge(&mut self, label: &[u8]) -> Fp {
        let bytes = hash_xof(self.0.update(label));
        self.0.update(&bytes);
        Fp::from_uniform_bytes(&bytes)
    }

    /// Digest every message and challenge so far for the opening transcript.
    /// The key, the public inputs and the earlier challenges otherwise reach
    /// the opening only through the evaluation point.
    fn opening_context(&mut self) -> [u8; 64] {
        hash_xof(self.0.update(b"opening"))
    }
}

#[cfg(feature = "multicore")]
const PARALLEL_ENTROPY_MIN_BYTES: usize = 64 * 1024;

fn draw_masks(source: &mut dyn FnMut(&mut [u8]), count: usize) -> Vec<Fp> {
    let entropy = draw_entropy(source, count);
    let mut masks = vec![Fp::ZERO; count];
    parallelize(&mut masks, |chunk, start| {
        for (mask, block) in chunk.iter_mut().zip(&entropy[start..]) {
            *mask = Fp::from_uniform_bytes(block);
        }
    });
    masks
}

fn fill_entropy(rng: &mut ChaCha20Rng, output: &mut [u8]) {
    #[cfg(feature = "multicore")]
    {
        let workers = maybe_rayon::current_num_threads();
        if output.len() >= PARALLEL_ENTROPY_MIN_BYTES && workers > 1 {
            // ChaCha20's seek positions are in u32 words. The offsets
            // partition exactly the part of the stream a serial fill uses.
            const WORD_BYTES: usize = size_of::<u32>();
            let seed = rng.get_seed();
            let stream = rng.get_stream();
            let start = rng.get_word_pos();
            let chunk_len = output.len().div_ceil(workers).next_multiple_of(WORD_BYTES);
            output
                .par_chunks_mut(chunk_len)
                .enumerate()
                .for_each(|(index, chunk)| {
                    let mut chunk_rng = ChaCha20Rng::from_seed(seed);
                    chunk_rng.set_stream(stream);
                    chunk_rng.set_word_pos(start + (index * (chunk_len / WORD_BYTES)) as u128);
                    chunk_rng.fill_bytes(chunk);
                });
            rng.set_word_pos(start + output.len().div_ceil(WORD_BYTES) as u128);
            return;
        }
    }
    rng.fill_bytes(output);
}

#[cfg(all(test, feature = "multicore"))]
mod tests {
    use super::*;
    use rand_core::SeedableRng;

    #[test]
    fn partitioned_entropy_matches_serial_stream() {
        let pool = maybe_rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .unwrap();
        let mut parallel = ChaCha20Rng::seed_from_u64(41);
        let mut serial = ChaCha20Rng::seed_from_u64(41);
        for rng in [&mut parallel, &mut serial] {
            rng.set_stream(29);
            rng.set_word_pos(35);
        }
        let mut actual = vec![0; PARALLEL_ENTROPY_MIN_BYTES + 32];
        let mut expected = actual.clone();
        pool.install(|| fill_entropy(&mut parallel, &mut actual));
        serial.fill_bytes(&mut expected);
        assert_eq!(actual, expected);
        assert_eq!(parallel.get_word_pos(), serial.get_word_pos());
        assert_eq!(parallel.next_u64(), serial.next_u64());
    }
}

#[cfg(test)]
mod soundness {
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        plonk::{
            Advice, Circuit, Column, ConstraintSystem, Error, Instance, Selector, TableColumn,
        },
    };

    use super::*;

    // Enough rows for the masks to cover the test queries.
    const ROW_LOG: u32 = 7;
    const COMPACT_ROW_LOG: u32 = 11;
    const TABLE_ROWS: u64 = 8;
    const SPARE_COLUMNS: usize = 3;
    const BLOWUP_LOG: u32 = 2;
    const QUERY_COUNT: usize = 8;

    /// The constraints of the fixture in the order they are emitted. A
    /// logarithmic-derivative lookup has the first three of the lookup's five.
    const CONSTRAINTS: [&str; 11] = [
        "gate",
        "copy start",
        "copy end",
        "copy chain",
        "copy step 0",
        "copy step 1",
        "lookup start",
        "lookup end",
        "lookup step",
        "lookup first",
        "lookup order",
    ];

    /// A gate, a lookup and a public output over independently assigned
    /// cells, so that a witness can break any one of them alone. The spare
    /// columns widen the copy permutation into a second grand product.
    struct Square {
        input: Value<Fp>,
        output: Value<Fp>,
    }

    #[derive(Clone)]
    struct Config {
        input: Column<Advice>,
        output: Column<Advice>,
        public: Column<Instance>,
        table: TableColumn,
        square: Selector,
        small: Selector,
    }

    impl Circuit<Fp> for Square {
        type Config = Config;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self {
                input: Value::unknown(),
                output: Value::unknown(),
            }
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            let config = Config {
                input: meta.advice_column(),
                output: meta.advice_column(),
                public: meta.instance_column(),
                table: meta.lookup_table_column(),
                square: meta.selector(),
                small: meta.complex_selector(),
            };
            meta.enable_equality(config.output);
            meta.enable_equality(config.public);
            for _ in 0..SPARE_COLUMNS {
                let spare = meta.advice_column();
                meta.enable_equality(spare);
            }
            meta.create_gate("output is the square of the input", |meta| {
                let q = meta.query_selector(config.square);
                let input = meta.query_advice(config.input, Rotation::cur());
                let output = meta.query_advice(config.output, Rotation::cur());
                [q * (input.clone() * input - output)]
            });
            meta.lookup(|meta| {
                let q = meta.query_selector(config.small);
                let input = meta.query_advice(config.input, Rotation::cur());
                vec![(q * input, config.table)]
            });
            config
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            layouter.assign_table(
                || "small values",
                |mut table| {
                    (0..TABLE_ROWS).try_for_each(|value| {
                        let entry = Value::known(Fp::from(value));
                        table.assign_cell(|| "entry", config.table, value as usize, || entry)
                    })
                },
            )?;
            let output = layouter.assign_region(
                || "square",
                |mut region| {
                    config.square.enable(&mut region, 0)?;
                    config.small.enable(&mut region, 0)?;
                    region.assign_advice(|| "input", config.input, 0, || self.input)?;
                    region.assign_advice(|| "output", config.output, 0, || self.output)
                },
            )?;
            layouter.constrain_instance(output.cell(), config.public, 0)
        }
    }

    fn fixture(input: u64, output: u64, public: u64) -> (MockProver<Fp>, Vec<Vec<Fp>>) {
        let circuit = Square {
            input: Value::known(Fp::from(input)),
            output: Value::known(Fp::from(output)),
        };
        let instances = vec![vec![Fp::from(public)]];
        let fixture = MockProver::run(ROW_LOG, &circuit, instances.clone()).unwrap();
        (fixture, instances)
    }

    /// The fixture's key with logarithmic-derivative lookups.
    fn log_derivative_key() -> ReferenceKey {
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        ReferenceKey::from_fixture(
            &fixture(3, 9, 9).0,
            params,
            1 << ROW_LOG,
            1 << ROW_LOG,
            LookupArgument::LogDerivative,
        )
        .unwrap()
    }

    #[test]
    fn log_derivative_lookup_round_trip() {
        let (valid, instances) = fixture(3, 9, 9);
        let key = ReferenceKey::from_bytes(&log_derivative_key().to_bytes()).unwrap();
        assert_eq!(key.proof_widths()[1], 0);
        let proof = key.prove_fixture(&valid, &instances).unwrap();
        let proof = key.read_proof(&instances, &proof.to_bytes()).unwrap();
        assert!(key.verify(&instances, &proof));

        let (outside_table, instances) =
            fixture(TABLE_ROWS, TABLE_ROWS * TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        assert!(key
            .prove_checked_fixture(&outside_table, &instances)
            .is_none());
    }

    /// A key's encoding has to pay for what the key holds. Advice and
    /// instance columns, the degree and the rows carry no data of their own,
    /// so the constraints and the other columns have to bound them.
    #[test]
    fn rejects_keys_that_declare_more_than_their_encoding_backs() {
        let key = log_derivative_key();
        let encode = |edit: &dyn Fn(&mut KeyParts)| {
            let mut parts = key.parts();
            edit(&mut parts);
            let mut bytes = Vec::new();
            parts.encode(&mut bytes);
            bytes
        };
        assert!(ReferenceKey::from_bytes(&encode(&|_| {})).is_some());
        for unread in [1, 1 << 20] {
            let bytes = encode(&|parts| parts.cs.num_advice_columns += unread);
            assert!(ReferenceKey::from_bytes(&bytes).is_none());
            let bytes = encode(&|parts| parts.cs.num_instance_columns += unread);
            assert!(ReferenceKey::from_bytes(&bytes).is_none());
        }
        assert_eq!(key.cs.degree, key.cs.required_degree());
        assert!(ReferenceKey::from_bytes(&encode(&|parts| parts.cs.degree += 1)).is_none());

        // A key of 72 bytes with no constraints and no columns, whatever
        // number of rows it declares. Each row used to cost the decoder an
        // allocation.
        let hollow = |row_log: u32| {
            let mut bytes = Vec::new();
            KeyParts {
                row_log,
                active_rows: (1 << row_log) - 6,
                lookup_argument: LookupArgument::LogDerivative,
                params: FriParameters::new(row_log + 1, BLOWUP_LOG, QUERY_COUNT).unwrap(),
                column_mask_len: 1 << row_log,
                quotient_mask_len: 1 << row_log,
                cs: Constraints {
                    degree: 3,
                    num_fixed_columns: 0,
                    num_advice_columns: 0,
                    num_instance_columns: 0,
                    copy_columns: Vec::new(),
                    gates: Vec::new(),
                    lookups: Vec::new(),
                },
                fixed: Vec::new(),
                permutation: Vec::new(),
            }
            .encode(&mut bytes);
            bytes
        };
        for row_log in [ROW_LOG, 20] {
            assert_eq!(hollow(row_log).len(), 72);
            assert!(ReferenceKey::from_bytes(&hollow(row_log)).is_none());
        }
    }

    #[test]
    fn prove_fixture_rejects_missing_queried_cell() {
        #[derive(Clone)]
        struct MissingCellConfig {
            a: Column<Advice>,
            b: Column<Advice>,
            q: Selector,
        }

        struct MissingCell;

        impl Circuit<Fp> for MissingCell {
            type Config = MissingCellConfig;
            type FloorPlanner = SimpleFloorPlanner;

            fn without_witnesses(&self) -> Self {
                Self
            }

            fn configure(meta: &mut ConstraintSystem<Fp>) -> Self::Config {
                let a = meta.advice_column();
                let b = meta.advice_column();
                let q = meta.selector();
                meta.create_gate("missing cell equality", |meta| {
                    let q = meta.query_selector(q);
                    let a = meta.query_advice(a, Rotation::prev());
                    let b = meta.query_advice(b, Rotation::cur());
                    [q * (a - b)]
                });
                MissingCellConfig { a, b, q }
            }

            fn synthesize(
                &self,
                config: Self::Config,
                mut layouter: impl Layouter<Fp>,
            ) -> Result<(), Error> {
                layouter.assign_region(
                    || "missing cell",
                    |mut region| {
                        config.q.enable(&mut region, 1)?;
                        region.assign_advice(|| "a", config.a, 0, || Value::known(Fp::ZERO))?;
                        let _ = config.b;
                        Ok(())
                    },
                )
            }
        }

        let fixture = MockProver::run(ROW_LOG, &MissingCell, vec![]).unwrap();
        assert!(fixture.verify().is_err());
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        assert!(key.prove_fixture(&fixture, &[]).is_none());
    }

    #[test]
    fn proof_binds_public_input_lengths_and_values() {
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        let mut padded = instances.clone();
        padded[0].push(Fp::ZERO);
        assert!(!key.verify(&padded, &proof));
        assert!(!key.verify(&[], &proof));
        assert!(!key.verify(&[vec![Fp::from(10)]], &proof));
        assert!(key.read_proof(&[], &proof.to_bytes()).is_none());
    }

    /// Run the proving rounds on assignments that may break the circuit.
    /// The verifier must reach the mock prover's verdict on them.
    fn accepts(key: &ReferenceKey, input: u64, output: u64, public: u64) -> bool {
        let (fixture, instances) = fixture(input, output, public);
        let mut masks = |output: &mut [u8]| output.fill(7);
        let proof = key.prove(&fixture, &instances, &mut masks);
        let accepted = key.verify(&instances, &proof.unwrap());
        assert_eq!(accepted, fixture.verify().is_ok());
        accepted
    }

    #[test]
    fn rejects_assignments_that_break_one_constraint() {
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture(3, 9, 9).0, params).unwrap();
        let (outside, squared) = (TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        assert!(accepts(&key, 3, 9, 9));
        // The gate: the output is not the square of the input.
        assert!(!accepts(&key, 3, 10, 10));
        // The lookup: the input is not in the table.
        assert!(!accepts(&key, outside, squared, squared));
        // The copy: the public input is not the output.
        assert!(!accepts(&key, 3, 9, 10));

        // The gate and the copy again under logarithmic-derivative lookups.
        // The honest prover refuses an input outside that argument's table,
        // so `rejects_provers_that_commit_a_false_lookup` plays the prover.
        let key = log_derivative_key();
        assert!(accepts(&key, 3, 9, 9));
        assert!(!accepts(&key, 3, 10, 10));
        assert!(!accepts(&key, 3, 9, 10));
    }

    #[test]
    fn rejects_a_false_evaluation_the_identity_does_not_read() {
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let mut proof = key.prove_fixture(&fixture, &instances).unwrap();
        assert!(key.verify(&instances, &proof));

        // Quotient chunks enter the identity at the evaluation point alone,
        // so only the opening proof stands behind their other evaluations.
        let unread = key.rotations.binary_search(&1).unwrap();
        proof.evaluations.last_mut().unwrap()[unread].value += Fp::ONE;
        assert!(!key.verify(&instances, &proof));
    }

    #[test]
    fn verifier_key_owns_the_masked_fri_policy() {
        let (fixture, instances) = fixture(3, 9, 9);

        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let other_params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT + 1).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let other_key = ReferenceKey::from_fixture_for_test(&fixture, other_params).unwrap();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        assert!(proof.opening.salts_only_tables());
        assert!(key.verify(&instances, &proof));
        assert!(!other_key.verify(&instances, &proof));
        let repeat = key.prove_fixture(&fixture, &instances).unwrap();
        assert_ne!(
            proof.commitments[0].unwrap().root,
            repeat.commitments[0].unwrap().root
        );
    }

    #[test]
    fn masked_proving_refuses_queries_the_masks_cannot_cover() {
        let (fixture, _) = fixture(3, 9, 9);
        let proves = |queries| {
            let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, queries).unwrap();
            ReferenceKey::from_fixture_for_test(&fixture, params).is_some()
        };
        // The 28th query exceeds the folding blinder budget.
        assert!(proves(27));
        assert!(!proves(28));
    }

    #[test]
    fn masked_proving_draws_and_uses_entropy_for_every_mask_and_salt() {
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        // Prove from a fixed stream, optionally inverting one of its bytes,
        // and count the bytes that the prover draws.
        let prove = |inverted: Option<usize>| {
            let mut drawn = 0;
            let mut stream = |output: &mut [u8]| {
                for byte in output {
                    *byte = (drawn as u64)
                        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                        .to_le_bytes()[7];
                    if inverted == Some(drawn) {
                        *byte = !*byte;
                    }
                    drawn += 1;
                }
            };
            let proof = key.prove(&fixture, &instances, &mut stream);
            (format!("{:?}", proof.unwrap()), drawn)
        };
        let (honest, drawn) = prove(None);

        // One mask per row for each committed column and for each boundary
        // between quotient chunks, a mask of full degree for the folding, and
        // a salt for each leaf of the four input trees. The composition tree
        // has none.
        let layout = &key.layout;
        let columns = layout.lookup_products.end - layout.advice.start;
        let boundaries = 2 * key.degree - 2;
        let masks = (columns + boundaries + 2) * key.rows;
        let domain = params.degree_bound() << BLOWUP_LOG;
        let salts = 4 * domain;
        assert_eq!(drawn, masks * 64 + salts * crate::plonk::fri::SALT_BYTES);

        // Every sampled byte reaches a commitment.
        for inverted in (0..drawn).step_by(drawn / 64 + 1) {
            assert_ne!(prove(Some(inverted)).0, honest, "byte {inverted}");
        }
    }

    /// The transcript binds every message of the PLONK rounds, so no single
    /// edit of a root, a width, or a claimed evaluation leaves a proof valid.
    #[test]
    fn rejects_every_single_edit_of_the_plonk_messages() {
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let proof = key.prove_fixture(&fixture, &instances).unwrap();
        assert!(key.verify(&instances, &proof));

        let mut edits = 0;
        let mut rejects = |edit: &dyn Fn(&mut ReferenceProof)| {
            let mut edited = proof.clone();
            edit(&mut edited);
            assert!(!key.verify(&instances, &edited), "edit {edits}");
            edits += 1;
        };
        for batch in 0..proof.commitments.len() {
            let next = proof.commitments[(batch + 1) % proof.commitments.len()].unwrap();
            assert_ne!(next.root, proof.commitments[batch].unwrap().root);
            rejects(&|proof| proof.commitments[batch].as_mut().unwrap().root = next.root);
            rejects(&|proof| proof.commitments[batch].as_mut().unwrap().width += 1);
            rejects(&|proof| proof.commitments[batch] = None);
        }
        for column in 0..proof.evaluations.len() {
            for point in 0..proof.evaluations[column].len() {
                rejects(&|proof| proof.evaluations[column][point].value += Fp::ONE);
                rejects(&|proof| proof.evaluations[column][point].point += Fp::ONE);
            }
            rejects(&|proof| {
                proof.evaluations[column].pop();
            });
        }
        rejects(&|proof| {
            proof.evaluations.pop();
        });
        rejects(&|proof| proof.evaluations.swap(0, 1));
        assert!(edits > 100, "{edits}");

        // The same proof does not verify for another public input.
        assert!(!key.verify(&[vec![Fp::from(10)]], &proof));
    }

    /// The quotient is one polynomial however the prover evaluates it, so
    /// the limits of a large circuit must leave every proof unchanged.
    #[test]
    fn large_circuit_limits_leave_the_proof_unchanged() {
        let none = QuotientLimits {
            cached_static_values: 0,
            coset_values: 0,
        };
        let prove = |mut key: ReferenceKey, fixture, instances: &[Vec<Fp>], limits| {
            key.quotient_limits = limits;
            let mut masks = |output: &mut [u8]| output.fill(7);
            let proof = key.prove(fixture, instances, &mut masks).unwrap();
            assert!(key.verify(instances, &proof));
            let workspace = key.quotient_workspace.0[1].get().unwrap();
            let cached = !workspace.cosets[0].static_columns.is_empty();
            (format!("{proof:?}"), workspace.period, cached)
        };

        // Masks of one row each, which double the degree bound.
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = || ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let rows = key().rows;
        let (proof, period, cached) = prove(key(), &fixture, &instances, QuotientLimits::default());
        assert!(cached && period == 2 * rows);
        assert_eq!(
            prove(key(), &fixture, &instances, none),
            (proof, rows, false)
        );

        // Short masks with a bound that is not a power of two.
        let circuit = Square {
            input: Value::known(Fp::ZERO),
            output: Value::known(Fp::ZERO),
        };
        let instances = vec![vec![Fp::ZERO]];
        let fixture = MockProver::run(COMPACT_ROW_LOG, &circuit, instances.clone()).unwrap();
        let params = FriParameters::from_bounds(2432, 18, 33).unwrap();
        let key = || {
            ReferenceKey::from_fixture(&fixture, params, 256, 128, LookupArgument::LogDerivative)
                .unwrap()
        };
        let rows = key().rows;
        let (proof, period, cached) = prove(key(), &fixture, &instances, QuotientLimits::default());
        assert!(cached && period == 2 * rows);
        assert_eq!(
            prove(key(), &fixture, &instances, none),
            (proof, rows, false)
        );
    }

    /// What a prover can commit as a logarithmic-derivative lookup when an
    /// input is not in the table. No choice satisfies all three constraints.
    #[derive(Clone, Copy, Debug)]
    enum Forgery {
        /// Leave the input out of the multiplicities.
        Skip,
        /// Count the input at a table row that holds another value.
        Credit,
        /// Leave it out, and end the running sum at zero regardless.
        Close,
        /// Leave it out, and start the running sum where it will end at zero.
        Shift,
    }

    impl Forgery {
        const ALL: [Self; 4] = [Self::Skip, Self::Credit, Self::Close, Self::Shift];

        /// The one constraint that the forgery fails.
        fn breaks(self) -> &'static str {
            match self {
                Self::Skip | Self::Credit => "lookup end",
                Self::Close => "lookup step",
                Self::Shift => "lookup start",
            }
        }

        /// Count each input at the first table row with its value. The
        /// honest prover does the same, and refuses an input without one.
        fn counts(self, key: &ReferenceKey, rows: &[Vec<Fp>]) -> Vec<Vec<Fp>> {
            // The fixture's tuples are one column wide, so the challenge
            // that compresses them does not enter their values.
            let (lookups, _) = key.prepare_lookups(rows, Fp::ONE).unwrap();
            let stray = matches!(self, Self::Credit).then_some(0);
            lookups
                .iter()
                .map(|lookup| {
                    let mut first = BTreeMap::new();
                    for (row, value) in lookup.table.iter().enumerate() {
                        first.entry(*value).or_insert(row);
                    }
                    let mut counts = vec![Fp::ZERO; key.rows];
                    for input in &lookup.inputs {
                        if let Some(row) = first.get(input).copied().or(stray) {
                            counts[row] += Fp::ONE;
                        }
                    }
                    counts
                })
                .collect()
        }

        /// The running sum of one lookup over the committed multiplicities.
        fn running_sum(
            self,
            key: &ReferenceKey,
            counts: &[Fp],
            lookup: &LookupValues,
            beta: Fp,
        ) -> Vec<Fp> {
            let mut sums = vec![Fp::ZERO; key.rows];
            for row in 0..key.active_rows {
                let input = (lookup.inputs[row] + beta).invert().unwrap();
                let table = (lookup.table[row] + beta).invert().unwrap();
                sums[row + 1] = sums[row] + input - counts[row] * table;
            }
            let end = sums[key.active_rows];
            match self {
                Self::Skip | Self::Credit => {}
                Self::Close => sums[key.active_rows] = Fp::ZERO,
                Self::Shift => {
                    for sum in &mut sums[..=key.active_rows] {
                        *sum -= end;
                    }
                }
            }
            sums
        }
    }

    /// The honest copy products, and the forgery's running sum for each
    /// lookup of a logarithmic-derivative key.
    fn forged_products(
        key: &ReferenceKey,
        rows: &[Vec<Fp>],
        lookups: &[LookupValues],
        beta: Fp,
        gamma: Fp,
        forgery: Forgery,
    ) -> Option<Vec<Vec<Fp>>> {
        let mut products = key.products(rows, &[], beta, gamma)?;
        let counts = &rows[key.layout.lookup_counts.clone()];
        products.extend(
            lookups
                .iter()
                .zip(counts)
                .map(|(lookup, counts)| forgery.running_sum(key, counts, lookup, beta)),
        );
        Some(products)
    }

    /// The rows an honest prover commits for a fixture. A test may rewrite
    /// them and then evaluate every constraint on every row.
    struct Trace<'a> {
        key: &'a ReferenceKey,
        rows: Vec<Vec<Fp>>,
        lookups: Vec<LookupValues>,
        challenges: Challenges,
    }

    impl<'a> Trace<'a> {
        fn new(key: &'a ReferenceKey, fixture: &MockProver<Fp>, instances: &[Vec<Fp>]) -> Self {
            Self::with_counts(key, fixture, instances, |rows| {
                key.lookup_multiplicities(rows).unwrap()
            })
        }

        /// The trace of a prover that commits `counts` as the multiplicity
        /// columns of a logarithmic-derivative key.
        fn with_counts(
            key: &'a ReferenceKey,
            fixture: &MockProver<Fp>,
            instances: &[Vec<Fp>],
            counts: impl FnOnce(&[Vec<Fp>]) -> Vec<Vec<Fp>>,
        ) -> Self {
            let [theta, beta, gamma, y] =
                [1, 2, 3, 4].map(|seed| Fp::from_uniform_bytes(&[seed; 64]));
            let fixture = fixture.plonk_fixture();
            let advice: Vec<Vec<Fp>> = fixture.advice().map(Iterator::collect).collect();
            let mut rows = key.known_rows(instances).unwrap();
            rows.extend(advice);
            if key.lookup_argument == LookupArgument::LogDerivative {
                let counts = counts(&rows);
                rows.extend(counts);
            }
            let (lookups, permuted) = key.prepare_lookups(&rows, theta).unwrap();
            rows.extend(permuted);
            let mut trace = Self {
                key,
                rows,
                lookups,
                challenges: Challenges {
                    theta,
                    beta,
                    gamma,
                    y,
                },
            };
            trace.fill_products();
            trace
        }

        /// Recompute the copy and lookup products from the other columns. A
        /// running sum follows its recurrence wherever that leaves it.
        fn fill_products(&mut self) {
            let key = self.key;
            let Challenges { beta, gamma, .. } = self.challenges;
            self.rows.truncate(key.layout.copy_products.start);
            let products = match key.lookup_argument {
                LookupArgument::Permutation => key.products(&self.rows, &self.lookups, beta, gamma),
                LookupArgument::LogDerivative => {
                    forged_products(key, &self.rows, &self.lookups, beta, gamma, Forgery::Skip)
                }
            };
            self.rows.extend(products.unwrap());
        }

        /// The constraints that fail on some row.
        fn broken(&self) -> Vec<&'static str> {
            let key = self.key;
            let emits = match key.lookup_argument {
                LookupArgument::Permutation => CONSTRAINTS.len(),
                LookupArgument::LogDerivative => CONSTRAINTS.len() - 2,
            };
            let mut failed = [false; CONSTRAINTS.len()];
            let mut x = Fp::ONE;
            for row in 0..key.rows {
                let mut emitted = 0;
                key.constraints(
                    x,
                    &self.challenges,
                    |column, rotation| self.rows[column][shifted_index(row, rotation, 1, key.rows)],
                    |term| {
                        failed[emitted] |= term != Fp::ZERO;
                        emitted += 1;
                    },
                );
                assert_eq!(emitted, emits);
                x *= key.domain.get_omega();
            }
            let names = CONSTRAINTS.into_iter().zip(failed);
            names
                .filter_map(|(name, failed)| failed.then_some(name))
                .collect()
        }
    }

    /// The prover and verifier share `constraints`, so an omitted constraint
    /// would go unnoticed by both. Exercise every identity on altered traces.
    #[test]
    fn detects_each_constraint_on_altered_traces() {
        let (fixture, instances) = fixture(3, 9, 9);
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture, params).unwrap();
        let honest = || Trace::new(&key, &fixture, &instances);
        assert!(honest().broken().is_empty());

        // Assignments the mock prover rejects for one reason each.
        let broken = |input, output, public| {
            let (fixture, instances) = self::fixture(input, output, public);
            Trace::new(&key, &fixture, &instances).broken()
        };
        let (outside, squared) = (TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        assert_eq!(broken(3, 10, 10), ["gate"]);
        assert_eq!(broken(3, 9, 10), ["copy end"]);
        assert_eq!(broken(outside, squared, squared), ["lookup order"]);

        let layout = &key.layout;
        assert_eq!(layout.copy_products.len(), 2);
        let copy = layout.copy_products.start;
        let lookup = layout.lookup_products.start;
        let (permuted_input, permuted_table) =
            (layout.lookup_inputs.start, layout.lookup_tables.start);

        // A zero product satisfies its homogeneous recurrence but fails both
        // its initial or chain boundary and its terminal normalization.
        let mut trace = honest();
        trace.rows[copy].fill(Fp::ZERO);
        trace.rows[copy + 1].fill(Fp::ZERO);
        assert_eq!(trace.broken(), ["copy start", "copy end"]);
        let mut trace = honest();
        trace.rows[copy + 1].fill(Fp::ZERO);
        assert_eq!(trace.broken(), ["copy end", "copy chain"]);
        let mut trace = honest();
        trace.rows[lookup].fill(Fp::ZERO);
        assert_eq!(trace.broken(), ["lookup start", "lookup end"]);

        // A wrong value away from the first and last rows breaks only steps.
        let steps = [
            (copy, "copy step 0"),
            (copy + 1, "copy step 1"),
            (lookup, "lookup step"),
        ];
        for (column, step) in steps {
            let mut trace = honest();
            trace.rows[column][key.active_rows / 2] += Fp::ONE;
            assert_eq!(trace.broken(), [step]);
        }

        // The permuted table agrees with itself on every row, but it is not
        // a permutation of the inputs, so the product does not return to one.
        let mut trace = honest();
        trace.rows[permuted_input] = trace.rows[permuted_table].clone();
        trace.fill_products();
        assert_eq!(trace.broken(), ["lookup end"]);

        // Exchange the first table entry with a later one. The input repeats
        // on that later row, so only the first row has to match the table.
        let mut trace = honest();
        trace.rows[permuted_table].swap(0, key.active_rows - 2);
        trace.fill_products();
        assert_eq!(trace.broken(), ["lookup first"]);
    }

    /// The logarithmic-derivative lookup on altered traces. Its honest
    /// prover refuses an input outside the table, so the traces come from
    /// provers that commit an argument for one anyway.
    #[test]
    fn detects_each_log_derivative_constraint_on_altered_traces() {
        let key = log_derivative_key();
        let (valid, instances) = fixture(3, 9, 9);
        let honest = Trace::new(&key, &valid, &instances);
        assert!(honest.broken().is_empty());
        // The test's own multiplicities and running sum are the prover's
        // wherever the prover has any.
        let counts = key.layout.lookup_counts.start;
        assert_eq!(
            Forgery::Skip.counts(&key, &honest.rows[..counts]),
            [honest.rows[counts].clone()]
        );
        let Challenges { beta, gamma, .. } = honest.challenges;
        assert_eq!(
            key.products(&honest.rows[..counts + 1], &honest.lookups, beta, gamma),
            Some(honest.rows[key.layout.copy_products.start..].to_vec())
        );

        // The gate and the copy fail as they do under the other argument.
        let broken = |input, output, public| {
            let (fixture, instances) = self::fixture(input, output, public);
            Trace::new(&key, &fixture, &instances).broken()
        };
        assert_eq!(broken(3, 10, 10), ["gate"]);
        assert_eq!(broken(3, 9, 10), ["copy end"]);

        let (outside, squared) = (TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        let (invalid, outside_instances) = fixture(outside, squared, squared);
        assert!(invalid.verify().is_err());
        let sum = key.layout.lookup_products.start;
        for forgery in Forgery::ALL {
            let mut trace = Trace::with_counts(&key, &invalid, &outside_instances, |rows| {
                forgery.counts(&key, rows)
            });
            let lookup = &trace.lookups[0];
            trace.rows[sum] = forgery.running_sum(&key, &trace.rows[counts], lookup, beta);
            assert_eq!(trace.broken(), [forgery.breaks()], "{forgery:?}");
        }

        // Altered columns of the valid witness. A zero sum with zero
        // multiplicities steps nowhere, and a multiplicity moved to another
        // table row leaves a sum that does not return to zero.
        let mut trace = Trace::new(&key, &valid, &instances);
        trace.rows[sum][key.active_rows / 2] += Fp::ONE;
        assert_eq!(trace.broken(), ["lookup step"]);
        let mut trace = Trace::new(&key, &valid, &instances);
        trace.rows[counts].fill(Fp::ZERO);
        trace.rows[sum].fill(Fp::ZERO);
        assert_eq!(trace.broken(), ["lookup step"]);
        let mut trace = Trace::new(&key, &valid, &instances);
        trace.rows[counts].swap(3, 4);
        trace.fill_products();
        assert_eq!(trace.broken(), ["lookup end"]);
    }

    /// The verifier rejects each of those provers. `prove_with` runs every
    /// round of the honest prover around the forged columns.
    #[test]
    fn rejects_provers_that_commit_a_false_lookup() {
        let key = log_derivative_key();
        let prove = |fixture: &MockProver<Fp>, instances: &[Vec<Fp>], forgery: Forgery| {
            let mut masks = |output: &mut [u8]| output.fill(7);
            key.prove_with(
                fixture,
                instances,
                &mut masks,
                |key, rows| Some(forgery.counts(key, rows)),
                |key, rows, lookups, beta, gamma| {
                    forged_products(key, rows, lookups, beta, gamma, forgery)
                },
            )
            .unwrap()
        };
        // With a valid witness the forger's columns are the honest ones.
        let (valid, instances) = fixture(3, 9, 9);
        let mut masks = |output: &mut [u8]| output.fill(7);
        let honest = key.prove(&valid, &instances, &mut masks).unwrap();
        let replayed = prove(&valid, &instances, Forgery::Skip);
        assert_eq!(replayed.to_bytes(), honest.to_bytes());
        assert!(key.verify(&instances, &replayed));

        let (outside, squared) = (TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        let (invalid, instances) = fixture(outside, squared, squared);
        assert!(key.prove(&invalid, &instances, &mut masks).is_none());
        for forgery in Forgery::ALL {
            let proof = prove(&invalid, &instances, forgery);
            assert!(!key.verify(&instances, &proof), "{forgery:?}");
        }
    }

    #[test]
    fn rejects_a_zero_terminal_copy_product_at_an_exceptional_challenge() {
        let (invalid, instances) = fixture(3, 9, 10);
        assert!(invalid.verify().is_err());
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture(3, 9, 9).0, params).unwrap();
        let mut trace = Trace::new(&key, &invalid, &instances);
        let beta = Fp::from(12345);
        let mut omega_power = Fp::ONE;

        for row in 0..key.active_rows {
            for (label, &(kind, column)) in key.cs.copy_columns.iter().enumerate() {
                let value = trace.rows[key.layout.column(kind, column)][row];
                let gamma = -(value + beta * Fp::DELTA.pow_vartime([label as u64]) * omega_power);
                trace.challenges.beta = beta;
                trace.challenges.gamma = gamma;
                trace.rows.truncate(key.layout.copy_products.start);
                if let Some(products) = key.products(&trace.rows, &trace.lookups, beta, gamma) {
                    trace.rows.extend(products);
                    if trace.rows[key.layout.copy_products.end - 1][key.active_rows] == Fp::ZERO
                        && trace.broken() == ["copy end"]
                    {
                        return;
                    }
                }
            }
            omega_power *= key.domain.get_omega();
        }
        panic!("expected an invalid copy trace with a zero terminal product");
    }

    #[test]
    fn rejects_a_zero_terminal_lookup_product_at_an_exceptional_challenge() {
        let (invalid, instances) =
            fixture(TABLE_ROWS, TABLE_ROWS * TABLE_ROWS, TABLE_ROWS * TABLE_ROWS);
        assert!(invalid.verify().is_err());
        let params = FriParameters::new(ROW_LOG + 1, BLOWUP_LOG, QUERY_COUNT).unwrap();
        let key = ReferenceKey::from_fixture_for_test(&fixture(3, 9, 9).0, params).unwrap();
        let mut trace = Trace::new(&key, &invalid, &instances);
        let layout = &key.layout;
        trace.rows[layout.lookup_inputs.start] = trace.rows[layout.lookup_tables.start].clone();
        trace.challenges.beta = -trace.lookups[0].inputs[0];
        trace.challenges.gamma = Fp::from(6789);
        trace.fill_products();

        assert_eq!(
            trace.rows[layout.lookup_products.start][key.active_rows],
            Fp::ZERO
        );
        assert_eq!(trace.broken(), ["lookup end"]);
    }
}
