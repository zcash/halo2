//! Renders a transcription's regions and instance constraints as Lean.
//!
//! The documentation of [the module above](super) states what is rendered: every
//! structure, every name, and where each fact is. This one gives the reasons for
//! those rules, which a change to any of them has to weigh.
//!
//! # Facts are fields
//!
//! Everything a rendering states is a field of a structure, named after what it
//! states. A proof reads a field by projection, at a cost that does not grow with
//! the circuit. A fact in a conjunction or a list is found by searching or by
//! position, and both break when the circuit changes somewhere else.
//!
//! # Regions own their cells
//!
//! Before floor planning a cell is a column and an offset within one region, and
//! there are no rows outside a region. The rendering keeps that: each region is
//! its own `Region F`, so two regions cannot share a cell, and nothing depends on
//! where a floor planner would put a region. A statement proven of the rendering
//! therefore holds for any placement. Only instance cells, which a circuit
//! addresses by absolute row, are global.
//!
//! # Shapes
//!
//! A gadget used many times asks for the same region many times, and a lemma
//! about what such a region states should be proven once. Regions share a shape
//! exactly when their cells and their structure render to the same text, so a
//! shape states of each of its regions exactly what that region alone would.
//!
//! The cells of a shape are in the namespace `Cell.<shape>` and not in that of
//! the structure `Shape.<shape>`, because the field `x` of that structure is
//! itself the Lean declaration `Shape.<shape>.x`: a cell and the equality stated
//! of it, which have one name, would collide.
//!
//! The offset is part of the name of every applied gate, including one applied
//! once, so that no name changes when a region applies the gate a second time.
//! Numbering among the items of one name, with the first unnumbered, serves the
//! same end: a name depends only on the items of the same name before it.
//!
//! # The tree of regions
//!
//! The namespaces are the circuit's own account of its structure, so a path
//! through them is how its author would name a region.
//!
//! A `Constraints` is stated over the cells of its own subtree and nothing else.
//! A namespace is then a closed pair of structures, which can be emitted and
//! reasoned about without the rest of the circuit, and two subtrees that state
//! the same are the same pair. A namespace that referred to a cell outside it
//! would take that cell as a parameter, and no two calls of a gadget would have
//! one type.
//!
//! A namespace adds structure only where it groups several children. One around
//! a single child adds a step to every path through it and a definition that
//! restates its child, so it is collapsed. The child takes the name of the
//! outermost namespace, which is the caller's name for what the child is used
//! for. A component that a collapsed namespace identified names the definition
//! of the namespace left at the end of the chain, if that one identified none,
//! so that collapsing does not lose which gadget a definition is of. Collapsing
//! runs before children are named, so paths, the placement of equalities, and
//! sharing all follow from the tree as rendered.
//!
//! Children of one name are mostly the iterations of a loop, so each is numbered
//! by its position among them, from zero, and none is singled out as unnumbered.
//!
//! The fields of a namespace are in the order the circuit entered its children,
//! which is the order its author reads them in. The comments that title runs of
//! fields are no part of what is compared for sharing.
//!
//! # Namespaces share definitions
//!
//! Each call of a gadget enters the same namespaces, and a lemma about one call
//! should apply to every call. Sharing is decided from the leaves up, on exactly
//! the fields that are then rendered, so two namespaces are never given one
//! definition that states of either what the circuit does not.
//!
//! Sharing is within a *family*, a component or else a name, and never across
//! two. The name of a definition says what it is a definition of, and the
//! variants of a family are numbered among themselves alone. Were namespaces of
//! unrelated names to share whenever they happened to coincide, a lemma about one
//! gadget would be stated over a type named after another, and a change to
//! either would rename the type of both. A component is preferred to a name
//! because the gadget gives it from inside, while each caller chooses the name:
//! the calls of one gadget are then one family wherever they are.
//!
//! An equality that one call of a gadget states and another does not, because
//! the circuit had already joined the two cells of the second through cells
//! outside it, gives the calls different definitions. That is the price of
//! stating each equality once, as described below.
//!
//! The structures of the tree are declared with `genInjectivity`, `genSizeOf`,
//! and `genSizeOfSpec` off. Lean otherwise derives injectivity lemmas and a
//! `SizeOf` instance for each, which take most of the time it spends declaring a
//! structure of many fields, and a proof about a circuit reads the fields and
//! uses none of those.
//!
//! # Equalities
//!
//! The permutation argument holds two cells equal exactly when some chain of the
//! circuit's equalities joins them. How often an equality is declared, in which
//! direction, and whether others already imply it changes nothing. The rendering
//! therefore states a spanning forest of the declared equalities, which implies
//! exactly what the circuit does and states nothing twice. What joins two values
//! is called a *tie* here.
//!
//! A field is for the later of the two values and states that it equals the
//! earlier, as the declaration tied them. So a cell that is copied states what
//! it was copied from, and what a cell equals is found under the cell's own
//! name. It also keeps the rendering stable: a declaration added to a circuit
//! adds at most one field and changes no other, where a forest rooted some
//! other way could restate many.
//!
//! The ties are read in two passes: those of each region among its own cells,
//! and then those that leave a region, in synthesis order. A shape is shared
//! between regions, so it can state only what its own region declares of its own
//! cells, which is why those are read first. The order the passes read in
//! approximates the order the circuit declared the ties in. It differs only
//! where a tie that leaves a region was declared before a tie within the region
//! that it, with others, implies: the tie within the region is then stated and
//! a later one that leaves it is dropped, and the two forests imply the same.
//!
//! A tie that leaves a region is a field of the lowest node that holds both
//! values. No node above it needs to state the tie, and no node below it has
//! both cells. A tie between two cells of one call of a gadget is thereby part
//! of the gadget's definition, and one that leaves the call is the caller's.
//! The field is named by the path of the later cell from that node, so that the
//! fields a namespace has for a cell are found from the cell's path.
//!
//! # Names
//!
//! The structures of a namespace are `<definition>.Cells` and
//! `<definition>.Constraints`, so that their fields are declared under the name
//! of each structure and cannot be taken for a definition named after a child.
//!
//! Lean rejects two declarations of one name, and a field of a structure hides
//! any name the fields after it refer to. A rendering whose names would collide,
//! such as that of a circuit with a region named `Cells` outside any namespace or
//! a cell named `F`, fails with [`RenderError::DuplicateName`] or
//! [`RenderError::ShadowingField`]. Lean also reads a name inside the
//! declaration of `Namespace.<name>.Constraints` as one in `Namespace.<name>`
//! if it can, and likewise for a component, so a definition whose name after
//! `Namespace.` or `Component.` is `Shape`, `Cell`, `Gate`, `Lookup`,
//! `Namespace`, or `Component` fails with [`RenderError::ShadowingNamespace`].
//! These fail because the names are the circuit's and are what a proof refers
//! to, so the rendering does not alter them.
//!
//! The variables a structure binds are not referred to by any proof, so they
//! are renamed where a circuit's names would hide them: each gains primes until
//! no cell and no child beside it has its name.
//!
//! # What cannot be rendered
//!
//! Rendering fails where the logical layout does not determine a statement:
//!
//! - A constraint that a region applies and that reads a cell before the first
//!   offset of the region would read a cell that is not the region's.
//! - A gate or lookup argument that constrains the rows where nothing switches it
//!   on reads cells that no region has.
//! - A gate or lookup argument that queries an instance column reads an absolute
//!   row from a position relative to a region.
//! - A fixed cell whose value was unknown during synthesis, or that was assigned
//!   values that differ, or a table that does not load a known value into every
//!   column of every row.
//!
//! A circuit that is rendered may still be one that cannot be proven, or that a
//! floor planner cannot lay out: a rendering states the circuit as it is, and
//! `MockProver` reports what is wrong with one.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

