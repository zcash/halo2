//! The constraint system of a verifier key and its canonical byte encoding.
//!
//! A key read from bytes cannot use Halo 2's expression type, whose queries
//! only a constraint system can create. Constraint polynomials are therefore
//! kept as the steps of a stack machine, which also encode without ambiguity.

use core::ops::{Add, Mul, Neg, Sub};
use std::collections::BTreeSet;

use crate::{
    dev::plonk_fixture::{advice_query, fixed_query, instance_query, PlonkLayout},
    plonk::{Any, Expression as Halo2Expression},
};
use blake3::Hasher;
use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

/// Bytes of a field element in its canonical encoding.
pub(crate) const FIELD_BYTES: usize = 32;

/// The values over which a constraint polynomial can be evaluated: field
/// elements at the verifier's point, symbolic polynomial operations in the
/// prover's quotient, and degree bounds.
pub(crate) trait ConstraintValue:
    Clone
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Mul<Fp, Output = Self>
    + Neg<Output = Self>
{
    fn literal(value: Fp) -> Self;
}

impl ConstraintValue for Fp {
    fn literal(value: Fp) -> Self {
        value
    }
}

/// A bound on a degree. Sums take the larger bound and products add them.
#[derive(Clone, Copy)]
pub(crate) struct Degree(pub(crate) usize);

impl Add for Degree {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }
}

impl Sub for Degree {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        self + other
    }
}

