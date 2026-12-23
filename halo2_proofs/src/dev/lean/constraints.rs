//! Renders a constraint system's gates and lookup arguments as Lean definitions.
//!
//! The documentation of [the module above](super) states what is rendered. This
//! one gives the reasons.
//!
//! # Expressions
//!
//! The rendering is one line of Lean per [`Expression`] variant, with every binary
//! operation parenthesized, so the emitted polynomial has the shape of the
//! expression tree it came from and can be compared with the circuit's source.
//!
//! A polynomial `x * (1 - x) * ... * (n - 1 - x)`, in that order, is stated as
//! `IsBool x` or `InRange n x`. Each unfolds to the same polynomial being zero,
//! so it names the constraint without changing it.
//!
//! A table is fixed by the circuit, so it is a constant and not cells. A long one
//! is the concatenation of shorter lists, because Lean elaborates a list literal
//! recursively.
//!
//! # Selectors
//!
//! Selectors are fixed by the circuit, not chosen by a witness, so they are not
//! cells of a `Region`.
//!
//! A simple selector can only be multiplied into a polynomial, never added, and at
//! most one may appear in it. A polynomial that uses one therefore has the form
//! `selector * body`, and since a selector is 0 or 1 at every offset, it is zero
//! exactly when `body` is zero at the offsets where the selector is enabled. When
//! every polynomial of a gate has that form with the same simple selector, the gate
//! is therefore rendered as its bodies alone, which is what a proof wants of it.
//!
//! # Where a constraint applies
//!
//! A gate or lookup argument constrains every row of a circuit, and a rendering
//! states it where a region applies it: where the selectors that the region enables
//! and the fixed cells that it assigns switch it on. Which offsets those are is
//! decided where the footprint of a region is, by evaluating the constraint with
//! the region's selectors and fixed values, so the rendering and `MockProver` agree
//! on the constraints that a region is held to.
//!
//! At every other row the constraint is as it is with no selector enabled and
//! every fixed cell zero. A gate must be zero there whatever the advice cells hold,
//! and the inputs of a lookup argument must be constants, which have to be a row of
//! the table: that is stated once for the circuit. A constraint that reads an
//! advice cell there constrains rows that no region switches it on at, where
//! before floor planning there is no cell for it to read, and fails the rendering.
//!
//! # Gates share definitions
//!
//! A chip configured more than once creates each of its gates more than once.
//! Were each a definition, the regions of two configurations would apply
//! different definitions that state the same, their shapes would be different
//! types, and every lemma about one would be restated of the other.
//!
//! Gates are compared by their *statement*, which is all of a definition but its
//! name. The statement names every column, rotation, and selector it reads, so
//! gates of one statement read the same cells, and the simple selector split off
//! a gate is no part of it. Sharing is within a name, as the sharing of
//! namespaces is within a family, so that a definition is never named after a
//! gate of another chip that happens to state the same.
//!
//! A definition is only the predicate, over any region and offset. Where it
//! holds is decided as for a gate of its own: a region applies a shared
//! definition at an offset exactly when it applies one of the gates there. Each
//! such gate states exactly the definition there, so the rendering states of a
//! region what a definition per gate would, once where the region applies
//! several. Sharing therefore changes no statement about a region.
//!
//! Lookup arguments are not shared. One that a selector enables reads it, so
//! its statement names the selector, and the arguments of two configurations of
//! a chip state different things.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

use ff::PrimeFieldBits;

use crate::{
    circuit::footprint::{record::RecordedTable, Constraint, Unguarded},
    dev::util::field_decimal,
    plonk::{ConstraintSystem, Expression},
    poly::Rotation,
};

use super::{output::namespaces, RenderError};

/// The most rows written as one list literal, which Lean elaborates recursively.
const TABLE_LITERAL_ROWS: usize = 128;

/// The field every definition is generic over, and the operations it needs.
///
/// A numeral in `F` is the natural number cast into `F`.
pub(super) const LEAN_VARIABLES: &str =
    "variable {F : Type} [Add F] [Sub F] [Mul F] [Neg F] [NatCast F]\n\
     local instance (n : Nat) : OfNat F n := ⟨((n : Nat) : F)⟩\n";

/// A rendered gate definition or lookup argument, which a region applies.
pub(super) struct Applied {
    /// The Lean name of the `Prop`.
    pub(super) lean_name: String,
    /// What a region calls the `Prop` when it names one application of it: the
    /// gate's Lean name without its namespace, or `lookup` and the lookup's index.
    pub(super) label: String,
    /// The gates that share the definition, or the lookup argument.
    pub(super) constraints: Vec<Constraint>,
    /// A `Prop` covering every row where nothing switches the constraint on.
    pub(super) disabled: Option<String>,
    /// Whether the `Prop` takes the value of each selector at the offset.
    pub(super) takes_selectors: bool,
}

impl Applied {
    /// Applies the `Prop` in the region `region` at `offset`, where the region
    /// enabled exactly `enabled` there.
    pub(super) fn at(&self, region: &str, offset: usize, enabled: &BTreeSet<usize>) -> String {
        let mut out = format!("{} {region} {offset}", self.lean_name);
        if self.takes_selectors {
            let enabled = enabled.iter().map(usize::to_string).collect::<Vec<_>>();
            write!(out, " (enabled [{}])", enabled.join(", ")).unwrap();
        }
        out
    }
}

/// The rendered gates and lookup arguments of a constraint system.
pub(super) struct Constraints {
    /// The Lean definitions.
    pub(super) lean: String,
    /// The gate definitions, in the order of the first gate of each, then the
    /// lookup arguments, in configuration order.
    pub(super) applied: Vec<Applied>,
}

