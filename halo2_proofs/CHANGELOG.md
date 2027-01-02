# Changelog
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to Rust's notion of
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
### Added
- A Lean library in `lean/` of this repository, whose module
  `Halo2.Proofs.Prelude` holds the declarations that the transcriptions of
  `halo2_proofs::dev::lean` are stated with, and whose module
  `Halo2.Proofs.Reading` holds the tactic `each_field`, which reads a run of
  fields of a transcription, and whose module `Halo2.Proofs.Assigning` holds
  what a proof that a transcription is satisfiable builds a region with. See
  `lean/README.md`.
- A feature flag `unstable-binary-circuits`, off by default, under which a
  circuit can have a binary circuit whose bits are bound to its advice cells.
  What it enables can change in any release.
  - `circuit::binary` holds what a gadget builds a part of a binary circuit
    with: `Segment`, `AssignedBits`, `PassedBits`,
    `WordAdditions`, and `BinaryWire`. It also holds what a backend receives
    the part through: `SegmentAssignment`, which `BinaryCircuitBuilder`
    implements, and the `BinaryCircuit` that the builder builds.
  - `Layouter::assign_segment` builds a segment: a computation from the inputs
    that the call declares to the outputs that its body returns. An input is
    a cell as a `binary::Word` (`binary::cell`), a word that no
    cell holds (`binary::witness`), or an output of an earlier segment
    that `binary::input` names. The inputs and the outputs are arrays or
    tuples of these, and each keeps its arrangement, as bits, a
    `binary::Word`, words, or a `binary::ByteString`, as those of a nested
    segment do. A segment reads no bit of another
    segment but its inputs: an operation that is given one returns an error.
    An output of an earlier segment that is an input is those bits
    themselves, so it passes between segments as a cell is copied between
    regions, and at no cost. Outside a segment an output is a handle, which
    gives no bit of it: an `AssignedBits` for an output that `binary::placed`
    names, which has slots, or a `PassedBits` for one that `binary::output`
    names, which has none, costs nothing, and is only an input of later
    segments.
  - `binary::Word` is an integer of a fixed number of bits, and
    `binary::ByteString` a sequence of bytes. Bits are no integer, and an
    integer has no bit order: `from_bits` names the `binary::BitOrder` in
    which it reads bits, and `to_bits` the order in which it writes them, as
    a `binary::BitString`. A byte string becomes words, and words a byte
    string, by the values of the bytes, in a `binary::ByteOrder`, with no
    bit order. The operations
    on integers take words: `Segment::add_words`, `Word::xor`, and
    `Word::rotate_right`.
  - `Segment::nest` builds a nested segment, which names an operation, its
    inputs, and its outputs. Its body reads its inputs and what it builds, and
    the segment around it reads its outputs: an operation that is given any
    other wire returns an error.
  - `Region::assign_advice_from_words` assigns an `AssignedBits` that is
    words to advice cells, a word each, for words of at most `F::CAPACITY`
    bits. Each cell is constrained to equal its word. A byte string or bits
    reach cells as the words that the body of the segment makes of them.
  - `plonk::Error::BinaryCircuitUnsupported`, which a layouter that does not
    support binary circuits returns from `assign_segment` and from
    `assign_advice_from_words`, as the layouters of the floor planners of this
    crate do; and `plonk::Error::BinaryCircuit`, for an operation of a binary
    circuit that is given operands that it cannot take.
  - `MockProver` checks a circuit that has segments under a layout of its own,
    which does not consult the floor planner of the circuit and gives each
    region rows of its own. It computes every bit that a gate defines and
    every cell that is assigned from bits, and `MockProver::verify` reports
    `VerifyFailure::SegmentShapeMismatch` when a segment differs between
    `without_witnesses()` synthesized as key generation does and the circuit
    synthesized as proving does, and `VerifyFailure::SegmentInputOutOfRange`
    when a cell that a segment takes as an input holds a value that is not
    an integer of the width of the input. Exhaustive matches on
    `VerifyFailure` must handle the new variants when the feature is enabled.
- Under `unstable-binary-circuits`, `dev::lean::transcribe` also builds the
  binary circuit of the segments that a circuit assigns with
  `Layouter::assign_segment`, in the same pass. `dev::lean::Transcription::binary`
  returns it as a `dev::lean::binary::BinaryTranscription`, whose `to_lean`
  renders it as a Lean module that imports
  `dev::lean::binary::BINARY_PRELUDE_MODULE`, the module
  `Halo2.Proofs.BinaryPrelude` of the Lean library. For a circuit with a binary
  component, `dev::lean::Transcription::to_lean` also declares the structures of
  the cells that the binary circuit binds, each read by its path through the
  regions, and `dev::lean::binary::JoinedCircuit` renders the module that states
  the whole circuit, of the two.
- `MockProver::verify` reports `VerifyFailure::CellBeforeRegion` when a gate
  requires a local cell at a negative offset. Exhaustive matches must handle
  the new variant.
