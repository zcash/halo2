//! Transcribes the binary circuit of the segments of a circuit to Lean.
//!
//! A circuit states part of what it constrains over bits, in the segments that
//! it assigns with [`Layouter::assign_segment`]. [`transcribe`](super::transcribe)
//! builds them in its one pass, in synthesis order, as one [`BinaryCircuit`] with
//! the word additions that each segment is given, which is the circuit that a
//! backend that proves them builds. [`Transcription::binary`] is what it reads of
//! that circuit, and [`BinaryTranscription::to_lean`] renders it as a Lean module
//! of its own.
//!
//! # Annotations
//!
//! A binary circuit is flat: a gate reads slots and derived forms by their index in
//! the whole circuit. Its construction says more, as the synthesis of an
//! arithmetic circuit does. A segment has a name, and so has each of its inputs
//! and of its outputs. In its body, [`Segment::nest`] holds what an operation
//! builds, and names the operation, its inputs, and its outputs.
//! [`Segment::annotate`] names bits that an operation builds on the way, and
//! [`Segment::namespace`] holds what a caller tells apart. Bits are named as a
//! sequence or as an array of words, by their type. The names change nothing
//! about the circuit, so a transcription is of the circuit that a proof is
//! made with.
//!
//! A segment of the circuit and a namespace of a body are the same to a
//! transcription: each holds what is built in it, and may hold others. This
//! module and its rendering call each a segment.
//!
//! # Templates
//!
//! The transcription states each segment over its own slots, its own derived
//! forms, and the wires that are named in it, so that it does not depend on where
//! in the circuit the segment is. Segments of one name that state the same
//! are one [`Template`], which is rendered once however often the circuit uses
//! it. Within a segment:
//!
//! - Wires that the construction names as an input of the segment are a port of
//!   the template: each use supplies them. A later name for the wires of a
//!   port is not another port. A segment that
//!   is given constants is another template for each value of them.
//! - Named wires that are all constants are not a name of the template: the
//!   circuit folds constants into what it builds, so nothing is left to read
//!   them. A segment that the construction entered and built nothing in, as
//!   one whose every input is a constant, is not rendered.
//! - Any other named wires are defined by the template, over its ports, its
//!   slots, its derived forms, and the names that the segments inside it
//!   define. A name that a segment at any depth inside defines is read by the
//!   path of segments to it, `s.«U».«V».«out»`, and never as the slots that it
//!   names.
//!   A name that the segment builds from its ports alone, with no gate, is
//!   defined like any other. Named wires that the segment was not given and
//!   cannot write over what it was given are a port under that name.
//! - A wire from outside that the segment reads through no name is a port of
//!   one bit, called `outer wire`. Wires that only pass through a segment, to a
//!   port of a segment inside it, are a port with the name of that port.
//!
//! A bit is written as the XOR of the widest names that cover it, so a gadget
//! reads best when it names what it is given. Wires can have several names, as
//! a word and a rotation of it do. Where they do, a sequence reads the name of
//! the segment that most of its bits can read at one offset, then a name that
//! the segment is given before one that it defines over the same wires, then a name of a
//! segment directly inside before one of a segment further in, and otherwise
//! the name that the segment gave last, and a sequence that is all the bits of a
//! name reads that name.
//!
//! [`BinaryTranscription::new`] expands the templates again and compares each gate,
//! derived form, word addition, binding, and input with the circuit, so what is
//! rendered is the circuit, whatever the annotations are.
//!
//! # The rendering
//!
//! The module imports [`BINARY_PRELUDE_MODULE`], a module of the Lean library in
//! the `lean` directory of this repository, which declares `Witness`, `Binding`,
//! and `+++`. A `Witness` is the bits that a segment reads: the bit in each of its
//! slots and the bit of each of its derived forms. A segment holds a run of the
//! slots and of the derived forms of the circuit, and numbers each from its own
//! first, so a template does not say where its segments are.
//!
//! Every quoted name is an annotation of the circuit, and the rendering adds to
//! one only a number, where names repeat. A template is `Segment.«<name>»`, and
//! templates of one name that differ are numbered from one in the order in which
//! the circuit first uses them: `Segment.«mix»`, `Segment.«mix #1»`. For a template
//! `Segment.«T»`:
//!
//! - `Segment.«T» F` is a structure: one use of the segment. It extends
//!   `Witness` with a field for each port, and its witness is the witness as
//!   the segment sees it, so `s.slot 0` is the first slot of the segment `s`. If the segment binds cells, it has a field `cells` that holds
//!   them.
//! - `Segment.«T».«x» s` is the sequence of bits that the segment names `x`, as a
//!   `BitVec` of their number whose least significant bit is the first, so
//!   `s.«x»` is a port or a defined name alike. An array of `n` words of `w`
//!   bits is a `Vector (BitVec w) n`, whose word `i` is `s.«x».get i`. Names that repeat are numbered:
//!   `«x»`, `«x #1»`.
//! - `Segment.«T».«U» s` is the segment `U` inside it, as a value of the structure
//!   of its template: `s.shift layout.«U»`, the witness from its first slot and
//!   derived form on, with its ports and its cells. A name
//!   that it defines is `s.«U».«x»`. Where several segments inside one segment
//!   have the same name, every one is numbered from zero: `«U #0»`, `«U #1»`.
//! - `Segment.«T».Layout` is a structure with a field for each part of the
//!   segment, in the order of construction, and `Segment.«T».layout` is its
//!   value. A segment is the segments inside it and what it builds itself, in
//!   any order, and each part starts where the one before it ends, counting
//!   slots and derived forms independently, as `Size` of the prelude does. The
//!   field `«U»` is where `U` starts. The field `own<i>` is where what the
//!   segment builds itself after a segment inside it starts: the end of that
//!   segment, `«U» + Segment.«V».layout.size` for its template `Segment.«V»`.
//!   The start of the next part adds to it, as a literal, the slots and the
//!   derived forms that the segment builds itself there: `own0 + ⟨1, 0⟩`. What
//!   the segment builds before its first segment inside starts at its start.
//!   The last field, `size`, is where the segment ends. What a segment builds
//!   after a segment inside it reads the witness from where it starts:
//!   `(s.shift layout.own0).slot 0`. Only what the segment builds itself is a
//!   number of its own.
//! - `Segment.«T».Constraints s` is a `Prop`-valued structure with a field for
//!   each thing that the segment states. A segment inside it is the field
//!   `«U» : s.«U».Constraints`. The circuit names nothing else that a segment
//!   states, so the other fields are named by what they constrain, as plain
//!   identifiers: `slot<i>` is the gate whose output is slot `i`, `derived<i>` a
//!   derived form, `addition<i>` the word addition whose sum starts at slot `i`,
//!   and `binding<i>` binding `i`, which states of a cell of `s.cells`. A comment
//!   gives the slots that are inputs, which nothing constrains.
//!
//!   Consecutive gates that read the same names, each at the next bit, are one
//!   field `slots<i>`, which states all of them of a word: `s.slots i` is
//!   `linear ^^^ (left &&& right)`. A bit that every one of the gates reads is
//!   the word `BitVec.fill n bit`. Gates that each read the output of the gate
//!   before, as the carries of an addition do, state of `s.slots (i + 1)` over
//!   `s.slots i`. Consecutive derived forms are likewise one field
//!   `deriveds<i>`.
//!
//!   A gate each of whose factors reads all that its affine term reads holds
//!   `l + (l + x) * (l + y)`, the bit that at least two of `l`, `x`, and `y`
//!   are, and is stated as `Bool.majority l x y`, or of a word as
//!   `BitVec.majority l x y`. The carries of an addition are such gates. The
//!   prelude declares both in its own namespace, where no name of a segment
//!   hides them.
//!
//! A sequence of bits is written with what Lean declares for a `BitVec`. The
//! prelude adds `s.slots k` and `s.deriveds k`, the slots and the derived forms
//! from number `k` on, as many as the type that Lean expects of the term has
//! bits, and `low +++ high`, which is `high ++ low`: the bits of `low` and then
//! the bits of `high`. A sequence that is the XOR of whole names, each rotated
//! or shifted by its own amount, and of a constant, is written as that:
//! `(s.«a» ^^^ s.«b»).rotateRight 7 ^^^ (s.«a» >>> 3) ^^^ 0x1#32`. `words` cuts a sequence of bits into the words of an
//! array, and `unwords` is the bits of each word of an array in turn. A port
//! that takes one word of an array, or the bits of a whole name, reads it by
//! that name, whatever its bits are.
//!
//! # The cells that a segment binds
//!
//! The cells of the arithmetic circuit that a segment binds are a structure with
//! named fields, in the order in which the segment binds them:
//!
//! - The cells of consecutive bindings of consecutive bits of one name are a
//!   field of that name: `F` for one cell, and otherwise a `Vector`. A hash that
//!   names its `preimage` and binds each nibble of it has a field `«preimage»`.
//!   If the bindings are each of as many bits, the segment
//!   states them once, as `BindSlices modulus s.cells.«preimage» 4 s.«preimage»`:
//!   cell `i` is bits `4 * i` to `4 * i + 3` of the preimage. Otherwise binding
//!   `k` states of `s.cells.«preimage».get k`.
//! - The cells of any other consecutive bindings are a field `«cell»`.
//! - The cells of a segment inside it are a field of the name of that segment, of
//!   the structure of its template, which the segment is given as its `cells`.
//!
//! `Circuit slot derived cells` states the whole circuit: `Constraints` of the
//! last template, of the cells that the whole circuit binds.
//!
//! A cell is bound at the end of the segment of the circuit whose bits it holds:
//! first each cell that an input of the segment is read from, and then each cell
//! that a region assigns from bits of the segment. A transcription keeps the
//! cell itself, and never where a floor planner would put it.
//! [`Transcription::to_lean`] declares the structures and reads each cell by its
//! path through the regions of the arithmetic circuit, and
//! [`BinaryTranscription::to_lean`] with [`BoundCells`] refers to those
//! structures. Without them the module declares the structures itself, as
//! `Segment.«T».Cells`, and says nothing of which cells of the arithmetic circuit
//! they are.
//!
//! The two are the components of one circuit: [`JoinedCircuit`] renders the
//! module that states the whole circuit, of the modules of the two.
//!
//! [`Layouter::assign_segment`]: crate::circuit::Layouter::assign_segment
//! [`Segment::namespace`]: crate::circuit::binary::Segment::namespace
//! [`Segment::nest`]: crate::circuit::binary::Segment::nest
//! [`Segment::annotate`]: crate::circuit::binary::Segment::annotate
//! [`Transcription::binary`]: super::Transcription::binary
//! [`Transcription::to_lean`]: super::Transcription::to_lean

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use super::{constraints::doc_text, BinaryBound, BoundField, BoundStructure, BoundValue};
use crate::circuit::{
    binary::{
        annotations::{Event, Mark},
        word_additions::Bit,
        Affine, BinaryCircuit, Wire,
    },
    footprint::SegmentRequests,
    Cell,
};

/// A cell that the binary circuit binds: it holds, as an integer, the bits in
/// consecutive slots of the circuit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Binding {
    /// The cell.
    pub(crate) cell: Cell,
    /// The first slot of the bits.
    pub(crate) start: usize,
    /// The number of bits.
    pub(crate) width: usize,
    /// The number of names that the construction of the circuit had given
    /// before the binding: the namespace that is open after that many names
    /// holds the binding.
    pub(crate) names: usize,
}

/// The cells that the binary circuit of `segments` binds, in the order of the
/// segments that hold the bindings.
///
/// A cell is bound at the end of the segment whose bits it holds, where every
/// name of the segment can name those bits: first each cell that an input is
/// read from, and then each cell that a region assigned from bits of the
/// segment.
pub(crate) fn bindings(segments: &SegmentRequests) -> Vec<Binding> {
    segments
        .footprints()
        .iter()
        .flat_map(|segment| {
            let inputs = segment
                .inputs
                .iter()
                .filter_map(|input| Some((input.cell?, &input.slots)));
            let assigned = segment.cells.iter().map(|(cell, slots)| (*cell, slots));
            inputs.chain(assigned).map(|(cell, slots)| Binding {
                cell,
                start: slots.start,
                width: slots.len(),
                names: segment.names,
            })
        })
        .collect()
}

/// A wire of the whole circuit: a slot, or a derived form above every slot.
type Key = u64;

const DERIVED: Key = 1 << 32;

fn key(wire: Wire) -> Key {
    match wire {
        Wire::Witness(slot) => Key::from(slot),
        Wire::Derived(index) => DERIVED | Key::from(index),
    }
}

/// A bit of the whole circuit: a constant, and the wires whose XOR with it is the bit.
type Form = (bool, Vec<Key>);

fn form(circuit: &BinaryCircuit, affine: &Affine) -> Form {
    let mut wires: Vec<_> = circuit.wires(affine).map(key).collect();
    wires.sort_unstable();
    (affine.constant(), wires)
}

/// One term of an [`Expr`], read within one template.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Atom {
    /// A bit of a port or of a named sequence of wires of the template.
    Name {
        /// The index of the name in [`Template::names`].
        name: usize,
        /// The index of the bit.
        bit: usize,
    },
    /// A bit of a named sequence of wires that a use of another template defines.
    Child {
        /// The index of the use in [`Template::items`].
        child: usize,
        /// The index of the name among those that the template that is used lets
        /// be read: its [`Template::names`], then its [`Template::inner`].
        name: usize,
        /// The index of the bit.
        bit: usize,
    },
    /// A slot, counted from the first slot of the template.
    Slot(usize),
    /// A derived form, counted from the first derived form of the template.
    Derived(usize),
}

/// A bit: the XOR of a constant and of atoms.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Expr {
    /// The constant.
    pub constant: bool,
    /// The atoms.
    pub atoms: Vec<Atom>,
}

/// The two bits that a gate holds the majority of with its affine term, if each
/// factor of its product reads all that the affine term reads: the gate holds
/// `l + (l + x) * (l + y)`, which is the bit that at least two of `l`, `x`, and
/// `y` are.
fn majority(linear: &Expr, factors: &[Expr; 2]) -> Option<[Expr; 2]> {
    let reads_linear = |factor: &Expr| linear.atoms.iter().all(|atom| factor.atoms.contains(atom));
    if linear.atoms.is_empty() || !factors.iter().all(reads_linear) {
        return None;
    }
    let without = |factor: &Expr| Expr {
        constant: factor.constant ^ linear.constant,
        atoms: factor
            .atoms
            .iter()
            .copied()
            .filter(|atom| !linear.atoms.contains(atom))
            .collect(),
    };
    Some([without(&factors[0]), without(&factors[1])])
}

/// A Lean term as an argument of an application.
fn argument(term: String) -> String {
    let mut depth = 0usize;
    let mut closes = None;
    for (at, c) in term.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && closes.is_none() {
                    closes = Some(at);
                }
            }
            _ => {}
        }
    }
    let enclosed = term.starts_with('(') && closes == Some(term.len() - 1);
    if enclosed && !term.contains(' ') {
        term[1..term.len() - 1].into()
    } else if enclosed || !term.contains(' ') {
        term
    } else {
        format!("({term})")
    }
}

/// A name of a template.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Name {
    /// The name that the construction gave.
    pub name: String,
    /// The number of bits.
    pub width: usize,
    /// The number of bits of each word, for a name of an array of words.
    pub word: Option<usize>,
    /// The bits, for a name that the template defines. A port has none: each
    /// use of the template supplies its bits.
    pub bits: Option<Vec<Expr>>,
    /// Whether the construction gave this name. Otherwise it stands for wires from
    /// outside the segment that the construction did not name inside it.
    pub annotated: bool,
}

/// A part of a template, in the order of construction.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    /// Consecutive slots that the witness supplies.
    Inputs {
        /// The first slot.
        slot: usize,
        /// The number of slots.
        count: usize,
    },
    /// A slot that holds `linear + left * right`.
    Gate {
        /// The slot.
        output: usize,
        /// The affine term.
        linear: Expr,
        /// The factors of the product, if the gate has one.
        product: Option<[Expr; 2]>,
    },
    /// A derived form.
    Derived {
        /// The index of the form.
        index: usize,
        /// Its value.
        value: Expr,
    },
    /// Consecutive slots that hold the sum of words as an integer: the wrapping sum,
    /// then the overflow.
    Addition {
        /// The words, each least significant bit first.
        words: Vec<Vec<Expr>>,
        /// The first slot of the sum.
        output: usize,
        /// The number of slots of the overflow.
        carry_width: usize,
    },
    /// A cell of the arithmetic circuit that holds bits as an integer.
    Binding {
        /// The index of the binding among the bindings of the segment and of the
        /// segments inside it, in the order in which the circuit makes them.
        index: usize,
        /// The bits, least significant first.
        bits: Vec<Expr>,
    },
    /// The definition of the name at this index of [`Template::names`].
    Define(usize),
    /// A use of another template.
    Child {
        /// The index of the template in [`BinaryTranscription::templates`].
        template: usize,
        /// Its first slot.
        slot: usize,
        /// Its first derived form.
        derived: usize,
        /// Its first binding.
        bindings: usize,
        /// The bits of each of its ports, in order.
        ports: Vec<Vec<Expr>>,
    },
}

/// What every segment of one name and one content states.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Template {
    /// The name of the segments.
    pub name: String,
    /// The number of slots.
    pub slots: usize,
    /// The number of derived forms.
    pub derived: usize,
    /// The ports and the named sequences of wires.
    pub names: Vec<Name>,
    /// The parts.
    pub items: Vec<Item>,
    /// The names that the segments inside define, at any depth, in the order of
    /// construction: the item of the segment, and the index of the name among
    /// those that its template lets be read, which are its names and then its
    /// own names of this kind.
    pub inner: Vec<(usize, usize)>,
}

/// The name at an index among those that a template lets be read: the items of
/// the segments that it is read through, each in the template of the one before,
/// then the template that defines the name and its index in
/// [`Template::names`].
fn reach(
    templates: &[Template],
    mut template: usize,
    mut name: usize,
) -> (Vec<usize>, usize, usize) {
    let mut path = Vec::new();
    while name >= templates[template].names.len() {
        let (item, inner) = templates[template].inner[name - templates[template].names.len()];
        let Item::Child { template: used, .. } = templates[template].items[item] else {
            unreachable!("a name of a segment inside this one")
        };
        path.push(item);
        template = used;
        name = inner;
    }
    (path, template, name)
}

impl Template {
    /// The indices in [`Self::names`] of the ports, in order.
    pub fn ports(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.names.len()).filter(|&name| self.names[name].bits.is_none())
    }
}

/// A binary circuit that cannot be read as the segments of its construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BinaryError {
    /// The names of the construction do not nest, or do not follow its order.
    Annotations(&'static str),
    /// The templates do not expand to the circuit.
    Mismatch(String),
    /// A segment would declare a Lean name twice, or a name that the rendering
    /// declares beside it, or a name that Lean cannot quote.
    Name {
        /// The segment.
        segment: String,
        /// The Lean name.
        name: String,
    },
}