use ff::PrimeFieldBits;

use crate::{
    circuit::{
        footprint::{
            record::{AssignmentKind, RecordedConstraint, RecordedNamespace, RecordedRegion},
            Constraint, RegionFootprint, RegionReads,
        },
        Cell,
    },
    plonk::Any,
};

use super::{
    constraints::{
        self, constant, doc_text, lean_identifier, lean_names, sibling_names, tuple, Constraints,
    },
    BinaryBound, BoundField, BoundValue, RenderError, Transcription, PRELUDE_MODULE,
};

/// The most cells of one `Vector` literal: Lean elaborates a literal by recursion
/// over its elements, so a longer vector is the concatenation of several.
const VECTOR_LITERAL_CELLS: usize = 64;

/// The most cells a declared value holds as a tuple; a longer one is a `Vector`.
const TUPLE_CELLS: usize = 4;

/// The names that the types of the fields of a shape, or of a structure of the
/// circuit, refer to, other than the variables the structure binds and the head of
/// the definition's name.
const LAYOUT_REFERENCES: [&str; 10] = [
    "F",
    "Nat",
    "Region",
    "Shape",
    "Cell",
    "Gate",
    "Lookup",
    "Namespace",
    "Component",
    "enabled",
];

/// The Lean namespaces that the structures of a namespace refer to declarations
/// of. The structures are declared in `Namespace.<name>` or `Component.<name>`,
/// so a declaration there would be read in place of one of these.
const NAMESPACE_REFERENCES: [&str; 6] =
    ["Shape", "Cell", "Gate", "Lookup", "Namespace", "Component"];

/// The names that the types of the fields of an interface structure refer to.
const INTERFACE_REFERENCES: [&str; 2] = ["F", "Vector"];

/// The names Lean declares under the name of every structure.
const DERIVED_NAMES: [&str; 6] = [
    "mk",
    "rec",
    "recOn",
    "casesOn",
    "noConfusion",
    "noConfusionType",
];

/// The Lean name of each cell a region assigns.
type CellNames = BTreeMap<Place, String>;

impl<F: PrimeFieldBits> Transcription<F> {
    /// Renders the transcription as a Lean module.
    ///
    /// The rendering begins with `module`, and so is a module of Lean's module
    /// system. It imports [`PRELUDE_MODULE`] with `public import`, so it is checked
    /// in a Lean project that depends on the Lean library of this repository, and a
    /// module that imports it has the prelude as well. Everything it declares is in
    /// one `@[expose] public section`, so a proof in a module that imports it can
    /// name every declaration and unfold every definition. `namespace` names the
    /// enclosing Lean namespace and `definition` names the `Prop` that states the
    /// whole circuit, under which the structures of the circuit's cells and of its
    /// namespaces are declared. Several transcriptions in one Lean project each
    /// need their own `namespace`, since circuits that share gadgets render
    /// definitions with the same names.
    pub fn to_lean(&self, namespace: &str, definition: &str) -> Result<String, RenderError> {
        Ok(format!(
            "module\n\npublic import {PRELUDE_MODULE}\n\n@[expose] public section\n\n{}",
            self.definitions(namespace, definition)?
        ))
    }