- `MockProver::verify` reports `VerifyFailure::RegionShapeMismatch` alongside
  other failures when the shape of a circuit depends on its values: when the
  region count, assignments, selector enables, or the cells that a region
  refers to differ between `without_witnesses()` synthesized as key generation
  does and the circuit synthesized as proving does. Key generation computes
  the fixed values and no advice or instance value, and proving computes the
  advice and instance values and no fixed value. Names, witness values, and
  assignment order within a region are not compared.
  Exhaustive matches on `VerifyFailure` must handle the new variant.
- `MockProver::verify` reports `VerifyFailure::TableColumnNotAssigned` once for
  each lookup table column used by a lookup that is not assigned in every
  usable row. An explicitly loaded all-zero table is valid. Exhaustive matches
  on `VerifyFailure` must handle the new variant.
- `MockProver::verify` checks the advice cells that the input expressions of a
  lookup read where a region enables the lookup, as it does for a gate: the
  region must assign them. An unassigned input is reported as
  `VerifyFailure::CellNotAssigned`. A lookup constrains its inputs as one
  tuple, so a selector on one of them makes the region read all of them. A
  lookup input that requires a cell before the start of its region is reported
  as `VerifyFailure::CellBeforeRegion`.
- `VerifyFailure::RegionAbandoned`, which `MockProver::verify` reports for a
  region whose closure returned an error that the circuit did not return from
  its synthesis.
- `MockProver::verify` reports inconsistent lookup table assignments, with
  the table as a `dev::metadata::Table`:
  - `VerifyFailure::TableCellAssignedMultipleTimes` for a table that assigns
    one of its cells more than once.
  - `VerifyFailure::TableColumnOffsetNotAssigned` for a table that assigns a
    column at some offset, and not at every offset before it.
  - `VerifyFailure::TableColumnLengthsDiffer` for a table whose columns have
    different lengths.
  - `VerifyFailure::TableColumnAssignedInMultipleTables` for a table column
    that more than one table assigns.
- `VerifyFailure::RegionOffsetOutOfRange`, which `MockProver::verify` reports
  for a region that uses an offset of `2^31` or more, when the floor planner
  places the region. `MockProver::run` returns the error of a floor planner
  that does not.
- `VerifyFailure::RegionFootprintsOverlap`, which `MockProver::verify` reports
  for a cell or a selector that is in the footprints of two regions, and for a
  cell in the footprint of a region that was assigned outside any region. The
  footprint of a region is the cells that it assigns, the selectors that it
  enables, and the cells and the selectors that the gates and the lookups it
  uses read there. Exhaustive matches on `VerifyFailure` must handle the new
  variant.
- `VerifyFailure::RegionNotPlaced`, which `MockProver::verify` reports for a
  region that the circuit requests and that is not among the regions that the
  floor planner placed. Exhaustive matches on `VerifyFailure` must handle the
  new variant.
- `VerifyFailure::EqualityOnUnassignedCell`, which `MockProver::verify` reports
  for an equality constraint, or a constraint to a constant, on a cell that was
  never assigned. Exhaustive matches on `VerifyFailure` must handle the new
  variant.
- `dev::metadata::Lookup`, which identifies a lookup by its index, and
  `dev::metadata::CellUser`, a gate or a lookup.
- `circuit::Layouter::{declare_value, declare_instance}` declare which cells
  and instance cells hold the protocol-level values a statement about the
  circuit is about. A declaration constrains nothing and places nothing, and
  both methods do nothing by default, so existing `Layouter` implementations
  are unaffected. The name and the cells are given as closures that the
  default implementations never call. `NamespacedLayouter` and `dev::TracingFloorPlanner` forward
  them.
- `circuit::Layouter::declare_intermediate` declares which cells hold an
  intermediate value: one a circuit computes from its witnesses and public
  inputs, such as the output of a hash. Like `declare_value` it constrains
  nothing and does nothing by default. `dev::lean::Transcription` records
  these, and `to_lean` renders them as an `Intermediate` structure.
- `dev::lean::transcribe` runs a circuit's `configure` and synthesizes it once,
  as key generation does and without invoking its floor planner, returning a
  `Transcription`: the constraints and the logical layout of the circuit, by
  region index and offset, with the annotations supplied through the assignment
  API and the values the circuit fixes. A `Transcription` can only be rendered.