impl fmt::Display for BinaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BinaryError::Annotations(reason) => write!(f, "binary annotations: {reason}"),
            BinaryError::Mismatch(part) => {
                write!(
                    f,
                    "the templates do not expand to the binary circuit: {part}"
                )
            }
            BinaryError::Name { segment, name } => write!(
                f,
                "the binary segment \"{segment}\" cannot declare the Lean name \"{name}\""
            ),
        }
    }
}

impl std::error::Error for BinaryError {}

/// A binary circuit, as the templates of the segments of its construction.
#[derive(Clone, Debug)]
pub struct BinaryTranscription {
    /// Every template, each after the templates that it uses.
    pub templates: Vec<Template>,
    /// The number of segments that share each template.
    pub uses: Vec<usize>,
    /// The cell of each binding of the circuit, in the order of the segments
    /// that hold the bindings.
    bound: Vec<Cell>,
}

/// Where a rendered module finds the structures of the cells that its circuit
/// binds: those that [`Transcription::to_lean`] declares for the arithmetic
/// circuit.
///
/// [`Transcription::to_lean`]: super::Transcription::to_lean
#[derive(Clone, Copy, Debug)]
pub struct BoundCells<'a> {
    /// The Lean module of the arithmetic circuit.
    pub module: &'a str,
    /// The Lean name that the structures are declared under,
    /// `<namespace>.<definition>.BinaryBound`.
    pub structures: &'a str,
}

/// A circuit that has both an arithmetic component and a binary component: the
/// arithmetic circuit, and the binary circuit, which binds cells of the
/// arithmetic one. [`Self::to_lean`] renders the module that states the whole
/// circuit, of the transcriptions of the two.
///
/// Each of the three modules declares its definitions in the namespace of its own
/// name, so the transcriptions are each a submodule of the module that joins
/// them: `<namespace>.Arithmetic` and `<namespace>.Binary`.
///
/// [`Transcription::to_lean`]: super::Transcription::to_lean
#[derive(Clone, Copy, Debug)]
pub struct JoinedCircuit<'a> {
    /// The Lean module of the circuit.
    pub namespace: &'a str,
    /// The name of the `Prop` that states the circuit.
    pub definition: &'a str,
    /// The Lean module of the arithmetic circuit, which
    /// [`Transcription::to_lean`] renders with the cells that the binary circuit
    /// binds.
    ///
    /// [`Transcription::to_lean`]: super::Transcription::to_lean
    pub arithmetic: &'a str,
    /// The name of the `Prop` of the arithmetic circuit.
    pub arithmetic_definition: &'a str,
    /// The Lean module of the binary circuit, which [`BinaryTranscription::to_lean`]
    /// renders with the [`BoundCells`] of the arithmetic module.
    pub binary: &'a str,
}

impl JoinedCircuit<'_> {
    /// Renders the circuit as a Lean module, which imports the modules of its two
    /// components. `header` is written before `module`.
    ///
    /// The `Prop` is of the cells and the instances of the arithmetic circuit, and
    /// of the bit in each slot and the bit of each derived form of the binary
    /// circuit: the arithmetic circuit holds of the cells, and the binary circuit
    /// holds of the bits and of the cells of the arithmetic circuit that it binds.
    pub fn to_lean(&self, header: &str) -> String {
        let namespace = self.namespace;
        let within = |name: &str| -> String {
            name.strip_prefix(namespace)
                .and_then(|name| name.strip_prefix('.'))
                .unwrap_or(name)
                .to_owned()
        };
        let arithmetic = within(&format!(
            "{}.{}",
            self.arithmetic, self.arithmetic_definition
        ));
        let binary = within(&format!("{}.Circuit", self.binary));
        format!(
            "{header}module\n\n\
             public import {}\n\
             public import {}\n\n\
             @[expose] public section\n\n\
             namespace {namespace}\n\n\
             /-- The whole circuit, of the cells `c` and the instances of the arithmetic \
             circuit, and of\nthe bit in each slot and the bit of each derived form of the \
             binary circuit: the arithmetic\ncircuit holds of the cells, and the binary circuit \
             holds of the bits and of the cells of the\narithmetic circuit that it binds. -/\n\
             def {} {{F : Type}} [Add F] [Sub F] [Mul F] [Neg F] [NatCast F]\n    \
             (c : {arithmetic}.Cells F) (instances : Nat → Nat → F) (slot derived : Nat → Bool) \
             :\n    Prop :=\n  \
             {arithmetic} c instances ∧ {binary} slot derived ({arithmetic}.binaryBound c)\n\n\
             end {namespace}\n",
            self.arithmetic, self.binary, self.definition,
        )
    }
}

/// What a field of the cells of a template holds.
#[derive(Clone, Copy)]
enum CellsOf {
    /// The cells of this many consecutive bindings of the template itself.
    Bindings(usize),
    /// The cells of a segment inside it, of this template.
    Child(usize),
}

/// The cells that a template binds, as named fields in the order in which it
/// binds them.
#[derive(Default)]
struct CellFields {
    fields: Vec<(String, CellsOf)>,
    /// The field that holds the cell of each binding of the template itself, and
    /// the position of the cell in it, by the index of the binding.
    bindings: HashMap<usize, (usize, usize)>,
    /// The field of each segment inside it that binds cells, by its item.
    children: HashMap<usize, usize>,
}

/// The name whose bits `bits` are, in order, and the index of the first of them.
fn bound_name(bits: &[Expr]) -> Option<(usize, usize)> {
    let bit = |expr: &Expr| match (expr.constant, &expr.atoms[..]) {
        (false, &[Atom::Name { name, bit }]) => Some((name, bit)),
        _ => None,
    };
    let (name, first) = bit(bits.first()?)?;
    bits.iter()
        .zip(first..)
        .all(|(expr, at)| bit(expr) == Some((name, at)))
        .then_some((name, first))
}

impl BinaryTranscription {
    /// Reads `circuit`, which is the whole circuit: the last template. The cell of
    /// each of `bindings` holds bits of it.
    ///
    /// A circuit whose builder recorded no annotations is one template.
    pub(crate) fn new(circuit: &BinaryCircuit, bindings: &[Binding]) -> Result<Self, BinaryError> {
        let mut reader = Reader::new(circuit, bindings)?;
        reader.read()?;
        let transcription = BinaryTranscription {
            bound: bindings.iter().map(|binding| binding.cell).collect(),
            uses: reader.uses,
            templates: reader.templates,
        };
        transcription.check(circuit, bindings)?;
        Ok(transcription)
    }

    /// The template of the whole circuit.
    pub fn root(&self) -> &Template {
        self.templates.last().expect("a circuit has a template")
    }

    /// The number of bindings of each template.
    fn bindings(&self) -> Vec<usize> {
        let mut bindings = Vec::<usize>::with_capacity(self.templates.len());
        for template in &self.templates {
            let count = template
                .items
                .iter()
                .map(|item| match item {
                    Item::Binding { .. } => 1,
                    Item::Child { template, .. } => bindings[*template],
                    _ => 0,
                })
                .sum();
            bindings.push(count);
        }
        bindings
    }

    /// The cells that each template binds.
    ///
    /// The cells of consecutive bindings of the bits of one name, in order, are a
    /// field of that name, and the cells of any other consecutive bindings a field
    /// `cell`. The cells of a segment inside the template are a field of the name
    /// of the segment. Fields of one name are numbered.
    fn cell_fields(&self) -> Vec<CellFields> {
        let counts = self.bindings();
        self.templates
            .iter()
            .map(|template| {
                let local = self.local(template);
                let mut fields = CellFields::default();
                let mut raw = Vec::<(&str, CellsOf)>::new();
                // The name that the last binding bound bits of, and the bit after
                // them.
                let mut open = None::<(Option<usize>, usize)>;
                for (item_index, item) in template.items.iter().enumerate() {
                    match item {
                        Item::Binding { index, bits, .. } => {
                            let named = bound_name(bits);
                            let continues = match (open, named) {
                                (Some((Some(last), next)), Some(named)) => (last, next) == named,
                                (Some((None, _)), None) => true,
                                _ => false,
                            };
                            if !continues {
                                let name = named.map_or("cell", |(name, _)| &local.names[name]);
                                raw.push((name, CellsOf::Bindings(0)));
                            }
                            let field = raw.len() - 1;
                            let CellsOf::Bindings(count) = &mut raw[field].1 else {
                                unreachable!("the field of the last binding")
                            };
                            fields.bindings.insert(*index, (field, *count));
                            *count += 1;
                            open = Some((
                                named.map(|(name, _)| name),
                                named.map_or(0, |(_, bit)| bit + bits.len()),
                            ));
                        }
                        Item::Child { template, .. } if counts[*template] > 0 => {
                            fields.children.insert(item_index, raw.len());
                            raw.push((&local.children[&item_index], CellsOf::Child(*template)));
                            open = None;
                        }
                        _ => {}
                    }
                }
                fields.fields = numbered(raw.iter().map(|&(name, _)| name))
                    .into_iter()
                    .zip(raw.iter().map(|&(_, holds)| holds))
                    .collect();
                fields
            })
            .collect()
    }

    /// The cells of one segment of the template `template`, from the next of
    /// `cells` on.
    fn bound_values(
        fields: &[CellFields],
        template: usize,
        cells: &mut impl Iterator<Item = Cell>,
    ) -> Vec<BoundValue> {
        fields[template]
            .fields
            .iter()
            .map(|&(_, holds)| match holds {
                CellsOf::Bindings(count) => BoundValue::Cells(cells.by_ref().take(count).collect()),
                CellsOf::Child(template) => {
                    BoundValue::Structure(Self::bound_values(fields, template, cells))
                }
            })
            .collect()
    }

    /// The cells that the circuit binds, as the circuit names them, by the names
    /// that the binary circuit gives them: a structure for each template that
    /// binds cells, under the name of the template, and the value of the structure
    /// of the whole circuit.
    ///
    /// A structure has a field for the cells of each segment inside the template,
    /// under the name of the segment, and a field for the cells of consecutive
    /// bindings of the template itself: under the name of the wires that they
    /// bind, if those are consecutive bits of one name, and otherwise under `cell`.
    ///
    /// [`Transcription::to_lean`](super::Transcription::to_lean) declares these
    /// structures, which [`Self::to_lean`] refers to.
    pub(super) fn bound_cells(&self) -> BinaryBound {
        let mut cells = self.bound.iter().copied();
        let fields = self.cell_fields();
        let names = numbered(self.templates.iter().map(|template| &template.name[..]));
        let mut indices = vec![usize::MAX; fields.len()];
        let mut structures = Vec::new();
        for (index, (of, name)) in fields.iter().zip(names).enumerate() {
            if of.fields.is_empty() {
                continue;
            }
            indices[index] = structures.len();
            structures.push(BoundStructure {
                name,
                fields: of
                    .fields
                    .iter()
                    .map(|(field, holds)| {
                        let holds = match *holds {
                            CellsOf::Bindings(count) => BoundField::Cells(count),
                            CellsOf::Child(template) => BoundField::Structure(indices[template]),
                        };
                        (field.clone(), holds)
                    })
                    .collect(),
            });
        }
        let cells = Self::bound_values(&fields, fields.len() - 1, &mut cells);
        BinaryBound { structures, cells }
    }
}

/// What allocated a run of slots.
#[derive(Clone, Copy)]
enum SlotItem {
    Input,
    Gate(usize),
    Addition(usize),
}

/// A segment that the construction has entered and not left.
struct Frame {
    name: String,
    slot: usize,
    derived: usize,
    /// The number of bindings before the segment.
    binding: usize,
    names: Vec<Name>,
    /// The index in `known` of each name.
    own: Vec<usize>,
    /// The bits, in the whole circuit, of each name of this segment and of each
    /// name that a segment inside it defined.
    known: Vec<(Known, Vec<Form>)>,
    /// The bits of `known`, by the least wire of each.
    by_least: HashMap<Key, Vec<(usize, usize)>>,
    /// The entries of `known`, and each word of those that are arrays of words, by
    /// their bits: the entry, and the index in it of the first of the bits.
    by_forms: HashMap<Vec<Form>, (usize, usize)>,
    items: Vec<Item>,
    /// What becomes [`Template::inner`], and the index in `known` of each.
    inner: Vec<(usize, usize)>,
    inner_known: Vec<usize>,
}

/// How many bits of a sequence can read each entry of [`Frame::known`] at each
/// offset: bit `i` of the sequence reads bit `i + offset` of the entry, modulo
/// the length of the sequence.
type Votes = HashMap<(usize, Option<usize>), usize>;

/// The place of a bit in the sequence that it is resolved as part of.
#[derive(Clone, Copy)]
struct Within {
    /// The index of the bit.
    bit: usize,
    /// The length of the sequence.
    len: usize,
    /// Whether the bit is only counted, for [`Votes`].
    count: bool,
}

/// A sequence of wires that a segment can read by name.
#[derive(Clone, Copy)]
enum Known {
    /// A name of the segment.
    Own(usize),
    /// A name that the segment inside it at this item lets be read, and whether
    /// a segment inside that one defined it.
    Child(usize, usize, bool),
}

impl Known {
    fn atom(self, bit: usize) -> Atom {
        match self {
            Known::Own(name) => Atom::Name { name, bit },
            Known::Child(child, name, _) => Atom::Child { child, name, bit },
        }
    }
}

impl Frame {
    fn new(name: String, at: Mark, binding: usize) -> Self {
        Frame {
            name,
            slot: at.slots,
            derived: at.derived,
            binding,
            names: Vec::new(),
            own: Vec::new(),
            known: Vec::new(),
            by_least: HashMap::new(),
            by_forms: HashMap::new(),
            items: Vec::new(),
            inner: Vec::new(),
            inner_known: Vec::new(),
        }
    }

    fn is_outside(&self, wire: Key) -> bool {
        if wire & DERIVED == 0 {
            (wire as usize) < self.slot
        } else {
            ((wire & !DERIVED) as usize) < self.derived
        }
    }

    fn local(&self, wire: Key) -> Atom {
        if wire & DERIVED == 0 {
            Atom::Slot(wire as usize - self.slot)
        } else {
            Atom::Derived((wire & !DERIVED) as usize - self.derived)
        }
    }

    fn add_known(&mut self, known: Known, forms: Vec<Form>, word: Option<usize>) -> usize {
        let index = self.known.len();
        for (bit, (_, wires)) in forms.iter().enumerate() {
            if let Some(&least) = wires.first() {
                self.by_least.entry(least).or_default().push((index, bit));
            }
        }
        let own = |known| matches!(known, Known::Own(_));
        let words = word.into_iter().flat_map(|word| {
            forms
                .chunks(word)
                .enumerate()
                .map(move |(i, bits)| (bits, i * word))
        });
        // Constants are written out wherever they are read, under no name.
        let named = |(bits, _): &(&[Form], usize)| bits.iter().any(|(_, wires)| !wires.is_empty());
        for (bits, first) in std::iter::once((&forms[..], 0)).chain(words).filter(named) {
            // A name of the segment is read before the name of an inner segment
            // that has the same bits.
            match self.by_forms.get_mut(bits) {
                Some(found) => {
                    // Words of one array can have the same bits.
                    if found.0 != index && own(known) && !own(self.known[found.0].0) {
                        *found = (index, first);
                    }
                }
                None => {
                    self.by_forms.insert(bits.to_vec(), (index, first));
                }
            }
        }
        if let Known::Child(item, name, _) = known {
            self.inner.push((item, name));
            self.inner_known.push(index);
        }
        self.known.push((known, forms));
        index
    }

    fn add_name(&mut self, name: Name, forms: Vec<Form>) -> usize {
        let index = self.names.len();
        let known = self.add_known(Known::Own(index), forms, name.word);
        self.names.push(name);
        self.own.push(known);
        index
    }

    /// The bits of a name of this segment, in the whole circuit.
    fn forms(&self, name: usize) -> &[Form] {
        &self.known[self.own[name]].1
    }

    /// Writes a bit of the whole circuit over the names of this segment, its own
    /// slots, and its own derived forms. A wire from outside that no name covers
    /// becomes a port of one bit, unless `ports` is false, when there is no result.
    fn resolve(&mut self, form: &Form, ports: bool) -> Option<Expr> {
        self.resolve_in(form, ports, None, &mut Votes::new())
    }

    /// Writes the bits of a sequence, as [`Self::resolve`] writes each.
    ///
    /// Wires that have several names are read by the names that most of the
    /// sequence can be read by at one offset: a sequence that is a name rotated
    /// reads that name throughout, whatever else names some of its wires.
    fn resolve_sequence(&mut self, forms: &[Form], ports: bool) -> Option<Vec<Expr>> {
        let mut votes = Votes::new();
        for (bit, form) in forms.iter().enumerate() {
            let within = Within {
                bit,
                len: forms.len(),
                count: true,
            };
            self.resolve_in(form, false, Some(within), &mut votes);
        }
        forms
            .iter()
            .enumerate()
            .map(|(bit, form)| {
                let within = Within {
                    bit,
                    len: forms.len(),
                    count: false,
                };
                self.resolve_in(form, ports, Some(within), &mut votes)
            })
            .collect()
    }

    fn resolve_in(
        &mut self,
        (constant, wires): &Form,
        ports: bool,
        within: Option<Within>,
        votes: &mut Votes,
    ) -> Option<Expr> {
        let mut constant = *constant;
        let mut rest: BTreeSet<Key> = wires.iter().copied().collect();
        let mut atoms = Vec::new();
        while let Some(&least) = rest.iter().next() {
            // The widest names that start at this wire and lie within the bit.
            let mut widest = Vec::new();
            for &(known, bit) in self.by_least.get(&least).into_iter().flatten() {
                let covered = &self.known[known].1[bit].1;
                if !covered.iter().all(|wire| rest.contains(wire)) {
                    continue;
                }
                let width = |&(known, bit): &(usize, usize)| self.known[known].1[bit].1.len();
                match widest.first().map(width).cmp(&Some(covered.len())) {
                    Ordering::Less => widest = vec![(known, bit)],
                    Ordering::Equal => widest.push((known, bit)),
                    Ordering::Greater => {}
                }
            }
            let offset = |bit: usize| {
                within.map(|within| (bit + within.len - within.bit % within.len) % within.len)
            };
            if within.is_some_and(|within| within.count) {
                for &(known, bit) in &widest {
                    *votes.entry((known, offset(bit))).or_default() += 1;
                }
            }
            // Of those, a name of the segment, then the name that most of the
            // sequence reads at this offset, then a name that the segment is given
            // before one that it defines over the same wires, then a name of a
            // segment directly inside, then the name that the segment gave last: a
            // value is named and then used.
            let cover = widest.into_iter().max_by_key(|&(known, bit)| {
                let own = matches!(self.known[known].0, Known::Own(_));
                let direct = !matches!(self.known[known].0, Known::Child(_, _, true));
                let given = matches!(
                    self.known[known].0,
                    Known::Own(name) if self.names[name].bits.is_none()
                );
                let count = votes.get(&(known, offset(bit))).copied().unwrap_or(0);
                (own, count, given, direct, known)
            });
            if let Some((known, bit)) = cover {
                let (c, covered) = &self.known[known].1[bit];
                constant ^= c;
                for wire in covered {
                    rest.remove(wire);
                }
                atoms.push(self.known[known].0.atom(bit));
            } else if self.is_outside(least) {
                if !ports {
                    return None;
                }
                let name = self.add_name(
                    Name {
                        name: "outer wire".into(),
                        width: 1,
                        word: None,
                        bits: None,
                        annotated: false,
                    },
                    vec![(false, vec![least])],
                );
                rest.remove(&least);
                atoms.push(Atom::Name { name, bit: 0 });
            } else {
                rest.remove(&least);
                atoms.push(self.local(least));
            }
        }
        // The order of the wires of a bit is not part of what a segment states.
        atoms.sort_unstable();
        Some(Expr { constant, atoms })
    }