    /// Renders the definitions of the transcription, which refer to the prelude.
    fn definitions(&self, namespace: &str, definition: &str) -> Result<String, RenderError> {
        #[cfg(feature = "unstable-binary-circuits")]
        if let Some(Err(error)) = &self.binary {
            return Err(RenderError::BinaryCircuit(error.clone()));
        }
        let regions = &self.layout.regions;
        let constraints = constraints::render(
            &self.constraint_system,
            &self.layout.tables,
            &self.unguarded,
        )?;
        let layouts = regions
            .iter()
            .zip(self.requests.regions())
            .zip(&self.reads)
            .map(|((region, footprint), reads)| Layout::new(region, footprint, reads, &constraints))
            .collect::<Result<Vec<_>, RenderError>>()?;

        // Render every region under its own name. Regions that render identically
        // share a shape; the first region with a shape stands for it.
        let mut shape_of_text = BTreeMap::new();
        let mut shape_regions: Vec<Vec<usize>> = vec![];
        let mut region_shape = vec![];
        for (index, (region, layout)) in regions.iter().zip(&layouts).enumerate() {
            // The provisional name ignores uniqueness, so repeats render identically.
            let provisional = lean_names([region.name.as_str()].into_iter(), "region").remove(0);
            let text = layout.render(&provisional, &mut Declared::new(definition))?;
            let shape_index = *shape_of_text.entry(text).or_insert_with(|| {
                shape_regions.push(vec![]);
                shape_regions.len() - 1
            });
            shape_regions[shape_index].push(index);
            region_shape.push(shape_index);
        }

        let shape_names = lean_names(
            shape_regions
                .iter()
                .map(|regions| self.layout.regions[regions[0]].name.as_str()),
            "shape",
        );
        let mut declared = Declared::new(definition);
        let mut out = String::new();
        writeln!(out, "namespace {namespace}\nopen Halo2\n").unwrap();
        out.push_str(&constraints.lean);

        out.push_str("\nsection Layout\n");
        out.push_str(constraints::LEAN_VARIABLES);

        for (regions, name) in shape_regions.iter().zip(&shape_names) {
            writeln!(
                out,
                "\n/-! Shape.{}: used by {} region(s): {}. -/",
                doc_text(name),
                regions.len(),
                regions
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            )
            .unwrap();
            out.push_str(&layouts[regions[0]].render(name, &mut declared)?);
        }

        // The variables the circuit's structures bind, which no field may hide.
        let tree = tree(regions);
        let mut taken = layouts
            .iter()
            .flat_map(|layout| layout.cells.values().cloned())
            .collect::<BTreeSet<_>>();
        field_names(&tree, &mut taken);
        let cells = fresh("c", &taken);
        let instances = fresh("instances", &taken);

        let mut paths = vec![vec![]; regions.len()];
        locate(&tree, &mut vec![], &mut paths);

        // A cell of any region, read through that region's shape from the cells
        // of the node `depth` namespaces below the root.
        let read = |region: usize, place: Place, depth: usize| {
            layouts[region].read(
                place,
                &format!("Cell.{}.", shape_names[region_shape[region]]),
                &format!("{cells}.{}", paths[region][depth..].join(".")),
            )
        };
        let located = |cell: Cell| layouts[*cell.region_index()].located(Place::from(cell));

        // The ties that leave a region, in synthesis order, after what every shape
        // already joins.
        let mut joined = Joined::default();
        for layout in &layouts {
            for tie in &layout.ties {
                joined.join(&Member::Cell(tie.cell), &tie.to);
            }
        }
        let mut ties = vec![];
        let mut relate = |cell: Located, to: Member| {
            if joined.join(&Member::Cell(cell), &to) {
                ties.push(Tie::new(cell, to));
            }
        };
        for region in regions {
            let is_local = |cell: &Cell| *cell.region_index() == *region.index;
            for assignment in &region.assignments {
                if let AssignmentKind::AdviceFromInstance { column, row } = assignment.kind {
                    relate(located(assignment.cell), Member::Instance { column, row });
                }
            }
            for constraint in &region.constraints {
                match constraint {
                    RecordedConstraint::Equal(left, right)
                        if !(is_local(left) && is_local(right)) =>
                    {
                        relate(located(*left), Member::Cell(located(*right)));
                    }
                    RecordedConstraint::Constant(cell, value) if !is_local(cell) => {
                        relate(located(*cell), Member::Constant(constant(value)));
                    }
                    RecordedConstraint::Equal(..) | RecordedConstraint::Constant(..) => (),
                }
            }
        }
        for constraint in &self.layout.instance_constraints {
            relate(
                located(constraint.cell),
                Member::Instance {
                    column: constraint.instance_column,
                    row: constraint.row,
                },
            );
        }

        // Each tie is a field of the lowest node that holds both of its values.
        let mut equalities = BTreeMap::<Vec<String>, Vec<Field>>::new();
        let mut public = BTreeSet::new();
        let mut stated = BTreeMap::new();
        for tie in ties {
            let region = tie.cell.region;
            let path = &paths[region];
            let depth = match &tie.to {
                Member::Cell(other) => path
                    .iter()
                    .zip(&paths[other.region])
                    .take(path.len().min(paths[other.region].len()) - 1)
                    .take_while(|(left, right)| left == right)
                    .count(),
                Member::Constant(_) | Member::Instance { .. } => path.len() - 1,
            };
            let node = path[..depth].to_vec();
            let name = path[depth..]
                .iter()
                .map(|field| unquoted(field))
                .chain([unquoted(&layouts[region].field(tie.cell.place))])
                .collect::<Vec<_>>()
                .join(" / ");
            let to = match &tie.to {
                Member::Constant(value) => value.clone(),
                Member::Instance { column, row } => {
                    public.insert(node.clone());
                    format!("{instances} {column} {row}")
                }
                Member::Cell(other) => read(other.region, other.place, depth),
            };
            let field = Field {
                name: distinct(
                    &name,
                    stated.entry((node.clone(), name.clone())).or_insert(0),
                ),
                statement: format!("{} = {to}", read(region, tie.cell.place, depth)),
                ..Field::default()
            };
            equalities.entry(node).or_default().push(field);
        }
        let mut disabled = constraints
            .applied
            .iter()
            .filter_map(|applied| {
                applied.disabled.as_ref().map(|statement| Field {
                    name: lean_identifier(&format!("{} disabled", applied.label)),
                    statement: statement.clone(),
                    ..Field::default()
                })
            })
            .collect::<Vec<_>>();
        titled(
            "Lookup arguments where none of their selectors is enabled.",
            &mut disabled,
        );

        // Namespaces of one family that state the same of the same cells share a
        // definition.
        let mut sharing = Sharing {
            shapes: &region_shape,
            equalities: &equalities,
            public: &public,
            definitions: vec![],
            definition_of: BTreeMap::new(),
        };
        let root = sharing.node(&tree, &mut vec![]);
        let shared = sharing.definitions;
        let mut variants = BTreeMap::<&Family, usize>::new();
        let names = Names {
            cells: &cells,
            instances: &instances,
            shapes: &shape_names,
            namespaces: shared
                .iter()
                .map(|shared| {
                    let earlier = variants.entry(&shared.family).or_insert(0);
                    *earlier += 1;
                    shared.family.definition(*earlier - 1)
                })
                .collect(),
            public: shared.iter().map(|shared| shared.node.public).collect(),
        };

        out.push_str(
            "\n/-! The circuit: for each namespace, the cells of its regions and what the circuit\nstates of them. -/\n",
        );
        out.push_str("\nsection\n");
        out.push_str("-- What Lean derives for a structure, and no proof about a circuit uses.\n");
        for option in ["genInjectivity", "genSizeOf", "genSizeOfSpec"] {
            writeln!(out, "set_option {option} false").unwrap();
        }
        for (shared, name) in shared.iter().zip(&names.namespaces) {
            let hides = NAMESPACE_REFERENCES
                .into_iter()
                .any(|reference| canonical(name).ends_with(&format!(".{}", canonical(reference))));
            if hides {
                return Err(RenderError::ShadowingNamespace {
                    namespace: name.clone(),
                });
            }
            writeln!(
                out,
                "\n/-! {}: used by {} namespace(s), first at {}. -/",
                doc_text(name),
                shared.uses,
                doc_text(&shared.first.join(".")),
            )
            .unwrap();
            for structure in [
                Structure {
                    doc: None,
                    name: format!("{name}.Cells"),
                    signature: "(F : Type)".to_owned(),
                    interface: false,
                    fields: shared.node.cells(&names),
                },
                Structure {
                    doc: None,
                    name: format!("{name}.Constraints"),
                    signature: format!(
                        "({cells} : {name}.Cells F){} : Prop",
                        names.instances_binder(shared.node.public),
                    ),
                    interface: false,
                    fields: shared.node.constraints(&names, vec![]),
                },
            ] {
                out.push('\n');
                out.push_str(&structure.render(&mut declared)?);
            }
        }
        for structure in [
            Structure {
                doc: Some("The cells of every region of the circuit.".to_owned()),
                name: format!("{definition}.Cells"),
                signature: "(F : Type)".to_owned(),
                interface: false,
                fields: root.cells(&names),
            },
            Structure {
                doc: Some(
                    "The circuit, over the cells of each region and the instance cells by column\nand row."
                        .to_owned(),
                ),
                name: definition.to_owned(),
                signature: format!(
                    "({cells} : {definition}.Cells F){} : Prop",
                    names.instances_binder(true),
                ),
                interface: false,
                fields: root.constraints(&names, disabled),
            },
        ] {
            out.push('\n');
            out.push_str(&structure.render(&mut declared)?);
        }
        out.push_str("\nend\n");

        // The interface: the cells the circuit declared to hold named values.
        let fields = |names: &[String], types: Vec<(String, Option<&str>)>| {
            names
                .iter()
                .zip(types)
                .map(|(name, (lean_type, value_type))| Field {
                    doc: value_type.map(|value_type| format!("Type: {}.", doc_text(value_type))),
                    name: name.clone(),
                    statement: lean_type,
                    ..Field::default()
                })
                .collect::<Vec<_>>()
        };
        for (values, structure, reader, summary) in [
            (
                &self.layout.values,
                "Witness",
                "witness",
                "The values the circuit declares its cells to hold.",
            ),
            (
                &self.layout.intermediate_values,
                "Intermediate",
                "intermediate",
                "The intermediate values the circuit declares its cells to hold.",
            ),
        ] {
            if values.is_empty() {
                continue;
            }
            if let Some(value) = values.iter().find(|value| value.cells.is_empty()) {
                return Err(RenderError::ValueWithoutCells {
                    name: value.name.clone(),
                });
            }
            let names = lean_names(values.iter().map(|v| v.name.as_str()), "value");
            let interface = Structure {
                doc: Some(summary.to_owned()),
                name: format!("{definition}.{structure}"),
                signature: "(F : Type)".to_owned(),
                interface: true,
                fields: fields(
                    &names,
                    values
                        .iter()
                        .map(|value| {
                            (
                                match value.cells.len() {
                                    cells if cells > TUPLE_CELLS => format!("Vector F {cells}"),
                                    cells => vec!["F"; cells].join(" × "),
                                },
                                value.value_type.as_deref(),
                            )
                        })
                        .collect(),
                ),
            };
            out.push('\n');
            out.push_str(&interface.render(&mut declared)?);
            declared.declare(&format!("{definition}.{reader}"))?;
            writeln!(
                out,
                "\n/-- The declared values, read from the cells of each region. -/\ndef {definition}.{reader} ({cells} : {definition}.Cells F) : {definition}.{structure} F where",
            )
            .unwrap();
            for (value, name) in values.iter().zip(&names) {
                let cells = value
                    .cells
                    .iter()
                    .map(|cell| read(*cell.region_index(), Place::from(*cell), 0))
                    .collect::<Vec<_>>();
                if cells.len() > TUPLE_CELLS {
                    writeln!(out, "  {name} := {}", vector(&cells, "  ")).unwrap();
                } else {
                    writeln!(out, "  {name} := {}", tuple(&cells)).unwrap();
                }
            }
        }
        if let Some(bound) = self
            .binary_bound
            .as_ref()
            .filter(|bound| !bound.structures.is_empty())
        {
            let names: Vec<_> = bound
                .structures
                .iter()
                .map(|structure| {
                    format!(
                        "{definition}.BinaryBound.{}",
                        lean_identifier(&structure.name)
                    )
                })
                .collect();
            for (structure, name) in bound.structures.iter().zip(&names) {
                let interface = Structure {
                    doc: Some(format!(
                        "The cells that `{}` of the binary circuit binds.",
                        doc_text(&structure.name)
                    )),
                    name: name.clone(),
                    signature: "(F : Type)".to_owned(),
                    interface: true,
                    fields: structure
                        .fields
                        .iter()
                        .map(|(field, holds)| {
                            Ok(Field {
                                name: lean_identifier(field),
                                statement: match *holds {
                                    BoundField::Cells(1) => "F".to_owned(),
                                    BoundField::Cells(cells) => format!("Vector F {cells}"),
                                    BoundField::Structure(index) => format!(
                                        "{} F",
                                        names.get(index).ok_or(RenderError::BinaryBound)?
                                    ),
                                },
                                ..Field::default()
                            })
                        })
                        .collect::<Result<_, RenderError>>()?,
                };
                out.push('\n');
                out.push_str(&interface.render(&mut declared)?);
            }
            declared.declare(&format!("{definition}.binaryBound"))?;
            writeln!(
                out,
                "\n/-- The cells that the binary circuit binds, read from the cells of each \
                 region. -/\ndef {definition}.binaryBound ({cells} : {definition}.Cells F) :\n    \
                 {} F where",
                names.last().expect("a structure"),
            )
            .unwrap();
            let fields = bound_fields(
                bound,
                bound.structures.len() - 1,
                &bound.cells,
                &|cell| read(*cell.region_index(), Place::from(cell), 0),
                "  ",
            )?;
            for field in fields {
                writeln!(out, "  {field}").unwrap();
            }
        }
        if !self.layout.instance_values.is_empty() {
            let names = lean_names(
                self.layout.instance_values.iter().map(|v| v.name.as_str()),
                "value",
            );
            let interface = Structure {
                doc: Some("The values the circuit declares its instance cells to hold.".to_owned()),
                name: format!("{definition}.PublicInputs"),
                signature: "(F : Type)".to_owned(),
                interface: true,
                fields: fields(
                    &names,
                    self.layout
                        .instance_values
                        .iter()
                        .map(|value| ("F".to_owned(), value.value_type.as_deref()))
                        .collect(),
                ),
            };
            out.push('\n');
            out.push_str(&interface.render(&mut declared)?);
            declared.declare(&format!("{definition}.publicInputs"))?;
            writeln!(
                out,
                "\n/-- The declared values, read from the instance cells. -/\ndef {definition}.publicInputs (instances : Nat → Nat → F) : {definition}.PublicInputs F where",
            )
            .unwrap();
            for (value, name) in self.layout.instance_values.iter().zip(&names) {
                writeln!(
                    out,
                    "  {name} := instances {} {}",
                    value.instance_column, value.row
                )
                .unwrap();
            }
        }

        out.push_str("\nend Layout\n");
        writeln!(out, "\nend {namespace}").unwrap();
        Ok(out)
    }
}