/// One definition, and the gates that share it.
struct GateDefinition<'a> {
    /// The name the gates were configured with.
    name: &'a str,
    /// The definition from its parameters on, which is all of it but its name.
    statement: String,
    /// The indices of the gates, in configuration order.
    gates: Vec<usize>,
    /// The selectors that switch the gates on: the simple selector split off each,
    /// or the selectors that each queries.
    selectors: BTreeSet<usize>,
    /// Whether the statement reads a selector.
    takes_selectors: bool,
}

/// What the expressions rendered so far query, other than advice and fixed cells.
#[derive(Default)]
struct Queried {
    selectors: BTreeSet<usize>,
    instance: bool,
}

/// Renders the gates and lookup arguments of `cs`, whose lookup arguments look
/// their inputs up in `tables`, and which are `unguarded` where nothing switches them
/// on.
///
/// The system is rendered as `configure` produced it, before selector compression.
pub(super) fn render<F: PrimeFieldBits>(
    cs: &ConstraintSystem<F>,
    tables: &[RecordedTable<F>],
    unguarded: &[(Constraint, Unguarded<F>)],
) -> Result<Constraints, RenderError> {
    let unguarded = unguarded.iter().cloned().collect::<BTreeMap<_, _>>();
    let mut out = String::new();
    let mut applied = vec![];

    writeln!(out, "-- Field modulus: {}", F::MODULUS).unwrap();
    out.push_str("-- A constant is a natural number cast into `F`, or the negation of one.\n");
    out.push_str("\nsection Constraints\n");
    out.push_str(LEAN_VARIABLES);

    let table_names = lean_names(tables.iter().map(|table| table.name.as_str()), "table");
    let table_rows = tables
        .iter()
        .map(TableRows::new)
        .collect::<Result<Vec<_>, _>>()?;
    // Each table loads fixed columns of its own.
    let mut table_of_column = BTreeMap::new();
    for (index, table) in table_rows.iter().enumerate() {
        for column in &table.columns {
            table_of_column.entry(*column).or_insert(index);
        }
    }
    for (index, ((table, name), rows)) in
        tables.iter().zip(&table_names).zip(&table_rows).enumerate()
    {
        writeln!(
            out,
            "\n/-- Table {index}: {}.{} One row per line, over fixed column {}. -/",
            doc_text(&table.name),
            namespaces(&table.namespaces),
            rows.columns
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        )
        .unwrap();
        let row_type = vec!["F"; rows.columns.len().max(1)].join(" × ");
        let literal = |rows: &[Vec<F>]| {
            let rows = rows
                .iter()
                .map(|row| format!("  {}", tuple(&row.iter().map(constant).collect::<Vec<_>>())))
                .collect::<Vec<_>>();
            format!("[\n{}\n]", rows.join(",\n"))
        };
        if rows.rows.len() <= TABLE_LITERAL_ROWS {
            writeln!(
                out,
                "def Table.{name} : List ({row_type}) := {}",
                literal(&rows.rows)
            )
            .unwrap();
        } else {
            // Lean elaborates a list literal recursively, so a long table is the
            // concatenation of shorter literals.
            let mut parts = vec![];
            for (part, rows) in rows.rows.chunks(TABLE_LITERAL_ROWS).enumerate() {
                let start = part * TABLE_LITERAL_ROWS;
                writeln!(
                    out,
                    "def Table.{name}.rows{start} : List ({row_type}) := {}\n",
                    literal(rows)
                )
                .unwrap();
                parts.push(format!("Table.{name}.rows{start}"));
            }
            writeln!(
                out,
                "def Table.{name} : List ({row_type}) :=\n  {}",
                parts.join(" ++\n  ")
            )
            .unwrap();
        }
    }

    let mut gates: Vec<GateDefinition<'_>> = vec![];
    for (gate_index, gate) in cs.gates.iter().enumerate() {
        // Either every polynomial is `selector * body` for one simple selector, and
        // the gate is its bodies, or the gate is its polynomials as configured.
        let split = gate
            .polynomials()
            .iter()
            .map(split_simple_selector)
            .collect::<Option<Vec<_>>>()
            .filter(|split| split.iter().all(|(selector, _)| *selector == split[0].0));
        let (selectors, polynomials): (BTreeSet<usize>, Vec<Expression<F>>) = match split {
            Some(split) if !split.is_empty() => (
                BTreeSet::from([split[0].0]),
                split.into_iter().map(|(_, body)| body).collect(),
            ),
            Some(_) | None => (
                gate.queried_selectors().iter().map(|s| s.0).collect(),
                gate.polynomials().to_vec(),
            ),
        };
        let described = || format!("gate {gate_index} ({})", gate.name());
        match unguarded.get(&Constraint::Gate(gate_index)) {
            Some(Unguarded::Constants(values)) if values.iter().all(|v| *v == F::ZERO) => (),
            Some(_) | None => {
                return Err(RenderError::UnguardedConstraint {
                    constraint: described(),
                })
            }
        }

        let mut queried = Queried::default();
        let constraint_names = lean_names(gate.constraint_names().iter().copied(), "constraint");
        let mut fields = String::new();
        for (polynomial, name) in polynomials.iter().zip(&constraint_names) {
            let constraint = match range_check(polynomial) {
                Some((2, word)) => format!("IsBool {}", argument(word, &mut queried)),
                Some((range, word)) => {
                    format!("InRange {range} {}", argument(word, &mut queried))
                }
                None => format!(
                    "{} = {}",
                    expression(polynomial, "r", "offset", &mut queried),
                    constant(&F::ZERO)
                ),
            };
            writeln!(fields, "  {name} :\n    {constraint}").unwrap();
        }
        if queried.instance {
            return Err(RenderError::InstanceQuery {
                constraint: described(),
            });
        }
        let takes_selectors = !queried.selectors.is_empty();
        let statement = format!("{} : Prop where\n{fields}", parameters(takes_selectors));

        // The statement reads the cells and the selectors it names, so gates of
        // one statement read the same, and differ at most in the selector that
        // was split off each. A region applies the definition wherever it applies
        // any of the gates.
        let shared = gates
            .iter_mut()
            .find(|shared| shared.name == gate.name() && shared.statement == statement);
        match shared {
            Some(shared) => {
                shared.gates.push(gate_index);
                shared.selectors.extend(selectors);
            }
            None => gates.push(GateDefinition {
                name: gate.name(),
                statement,
                gates: vec![gate_index],
                selectors,
                takes_selectors,
            }),
        }
    }

    let gate_names = lean_names(gates.iter().map(|gate| gate.name), "gate");
    for (gate, gate_name) in gates.into_iter().zip(gate_names) {
        let indices = gate
            .gates
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "\n/-- {} {indices}: {}. Applies {}. -/",
            if gate.gates.len() == 1 {
                "Gate"
            } else {
                "Gates"
            },
            doc_text(gate.name),
            applies(&gate.selectors),
        )
        .unwrap();
        write!(out, "structure Gate.{gate_name} {}", gate.statement).unwrap();
        applied.push(Applied {
            lean_name: format!("Gate.{gate_name}"),
            label: gate_name
                .trim_start_matches('«')
                .trim_end_matches('»')
                .to_owned(),
            constraints: gate.gates.into_iter().map(Constraint::Gate).collect(),
            disabled: None,
            takes_selectors: gate.takes_selectors,
        });
    }

    for (lookup_index, lookup) in cs.lookups.iter().enumerate() {
        let mut queried = Queried::default();
        let inputs = lookup
            .input_expressions
            .iter()
            .map(|input| expression(input, "r", "offset", &mut queried))
            .collect::<Vec<_>>();
        if queried.instance {
            return Err(RenderError::InstanceQuery {
                constraint: format!("lookup {lookup_index}"),
            });
        }

        // Each input is looked up in one column of a table, and the table is the
        // one that loads those columns.
        let without_table = || RenderError::LookupWithoutTable {
            lookup: lookup_index,
        };
        let lookup_columns = lookup
            .table_expressions
            .iter()
            .map(|table| match table {
                Expression::Fixed(query) if query.rotation == Rotation::cur() => {
                    Ok(query.column_index)
                }
                _ => Err(without_table()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let table_index = lookup_columns
            .iter()
            .map(|column| table_of_column.get(column).copied())
            .reduce(|table, other| table.filter(|_| table == other))
            .flatten()
            .ok_or_else(without_table)?;
        let (table_name, table) = (&table_names[table_index], &table_rows[table_index]);
        let row = table
            .columns
            .iter()
            .map(|column| format!("fixed{column}"))
            .collect::<Vec<_>>();

        // Where nothing switches the lookup on, its inputs are constants, which must
        // be a row of the table.
        let constants = match unguarded.get(&Constraint::Lookup(lookup_index)) {
            Some(Unguarded::Constants(values)) => values,
            Some(Unguarded::ReadsCells) | None => {
                return Err(RenderError::UnguardedConstraint {
                    constraint: format!("lookup {lookup_index}"),
                })
            }
        };
        let in_table = |inputs: Vec<String>| {
            let columns = inputs
                .into_iter()
                .zip(&lookup_columns)
                .map(|(input, column)| format!("{input} = fixed{column}"));
            format!(
                "∃ {} : F, {}",
                row.join(" "),
                all([format!("{} ∈ Table.{table_name}", tuple(&row))]
                    .into_iter()
                    .chain(columns))
            )
        };

        let takes_selectors = !queried.selectors.is_empty();
        writeln!(
            out,
            "\n/-- Lookup {lookup_index}: the inputs at `offset` are in a row of the table. Applies {}. -/",
            applies(&queried.selectors),
        )
        .unwrap();
        writeln!(
            out,
            "def Lookup.lookup{lookup_index} {} : Prop :=\n  {}",
            parameters(takes_selectors),
            in_table(inputs),
        )
        .unwrap();
        writeln!(
            out,
            "\n/-- Lookup {lookup_index} where none of its selectors is enabled: its inputs are constants. -/",
        )
        .unwrap();
        writeln!(
            out,
            "def Lookup.lookup{lookup_index}.disabled : Prop :=\n  {}",
            in_table(constants.iter().map(constant).collect()),
        )
        .unwrap();
        applied.push(Applied {
            lean_name: format!("Lookup.lookup{lookup_index}"),
            label: format!("lookup{lookup_index}"),
            constraints: vec![Constraint::Lookup(lookup_index)],
            disabled: Some(format!("Lookup.lookup{lookup_index}.disabled (F := F)")),
            takes_selectors,
        });
    }

    out.push_str("\nend Constraints\n");
    Ok(Constraints { lean: out, applied })
}

/// Describes what switches a gate or lookup argument on.
fn applies(selectors: &BTreeSet<usize>) -> String {
    if selectors.is_empty() {
        "where the fixed cells of a region switch it on".to_owned()
    } else {
        format!(
            "where a region enables selector {}",
            selectors
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(" or "),
        )
    }
}

/// The parameters of a gate or lookup definition.
fn parameters(takes_selectors: bool) -> String {
    if takes_selectors {
        "(r : Region F) (offset : Int) (sel : Nat → F)".to_owned()
    } else {
        "(r : Region F) (offset : Int)".to_owned()
    }
}

/// Renders values as a tuple, or as the value alone when there is one.
pub(super) fn tuple(row: &[String]) -> String {
    match row {
        [value] => value.clone(),
        row => format!("({})", row.join(", ")),
    }
}

/// A table as rows of values, over its fixed columns in ascending order.
struct TableRows<F> {
    columns: Vec<usize>,
    rows: Vec<Vec<F>>,
}

impl<F: PrimeFieldBits> TableRows<F> {
    /// The rows that a table loaded. Every column of a table has a known value at
    /// every offset.
    fn new(table: &RecordedTable<F>) -> Result<Self, RenderError> {
        let (columns, rows) = table.rows();
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(offset, row)| {
                row.into_iter()
                    .zip(&columns)
                    .map(|(value, column)| {
                        value.ok_or(RenderError::UnknownTableValue {
                            table: table.name.clone(),
                            column: *column,
                            offset,
                        })
                    })
                    .collect()
            })
            .collect::<Result<_, _>>()?;
        Ok(TableRows { columns, rows })
    }
}

/// Splits `selector * body` into a simple selector's index and `body`.
///
/// The selector is the leftmost factor of a product, which is where
/// `Constraints::with_selector` and `selector * body` both put it.
fn split_simple_selector<F: PrimeFieldBits>(
    polynomial: &Expression<F>,
) -> Option<(usize, Expression<F>)> {
    match polynomial {
        Expression::Product(left, right) => match &**left {
            Expression::Selector(selector) if selector.is_simple() => {
                Some((selector.0, (**right).clone()))
            }
            left => split_simple_selector(left).map(|(selector, left)| {
                (selector, Expression::Product(Box::new(left), right.clone()))
            }),
        },
        _ => None,
    }
}

/// Renders an expression as Lean arithmetic over the cells of `region` at `offset`,
/// and adds the selectors and the instance columns that it queries to `queried`.
///
/// A selector is read from `sel`. A rendering with an instance query is rejected.
fn expression<F: PrimeFieldBits>(
    expression: &Expression<F>,
    region: &str,
    offset: &str,
    queried: &mut Queried,
) -> String {
    match expression {
        Expression::Constant(value) => constant(value),
        Expression::Selector(selector) => {
            queried.selectors.insert(selector.0);
            format!("sel {}", selector.0)
        }
        Expression::Fixed(query) => format!(
            "{region}.fixed {} {}",
            query.column_index,
            rotated(offset, query.rotation)
        ),
        Expression::Advice(query) => format!(
            "{region}.advice {} {}",
            query.column_index,
            rotated(offset, query.rotation)
        ),
        Expression::Instance(query) => {
            queried.instance = true;
            format!(
                "instances {} {}",
                query.column_index,
                rotated(offset, query.rotation)
            )
        }
        Expression::Negated(inner) => {
            format!("(-{})", self::expression(inner, region, offset, queried))
        }
        Expression::Sum(left, right) => {
            let left = self::expression(left, region, offset, queried);
            match &**right {
                Expression::Negated(right) => format!(
                    "({left} - {})",
                    self::expression(right, region, offset, queried)
                ),
                right => format!(
                    "({left} + {})",
                    self::expression(right, region, offset, queried)
                ),
            }
        }
        Expression::Product(left, right) => {
            let left = self::expression(left, region, offset, queried);
            format!(
                "({left} * {})",
                self::expression(right, region, offset, queried)
            )
        }
        Expression::Scaled(inner, scalar) => format!(
            "({} * {})",
            self::expression(inner, region, offset, queried),
            constant(scalar)
        ),
    }
}

/// Matches the polynomial `word * (1 - word) * ... * (range - 1 - word)`, built in
/// exactly that order, returning `range` and `word`.
///
/// `IsBool` and `InRange` unfold to that polynomial, factor for factor, so naming
/// a match states what the polynomial did. Multiplication is not assumed to
/// commute, so the same factors in another order are not a match.
fn range_check<F: PrimeFieldBits>(polynomial: &Expression<F>) -> Option<(u64, &Expression<F>)> {
    let Expression::Product(left, right) = polynomial else {
        return None;
    };
    let Expression::Sum(bound, word) = &**right else {
        return None;
    };
    let (Expression::Constant(bound), Expression::Negated(word)) = (&**bound, &**word) else {
        return None;
    };
    let text = |expression: &Expression<F>| {
        self::expression(expression, "r", "offset", &mut Queried::default())
    };
    let same = |other: &Expression<F>| text(other) == text(word);
    let range = match range_check(left) {
        Some((range, inner)) if same(inner) => range,
        Some(_) | None if same(left) => 1,
        Some(_) | None => return None,
    };
    (*bound == F::from(range)).then_some((range + 1, &**word))
}

/// Renders an expression as the argument of a function.
fn argument<F: PrimeFieldBits>(word: &Expression<F>, queried: &mut Queried) -> String {
    let word = expression(word, "r", "offset", queried);
    if word.starts_with('(') || !word.contains(' ') {
        word
    } else {
        format!("({word})")
    }
}

/// Renders a field constant in the shortest of the forms that denote it.
///
/// A constant is a short numeral, the negation of one, a power of two, the negation
/// of one, or failing those its canonical representative in full. The negation of
/// `n` is the representative `p - n`, so each form denotes the same field element.
pub(super) fn constant<F: PrimeFieldBits>(value: &F) -> String {
    let negated = -*value;
    if let Some(numeral) = short_numeral(value) {
        numeral
    } else if let Some(numeral) = short_numeral(&negated) {
        format!("(-{numeral})")
    } else if let Some(exponent) = power_of_two(value) {
        format!("((2 ^ {exponent} : Nat) : F)")
    } else if let Some(exponent) = power_of_two(&negated) {
        format!("(-((2 ^ {exponent} : Nat) : F))")
    } else {
        field_decimal(value)
    }
}

/// The canonical representative of `value`, if it has at most ten digits.
fn short_numeral<F: PrimeFieldBits>(value: &F) -> Option<String> {
    Some(field_decimal(value)).filter(|decimal| decimal.len() <= 10)
}

/// The exponent `k` for which `value` is `2^k`, if there is one below the modulus.
fn power_of_two<F: PrimeFieldBits>(value: &F) -> Option<u32> {
    let mut power = F::ONE;
    for exponent in 0..F::NUM_BITS {
        if power == *value {
            return Some(exponent);
        }
        power = power.double();
    }
    None
}

/// Renders the offset a query reads, relative to `offset`.
fn rotated(offset: &str, rotation: Rotation) -> String {
    match rotation.0 {
        0 => offset.to_owned(),
        r if r > 0 => format!("({offset} + {r})"),
        r => format!("({offset} - {})", r.unsigned_abs()),
    }
}

/// Renders `All [...]` over the propositions, one per line.
pub(super) fn all(propositions: impl Iterator<Item = String>) -> String {
    let propositions = propositions.collect::<Vec<_>>();
    if propositions.is_empty() {
        "All []".to_owned()
    } else {
        format!("All [\n    {}\n  ]", propositions.join(",\n    "))
    }
}

/// Turns annotation names into Lean identifiers, one per name, in order.
///
/// An empty name is read as `fallback`. The first of each name is then used as
/// written, and each later one gains a ` #{k}` suffix, where `k` counts from one
/// the earlier items of the same name. A number therefore depends only on the
/// items of that name, and no name changes when an item is added after it. Lean
/// rejects a duplicate definition, so a collision these rules do not prevent,
/// such as an item named `x #1` after two named `x`, fails loudly.
pub(super) fn lean_names<'a>(names: impl Iterator<Item = &'a str>, fallback: &str) -> Vec<String> {
    let mut earlier = BTreeMap::<&str, usize>::new();
    names
        .map(|name| {
            let name = if name.is_empty() { fallback } else { name };
            let count = earlier.entry(name).or_insert(0);
            *count += 1;
            match *count {
                1 => lean_identifier(name),
                count => lean_identifier(&format!("{name} #{}", count - 1)),
            }
        })
        .collect()
}