    /// Writes the bits that the segment names. The whole of a name, or of a word
    /// of one, is read as that name.
    fn resolve_defined(&mut self, forms: &[Form]) -> Vec<Expr> {
        if let Some(&(known, first)) = self.by_forms.get(forms) {
            let known = self.known[known].0;
            return (first..first + forms.len())
                .map(|bit| Expr {
                    constant: false,
                    atoms: vec![known.atom(bit)],
                })
                .collect();
        }
        self.resolve_sequence(forms, true)
            .expect("ports are allowed")
    }

    /// Writes the bits that a segment inside this one takes for a port.
    fn resolve_port(&mut self, name: &Name, forms: &[Form]) -> Vec<Expr> {
        let read = |known: Known, first: usize, count: usize| {
            (first..first + count).map(move |bit| Expr {
                constant: false,
                atoms: vec![known.atom(bit)],
            })
        };
        // The whole of a name, or of a word of one, is read as that name.
        let named = |frame: &Self, bits: &[Form]| {
            frame
                .by_forms
                .get(bits)
                .map(|&(known, first)| read(frame.known[known].0, first, bits.len()))
        };
        if let Some(bits) = named(self, forms) {
            return bits.collect();
        }
        let word = name.word.unwrap_or(forms.len()).max(1);
        let mut bits = Vec::with_capacity(forms.len());
        for chunk in forms.chunks(word) {
            match named(self, chunk) {
                Some(found) => bits.extend(found),
                None => bits.extend(self.resolve_sequence(chunk, false).unwrap_or_default()),
            }
        }
        if bits.len() == forms.len() {
            return bits;
        }
        let outside = forms
            .iter()
            .all(|(_, wires)| wires.iter().all(|&wire| self.is_outside(wire)));
        if outside {
            // Wires that pass through this segment unnamed are one port of it.
            let port = self.add_name(
                Name {
                    name: name.name.clone(),
                    width: forms.len(),
                    word: name.word,
                    bits: None,
                    annotated: false,
                },
                forms.to_vec(),
            );
            return read(Known::Own(port), 0, forms.len()).collect();
        }
        let mut bits = Vec::with_capacity(forms.len());
        for chunk in forms.chunks(word) {
            match named(self, chunk) {
                Some(found) => bits.extend(found),
                None => bits.extend(
                    self.resolve_sequence(chunk, true)
                        .expect("ports are allowed"),
                ),
            }
        }
        bits
    }
}

struct Reader<'a> {
    circuit: &'a BinaryCircuit,
    bindings: &'a [Binding],
    /// What allocated each run of slots, by its first slot.
    slot_items: Vec<(usize, SlotItem)>,
    /// How many derived forms precede each gate.
    through: Vec<usize>,
    next_slot_item: usize,
    next_derived: usize,
    next_binding: usize,
    frames: Vec<Frame>,
    templates: Vec<Template>,
    uses: Vec<usize>,
    index: HashMap<Template, usize>,
}

impl<'a> Reader<'a> {
    fn new(circuit: &'a BinaryCircuit, bindings: &'a [Binding]) -> Result<Self, BinaryError> {
        let mut slot_items: Vec<_> = circuit
            .inputs
            .iter()
            .map(|&slot| (slot as usize, SlotItem::Input))
            .chain(
                circuit
                    .gates
                    .iter()
                    .enumerate()
                    .map(|(i, gate)| (gate.output as usize, SlotItem::Gate(i))),
            )
            .chain(
                circuit
                    .additions
                    .iter()
                    .enumerate()
                    .map(|(i, addition)| (addition.output as usize, SlotItem::Addition(i))),
            )
            .collect();
        slot_items.sort_unstable_by_key(|&(slot, _)| slot);
        let mut next = 0;
        for &(slot, item) in &slot_items {
            if slot != next {
                return Err(BinaryError::Mismatch(format!("slot {next} has no source")));
            }
            next += match item {
                SlotItem::Addition(i) => {
                    circuit.additions[i].width + circuit.additions[i].carry_width
                }
                _ => 1,
            };
        }
        if next != circuit.bits {
            return Err(BinaryError::Mismatch(format!("slot {next} has no source")));
        }
        Ok(Reader {
            circuit,
            bindings,
            slot_items,
            through: circuit.scheduled_gates().map(|(_, _, n)| n).collect(),
            next_slot_item: 0,
            next_derived: 0,
            next_binding: 0,
            frames: vec![Frame::new("circuit".into(), Mark::default(), 0)],
            templates: Vec::new(),
            uses: Vec::new(),
            index: HashMap::new(),
        })
    }

    fn top(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("the circuit is a segment")
    }

    fn derived_until(&mut self, end: usize) {
        let circuit = self.circuit;
        while self.next_derived < end {
            let index = self.next_derived;
            let value = form(circuit, &circuit.derived[index]);
            let frame = self.top();
            let value = frame.resolve(&value, true).expect("ports are allowed");
            let index = index - frame.derived;
            frame.items.push(Item::Derived { index, value });
            self.next_derived += 1;
        }
    }

    /// Gives the segment that the construction is in every part built before `at`,
    /// and every binding before the name at the index `names`.
    fn flush(&mut self, at: Mark, names: usize) -> Result<(), BinaryError> {
        let circuit = self.circuit;
        while let Some(&(slot, item)) = self.slot_items.get(self.next_slot_item) {
            if slot >= at.slots {
                break;
            }
            self.next_slot_item += 1;
            match item {
                SlotItem::Input => {
                    let frame = self.top();
                    let slot = slot - frame.slot;
                    match frame.items.last_mut() {
                        Some(Item::Inputs { slot: first, count }) if *first + *count == slot => {
                            *count += 1
                        }
                        _ => frame.items.push(Item::Inputs { slot, count: 1 }),
                    }
                }
                SlotItem::Gate(i) => {
                    self.derived_until(self.through[i].min(at.derived));
                    let gate = &circuit.gates[i];
                    let linear = form(circuit, &gate.linear);
                    let product = circuit
                        .product(i)
                        .map(|[l, r]| [form(circuit, l), form(circuit, r)]);
                    let frame = self.top();
                    let mut resolve =
                        |form: &Form| frame.resolve(form, true).expect("ports are allowed");
                    let linear = resolve(&linear);
                    let product = product.map(|[l, r]| [resolve(&l), resolve(&r)]);
                    let output = slot - frame.slot;
                    frame.items.push(Item::Gate {
                        output,
                        linear,
                        product,
                    });
                }
                SlotItem::Addition(i) => {
                    let addition = &circuit.additions[i];
                    let frame = self.top();
                    let words = addition
                        .inputs()
                        .map(|word| {
                            let forms: Vec<Form> = word
                                .iter()
                                .map(|&bit| match bit {
                                    Bit::Constant(value) => (value, Vec::new()),
                                    Bit::Witness { slot, inverted } => {
                                        (inverted, vec![Key::from(slot)])
                                    }
                                })
                                .collect();
                            frame
                                .resolve_sequence(&forms, true)
                                .expect("ports are allowed")
                        })
                        .collect();
                    let output = slot - frame.slot;
                    frame.items.push(Item::Addition {
                        words,
                        output,
                        carry_width: addition.carry_width,
                    });
                }
            }
        }
        self.derived_until(at.derived);
        while let Some(binding) = self
            .bindings
            .get(self.next_binding)
            .filter(|binding| binding.names <= names)
        {
            let index = self.next_binding;
            self.next_binding += 1;
            let frame = self.top();
            let forms: Vec<Form> = (binding.start..binding.start + binding.width)
                .map(|slot| (false, vec![slot as Key]))
                .collect();
            let bits = frame
                .resolve_sequence(&forms, true)
                .expect("ports are allowed");
            frame.items.push(Item::Binding {
                index: index - frame.binding,
                bits,
            });
        }
        Ok(())
    }

    /// Leaves the innermost segment, and returns its template with the bits of
    /// its ports in the whole circuit.
    fn close(&mut self, at: Mark) -> (usize, Frame) {
        let mut frame = self.frames.pop().expect("a segment is open");
        let template = Template {
            name: std::mem::take(&mut frame.name),
            slots: at.slots - frame.slot,
            derived: at.derived - frame.derived,
            names: std::mem::take(&mut frame.names),
            items: std::mem::take(&mut frame.items),
            inner: std::mem::take(&mut frame.inner),
        };
        let index = match self.index.get(&template) {
            Some(&index) => index,
            None => {
                let index = self.templates.len();
                self.index.insert(template.clone(), index);
                self.templates.push(template);
                self.uses.push(0);
                index
            }
        };
        self.uses[index] += 1;
        (index, frame)
    }

    fn read(&mut self) -> Result<(), BinaryError> {
        let circuit = self.circuit;
        let none = Vec::new();
        let events = circuit
            .annotations
            .as_ref()
            .map_or(&none, |annotations| &annotations.events);
        for (names, event) in events.iter().enumerate() {
            match event {
                Event::Enter { name, at } => {
                    self.flush(*at, names)?;
                    let frame = Frame::new(name.clone(), *at, self.next_binding);
                    self.frames.push(frame);
                }
                Event::Exit { at } => {
                    self.flush(*at, names)?;
                    if self.frames.len() < 2 {
                        return Err(BinaryError::Annotations("a segment is left twice"));
                    }
                    // A segment that the construction folded away holds nothing
                    // of the circuit.
                    let bindings = self.next_binding;
                    let top = self.top();
                    let folded = (top.slot, top.derived, top.binding)
                        == (at.slots, at.derived, bindings)
                        && top.names.is_empty()
                        && top.items.is_empty();
                    if folded {
                        self.frames.pop();
                        continue;
                    }
                    let (template, child) = self.close(*at);
                    let ports: Vec<_> = self.templates[template].ports().collect();
                    let names = &self.templates[template].names;
                    let parent = self.frames.last_mut().expect("the circuit is a segment");
                    let ports = ports
                        .into_iter()
                        .map(|port| parent.resolve_port(&names[port], child.forms(port)))
                        .collect();
                    let item = parent.items.len();
                    parent.items.push(Item::Child {
                        template,
                        slot: child.slot - parent.slot,
                        derived: child.derived - parent.derived,
                        bindings: child.binding - parent.binding,
                        ports,
                    });
                    for (name, defined) in names.iter().enumerate() {
                        if defined.bits.is_some() && defined.annotated {
                            parent.add_known(
                                Known::Child(item, name, false),
                                child.forms(name).to_vec(),
                                defined.word,
                            );
                        }
                    }
                    for (inner, &known) in child.inner_known.iter().enumerate() {
                        let name = names.len() + inner;
                        let (_, defines, defined) = reach(&self.templates, template, name);
                        parent.add_known(
                            Known::Child(item, name, true),
                            child.known[known].1.clone(),
                            self.templates[defines].names[defined].word,
                        );
                    }
                }
                Event::Wires {
                    name,
                    at,
                    bits,
                    word,
                    input,
                } => {
                    self.flush(*at, names)?;
                    let forms: Vec<Form> = bits
                        .iter()
                        .map(|(constant, wires)| {
                            let mut wires: Vec<_> = wires.iter().copied().map(key).collect();
                            wires.sort_unstable();
                            (*constant, wires)
                        })
                        .collect();
                    let frame = self.top();
                    let outside = forms
                        .iter()
                        .all(|(_, wires)| wires.iter().all(|&wire| frame.is_outside(wire)));
                    let inside = self.frames.len() > 1;
                    if *input && inside && !outside {
                        return Err(BinaryError::Annotations(
                            "a segment is given wires that it allocated",
                        ));
                    }
                    let frame = self.top();
                    // Constants are no wires: what the circuit holds is folded
                    // over them, and nothing reads them.
                    if forms.iter().all(|(_, wires)| wires.is_empty()) {
                        continue;
                    }
                    // Wires that a segment defines without being given them under
                    // any name are read from outside it, so they are a port too.
                    let is_port = inside
                        && outside
                        && (*input || frame.resolve_sequence(&forms, false).is_none());
                    // Wires that the segment takes under one name are not taken
                    // again under another.
                    let taken = frame.by_forms.get(&forms).is_some_and(|&(known, _)| {
                        matches!(frame.known[known].0, Known::Own(name) if frame.names[name].bits.is_none())
                    });
                    if is_port && taken {
                        continue;
                    }
                    let bits = (!is_port).then(|| frame.resolve_defined(&forms));
                    let defined = bits.is_some();
                    let index = frame.add_name(
                        Name {
                            name: name.clone(),
                            width: forms.len(),
                            word: word.filter(|&word| word > 0 && forms.len() % word == 0),
                            bits,
                            annotated: true,
                        },
                        forms,
                    );
                    if defined {
                        frame.items.push(Item::Define(index));
                    }
                }
            }
        }
        if self.frames.len() != 1 {
            return Err(BinaryError::Annotations("a segment is never left"));
        }
        let end = Mark {
            slots: circuit.bits,
            derived: circuit.derived.len(),
            gates: circuit.gates.len(),
            additions: circuit.additions.len(),
        };
        self.flush(end, events.len())?;
        let (_, root) = self.close(end);
        drop(root);
        if self
            .templates
            .last()
            .expect("the root")
            .ports()
            .next()
            .is_some()
        {
            return Err(BinaryError::Annotations(
                "the circuit reads a wire outside it",
            ));
        }
        Ok(())
    }
}

/// The parts of a circuit that an expansion has reached.
struct Seen {
    inputs: Vec<bool>,
    /// The slots that a gate or a word addition has been found to hold.
    held: Vec<bool>,
    /// The derived forms that have been found.
    forms: Vec<bool>,
    gates: usize,
    derived: usize,
    additions: usize,
    bindings: usize,
}

/// A circuit, and where its parts are.
struct Flat<'a> {
    circuit: &'a BinaryCircuit,
    bindings: &'a [Binding],
    /// The gate with its output at each slot.
    gate_at: HashMap<usize, usize>,
    /// The addition with its first output at each slot.
    addition_at: HashMap<usize, usize>,
    is_input: Vec<bool>,
}

impl BinaryTranscription {
    /// Expands the templates and compares each part with the part of `circuit` at
    /// the same slot, derived form, or binding. The expansion must reach every
    /// part of the circuit, and none of them twice.
    fn check(&self, circuit: &BinaryCircuit, bindings: &[Binding]) -> Result<(), BinaryError> {
        let mut gate_at = HashMap::new();
        for (i, gate) in circuit.gates.iter().enumerate() {
            gate_at.insert(gate.output as usize, i);
        }
        let mut addition_at = HashMap::new();
        for (i, addition) in circuit.additions.iter().enumerate() {
            addition_at.insert(addition.output as usize, i);
        }
        let mut is_input = vec![false; circuit.bits];
        for &slot in &circuit.inputs {
            is_input[slot as usize] = true;
        }
        let mut seen = Seen {
            inputs: vec![false; circuit.bits],
            held: vec![false; circuit.bits],
            forms: vec![false; circuit.derived.len()],
            gates: 0,
            derived: 0,
            additions: 0,
            bindings: 0,
        };
        let flat = Flat {
            circuit,
            bindings,
            gate_at,
            addition_at,
            is_input,
        };
        self.expand(&flat, self.templates.len() - 1, [0, 0, 0], &[], &mut seen)?;
        let inputs = seen.inputs.iter().filter(|&&seen| seen).count();
        for (part, found, expected) in [
            ("inputs", inputs, circuit.inputs.len()),
            ("gates", seen.gates, circuit.gates.len()),
            ("derived forms", seen.derived, circuit.derived.len()),
            ("additions", seen.additions, circuit.additions.len()),
            ("bindings", seen.bindings, bindings.len()),
        ] {
            if found != expected {
                return Err(BinaryError::Mismatch(format!(
                    "{found} of {expected} {part}"
                )));
            }
        }
        Ok(())
    }