/// A `Vector` of `cells`, whose lines after the first are indented by `indent`.
fn vector(cells: &[String], indent: &str) -> String {
    cells
        .chunks(VECTOR_LITERAL_CELLS)
        .map(|cells| {
            format!(
                "#v[\n{indent}  {}\n{indent}]",
                cells.join(&format!(",\n{indent}  "))
            )
        })
        .collect::<Vec<_>>()
        .join(" ++ ")
}

/// The fields of a value of the structure `structure` of `bound`, each as
/// `«name» := <value>`, whose lines after the first are indented by `indent`.
/// `read` is the Lean term of a cell.
fn bound_fields(
    bound: &BinaryBound,
    structure: usize,
    values: &[BoundValue],
    read: &dyn Fn(Cell) -> String,
    indent: &str,
) -> Result<Vec<String>, RenderError> {
    let fields = &bound.structures[structure].fields;
    if fields.len() != values.len() {
        return Err(RenderError::BinaryBound);
    }
    fields
        .iter()
        .zip(values)
        .map(|((name, holds), value)| {
            let value = match (*holds, value) {
                (BoundField::Cells(count), BoundValue::Cells(cells)) if count == cells.len() => {
                    let cells: Vec<_> = cells.iter().map(|&cell| read(cell)).collect();
                    match &cells[..] {
                        [cell] => cell.clone(),
                        cells => vector(cells, indent),
                    }
                }
                (BoundField::Structure(index), BoundValue::Structure(values))
                    if index < structure =>
                {
                    let inner = format!("{indent}  ");
                    let fields = bound_fields(bound, index, values, read, &inner)?;
                    format!(
                        "{{\n{inner}{}\n{indent}}}",
                        fields.join(&format!(",\n{inner}"))
                    )
                }
                _ => return Err(RenderError::BinaryBound),
            };
            Ok(format!("{} := {value}", lean_identifier(name)))
        })
        .collect()
}

/// A cell of a region: a column and an offset within the region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    /// Whether the column is a fixed column, and otherwise an advice column.
    fixed: bool,
    column: usize,
    offset: usize,
}