/// Turns the annotation names of the children of one node into Lean field names,
/// one per name, in order.
///
/// An empty name is read as its fallback. A name that is unique among `names` is
/// then used as written, and a repeated name gains a ` #{k}` suffix, where `k`
/// counts from zero the earlier children of the same name. A child therefore
/// keeps its name when a child of another name is added or removed.
pub(super) fn sibling_names<'a>(names: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let names = names
        .map(|(name, fallback)| if name.is_empty() { fallback } else { name })
        .collect::<Vec<_>>();
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            if names.iter().filter(|other| *other == name).count() == 1 {
                lean_identifier(name)
            } else {
                let earlier = names[..index].iter().filter(|other| *other == name).count();
                lean_identifier(&format!("{name} #{earlier}"))
            }
        })
        .collect()
}

/// Quotes arbitrary text as one component of a Lean name.
///
/// Lean accepts any text between `«` and `»` other than `»` and line breaks.
pub(super) fn lean_identifier(text: &str) -> String {
    let text = text
        .chars()
        .map(|c| match c {
            '»' => '›',
            '\n' | '\r' => ' ',
            c => c,
        })
        .collect::<String>();
    format!("«{text}»")
}

/// Makes annotation text safe inside a Lean comment: it neither closes the comment
/// nor opens one nested in it.
pub(super) fn doc_text(text: &str) -> String {
    if text.is_empty() {
        "(unnamed)".to_owned()
    } else {
        // The second replacement only adds spaces, so it leaves no `-/` behind.
        text.replace("-/", "- /").replace("/-", "/ -")
    }
}