- `dev::lean::Transcription::to_lean` renders a transcription as a Lean module
  that imports `dev::lean::PRELUDE_MODULE`, a module of the Lean library in
  `lean/` of this repository. The rendering is a module of Lean's module system:
  it begins with `module`, imports the prelude with `public import`, and declares
  everything in one `@[expose] public section`, so a module that imports it can
  name every declaration and unfold every definition. Each region has its own
  cells, so no row exists
  outside a region. Each gate is a `Prop`-valued structure over a
  region's cells and an offset, named after the gate, with one field per
  constraint, named after the constraint, stating that its polynomial is zero.
  Each table is a list of its rows, and each lookup argument a `Prop` stating
  that its inputs are in a row of its table. Selectors are not cells: a gate
  guarded by one simple selector is rendered without it, and any other
  constraint is given the selector values at the offset it applies at. A
  region applies a constraint where `MockProver` holds the region to it: where
  the selectors it enables and the fixed cells it assigns switch it on. A
  constraint that is a Boolean or range check, `x * (1 - x) * ...`, is
  stated as `IsBool x` or `InRange n x`, which unfold to the same polynomial.
  Each assigned cell is a function named after its annotation. Everything
  else the rendering states is a field of a structure, named after what it
  states, so that a proof reads a fact by name:
  - Regions that render identically share one shape, a `Prop`-valued structure
    with a field per value or equality the region gives one of its cells, named
    after the cell, and a field per gate or lookup argument applied at an
    offset, named `«<gate> @ <offset>»`.
  - Gates, constraints, tables, shapes, and the cells of a shape are named
    after their annotations. The first of a name has it as written and each
    later one gains a ` #k` suffix, counted from one among the items of that
    name in the same scope, so that no name depends on an item of another name.
  - Gates of one name that state the same, as those of a chip configured twice
    on the same columns do, share one definition, whichever selector enables
    each; those of one name that differ are numbered as variants. A region
    applies a shared definition where it applies any of its gates, so regions
    of the two configurations share their shapes.
  - The regions form a tree under the namespaces the circuit entered them in.
    Each namespace is two structures: `Cells`, with a field per region and per
    namespace directly in it, named after its annotation, and `Constraints`, a
    `Prop` over those cells alone with the same fields, each the shape of a
    region or the `Constraints` of a namespace. Children of one node that share
    a name gain a ` #k` suffix, counted among them. A namespace that holds
    exactly one region or namespace has no structures: that child takes its
    place and its name, so a chain of such namespaces is one field, named after
    the outermost. A namespace whose annotation gives a `circuit::ComponentId`
    is named after the component, as `Component.<component>.Cells`, and any
    other after its own name, as
    `Namespace.<name>.Cells`. Namespaces of one component, or else of one name,
    that state the same share one definition, so the calls of a gadget that
    identifies itself have one type of cells wherever they are; those that
    differ are numbered as variants, the first with the bare name. The circuit
    as a whole is the two structures of the root, `D.Cells` and `D`, the second
    over its cells and the instance cells.
  - One field is stated for each declared equality, fixed value, or constant
    that joins two values not already joined, so that one declared more than
    once, in either direction, or implied by those before it is stated once.
    The field is for the later of the two cells in synthesis order and states
    that it equals the earlier, or the constant or instance cell. It is in the
    shape if the region declares it of its own cells, named after the cell, and
    otherwise in the lowest namespace that holds both cells, named by the path
    of the cell from there, as `«<region> / <cell>»`.

  `dev::lean::RenderError` reports a circuit whose logical layout does not
  determine what to state: one with a constraint that reads a cell before the
  start of its region, or that constrains the rows where nothing switches it
  on, one with a fixed or table value that is unknown or that was assigned
  values that differ, and one whose annotations would give two Lean
  declarations the same name, or make a field or a namespace hide a name its
  structures refer to.
- `dev::lean::Transcription` records the values a circuit declares with
  `Layouter::{declare_value, declare_instance}`, and `to_lean` renders them as
  an interface to the circuit: a `Witness` structure with one field per
  declared value and a `PublicInputs` structure with one field per declared
  instance cell, each with a definition reading its fields from the circuit's
  cells. A value of one cell is a field element, of up to four a tuple, and of
  more a `Vector`.
- Under `unstable-binary-circuits`, the construction of a binary circuit can
  name its parts for developer tooling. `BinaryCircuitBuilder::push_namespace`
  and `BinaryCircuitBuilder::pop_namespace` hold what an operation builds,
  `BinaryCircuitBuilder::annotate_wires` names a sequence of wires that an
  operation defines, and `BinaryCircuitBuilder::annotate_input_wires` names
  one that is an input of an operation. A builder records the names only after
  `BinaryCircuitBuilder::with_annotations`, and any other builder evaluates
  none. The circuit, and so its key digest, is the same either way.
- `halo2_proofs::dev::MockProver::run_with_lies` runs a circuit and tells it
  lies, and `MockProver::verify` then succeeds only if the constraints accept
  them. A `halo2_proofs::dev::Lie` is about one advice cell and says what
  replaces the value that the circuit computes for it: `Lie::followed` is a lie
  that the circuit computes every later value from, and `Lie::overridden` is one
  that only the cell holds. `MockProver::advice_sites` lists the cells that can
  be replaced, as `halo2_proofs::dev::AdviceSite`, and `MockProver::lied`
  reports whether every lie was told.
- `halo2_proofs::circuit::Region::assign_composite_advice` assigns one value
  across several advice cells, in the order in which the cells are given, and
  returns them as an array. `Region::assign_composite_advice_slice` assigns a
  number of cells that is not known at compile time, and returns them as a
  vector. Each cell is a `halo2_proofs::circuit::CompositeCell`.
  `halo2_proofs::circuit::CompositeAnnotation` describes the value, and names
  its type with `CompositeAnnotation::value_type`.
- `halo2_proofs::circuit::layouter::RegionLayouter::composite_advice` and
  `halo2_proofs::plonk::Assignment::composite_advice` tell a backend of a value
  that a region assigns across several advice cells. Both are provided methods
  that do nothing.