    fn expand(
        &self,
        flat: &Flat<'_>,
        template: usize,
        [slot, derived, binding]: [usize; 3],
        ports: &[Vec<Form>],
        seen: &mut Seen,
    ) -> Result<Vec<Option<Vec<Form>>>, BinaryError> {
        let Flat {
            circuit,
            gate_at,
            addition_at,
            is_input,
            ..
        } = flat;
        let template = &self.templates[template];
        let mismatch = |part: String| BinaryError::Mismatch(format!("{part} of {}", template.name));
        // The bits of each name in the whole circuit, once they are known.
        let mut values: Vec<Option<Vec<Form>>> = vec![None; template.names.len()];
        for (port, value) in template.ports().zip(ports) {
            values[port] = Some(value.clone());
        }
        // The bits of each name of each template used so far, by its item.
        let mut children: HashMap<usize, Vec<Option<Vec<Form>>>> = HashMap::new();
        type Values = [Option<Vec<Form>>];
        let eval = |values: &Values,
                    children: &HashMap<usize, Vec<Option<Vec<Form>>>>,
                    expr: &Expr|
         -> Result<Form, BinaryError> {
            let mut constant = expr.constant;
            let mut wires = BTreeSet::new();
            let mut toggle = |wire: Key| {
                if !wires.remove(&wire) {
                    wires.insert(wire);
                }
            };
            for atom in &expr.atoms {
                match *atom {
                    Atom::Slot(local) => toggle((slot + local) as Key),
                    Atom::Derived(local) => toggle(DERIVED | (derived + local) as Key),
                    Atom::Name { name, bit } | Atom::Child { name, bit, .. } => {
                        let values = match *atom {
                            Atom::Child { child, .. } => children
                                .get(&child)
                                .map(|values| &values[..])
                                .ok_or_else(|| mismatch("a name read before its use".into()))?,
                            _ => values,
                        };
                        let (c, covered) = values
                            .get(name)
                            .and_then(|bits| bits.as_ref())
                            .and_then(|bits| bits.get(bit))
                            .ok_or_else(|| mismatch("a name read before its definition".into()))?;
                        constant ^= c;
                        covered.iter().copied().for_each(&mut toggle);
                    }
                }
            }
            Ok((constant, wires.into_iter().collect()))
        };
        for (index, item) in template.items.iter().enumerate() {
            match item {
                Item::Inputs { slot: first, count } => {
                    for input in slot + first..slot + first + count {
                        if !is_input.get(input).copied().unwrap_or(false) || seen.inputs[input] {
                            return Err(mismatch(format!("input slot {input}")));
                        }
                        seen.inputs[input] = true;
                    }
                }
                Item::Gate {
                    output,
                    linear,
                    product,
                } => {
                    let index = gate_at
                        .get(&(slot + output))
                        .copied()
                        .ok_or_else(|| mismatch(format!("gate at slot {}", slot + output)))?;
                    let gate = &circuit.gates[index];
                    let same = eval(&values, &children, linear)? == form(circuit, &gate.linear)
                        && match (product, circuit.product(index)) {
                            (None, None) => true,
                            (Some([l, r]), Some([gl, gr])) => {
                                eval(&values, &children, l)? == form(circuit, gl)
                                    && eval(&values, &children, r)? == form(circuit, gr)
                            }
                            _ => false,
                        };
                    if !same || std::mem::replace(&mut seen.held[slot + output], true) {
                        return Err(mismatch(format!("gate at slot {}", slot + output)));
                    }
                    seen.gates += 1;
                }
                Item::Derived { index, value } => {
                    let expected = circuit
                        .derived
                        .get(derived + index)
                        .map(|affine| form(circuit, affine));
                    if Some(eval(&values, &children, value)?) != expected
                        || std::mem::replace(&mut seen.forms[derived + index], true)
                    {
                        return Err(mismatch(format!("derived form {}", derived + index)));
                    }
                    seen.derived += 1;
                }
                Item::Addition {
                    words,
                    output,
                    carry_width,
                } => {
                    let addition = addition_at
                        .get(&(slot + output))
                        .map(|&i| &circuit.additions[i])
                        .ok_or_else(|| mismatch(format!("addition at slot {}", slot + output)))?;
                    let expected: Vec<Vec<Form>> = addition
                        .inputs()
                        .map(|word| {
                            word.iter()
                                .map(|&bit| match bit {
                                    Bit::Constant(value) => (value, Vec::new()),
                                    Bit::Witness { slot, inverted } => {
                                        (inverted, vec![Key::from(slot)])
                                    }
                                })
                                .collect()
                        })
                        .collect();
                    let found = words
                        .iter()
                        .map(|word| {
                            word.iter()
                                .map(|bit| eval(&values, &children, bit))
                                .collect()
                        })
                        .collect::<Result<Vec<Vec<Form>>, _>>()?;
                    let outputs = slot + output..slot + output + addition.width + carry_width;
                    if found != expected
                        || *carry_width != addition.carry_width
                        || seen.held[outputs.clone()].contains(&true)
                    {
                        return Err(mismatch(format!("addition at slot {}", slot + output)));
                    }
                    seen.held[outputs].fill(true);
                    seen.additions += 1;
                }
                Item::Binding { index, bits } => {
                    if binding + index != seen.bindings {
                        return Err(mismatch(format!("the order of binding {}", seen.bindings)));
                    }
                    let binding = flat
                        .bindings
                        .get(seen.bindings)
                        .ok_or_else(|| mismatch("a binding".into()))?;
                    let expected: Vec<Form> = (binding.start..binding.start + binding.width)
                        .map(|slot| (false, vec![slot as Key]))
                        .collect();
                    let found = bits
                        .iter()
                        .map(|bit| eval(&values, &children, bit))
                        .collect::<Result<Vec<_>, _>>()?;
                    if found != expected {
                        return Err(mismatch(format!("binding {}", seen.bindings)));
                    }
                    seen.bindings += 1;
                }
                Item::Define(name) => {
                    let bits = template.names[*name]
                        .bits
                        .as_ref()
                        .ok_or_else(|| mismatch("a port with a definition".into()))?;
                    let value = bits
                        .iter()
                        .map(|bit| eval(&values, &children, bit))
                        .collect::<Result<Vec<_>, _>>()?;
                    values[*name] = Some(value);
                }
                Item::Child {
                    template: child,
                    slot: child_slot,
                    derived: child_derived,
                    bindings: child_binding,
                    ports,
                } => {
                    let ports = ports
                        .iter()
                        .map(|port| {
                            port.iter()
                                .map(|bit| eval(&values, &children, bit))
                                .collect()
                        })
                        .collect::<Result<Vec<Vec<Form>>, _>>()?;
                    let values = self.expand(
                        flat,
                        *child,
                        [
                            slot + child_slot,
                            derived + child_derived,
                            binding + child_binding,
                        ],
                        &ports,
                        seen,
                    )?;
                    children.insert(index, values);
                }
            }
        }
        for &(item, name) in &template.inner {
            values.push(children[&item][name].clone());
        }
        Ok(values)
    }

    /// The number of templates, and of the parts of all of them.
    pub fn size(&self) -> (usize, usize) {
        let atoms = |expr: &Expr| 1 + expr.atoms.len();
        let parts = self
            .templates
            .iter()
            .flat_map(|template| {
                template
                    .names
                    .iter()
                    .flat_map(|name| name.bits.iter().flatten().map(atoms))
                    .chain(template.items.iter().map(|item| match item {
                        Item::Gate {
                            linear, product, ..
                        } => atoms(linear) + product.iter().flatten().map(atoms).sum::<usize>(),
                        Item::Derived { value, .. } => atoms(value),
                        Item::Addition { words, .. } => words.iter().flatten().map(atoms).sum(),
                        Item::Binding { bits, .. } => bits.iter().map(atoms).sum(),
                        Item::Child { ports, .. } => ports.iter().flatten().map(atoms).sum(),
                        Item::Inputs { .. } | Item::Define(_) => 1,
                    }))
            })
            .sum();
        (self.templates.len(), parts)
    }
}

/// The Lean module that every rendered binary transcription imports.
///
/// It is a module of the Lean library in the `lean` directory of this repository.
/// It declares what the rendered definitions are stated with, such as `Witness` and
/// `Binding`, and nothing else. It imports nothing and assumes no axiom.
pub const BINARY_PRELUDE_MODULE: &str = "Halo2.Proofs.BinaryPrelude";

/// Numbers names that repeat: `z`, `z #1`, `z #2`.
fn numbered<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut count = HashMap::<&str, usize>::new();
    names
        .map(|name| {
            let n = count.entry(name).or_default();
            *n += 1;
            if *n == 1 {
                name.to_string()
            } else {
                format!("{name} #{}", *n - 1)
            }
        })
        .collect()
}

fn quote(name: &str) -> String {
    format!("«{name}»")
}

/// Whether Lean reads `name` between `«` and `»` as one name.
fn quotable(name: &str) -> bool {
    !name.contains(['«', '»', '\n', '\r'])
}

/// The Lean names that one template declares.
struct Local {
    /// Of each of its names.
    names: Vec<String>,
    /// Of each segment inside it, by its item.
    children: HashMap<usize, String>,
}

impl BinaryTranscription {
    fn local(&self, template: &Template) -> Local {
        let children: Vec<_> = template
            .items
            .iter()
            .enumerate()
            .filter_map(|(item, child)| match child {
                Item::Child { template, .. } => Some((item, &self.templates[*template].name[..])),
                _ => None,
            })
            .collect();
        let mut total = HashMap::<&str, usize>::new();
        for &(_, name) in &children {
            *total.entry(name).or_default() += 1;
        }
        let mut count = HashMap::<&str, usize>::new();
        Local {
            names: numbered(template.names.iter().map(|name| &name.name[..])),
            children: children
                .into_iter()
                .map(|(item, name)| {
                    let n = count.entry(name).or_default();
                    *n += 1;
                    let field = if total[name] == 1 {
                        name.to_string()
                    } else {
                        format!("{name} #{}", *n - 1)
                    };
                    (item, field)
                })
                .collect(),
        }
    }
}

/// Where the bits of an expression come from: a sequence that Lean names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Source {
    Name(usize),
    Child(usize, usize),
    Slots,
    Derived,
}

fn source(atom: Atom) -> (Source, usize) {
    match atom {
        Atom::Name { name, bit } => (Source::Name(name), bit),
        Atom::Child { child, name, bit } => (Source::Child(child, name), bit),
        Atom::Slot(slot) => (Source::Slots, slot),
        Atom::Derived(index) => (Source::Derived, index),
    }
}

/// A sequence of bits that has one Lean term of type `BitVec`: a source that is
/// not an array of words, or the word at an index of one that is.
type Place = (Source, usize);

/// A run of the bits of a sequence: its start, its end, and what its first bit
/// reads. Each later bit reads the same places, one index further along each.
type Run = (usize, usize, Vec<(Place, usize)>);

/// Where a term for a sequence of bits is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    /// Where Lean expects the type of the term, and nothing is applied to it.
    Whole,
    /// As an argument whose type Lean expects.
    Argument,
    /// Where Lean expects no type of it.
    Free,
}

/// The width that a line of a rendered module is kept to, where a term can be
/// broken.
const LINE_WIDTH: usize = 100;

/// The first line of a definition of the name `name`, of the type `ty`, with its
/// type on a line of its own if the line would be too long.
fn definition(name: &str, binder: &str, ty: &str) -> String {
    let line = format!("def {name} {binder} : {ty} :=");
    if line.chars().count() <= LINE_WIDTH {
        line
    } else {
        format!("def {name} {binder} :\n    {ty} :=")
    }
}

/// The most elements that a `Vector` literal is written with. Lean elaborates a
/// literal by recursion over its elements.
const VECTOR_LITERAL_WORDS: usize = 64;

/// The names that one template is rendered with.
struct Rendering<'a> {
    transcription: &'a BinaryTranscription,
    template: &'a Template,
    local: Local,
    layout: Layout,
}

/// Where each part of a template starts, as the fields of its structure
/// `Layout`, in the order of construction: a segment inside it, by its name, and
/// what the template builds itself after one, as `own<i>`. What it builds before
/// the first is at the start. The last field is `size`, where the template ends.
struct Layout {
    /// The fields: a name, its value, and a comment.
    fields: Vec<(String, String, Option<String>)>,
    /// Of the item of each segment inside that the template builds something itself
    /// after, the field of where that starts.
    runs: HashMap<usize, String>,
}

impl Layout {
    /// `names` is the rendered name of each template.
    fn new(
        transcription: &BinaryTranscription,
        template: &Template,
        local: &Local,
        names: &[String],
    ) -> Self {
        let mut layout = Layout {
            fields: Vec::new(),
            runs: HashMap::new(),
        };
        // The field of the last part so far, what ends it, and where it ends.
        let mut last: Option<(String, String, usize, usize)> = None;
        let start = |layout: &mut Layout,
                     last: &Option<(String, String, usize, usize)>,
                     item: Option<usize>,
                     slots: usize,
                     derived: usize| match last {
            None => format!("⟨{slots}, {derived}⟩"),
            Some((field, size, s, d)) if (*s, *d) == (slots, derived) => {
                format!("{field} + {size}")
            }
            Some((field, size, s, d)) => {
                let run = format!("own{}", layout.runs.len());
                layout.fields.push((
                    run.clone(),
                    format!("{field} + {size}"),
                    Some(format!(
                        "What `{}` builds itself after `{}`.",
                        doc_text(&template.name),
                        doc_text(field)
                    )),
                ));
                layout
                    .runs
                    .insert(item.expect("a segment inside"), run.clone());
                format!("{run} + ⟨{}, {}⟩", slots - s, derived - d)
            }
        };
        let mut previous = None;
        for (item, part) in template.items.iter().enumerate() {
            let Item::Child {
                template: used,
                slot,
                derived,
                ..
            } = part
            else {
                continue;
            };
            let value = start(&mut layout, &last, previous, *slot, *derived);
            let field = quote(&local.children[&item]);
            layout.fields.push((field.clone(), value, None));
            let used_t = &transcription.templates[*used];
            last = Some((
                field,
                format!("{}.layout.size", names[*used]),
                slot + used_t.slots,
                derived + used_t.derived,
            ));
            previous = Some(item);
        }
        let size = start(
            &mut layout,
            &last,
            previous,
            template.slots,
            template.derived,
        );
        layout.fields.push((
            "size".to_owned(),
            size,
            Some(format!("Where `{}` ends.", doc_text(&template.name))),
        ));
        layout
    }
}