#[cfg(test)]
mod tests {
    use ff::Field;
    use pasta_curves::Fp;

    use super::*;
    use crate::circuit::footprint::{record::RecordedTableCell, unguarded};

    /// Renders `cs` as the transcription of a circuit with these tables does.
    fn render(
        cs: &ConstraintSystem<Fp>,
        tables: &[RecordedTable<Fp>],
    ) -> Result<Constraints, RenderError> {
        super::render(cs, tables, &unguarded(cs))
    }

    /// A one-row table loaded into the fixed column `fixed_column`.
    fn table(fixed_column: usize) -> RecordedTable<Fp> {
        RecordedTable {
            name: "table".to_owned(),
            namespaces: vec![],
            cells: vec![RecordedTableCell {
                fixed_column,
                offset: 0,
                name: None,
                value: Some(Fp::from(0)),
            }],
        }
    }

    #[test]
    fn comment_text_neither_closes_a_comment_nor_opens_one() {
        assert_eq!(doc_text("plain"), "plain");
        assert_eq!(doc_text(""), "(unnamed)");
        assert_eq!(
            doc_text("x -/ axiom bad : False"),
            "x - / axiom bad : False"
        );
        assert_eq!(doc_text("u64 /- little-endian"), "u64 / - little-endian");
        for text in ["/-/", "-/-", "--//--", "/--/-/"] {
            let escaped = doc_text(text);
            assert!(!escaped.contains("-/") && !escaped.contains("/-"));
        }
    }