- `halo2_proofs::dev::MockProver::advice_sites` lists such a value before its
  cells. `Lie::followed` about one replaces the whole value.
  `MockProver::sweep_lies` returns a `halo2_proofs::dev::SweptLies`, which holds
  the groups of cells, and the groups of such values whose type the circuit
  names, each with a `LieOutcome`.
- `halo2_proofs::dev::MockProver::sweep_lies` lies about cells of every group of
  advice cells that a circuit assigns alike, in both kinds, and returns each
  group, as a `halo2_proofs::dev::SiteGroup`, with what the constraints made
  of the lies of each kind, as a `halo2_proofs::dev::SweepOutcome` of two
  `halo2_proofs::dev::LieOutcome`.
  `halo2_proofs::dev::Replacements` says what replaces a value: a field
  element by default, and a value of a type that the circuit names with
  `CellAnnotation::cell_type` as `Replacements::for_value` says for that name.
  The sweep panics at a value that nothing replaces.
- `halo2_proofs::circuit::layouter::RegionLayouter::replaces_advice` and
  `halo2_proofs::plonk::Assignment::replaces_advice`, through which a region asks
  its backend what replaces a value, of a type that it names as a
  `halo2_proofs::circuit::ValueType`. Both return `None` by default.

### Changed
- **Breaking change:** `halo2_proofs::circuit::Region::assign_advice` requires
  the type of the value to be `'static`.
- **Breaking change:** `VerifyFailure::CellNotAssigned` names the gate or the
  lookup that reads the cell. Its `gate: metadata::Gate` field is now
  `user: metadata::CellUser`, and its `gate_offset` field is now
  `user_offset`. `CellUser` converts from a `(usize, &str)` gate index and
  name, as `metadata::Gate` does.
- When a gate reads blinded advice, `MockProver` reports `ConstraintPoisoned`
  unless the poisoned term is masked independently of advice and instance
  values. A witness or public input that happens to be zero no longer hides it.
- `MockProver::verify` checks gate advice reads against assignments by the
  region using the gate. An adjacent region's write or an implicit zero does
  not count; a term disabled by a known zero fixed coefficient or selector
  does not require its advice inputs to be assigned. A region that assigns
  only a nonzero fixed coefficient of a gate uses the gate, and must assign
  the advice cells that the gate reads there.
- `MockProver::verify` no longer reports `VerifyFailure::CellNotAssigned` for
  a fixed cell that a gate reads and its region did not assign. Such a cell is
  zero, and is the region's own.
- **Breaking change:** `plonk::Assignment::assign_advice` now takes the logical
  destination `Cell` and `copied_from: Option<Cell>` in addition to the physical
  column and row. `circuit::layouter::RegionLayouter::assign_advice` now takes
  `copied_from: Option<Cell>`. Implementations and forwarding wrappers must pass
  this metadata unchanged; ordinary, constant, and instance assignments use
  `None`. The gadget-facing `Region` and `AssignedCell` APIs are unchanged, and
  copy constraints must still be applied separately.
- `MockProver::verify` now reports `VerifyFailure::CellAssignedMultipleTimes`
  once per advice or fixed cell written repeatedly by one owner, including
  writes of the same value. The owner of a cell is a `dev::metadata::CellOwner`:
  the region that writes it, lookup-table regions included, or `OutsideRegion`
  for a fixed cell that a floor planner assigns outside any region (a constant
  that it places, or the padding of a lookup table). An explicit
  `AssignedCell::copy_advice` onto its own cell within the owning region is
  exempt only when the value is unchanged.
  This is a development check only; proof generation and verification are
  unchanged.
  Downstream exhaustive matches on `VerifyFailure` must handle the new variant.
- **Breaking change:** the rendering methods of
  `dev::circuit_fixture::CircuitFixtureRecorder` (behind the
  `unstable-circuit-fixtures` feature flag) now require `F: PrimeFieldBits`
  instead of `F: PrimeField`.

### Fixed
- `MockProver::run` returns `Error::BoundsFailure` for a `k` above 30, whose
  rows it cannot index.
- `dev::circuit_fixture::CircuitFixtureRecorder` renders each field element as
  the decimal of its canonical value. It read the bytes of
  `PrimeField::to_repr` as little-endian, and so rendered every value of a
  field whose representation is big-endian as a different number.

## [0.4.2] - 2026-11-26
### Added
- Default-enabled `glv` feature flag that enables `pasta_curves/glv` for MSM
  optimisations.

### Changed
- Verifier MSM evaluation and public instance commitments try the curve's
  variable-time MSM hook before the generic signed-Booth implementation.
  Witness-bearing prover MSMs retain the existing implementation.