impl Rendering<'_> {
    /// The name that a source is, unless it is the slots or the derived forms.
    fn name(&self, source: Source) -> Option<&Name> {
        match source {
            Source::Name(name) => Some(&self.template.names[name]),
            Source::Child(child, name) => {
                let Item::Child { template, .. } = &self.template.items[child] else {
                    unreachable!("a name of a segment inside this one")
                };
                let templates = &self.transcription.templates;
                let (_, defines, name) = reach(templates, *template, name);
                Some(&templates[defines].names[name])
            }
            Source::Slots | Source::Derived => None,
        }
    }

    /// The Lean term for a source: a name, or what reads the slots or the derived
    /// forms from an index on.
    fn sequence(&self, source: Source) -> String {
        match source {
            Source::Name(name) => format!("s.{}", quote(&self.local.names[name])),
            Source::Child(child, name) => {
                let Item::Child { template, .. } = &self.template.items[child] else {
                    unreachable!("a name of a segment inside this one")
                };
                let templates = &self.transcription.templates;
                let (path, defines, name) = reach(templates, *template, name);
                let mut term = format!("s.{}", quote(&self.local.children[&child]));
                let mut within = *template;
                for item in path {
                    let used = self.transcription.local(&templates[within]);
                    term.push_str(&format!(".{}", quote(&used.children[&item])));
                    let Item::Child { template, .. } = templates[within].items[item] else {
                        unreachable!("a name of a segment inside this one")
                    };
                    within = template;
                }
                let used = self.transcription.local(&templates[defines]);
                term.push_str(&format!(".{}", quote(&used.names[name])));
                term
            }
            Source::Slots => "s.slots".into(),
            Source::Derived => "s.deriveds".into(),
        }
    }

    /// The Lean term for the slot, or with `derived` the derived form, at `index` of
    /// the segment, or with `run` for the slots or the derived forms from it on.
    ///
    /// What the segment builds itself after a segment inside it is read from where
    /// that part of the layout starts, so that its index is its own:
    /// `(s.shift layout.own0).slot 0`, not the number of slots of the segments
    /// inside and of what is before them.
    fn own(&self, derived: bool, index: usize, run: bool) -> String {
        let mut base = ("s".to_owned(), 0);
        for (item, child) in self.template.items.iter().enumerate() {
            let Item::Child {
                template,
                slot,
                derived: first,
                ..
            } = child
            else {
                continue;
            };
            let used = &self.transcription.templates[*template];
            // The segments inside end in the order of construction.
            let end = if derived {
                first + used.derived
            } else {
                slot + used.slots
            };
            if end > index {
                break;
            }
            base = match self.layout.runs.get(&item) {
                Some(run) => (format!("(s.shift layout.{run})"), end),
                // Nothing that the segment builds itself follows it in this count.
                None => base,
            };
        }
        let reads = match (derived, run) {
            (false, false) => "slot",
            (false, true) => "slots",
            (true, false) => "derived",
            (true, true) => "deriveds",
        };
        format!("{}.{reads} {}", base.0, index - base.1)
    }

    /// The place that holds an atom, and the index of the atom in it.
    fn place(&self, atom: Atom) -> (Place, usize) {
        let (source, bit) = source(atom);
        match self.name(source).and_then(|name| name.word) {
            Some(word) => ((source, bit / word), bit % word),
            None => ((source, 0), bit),
        }
    }

    fn places(&self, bit: &Expr) -> Vec<(Place, usize)> {
        let mut places: Vec<_> = bit.atoms.iter().map(|&atom| self.place(atom)).collect();
        places.sort_unstable();
        places
    }

    /// The number of bits of a place, if its type gives it.
    fn width(&self, (source, _): Place) -> Option<usize> {
        self.name(source)
            .map(|name| name.word.unwrap_or(name.width))
    }

    /// The Lean term for a place, and the same where a field of it is read.
    fn term(&self, (source, word): Place) -> (String, String) {
        let sequence = self.sequence(source);
        if self.name(source).is_some_and(|name| name.word.is_some()) {
            // Not `[k]`, whose proof that `k` is in bounds Lean would find anew
            // at each use.
            let term = format!("{sequence}.get {word}");
            (term.clone(), format!("({term})"))
        } else {
            (sequence.clone(), sequence)
        }
    }

    /// The Lean term for one bit.
    fn bit(&self, expr: &Expr) -> String {
        let mut terms: Vec<String> = Vec::new();
        if expr.constant {
            terms.push("true".into());
        }
        for &atom in &expr.atoms {
            terms.push(match atom {
                Atom::Slot(slot) => self.own(false, slot, false),
                Atom::Derived(index) => self.own(true, index, false),
                _ => {
                    let (place, bit) = self.place(atom);
                    format!("{}.getLsbD {bit}", self.term(place).1)
                }
            });
        }
        match terms.len() {
            0 => "false".into(),
            1 => terms.pop().expect("one term"),
            _ => format!("({})", terms.join(" ^^ ")),
        }
    }

    /// The runs of `bits`, each as long as it can be.
    fn runs(&self, bits: &[Expr]) -> Vec<Run> {
        let mut runs = Vec::new();
        let mut start = 0;
        while start < bits.len() {
            let first = self.places(&bits[start]);
            let mut end = start + 1;
            while end < bits.len() {
                let step = end - start;
                let follows = self
                    .places(&bits[end])
                    .iter()
                    .map(|&(place, bit)| (place, bit.wrapping_sub(step)))
                    .eq(first.iter().copied());
                if !follows {
                    break;
                }
                end += 1;
            }
            runs.push((start, end, first));
            start = end;
        }
        runs
    }

    /// The Lean term for the bits `bits[start..end]`, which read `terms` at their
    /// first bit and one index further along each at every later bit. A run of
    /// slots or of derived forms takes its width from the type that Lean expects
    /// of it, so where Lean expects none, a term that reads one states its type.
    fn run_term(
        &self,
        bits: &[Expr],
        start: usize,
        end: usize,
        terms: &[(Place, usize)],
        position: Position,
    ) -> String {
        let len = end - start;
        let mut atomic = false;
        let mut parts: Vec<String> = terms
            .iter()
            .map(|&(place, shift)| {
                let (term, read) = self.term(place);
                match self.width(place) {
                    None => self.own(place.0 == Source::Derived, shift, true),
                    Some(width) if shift == 0 && width == len => {
                        atomic = term == read;
                        term
                    }
                    Some(_) => format!("{read}.extractLsb' {shift} {len}"),
                }
            })
            .collect();
        let constant = bits[start..end]
            .iter()
            .enumerate()
            .filter(|(_, bit)| bit.constant)
            .fold(num_constant::Bits::default(), |n, (i, _)| n.set(i));
        if !constant.is_zero() || parts.is_empty() {
            parts.push(format!("{constant}#{len}"));
        }
        let untyped = terms.iter().any(|&(place, _)| self.width(place).is_none());
        let term = parts.join(" ^^^ ");
        if position == Position::Free && untyped {
            format!("({term} : BitVec {len})")
        } else if position == Position::Whole || (parts.len() == 1 && atomic) {
            term
        } else {
            format!("({term})")
        }
    }

    /// The Lean term for `bits` as the XOR of whole places, each rotated or
    /// shifted by its own amount, and of a constant, if they are that and at
    /// least one place is rotated or shifted.
    fn rotations(&self, bits: &[Expr], position: Position) -> Option<String> {
        let n = bits.len();
        // The bits that read each place at each rotation: bit `i` reads bit
        // `(i + rotation) % n` of the place.
        let mut read = BTreeMap::<(usize, Place), Vec<usize>>::new();
        for (i, bit) in bits.iter().enumerate() {
            for (place, at) in self.places(bit) {
                if self.width(place) != Some(n) {
                    return None;
                }
                read.entry(((at + n - i) % n, place)).or_default().push(i);
            }
        }
        if read.keys().all(|&(rotation, _)| rotation == 0) {
            return None;
        }
        // The places that are rotated right by each amount, and each place that
        // is shifted.
        let mut rotated = BTreeMap::<usize, Vec<Place>>::new();
        let mut shifted = Vec::new();
        for ((rotation, place), at) in read {
            let read = self.term(place).1;
            if at.len() == n {
                rotated.entry(rotation).or_default().push(place);
            } else if at.iter().copied().eq(0..n - rotation) {
                shifted.push(format!("({read} >>> {rotation})"));
            } else if at.iter().copied().eq(n - rotation..n) {
                shifted.push(format!("({read} <<< {})", n - rotation));
            } else {
                return None;
            }
        }
        let mut terms: Vec<String> = rotated
            .into_iter()
            .map(|(rotation, places)| {
                let inner = match places[..] {
                    [place] if rotation == 0 => self.term(place).0,
                    [place] => self.term(place).1,
                    _ => {
                        let parts: Vec<_> =
                            places.iter().map(|&place| self.term(place).0).collect();
                        match rotation {
                            0 => parts.join(" ^^^ "),
                            _ => format!("({})", parts.join(" ^^^ ")),
                        }
                    }
                };
                match rotation {
                    0 => inner,
                    _ => format!("{inner}.rotateRight {rotation}"),
                }
            })
            .collect();
        terms.extend(shifted);
        let constant = bits
            .iter()
            .enumerate()
            .filter(|(_, bit)| bit.constant)
            .fold(num_constant::Bits::default(), |n, (i, _)| n.set(i));
        if !constant.is_zero() {
            terms.push(format!("{constant}#{n}"));
        }
        let term = terms.join(" ^^^ ");
        Some(match position {
            Position::Whole => term,
            _ => format!("({term})"),
        })
    }

    /// The source that `bits` are every bit of, in order, if they are that.
    fn whole(&self, bits: &[Expr]) -> Option<Source> {
        let of = |expr: &Expr| match (expr.constant, &expr.atoms[..]) {
            (false, &[atom]) => Some(source(atom)),
            _ => None,
        };
        let (found, _) = of(bits.first()?)?;
        let all = self.name(found)?.width == bits.len()
            && bits
                .iter()
                .enumerate()
                .all(|(i, bit)| of(bit) == Some((found, i)));
        all.then_some(found)
    }

    /// The Lean term for `bits` as the XOR of whole names, of which at least one
    /// is an array of words, and of a constant, if they are that.
    fn arrays(&self, bits: &[Expr], position: Position) -> Option<String> {
        let sources = self.sources(&bits[0]);
        let whole = |source| {
            self.name(source)
                .is_some_and(|name| name.width == bits.len())
        };
        let array = |source| self.name(source).is_some_and(|name| name.word.is_some());
        if !sources.iter().copied().all(whole) || !sources.iter().copied().any(array) {
            return None;
        }
        for (i, bit) in bits.iter().enumerate() {
            let mut read: Vec<_> = bit.atoms.iter().copied().map(source).collect();
            read.sort_unstable();
            if !read
                .iter()
                .copied()
                .eq(sources.iter().map(|&source| (source, i)))
            {
                return None;
            }
        }
        let mut terms: Vec<String> = sources
            .iter()
            .map(|&source| match array(source) {
                true => format!("unwords {}", self.sequence(source)),
                false => self.sequence(source),
            })
            .collect();
        let constant = bits
            .iter()
            .enumerate()
            .filter(|(_, bit)| bit.constant)
            .fold(num_constant::Bits::default(), |n, (i, _)| n.set(i));
        if !constant.is_zero() {
            terms.push(format!("{constant}#{}", bits.len()));
        }
        let term = terms.join(" ^^^ ");
        Some(match position {
            Position::Whole => term,
            _ => format!("({term})"),
        })
    }

    /// The Lean term for a sequence of bits, of type `BitVec` of their number.
    fn bits(&self, bits: &[Expr], position: Position) -> String {
        if bits.is_empty() {
            return "0#0".into();
        }
        if let Some(array) = self
            .whole(bits)
            .filter(|&source| self.name(source).is_some_and(|name| name.word.is_some()))
        {
            return format!("(unwords {})", self.sequence(array));
        }
        if let Some(arrays) = self.arrays(bits, position) {
            return arrays;
        }
        if let Some(rotations) = self.rotations(bits, position) {
            return rotations;
        }
        let runs = self.runs(bits);
        if let [(start, end, terms)] = &runs[..] {
            return self.run_term(bits, *start, *end, terms, position);
        }
        if runs.len() * 4 <= bits.len() {
            let parts: Vec<_> = runs
                .iter()
                .map(|(start, end, terms)| self.run_term(bits, *start, *end, terms, Position::Free))
                .collect();
            return format!("({})", parts.join(" +++ "));
        }
        let parts: Vec<_> = bits.iter().map(|bit| self.bit(bit)).collect();
        format!("(BitVec.ofBoolListLE [{}])", parts.join(", "))
    }

    /// Whether [`Self::bits`] writes `bits` other than bit by bit.
    fn is_regular(&self, bits: &[Expr]) -> bool {
        bits.is_empty()
            || self.arrays(bits, Position::Free).is_some()
            || self.rotations(bits, Position::Free).is_some()
            || {
                let runs = self.runs(bits).len();
                runs == 1 || runs * 4 <= bits.len()
            }
    }

    /// The Lean term for a sequence of bits that is an operand of a statement of
    /// a whole word, unless every bit is false. An atom that every bit reads is
    /// written once, as a word of that bit. There is no term if the rest would be
    /// written bit by bit.
    fn operand(&self, bits: &[Expr]) -> Option<Option<String>> {
        let n = bits.len();
        let mut every = bits[0].atoms.clone();
        for bit in &bits[1..] {
            every.retain(|atom| bit.atoms.contains(atom));
        }
        let rest: Vec<Expr> = bits
            .iter()
            .map(|bit| Expr {
                constant: bit.constant,
                atoms: bit
                    .atoms
                    .iter()
                    .copied()
                    .filter(|atom| !every.contains(atom))
                    .collect(),
            })
            .collect();
        if !self.is_regular(&rest) {
            return None;
        }
        let mut terms: Vec<String> = every
            .into_iter()
            .map(|atom| {
                let bit = self.bit(&Expr {
                    constant: false,
                    atoms: vec![atom],
                });
                format!("BitVec.fill {n} ({bit})")
            })
            .collect();
        if rest.iter().any(|bit| bit.constant || !bit.atoms.is_empty()) {
            terms.push(self.bits(&rest, Position::Argument));
        }
        Some(match terms.len() {
            0 => None,
            1 => terms.pop(),
            _ => Some(format!("({})", terms.join(" ^^^ "))),
        })
    }

    /// What consecutive gates state of the slots that are their outputs, as one
    /// statement of a word, or what consecutive derived forms are. There is none
    /// if an operand would be written bit by bit.
    fn word_statement(&self, items: &[&Item]) -> Option<(String, String)> {
        let n = items.len();
        let zero = || format!("0#{n}");
        match items[0] {
            Item::Gate {
                output,
                linear,
                product,
            } => {
                let part = |of: &dyn Fn(&Item) -> Expr| {
                    let bits: Vec<Expr> = items.iter().map(|item| of(item)).collect();
                    self.operand(&bits)
                };
                let of_majority = product
                    .as_ref()
                    .is_some_and(|factors| majority(linear, factors).is_some());
                let linear = part(&|item| match item {
                    Item::Gate { linear, .. } => linear.clone(),
                    _ => unreachable!("a run of gates"),
                })?;
                let product = match product {
                    None => None,
                    Some(_) => {
                        let factor = |side: usize| {
                            part(&|item| match item {
                                Item::Gate {
                                    linear,
                                    product: Some(factors),
                                    ..
                                } => match majority(linear, factors) {
                                    Some(others) if of_majority => others[side].clone(),
                                    _ => factors[side].clone(),
                                },
                                _ => unreachable!("a run of gates with products"),
                            })
                        };
                        let [left, right] = [factor(0)?, factor(1)?];
                        if of_majority {
                            let [linear, left, right] = [linear, left, right]
                                .map(|term| argument(term.unwrap_or_else(zero)));
                            return Some((
                                format!("slots{output}"),
                                Self::equation(
                                    format!("({} : BitVec {n})", self.own(false, *output, true)),
                                    format!("BitVec.majority {linear} {left} {right}"),
                                ),
                            ));
                        }
                        Some(format!(
                            "({} &&& {})",
                            left.unwrap_or_else(zero),
                            right.unwrap_or_else(zero)
                        ))
                    }
                };
                let value = match (linear, product) {
                    (Some(linear), Some(product)) => format!("{linear} ^^^ {product}"),
                    (Some(value), None) | (None, Some(value)) => value,
                    (None, None) => zero(),
                };
                Some((
                    format!("slots{output}"),
                    Self::equation(
                        format!("({} : BitVec {n})", self.own(false, *output, true)),
                        value,
                    ),
                ))
            }
            Item::Derived { index, .. } => {
                let bits: Vec<Expr> = items
                    .iter()
                    .map(|item| match item {
                        Item::Derived { value, .. } => value.clone(),
                        _ => unreachable!("a run of derived forms"),
                    })
                    .collect();
                let value = self.operand(&bits)?.unwrap_or_else(zero);
                Some((
                    format!("deriveds{index}"),
                    Self::equation(
                        format!("({} : BitVec {n})", self.own(true, *index, true)),
                        value,
                    ),
                ))
            }
            _ => unreachable!("a run of gates or of derived forms"),
        }
    }

    /// A statement that two words are equal, as the type of a field, on a line
    /// of its own if it fits on one.
    fn equation(left: String, right: String) -> String {
        if 4 + left.chars().count() + 3 + right.chars().count() <= LINE_WIDTH {
            format!("\n    {left} = {right}")
        } else {
            format!("\n    {left} =\n      {right}")
        }
    }

    /// The sources that a bit reads.
    fn sources(&self, expr: &Expr) -> Vec<Source> {
        let mut sources: Vec<_> = expr.atoms.iter().map(|&atom| source(atom).0).collect();
        sources.sort_unstable();
        sources.dedup();
        sources
    }

    /// The statements of whole words that the template makes: for the first item
    /// of each run of consecutive gates, or of consecutive derived forms, that
    /// can be stated as one word, the number of items of the run and the
    /// statement.
    fn word_statements(&self) -> HashMap<usize, (usize, (String, String))> {
        // What a run continues with: the next slot or derived form, and for gates
        // whether they have a product.
        let next = |item: &Item| match item {
            Item::Gate {
                output, product, ..
            } => Some((false, output + 1, product.is_some())),
            Item::Derived { index, .. } => Some((true, index + 1, false)),
            _ => None,
        };
        let follows = |last: &Item, item: &Item| match (next(last), next(item)) {
            (Some((kind, at, product)), Some(found)) => found == (kind, at + 1, product),
            _ => false,
        };
        // The sources that each part of an item reads.
        let reads = |item: &Item| match item {
            Item::Gate {
                linear, product, ..
            } => {
                let others = product
                    .as_ref()
                    .and_then(|factors| majority(linear, factors));
                let read = std::iter::once(linear)
                    .chain(others.as_ref().or(product.as_ref()).into_iter().flatten())
                    .map(|expr| self.sources(expr))
                    .collect::<Vec<_>>();
                (others.is_some(), read)
            }
            Item::Derived { value, .. } => (false, vec![self.sources(value)]),
            _ => (false, Vec::new()),
        };
        let mut statements = HashMap::new();
        // The gates and the derived forms of an operation are built in turn, so
        // the runs of each are followed apart from the other.
        for derived in [false, true] {
            let items: Vec<(usize, &Item)> = self
                .template
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| next(item).is_some_and(|(kind, ..)| kind == derived))
                .collect();
            let between = |from: usize, to: usize| {
                self.template.items[from..to]
                    .iter()
                    .all(|item| next(item).is_some())
            };
            let mut start = 0;
            while start < items.len() {
                let mut end = start + 1;
                while end < items.len()
                    && follows(items[end - 1].1, items[end].1)
                    && between(items[end - 1].0, items[end].0)
                {
                    end += 1;
                }
                // Its parts that read the same sources.
                let mut from = start;
                while from < end {
                    let mut to = from + 1;
                    while to < end && reads(items[to].1) == reads(items[from].1) {
                        to += 1;
                    }
                    let run: Vec<&Item> = items[from..to].iter().map(|&(_, item)| item).collect();
                    let statement = (run.len() > 1).then(|| self.word_statement(&run)).flatten();
                    if let Some(statement) = statement {
                        statements.insert(items[from].0, (to - from, statement));
                        for &(item, _) in &items[from + 1..to] {
                            statements.insert(item, (0, Default::default()));
                        }
                    }
                    from = to;
                }
                start = end;
            }
        }
        statements
    }

    /// The Lean type of a name.
    fn type_of(name: &Name) -> String {
        match name.word {
            Some(word) => format!("Vector (BitVec {word}) {}", name.width / word),
            None => format!("BitVec {}", name.width),
        }
    }

    /// The Lean term for the bits of the name `name`, of its type, where Lean
    /// expects that type and nothing is applied to the term. It is written from
    /// column `column` of a line that is indented by `indent`, and an array that
    /// does not fit on that line is written with a line for each word.
    fn value(&self, name: &Name, bits: &[Expr], indent: usize, column: usize) -> String {
        let Some(word) = name.word else {
            return self.bits(bits, Position::Whole);
        };
        if let Some(array) = self.whole(bits) {
            if self.name(array).is_some_and(|from| from.word == Some(word)) {
                return self.sequence(array);
            }
        }
        let count = bits.len() / word;
        // One run of bits that is longer than a word is cut into the words.
        if matches!(&self.runs(bits)[..], [(_, _, terms)] if count > 1 && !terms.is_empty()) {
            return format!("words {}", self.bits(bits, Position::Argument));
        }
        let position = if count > VECTOR_LITERAL_WORDS {
            Position::Free
        } else {
            Position::Whole
        };
        let words: Vec<_> = bits
            .chunks(word)
            .map(|bits| self.bits(bits, position))
            .collect();
        let line = words
            .chunks(VECTOR_LITERAL_WORDS)
            .map(|words| format!("#v[{}]", words.join(", ")))
            .collect::<Vec<_>>()
            .join(" ++ ");
        // A use of a segment ends its last line with ` }`.
        if column + line.chars().count() + 2 <= LINE_WIDTH {
            return line;
        }
        let separator = format!(",\n{:1$}", "", indent + 2);
        words
            .chunks(VECTOR_LITERAL_WORDS)
            .map(|words| format!("#v[\n{:2$}{}]", "", words.join(&separator), indent + 2))
            .collect::<Vec<_>>()
            .join(" ++ ")
    }
}

/// A natural number that is written in decimal, as a set of its bits.
mod num_constant {
    use std::fmt;

    #[derive(Default)]
    pub(super) struct Bits(Vec<u64>);

    impl Bits {
        pub(super) fn set(mut self, bit: usize) -> Self {
            if self.0.len() <= bit / 64 {
                self.0.resize(bit / 64 + 1, 0);
            }
            self.0[bit / 64] |= 1 << (bit % 64);
            self
        }

        pub(super) fn is_zero(&self) -> bool {
            self.0.iter().all(|&limb| limb == 0)
        }
    }

    impl fmt::Display for Bits {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            if self.is_zero() {
                return write!(f, "0");
            }
            write!(f, "0x")?;
            let mut limbs = self.0.iter().rev().skip_while(|&&limb| limb == 0);
            if let Some(limb) = limbs.next() {
                write!(f, "{limb:x}")?;
            }
            for limb in limbs {
                write!(f, "{limb:016x}")?;
            }
            Ok(())
        }
    }
}

/// What every rendered segment declares beside the names of its annotations.
const RESERVED: [&str; 13] = [
    "slot",
    "derived",
    "cells",
    "Cells",
    "slots",
    "deriveds",
    "shift",
    "Size",
    "Layout",
    "layout",
    "toWitness",
    "Constraints",
    "mk",
];

/// Whether the layout of a segment declares a field of this name beside the
/// fields of the segments inside it: where the segment ends, or where it
/// builds something itself.
fn layout_declares(name: &str) -> bool {
    let run = |run: &str| !run.is_empty() && run.bytes().all(|digit| digit.is_ascii_digit());
    name == "size" || name.strip_prefix("own").is_some_and(run)
}