    #[test]
    fn names_are_numbered_among_those_of_the_same_name() {
        assert_eq!(
            lean_names(
                ["add", "", "mul", "add", "", "a»b", "add"].into_iter(),
                "gate"
            ),
            [
                "«add»",
                "«gate»",
                "«mul»",
                "«add #1»",
                "«gate #1»",
                "«a›b»",
                "«add #2»"
            ],
        );
    }

    #[test]
    fn sibling_names_count_the_earlier_siblings_of_the_same_name() {
        let names = [
            ("swap", "region"),
            ("hash", "namespace"),
            ("swap", "namespace"),
            ("", "region"),
            ("swap", "region"),
        ];
        assert_eq!(
            sibling_names(names.into_iter()),
            ["«swap #0»", "«hash»", "«swap #1»", "«region»", "«swap #2»"],
        );
    }

    #[test]
    fn constants_take_their_shortest_form() {
        let two_to_the_130 = Fp::from(2).pow_vartime([130]);
        assert_eq!(constant(&Fp::from(0)), "0");
        assert_eq!(constant(&Fp::from(1024)), "1024");
        assert_eq!(constant(&-Fp::from(1)), "(-1)");
        assert_eq!(constant(&two_to_the_130), "((2 ^ 130 : Nat) : F)");
        assert_eq!(constant(&-two_to_the_130), "(-((2 ^ 130 : Nat) : F))");
        // One half is none of these, so it is written out in full.
        assert_eq!(
            constant(&Fp::from(2).invert().unwrap()),
            "14474011154664524427946373126085988481681528240970780357977338382174983815169"
        );
    }