- Verification batches multi-opening denominators into one inversion and avoids
  redundant IPA coefficient and MSM allocations. Batch verification applies
  random weights during coefficient generation and coalesces commitment terms
  once before the final MSM.
  - **Breaking change:** The `Unpin`, `UnwindSafe`, and `RefUnwindSafe` auto
    trait impls for `poly::commitment::{MSM, Guard}` and `plonk::SingleVerifier`
    now have stricter bounds on the curve's base field and its `PrimeField::Repr`,
    due to cached field representations and buffered terms. `Guard`'s `Unpin`
    and `UnwindSafe` impls additionally require the corresponding trait on the
    affine curve type `C`. The `UnwindSafe` and `RefUnwindSafe` impls for
    `poly::multiopen::VerifierQuery` also now require `RefUnwindSafe` on
    `<C::Base as PrimeField>::Repr`.
    Generic downstream code relying on the previous bounds may need updating.
    The impact is considered negligible: these verification objects are normally
    constructed and consumed without pinning or crossing a `catch_unwind`
    boundary, and neither initialization nor ordinary verification requires
    these traits. The concrete `pasta_curves` implementations retain all of
    these traits, and `Send` and `Sync` are unchanged.

## [0.4.1] - 2026-10-26
### Changed
- `halo2_proofs::arithmetic::best_multiexp` now uses signed Booth recoding to
  reduce its Pippenger bucket count. It computes each scalar's canonical
  representation once per MSM rather than once per window, and derives its
  window schedule from that representation instead of assuming a 256-bit
  scalar.
- `halo2_proofs::plonk::verify_proof` now computes instance commitments
  directly from their supplied Lagrange coefficients, without zero-padding to
  the evaluation domain, and batch-normalizes them when verifying at least
  four commitments.
- `halo2_proofs::plonk::create_proof` now commits directly to the supplied
  instance values instead of zero-padding them to the evaluation domain first.
- `halo2_proofs::arithmetic::best_multiexp` now uses serial window
  accumulation when only one worker is available.

## [0.4.0] - 2026-09-29
### Added
- `halo2_proofs::plonk::VerifyingKey::dump_vesta_lean_fixture_honest_with_proof_bytes`
  and `dump_vesta_lean_fixture_match_only_with_proof_bytes` (behind the
  `unstable-verifier-fingerprint` feature flag): as the existing exporters,
  additionally given the proof byte string the verifier consumed, which the
  fixture then carries hex-encoded as `capturedProofHex`. The exporter checks
  that re-serializing the recorded proof reads (`write_point`, `write_scalar`,
  in read order) reproduces the supplied bytes exactly, so the emitted typed
  proof is their canonical parse. This lets a consumer check its own
  proof-string decoder against the bytes the deployed verifier read.
- Every Lean fixture the `unstable-verifier-fingerprint` exporters emit now
  carries `capturedPinnedKeyDescription`: the exact compact `Debug` rendering
  of the pinned verifying key that `VerifyingKey::from_parts` hashes into
  `transcript_repr`. The exporter re-hashes it and checks the scalar before
  emitting, so a consumer can recompute the key digest and read the pinned
  fields instead of trusting the captured scalar.
- `halo2_proofs::circuit::AssignedCell::evaluate_vartime`
- `halo2_proofs::circuit::Value::evaluate_vartime`
- `halo2_proofs::plonk::Assigned::evaluate_vartime`

### Changed
- The minimum supported Rust version is now 1.88.
- Migrated to `ff 0.14`, `group 0.14`, `rand_core 0.10`, `pasta_curves 0.6`.
- `halo2_proofs::plonk::create_proof` now has an `R: rand_core::Rng` bound,
  replacing the deprecated `rand_core::RngCore`. `Rng` is the infallible half
  of the new fallible RNG interface, so a fallible source such as
  `getrandom::SysRng` must be wrapped in `rand_core::UnwrapErr` (which panics
  on failure, matching the old `rand_core::OsRng` behaviour).
- The `batch` feature flag now enables an optional `rand` dependency with its
  `sys_rng` feature, instead of `rand_core/getrandom`.
- The following APIs now have a `pasta_curves::arithmetic::VartimeField` bound
  and make use of variable-time inversions for improved performance:
  - `halo2_proofs::arithmetic::lagrange_interpolate`
  - `halo2_proofs::dev::MockProver`
  - `halo2_proofs::plonk::FloorPlanner::synthesize`
  - `halo2_proofs::poly::EvaluationDomain::{new, l_i_range}`
- The following APIs now use the new `pasta_curves::arithmetic::VartimeField`
  bound on `pasta_curves::arithmetic::CurveAffine::ScalarExt` to use
  variable-time inversions for improved performance:
  - `halo2_proofs::plonk::{keygen_pk, keygen_vk, create_proof, verify_proof}`
- The following APIs now use the new `pasta_curves::arithmetic::CurveExt`
  variable-time methods for improved performance:
  - `halo2_proofs::plonk`:
    - `VerifyingKey::dump_vesta_lean_fixture`
    - `VerifyingKey::dump_vesta_lean_fixture_match_only`
    - `{keygen_vk, create_proof, verify_proof}`
  - `halo2_proofs::poly::commitment`:
    - `Params::new`
    - `{create_proof, verify_proof}`
    - `Guard::compute_g`

### Fixed
- `halo2_proofs::dev::MockProver::verify` no longer panics when a region enables
  a selector without assigning any cells; it now returns
  `VerifyFailure::CellNotAssigned` for the cells the gate requires. The rows on
  which selectors are enabled are now included in the region's extent, matching
  how the floor planners measure regions.