impl From<Cell> for Place {
    fn from(cell: Cell) -> Self {
        Place {
            // A region's cells are advice or fixed cells.
            fixed: *cell.column().column_type() != Any::Advice,
            column: cell.column().index(),
            offset: cell.row_offset(),
        }
    }
}

impl Place {
    /// The Lean name of the column type.
    fn column_type(&self) -> &'static str {
        if self.fixed {
            "fixed"
        } else {
            "advice"
        }
    }

    /// Reads the cell of the region `region` from its column at its offset.
    fn read(&self, region: &str) -> String {
        format!(
            "{region}.{} {} {}",
            self.column_type(),
            self.column,
            self.offset
        )
    }
}

/// A cell of a region, placed among every cell of the circuit in synthesis order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Located {
    region: usize,
    /// The position of the cell's first assignment among its region's, or
    /// `usize::MAX` if the region did not assign it.
    order: usize,
    place: Place,
}

/// A value that an equality relates: a constant, an instance cell, or a cell of a
/// region.
///
/// The order is from earlier to later: constants, then instance cells, then cells
/// in synthesis order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    /// A constant, as it is rendered.
    Constant(String),
    Instance {
        column: usize,
        row: usize,
    },
    Cell(Located),
}

/// A cell stated equal to a value that is earlier than it.
#[derive(Clone, Debug)]
struct Tie {
    cell: Located,
    to: Member,
}

impl Tie {
    /// Ties `cell` and `to`, stating the later of the two equal to the earlier.
    fn new(cell: Located, to: Member) -> Self {
        match to {
            Member::Cell(other) if other > cell => Tie {
                cell: other,
                to: Member::Cell(cell),
            },
            to => Tie { cell, to },
        }
    }
}

/// The sets of values that equalities make equal.
///
/// This is the relation the permutation argument enforces: it holds two values
/// equal exactly when some chain of the circuit's equalities joins them, however
/// many times and in whichever direction each equality was declared.
#[derive(Default)]
struct Joined(BTreeMap<Member, Member>);

impl Joined {
    /// A member that stands for the set `member` is in.
    fn set(&self, member: &Member) -> Member {
        let mut member = member;
        while let Some(next) = self.0.get(member) {
            member = next;
        }
        member.clone()
    }

    /// Makes two values equal, returning whether they were not already.
    fn join(&mut self, left: &Member, right: &Member) -> bool {
        let (left, right) = (self.set(left), self.set(right));
        match left.cmp(&right) {
            Ordering::Less => self.0.insert(right, left),
            Ordering::Greater => self.0.insert(left, right),
            Ordering::Equal => return false,
        };
        true
    }
}

/// The name of one more field for `name` in a structure that has `earlier` fields
/// for it already: `name` itself for the first, and then `name (2)`, `name (3)`.
fn distinct(name: &str, earlier: &mut usize) -> String {
    *earlier += 1;
    match *earlier {
        1 => lean_identifier(name),
        count => lean_identifier(&format!("{name} ({count})")),
    }
}

/// The text of a quoted component of a Lean name.
fn unquoted(name: &str) -> &str {
    name.trim_start_matches('«').trim_end_matches('»')
}

/// One field of a rendered structure.
#[derive(Clone, Default)]
struct Field {
    /// A line comment above the field, which titles the group it starts.
    title: Option<String>,
    /// The text of the field's doc comment.
    doc: Option<String>,
    /// The Lean name of the field.
    name: String,
    /// The type of the field.
    statement: String,
}

/// Titles a group of fields, with a comment above the first of them.
fn titled(title: &str, fields: &mut [Field]) {
    if let Some(first) = fields.first_mut() {
        first.title = Some(title.to_owned());
    }
}

/// A structure to render.
struct Structure {
    /// The text of the structure's doc comment.
    doc: Option<String>,
    /// The Lean name of the structure.
    name: String,
    /// The parameters of the structure, and its sort if it is not a type.
    signature: String,
    /// Whether the structure is part of the interface, and otherwise of the layout.
    /// The two refer to different names, which no field may hide.
    interface: bool,
    fields: Vec<Field>,
}

impl Structure {
    /// Renders the structure, and declares its name and those of its fields.
    fn render(&self, declared: &mut Declared) -> Result<String, RenderError> {
        let qualified = &self.name;
        declared.declare(qualified)?;
        for derived in DERIVED_NAMES {
            declared.declare(&format!("{qualified}.{derived}"))?;
        }
        let mut out = String::new();
        if let Some(doc) = &self.doc {
            writeln!(out, "/-- {doc} -/").unwrap();
        }
        write!(out, "structure {} {}", self.name, self.signature).unwrap();
        out.push_str(if self.fields.is_empty() {
            "\n"
        } else {
            " where\n"
        });
        for field in &self.fields {
            let name = canonical(&field.name);
            let hides = if self.interface {
                INTERFACE_REFERENCES
                    .into_iter()
                    .any(|r| canonical(r) == name)
            } else {
                LAYOUT_REFERENCES.into_iter().any(|r| canonical(r) == name) || declared.head == name
            };
            if hides {
                return Err(RenderError::ShadowingField {
                    structure: qualified.clone(),
                    field: field.name.clone(),
                });
            }
            declared.declare(&format!("{qualified}.{}", field.name))?;
            if let Some(title) = &field.title {
                writeln!(out, "  -- {title}").unwrap();
            }
            if let Some(doc) = &field.doc {
                writeln!(out, "  /-- {doc} -/").unwrap();
            }
            writeln!(out, "  {} : {}", field.name, field.statement).unwrap();
        }
        Ok(out)
    }
}

/// The Lean names a rendering has declared.
struct Declared {
    names: BTreeSet<String>,
    /// The first component of the name of the circuit's definition, which the
    /// structures of the circuit refer to.
    head: String,
}

impl Declared {
    /// Nothing declared yet, for a rendering whose circuit is named `definition`.
    fn new(definition: &str) -> Self {
        let head = canonical(definition);
        let head = head.split_inclusive('»').next().unwrap_or_default();
        Declared {
            names: BTreeSet::new(),
            head: format!("{head}."),
        }
    }

    /// Declares `name`, which must not have been declared before.
    fn declare(&mut self, name: &str) -> Result<(), RenderError> {
        if self.names.insert(canonical(name)) {
            Ok(())
        } else {
            Err(RenderError::DuplicateName {
                name: name.to_owned(),
            })
        }
    }
}

/// Writes a Lean name with every component quoted, so that two spellings of one
/// name are the same text.
fn canonical(name: &str) -> String {
    let mut out = String::new();
    let mut component = String::new();
    let mut quoted = false;
    for c in name.chars().chain(['.']) {
        match c {
            '«' => quoted = true,
            '»' => quoted = false,
            '.' if !quoted => {
                write!(out, "«{component}».").unwrap();
                component.clear();
            }
            c => component.push(c),
        }
    }
    out
}

/// The variable `name`, with primes added until no field in `fields` is named as
/// it is.
fn fresh(name: &str, fields: &BTreeSet<String>) -> String {
    let mut name = name.to_owned();
    while fields.contains(&lean_identifier(&name)) {
        name.push('\'');
    }
    name
}

