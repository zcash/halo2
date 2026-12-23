# Lean library for halo2 circuits

`halo2_proofs::dev::lean` transcribes a halo2 circuit to Lean. This library,
`Halo2`, is what a proof about such a transcription builds on.

| Path | What it is |
| --- | --- |
| `Halo2/Proofs/Prelude.lean` | The definitions every transcription is stated with, such as `Region`, `All`, and `IsBool`. It is the one module a transcription imports, and it imports nothing. |
| `Halo2/Proofs/Reading.lean` | The tactic `each_field`, which reads a run of fields of a transcription whose names differ in one number. |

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
`lake build Halo2.Proofs.Prelude`.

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

For example, the conditional swap of a circuit that computes a Merkle path (comments omitted):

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