    #[test]
    fn rotations_are_relative_to_the_offset() {
        assert_eq!(rotated("offset", Rotation::cur()), "offset");
        assert_eq!(rotated("offset", Rotation::next()), "(offset + 1)");
        assert_eq!(rotated("offset", Rotation::prev()), "(offset - 1)");
    }

    #[test]
    fn renders_each_expression_variant() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let f = cs.fixed_column();
        let s = cs.complex_selector();
        cs.create_gate("all variants", |meta| {
            let s = meta.query_selector(s);
            let a = meta.query_advice(a, Rotation::next());
            let f = meta.query_fixed(f);
            vec![s * (a.clone() + -f) * (a * Fp::from(3)) * Expression::Constant(Fp::from(2))]
        });

        // A complex selector is not split off, so the gate takes selector values.
        let constraints = render(&cs, &[]).unwrap();
        assert!(constraints.lean.contains(
            "/-- Gate 0: all variants. Applies where a region enables selector 0. -/\n\
             structure Gate.«all variants» (r : Region F) (offset : Int) (sel : Nat → F) : Prop where\n  \
             «constraint» :\n    \
             (((sel 0 * (r.advice 0 (offset + 1) - r.fixed 0 offset)) * \
             (r.advice 0 (offset + 1) * 3)) * 2) = 0\n"
        ));