/// What one region states of its own cells.
struct Layout {
    /// The index of the region.
    region: usize,
    /// The variable the shape binds the region as.
    binder: String,
    /// The name of each cell the region assigns.
    cells: CellNames,
    /// The position of the first assignment to each cell among the region's.
    order: BTreeMap<Place, usize>,
    /// Each assignment, as the doc comment, name, and cell of a definition.
    definitions: Vec<(String, String, Place)>,
    /// Each gate and lookup argument applied at an offset, by offset.
    applications: Vec<Field>,
    /// What the region ties each of its cells to, among its own cells, the values
    /// it fixes, and constants: the ties that joined something new, in order.
    ties: Vec<Tie>,
}

impl Layout {
    /// Reads what `region` states of its own cells: the cells of its `footprint`,
    /// and the constraints that it applies, which are `reads`.
    fn new<F: PrimeFieldBits>(
        region: &RecordedRegion<F>,
        footprint: &RegionFootprint<F>,
        reads: &RegionReads,
        constraints: &Constraints,
    ) -> Result<Self, RenderError> {
        let names = lean_names(
            region
                .assignments
                .iter()
                .map(|a| a.name.as_deref().unwrap_or("")),
            "cell",
        );

        // The first assignment to a cell names it wherever it is referred to.
        let mut layout = Layout {
            region: *region.index,
            binder: fresh("r", &names.iter().cloned().collect()),
            cells: CellNames::new(),
            order: BTreeMap::new(),
            definitions: vec![],
            applications: vec![],
            ties: vec![],
        };
        for (position, (assignment, name)) in region.assignments.iter().zip(&names).enumerate() {
            let cell = assignment.cell;
            let place = Place::from(cell);
            layout.cells.entry(place).or_insert_with(|| name.clone());
            layout.order.entry(place).or_insert(position);
            layout.definitions.push((
                format!(
                    "{} column {}, offset {}{}.",
                    match cell.column().column_type() {
                        Any::Advice => "Advice",
                        Any::Fixed => "Fixed",
                        Any::Instance => "Instance",
                    },
                    cell.column().index(),
                    cell.row_offset(),
                    match &assignment.cell_type {
                        Some(cell_type) => format!(" (type {})", doc_text(cell_type)),
                        None => String::new(),
                    },
                ),
                name.clone(),
                place,
            ));
        }

        let mut joined = Joined::default();
        let mut ties = vec![];
        let mut relate = |cell: Located, to: Member| {
            if joined.join(&Member::Cell(cell), &to) {
                ties.push(Tie::new(cell, to));
            }
        };
        if let Some(&(column, offset)) = region.conflicting_fixed.first() {
            return Err(RenderError::FixedCellAssignedTwice {
                region: region.name.clone(),
                column,
                offset,
            });
        }
        for assignment in &region.assignments {
            match &assignment.kind {
                // A cell copied from an instance cell is related to it by the circuit.
                AssignmentKind::Advice | AssignmentKind::AdviceFromInstance { .. } => (),
                AssignmentKind::Fixed(None) => {
                    return Err(RenderError::UnknownFixedValue {
                        region: region.name.clone(),
                        column: assignment.cell.column().index(),
                        offset: assignment.cell.row_offset(),
                    })
                }
                AssignmentKind::Fixed(Some(value)) | AssignmentKind::AdviceFromConstant(value) => {
                    relate(
                        layout.located(Place::from(assignment.cell)),
                        Member::Constant(constant(value)),
                    );
                }
            }
        }

        let mut enabled = BTreeMap::<usize, BTreeSet<usize>>::new();
        for &(selector, offset) in &footprint.selectors {
            enabled.entry(offset).or_default().insert(selector);
        }
        let definition = |constraint: &Constraint| {
            constraints
                .applied
                .iter()
                .position(|applied| applied.constraints.contains(constraint))
                .expect("every gate and lookup argument is rendered")
        };

        // A constraint that the region applies reads the region's own cells, and
        // the region has none before its first offset.
        if let Some(read) = reads.cells.iter().find(|read| read.cell_offset < 0) {
            return Err(RenderError::ReadOutsideRegion {
                region: region.name.clone(),
                constraint: constraints.applied[definition(&read.constraint)]
                    .lean_name
                    .clone(),
                offset: read.cell_offset,
            });
        }

        // Gates that share a definition are stated once where the region applies
        // several of them.
        let applications = reads
            .applied
            .iter()
            .map(|(offset, constraint)| (*offset, definition(constraint)))
            .collect::<BTreeSet<_>>();
        let nothing_enabled = BTreeSet::new();
        for (offset, definition) in applications {
            let applied = &constraints.applied[definition];
            let enabled = enabled.get(&offset).unwrap_or(&nothing_enabled);
            layout.applications.push(Field {
                name: lean_identifier(&format!("{} @ {offset}", applied.label)),
                statement: applied.at(&layout.binder, offset, enabled),
                ..Field::default()
            });
        }

        // A fixed cell that a constraint reads and the region did not assign is zero.
        let unassigned_fixed = reads
            .cells
            .iter()
            .filter(|read| read.column.column_type() == &Any::Fixed)
            .filter_map(|read| {
                let offset = usize::try_from(read.cell_offset).ok()?;
                (!footprint.cells.contains(&(read.column, offset))).then_some(Place {
                    fixed: true,
                    column: read.column.index(),
                    offset,
                })
            })
            .collect::<BTreeSet<_>>();
        for place in unassigned_fixed {
            relate(layout.located(place), Member::Constant(constant(&F::ZERO)));
        }

        let is_local = |cell: &Cell| *cell.region_index() == *region.index;
        for constraint in &region.constraints {
            match constraint {
                RecordedConstraint::Equal(left, right) if is_local(left) && is_local(right) => {
                    relate(
                        layout.located(Place::from(*left)),
                        Member::Cell(layout.located(Place::from(*right))),
                    );
                }
                RecordedConstraint::Constant(cell, value) if is_local(cell) => {
                    relate(
                        layout.located(Place::from(*cell)),
                        Member::Constant(constant(value)),
                    );
                }
                RecordedConstraint::Equal(..) | RecordedConstraint::Constant(..) => (),
            }
        }
        layout.ties = ties;
        Ok(layout)
    }

    /// The cell of the region at `place`, among every cell of the circuit.
    fn located(&self, place: Place) -> Located {
        Located {
            region: self.region,
            order: self.order.get(&place).copied().unwrap_or(usize::MAX),
            place,
        }
    }

    /// Reads the cell at `place` of the region `region`, by the name of its first
    /// assignment in the region's shape, or directly if the region never assigned
    /// it. `namespace` qualifies the name.
    fn read(&self, place: Place, namespace: &str, region: &str) -> String {
        match self.cells.get(&place) {
            Some(name) => format!("{namespace}{name} {region}"),
            None => place.read(region),
        }
    }

    /// The name of the field that states what the cell at `place` equals.
    fn field(&self, place: Place) -> String {
        match self.cells.get(&place) {
            Some(name) => name.clone(),
            None => lean_identifier(&format!(
                "{} {} @ {}",
                place.column_type(),
                place.column,
                place.offset
            )),
        }
    }