fn count(n: usize, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

impl BinaryTranscription {
    /// Renders the templates as a Lean module that declares the namespace
    /// `namespace`. `header` is written before `module`, and `modulus` is the
    /// modulus of the field of the arithmetic circuit, as Lean writes a natural
    /// number.
    ///
    /// With `bound`, the module imports the module of the arithmetic circuit, and
    /// the cells that a segment binds are a value of the structure that that module
    /// declares for its template. Otherwise the module declares those structures
    /// itself, as `Segment.«<name>».Cells`.
    pub fn to_lean(
        &self,
        header: &str,
        namespace: &str,
        modulus: &str,
        bound: Option<BoundCells<'_>>,
    ) -> Result<String, BinaryError> {
        use std::fmt::Write;

        let templates: Vec<_> = numbered(self.templates.iter().map(|template| &template.name[..]))
            .iter()
            .map(|name| format!("Segment.{}", quote(name)))
            .collect();
        let import = bound
            .map(|bound| format!("public import {}\n", bound.module))
            .unwrap_or_default();
        let cell_fields = self.cell_fields();
        let template_names = numbered(self.templates.iter().map(|template| &template.name[..]));
        let cells_type = |template: usize| match bound {
            Some(bound) => format!(
                "{}.{} F",
                bound.structures,
                quote(&template_names[template])
            ),
            None => format!("{}.Cells F", templates[template]),
        };
        // A template is declared under its own name, which the segment that it is
        // inside checks only where there is one.
        if let Some(template) = self
            .templates
            .iter()
            .find(|template| !quotable(&template.name))
        {
            return Err(BinaryError::Name {
                segment: template.name.clone(),
                name: template.name.clone(),
            });
        }
        let mut out = String::new();
        write!(
            out,
            "{header}module\n\npublic import {BINARY_PRELUDE_MODULE}\n{import}\n\
             @[expose] public section\n\n\
             namespace {namespace}\nopen Halo2 Halo2.Binary\n\n\
             /-- The modulus of the field of the arithmetic circuit. -/\n\
             def modulus : Nat := {modulus}\n\n\
             variable {{F : Type}} [NatCast F]\n"
        )
        .unwrap();
        for (index, template) in self.templates.iter().enumerate() {
            let local = self.local(template);
            let rendering = Rendering {
                transcription: self,
                template,
                layout: Layout::new(self, template, &local, &templates),
                local,
            };
            let local = &rendering.local;
            let name_error = |name: &str| BinaryError::Name {
                segment: template.name.clone(),
                name: name.to_string(),
            };
            let mut declarations = BTreeSet::new();
            for name in local.names.iter().chain(local.children.values()) {
                let unusable = !quotable(name) || RESERVED.contains(&&name[..]);
                if unusable || !declarations.insert(&name[..]) {
                    return Err(name_error(name));
                }
            }
            // A segment inside is also a field of the layout.
            let inside = local.children.values();
            if let Some(name) = inside.filter(|name| layout_declares(name)).min() {
                return Err(name_error(name));
            }
            let t = &templates[index];
            let described = doc_text(&template.name);
            let uses = self.uses[index];
            let cells = &cell_fields[index];
            if bound.is_none() && !cells.fields.is_empty() {
                writeln!(
                    out,
                    "\n/-- The cells of the arithmetic circuit that `{described}` binds. -/\n\
                     structure {t}.Cells (F : Type) where"
                )
                .unwrap();
                for (field, holds) in &cells.fields {
                    let holds = match *holds {
                        CellsOf::Bindings(1) => "F".to_owned(),
                        CellsOf::Bindings(count) => format!("Vector F {count}"),
                        CellsOf::Child(template) => cells_type(template),
                    };
                    writeln!(out, "  {} : {holds}", quote(field)).unwrap();
                }
            }
            writeln!(
                out,
                "\n/-- `{described}`: {} and {}, at {} in the circuit. -/\n\
                 structure {t} (F : Type) extends Witness where",
                count(template.slots, "slot"),
                count(template.derived, "derived form"),
                count(uses, "place"),
            )
            .unwrap();
            if !cells.fields.is_empty() {
                writeln!(
                    out,
                    "  /-- The cells of the arithmetic circuit that the segment binds. -/\n  \
                     cells : {}",
                    cells_type(index)
                )
                .unwrap();
            }
            for port in template.ports() {
                let name = &template.names[port];
                if !name.annotated {
                    writeln!(out, "  /-- Bits that the circuit does not name here. -/").unwrap();
                }
                writeln!(
                    out,
                    "  {} : {}",
                    quote(&local.names[port]),
                    Rendering::type_of(name)
                )
                .unwrap();
            }
            writeln!(out, "\nnamespace {t}").unwrap();
            let mut parts = BTreeSet::new();
            for (field, _, _) in &rendering.layout.fields {
                if !parts.insert(&field[..]) {
                    return Err(name_error(field));
                }
            }
            writeln!(
                out,
                "\n/-- Where each part of `{described}` starts, in the order of construction. -/\n\
                 structure Layout where"
            )
            .unwrap();
            for (field, value, comment) in &rendering.layout.fields {
                if let Some(comment) = comment {
                    writeln!(out, "  /-- {comment} -/").unwrap();
                }
                let line = format!("  {field} : Size := {value}");
                if line.chars().count() <= LINE_WIDTH {
                    writeln!(out, "{line}").unwrap();
                } else {
                    writeln!(out, "  {field} : Size :=\n    {value}").unwrap();
                }
            }
            writeln!(out, "\ndef layout : Layout := {{}}").unwrap();
            let binder = format!("(s : {t} F)");
            // Whether the bindings of each field of the cells are of consecutive
            // runs of one width of the bits of one name: such a
            // field is stated once, of every cell of it and all of those bits.
            let mut slices = vec![true; cells.fields.len()];
            let mut sliced = vec![Vec::new(); cells.fields.len()];
            let mut first = HashMap::new();
            for item in &template.items {
                if let Item::Binding { index, bits } = item {
                    let (field, _) = cells.bindings[index];
                    let of = bits.len();
                    slices[field] &= bound_name(bits).is_some()
                        && *first.entry(field).or_insert(of) == of
                        && matches!(cells.fields[field].1, CellsOf::Bindings(2..));
                    sliced[field].extend_from_slice(bits);
                }
            }
            let mut fields = Vec::<(String, String)>::new();
            let mut comments = Vec::<(usize, String)>::new();
            let mut words = rendering.word_statements();
            for (item_index, item) in template.items.iter().enumerate() {
                match words.remove(&item_index) {
                    Some((0, _)) => continue,
                    Some((_, statement)) => {
                        fields.push(statement);
                        continue;
                    }
                    None => {}
                }
                match item {
                    Item::Inputs {
                        slot,
                        count: inputs,
                    } => {
                        comments.push((fields.len(), format!("Inputs: {inputs} from slot {slot}.")))
                    }
                    Item::Gate {
                        output,
                        linear,
                        product,
                    } => {
                        let others = product
                            .as_ref()
                            .and_then(|factors| majority(linear, factors));
                        let linear = rendering.bit(linear);
                        let value = match (product, others) {
                            (None, _) => linear,
                            (Some(_), Some(others)) => {
                                let [left, right] =
                                    others.map(|other| argument(rendering.bit(&other)));
                                format!("Bool.majority {} {left} {right}", argument(linear))
                            }
                            (Some([l, r]), None) => {
                                let product =
                                    format!("({} && {})", rendering.bit(l), rendering.bit(r));
                                if linear == "false" {
                                    product
                                } else {
                                    format!("({linear} ^^ {product})")
                                }
                            }
                        };
                        fields.push((
                            format!("slot{output}"),
                            format!(" {} = {value}", rendering.own(false, *output, false)),
                        ));
                    }
                    Item::Derived { index, value } => fields.push((
                        format!("derived{index}"),
                        format!(
                            " {} = {}",
                            rendering.own(true, *index, false),
                            rendering.bit(value)
                        ),
                    )),
                    Item::Addition {
                        words,
                        output,
                        carry_width,
                    } => {
                        let width = words[0].len();
                        let words: Vec<_> = words
                            .iter()
                            .map(|word| format!("{}.toNat", rendering.bits(word, Position::Free)))
                            .collect();
                        fields.push((
                            format!("addition{output}"),
                            format!(
                                "\n    ({} : BitVec {}).toNat = {}",
                                rendering.own(false, *output, true),
                                width + carry_width,
                                words.join(" + "),
                            ),
                        ));
                    }
                    Item::Binding { index, bits } => {
                        let (field, position) = cells.bindings[index];
                        if slices[field] {
                            if position == 0 {
                                fields.push((
                                    format!("binding{index}"),
                                    format!(
                                        "\n    BindSlices modulus s.cells.{} {} {}",
                                        quote(&cells.fields[field].0),
                                        bits.len(),
                                        rendering.bits(&sliced[field], Position::Free),
                                    ),
                                ));
                            }
                            continue;
                        }
                        let (field, holds) = &cells.fields[field];
                        let cell = match holds {
                            CellsOf::Bindings(1) => format!("s.cells.{}", quote(field)),
                            // Not `[k]`, whose proof that `k` is in bounds Lean would
                            // find anew for each binding.
                            _ => format!("(s.cells.{}.get {position})", quote(field)),
                        };
                        fields.push((
                            format!("binding{index}"),
                            format!(
                                "\n    Binding modulus {cell} {}",
                                rendering.bits(bits, Position::Free),
                            ),
                        ));
                    }
                    Item::Define(name) => {
                        let defined = &template.names[*name];
                        let bits = defined.bits.as_ref().expect("a defined name");
                        // A constant reads nothing of the segment.
                        let binder = if bits.iter().all(|bit| bit.atoms.is_empty()) {
                            format!("(_ : {t} F)")
                        } else {
                            binder.clone()
                        };
                        writeln!(
                            out,
                            "\n{}\n  {}",
                            definition(
                                &quote(&local.names[*name]),
                                &binder,
                                &Rendering::type_of(defined)
                            ),
                            rendering.value(defined, bits, 2, 2),
                        )
                        .unwrap();
                    }
                    Item::Child {
                        template: used,
                        slot: _,
                        derived: _,
                        bindings: _,
                        ports,
                    } => {
                        let child = quote(&local.children[&item_index]);
                        let used_t = &templates[*used];
                        let used = &self.templates[*used];
                        let used_names = self.local(used).names;
                        write!(
                            out,
                            "\n{}\n  {{ s.shift layout.{child} with",
                            definition(&child, &binder, &format!("{used_t} F")),
                        )
                        .unwrap();
                        if let Some(&field) = cells.children.get(&item_index) {
                            write!(
                                out,
                                "\n    cells := s.cells.{}",
                                quote(&cells.fields[field].0)
                            )
                            .unwrap();
                        }
                        for (port, bits) in used.ports().zip(ports) {
                            let field = quote(&used_names[port]);
                            let column = 4 + field.chars().count() + 4;
                            write!(
                                out,
                                "\n    {field} := {}",
                                rendering.value(&used.names[port], bits, 4, column)
                            )
                            .unwrap();
                        }
                        writeln!(out, " }}").unwrap();
                        fields.push((child.clone(), format!(" s.{child}.Constraints")));
                    }
                }
            }
            let mut declared = BTreeSet::new();
            for (field, _) in &fields {
                if !declared.insert(&field[..]) {
                    return Err(name_error(field));
                }
            }
            writeln!(
                out,
                "\n/-- What `{described}` states of its witness. -/\n\
                 structure Constraints {binder} : Prop where"
            )
            .unwrap();
            let mut comments = comments.into_iter().peekable();
            for (index, (field, statement)) in fields.iter().enumerate() {
                while let Some((_, comment)) = comments.next_if(|(at, _)| *at <= index) {
                    writeln!(out, "  -- {comment}").unwrap();
                }
                writeln!(out, "  {field} :{statement}").unwrap();
            }
            for (_, comment) in comments {
                writeln!(out, "  -- {comment}").unwrap();
            }
            writeln!(out, "\nend {t}").unwrap();
        }
        let root = templates.last().expect("the root");
        if cell_fields
            .last()
            .is_some_and(|cells| !cells.fields.is_empty())
        {
            write!(
                out,
                "\n/-- The binary circuit, of the bit in each slot, the bit of each derived \
                 form, and the cells of\nthe arithmetic circuit that it binds. -/\n\
                 def Circuit (slot derived : Nat → Bool)\n    \
                 (cells : {}) : Prop :=\n  \
                 {root}.Constraints {{ slot, derived, cells }}\n\n\
                 end {namespace}\n",
                cells_type(self.templates.len() - 1)
            )
            .unwrap();
        } else {
            write!(
                out,
                "\n/-- The binary circuit, of the bit in each slot and the bit of each \
                 derived form. -/\n\
                 def Circuit (slot derived : Nat → Bool) : Prop :=\n  \
                 {root}.Constraints ({{ slot, derived }} : {root} F)\n\n\
                 end {namespace}\n"
            )
            .unwrap();
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::ops::{Deref, DerefMut};

    use pasta_curves::Fp;

    use super::*;
    use crate::{
        circuit::{
            binary::{
                self, input, output, placed, BinaryCircuitBuilder, BinaryWire, BitOrder, Segment,
                Word, WordAdditions,
            },
            floor_planner, Layouter, Value,
        },
        dev::lean::transcribe,
        plonk::{Advice, Circuit as PlonkCircuit, Column, ConstraintSystem, Error, Selector},
        poly::Rotation,
    };

    /// A binary circuit and the cells that it binds.
    type Built = (BinaryCircuit, Vec<Binding>);

    fn read(built: &Built) -> Result<BinaryTranscription, BinaryError> {
        BinaryTranscription::new(&built.0, &built.1)
    }

    /// The construction of a binary circuit that binds cells of one column.
    struct Circuit {
        builder: BinaryCircuitBuilder,
        bindings: Vec<Binding>,
        column: Column<Advice>,
    }

    impl Circuit {
        fn plain() -> Self {
            Circuit {
                builder: BinaryCircuitBuilder::new(),
                bindings: vec![],
                column: ConstraintSystem::<Fp>::default().advice_column(),
            }
        }

        fn annotated() -> Self {
            Circuit {
                builder: BinaryCircuitBuilder::new().with_annotations(),
                ..Self::plain()
            }
        }

        /// Enters a namespace, which is left when the result is dropped.
        fn segment<'a>(&'a mut self, name: impl FnOnce() -> &'a str) -> Namespace<'a> {
            self.builder.push_namespace(name);
            Namespace(self)
        }

        /// Names an array of words that the current namespace builds.
        fn annotate_words<const N: usize>(&mut self, name: &str, words: &[[BinaryWire; N]]) {
            let words: Vec<Word<N>> = words
                .iter()
                .map(|word| Word::from_bits(word, BitOrder::LeastSignificantFirst).unwrap())
                .collect();
            Segment::new(&mut self.builder).annotate(|| name, &words);
        }

        /// Binds the cell at `offset` to `wires`, which have consecutive slots.
        fn bind(&mut self, offset: usize, wires: &[BinaryWire]) {
            self.bindings.push(Binding {
                cell: Cell::for_test(self.column, offset),
                start: self.builder.wire_index(&wires[0]).unwrap(),
                width: wires.len(),
                names: self.builder.annotation_count(),
            });
        }

        fn build(self) -> Built {
            (self.builder.build(), self.bindings)
        }
    }

    impl Deref for Circuit {
        type Target = BinaryCircuitBuilder;

        fn deref(&self) -> &BinaryCircuitBuilder {
            &self.builder
        }
    }

    impl DerefMut for Circuit {
        fn deref_mut(&mut self) -> &mut BinaryCircuitBuilder {
            &mut self.builder
        }
    }

    struct Namespace<'a>(&'a mut Circuit);

    impl Deref for Namespace<'_> {
        type Target = Circuit;

        fn deref(&self) -> &Circuit {
            self.0
        }
    }

    impl DerefMut for Namespace<'_> {
        fn deref_mut(&mut self) -> &mut Circuit {
            self.0
        }
    }

    impl Drop for Namespace<'_> {
        fn drop(&mut self) {
            self.0.builder.pop_namespace();
        }
    }

    /// A gadget that a circuit uses twice: the AND of two words of two bits.
    fn and_words(
        circuit: &mut Circuit,
        a: &[BinaryWire; 2],
        b: &[BinaryWire; 2],
    ) -> [BinaryWire; 2] {
        let mut circuit = circuit.segment(|| "and");
        circuit.annotate_input_wires(|| "a", a);
        circuit.annotate_input_wires(|| "b", b);
        let out = [0, 1].map(|i| circuit.and(&a[i], &b[i]).unwrap());
        circuit.annotate_wires(|| "out", &out);
        out
    }

    fn example(builder: Circuit) -> Built {
        let mut circuit = builder;
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        let first = and_words(&mut circuit, &x, &y);
        // The second use reads `y` rotated, and the XOR of `x` with the first result.
        let mixed = [0, 1].map(|i| x[i].clone().xor(&first[i]).unwrap());
        let rotated = [y[1].clone(), y[0].clone()];
        let second = and_words(&mut circuit, &mixed, &rotated);
        circuit.annotate_wires(|| "result", &second);
        circuit.bind(7, &second);
        circuit.build()
    }

    #[test]
    fn a_repeated_segment_is_one_template() {
        let circuit = example(Circuit::annotated());
        let transcription = read(&circuit).unwrap();
        assert_eq!(transcription.uses, [2, 1]);
        let and = &transcription.templates[0];
        assert_eq!((and.name.as_str(), and.slots, and.derived), ("and", 2, 0));
        assert_eq!(and.ports().count(), 2);
        let lean = transcription
            .to_lean("-- Header.\n\n", "Example.Binary", "17", None)
            .unwrap();
        assert_eq!(lean, EXPECTED);
    }

    #[test]
    fn a_circuit_takes_the_cells_that_it_binds_from_the_arithmetic_circuit() {
        let transcription = read(&example(Circuit::annotated())).unwrap();
        let bound = transcription.bound_cells();
        assert_eq!(bound.structures.len(), 1);
        assert_eq!(bound.structures[0].name, "circuit");
        assert_eq!(
            bound.structures[0].fields,
            [("result".to_owned(), BoundField::Cells(1))]
        );
        let [BoundValue::Cells(cells)] = &bound.cells[..] else {
            panic!("{:?}", bound.cells)
        };
        assert_eq!(
            cells
                .iter()
                .map(|cell| (cell.column().index(), cell.row_offset()))
                .collect::<Vec<_>>(),
            [(0, 7)]
        );
        let lean = transcription
            .to_lean(
                "",
                "Example.Binary",
                "17",
                Some(BoundCells {
                    module: "Example",
                    structures: "Example.Circuit.BinaryBound",
                }),
            )
            .unwrap();
        assert!(lean.starts_with(
            "module\n\npublic import Halo2.Proofs.BinaryPrelude\npublic import Example\n\n"
        ));
        assert!(!lean.contains("Cells"));
        assert!(lean.contains(
            "structure Segment.«circuit» (F : Type) extends Witness where\n  \
             /-- The cells of the arithmetic circuit that the segment binds. -/\n  \
             cells : Example.Circuit.BinaryBound.«circuit» F\n"
        ));
        assert!(lean.ends_with(
            "def Circuit (slot derived : Nat → Bool)\n    \
             (cells : Example.Circuit.BinaryBound.«circuit» F) : Prop :=\n  \
             Segment.«circuit».Constraints { slot, derived, cells }\n\n\
             end Example.Binary\n"
        ));
    }

    /// A segment that binds the bits of one name in order, bits that it does not
    /// name, and the bits of the name again, around a segment that binds cells.
    #[test]
    fn the_cells_of_a_segment_are_named_for_the_wires_that_are_bound() {
        let mut circuit = Circuit::annotated();
        let x = [(); 6].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        let unnamed = [(); 2].map(|()| circuit.input().unwrap());
        circuit.bind(0, &x[..2]);
        circuit.bind(1, &x[2..4]);
        circuit.bind(2, &unnamed);
        {
            let mut circuit = circuit.segment(|| "inner");
            let y = [circuit.input().unwrap()];
            circuit.annotate_wires(|| "y", &y);
            circuit.bind(3, &y);
        }
        circuit.bind(4, &x[4..]);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(
            lean.contains(
                "structure Segment.«inner».Cells (F : Type) where\n  \
                 «y» : F\n"
            ),
            "{lean}"
        );
        assert!(lean.contains(
            "structure Segment.«circuit».Cells (F : Type) where\n  \
             «x» : Vector F 2\n  \
             «cell» : F\n  \
             «inner» : Segment.«inner».Cells F\n  \
             «x #1» : F\n"
        ));
        assert!(lean.contains(
            "  binding0 :\n    BindSlices modulus s.cells.«x» 2 (s.«x».extractLsb' 0 4)\n"
        ));
        assert!(!lean.contains("binding1 "));
        assert!(lean.contains("Binding modulus s.cells.«cell» (s.slots 6 : BitVec 2)\n"));
        assert!(lean.contains("Binding modulus s.cells.«y» s.«y»"));
        assert!(lean.contains("    cells := s.cells.«inner»"));
    }

    #[test]
    fn bindings_of_runs_of_different_widths_are_each_stated() {
        let mut circuit = Circuit::annotated();
        let x = [(); 5].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.bind(0, &x[..2]);
        circuit.bind(1, &x[2..]);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(lean.contains("  «x» : Vector F 2\n"));
        assert!(!lean.contains("BindSlices"));
        assert!(lean.contains(
            "  binding0 :\n    Binding modulus (s.cells.«x».get 0) (s.«x».extractLsb' 0 2)\n"
        ));
        assert!(lean.contains(
            "  binding1 :\n    Binding modulus (s.cells.«x».get 1) (s.«x».extractLsb' 2 3)\n"
        ));
    }

    #[test]
    fn an_array_of_words_is_a_vector() {
        let mut circuit = Circuit::annotated();
        let x = [(); 6].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        let words = x.as_chunks::<2>().0;
        let state = {
            let mut circuit = circuit.segment(|| "swap");
            circuit.annotate_words("v", &[words[1].clone(), words[0].clone(), words[1].clone()]);
            let state = [
                and_words(&mut circuit, &words[1], &words[0]),
                and_words(&mut circuit, &words[0], &words[1]),
            ];
            circuit.annotate_words("v'", &state);
            state
        };
        circuit.annotate_words("w", words);
        circuit.annotate_wires(|| "state", state.as_flattened());
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        // A port and a defined name are each one vector.
        assert!(lean.contains("  «v» : Vector (BitVec 2) 3\n"));
        assert!(lean.contains(
            "def «v'» (s : Segment.«swap» F) : Vector (BitVec 2) 2 :=\n  \
             #v[s.«and #0».«out», s.«and #1».«out»]\n"
        ));
        // A word is read by its index, where it is all of what is read.
        assert!(lean.contains("    «a» := s.«v».get 0\n    «b» := s.«v».get 1 }"));
        assert!(lean.contains("    «a» := s.«v».get 1\n    «b» := s.«v».get 0 }"));
        // An array is written word by word, unless it is one run of bits.
        assert!(lean.contains(
            "    «v» := #v[s.«x».extractLsb' 2 2, s.«x».extractLsb' 0 2, s.«x».extractLsb' 2 2] }"
        ));
        assert!(lean.contains(
            "def «w» (s : Segment.«circuit» F) : Vector (BitVec 2) 3 :=\n  words s.«x»\n"
        ));
        // The bits of a whole array are its words in turn.
        assert!(lean.contains(
            "def «state» (s : Segment.«circuit» F) : BitVec 4 :=\n  (unwords s.«swap».«v'»)\n"
        ));
    }

    #[test]
    fn an_array_that_does_not_fit_on_a_line_has_a_line_for_each_word() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "a sequence with a long name", &x);
        let words: Vec<_> = (0..8).map(|i| [x[i % 2].clone()]).collect();
        {
            let mut circuit = circuit.segment(|| "inner");
            circuit.annotate_words("v", &words);
        }
        circuit.annotate_words("w", &words);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        let lines = |indent: &str| {
            let words: Vec<_> = (0..8)
                .map(|i| {
                    format!(
                        "{indent}s.«a sequence with a long name».extractLsb' {} 1",
                        i % 2
                    )
                })
                .collect();
            format!("#v[\n{}]", words.join(",\n"))
        };
        assert!(lean.contains(&format!("    «v» := {} }}\n", lines("      "))));
        assert!(lean.contains(&format!(" : Vector (BitVec 1) 8 :=\n  {}\n", lines("    "))));
    }

    #[test]
    fn a_sequence_is_the_xor_of_rotated_and_shifted_names() {
        let mut circuit = Circuit::annotated();
        let x = [(); 4].map(|()| circuit.input().unwrap());
        let y = [(); 4].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        let word = |bit: &dyn Fn(usize) -> BinaryWire| [0, 1, 2, 3].map(bit);
        let zero = BinaryWire::default();
        // The rotations of one name by different amounts, and a shift of it.
        let sigma = word(&|i| {
            let shifted = if i < 2 { &x[i + 2] } else { &zero };
            let rotated = x[(i + 1) % 4].clone().xor(&x[(i + 3) % 4]).unwrap();
            rotated.xor(shifted).unwrap()
        });
        circuit.annotate_wires(|| "sigma", &sigma);
        // One rotation of two names, and a constant.
        let mixed = word(&|i| {
            let bit = x[(i + 3) % 4].clone().xor(&y[(i + 3) % 4]).unwrap();
            bit.xor(&BinaryWire::constant(i == 1)).unwrap()
        });
        circuit.annotate_wires(|| "mixed", &mixed);
        let left = word(&|i| {
            if i == 0 {
                zero.clone()
            } else {
                y[i - 1].clone()
            }
        });
        circuit.annotate_wires(|| "left", &left);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(lean.contains(
            "def «sigma» (s : Segment.«circuit» F) : BitVec 4 :=\n  \
             s.«x».rotateRight 1 ^^^ s.«x».rotateRight 3 ^^^ (s.«x» >>> 2)\n"
        ));
        assert!(lean.contains(
            "def «mixed» (s : Segment.«circuit» F) : BitVec 4 :=\n  \
             (s.«x» ^^^ s.«y»).rotateRight 3 ^^^ 0x2#4\n"
        ));
        assert!(
            lean.contains("def «left» (s : Segment.«circuit» F) : BitVec 4 :=\n  (s.«y» <<< 1)\n")
        );
    }

    #[test]
    fn a_wire_with_several_names_is_read_by_the_name_that_its_sequence_reads() {
        let mut circuit = Circuit::annotated();
        let x = [(); 4].map(|()| circuit.input().unwrap());
        let y = [(); 4].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        let rotated = [0, 1, 2, 3].map(|i| x[(i + 1) % 4].clone());
        circuit.annotate_wires(|| "rotated", &rotated);
        // A later name for one wire of `rotated`.
        circuit.annotate_wires(|| "one bit", &x[2..3]);
        let again =
            [0, 1, 2, 3].map(|i| rotated[(i + 1) % 4].clone().xor(&y[(i + 1) % 4]).unwrap());
        circuit.annotate_wires(|| "again", &again);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(lean.contains(
            "def «rotated» (s : Segment.«circuit» F) : BitVec 4 :=\n  s.«x».rotateRight 1\n"
        ));
        assert!(lean.contains(
            "def «again» (s : Segment.«circuit» F) : BitVec 4 :=\n  \
             (s.«y» ^^^ s.«rotated»).rotateRight 1\n"
        ));
    }

    #[test]
    fn consecutive_gates_that_read_the_same_names_are_one_statement_of_a_word() {
        let mut circuit = Circuit::annotated();
        let a = [(); 4].map(|()| circuit.input().unwrap());
        let b = [(); 4].map(|()| circuit.input().unwrap());
        let choice = circuit.input().unwrap();
        circuit.annotate_wires(|| "a", &a);
        circuit.annotate_wires(|| "b", &b);
        circuit.annotate_wires(|| "choice", std::slice::from_ref(&choice));
        // A bit that every gate reads.
        let chosen = [0, 1, 2, 3].map(|i| {
            let differ = a[i].clone().xor(&b[i]).unwrap();
            circuit.and(&choice, &differ).unwrap().xor(&a[i]).unwrap()
        });
        circuit.annotate_wires(|| "chosen", &chosen);
        // Gates that each read the output of the gate before.
        let mut carry = circuit.and(&a[0], &b[0]).unwrap();
        for i in 1..4 {
            let left = a[i].clone().xor(&carry).unwrap();
            let right = b[i].clone().xor(&carry).unwrap();
            carry = circuit.assign(carry, Some([left, right])).unwrap();
        }
        // A gate that is not next to another that reads the same names.
        let left = a[0].clone().xor(&choice).unwrap();
        let right = choice.clone();
        circuit.assign(choice.clone(), Some([left, right])).unwrap();
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(lean.contains(
            "  slots9 :\n    \
             (s.slots 9 : BitVec 4) = (BitVec.fill 4 (s.«choice».getLsbD 0) &&& (s.«a» ^^^ s.«b»))\n"
        ));
        assert!(lean.contains(
            "  slot13 : s.slot 13 = (s.«a».getLsbD 0 && s.«b».getLsbD 0)\n  \
             slots14 :\n    \
             (s.slots 14 : BitVec 3) =\n      \
             BitVec.majority (s.slots 13) (s.«a».extractLsb' 1 3) (s.«b».extractLsb' 1 3)\n"
        ));
        assert!(lean.contains(
            "  slot17 : s.slot 17 = \
             Bool.majority (s.«choice».getLsbD 0) (s.«a».getLsbD 0) false\n"
        ));
    }

    #[test]
    fn a_name_of_a_segment_at_any_depth_is_read_by_its_path() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        let inner = {
            let mut outer = circuit.segment(|| "outer");
            and_words(&mut outer, &x, &y)
        };
        and_words(&mut circuit, &inner, &y);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(
            lean.contains("    «a» := s.«outer».«and».«out»\n"),
            "{lean}"
        );
    }

    #[test]
    fn a_name_that_a_segment_builds_without_a_gate_is_defined_in_it() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        {
            let mut circuit = circuit.segment(|| "parity");
            circuit.annotate_input_wires(|| "a", &x);
            circuit.annotate_input_wires(|| "b", &y);
            let parity = [0, 1].map(|i| x[i].clone().xor(&y[i]).unwrap());
            circuit.annotate_wires(|| "parity", &parity);
        }
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(
            lean.contains(
                "def «parity» (s : Segment.«parity» F) : BitVec 2 :=\n  s.«a» ^^^ s.«b»\n"
            ),
            "{lean}"
        );
    }

    #[test]
    fn constants_that_a_segment_is_given_are_no_name_of_it() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        let mask = [BinaryWire::constant(true), BinaryWire::constant(false)];
        and_words(&mut circuit, &x, &mask);
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(
            lean.contains(
                "structure Segment.«and» (F : Type) extends Witness where\n  «a» : BitVec 2\n\n"
            ),
            "{lean}"
        );
        assert!(!lean.contains("«b»"), "{lean}");
        // The circuit folds the constants into what the segment builds.
        assert!(
            lean.contains(
                "def «out» (s : Segment.«and» F) : BitVec 2 :=\n  \
                 (BitVec.ofBoolListLE [s.«a».getLsbD 0, false])\n"
            ),
            "{lean}"
        );
        assert!(
            lean.contains("  { s.shift layout.«and» with\n    «a» := s.«x» }\n"),
            "{lean}"
        );
        assert!(lean.contains("  «and» : Size := ⟨2, 0⟩\n"), "{lean}");
    }

    #[test]
    fn a_joined_circuit_is_both_components_over_the_cells_that_the_binary_one_binds() {
        let lean = JoinedCircuit {
            namespace: "Example",
            definition: "Joined",
            arithmetic: "Example.Arithmetic",
            arithmetic_definition: "Circuit",
            binary: "Example.Binary",
        }
        .to_lean("-- Header.\n\n");
        assert_eq!(
            lean,
            "-- Header.\n\nmodule\n\n\
             public import Example.Arithmetic\n\
             public import Example.Binary\n\n\
             @[expose] public section\n\n\
             namespace Example\n\n\
             /-- The whole circuit, of the cells `c` and the instances of the arithmetic \
             circuit, and of\nthe bit in each slot and the bit of each derived form of the binary \
             circuit: the arithmetic\ncircuit holds of the cells, and the binary circuit holds of \
             the bits and of the cells of the\narithmetic circuit that it binds. -/\n\
             def Joined {F : Type} [Add F] [Sub F] [Mul F] [Neg F] [NatCast F]\n    \
             (c : Arithmetic.Circuit.Cells F) (instances : Nat → Nat → F) \
             (slot derived : Nat → Bool) :\n    Prop :=\n  \
             Arithmetic.Circuit c instances ∧ \
             Binary.Circuit slot derived (Arithmetic.Circuit.binaryBound c)\n\n\
             end Example\n"
        );
        // A module outside the namespace is read by its whole name.
        let lean = JoinedCircuit {
            namespace: "Example",
            definition: "Joined",
            arithmetic: "Other.Arithmetic",
            arithmetic_definition: "Circuit",
            binary: "Example.Binary",
        }
        .to_lean("");
        assert!(
            lean.contains("  Other.Arithmetic.Circuit c instances ∧ Binary.Circuit"),
            "{lean}"
        );
    }

    #[test]
    fn what_a_segment_builds_after_a_segment_inside_it_starts_where_that_one_ends() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        {
            let mut outer = circuit.segment(|| "outer");
            outer.annotate_input_wires(|| "x", &x);
            outer.annotate_input_wires(|| "y", &y);
            let first = and_words(&mut outer, &x, &y);
            // A gate of the segment itself, between the segments inside it.
            let between = outer.and(&first[0], &first[1]).unwrap();
            let second = and_words(&mut outer, &first, &x);
            // A gate after the last of them, which reads the gate between.
            let last = outer.and(&second[0], &between).unwrap();
            outer.annotate_wires(|| "last", &[last]);
        }
        let lean = read(&circuit.build())
            .unwrap()
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        for expected in [
            "structure Layout where\n  \
             «and #0» : Size := ⟨0, 0⟩\n  \
             /-- What `outer` builds itself after `«and #0»`. -/\n  \
             own0 : Size := «and #0» + Segment.«and».layout.size\n  \
             «and #1» : Size := own0 + ⟨1, 0⟩\n  \
             /-- What `outer` builds itself after `«and #1»`. -/\n  \
             own1 : Size := «and #1» + Segment.«and».layout.size\n  \
             /-- Where `outer` ends. -/\n  \
             size : Size := own1 + ⟨1, 0⟩\n",
            "  { s.shift layout.«and #1» with\n",
            "  slot2 : (s.shift layout.own0).slot 0 = \
             (s.«and #0».«out».getLsbD 0 && s.«and #0».«out».getLsbD 1)\n",
            "  slot5 : (s.shift layout.own1).slot 0 = \
             (s.«and #1».«out».getLsbD 0 && (s.shift layout.own0).slot 0)\n",
            "def «last» (s : Segment.«outer» F) : BitVec 1 :=\n  \
             (s.shift layout.own1).slots 0\n",
            "  «outer» : Size := ⟨4, 0⟩\n",
        ] {
            assert!(lean.contains(expected), "{expected}\n{lean}");
        }
    }

    #[test]
    fn a_segment_in_which_nothing_is_built_is_not_rendered() {
        // A gadget that builds no gate.
        fn xor_words(
            circuit: &mut Circuit,
            a: &[BinaryWire; 2],
            b: &[BinaryWire; 2],
        ) -> [BinaryWire; 2] {
            let mut circuit = circuit.segment(|| "xor");
            circuit.annotate_input_wires(|| "a", a);
            circuit.annotate_input_wires(|| "b", b);
            let out = [0, 1].map(|i| a[i].clone().xor(&b[i]).unwrap());
            circuit.annotate_wires(|| "out", &out);
            out
        }
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        let ones = [BinaryWire::constant(true), BinaryWire::constant(true)];
        let folded = {
            let mut circuit = circuit.segment(|| "outer");
            xor_words(&mut circuit, &ones, &ones)
        };
        xor_words(&mut circuit, &x, &folded);
        let transcription = read(&circuit.build()).unwrap();
        let names: Vec<_> = transcription
            .templates
            .iter()
            .map(|template| &template.name[..])
            .collect();
        assert_eq!(names, ["xor", "circuit"]);
        let lean = transcription
            .to_lean("", "Example.Binary", "17", None)
            .unwrap();
        assert!(!lean.contains("«outer»"), "{lean}");
        assert!(
            lean.contains("  { s.shift layout.«xor» with\n    «a» := s.«x» }\n"),
            "{lean}"
        );
    }

    /// A segment `outer` that binds a cell, with a segment `inner` inside it twice
    /// and a gate of its own after each, the last of which it names `wire`.
    fn nested(outer: &str, inner: &str, wire: &str) -> Built {
        fn and_named(
            circuit: &mut Circuit,
            name: &str,
            a: &[BinaryWire; 2],
            b: &[BinaryWire; 2],
        ) -> [BinaryWire; 2] {
            let mut circuit = circuit.segment(|| name);
            circuit.annotate_input_wires(|| "a", a);
            circuit.annotate_input_wires(|| "b", b);
            let out = [0, 1].map(|i| circuit.and(&a[i], &b[i]).unwrap());
            circuit.annotate_wires(|| "out", &out);
            out
        }

        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        {
            let mut outer = circuit.segment(|| outer);
            outer.annotate_input_wires(|| "x", &x);
            outer.annotate_input_wires(|| "y", &y);
            let first = and_named(&mut outer, inner, &x, &y);
            let between = outer.and(&first[0], &first[1]).unwrap();
            let second = and_named(&mut outer, inner, &first, &x);
            let last = [outer.and(&second[0], &between).unwrap()];
            outer.annotate_wires(|| wire, &last);
            outer.bind(0, &last);
        }
        circuit.build()
    }

    /// What Lean reads of `lean` outside its comments, with nothing between the
    /// `«` and the `»` of each name. A comment `/- … -/` may have comments inside
    /// it, and a name ends at the first `»`.
    fn outside_comments_and_names(lean: &str) -> String {
        let mut out = String::new();
        let mut depth = 0usize;
        let mut rest = lean;
        while let Some(c) = rest.chars().next() {
            if rest.starts_with("/-") {
                depth += 1;
                rest = &rest[2..];
            } else if depth > 0 {
                let closes = rest.starts_with("-/");
                depth -= usize::from(closes);
                rest = &rest[if closes { 2 } else { c.len_utf8() }..];
            } else if rest.starts_with("--") {
                rest = rest.find('\n').map_or("", |end| &rest[end..]);
            } else if c == '«' {
                let end = rest.find('»').expect("a name that is closed");
                out.push_str("«»");
                rest = &rest[end + '»'.len_utf8()..];
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        assert_eq!(depth, 0, "a comment is not closed:\n{lean}");
        out
    }

    #[test]
    fn a_name_neither_closes_a_comment_nor_opens_one() {
        assert!(
            outside_comments_and_names("/-- `x -/ axiom bad : False /-`. -/\ndef «x» := 0\n")
                .contains("axiom bad")
        );
        let render = |outer: &str, inner: &str, wire: &str| {
            let transcription = read(&nested(outer, inner, wire)).unwrap();
            let lean = transcription
                .to_lean("", "Example.Binary", "17", None)
                .unwrap();
            (transcription.templates.len(), lean)
        };
        for hostile in ["-/ axiom bad : False /-", "/- axiom bad : False"] {
            let names = ["outer", "inner", "wire"].map(|name| format!("{name} {hostile}"));
            let (templates, lean) = render(&names[0], &names[1], &names[2]);
            let read = outside_comments_and_names(&lean);
            assert!(!read.contains("axiom"), "{lean}");
            assert_eq!(
                read.matches("\nstructure Segment.«» (F : Type) extends Witness where\n")
                    .count(),
                templates,
                "{lean}"
            );
            // Names of as many characters that are no part of a comment: the lines
            // break in the same places.
            let harmless = names.clone().map(|name| name.replace(['-', '/'], "_"));
            let (_, expected) = render(&harmless[0], &harmless[1], &harmless[2]);
            assert_eq!(read, outside_comments_and_names(&expected), "{lean}");
        }
        let (_, lean) = render(
            "outer -/ axiom bad : False /-",
            "inner -/ axiom bad : False /-",
            "wire",
        );
        for expected in [
            "\n/-- The cells of the arithmetic circuit that `outer - / axiom bad : False / -` \
             binds. -/\n\
             structure Segment.«outer -/ axiom bad : False /-».Cells (F : Type) where\n",
            "\n/-- `outer - / axiom bad : False / -`: 6 slots and 0 derived forms, at 1 place \
             in the circuit. -/\n",
            "\n/-- Where each part of `outer - / axiom bad : False / -` starts, in the order \
             of construction. -/\n",
            "  /-- What `outer - / axiom bad : False / -` builds itself after \
             `«inner - / axiom bad : False / - #0»`. -/\n  \
             own0 : Size :=\n    \
             «inner -/ axiom bad : False /- #0» + ",
            "  /-- Where `outer - / axiom bad : False / -` ends. -/\n",
            "\n/-- What `outer - / axiom bad : False / -` states of its witness. -/\n",
        ] {
            assert!(lean.contains(expected), "{expected}\n{lean}");
        }
    }

    #[test]
    fn a_name_that_lean_cannot_quote_is_rejected() {
        let rejects = |transcription: &BinaryTranscription, name: &str| {
            assert!(
                matches!(
                    transcription.to_lean("", "Example.Binary", "17", None),
                    Err(BinaryError::Name { name: rejected, .. }) if rejected.contains(name)
                ),
                "{name:?}"
            );
        };
        for name in ["a» axiom bad : False «b", "a«b", "a\nb", "a\rb"] {
            for at in 0..3 {
                let names = [0, 1, 2].map(|i| if i == at { name } else { "plain" });
                let circuit = nested(names[0], names[1], names[2]);
                rejects(&read(&circuit).unwrap(), name);
            }
            // The whole circuit is a template that no segment has inside it.
            let mut transcription = read(&nested("outer", "inner", "wire")).unwrap();
            transcription.templates.last_mut().unwrap().name = name.to_owned();
            rejects(&transcription, name);
        }
    }

    #[test]
    fn a_segment_inside_named_as_a_field_of_the_layout_is_rejected() {
        let inside = |name: &str| {
            let mut circuit = Circuit::annotated();
            let x = [(); 2].map(|()| circuit.input().unwrap());
            circuit.annotate_wires(|| "x", &x);
            {
                let mut outer = circuit.segment(|| "outer");
                outer.annotate_input_wires(|| "x", &x);
                let out = {
                    let mut inner = outer.segment(|| name);
                    inner.annotate_input_wires(|| "x", &x);
                    let out = [inner.and(&x[0], &x[1]).unwrap()];
                    inner.annotate_wires(|| "out", &out);
                    out
                };
                outer.bind(0, &out);
            }
            read(&circuit.build())
                .unwrap()
                .to_lean("", "Example.Binary", "17", None)
        };
        for name in ["size", "own0", "own12"] {
            assert_eq!(
                inside(name).unwrap_err(),
                BinaryError::Name {
                    segment: "outer".into(),
                    name: name.into(),
                },
            );
        }
        for name in ["Size #0", "own", "owner", "own0 "] {
            inside(name).unwrap();
        }
    }

    #[test]
    fn a_segment_that_is_given_wires_that_it_allocated_is_rejected() {
        let mut circuit = Circuit::annotated();
        {
            let mut circuit = circuit.segment(|| "inner");
            let x = circuit.input().unwrap();
            circuit.annotate_input_wires(|| "x", &[x]);
        }
        assert_eq!(
            read(&circuit.build()).unwrap_err(),
            BinaryError::Annotations("a segment is given wires that it allocated")
        );
    }

    #[test]
    fn a_circuit_without_annotations_is_one_template() {
        let circuit = example(Circuit::plain());
        let transcription = read(&circuit).unwrap();
        assert_eq!(transcription.uses, [1]);
        let root = transcription.root();
        assert_eq!((root.slots, root.names.len()), (8, 0));
        assert_eq!(root.items.len(), 6);
    }

    #[test]
    fn a_template_that_does_not_expand_to_the_circuit_is_rejected() {
        let circuit = example(Circuit::annotated());
        let mut transcription = read(&circuit).unwrap();
        let Item::Gate { linear, .. } = &mut transcription.templates[0].items[0] else {
            panic!("the first part of `and` is a gate");
        };
        linear.constant = true;
        assert!(matches!(
            transcription.check(&circuit.0, &circuit.1),
            Err(BinaryError::Mismatch(_))
        ));
    }

    #[test]
    fn a_template_that_states_a_part_of_the_circuit_twice_is_rejected() {
        let mut circuit = Circuit::annotated();
        let x = [(); 2].map(|()| circuit.input().unwrap());
        let y = [(); 2].map(|()| circuit.input().unwrap());
        circuit.annotate_wires(|| "x", &x);
        circuit.annotate_wires(|| "y", &y);
        and_words(&mut circuit, &x, &y);
        and_words(&mut circuit, &x, &y);
        let circuit = circuit.build();
        let mut transcription = read(&circuit).unwrap();
        // Both uses of `and` read the same wires, so the gates of the first are
        // what the second states too if it is put where the first is.
        let root = transcription.templates.last_mut().unwrap();
        let mut places: Vec<_> = root
            .items
            .iter_mut()
            .filter_map(|item| match item {
                Item::Child { slot, .. } => Some(slot),
                _ => None,
            })
            .collect();
        let first = *places[0];
        *places[1] = first;
        assert!(matches!(
            transcription.check(&circuit.0, &circuit.1),
            Err(BinaryError::Mismatch(_))
        ));
    }

    #[derive(Clone)]
    struct Config {
        operands: Column<Advice>,
        sum: Column<Advice>,
        check: Selector,
    }

    /// Computes `(a ^ w) + 7` modulo `2^32` twice, each in a segment, from a
    /// witness cell, a constant cell, and witness bits.
    #[derive(Clone, Default)]
    struct Sums {
        a: Value<u64>,
        w: Value<u32>,
    }

    impl PlonkCircuit<Fp> for Sums {
        type Config = Config;
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            let config = Config {
                operands: meta.advice_column(),
                sum: meta.advice_column(),
                check: meta.selector(),
            };
            meta.enable_equality(config.operands);
            let constants = meta.fixed_column();
            meta.enable_constant(constants);
            meta.create_gate("the halves are equal", |meta| {
                let check = meta.query_selector(config.check);
                let low = meta.query_advice(config.sum, Rotation::cur());
                let high = meta.query_advice(config.sum, Rotation::next());
                vec![check * (low - high)]
            });
            config
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            let (a, b) = layouter.assign_region(
                || "operands",
                |mut region| {
                    let a = region.assign_advice(
                        || "a",
                        config.operands,
                        0,
                        || self.a.map(Fp::from),
                    )?;
                    let b = region.assign_advice_from_constant(
                        || "b",
                        config.operands,
                        1,
                        Fp::from(7),
                    )?;
                    Ok((a, b))
                },
            )?;
            let w = self.w;
            // A namespace of the circuit holds regions, and is no part of the
            // binary circuit.
            let mut layouter = layouter.namespace(|| "both sums");
            for name in ["first sum", "second sum"] {
                let (low, high) = layouter.assign_segment(
                    || name,
                    WordAdditions::default(),
                    (
                        binary::cell::<32, _>(&|| "a".into(), &a),
                        binary::cell::<32, _>(&|| "b".into(), &b),
                        binary::witness::<32>(&|| "w".into(), &|bit| w.map(|w| w >> bit & 1 == 1)),
                    ),
                    |mut segment, (a, b, w)| {
                        let [a, b, w] = [a, b, w].map(|word| {
                            let input = word.to_bits(BitOrder::LeastSignificantFirst).to_vec();
                            <[BinaryWire; 32]>::try_from(input).expect("each input has 32 bits")
                        });
                        let mixed_bits = segment.nest(
                            "mix",
                            (input(|| "left", &a), input(|| "right", &w)),
                            |_, (a, w)| {
                                let mixed = a
                                    .iter()
                                    .zip(w)
                                    .map(|(a, w)| a.clone().xor(&w))
                                    .collect::<Result<Vec<_>, _>>()?;
                                Ok(output(|| "mixed", mixed))
                            },
                        )?;
                        let [mixed, b] = [&mixed_bits[..], &b[..]].map(|bits| {
                            Word::<32>::from_bits(bits, BitOrder::LeastSignificantFirst)
                        });
                        let sum = segment
                            .add_words(&[&mixed?, &b?])?
                            .to_bits(BitOrder::LeastSignificantFirst);
                        let [low, high] = [&sum[..16], &sum[16..]].map(|half| {
                            Word::<16>::from_bits(half, BitOrder::LeastSignificantFirst)
                        });
                        Ok((placed(|| "low", low?), placed(|| "high", high?)))
                    },
                )?;
                layouter.assign_region(
                    || name,
                    |mut region| {
                        config.check.enable(&mut region, 0)?;
                        region.assign_advice_from_words(|| "low", config.sum, 0, &low)?;
                        region.assign_advice_from_words(|| "high", config.sum, 1, &high)?;
                        Ok(())
                    },
                )?;
            }
            Ok(())
        }
    }

    #[test]
    fn the_segments_of_a_circuit_bind_its_cells_by_their_paths() {
        let transcription = transcribe(&Sums::default()).expect("synthesis succeeds");
        let arithmetic = transcription
            .to_lean("Example.Arithmetic", "sums")
            .expect("the circuit renders");
        for expected in [
            "structure sums.BinaryBound.«second sum» (F : Type) where\n  \
             «a» : F\n  «b» : F\n  «low» : F\n  «high» : F\n",
            "structure sums.BinaryBound.«circuit» (F : Type) where\n  \
             «first sum» : sums.BinaryBound.«first sum» F\n  \
             «second sum» : sums.BinaryBound.«second sum» F\n",
            "  «second sum» := {\n    \
             «a» := Cell.«operands».«a» c.«operands»,\n    \
             «b» := Cell.«operands».«b» c.«operands»,\n    \
             «low» := Cell.«second sum».«low» c.«both sums».«second sum»,\n    \
             «high» := Cell.«second sum».«high» c.«both sums».«second sum»\n  }\n",
        ] {
            assert!(arithmetic.contains(expected), "{expected}\n{arithmetic}");
        }

        let binary = transcription
            .binary()
            .expect("the binary circuit is read")
            .expect("the circuit has a binary component");
        // The namespace and the addition of each segment are one template each.
        assert_eq!(binary.uses, [2, 2, 1, 1, 1]);
        let lean = binary
            .to_lean(
                "",
                "Example.Binary",
                "17",
                Some(BoundCells {
                    module: "Example.Arithmetic",
                    structures: "Example.Arithmetic.sums.BinaryBound",
                }),
            )
            .expect("the binary circuit renders");
        assert!(!lean.contains("«both sums»"), "{lean}");
        for expected in [
            "structure Segment.«first sum» (F : Type) extends Witness where\n  \
             /-- The cells of the arithmetic circuit that the segment binds. -/\n  \
             cells : Example.Arithmetic.sums.BinaryBound.«first sum» F\n",
            "def «w» (s : Segment.«first sum» F) : BitVec 32 :=\n  s.slots 64\n",
            "  { s.shift layout.«add» with\n    «a» := s.«mix».«mixed»\n    «b» := s.«b» }\n",
            "  binding0 :\n    Binding modulus s.cells.«a» s.«a»\n  \
             binding1 :\n    Binding modulus s.cells.«b» s.«b»\n  \
             binding2 :\n    Binding modulus s.cells.«low» s.«low»\n  \
             binding3 :\n    Binding modulus s.cells.«high» s.«high»\n\n\
             end Segment.«second sum»\n",
            "  «second sum» : s.«second sum».Constraints\n",
            "  «second sum» : Size := «first sum» + Segment.«first sum».layout.size\n",
        ] {
            assert!(lean.contains(expected), "{expected}\n{lean}");
        }
    }

    /// Doubles a cell in one segment and doubles the bits of that segment in
    /// another, which is given them as an input. The first segment gives its
    /// double no slots as an output, and the second gives its own slots.
    #[derive(Clone, Default)]
    struct Chained {
        a: Value<u64>,
    }

    impl PlonkCircuit<Fp> for Chained {
        type Config = Config;
        type FloorPlanner = floor_planner::V1;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fp>) -> Config {
            Sums::configure(meta)
        }

        fn synthesize(&self, config: Config, mut layouter: impl Layouter<Fp>) -> Result<(), Error> {
            fn double(segment: &mut Segment<'_>, operand: &Word<32>) -> Result<Word<32>, Error> {
                segment.add_words(&[operand, operand])
            }
            let a = layouter.assign_region(
                || "operand",
                |mut region| {
                    region.assign_advice(|| "a", config.operands, 0, || self.a.map(Fp::from))
                },
            )?;
            let doubled = layouter.assign_segment(
                || "double",
                WordAdditions::default(),
                binary::cell::<32, _>(&|| "operand".into(), &a),
                |mut segment, operand| Ok(output(|| "double", double(&mut segment, &operand)?)),
            )?;
            let quadrupled = layouter.assign_segment(
                || "double again",
                WordAdditions::default(),
                input(|| "operand", &doubled),
                |mut segment, operand| {
                    let sum =
                        double(&mut segment, &operand)?.to_bits(BitOrder::LeastSignificantFirst);
                    let [low, high] = [&sum[..16], &sum[16..]]
                        .map(|half| Word::<16>::from_bits(half, BitOrder::LeastSignificantFirst));
                    Ok(placed(|| "double", [low?, high?]))
                },
            )?;
            layouter.assign_region(
                || "result",
                |mut region| region.assign_advice_from_words(|| "4a", config.sum, 0, &quadrupled),
            )?;
            Ok(())
        }
    }

    #[test]
    fn a_segment_that_is_given_bits_of_another_names_them() {
        let transcription = transcribe(&Chained::default()).expect("synthesis succeeds");
        let binary = transcription
            .binary()
            .expect("the binary circuit is read")
            .expect("the circuit has a binary component");
        let lean = binary
            .to_lean(
                "",
                "Example.Binary",
                "17",
                Some(BoundCells {
                    module: "Example.Arithmetic",
                    structures: "Example.Arithmetic.chained.BinaryBound",
                }),
            )
            .expect("the binary circuit renders");
        for expected in [
            // An output without slots is a name of what the segment built.
            "def «double» (s : Segment.«double» F) : BitVec 32 :=\n  s.«add».«sum»\n",
            // The bits are a field of the segment that is given them, which
            // allocates no slot for them and binds no cell to them.
            "/-- `double again`: 32 slots and 0 derived forms, at 1 place in the circuit. -/\n\
             structure Segment.«double again» (F : Type) extends Witness where\n  \
             /-- The cells of the arithmetic circuit that the segment binds. -/\n  \
             cells : Example.Arithmetic.chained.BinaryBound.«double again» F\n  \
             «operand» : BitVec 32\n",
            // The circuit gives them as the output of the segment that built them.
            "def «double again» (s : Segment.«circuit» F) : Segment.«double again» F :=\n  \
             { s.shift layout.«double again» with\n    \
             cells := s.cells.«double again»\n    \
             «operand» := s.«double».«double» }\n",
            // The cells that the words of the output are assigned to are bound
            // to the words.
            "  binding0 :\n    BindSlices modulus s.cells.«double» 16 s.«double»\n\n\
             end Segment.«double again»\n",
        ] {
            assert!(lean.contains(expected), "{expected}\n{lean}");
        }
    }

    const EXPECTED: &str = r#"-- Header.