impl Mul for Degree {
    type Output = Self;
    #[allow(clippy::suspicious_arithmetic_impl)]
    fn mul(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

impl Mul<Fp> for Degree {
    type Output = Self;
    fn mul(self, _: Fp) -> Self {
        self
    }
}

impl Neg for Degree {
    type Output = Self;
    fn neg(self) -> Self {
        self
    }
}

impl ConstraintValue for Degree {
    fn literal(_: Fp) -> Self {
        Self(0)
    }
}

/// A destination for the bytes of an encoding.
pub(crate) trait Sink {
    fn put(&mut self, bytes: &[u8]);

    fn put_u32(&mut self, value: usize) {
        let value = u32::try_from(value).expect("every encoded count fits 32 bits");
        self.put(&value.to_le_bytes());
    }

    fn put_field(&mut self, value: &Fp) {
        self.put(value.to_repr().as_ref());
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

impl Sink for Hasher {
    fn put(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

/// Reads an encoding from the front of a byte string. Every method returns
/// `None` once the input is too short.
pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(len)?;
        self.0 = tail;
        Some(head)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    pub(crate) fn u32(&mut self) -> Option<usize> {
        let bytes = self.take(size_of::<u32>())?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    }

    /// A count of items that each take at least `item_len` bytes. The bound
    /// keeps a short input from reserving a long vector.
    pub(crate) fn count(&mut self, item_len: usize) -> Option<usize> {
        let count = self.u32()?;
        (count <= self.0.len() / item_len).then_some(count)
    }

    /// A field element, which must be below the modulus.
    pub(crate) fn field(&mut self) -> Option<Fp> {
        let bytes: [u8; FIELD_BYTES] = self.take(FIELD_BYTES)?.try_into().ok()?;
        Fp::from_repr(bytes).into_option()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn kind_tag(kind: Any) -> u8 {
    match kind {
        Any::Fixed => 1,
        Any::Advice => 2,
        Any::Instance => 3,
    }
}

fn tagged_kind(tag: u8) -> Option<Any> {
    match tag {
        1 => Some(Any::Fixed),
        2 => Some(Any::Advice),
        3 => Some(Any::Instance),
        _ => None,
    }
}

/// One step of a constraint polynomial. Operands come first, as in postfix
/// notation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Constant(Fp),
    Query {
        kind: Any,
        column: usize,
        rotation: i32,
    },
    Negate,
    Add,
    Multiply,
    Scale(Fp),
}

const CONSTANT: u8 = 0;
const NEGATE: u8 = 4;
const ADD: u8 = 5;
const MULTIPLY: u8 = 6;
const SCALE: u8 = 7;
const WELL_FORMED: &str = "an expression is checked when it is built";

/// A constraint polynomial over the columns of a circuit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Expression(Vec<Step>);

impl Expression {
    fn from_halo2(expression: &Halo2Expression<Fp>) -> Self {
        let query = |kind, (column, rotation): (usize, i32)| {
            vec![Step::Query {
                kind,
                column,
                rotation,
            }]
        };
        let binary = |step| {
            move |mut left: Vec<Step>, right: Vec<Step>| {
                left.extend(right);
                left.push(step);
                left
            }
        };
        Self(expression.evaluate(
            &|constant| vec![Step::Constant(constant)],
            &|_| unreachable!("selector compression replaces virtual selectors"),
            &|fixed| query(Any::Fixed, fixed_query(fixed)),
            &|advice| query(Any::Advice, advice_query(advice)),
            &|instance| query(Any::Instance, instance_query(instance)),
            &|mut steps| {
                steps.push(Step::Negate);
                steps
            },
            &binary(Step::Add),
            &binary(Step::Multiply),
            &|mut steps, scalar| {
                steps.push(Step::Scale(scalar));
                steps
            },
        ))
    }

    /// Evaluate with the caller's value for each queried column. `stack` is
    /// scratch space that a caller may reuse.
    pub(crate) fn evaluate<T: ConstraintValue>(
        &self,
        stack: &mut Vec<T>,
        at: &impl Fn(Any, usize, i32) -> T,
    ) -> T {
        stack.clear();
        for step in &self.0 {
            let value = match *step {
                Step::Constant(constant) => T::literal(constant),
                Step::Query {
                    kind,
                    column,
                    rotation,
                } => at(kind, column, rotation),
                Step::Negate => -stack.pop().expect(WELL_FORMED),
                Step::Add | Step::Multiply => {
                    let right = stack.pop().expect(WELL_FORMED);
                    let left = stack.pop().expect(WELL_FORMED);
                    if *step == Step::Add {
                        left + right
                    } else {
                        left * right
                    }
                }
                Step::Scale(scalar) => stack.pop().expect(WELL_FORMED) * scalar,
            };
            stack.push(value);
        }
        stack.pop().expect(WELL_FORMED)
    }

    /// The column kind, column index and rotation of each query.
    pub(crate) fn queries(&self) -> impl Iterator<Item = (Any, usize, i32)> + '_ {
        self.0.iter().filter_map(|step| match *step {
            Step::Query {
                kind,
                column,
                rotation,
            } => Some((kind, column, rotation)),
            _ => None,
        })
    }

    /// Whether the steps leave exactly one value and never read an empty
    /// stack. Every other method relies on this.
    fn is_well_formed(&self) -> bool {
        let mut depth = 0_usize;
        for step in &self.0 {
            let (operands, results) = match step {
                Step::Constant(_) | Step::Query { .. } => (0, 1),
                Step::Negate | Step::Scale(_) => (1, 1),
                Step::Add | Step::Multiply => (2, 1),
            };
            if depth < operands {
                return false;
            }
            depth = depth - operands + results;
        }
        depth == 1
    }

    fn encode(&self, sink: &mut impl Sink) {
        sink.put_u32(self.0.len());
        for step in &self.0 {
            match step {
                Step::Constant(constant) => {
                    sink.put(&[CONSTANT]);
                    sink.put_field(constant);
                }
                Step::Query {
                    kind,
                    column,
                    rotation,
                } => {
                    sink.put(&[kind_tag(*kind)]);
                    sink.put_u32(*column);
                    sink.put(&rotation.to_le_bytes());
                }
                Step::Negate => sink.put(&[NEGATE]),
                Step::Add => sink.put(&[ADD]),
                Step::Multiply => sink.put(&[MULTIPLY]),
                Step::Scale(scalar) => {
                    sink.put(&[SCALE]);
                    sink.put_field(scalar);
                }
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Option<Self> {
        let count = reader.count(1)?;
        let mut steps = Vec::with_capacity(count);
        for _ in 0..count {
            steps.push(match reader.u8()? {
                CONSTANT => Step::Constant(reader.field()?),
                NEGATE => Step::Negate,
                ADD => Step::Add,
                MULTIPLY => Step::Multiply,
                SCALE => Step::Scale(reader.field()?),
                tag => Step::Query {
                    kind: tagged_kind(tag)?,
                    column: reader.u32()?,
                    rotation: i32::from_le_bytes(reader.take(4)?.try_into().ok()?),
                },
            });
        }
        let expression = Self(steps);
        expression.is_well_formed().then_some(expression)
    }
}

/// The input and table expressions of one lookup argument.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Lookup {
    pub(crate) inputs: Vec<Expression>,
    pub(crate) table: Vec<Expression>,
}

/// The columns and constraints of a circuit, in the order of its synthesis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Constraints {
    /// The constraint degree, which sets how many copy columns share one
    /// grand product.
    pub(crate) degree: usize,
    pub(crate) num_fixed_columns: usize,
    pub(crate) num_advice_columns: usize,
    pub(crate) num_instance_columns: usize,
    /// Column kind and index for each column of the copy permutation.
    pub(crate) copy_columns: Vec<(Any, usize)>,
    pub(crate) gates: Vec<Expression>,
    pub(crate) lookups: Vec<Lookup>,
}

fn encode_expressions(expressions: &[Expression], sink: &mut impl Sink) {
    sink.put_u32(expressions.len());
    for expression in expressions {
        expression.encode(sink);
    }
}

fn decode_expressions(reader: &mut Reader<'_>) -> Option<Vec<Expression>> {
    // An expression takes its count and at least one step.
    let count = reader.count(size_of::<u32>() + 1)?;
    (0..count).map(|_| Expression::decode(reader)).collect()
}

impl Constraints {
    pub(crate) fn from_layout(layout: &PlonkLayout<Fp>) -> Self {
        let converted = |expressions: &[Halo2Expression<Fp>]| -> Vec<Expression> {
            expressions.iter().map(Expression::from_halo2).collect()
        };
        Self {
            degree: layout.degree,
            num_fixed_columns: layout.num_fixed_columns,
            num_advice_columns: layout.num_advice_columns,
            num_instance_columns: layout.num_instance_columns,
            copy_columns: layout.copy_columns.clone(),
            gates: layout
                .gates
                .iter()
                .flat_map(|gate| converted(gate))
                .collect(),
            lookups: layout
                .lookups
                .iter()
                .map(|lookup| Lookup {
                    inputs: converted(&lookup.inputs),
                    table: converted(&lookup.table),
                })
                .collect(),
        }
    }

    fn expressions(&self) -> impl Iterator<Item = &Expression> {
        let lookups = self
            .lookups
            .iter()
            .flat_map(|lookup| lookup.inputs.iter().chain(&lookup.table));
        self.gates.iter().chain(lookups)
    }

    /// The rotations at which some constraint reads a column.
    pub(crate) fn rotations(&self) -> BTreeSet<i32> {
        self.expressions()
            .flat_map(Expression::queries)
            .map(|(_, _, rotation)| rotation)
            .collect()
    }

    fn column_count(&self, kind: Any) -> usize {
        match kind {
            Any::Fixed => self.num_fixed_columns,
            Any::Advice => self.num_advice_columns,
            Any::Instance => self.num_instance_columns,
        }
    }

    /// Whether every column that the constraints name exists, they name
    /// every advice and instance column, some column carries a value for
    /// each row, each lookup pairs its inputs with table columns, and the
    /// degree is one that the constraints can use.
    ///
    /// An encoding carries the rows of its fixed columns and of its copy
    /// permutation, and nothing for an advice or an instance column. The
    /// degree sets the size of the quotient's domain. Were any of these free
    /// to exceed what the rest of the encoding calls for, a short encoding
    /// could make a key of any size.
    pub(crate) fn is_consistent(&self) -> bool {
        let queried = self
            .expressions()
            .flat_map(Expression::queries)
            .map(|(kind, column, _)| (kind, column));
        let mut unbacked = BTreeSet::new();
        let exist = self
            .copy_columns
            .iter()
            .copied()
            .chain(queried)
            .all(|(kind, column)| {
                if kind != Any::Fixed {
                    unbacked.insert((kind_tag(kind), column));
                }
                column < self.column_count(kind)
            });
        let declared = self
            .num_advice_columns
            .checked_add(self.num_instance_columns);
        // The copy argument needs at least one column in a product.
        (3..=self.required_degree()).contains(&self.degree)
            && exist
            && declared == Some(unbacked.len())
            && (self.num_fixed_columns != 0 || !self.copy_columns.is_empty())
            && self.lookups.iter().all(|lookup| {
                !lookup.inputs.is_empty() && lookup.inputs.len() == lookup.table.len()
            })
    }

    /// The degree that Halo 2 gives these constraints, with every column of
    /// degree one: the largest of the copy argument's three, of each gate,
    /// and of each lookup's product of its widest input and table entries
    /// with two more factors.
    pub(crate) fn required_degree(&self) -> usize {
        let degree = |expression: &Expression| {
            let Degree(degree) = expression.evaluate(&mut Vec::new(), &|_, _, _| Degree(1));
            degree
        };
        let widest =
            |expressions: &[Expression]| expressions.iter().map(degree).max().unwrap_or(0).max(1);
        let lookups = self
            .lookups
            .iter()
            .map(|lookup| 2 + widest(&lookup.inputs) + widest(&lookup.table));
        self.gates
            .iter()
            .map(degree)
            .chain(lookups)
            .fold(3, usize::max)
    }

    pub(crate) fn encode(&self, sink: &mut impl Sink) {
        sink.put_u32(self.degree);
        sink.put_u32(self.num_fixed_columns);
        sink.put_u32(self.num_advice_columns);
        sink.put_u32(self.num_instance_columns);
        sink.put_u32(self.copy_columns.len());
        for &(kind, column) in &self.copy_columns {
            sink.put(&[kind_tag(kind)]);
            sink.put_u32(column);
        }
        encode_expressions(&self.gates, sink);
        sink.put_u32(self.lookups.len());
        for lookup in &self.lookups {
            encode_expressions(&lookup.inputs, sink);
            encode_expressions(&lookup.table, sink);
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Option<Self> {
        let degree = reader.u32()?;
        let num_fixed_columns = reader.u32()?;
        let num_advice_columns = reader.u32()?;
        let num_instance_columns = reader.u32()?;
        let copy_columns = (0..reader.count(1 + size_of::<u32>())?)
            .map(|_| Some((tagged_kind(reader.u8()?)?, reader.u32()?)))
            .collect::<Option<_>>()?;
        let gates = decode_expressions(reader)?;
        // A lookup takes the counts of its two lists.
        let lookups = (0..reader.count(2 * size_of::<u32>())?)
            .map(|_| {
                Some(Lookup {
                    inputs: decode_expressions(reader)?,
                    table: decode_expressions(reader)?,
                })
            })
            .collect::<Option<_>>()?;
        let constraints = Self {
            degree,
            num_fixed_columns,
            num_advice_columns,
            num_instance_columns,
            copy_columns,
            gates,
            lookups,
        };
        constraints.is_consistent().then_some(constraints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ff::Field;

    fn query(kind: Any, column: usize, rotation: i32) -> Step {
        Step::Query {
            kind,
            column,
            rotation,
        }
    }

    #[test]
    fn evaluates_steps_in_postfix_order() {
        // (a - 3 * b) * (-c), read at the rotations 0, 1 and -1.
        let expression = Expression(vec![
            query(Any::Advice, 0, 0),
            query(Any::Advice, 1, 1),
            Step::Scale(Fp::from(3)),
            Step::Negate,
            Step::Add,
            query(Any::Fixed, 0, -1),
            Step::Negate,
            Step::Multiply,
        ]);
        assert!(expression.is_well_formed());
        let at = |kind, column: usize, rotation: i32| match (kind, column, rotation) {
            (Any::Advice, 0, 0) => Fp::from(20),
            (Any::Advice, 1, 1) => Fp::from(4),
            (Any::Fixed, 0, -1) => Fp::from(5),
            _ => unreachable!(),
        };
        assert_eq!(expression.evaluate(&mut Vec::new(), &at), -Fp::from(40));

        let mut bytes = Vec::new();
        expression.encode(&mut bytes);
        let mut reader = Reader(&bytes);
        assert_eq!(Expression::decode(&mut reader), Some(expression));
        assert!(reader.is_empty());
    }

    #[test]
    fn rejects_steps_that_misuse_the_stack() {
        let decode = |steps: Vec<Step>| {
            let mut bytes = Vec::new();
            Expression(steps).encode(&mut bytes);
            Expression::decode(&mut Reader(&bytes))
        };
        let one = Step::Constant(Fp::ONE);
        assert!(decode(vec![one]).is_some());
        // Nothing to return, an operand left over, and an operand missing.
        assert!(decode(vec![]).is_none());
        assert!(decode(vec![one, one]).is_none());
        assert!(decode(vec![one, Step::Add]).is_none());
        assert!(decode(vec![Step::Negate, one]).is_none());
    }

    #[test]
    fn rejects_a_field_element_at_or_above_the_modulus() {
        let mut bytes = Vec::new();
        Expression(vec![Step::Constant(-Fp::ONE)]).encode(&mut bytes);
        assert!(Expression::decode(&mut Reader(&bytes)).is_some());
        // The modulus is one above the largest element.
        let low = bytes.len() - FIELD_BYTES;
        bytes[low] += 1;
        assert!(Expression::decode(&mut Reader(&bytes)).is_none());
    }
}
