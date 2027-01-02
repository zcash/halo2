# Lean library for halo2 circuits

`halo2_proofs::dev::lean` transcribes a halo2 circuit to Lean. This library,
`Halo2`, is what a proof about such a transcription builds on.

| Path | What it is |
| --- | --- |
| `Halo2/Proofs/Prelude.lean` | The definitions every transcription is stated with, such as `Region`, `All`, and `IsBool`. It is the one module a transcription imports, and it imports nothing. |
| `Halo2/Proofs/BinaryPrelude.lean` | The definitions every transcription of a binary circuit is stated with, such as `Witness`, `Binding`, and `+++`. It is the one module such a transcription imports, and it imports nothing. |
| `Halo2/Proofs/Axioms.lean` | The command `assert_axioms`, which fails unless each theorem it names depends on no axiom but Lean's three and the one behind the order of the group. |
| `Halo2/Proofs/Reading.lean` | The tactic `each_field`, which reads a run of fields of a transcription whose names differ in one number. |
| `Halo2/Proofs/Assigning.lean` | What a proof that a transcription is satisfiable builds a region with: `Region.ofColumns`, `Column.rows`, `Column.cells`, `piecesColumn`, and the tactic `for_fields`, which proves a run of fields of a shape whose names differ in one number. |
| `Halo2/Proofs/Binary/` | What a proof about a transcription of a binary circuit builds on. `Bits.lean`, `Words.lean`, and `Arx.lean`: the bits of each word that a transcription is stated with, `words` and `unwords`, and additions and rotations with folded constants. `Tactic.lean`: `bool_atoms`, `binary_bits`, and `binary_word`, which prove equations between bits and between words. `Honest.lean`, for a proof that a transcription is satisfiable: `Witness.fill` and `Witness.fillSlots`, and what a gate states from what its slot holds. |
| `Halo2/Gadgets/<Gadget>/` | For each gadget of `halo2_gadgets`, what each of its instructions establishes, and that its honest cells satisfy its gates. |
| `Halo2/Gadgets/Pasta/` | The Pallas fields and curve, which are those of [CompElliptic](https://github.com/daira/CompElliptic). |
| `Halo2/CI/<Fixture>/` | The integration tests of the library, one directory per test circuit of `halo2_gadgets`. `Transcription.lean` is the transcription of the circuit (the fixture), the other modules prove that the fixture satisfies the gadgets' contracts, and `Complete.lean`, where there is one, that the fixture is satisfiable. Nothing outside `Halo2/CI` imports them. |
| `scripts/ci/` | The scripts that generate some of the modules under `Halo2/CI`. |

## Building

Install [elan](https://github.com/leanprover/elan). The Lean version is pinned in
`lean-toolchain`, and Mathlib and CompElliptic in `lakefile.toml`. From this directory:

```text
lake exe cache get
lake build
```

`lake exe cache get` downloads Mathlib's compiled files. `lake build` builds every
module under `Halo2`, whether or not another imports it. `lake build <Module>`
builds one module and what it imports, for example
`lake build Halo2.CI.MerkleChip.CalculateRoot`. Each module needs 2 to 3 GB of
memory to check.

## Transcribing a circuit

Render a circuit with `transcribe` and `Transcription::to_lean` of
`halo2_proofs::dev::lean`, and write the text to a file:

```rust
let text = halo2_proofs::dev::lean::transcribe(&circuit)
    .expect("the circuit synthesizes")
    .to_lean("MyProject.MyCircuit", "Circuit")
    .expect("the circuit renders as Lean");
```

The first argument of `to_lean` is the Lean namespace of the module, and the second
names the structure that states the whole circuit. Several transcriptions in one
Lean project each need a namespace of their own. A transcription holds no witness,
so any inputs that make the circuit synthesize will do.

The module imports `Halo2.Proofs.Prelude`, so put it in a Lake project that requires
this package:

```toml
[[require]]
name = "Halo2"
git = "https://github.com/zcash/halo2"
rev = "<the revision the circuit's halo2 crates are built from>"
subDir = "lean"
```

Pin the same revision as the Rust dependency: the library's proofs are about the
chips of that revision. Use the Lean version of this package's `lean-toolchain`, and
if the project requires Mathlib or CompElliptic itself, the revision in this
package's `lakefile.toml`.

### Modules

Every file of the library, and every transcription, is a module of Lean's module
system. A transcription begins:

```lean
module

public import Halo2.Proofs.Prelude

@[expose] public section

namespace MyProject.MyCircuit
open Halo2
```

Write a file that states or proves something about a transcription as a module too:

```lean
module

public import MyProject.MyCircuit
public import Halo2.Gadgets.Sinsemilla.HashToPoint
import Halo2.Proofs.Reading
import Mathlib.Tactic.IntervalCases

/-! What the file is about. -/

@[expose] public section

namespace MyProject.MyCircuit
```

| Line | What it does |
| --- | --- |
| `module` | Makes the file a module. Only comments may come before it. |
| `public import M` | Imports `M` for the statements and definitions of the file, and for every module that imports the file. Import a transcription and the gadgets this way. |
| `import M` | Imports `M` for the proofs of the file alone. It suffices for a module that only gives tactics, as `Halo2.Proofs.Reading` and `Mathlib.Tactic.IntervalCases` do, and each file that uses such a tactic imports its module. |
| `@[expose] public section` | Makes every declaration after it visible to a module that imports the file, and the body of every definition too. Without `public`, another module cannot name a declaration of the file, and without `@[expose]`, it cannot unfold a definition of the file, by `unfold`, `simp`, `rfl`, or `decide`. |

A file that defines a tactic imports what the tactic is written with by
`public meta import`, and declares it in a `public meta section`, as
`Halo2/Proofs/Reading.lean` does.

A file without `module` can import the library and a transcription as well, and then
sees every declaration of both.

### What a transcription states

A transcription states the circuit that `configure` and `synthesize` asked for,
before floor planning: a cell is a column and an offset within one region, and each
region is a `Region F` of its own. Everything is a definition or a field of a
structure, named after the annotations of the Rust code.

A proof about a transcription covers the circuit as its implementation of the
`Circuit` trait defines it. It does not cover floor planning, or the transformations
of the circuit that follow it, such as combining selectors.

With the circuit named `Circuit`:

| Definition | What it states |
| --- | --- |
| `Table.«<table>»` | A lookup table, as the list of its rows. |
| `Gate.«<gate>» r offset` | A gate at an offset of a region: a structure with one field per constraint, named after the constraint, stating that its polynomial is zero. |
| `Lookup.lookup<i> r offset sel` | A lookup argument at an offset of a region: some row of its table holds its inputs. |
| `Cell.«<shape>».«<cell>» r` | A cell that a region assigns, named after its annotation: `r.advice <column> <offset>` or `r.fixed <column> <offset>`. |
| `Shape.«<shape>» r` | What a region states of its own cells: a field `«<gate> @ <offset>»` or `«lookup<i> @ <offset>»` per gate or lookup argument that it applies, and a field `«<cell>»` per value that it fixes in a cell or equality between two of its cells. |
| `Namespace.«<name>».Cells F` and `Namespace.«<name>».Constraints c` | A namespace: its cells, with a field per region and per namespace directly in it, and what the circuit states of them, with the same fields and one more per equality between cells of different children. |
| `Component.«<component>».Cells F` and `Component.«<component>».Constraints c` | The same for a namespace whose annotation gives a `ComponentId`, as the namespace that a gadget opens around an instruction does. |
| `Circuit.Cells F` and `Circuit c instances` | The same for the whole circuit, with `instances : Nat → Nat → F` the instance cells by column and row. |
| `Circuit.Witness F`, `Circuit.Intermediate F`, and `Circuit.PublicInputs F` | The values that the circuit declares (see "Declared values"). |

For example, the conditional swap of the `MerkleChip` fixture (comments omitted):

```lean
structure Gate.«a' = b ⋅ swap + a ⋅ (1-swap)» (r : Region F) (offset : Int) : Prop where
  «a check» :
    (r.advice 7 offset - ((r.advice 9 offset * r.advice 6 offset) + ((1 - r.advice 9 offset) * r.advice 5 offset))) = 0
  «b check» :
    (r.advice 8 offset - ((r.advice 9 offset * r.advice 5 offset) + ((1 - r.advice 9 offset) * r.advice 6 offset))) = 0
  «swap is bool» :
    IsBool (r.advice 9 offset)

namespace Cell.«swap»
def «copy a» (r : Region F) : F := r.advice 5 0
def «witness b» (r : Region F) : F := r.advice 6 0
def «swap» (r : Region F) : F := r.advice 9 0
def «a_swapped» (r : Region F) : F := r.advice 7 0
def «b_swapped» (r : Region F) : F := r.advice 8 0
end Cell.«swap»

structure Shape.«swap» (r : Region F) : Prop where
  «a' = b ⋅ swap + a ⋅ (1-swap) @ 0» : Gate.«a' = b ⋅ swap + a ⋅ (1-swap)» r 0
```

The rules for names:

- **Sharing.** Definitions of one name that state the same are shared: gates that
  state the same have one gate, regions that render identically have one shape, and
  calls of an instruction that state the same of the same cells have one component.
  A comment before a shared definition says which gates, or how many regions or
  namespaces, share it.
- **Numbers.** Definitions of one name that differ are numbered: the first has the
  name as written, and each later one gains a suffix ` #k`, counted from one, as
  `Shape.«swap #1»` and `Component.«sinsemilla.merkle.hash_layer #1»`. Cells of one
  name in a shape, and constraints of one name in a gate, are numbered in the same
  way, as `«z»`, `«z #1»`, and `«z #2»`. Where several
  children of one namespace, or of the circuit, have the same name, every one of
  them gains ` #k`, counted from zero. A number depends only on the earlier items of the same name.
- **Types are not told by field names.** A field of a namespace is named after the
  region or namespace that the circuit entered, and its type after the shape or
  component, each numbered separately: read the type of a field from the structure
  that has it.
- **Collapsed namespaces.** A namespace that holds exactly one region or namespace
  has no structures and is no step of a path. Its child stands in its place, under
  the name of the namespace.
- **Empty names.** A region or namespace without an annotation is named `region` or
  `namespace`, and a constraint without one `«constraint»`.

The module documentation of `halo2_proofs::dev::lean` gives the rule for every
name.

### Declared values

A circuit declares the cells that hold the values a statement about it names, with
`Layouter::declare_value`, `Layouter::declare_intermediate`, and
`Layouter::declare_instance`. A declaration constrains nothing. The transcription
collects them into `Circuit.Witness F`, `Circuit.Intermediate F`, and
`Circuit.PublicInputs F`, each with a field per declared value, and defines
`Circuit.witness c`, `Circuit.intermediate c`, and `Circuit.publicInputs instances`,
which read each value from its cells. A value of one cell is an `F`, of up to four
cells a tuple, and of more a `Vector`. To refer to a cell by a declared name from a
proof, declare it in the Rust circuit.

A circuit that assigns segments shares cells with the binary circuit of those segments,
which binds bits to them. Its transcription declares a structure
`Circuit.BinaryBound.«T» F` for each part `T` of the binary circuit that binds cells,
and defines `Circuit.binaryBound c`, which reads the cells that the whole binary
circuit binds (see "Transcribing a binary circuit").

## Transcribing a binary circuit

A circuit states part of what it constrains over bits, in the segments that it assigns
with `Layouter::assign_segment`. Under the feature `unstable-binary-circuits`,
`transcribe` builds the binary circuit of those segments in the same pass, in synthesis
order, and `halo2_proofs::dev::lean::binary` renders it as a Lean module of its own:

```rust
let transcription = halo2_proofs::dev::lean::transcribe(&circuit)?;
let arithmetic = transcription.to_lean("MyProject.MyCircuit.Arithmetic", "Circuit")?;
let binary = transcription
    .binary()
    .expect("the names of the segments nest")
    .expect("the circuit has a binary component")
    .to_lean(
        "-- Generated.\n\n",
        "MyProject.MyCircuit.Binary",
        "0x4000...0001",
        Some(BoundCells {
            module: "MyProject.MyCircuit.Arithmetic",
            structures: "MyProject.MyCircuit.Arithmetic.Circuit.BinaryBound",
        }),
    )
    .expect("the names render as Lean");
```

`Transcription::binary` returns `None` for a circuit that is only arithmetic. The
arguments of `BinaryTranscription::to_lean` are the text to put before `module`, the
Lean namespace of the module, the modulus of the field of the arithmetic circuit, as
Lean writes a natural number, and where the structures of the cells that the binary
circuit binds are declared. The module imports `Halo2.Proofs.BinaryPrelude`.

### Annotating a binary circuit

A binary circuit is flat: every gate reads slots by their index in the whole circuit.
What makes a transcription legible is what the circuit names. A segment has a name, and
so has each input and each output of it. In the body of a segment,
these methods of `Segment` say more:

- `nest("name", inputs, |segment, inputs| ...)` builds an operation in a namespace of
  its name, which holds whatever the closure builds. Call it in the function that
  builds the operation, so that every use of the operation has the same name.
  - `inputs` is `input(|| "name", bits)` for each argument of the operation, as one
    value or as a tuple of them. A transcription states the namespace over them, and
    each use of it supplies them. The closure receives the same bits, in the same
    grouping.
  - The closure returns `output(|| "name", bits)` for each result of the operation,
    as one value or as a tuple of them, and `nest` returns their bits. A transcription
    defines each name in the namespace, over its inputs and its slots.
- `annotate(|| "name", &bits)` names bits that the current namespace builds on the way
  to its outputs, whether or not that needs a gate. A transcription defines the name
  in the namespace likewise.
- `namespace(|| "name")` returns the segment inside a namespace, which holds whatever
  is built until the returned value is dropped. Enter one around a call to tell one
  use of an operation from another.

The type of the bits says how they are named: a bit, a sequence of bits, a `Word`, or
a `ByteString` as a sequence, and an array or a slice of `Word`s of one width as an
array of words, such as the state of a hash. Name words as an array where they would
otherwise each need a name with an index in it: a transcription reads word `i` of the
array as `s.«name».get i`. A word is named by its bits with the least significant
first, and so is each byte of a byte string:
the integer of the `BitVec` that a transcription gives a word is the word.

A transcription treats a segment of the circuit and a namespace inside one alike, and
calls each a segment: each holds what is built in it.

A transcription renders what the circuit holds. The circuit folds constants into what
it builds, so a name whose bits are all constants is not rendered, and a segment that
is given other constants is another template. A segment in which nothing is built,
because all that it is given is constants, is not rendered either.

```rust
fn and_words(segment: &mut Segment<'_>, a: &Word<2>, b: &Word<2>) -> Result<Word<2>, Error> {
    segment.nest(
        "and",
        (input(|| "a", a), input(|| "b", b)),
        |segment, (a, b)| {
            let order = BitOrder::LeastSignificantFirst;
            let out = a
                .to_bits(order)
                .iter()
                .zip(b.to_bits(order).iter())
                .map(|(a, b)| segment.and(a, b))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(output(|| "out", Word::from_bits(&out, order)?))
        },
    )
}
```

A cell is bound at the end of the segment of the circuit whose bits it holds: first
each cell that a `binary::cell` reads, and then each cell that a region
assigns with `Region::assign_advice_from_words`. Name each segment and each input and
output of it, since those names become the names of the cells that the two components
share. Cells that hold consecutive runs of one sequence are one field of that name:
name the sequence in the body, as a hash names the `preimage` that its inputs are the
nibbles of, or return the sequence as words and assign them to a cell each with
`Region::assign_advice_from_words`.
An input or an output with an empty name is not named, so a hash gives no name to each
nibble.

A segment that is given an output of an earlier segment with `binary::input` has
it as a sequence of wires that it takes from outside it, under the name of the
input, as a segment inside another has what that one passes it. The template of the
circuit gives the sequence as the output of the earlier segment: for a segment
`double again` that is given the output `double` of a segment `double` as its
`operand`, `s.«double again».«operand»` is `s.«double».«double»`. No cell is bound.
An output that a segment returns with `binary::output` has no slots of its own:
it is a name of what the segment built, as a nested segment names its outputs.

The names change nothing about the circuit: the same slots, gates, derived forms, and
word additions are built whether or not a backend keeps them. A transcription gives
each segment the word additions that the circuit gives it, so it is of the circuit
that a proof is made with.

### What a binary transcription states

Segments of one name that state the same are one template, which is declared once,
however often the circuit uses it. Every quoted name is an annotation of the circuit,
and a transcription adds to one only a number, where names repeat. For a segment
that the circuit names `T`:

| Declaration | What it is |
| --- | --- |
| `Segment.«T» F` | One use of the segment, as a structure. It extends `Witness`, which is the bits that the segment reads, numbered from its own first: `s.slot 0` is the first slot of the segment `s`. It has a field for each sequence of wires that the segment takes from outside it: the wires that it names before it builds anything. If the segment binds cells, it has a field `cells` that holds them. |
| `Segment.«T».«x» s` | The sequence of bits that the segment names `x`, as a `BitVec` of their number: bit `i` of the sequence is `s.«x».getLsbD i`, so the first is the least significant. An array of `n` words of `w` bits is a `Vector (BitVec w) n`, whose word `i` is `s.«x».get i`. With `r : Segment.«T» F`, a sequence that the segment takes and one that it defines are both `s.«x»`. |
| `Segment.«T».«U» s` | The segment `U` inside `T`, as a `Segment.«U» F`: `s.shift layout.«U»`, the witness from its first slot and derived form on, with what it takes and the cells that it binds. A sequence that it names `out` is `s.«U».«out»`, and one that a segment `V` inside it names is `s.«U».«V».«out»`, to any depth. |
| `Segment.«T».Layout` | Where each part of the segment starts, as a structure with a field for each part in the order of construction, and `Segment.«T».layout` its value. A segment is the segments inside it and what it builds itself, in any order, and each part starts where the one before it ends, counting slots and derived forms independently, as the prelude's `Size` does. The field `«U»` is where `U` starts. The field `own<i>` is where what the segment builds itself after a segment inside it starts, which is the end of that segment, `«U» + Segment.«V».layout.size` for its template `Segment.«V»`; what is built there is read from it, as `(s.shift layout.own0).slot 0`. The next part starts that many slots and derived forms later, as a literal: `own0 + ⟨1, 0⟩`. What the segment builds before its first segment inside starts at its start. The last field, `size`, is where the segment ends. |
| `Segment.«T».Constraints s` | What the segment states: a `Prop`-valued structure with a field `«U» : s.«U».Constraints` for each segment inside it, and a field for each gate, derived form, word addition, and binding of its own. |

A segment holds a run of the slots and of the derived forms of the circuit, so a
template says nothing of where its segments are.

The cells of the arithmetic circuit that a segment binds are a structure with named
fields, in the order in which the segment binds them:

- The cells of consecutive bindings of consecutive bits of one name are a field of
  that name: an `F` for one cell, and otherwise a `Vector`. A hash that names its
  `preimage` and binds each nibble of it has a field `«preimage»`. If the bindings are
  each of as many bits, the segment states them once, in the field of
  the first of them, as `BindSlices modulus s.cells.«preimage» 4 s.«preimage»`: cell
  `i` holds bits `4 * i` to `4 * i + 3` of the preimage. Otherwise its binding `k`
  states of `s.cells.«preimage».get k`.
- The cells of any other consecutive bindings are a field `«cell»`.
- The cells of a segment inside it are a field of the name of that segment, which is
  given to that segment as its `cells`.

`Circuit slot derived cells` states the whole circuit, of the bit in each slot, the bit
of each derived form, and the cells that the whole circuit binds. The structures are
declared in one of two places:

- **In the module of the arithmetic circuit**, with `BoundCells`. The transcription of
  the arithmetic circuit declares `Circuit.BinaryBound.«T» F` for each template `T`
  that binds cells, and `Circuit.binaryBound c`, which reads each cell by its path, as
  `Circuit.witness` reads a declared value. Give `to_lean` the module and the name
  `<namespace>.Circuit.BinaryBound` as `BoundCells`, and the binary module imports the
  arithmetic one and takes the `cells` of `Segment.«T» F` to be a
  `Circuit.BinaryBound.«T» F`.
- **In the binary module itself**, without `BoundCells`, as `Segment.«T».Cells F`. The
  module then says nothing of which cells of the arithmetic circuit they are. The
  example below is of this kind.

Neither module holds a column, a row, or the index of a region.

The arithmetic circuit and the binary circuit are the components of one circuit.
`JoinedCircuit` renders the module that states the whole circuit, given the module and
the `Prop` of the arithmetic circuit and the module of the binary circuit, rendered with
the cells that it binds in the module of the arithmetic circuit. Each module declares
its definitions in the namespace of its own name, so the two transcriptions are
submodules of the joined one, `<namespace>.Arithmetic` and `<namespace>.Binary`, and it
states, for the `Prop` `P` that it is given:

```lean
def P {F : Type} [Add F] [Sub F] [Mul F] [Neg F] [NatCast F]
    (c : Arithmetic.Circuit.Cells F) (instances : Nat → Nat → F) (slot derived : Nat → Bool) :
    Prop :=
  Arithmetic.Circuit c instances ∧ Binary.Circuit slot derived (Arithmetic.Circuit.binaryBound c)
```

where the arithmetic circuit's `Prop` is `Circuit`. The arithmetic circuit holds of the
cells, and the binary circuit holds of the bits and of the cells of the arithmetic circuit
that it binds.

The `and_words` above, used twice by a circuit that binds the second result, renders
as:

```lean
structure Segment.«and» (F : Type) extends Witness where
  «a» : BitVec 2
  «b» : BitVec 2

namespace Segment.«and»

structure Layout where
  size : Size := ⟨2, 0⟩

def layout : Layout := {}

def «out» (s : Segment.«and» F) : BitVec 2 :=
  s.slots 0

structure Constraints (s : Segment.«and» F) : Prop where
  slots0 :
    (s.slots 0 : BitVec 2) = (s.«a» &&& s.«b»)

end Segment.«and»

structure Segment.«circuit».Cells (F : Type) where
  «result» : F

structure Segment.«circuit» (F : Type) extends Witness where
  cells : Segment.«circuit».Cells F

namespace Segment.«circuit»

structure Layout where
  «and #0» : Size := ⟨4, 0⟩
  «and #1» : Size := «and #0» + Segment.«and».layout.size
  size : Size := «and #1» + Segment.«and».layout.size

def layout : Layout := {}

def «and #1» (s : Segment.«circuit» F) : Segment.«and» F :=
  { s.shift layout.«and #1» with
    «a» := s.«x» ^^^ s.«and #0».«out»
    «b» := s.«y».rotateRight 1 }

def «result» (s : Segment.«circuit» F) : BitVec 2 :=
  s.«and #1».«out»

structure Constraints (s : Segment.«circuit» F) : Prop where
  «and #0» : s.«and #0».Constraints
  «and #1» : s.«and #1».Constraints
  binding0 :
    Binding modulus s.cells.«result» s.«result»

end Segment.«circuit»

def Circuit (slot derived : Nat → Bool)
    (cells : Segment.«circuit».Cells F) : Prop :=
  Segment.«circuit».Constraints { slot, derived, cells }
```

The rules for names:

- **Numbers.** Templates of one name that differ are numbered: the first has the name
  as written, and each later one gains a suffix ` #k`, counted from one, in the order
  in which the circuit first uses them. Sequences of one name in a segment are
  numbered in the same way. Where several segments inside one segment have the
  same name, every one of them gains ` #k`, counted from zero.
- **Types are not told by field names.** A segment inside another is named after the
  segment that the circuit entered, and its type after the template, each numbered
  separately: read the type of `Segment.«T».«U #1»` from its definition.
- **What the circuit does not name.** A gate, a derived form, a word addition, and a
  binding have no annotation. Their fields in `Constraints` are plain identifiers that
  say what each constrains: `slot<i>` is the gate whose output is slot `i` of the
  segment, `derived<i>` is derived form `i`, `addition<i>` is the word addition
  whose sum starts at slot `i`, and `binding<i>` is binding `i` of the segment.
  Consecutive gates that read the same names, each at the next bit, are one field
  `slots<i>` that states all of them of a word, `s.slots i = linear ^^^ (left &&& right)`,
  and consecutive derived forms are likewise one field `deriveds<i>`. In these, a bit
  that every gate reads is the word `BitVec.fill n bit`, and gates that each read the
  output of the gate before, as the carries of an addition do, state of
  `s.slots (i + 1)` over `s.slots i`. A gate that holds `l ^^ ((l ^^ x) && (l ^^ y))`,
  as a carry of an addition does, is stated as `Bool.majority l x y`, the bit that at least
  two of the three are, and gates of a word as `BitVec.majority l x y`; both are
  `Halo2.Binary` definitions. A
  binding states `Binding modulus x bits`, of a cell `x` of `s.cells`: the cell is
  `bits` as an integer, which is below the modulus. `BindSlices modulus cells n bits`
  states that of each cell of `cells` and the next `n` of `bits`, which are `n` bits
  for each cell.
- **Sequences of bits.** A sequence of `n` bits is a `BitVec n`, written with what
  Lean declares for one: `x ^^^ y`, `x.rotateRight k`, `x >>> k`, `x <<< k`,
  `x.extractLsb' k n` for the `n` bits from bit `k` on, and a constant as `0x1f#8`. A
  sequence that is the XOR of whole names, each rotated or shifted by its own amount,
  and of a constant is written as that, so name a word before a gadget rotates it. `s.slots k` is the slots from slot
  `k` on, and `s.deriveds k` the derived forms, as many as the type that Lean expects
  there has bits. `low +++ high` is the bits of `low` and then the bits of `high`,
  which is `high ++ low`. `words x` cuts a sequence into the words of an array, and
  `unwords v` is the bits of each word of an array in turn; an array that is neither
  another array nor one run of bits is written word by word, as `#v[…]`, with a line
  for each word if it does not fit on one line.
- **Comments.** A comment in `Constraints` gives the slots that are inputs, which
  nothing constrains.

A wire that a segment reads from outside it through no name is a field of its
structure named `outer wire`, and wires that pass through a segment unnamed, to a
segment inside it, are a field named after the field that takes them. A comment
on such a field says that the circuit does not name it there.

`transcribe` expands the templates and compares every gate, derived form, word
addition, binding, and input with the circuit, and `Transcription::binary` fails if
any differs.
The annotations therefore change how a transcription reads and how much of it is
shared, and never what it states.

To state the whole circuit of one witness, give the binary circuit the cells of the
arithmetic one: `Binary.Circuit slot derived (Circuit.binaryBound c)`, for the cells `c` of
which the arithmetic circuit is stated.

## Proving something about a transcription

For each instruction the circuit calls, prove that the regions it produced satisfy
the gadget's `Constraints` (see "How a gadget is stated"), and conclude its
`Contract` with `sound`. The modules under `Halo2/CI` do this for the fixtures, and
are the examples to copy.

### Reading a circuit by its fields

A proof reads a fact by the name of its field. With `c : Circuit.Cells F` and
`h : Circuit c instances`:

| What | Where |
| --- | --- |
| The region that the circuit entered as `b` inside the namespace `a` | `c.a.b : Region F` |
| The shape of that region | `h.a.b : Shape.«<shape>» c.a.b` |
| A gate or a lookup argument of it at an offset | `h.a.b.«<gate> @ <offset>»` and `h.a.b.«lookup<i> @ <offset>»` |
| A constraint of that gate | `h.a.b.«<gate> @ <offset>».«<constraint>»` |
| A value that the region fixes in its cell `x`, or an equality of `x` with an earlier cell of the same region | `h.a.b.«x»` |
| Its cell `x`, as a value | `Cell.«<shape>».«x» c.a.b` |
| What the circuit states of the namespace `a` | `h.a : Namespace.«a».Constraints c.a`, or `Component.«<component>».Constraints c.a` |
| An equality of `x` with a cell of another region, a constant, or an instance cell | `h.a.«b / x»`, or `h.«a / b / x»` (see "Equalities between regions") |
| A declared value | A field of `Circuit.witness c`, `Circuit.intermediate c`, or `Circuit.publicInputs instances` |

A check of one region takes its shape as its hypothesis, and gives the fields of a
gate to the `Constraints` of the library. For example, `swap` of
`Halo2/CI/MerkleChip/CondSwap.lean`:

```lean
theorem swap_contract {r : Region Fp} (h : Shape.«swap» r) :
    CondSwap.Swap.Contract (Cell.«swap».«copy a» r) (Cell.«swap».«witness b» r)
      (Cell.«swap».«swap» r) (Cell.«swap».«a_swapped» r) (Cell.«swap».«b_swapped» r) :=
  let g := h.«a' = b ⋅ swap + a ⋅ (1-swap) @ 0»
  CondSwap.Swap.sound ⟨g.«a check», g.«b check», g.«swap is bool»⟩
```

### Cells

The constraints of a gate are stated over `r.advice <column> <offset>` and
`r.fixed <column> <offset>`, and `Cell.«<shape>».«x» r` is a definition that unfolds
to one of those. The two are equal by definition, so `exact` accepts one for the
other, but `rw`, `ring`, and `norm_num` do not see through the name. Either `unfold`
the cell first, or state the fact in the form that is needed with
`have g : <statement> := h.«<gate> @ 0».«<constraint>»`.

A `Constraints` of the library is stated in the shape of the chip's gates, so a
field of a gate is a field of the `Constraints` by definition, or after a rewriting
that the check does.

### A run of fields: `each_field`

A region of many rows has a field for the gate of each row, `«<gate> @ 0»`,
`«<gate> @ 1»`, and so on, and the library states the same of every row at once, as
`∀ i < n, P i`. Lean cannot compute the name of a field from `i`. Import
`Halo2.Proofs.Reading`, split the statement into its cases with `interval_cases` (of
`Mathlib.Tactic.IntervalCases`), and read the field of each case with `each_field`:

```lean
  interval_cases i
  each_field g := h "lookup0 @ " 0 "" => exact lookup0_running g
```

In goal `k`, counted from zero, `each_field f := h "<before>" lo "<after>" => tac`
adds the hypothesis `f := h.«<before><lo + k><after>»` and runs `tac`. Several runs
are separated by commas, and `lo by s` counts in steps of `s`. For example, the
partial rounds of `Halo2/CI/PoseidonHash/Permute.lean`, where row `4 + j` holds the
constants of round `4 + 2 j`:

```lean
  each_field c0 := hs "round_" 4 by 2 " rc_0", c1 := hs "round_" 4 by 2 " rc_1",
      c2 := hs "round_" 4 by 2 " rc_2" =>
    exact Pow5.rc_eq c0 c1 c2
```

A name that the structure does not have is an error. Fields that are no such run,
as the `q_s2` cells of a `hash_to_point` shape, which are named after their value,
are listed one by one (`exacts [h.«…», …]`).

### Namespaces and components

Calls of an instruction that state the same share one component, so prove what the
instruction establishes once, over `Component.«<component>».Constraints n`, and
apply it to the field of every call. For example, `mul_contract` of
`Halo2/CI/EccChip/Mul.lean` takes `h : Component.«ecc.mul».Constraints n`, and
`Halo2/CI/EccChip/MulCircuit.lean` applies it to three calls of the circuit.

Calls that differ, as the levels of a Merkle path that each fix their own level
number, are variants of the component, `Component.«sinsemilla.merkle.hash_layer #1»`
and so on, each a type of its own. A lemma that has the same name under the type of
each variant, as `Component.«<component> #k».Constraints.contract`, is found as
`h.contract` whichever variant `h` is of.

### Equalities between regions

An equality that ties a cell to a cell of another region, to a constant, or to an
instance cell is a field of the `Constraints` of the lowest namespace that holds
both, or of the circuit. It is named after the later cell, by the path of its region
from that namespace and then the cell: `h.a.«b / x»` for the cell `x` of the region
`b` of `a`, and `h.«a / b / x»` if the other cell is outside `a`. It states that the
later cell equals the earlier. A second field for the same cell in one structure
gains the suffix ` (2)`, a third ` (3)`, and so on.

A copy states the cell that it was copied from, so following a value to where it was
loaded may take more than one equality. A `Constraints` takes `instances` exactly
when an equality with an instance cell is at or below it.

A contract over a region is stated over the cells of that region. A contract over a
component or over the circuit is stated over the cells that hold the inputs, and
rewrites with these equalities. For example, `commit_contract` of
`Halo2/CI/SinsemillaChip/Commit.lean`, with `hn` the `Constraints` of the component
`sinsemilla.commit`, has the contract of the addition region over its own cells, and
rewrites them into the outputs of the hash and of the multiplication:

```lean
  have add := add_contract hn.«M + [r] R»
  rw [hn.«M + [r] R / x_p», hn.«M + [r] R / y_p», hn.«M + [r] R / x_q», hn.«M + [r] R / y_q»]
    at add
```

### Lookups

The field `«lookup<i> @ <offset>»` of a shape states that there is a row of the
table that each input equals a word of, as an `All` of a short list. Take it apart
with `obtain ⟨f0, hmem, e0, -⟩ := h.«lookup0 @ 0»`, or apply `mem_of_lookup`,
`mem_fst_of_lookup`, or `mem_of_lookup₃` of `Halo2/Gadgets/Utilities/Sound.lean`,
which conclude that the inputs are in the table. `Circuit c instances` also has a
field `«lookup<i> disabled»` for each lookup argument, which states the same of the
rows where none of its selectors is enabled.

### Writing a check

1. In the transcription, find the shapes of the regions that the instruction
   produced, and the component or the namespace of the call.
2. For each shape, prove the contract of what the region computes from
   `h : Shape.«<shape>» r`. For a `hash_to_point` region, give `Columns.constraints`
   of `Halo2/Gadgets/Sinsemilla/HashToPoint.lean` the columns of the chip, the
   numbers of words of the pieces, and the gate, the lookup, and the `q_s2` cell of
   each row, as the modules that `scripts/ci/sinsemilla_gen.py` writes do.
3. For the call, take the `Constraints` of its component as the hypothesis, apply
   the lemmas of step 2 to its fields, and join them with its equalities into the
   `Constraints` of the gadget. Conclude with `sound`.
4. For an occurrence in the circuit, take `h : Circuit c instances`, apply step 3
   to the field of the call, and rewrite with the equalities of the circuit, so
   that the contract is over the cells that the circuit loads its inputs into.

State each lemma at the most local type that suffices, a shape and then a component
or a namespace, so that it applies to every region or call of that type.

## Proving that a transcription is satisfiable

The converse of a check: for every honest input, there are cells that satisfy
`Circuit c instances` and hold the outputs. The proof has three layers, as in
`Halo2/CI/LookupRangeCheck/Complete.lean` and `Halo2/CI/PoseidonHash/Complete.lean`,
which are the examples to copy. `Halo2/CI/MerkleChip/Complete.lean` and
`Halo2/CI/SinsemillaChip/Complete.lean` are the same for circuits of several
instructions: the regions are in `Regions.lean` beside each, and the modules that
spell the rows of a `hash_to_point` shape, or one variant of a component for each
level of a path, are generated (see "The generated modules and their scripts").
`Halo2/CI/EccChip/Complete.lean` has a module for each namespace of the circuit in
`Halo2/CI/EccChip/Complete/`, and proves its shapes of several hundred fields with
`for_fields`, without a generated module.

1. The gadget. For each instruction the circuit calls, `complete` of the library
   gives cell values that satisfy its `Gates` (its `Constraints`, where there is no
   `Gates`), with the outputs as values of the specification. Where the instruction
   has an `assignment`, `assignment_gates` or `assignment_constraints` states the
   same of those named cells.
2. The region. Import `Halo2.Proofs.Assigning`, define the region of each shape from
   its columns with `Region.ofColumns`, and prove the shape from the gadget's
   constraints. `Column.rows f` is the column that holds `f i` at the offset `i`,
   `Column.cells [a, b, c]` the column that holds those cells from offset zero, and
   `piecesColumn head s n mid tail` the column that holds a run of `n` rows from the
   offset `s` between two lists of cells. A
   cell of such a region at a literal column and offset is its value by definition:

   ```lean
   def rangeCheckRegion (zs : ℕ → Fp) : Region Fp := Region.ofColumns [Column.rows zs] []

   theorem rangeCheckRegion_shape {element : Fp} {f : ℕ → Fp}
       (h : LookupRangeCheck.RangeCheck.Constraints 10 6 false Table.«table_idx» element f) :
       Shape.«Witness element #1» (rangeCheckRegion f) := by
     constructor
     for_fields k < 6, "lookup0 @ " 0 "" => exact Lookup.lookup0.of_running (h.word k (by decide))
   ```

   The library has the steps from a gadget's constraints to the form of a gate that
   do not depend on the circuit: `isBool_of_mul` (`Utilities/Lemmas.lean`) for a
   Boolean check, `MulFixed.check_of_interp` (`Ecc/MulFixed/Assignment.lean`) for the
   `x`-coordinate of a window, and `AddWitness` (`Ecc/Add.lean`) with
   `AddWitness.holds_of_completeAdd` and `Mul.mulAdds_exists` for the cells beside a
   complete addition.

3. The tree. Build `Circuit.Cells` from the regions, in the order of the structure,
   and prove `Circuit c instances` from the shapes, the equalities between regions,
   and the field `«lookup<i> disabled»` of each lookup argument. State the theorem
   with the hypotheses of the gadgets' `complete` on the inputs, and conclude the
   cells that hold the inputs and the outputs.

### A run of fields: `for_fields`

After `constructor` on a goal that is a shape, each field is a goal named after it.
`for_fields k < n, "<before>" lo "<after>" => tac` closes the `n` goals
`«<before><lo + k><after>»`, running `tac` in each with the numeral `k` in the place
of the identifier `k`, so that one instance of a statement about every row proves
each. `lo by s` counts in steps of `s`, as for `each_field`. A name that no goal has
is an error, and so is a goal that `tac` does not close. Fields that are no such run
are proved one by one (`case «z_6» => …`).

## How a gadget is stated

Each instruction `Op` of a gadget has a module `Halo2/Gadgets/<Gadget>/<Op>.lean`
with these declarations.

- `Contract` is a proposition over the values of the instruction's input and output
  cells, named as the Rust API names them: what the caller must supply, and how the
  outputs then relate to the inputs. It states what the chip establishes and no
  more. Where a chip constrains nothing (a Sinsemilla hash that is `⊥`, an
  incomplete addition of equal points) or accepts more than one encoding, the
  contract says so.
- `Constraints` is a predicate in the shape of the chip's gates, over cell values or
  over functions from a row to a cell value. It mentions no region, column index, or
  name of a transcription.
- `sound : Constraints … → Contract …`.
- `Gates`, where `Constraints` takes the contract of a part in the place of its
  gates: the same with the gates and lookups of every part, so that it is what a
  region of the chip states. `Gates.constraints : Gates … → Constraints …`, and
  `Gates.sound : Gates … → Contract …`. `Mul`, `Mul.Overflow`,
  `MulFixed.BaseFieldElem`, `HashToPoint`, `Commit`, `Merkle.HashLayer`, and
  `Merkle.CalculateRoot` have one. For the other instructions `Constraints` is
  already what the gates state.
- `complete` concludes `Gates` (`Constraints`, where there is no `Gates`) for the
  cells of an honest prover, with the outputs as values of the specification. Its
  hypotheses are the inputs for which the chip can be satisfied, and say which are
  excepted: equal or opposite points of an incomplete addition, and a Sinsemilla
  hash that is `⊥`. Where `Contract` determines the outputs, `complete` takes
  `Contract` as its hypothesis, and `constraints_iff` states the two directions as
  one. Cells that are internal to the instruction are either bound by `∃`, or
  defined as the Rust assigns them (`assignment`, or definitions named after the
  cells, such as `Add.lambda`), with `assignment_gates` or `assignment_constraints`
  stating that they satisfy the gates, and `complete` following from it.

A proof about a circuit uses the contracts. For example, complete addition
(`Halo2/Gadgets/Ecc/Add.lean`):

```lean
def Contract (p q r : Fp × Fp) : Prop :=
  ∀ P Q : Point, p = coords P → q = coords Q → r = coords (P + Q)
```

Constants that a circuit fixes are hypotheses of a gadget: the window table of a
fixed base (`WindowTable`, or `IsWindowTable` for a table of numbers), and the
Sinsemilla generator table (`GeneratorTable`). Each can be proved of the numbers of a
circuit from a check that `decide +kernel` closes:

- `Ecc.MulFixed.Cert.isWindowTable` (`Halo2/Gadgets/Ecc/MulFixed/Sound/Cert.lean`): if
  `Cert.check c m t = true` then `t` is the window table of the base of the
  certificate `c`.
- `Sinsemilla.HashToPoint.Cert.generatorTable`
  (`Halo2/Gadgets/Sinsemilla/HashToPoint/Sound/Cert.lean`): if `Cert.check d = true` then
  the rows `Cert.rows d` are the generator table of the points `Cert.generators d`.

The gadgets take the order of the group, `q • B = 0`, as a hypothesis, which
`Pasta.q_nsmul` (`Halo2/Gadgets/Pasta/Order.lean`) proves of every point. A theorem
that uses it depends on one axiom beyond Lean's three, from a `native_decide` of
CompElliptic. `assert_axioms` (`Halo2/Proofs/Axioms.lean`) fails unless the theorems
it names depend on no other axiom. No file of the library declares an axiom, uses
`native_decide`, or leaves a proof as `sorry`.

A lookup table has two predicates, one for each direction. `sound` needs every row
of the table to be valid: `RangeTable K T` (every entry is below `2^K`) and
`GeneratorTable S T` (every row is a word and the coordinates of its generator).
`complete` needs the table to hold every row: `FullRangeTable K T` and
`FullGeneratorTable S T`. The table `rangeTable K` is both a `RangeTable K` and a
`FullRangeTable K`.

### The layout of a gadget's modules

`Halo2/Gadgets/<Gadget>/<Op>.lean` is the interface of the instruction. In reading
order, it has:

1. the description of the instruction;
2. `Contract`, `Constraints`, and `sound`, with their variants (`AnchoredContract`
   and `sound_anchored` of `Ecc/Mul.lean`, for example);
3. the corollaries of the contract that a user of the gadget applies, such as
   `Contract.canonical` and `Contract.anchored`; and
4. `Gates`, `Gates.constraints`, and `Gates.sound`, where there is a `Gates`, then
   `assignment_gates` or `assignment_constraints`, where the honest cells are
   named, and `complete`.

A module that states several instructions (`Sinsemilla/Merkle.lean`,
`Utilities/LookupRangeCheck.lean`, and others) has a namespace for each, laid out in
the same way.

Whatever exists only to state or to prove these is in modules under
`Halo2/Gadgets/<Gadget>/<Op>/`, which the interface module imports. The path of a
module says which direction it serves.

| Path | Holds |
| --- | --- |
| `<Op>/Defs.lean` | The definitions that the statements of the interface and the lemmas of either direction use, each with its description, and nothing else. A small definition that only the interface needs may stay in the interface module. |
| `<Op>/Lemmas.lean`, `<Op>/<Topic>.lean`, and `Common.lean` | Lemmas that the proofs of both `sound` and `complete` use. A module for a part of an instruction (`Ecc/Mul/{Incomplete,Complete,Overflow}.lean`, `Poseidon/Pow5/Gates.lean`) states the `Constraints` and the `Gates` of the part here. |
| `<Op>/Sound.lean`, or modules under `<Op>/Sound/` | What only the proof of `sound` uses, with the `sound` of each part. |
| `<Op>/Assignment.lean` | What only the proof of `complete` uses: the cells that the Rust assigns, as definitions, that they satisfy the gates, and the `complete` of each part. |

A module that several instructions of a gadget share is named in the same way, one
level up: `Ecc/Sound.lean` and `Ecc/Assignment.lean` beside `Ecc/Basic.lean`,
`Ecc/MulFixed/{Sound,Assignment}.lean` beside `Ecc/MulFixed/{Defs,Common,Table}.lean`,
and `Utilities/{Sound,Assignment}.lean` beside `Utilities/{Lemmas,Range}.lean`. A
topic that only one direction uses is under that direction's path: the certificates
of the fixed tables, `Ecc/MulFixed/Sound/Cert.lean` and
`Sinsemilla/HashToPoint/Sound/Cert.lean`, discharge hypotheses of `sound` only.
A lemma about the fields of `Constraints` is stated over those fields, not over
`Constraints`.

A module that exists only to prove a circuit unsound, by stating what the gates of an
instruction allow when the circuit omits a copy constraint that the interface assumes,
is named for the insecure circuit version and holds its declarations in a namespace of
the same name: `Ecc/Mul/InsecureUnanchored.lean`, for
`CircuitVersion::InsecureUnanchoredBase`. It imports the interface module instead of
being imported by it.

To know what an instruction claims, read `<Op>.lean` and, when there is one,
`<Op>/Defs.lean`: nothing in the other modules changes the meaning of `sound` or of
`complete`. A proof about a circuit imports the interface module, which gives it
every name beneath.

For example, `hash_to_point`:

| Module | Holds |
| --- | --- |
| `Sinsemilla/HashToPoint.lean` | `Contract`, `Constraints`, `sound`, and `Contract.canonical`; `Columns.constraints` and `Columns.contract`, the same of a region over the columns of a chip; and `Gates`, `Gates.constraints`, `Gates.sound`, `assignment_gates`, and `complete`. |
| `Sinsemilla/HashToPoint/Defs.lean` | `GeneratorTable`, `FullGeneratorTable`, `Row`, `Pieces`, `sumCells`, `message`, `runningSums`, `numWords`, and `hashWords`. |
| `Sinsemilla/HashToPoint/{Words,Lemmas}.lean` | Lemmas of both directions: the words of a message, the hash as a fold over them, and the words of a generator table. |
| `Sinsemilla/HashToPoint/Region.lean` | What `Columns.constraints` and `Gates` are stated with: `Columns`, the polynomials of the chip's gates over them (`Columns.Polys`, `Columns.InitialYQ`, and `Columns.RowGate`), the value of `q_s2` on each row of a message (`Columns.qOf`), and its pieces (`Columns.piecesOf`). |
| `Sinsemilla/HashToPoint/Sound/{Rows,Pieces,Region}.lean` | The lemmas of the proof of `sound`, and a lemma for each field of `Constraints` from the gates of a region. |
| `Sinsemilla/HashToPoint/Assignment.lean` | The cells of an honest region (`rowWords`, `rowXA`, `rowXP`, `rowLambda1`, `rowLambda2`, and `rowZ`), and that they satisfy the gates. |

An interface may give a second form of `sound` for the way a circuit lays the
instruction out. `Columns.constraints` and `Columns.contract` of
`Sinsemilla/HashToPoint.lean` are for a `hash_to_point` region of any chip and any
message: a circuit gives the columns of its chip, the numbers of words of the
pieces, and the gate, the lookup, and the `q_s2` cell of each row.
`CalculateRoot.Level.path` of `Sinsemilla/Merkle.lean` is `CalculateRoot.sound` for
a path given as a list of its levels, each over cells of its own.

Some modules are not the interface of an instruction, and hold what several gadgets
share: the `Spec.lean` of a gadget, `Ecc/Basic.lean`,
`Utilities/{Bits,Lemmas,Range}.lean`, `Poseidon/Constants.lean`, and
`Ecc/MulFixed/{Defs,Common,Table}.lean`, of which `Ecc/MulFixed/Defs.lean` is the
`Defs` module of the three fixed-base multiplications, with their `Sound` and
`Assignment` modules. `Utilities/Canonical/{Sound,Assignment}.lean` hold the two
directions of the canonicity check of a 255-bit decomposition, which no gadget of
the library makes and the Orchard circuit does. In `Ecc/Mul/Complete.lean`,
"complete" is the complete addition of the last rounds of the multiplication.

### What is covered

Every instruction of the table has `sound` and `complete`.

| Gadget | Instructions | `sound` checked against | Fixture proved satisfiable |
| --- | --- | --- | --- |
| `Ecc` | `WitnessPoint`, `WitnessPointNonId`, `Add`, `AddIncomplete`, `ConstrainEqual`, `Mul`, `MulFixed.FullWidth`, `MulFixed.BaseFieldElem`, `MulFixed.Short` | `EccChip` | `EccChip`, which calls every instruction, and `SinsemillaChip`, which calls `WitnessPointNonId`, `ConstrainEqual`, `Add`, and `MulFixed.FullWidth` |
| `Sinsemilla` | `HashToPoint`, `Commit`, `Merkle.HashLayer`, `Merkle.CalculateRoot` | `SinsemillaChip`, `MerkleChip` | `SinsemillaChip`, `MerkleChip` |
| `Poseidon` | `Permute`, `Hash` of two elements (P128Pow5T3) | `PoseidonHash` | `PoseidonHash` |
| `Utilities` | `LookupRangeCheck.RangeCheck`, `LookupRangeCheck.ShortRangeCheck`, `RunningSum.Decompose`, `CondSwap.Swap`, `CondSwap.Mux` | `LookupRangeCheck`, `EccChip`, `MerkleChip` | `LookupRangeCheck`, and `MerkleChip`, which calls `CondSwap.Swap` and `LookupRangeCheck.ShortRangeCheck` |

Not covered: `mul_sign`, `hash_to_point_with_private_init`, the `4_5B` lookup
variant, and Poseidon hashes of other lengths. `CondSwap.Mux` has no check, since
no fixture exercises it. The check of `Commit` takes the contract of its fixed-base
multiplication as a hypothesis.

Some gadgets of the Hinoki circuits are stated and not yet in the table, since no
fixture exercises them:

- `Ecc/AddCompact.lean` is the gate `complete Pallas addition` that
  `CompleteAddChip` and `CompleteCurveChip` configure for `add`. It has `sound` and
  `complete`, and its contract implies that of `Add`.
- `Utilities/Reduction.lean` is `ReductionConfig`: `Bits`, `Reduce`,
  `RequireBaseWords`, `BaseFromWords`, `BaseWords`, and `RequireNonzero`, over the
  parts `Carries` (`Utilities/Reduction/Carries.lean`) and `Canonical`
  (`Utilities/Reduction/Canonical.lean`). Each has `sound`. `Reduce`,
  `RequireBaseWords`, and `BaseWords` have `complete`; `Bits`, `BaseFromWords`, and
  `RequireNonzero` have `assignment_constraints` in its place, and `RequireNonzero`
  has no `Contract`: its `sound` concludes that the cell is not zero.
- `Ecc/CompleteCurve/Mul.lean` is the scalar multiplications of `CompleteCurveConfig`
  over checked bits: `MultiplyVariable` and `Multiply`, over the gates
  `SelectVariable` and `Window` (`Ecc/CompleteCurve/Mul/{SelectVariable,Window}.lean`).
  Each has `sound` and `complete`. `Multiply.sound` takes as the hypothesis
  `WindowTable` what the coefficients that the regions fix say of the generator.
  `Multiply.Cert.windowTable` (`Ecc/CompleteCurve/Mul/Sound/Cert.lean`) proves it of
  a table of numbers `t` and the generator with the coordinates `b`, if
  `Cert.check b c m t = true` for a certificate `c`.
- `Ecc/CompleteCurve/Sinsemilla.lean` is the Sinsemilla instructions of
  `CompleteCurveConfig`: `SinsemillaHash`, `Blind`, and `SinsemillaCommit`.
  `SinsemillaHash` has `sound` and `complete`. Its contract is not conditional on
  the hash: the hash of the message is a point, and the output holds it. `Blind` and
  `SinsemillaCommit` have a `Contract` and `sound` from the contracts of their
  parts, and neither `Constraints` nor `complete`.
- `Blake2b/` and `Blake3/` are the hash functions that the BLAKE2b chip and the
  BLAKE3 gadget compute in a binary circuit. Neither has an interface module, a
  `Contract`, `sound`, or `complete`. `Spec.lean` is the specification, and
  `Words.lean` the same functions over machine words, with the operations in the
  order in which a circuit computes them. `Steps.lean` gives the functions of
  `Words.lean` from the equations of the steps that a binary transcription names,
  and `Message.lean` gives the blocks and the hash of the specification from the
  words in which the circuit holds the message. `Blake2b/Range.lean` bounds the
  words and the hash of BLAKE2b.

## Adding a gadget or an instruction

1. Write `Halo2/Gadgets/<Gadget>/<Op>.lean` with `Contract`, `Constraints`,
   `sound`, and `complete`, and with `Gates`, `Gates.constraints`, and `Gates.sound`
   if `Constraints` takes the contract of a part in the place of its gates. Put what
   only states or proves them in modules under `Halo2/Gadgets/<Gadget>/<Op>/`: what
   both directions use in `Defs.lean`, `Lemmas.lean`, or a module named after its
   topic, what only `sound` uses in `Sound.lean` or under `Sound/`, and the honest
   cells with what only `complete` uses in `Assignment.lean` (see "The layout of a
   gadget's modules"). Begin each file as "Modules" shows.
2. If no fixture exercises the instruction, add a stored-transcription test for a
   test circuit that does, next to the tests listed below, and regenerate.
3. Prove the contract from the fixture's shapes in `Halo2/CI/<Fixture>/<Op>.lean`,
   and for one occurrence from the fixture's `Circuit` alone, so that the equalities
   between regions are checked too (see "Writing a check").
4. Add the instruction to the tables in this file.

## How the library is checked against the Rust

The check has two halves, and both run in CI.

1. `cargo test` renders each test circuit, and fails if a rendering differs from
   the fixture in this directory.
2. The `Lean library` workflow (`.github/workflows/lean.yml`) runs
   `scripts/ci/regenerate.py --check`, which fails if a generated check module is
   not what its fixture renders to. It then runs `lake build --wfail`, which fails
   if a proof under `Halo2/CI` does not hold of its fixture, or if any module
   raises a warning. Last, it fails if a module has `sorry`, `native_decide`, or an
   `axiom`.

| Fixture | Rust test of `halo2_gadgets` | Circuit |
| --- | --- | --- |
| `Halo2/CI/EccChip/Transcription.lean` | `ecc::tests::test_ecc_chip_fixed_against_stored_transcription` | `MyEccCircuit`, `CircuitVersion::AnchoredBase` |
| `Halo2/CI/SinsemillaChip/Transcription.lean` | `sinsemilla::tests::test_sinsemilla_chip_against_stored_transcription` | `MySinsemillaCircuit` |
| `Halo2/CI/MerkleChip/Transcription.lean` | `sinsemilla::merkle::tests::test_merkle_chip_against_stored_transcription` | `MyMerkleCircuit` |
| `Halo2/CI/PoseidonHash/Transcription.lean` | `poseidon::pow5::tests::test_poseidon_hash_against_stored_transcription` | `MyHashCircuit<OrchardNullifier, 3, 2, 2>` |
| `Halo2/CI/LookupRangeCheck/Transcription.lean` | `utilities::lookup_range_check::tests::test_lookup_range_check_against_stored_transcription` | `MyLookupCircuit` |

One module of `Halo2/Gadgets` is generated and checked in the same way:
`Halo2/Gadgets/Poseidon/Constants.lean` holds `ROUND_CONSTANTS`, `MDS`, and
`MDS_INV` of `halo2_poseidon/src/fp.rs`, and the test
`fp::tests::test_against_stored_lean_constants` of `halo2_poseidon` fails if its
rendering of them differs from the file.

### Regenerating

From the repository root, after a change to the transcriber, to a chip, or to a
test circuit:

```text
CIRCUIT_TEST_GENERATE_NEW_DATA=1 cargo test --release -p halo2_gadgets stored_transcription
python3 lean/scripts/ci/regenerate.py
```

The first command rewrites the fixtures. `CIRCUIT_TEST_GENERATE_NEW_DATA` also
rewrites the stored proofs and verifying keys of any other test the filter matches,
so keep the filter. The second command rewrites the check modules that are generated
from the fixtures, and can be run from any directory. Then run `lake build` (see
"Building"): a proof that does not hold of a regenerated fixture fails there.

After a change to the Poseidon constants of `halo2_poseidon/src/fp.rs`:

```text
POSEIDON_GENERATE_LEAN_CONSTANTS=1 cargo test -p halo2_poseidon lean_constants
```

With `POSEIDON_GENERATE_LEAN_CONSTANTS` set to any value, the test writes
`Halo2/Gadgets/Poseidon/Constants.lean`.

### The generated modules and their scripts

Most checks are written by hand. A module is generated where it spells what only
the fixture knows: the numbers of a window table, the columns of a chip and the
numbered names of the cells of a shape, and one theorem for each level of a Merkle
path, each of which is a component variant of its own. A proof that a fixture is
satisfiable has a generated module for the same things, in the other direction.

| Script | Writes | Holds |
| --- | --- | --- |
| `scripts/ci/mulfixed_gen_tables.py` | `Halo2/CI/EccChip/MulFixedTables.lean` | The window tables that the shapes of the three fixed-base multiplications fix, as lists of numbers. |
| `scripts/ci/mulfixed_gen_tables.py` | `Halo2/CI/SinsemillaChip/MulFixedTable.lean` | The window table that the shape of the fixed-base multiplication of the commitment fixes. |
| `scripts/ci/sinsemilla_gen.py` | `Halo2/CI/SinsemillaChip/HashRows.lean` and `Halo2/CI/SinsemillaChip/CommitHashRows.lean` | For one `hash_to_point` shape each: the columns of its chip (`chip`), the gate, the lookup, and the `q_s2` cell of every row (`gates`, `q_s2`), and `constraints` and `contract`, by `Columns.constraints` and `Columns.contract` of the library. |
| `scripts/ci/sinsemilla_gen.py` | `Halo2/CI/MerkleChip/HashToPointRows.lean` | The same for the `hash_to_point` shapes of the two chips of the fixture, in the namespaces `Chip1` and `Chip2`. |
| `scripts/ci/sinsemilla_gen.py` | `Halo2/CI/SinsemillaChip/HashRegion.lean`, `Halo2/CI/SinsemillaChip/CommitHashRegion.lean`, and `Halo2/CI/MerkleChip/HashToPointRegion.lean` | The converse, for the shapes of the module of rows of each: `region`, a region with given cells in the columns of the chip, and `region_shape`, that it has the shape when its columns satisfy `HashToPoint.Gates` of the library. |
| `scripts/ci/merkle_gen.py` | `Halo2/CI/MerkleChip/Levels.lean` | `layer_<k>`, the contract of the `hash_layer` of each level of the path, and `levels`, `level`, and `level_next`, which state the path as a list of its levels. |
| `scripts/ci/merkle_gen.py` | `Halo2/CI/MerkleChip/LevelRegions.lean` | The converse: `layerCells_<k>` and `layerCells_<k>_constraints`, the cells of the `hash_layer` of each level and the `Constraints` of its variant from `Merkle.HashLayer.Gates` of the library, and `pathCells` and `pathCells_constraints`, the same of the component of the path. |
| `scripts/ci/regenerate.py` | Everything above, by running each generator. | |
| `scripts/ci/common.py` | Nothing: the readers of a transcription that the generators share. It is not run on its own. | |

The scripts need only Python 3 and its standard library, and each docstring says
what the script reads, what it finds in the fixture, and what it writes.

- Every script but `common.py` takes `--check`: it then writes nothing, names each
  generated file that is not what its fixture renders to, and exits with 1 if there
  is one.
- A generator exits with 2 and a message when a fixture does not have what it
  expects.
- A generated module names its script on its first line, and `.gitattributes` at
  the root of the repository lists the generated modules. Every other module under
  `Halo2/CI` but `Transcription.lean` is written by hand.
- A script deletes nothing. `regenerate.py`, with or without `--check`, fails and
  names every module whose first line names a generator that does not render it:
  delete that file.
- `mulfixed_gen_tables.py` checks nothing about the tables it copies. That a table
  is the window table of a base is the hypothesis `IsWindowTable` of the theorems
  that use it. The tests `test_circuit_*_tables` of `halo2_gadgets`
  (`src/ecc/chip/constants.rs`) check that property in Rust, of the tables that the
  test circuit loads.

### When a regenerated fixture breaks a hand-written check

A hand-written check names fields, shapes, gates, and cells of the fixture. If a
change renames one, the proof fails at the line that names it, with an error that
the structure has no such field or that the name is unknown. Open
`Transcription.lean`, find the structure (`Shape.«…»`, or the `Constraints` of the
namespace), and read the new name from it. A numbered name, as `Shape.«swap #1»`,
the gate `«Decomposition check #1»`, or the cell `«x_a #51»` of a `hash_to_point`
shape, changes when the number of earlier items of that name changes.