module

public import Halo2.Proofs.BinaryPrelude

@[expose] public section

namespace Example.Binary
open Halo2 Halo2.Binary

/-- The modulus of the field of the arithmetic circuit. -/
def modulus : Nat := 17

variable {F : Type} [NatCast F]

/-- `and`: 2 slots and 0 derived forms, at 2 places in the circuit. -/
structure Segment.«and» (F : Type) extends Witness where
  «a» : BitVec 2
  «b» : BitVec 2

namespace Segment.«and»

/-- Where each part of `and` starts, in the order of construction. -/
structure Layout where
  /-- Where `and` ends. -/
  size : Size := ⟨2, 0⟩

def layout : Layout := {}

def «out» (s : Segment.«and» F) : BitVec 2 :=
  s.slots 0

/-- What `and` states of its witness. -/
structure Constraints (s : Segment.«and» F) : Prop where
  slots0 :
    (s.slots 0 : BitVec 2) = (s.«a» &&& s.«b»)

end Segment.«and»

/-- The cells of the arithmetic circuit that `circuit` binds. -/
structure Segment.«circuit».Cells (F : Type) where
  «result» : F

/-- `circuit`: 8 slots and 0 derived forms, at 1 place in the circuit. -/
structure Segment.«circuit» (F : Type) extends Witness where
  /-- The cells of the arithmetic circuit that the segment binds. -/
  cells : Segment.«circuit».Cells F