    /// Renders the shape of the region under the Lean name `name`: the definitions
    /// of its cells, and then the structure of what it states of them.
    fn render(&self, name: &str, declared: &mut Declared) -> Result<String, RenderError> {
        let mut out = String::new();
        if !self.definitions.is_empty() {
            writeln!(out, "\nnamespace Cell.{name}").unwrap();
        }
        for (doc, cell, place) in &self.definitions {
            declared.declare(&format!("Cell.{name}.{cell}"))?;
            writeln!(
                out,
                "/-- {doc} -/\ndef {cell} (r : Region F) : F := {}",
                place.read("r"),
            )
            .unwrap();
        }
        if !self.definitions.is_empty() {
            writeln!(out, "end Cell.{name}").unwrap();
        }

        let namespace = format!("Cell.{name}.");
        let mut stated = BTreeMap::new();
        let mut fields = vec![];
        for tie in &self.ties {
            let field = self.field(tie.cell.place);
            fields.push(Field {
                name: distinct(unquoted(&field), stated.entry(field.clone()).or_insert(0)),
                statement: format!(
                    "{} = {}",
                    self.read(tie.cell.place, &namespace, &self.binder),
                    match &tie.to {
                        Member::Constant(value) => value.clone(),
                        // A region ties none of its cells to an instance cell.
                        Member::Instance { column, row } => format!("instances {column} {row}"),
                        Member::Cell(other) => self.read(other.place, &namespace, &self.binder),
                    }
                ),
                ..Field::default()
            });
        }
        titled("Cells the region fixes or holds equal.", &mut fields);
        let mut applications = self.applications.clone();
        titled("Gates and lookup arguments, by offset.", &mut applications);
        fields.extend(applications);

        out.push('\n');
        out.push_str(
            &Structure {
                doc: None,
                name: format!("Shape.{name}"),
                signature: format!("({} : Region F) : Prop", self.binder),
                interface: false,
                fields,
            }
            .render(declared)?,
        );
        Ok(out)
    }
}

/// A region or a namespace, as a child of the namespace it was entered in.
struct Child<'a> {
    /// The Lean name of the field that holds the child.
    field: String,
    /// The name the field is derived from: that of the child's annotation, or of
    /// the outermost of the namespaces that were collapsed into the child.
    name: &'a str,
    /// What an empty name is read as.
    fallback: &'static str,
    kind: Kind,
    /// The children of a namespace, in the order the circuit first entered them.
    children: Vec<Child<'a>>,
}

/// What a node of the tree of regions is.
#[derive(Clone)]
enum Kind {
    /// The region of this index.
    Region(usize),
    Namespace {
        /// The entry of the namespace, which tells it from others of its name.
        entry: usize,
        family: Family,
    },
}

/// Arranges the regions under the namespaces each was entered in, collapses each
/// namespace that has one child into that child, and names every child among its
/// siblings.
fn tree<F>(regions: &[RecordedRegion<F>]) -> Vec<Child<'_>> {
    let mut root = vec![];
    for (index, region) in regions.iter().enumerate() {
        let mut children = &mut root;
        for namespace in &region.namespaces {
            let entered = children.iter().position(|child: &Child<'_>| {
                matches!(child.kind, Kind::Namespace { entry, .. } if entry == namespace.entry)
            });
            let position = entered.unwrap_or(children.len());
            if entered.is_none() {
                children.push(Child {
                    field: String::new(),
                    name: &namespace.name,
                    fallback: "namespace",
                    kind: Kind::Namespace {
                        entry: namespace.entry,
                        family: Family::of(namespace),
                    },
                    children: vec![],
                });
            }
            children = &mut children[position].children;
        }
        children.push(Child {
            field: String::new(),
            name: &region.name,
            fallback: "region",
            kind: Kind::Region(index),
            children: vec![],
        });
    }
    let mut root = collapse(root);
    name_children(&mut root);
    root
}

/// Replaces each namespace that has exactly one child by that child, throughout
/// a tree, from the leaves up, so that a chain of such namespaces becomes the
/// child at its end.
///
/// The child takes the name of the namespace, and so in the end that of the
/// outermost namespace of a chain. A namespace that is the child and identified
/// no component takes the component of the namespace collapsed into it, if that
/// identified one.
fn collapse(children: Vec<Child<'_>>) -> Vec<Child<'_>> {
    children
        .into_iter()
        .map(|mut child| {
            child.children = collapse(child.children);
            if child.children.len() != 1 {
                return child;
            }
            let mut only = child.children.remove(0);
            only.name = child.name;
            only.fallback = child.fallback;
            if let (
                Kind::Namespace {
                    family: family @ Family::Namespace(_),
                    ..
                },
                Kind::Namespace {
                    family: component @ Family::Component(_),
                    ..
                },
            ) = (&mut only.kind, child.kind)
            {
                *family = component;
            }
            only
        })
        .collect()
}

/// Names each child among its siblings, throughout a tree.
fn name_children(children: &mut [Child<'_>]) {
    let fields = sibling_names(children.iter().map(|child| (child.name, child.fallback)));
    for (child, field) in children.iter_mut().zip(fields) {
        child.field = field;
        name_children(&mut child.children);
    }
}

/// Collects the field name of every node of a tree.
fn field_names(children: &[Child<'_>], fields: &mut BTreeSet<String>) {
    for child in children {
        fields.insert(child.field.clone());
        field_names(&child.children, fields);
    }
}

/// Finds each region in a tree: `paths[index]` becomes the field names that lead
/// to the region of that index from the root, ending with its own.
fn locate(children: &[Child<'_>], parent: &mut Vec<String>, paths: &mut [Vec<String>]) {
    for child in children {
        parent.push(child.field.clone());
        if let Kind::Region(index) = child.kind {
            paths[index] = parent.clone();
        }
        locate(&child.children, parent, paths);
        parent.pop();
    }
}

/// A child of a node of the tree of regions, as the node's structures state it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Part {
    /// The Lean name of the field that holds the child.
    field: String,
    of: Of,
}

/// What a child of a node is, by what its fields refer to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    /// A region of the shape of this index.
    Region(usize),
    /// A namespace of the shared definition of this index.
    Namespace(usize),
}

/// What the definitions of a namespace are named after: the component that the
/// namespace identified, or else its own name. Only namespaces of one family
/// share a definition.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Family {
    Component(String),
    /// The name of the namespace's annotation, or `namespace` if that is empty.
    Namespace(String),
}

impl Family {
    /// The family of a namespace.
    fn of(namespace: &RecordedNamespace) -> Self {
        match &namespace.component {
            Some(component) => Family::Component(component.as_str().to_owned()),
            None if namespace.name.is_empty() => Family::Namespace("namespace".to_owned()),
            None => Family::Namespace(namespace.name.clone()),
        }
    }

    /// The Lean name of the definition of the family that `earlier` others
    /// precede: the family's name for the first, and then `name #1`, `name #2`.
    fn definition(&self, earlier: usize) -> String {
        let (prefix, name) = match self {
            Family::Component(name) => ("Component", name),
            Family::Namespace(name) => ("Namespace", name),
        };
        match earlier {
            0 => format!("{prefix}.{}", lean_identifier(name)),
            earlier => format!(
                "{prefix}.{}",
                lean_identifier(&format!("{name} #{earlier}"))
            ),
        }
    }
}

/// Everything the two structures of a node state. Two namespaces of one family
/// share a definition exactly when this is equal for them, so neither where a
/// namespace is in the tree nor any comment is part of it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Node {
    parts: Vec<Part>,
    /// The equalities the node holds, written from its own cells, each as the
    /// name and the statement of a field.
    equalities: Vec<(String, String)>,
    /// Whether the node's constraints take the instance cells.
    public: bool,
}