        let gate = &constraints.applied[0];
        assert_eq!(gate.constraints, [Constraint::Gate(0)]);
        assert!(gate.takes_selectors);
        assert_eq!(gate.label, "all variants");
        assert_eq!(
            gate.at("r", 4, &BTreeSet::from([0, 7])),
            "Gate.«all variants» r 4 (enabled [0, 7])"
        );
    }

    #[test]
    fn names_boolean_and_range_checks() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let s = cs.selector();
        cs.create_gate("checks", |meta| {
            let s = meta.query_selector(s);
            let (a, b) = (
                meta.query_advice(a, Rotation::cur()),
                meta.query_advice(a, Rotation::next()),
            );
            let constant = |value| Expression::Constant(Fp::from(value));
            let bit = a.clone() - b.clone() * Fp::from(2);
            let boolean = a.clone() * (constant(1) - a.clone());
            [
                ("bool", boolean.clone()),
                ("bool of a sum", bit.clone() * (constant(1) - bit)),
                ("range", boolean.clone() * (constant(2) - a.clone())),
                ("reversed", (constant(1) - a.clone()) * a.clone()),
                ("other word", a.clone() * (constant(1) - b.clone())),
                ("skipped bound", boolean.clone() * (constant(3) - a.clone())),
                ("scaled", boolean * (constant(2) - a) * constant(5)),
            ]
            .map(|(name, body)| (name, s.clone() * body))
        });

        let lean = render(&cs, &[]).unwrap().lean;
        assert!(lean.contains(
            "  «bool» :\n    \
             IsBool (r.advice 0 offset)\n  \
             «bool of a sum» :\n    \
             IsBool (r.advice 0 offset - (r.advice 0 (offset + 1) * 2))\n  \
             «range» :\n    \
             InRange 3 (r.advice 0 offset)\n  \
             «reversed» :\n    \
             ((1 - r.advice 0 offset) * r.advice 0 offset) = 0\n  \
             «other word» :\n    \
             (r.advice 0 offset * (1 - r.advice 0 (offset + 1))) = 0\n  \
             «skipped bound» :\n    \
             ((r.advice 0 offset * (1 - r.advice 0 offset)) * (3 - r.advice 0 offset)) = 0\n  \
             «scaled» :\n    \
             (((r.advice 0 offset * (1 - r.advice 0 offset)) * (2 - r.advice 0 offset)) * 5) = 0\n"
        ));
    }

    #[test]
    fn splits_a_shared_simple_selector_off_a_gate() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let s = cs.selector();
        cs.create_gate("shared", |meta| {
            let s = meta.query_selector(s);
            let a = meta.query_advice(a, Rotation::cur());
            let b = meta.query_advice(b, Rotation::cur());
            // The selector is the leftmost factor, directly and inside a product.
            vec![s.clone() * a.clone(), s * a * b]
        });

        let constraints = render(&cs, &[]).unwrap();
        assert!(constraints.lean.contains(
            "/-- Gate 0: shared. Applies where a region enables selector 0. -/\n\
             structure Gate.«shared» (r : Region F) (offset : Int) : Prop where\n  \
             «constraint» :\n    \
             r.advice 0 offset = 0\n  \
             «constraint #1» :\n    \
             (r.advice 0 offset * r.advice 1 offset) = 0\n"
        ));

        // The selector switches the gate on, and the gate never reads it.
        let gate = &constraints.applied[0];
        assert!(!gate.takes_selectors);
        assert_eq!(gate.at("r", 2, &BTreeSet::from([0])), "Gate.«shared» r 2");
    }

    #[test]
    fn gates_of_one_name_and_statement_share_a_definition() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let b = cs.advice_column();
        let mut double = |name: &'static str, column| {
            let s = cs.selector();
            cs.create_gate(name, |meta| {
                let s = meta.query_selector(s);
                let x = meta.query_advice(column, Rotation::cur());
                let y = meta.query_advice(column, Rotation::next());
                vec![("double", s * (y - x.clone() - x))]
            });
        };
        double("twin", a);
        double("other", a);
        double("twin", b);
        double("twin", a);

        let constraints = render(&cs, &[]).unwrap();

        // The first and the last gate have one name and state the same, so they
        // are one definition, which a region applies where it applies either.
        assert!(constraints.lean.contains(
            "/-- Gates 0, 3: twin. Applies where a region enables selector 0 or 3. -/\n\
             structure Gate.«twin» (r : Region F) (offset : Int) : Prop where\n  \
             «double» :\n    \
             ((r.advice 0 (offset + 1) - r.advice 0 offset) - r.advice 0 offset) = 0\n"
        ));
        assert_eq!(constraints.lean.matches("structure Gate.").count(), 3);
        let names = constraints
            .applied
            .iter()
            .map(|applied| (applied.lean_name.as_str(), applied.constraints.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                (
                    "Gate.«twin»",
                    vec![Constraint::Gate(0), Constraint::Gate(3)]
                ),
                // A gate of another name that states the same has its own.
                ("Gate.«other»", vec![Constraint::Gate(1)]),
                // A gate of the name that states something else is a variant.
                ("Gate.«twin #1»", vec![Constraint::Gate(2)]),
            ]
        );
        assert!(constraints.lean.contains(
            "/-- Gate 2: twin. Applies where a region enables selector 2. -/\n\
             structure Gate.«twin #1» (r : Region F) (offset : Int) : Prop where\n  \
             «double» :\n    \
             ((r.advice 1 (offset + 1) - r.advice 1 offset) - r.advice 1 offset) = 0\n"
        ));
    }

    #[test]
    fn gates_that_read_different_selectors_do_not_share_a_definition() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        for _ in 0..2 {
            let s = cs.selector();
            cs.create_gate("whole", |meta| {
                let s = meta.query_selector(s);
                let a = meta.query_advice(a, Rotation::cur());
                // The selector is not the leftmost factor of the second polynomial,
                // so the gate is whole.
                vec![s.clone() * a.clone(), a.clone() * a * s]
            });
        }

        // Each gate reads its own selector, which its statement names.
        let constraints = render(&cs, &[]).unwrap();
        assert!(constraints.lean.contains("structure Gate.«whole» "));
        assert!(constraints.lean.contains("structure Gate.«whole #1» "));
        assert!(constraints
            .lean
            .contains("(sel 0 * r.advice 0 offset) = 0\n"));
        assert!(constraints
            .lean
            .contains("(sel 1 * r.advice 0 offset) = 0\n"));
    }

    #[test]
    fn keeps_a_gate_whole_unless_every_polynomial_shares_the_selector() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let s = cs.selector();
        let other = cs.selector();
        cs.create_gate("mixed", |meta| {
            let s = meta.query_selector(s);
            let other = meta.query_selector(other);
            let a = meta.query_advice(a, Rotation::cur());
            vec![s * a.clone(), other * a]
        });

        let constraints = render(&cs, &[]).unwrap();
        assert!(constraints.lean.contains(
            "structure Gate.«mixed» (r : Region F) (offset : Int) (sel : Nat → F) : Prop where\n  \
             «constraint» :\n    \
             (sel 0 * r.advice 0 offset) = 0\n"
        ));
        assert!(constraints
            .lean
            .contains("/-- Gate 0: mixed. Applies where a region enables selector 0 or 1. -/"));
        assert!(constraints.applied[0].takes_selectors);
    }

    #[test]
    fn a_lookup_ranges_over_the_rows_of_its_table() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let column = cs.lookup_table_column();
        let s = cs.complex_selector();
        cs.lookup(|meta| {
            let s = meta.query_selector(s);
            let a = meta.query_advice(a, Rotation::cur());
            vec![(s * a, column)]
        });

        let constraints = render(&cs, &[table(0)]).unwrap();
        assert!(constraints.lean.contains(
            "/-- Table 0: table. One row per line, over fixed column 0. -/\n\
             def Table.«table» : List (F) := [\n  0\n]\n"
        ));
        assert!(constraints.lean.contains(
            "def Lookup.lookup0 (r : Region F) (offset : Int) (sel : Nat → F) : Prop :=\n  \
             ∃ fixed0 : F, All [\n    \
             fixed0 ∈ Table.«table»,\n    \
             (sel 0 * r.advice 0 offset) = fixed0\n  ]\n"
        ));

        // With the selector disabled the input is zero, which must be in the table.
        assert!(constraints.lean.contains(
            "def Lookup.lookup0.disabled : Prop :=\n  \
             ∃ fixed0 : F, All [\n    \
             fixed0 ∈ Table.«table»,\n    \
             0 = fixed0\n  ]\n"
        ));

        assert!(constraints.lean.contains(
            "/-- Lookup 0: the inputs at `offset` are in a row of the table. \
             Applies where a region enables selector 0. -/"
        ));
        let lookup = &constraints.applied[0];
        assert_eq!(lookup.constraints, [Constraint::Lookup(0)]);
        assert_eq!(
            lookup.disabled.as_deref(),
            Some("Lookup.lookup0.disabled (F := F)")
        );
        assert_eq!(lookup.label, "lookup0");
        assert_eq!(
            lookup.at("r'", 3, &BTreeSet::from([0])),
            "Lookup.lookup0 r' 3 (enabled [0])"
        );
    }

    #[test]
    fn a_constraint_that_reads_cells_where_nothing_switches_it_on_is_rejected() {
        let rejected = |cs: &ConstraintSystem<Fp>, constraint: &str| {
            assert_eq!(
                render(cs, &[table(0)]).err(),
                Some(RenderError::UnguardedConstraint {
                    constraint: constraint.to_owned()
                })
            );
        };

        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let s = cs.complex_selector();
        cs.create_gate("unguarded", |meta| {
            let s = meta.query_selector(s);
            let a = meta.query_advice(a, Rotation::cur());
            vec![(Expression::Constant(Fp::from(1)) - s) * a]
        });
        rejected(&cs, "gate 0 (unguarded)");

        // A gate that is a constant other than zero there cannot hold.
        let mut cs = ConstraintSystem::<Fp>::default();
        let s = cs.complex_selector();
        cs.create_gate("one", |meta| {
            let s = meta.query_selector(s);
            vec![Expression::Constant(Fp::from(1)) - s]
        });
        rejected(&cs, "gate 0 (one)");

        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let column = cs.lookup_table_column();
        cs.lookup(|meta| {
            let a = meta.query_advice(a, Rotation::cur());
            vec![(a, column)]
        });
        rejected(&cs, "lookup 0");
    }

    #[test]
    fn a_fixed_cell_switches_a_constraint_on_as_a_selector_does() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let f = cs.fixed_column();
        cs.create_gate("fixed", |meta| {
            let f = meta.query_fixed(f);
            let a = meta.query_advice(a, Rotation::cur());
            vec![f * a]
        });

        // The gate is zero where the fixed cell is, so it constrains no row that
        // nothing switches it on at.
        let constraints = render(&cs, &[]).unwrap();
        assert!(constraints.lean.contains(
            "/-- Gate 0: fixed. Applies where the fixed cells of a region switch it on. -/\n\
             structure Gate.«fixed» (r : Region F) (offset : Int) : Prop where\n  \
             «constraint» :\n    \
             (r.fixed 0 offset * r.advice 0 offset) = 0\n"
        ));
    }

    #[test]
    fn a_table_is_its_rows_and_a_long_one_is_split() {
        let cells = |rows: usize| {
            (0..rows)
                .flat_map(|offset| {
                    [(3, offset as u64), (5, 2 * offset as u64)].map(|(fixed_column, value)| {
                        RecordedTableCell {
                            fixed_column,
                            offset,
                            name: None,
                            value: Some(Fp::from(value)),
                        }
                    })
                })
                .collect()
        };
        let tables = [
            RecordedTable {
                name: "short".to_owned(),
                namespaces: vec![],
                cells: cells(2),
            },
            RecordedTable {
                name: "long".to_owned(),
                namespaces: vec![],
                cells: cells(TABLE_LITERAL_ROWS + 1),
            },
        ];

        let lean = render(&ConstraintSystem::<Fp>::default(), &tables)
            .unwrap()
            .lean;
        assert!(lean.contains(
            "/-- Table 0: short. One row per line, over fixed column 3, 5. -/\n\
             def Table.«short» : List (F × F) := [\n  (0, 0),\n  (1, 2)\n]\n"
        ));
        assert!(lean.contains("def Table.«long».rows0 : List (F × F) := [\n  (0, 0),\n"));
        assert!(lean.contains("def Table.«long».rows128 : List (F × F) := [\n  (128, 256)\n]\n"));
        assert!(lean.contains(
            "def Table.«long» : List (F × F) :=\n  \
             Table.«long».rows0 ++\n  Table.«long».rows128\n"
        ));
    }

    #[test]
    fn a_table_with_an_unknown_value_is_rejected() {
        let mut incomplete = table(0);
        incomplete.cells[0].value = None;

        assert!(matches!(
            render(&ConstraintSystem::<Fp>::default(), &[incomplete]),
            Err(RenderError::UnknownTableValue {
                column: 0,
                offset: 0,
                ..
            })
        ));
    }

    #[test]
    fn a_lookup_needs_a_table_that_loads_its_columns() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let a = cs.advice_column();
        let column = cs.lookup_table_column();
        cs.lookup(|meta| {
            let a = meta.query_advice(a, Rotation::cur());
            vec![(a, column)]
        });

        assert!(matches!(
            render(&cs, &[]),
            Err(RenderError::LookupWithoutTable { lookup: 0 })
        ));
    }

    #[test]
    fn an_instance_query_is_rejected() {
        let mut cs = ConstraintSystem::<Fp>::default();
        let i = cs.instance_column();
        let s = cs.selector();
        cs.create_gate("public", |meta| {
            let s = meta.query_selector(s);
            let i = meta.query_instance(i, Rotation::cur());
            vec![s * i]
        });

        assert!(matches!(
            render(&cs, &[]),
            Err(RenderError::InstanceQuery { .. })
        ));
    }
}