## [0.3.5] - 2026-08-02
### Added
- `halo2_proofs::plonk::VerifyingKey::dump_vesta_lean_fixture_match_only`
  (behind the `unstable-verifier-fingerprint` feature flag), the sibling of
  `dump_vesta_lean_fixture` for captured *non-accepting* verifier runs (such
  as random proof strings). In place of the honest exporter's eval theorems,
  the exported fixture proves exact coefficient/term agreement of the
  Lean-assembled MSM with the capture (`fingerprint_matches`) and that the
  capture is non-accepting (`capturedMsm_evalNat_ne_zero`). The export fails
  fast if the captured MSM *is* the group identity; accepting captures must
  use `dump_vesta_lean_fixture`. Everything else (coordinate ordering,
  on-curve validation, URS emission, instance-commitment re-derivation, and
  the slot-reconstruction and term-count guards) is identical to the honest
  exporter, so regeneration stays bit-reproducible across both modes.

## [0.3.4] - 2026-07-22
### Changed
- `halo2_proofs::plonk::VerifyingKey::dump_vesta_lean_fixture` (behind the
  `unstable-verifier-fingerprint` feature flag) now takes the verifier's
  public `instances` (as in `verify_proof`) in place of the `num_proofs`
  count. The exporter re-derives each instance commitment from the public
  inputs and fails fast unless it reproduces the captured commitment, and the
  exported fixture now emits the public inputs, their derivation, and an
  `instance_commitments_derived` cross-check theorem. The exported Lean `vk`
  now mirrors the Rust `VerifyingKey` field-for-field; its synthesized
  `instanceCommitment` field has been removed.

## [0.3.3] - 2026-07-20
### Added
- `unstable-verifier-fingerprint` feature flag, gating capture-only tooling
  that exposes the assembled verifier MSM fingerprint and can export it as a
  Lean fixture. This feature is unstable and exempt from semver; it is off by
  default and does not affect proof acceptance.
- `halo2_proofs::plonk::fingerprint` module (behind the
  `unstable-verifier-fingerprint` feature flag):
  - `capture_proof_fingerprint`
  - `ChallengeRecorder`
  - `TranscriptEvent`

### Changed
- The `nightly` feature flag now also enables `unstable-verifier-fingerprint`.

## [0.3.2] - 2025-12-04
### Added
- `halo2_proofs::circuit`:
  - `TableLayouter`
  - `impl<F: Field> From<AssignedCell<F, F>> for AssignedCell<Assigned<F>, F>`
- `halo2_proofs::plonk`:
  - `Error::TableError`
  - `Error::IllegalHashFromPrivatePoint`
  - `TableError`
  - `impl {Ord, PartialOrd} for TableColumn`
- `halo2_proofs::poly::commitment`:
  - `Params::k`

### Changed
- `halo2_proofs::arithmetic::best_multiexp` performance has been improved.

### Deprecated
- `halo2_proofs::circuit::layouter::TableLayouter` (moved to
  `halo2_proofs::circuit::TableLayouter`).

## [0.3.1] - 2025-07-07
### Security
`halo2_proofs` uses a multiopen argument in its proofs, which takes the sequence
of circuit queries and evaluations, and groups them into query sets for proof
efficiency. The previous implementation had a bug where two queries within the
sequence could provide the same evaluation point and commitment, but different
evaluations. A vulnerable circuit with a bug resulting in such a sequence of
evaluations is unsound, but a verifier for this circuit would previously not
reject these proofs.

The multiopen logic has been updated to detect and reject this case; both provers
and verifiers now return an error instead. The multiopen logic now also uses the
`indexmap` crate to further reduce its complexity.

The bug was found by Suneal from zkSecurity.

## [0.3.0] - 2023-03-21
### Breaking circuit changes
- `halo2_proofs::circuit::floor_planner::V1` was relying internally on the Rust
  standard library's [`slice::sort_unstable_by_key`]; while it is deterministic,
  it is not stable across targets or compiler versions. In particular, an edge
  case within the sorting algorithm differed between 32-bit and 64-bit targets.
  This meant that some circuits (like the [Orchard circuit]) would be laid out
  differently, resulting in incompatible verifying keys. This release makes a
  **breaking change** to the behaviour of `floor_planner::V1` to instead use a
  stable sort.
  - To retain compatibility with the Orchard circuit as deployed in [Zcash NU5],
    a new `floor-planner-v1-legacy-pdqsort` feature flag has been added. When
    enabled, `floor_planner::V1` instead pins its behaviour to the version of
    `slice::sort_unstable_by_key` from Rust 1.56.1, always matching how that
    version behaved on 64-bit targets.

[`slice::sort_unstable_by_key`]: https://doc.rust-lang.org/stable/std/primitive.slice.html#method.sort_unstable_by_key
[Orchard circuit]: https://github.com/zcash/orchard/blob/0.3.0/src/circuit.rs
[Zcash NU5]: https://zips.z.cash/zip-0252

### Added
- The following structs now derive the `Eq` trait:
  - `halo2_proofs::dev`:
    - `TracingFloorPlanner` extension type which is a floor planner that uses
      `tracing` spans and events for instrumenting your circuit synthesis
       during keygen and proving.
    - `failure::FailureLocation`
    - `failure::VerifyFailure`
    - `metadata::Gate`
    - `metadata::Constraint`
    - `metadata::Region`
  - `halo2_proofs::poly::Rotation`