/// A definition that one or more namespaces share.
struct Shared {
    family: Family,
    node: Node,
    /// The number of namespaces of the definition.
    uses: usize,
    /// The field names that lead to the first of them from the root.
    first: Vec<String>,
}

/// Finds the definition of each namespace of a tree, children before parents.
struct Sharing<'a> {
    /// The index of the shape of each region.
    shapes: &'a [usize],
    /// The equalities each node holds, by the field names that lead to the node.
    equalities: &'a BTreeMap<Vec<String>, Vec<Field>>,
    /// The nodes that hold an equality with an instance cell.
    public: &'a BTreeSet<Vec<String>>,
    /// The definitions found, each after those its parts refer to.
    definitions: Vec<Shared>,
    definition_of: BTreeMap<(Family, Node), usize>,
}

impl Sharing<'_> {
    /// Reads the node at `path`, after finding the definition of each namespace
    /// below it.
    fn node(&mut self, children: &[Child<'_>], path: &mut Vec<String>) -> Node {
        let mut public = self.public.contains(path);
        let mut parts = vec![];
        for child in children {
            let of = match &child.kind {
                Kind::Region(index) => Of::Region(self.shapes[*index]),
                Kind::Namespace { family, .. } => {
                    path.push(child.field.clone());
                    let node = self.node(&child.children, path);
                    public |= node.public;
                    let family = family.clone();
                    let found = self.definitions.len();
                    let definition = *self
                        .definition_of
                        .entry((family.clone(), node.clone()))
                        .or_insert(found);
                    if definition == found {
                        self.definitions.push(Shared {
                            family,
                            node,
                            uses: 0,
                            first: path.clone(),
                        });
                    }
                    self.definitions[definition].uses += 1;
                    path.pop();
                    Of::Namespace(definition)
                }
            };
            parts.push(Part {
                field: child.field.clone(),
                of,
            });
        }
        let equalities = self.equalities.get(path).into_iter().flatten();
        Node {
            parts,
            equalities: equalities
                .map(|field| (field.name.clone(), field.statement.clone()))
                .collect(),
            public,
        }
    }
}

/// The names that the structures of the nodes refer to.
struct Names<'a> {
    /// The variable that a structure binds the cells of its node as.
    cells: &'a str,
    /// The variable that a structure binds the instance cells as.
    instances: &'a str,
    /// The Lean name of each shape.
    shapes: &'a [String],
    /// The Lean name of each shared definition of a namespace.
    namespaces: Vec<String>,
    /// Whether the constraints of each shared definition take the instance cells.
    public: Vec<bool>,
}

impl Names<'_> {
    /// The parameter that binds the instance cells, for a structure that takes
    /// them.
    fn instances_binder(&self, public: bool) -> String {
        if public {
            format!(" ({} : Nat → Nat → F)", self.instances)
        } else {
            String::new()
        }
    }
}

impl Node {
    /// The fields of the structure of the node's cells.
    fn cells(&self, names: &Names<'_>) -> Vec<Field> {
        let mut fields = self
            .parts
            .iter()
            .map(|part| Field {
                name: part.field.clone(),
                statement: match part.of {
                    Of::Region(_) => "Region F".to_owned(),
                    Of::Namespace(definition) => {
                        format!("{}.Cells F", names.namespaces[definition])
                    }
                },
                ..Field::default()
            })
            .collect::<Vec<_>>();
        self.divide(&mut fields, 0);
        fields
    }

    /// The fields of the structure of what the circuit states of the node's cells,
    /// and then `stated`.
    fn constraints(&self, names: &Names<'_>, stated: Vec<Field>) -> Vec<Field> {
        let mut fields = self
            .parts
            .iter()
            .map(|part| {
                let (cells, field) = (names.cells, &part.field);
                Field {
                    name: field.clone(),
                    statement: match part.of {
                        Of::Region(shape) => {
                            format!("Shape.{} {cells}.{field}", names.shapes[shape])
                        }
                        Of::Namespace(definition) => format!(
                            "{}.Constraints {cells}.{field}{}",
                            names.namespaces[definition],
                            if names.public[definition] {
                                format!(" {}", names.instances)
                            } else {
                                String::new()
                            }
                        ),
                    },
                    ..Field::default()
                }
            })
            .collect::<Vec<_>>();
        let mut equalities = self
            .equalities
            .iter()
            .map(|(name, statement)| Field {
                name: name.clone(),
                statement: statement.clone(),
                ..Field::default()
            })
            .collect::<Vec<_>>();
        titled("Equalities that leave a region.", &mut equalities);
        let others = usize::from(!equalities.is_empty()) + usize::from(!stated.is_empty());
        self.divide(&mut fields, others);
        fields.extend(equalities);
        fields.extend(stated);
        fields
    }

    /// Titles each run of `fields`, which are those of the node's children in
    /// order, that are all namespaces or all regions. None is titled if the
    /// structure they are in has one such run and no section among its `others`,
    /// or if the node has three or more children and every run is one child, so
    /// that the kinds alternate and a title would precede each field.
    fn divide(&self, fields: &mut [Field], others: usize) {
        let starts = |index: usize| {
            index == 0
                || matches!(self.parts[index].of, Of::Region(_))
                    != matches!(self.parts[index - 1].of, Of::Region(_))
        };
        let runs = (0..self.parts.len()).filter(|index| starts(*index)).count();
        let alternates = runs > 2 && runs == self.parts.len();
        if runs + others < 2 || alternates {
            return;
        }
        for (index, field) in fields.iter_mut().enumerate() {
            if starts(index) {
                field.title = Some(
                    match self.parts[index].of {
                        Of::Region(_) => "Regions.",
                        Of::Namespace(_) => "Child namespaces.",
                    }
                    .to_owned(),
                );
            }
        }
    }
}

/// Describes one namespace, with the component it identified.
fn namespace_text(namespace: &RecordedNamespace) -> String {
    match &namespace.component {
        Some(component) => format!(
            "{} [{}]",
            doc_text(&namespace.name),
            doc_text(component.as_str())
        ),
        None => doc_text(&namespace.name),
    }
}

/// Describes a namespace stack, outermost first.
pub(super) fn namespaces(namespaces: &[RecordedNamespace]) -> String {
    if namespaces.is_empty() {
        return String::new();
    }
    let path = namespaces
        .iter()
        .map(namespace_text)
        .collect::<Vec<_>>()
        .join(" / ");
    format!(" Namespaces: {path}.")
}