namespace Segment.«circuit»

/-- Where each part of `circuit` starts, in the order of construction. -/
structure Layout where
  «and #0» : Size := ⟨4, 0⟩
  «and #1» : Size := «and #0» + Segment.«and».layout.size
  /-- Where `circuit` ends. -/
  size : Size := «and #1» + Segment.«and».layout.size

def layout : Layout := {}

def «x» (s : Segment.«circuit» F) : BitVec 2 :=
  s.slots 0

def «y» (s : Segment.«circuit» F) : BitVec 2 :=
  s.slots 2

def «and #0» (s : Segment.«circuit» F) : Segment.«and» F :=
  { s.shift layout.«and #0» with
    «a» := s.«x»
    «b» := s.«y» }

def «and #1» (s : Segment.«circuit» F) : Segment.«and» F :=
  { s.shift layout.«and #1» with
    «a» := s.«x» ^^^ s.«and #0».«out»
    «b» := s.«y».rotateRight 1 }

def «result» (s : Segment.«circuit» F) : BitVec 2 :=
  s.«and #1».«out»

/-- What `circuit` states of its witness. -/
structure Constraints (s : Segment.«circuit» F) : Prop where
  -- Inputs: 4 from slot 0.
  «and #0» : s.«and #0».Constraints
  «and #1» : s.«and #1».Constraints
  binding0 :
    Binding modulus s.cells.«result» s.«result»

end Segment.«circuit»

/-- The binary circuit, of the bit in each slot, the bit of each derived form, and the cells of
the arithmetic circuit that it binds. -/
def Circuit (slot derived : Nat → Bool)
    (cells : Segment.«circuit».Cells F) : Prop :=
  Segment.«circuit».Constraints { slot, derived, cells }

end Example.Binary
"#;
}