- `halo2_proofs::arithmetic::FftGroup`
- `halo2_proofs::circuit`:
  - `Region::instance_value`, to provide access to instance values within a
    region. This method is only provided for convenience; it does not create any
    constraints. Callers still need to use `Region::assign_advice_from_instance`
    to constrain the values in their circuit.

### Changed
- Migrated to `ff 0.13`, `group 0.13`, `pasta_curves 0.5`.
- APIs with `F: pasta_curves::arithmetic::FieldExt` bounds have been changed to
  use `ff` traits directly.
- `halo2_proofs::arithmetic`:
  - `best_fft, recursive_butterfly_arithmetic` now use the `FftGroup` trait
    instead of the (now-removed) `pasta_curves::arithmetic::Group` trait.
- `halo2_proofs::circuit::layouter`:
  - The `RegionLayouter` trait now requires implementing an `instance_value`
    method, to back `Region::instance_value`.
- `halo2_proofs::plonk`
  - `VirtualCells`
    - `query_any` now panics if a non-`cur` `Rotation` is used with the
      `Column<Fixed>` variant.
    - `query_fixed` now no longer takes a `Rotation` argument,
      and can only be used to query the current rotation.
  - `Error` is now a [`non_exhaustive`](https://doc.rust-lang.org/reference/attributes/type_system.html) type.

## [0.2.0] - 2022-06-23
### Added
- `halo2_proofs::circuit::Value`, a more usable and type-safe replacement for
  `Option<V>` in circuit synthesis.
- `impl Mul<F: Field> for &Assigned<F>`

### Changed
All APIs that represented witnessed values as `Option<V>` now represent them as
`halo2_proofs::circuit::Value<V>`. The core API changes are listed below.

- The following APIs now take `Value<_>` instead of `Option<_>`:
  - `halo2_proofs::plonk`:
    - `Assignment::fill_from_row`
- The following APIs now take value closures that return `Value<V>` instead of
  `Result<V, Error>`:
  - `halo2_proofs::circuit`:
    - `Region::{assign_advice, assign_fixed}`
    - `Table::assign_cell`
  - `halo2_proofs::circuit::layouter`:
    - `RegionLayouter::{assign_advice, assign_fixed}`
    - `TableLayouter::assign_cell`
  - `halo2_proofs::plonk`:
    - `Assignment::{assign_advice, assign_fixed}`
- The following APIs now return `Value<_>` instead of `Option<_>`:
  - `halo2_proofs::circuit`:
    - `AssignedCell::{value, value_field}`
- The following APIs now return `Result<Value<F>, Error>` instead of
  `Result<Option<F>, Error>`:
  - `halo2_proofs::plonk`:
    - `Assignment::query_instance`
- The following APIs now return `Result<(Cell, Value<F>), Error>` instead of
  `Result<(Cell, Option<F>), Error>`:
  - `halo2_proofs::circuit::layouter`:
    - `RegionLayouter::assign_advice_from_instance`
- `halo2_proofs::plonk::BatchVerifier` has been rewritten. It is no longer a
  verification strategy to be used with `verify_proof`, but instead manages the
  entire batch verification process. The `batch` crate feature (enabled by
  default) must be enabled to use the batch verifier.

## [0.1.0] - 2022-05-10
### Added
- `halo2_proofs::dev`:
  - `MockProver::assert_satisfied`, for requiring that a circuit is satisfied.
    It panics like `assert_eq!(mock_prover.verify(), Ok(()))`, but pretty-prints
    any verification failures before panicking.
- `halo2_proofs::plonk::Constraints` helper, for constructing a gate from a set
  of constraints with a common selector.

### Changed
- `halo2_proofs::dev`:
  - `VerifyFailure::CellNotAssigned` now has a `gate_offset` field, storing the
    offset in the region at which the gate queries the cell that needs to be
    assigned.
  - The `row` field of `VerifyFailure::Permutation` has been replaced by a
    `location` field, which can now indicate whether the location falls within
    an assigned region.

## [0.1.0-beta.4] - 2022-04-06
### Changed
- PLONK prover was improved to avoid stack overflows when large numbers of gates
  are involved in a proof.

## [0.1.0-beta.3] - 2022-03-22
### Added
- `halo2_proofs::circuit`:
  - `AssignedCell::<Assigned<F>, F>::evaluate -> AssignedCell<F, F>`
  - `Assigned::{is_zero_vartime, double, square, cube}`
  - Various trait impls for `Assigned<F>`:
    - `From<&Assigned<F>>`
    - `PartialEq, Eq`
    - `Add<&Assigned<F>>, AddAssign, AddAssign<&Assigned<F>>`
    - `Sub<&Assigned<F>>, SubAssign, SubAssign<&Assigned<F>>`
    - `Mul<&Assigned<F>>, MulAssign, MulAssign<&Assigned<F>>`

### Removed
- `halo2_proofs::plonk::VerifyingKey::{read, write}` (for details see
  [issue 449](https://github.com/zcash/halo2/issues/449))

## [0.1.0-beta.2] - 2022-02-14
(relative to `halo2 0.1.0-beta.1`)

### Added
- `halo2_proofs::circuit::AssignedCell`, an abstraction for typed `Cell`s that
  track the type (and witnessed value if known) of the assignment.
- `halo2_proofs::plonk`:
  - `VerificationStrategy`
  - `SingleVerifier`, an implementation of `VerificationStrategy` for verifying
    proofs individually.
  - `BatchVerifier`, an implementation of `VerificationStrategy` for verifying
    multiple proofs in a batch.
  - `Column::column_type`
  - `impl {PartialOrd, Ord} for Any`
  - `Error::ColumnNotInPermutation`
- `halo2_proofs::poly::Basis: Copy` bound, and corresponding implementations for
  the provided bases.
- `halo2_proofs::dev`:
  - `FailureLocation` (used in `VerifyFailure::Lookup`)
  - `metadata::VirtualCell` (used in `VerifyFailure::ConstraintNotSatisfied`)
  - `impl From<(usize, &str)> for metadata::Region`

### Fixed
- `halo2_proofs::plonk::Assigned` addition was producing incorrect results in
  some cases due to how the deferred representation of `inv0` was handled. This
  could not cause a soundness error, because `Assigned` is only used during
  witness generation, not when defining constraints. However, it did mean that
  the prover would fail to create a valid proof for some subset of valid
  witnesses. [Fixed in #423](https://github.com/zcash/halo2/issues/423).

### Changed
- Migrated to `rand_core` (instead of `rand`), `pasta_curves 0.3`.
- `halo2_proofs::circuit`:
  - `Region` now returns `AssignedCell` instead of `Cell` or `(Cell, Option<F>)`
    from its assignment APIs, and the result types `VR` of their value closures
    now have the bound `for<'vr> Assigned<F>: From<&'vr VR>` instead of
    `VR: Into<Assigned<F>>`:
    - `assign_advice`
    - `assign_advice_from_constant`
    - `assign_advice_from_instance`
    - `assign_fixed`
- `halo2_proofs::plonk`:
  - `create_proof` now take an argument `R: rand_core::RngCore`.
  - `verify_proof` now takes a `VerificationStrategy` instead of an `MSM`
    directly, and returns `VerificationStrategy::Output` instead of `Guard`.
  - `ConstraintSystem::enable_equality` and `ConstraintSystem::query_any` now
    take `Into<Column<Any>>` instead of `Column<Any>` as a parameter to avoid
    excesive `.into()` usage.
  - `Error` has been overhauled:
    - `Error` now implements `std::fmt::Display` and `std::error::Error`.
    - `Error` no longer implements `PartialEq`. Tests can check for specific
      error cases with `assert!(matches!(..))`, or the `assert_matches` crate.
    - `Error::IncompatibleParams` is now `Error::InvalidInstances`.
    - `Error::NotEnoughRowsAvailable` now stores the current value of `k`.
    - `Error::OpeningError` is now `Error::Opening`.
    - `Error::SynthesisError` is now `Error::Synthesis`.
    - `Error::TranscriptError` is now `Error::Transcript`, and stores the
      underlying `io::Error`.
- `halo2_proofs::poly`:
  - `commitment::Accumulator` had its `challenges_packed` field renamed to
    `u_packed`.
  - `commitment::Guard`, returned by the closure passed into
    `VerificationStrategy::process` (and previously returned from `verify_proof`
    directly), has changed so that values returned from its method `compute_g`
    and expected by its method `use_g` are **NOT backwards compatible** with
    values in previous version (namely `halo2 0.1.0-beta.1`).
  - `commitment::MSM::add_to_h_scalar` was renamed to `MSM::add_to_w_scalar`.
  - `commitment::create_proof` now take an argument `R: rand_core::RngCore`.
  - `multiopen::create_proof` now take an argument `R: rand_core::RngCore`.
- `halo2_proofs::dev`:
  - `CircuitLayout::render` now takes `k` as a `u32`, matching the regular
    parameter APIs.
  - `VerifyFailure` has been overhauled:
    - `VerifyFailure::Cell` has been renamed to `VerifyFailure::CellNotAssigned`.
    - `VerifyFailure::ConstraintNotSatisfied` now has a `cell_values` field,
      storing the values of the cells used in the unsatisfied constraint.
    - The `row` fields of `VerifyFailure::{ConstraintNotSatisfied, Lookup}` have
      been replaced by `location` fields, which can now indicate whether the
      location falls within an assigned region.

### Removed
- `halo2_proofs::arithmetic`:
  - `BatchInvert` (use `ff::BatchInvert` instead).
  - Several parts of the `pasta_curves::arithmetic` API that were re-exported
    here (see the changelog for `pasta_curves 0.3.0` for details).
- `halo2_proofs::poly`:
  - `EvaluationDomain::{add_extended, sub_extended, mul_extended}`
  - `Polynomial::one_minus`
  - `impl Neg, Sub for Polynomial`
  - `impl Mul for Polynomial<_, ExtendedLagrangeCoeff>`
  - `impl Default for Rotation` (use `Rotation::cur()` instead).
