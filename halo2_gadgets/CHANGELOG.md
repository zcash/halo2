# Changelog
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to Rust's notion of
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
### Added
- The Lean library in `lean/` of this repository states, as `Halo2.Gadgets`, what
  each instruction of the ECC, Sinsemilla, Merkle, Poseidon, and utility gadgets
  establishes between its input and output cells, and proves it of the
  transcriptions of this crate's test circuits. Tests fail if a stored
  transcription differs from what its test circuit renders to. See
  `lean/README.md`.
- `Halo2/Gadgets/Ecc/AddCompact.lean` of the Lean library states the gate
  `complete Pallas addition`, and proves that it adds the points that its operands
  hold and that every two points satisfy it.
- `Halo2/Gadgets/Utilities/Reduction.lean` of the Lean library states the
  instructions of `utilities::reduction::ReductionConfig`, and proves what each
  establishes of the integers that its limbs encode and that the limbs of those
  integers satisfy it.
- `Halo2/Gadgets/Ecc/CompleteCurve/Mul.lean` of the Lean library states `multiply`
  and `multiply_variable` of `ecc::chip::CompleteCurveConfig`, and proves that the
  result of each holds the multiple of its base by the integer of its scalar bits
  and that the cells of every such multiplication satisfy it.
- `Halo2/Gadgets/Ecc/CompleteCurve/Sinsemilla.lean` of the Lean library states
  `sinsemilla_hash`, `blind`, and `sinsemilla_commit` of
  `ecc::chip::CompleteCurveConfig`, and proves that the output of each holds the
  Sinsemilla hash or commitment of its message and that the cells of every
  message whose hash is a point satisfy it.
- `Halo2/Gadgets/Blake2b/` and `Halo2/Gadgets/Blake3/` of the Lean library
  specify BLAKE2b-512 with a personalization and BLAKE3 of one chunk, which the
  BLAKE2b chip and the BLAKE3 gadget compute, check them against test vectors,
  and give each from the steps and the message words of a transcription of a
  binary circuit. Nothing is proved of the chip or the gadget yet.
- `halo2_gadgets::ecc`:
  - `Point::declare`, `NonIdentityPoint::declare`, and `ScalarFixed::declare`
    mark a gadget value as a witness to the circuit's statement, declaring it
    with `halo2_proofs::circuit::Layouter::declare_value`. A value that is not
    declared is internal to the circuit.
  - `Point::declare_intermediate` marks a point the circuit computed as an
    intermediate value of its statement, with
    `EccInstructions::declare_intermediate_point`, which does nothing by default.
  - `EccInstructions::{declare_point, declare_point_non_id, declare_scalar_fixed}`,
    which do nothing by default. `chip::EccChip` declares a point over its
    coordinates, and a full-width fixed-base scalar over its windows where it
    assigns them.
    Each declaration states, as the declared type, how the chip's cells
    represent the value: a point as affine coordinates and whether it may be
    the identity, and a scalar as its windows.
- `halo2_gadgets::sinsemilla::merkle::MerklePath::declare` marks a Merkle path
  and its leaf position as witnesses to the circuit's statement. They are
  declared in `calculate_root`, over the sibling and the position bit at each
  layer from the leaf to the root, which their declared types state.
- `halo2_gadgets::utilities::cond_swap::CondSwapInstructions::swap_with_witnesses`,
  which also returns the element and the flag that a swap witnesses.

### Changed
- The chips and gadgets of this crate open a namespace around each of these
  instructions that identifies it with a `halo2_proofs::circuit::ComponentId`,
  so that a backend can tell which instruction each part of a layout is a call
  of. Only annotations change: no cell, constraint, or region does, but every
  region of such an instruction is one namespace deeper, or is in a namespace
  that now carries a component.
  - `ecc::chip::EccChip`: `ecc.add`, `ecc.add_incomplete`, `ecc.mul`,
    `ecc.mul_sign`, `ecc.mul_fixed.full_width`, `ecc.mul_fixed.short`, and
    `ecc.mul_fixed.base_field_elem`. The four multiplications tag the namespace
    they already opened, which keeps its name.
  - `sinsemilla::chip::SinsemillaChip`: `sinsemilla.hash_to_point` and
    `sinsemilla.hash_to_point_with_private_init`.
  - `sinsemilla::CommitDomain::commit`: `sinsemilla.commit`.
  - `sinsemilla::merkle::chip::MerkleChip::hash_layer`:
    `sinsemilla.merkle.hash_layer`.
  - `sinsemilla::merkle::MerklePath::calculate_root`:
    `sinsemilla.merkle.calculate_root`.
  - `utilities::cond_swap::CondSwapChip`: `utilities.cond_swap.swap` and
    `utilities.cond_swap.mux`.
  - `poseidon::Pow5Chip::permute`: `poseidon.pow5.permute`, and
    `poseidon::Hash::hash`: `poseidon.hash`.
  - `utilities::lookup_range_check::LookupRangeCheck`:
    `utilities.lookup_range_check.copy_check`, `.witness_check`,
    `.copy_short_check`, and `.witness_short_check`.
  - `ecc::chip::CompleteAddChip::add`: `ecc.add`, and
    `ecc::chip::CompleteCurveConfig::multiply_variable_base_field`: `ecc.mul`.
    Each lays out what the instruction of `EccChip` with the same component
    does.
  - `ecc::chip::CompleteCurveConfig`: `ecc.complete_curve.sinsemilla_hash`,
    `.blind`, `.sinsemilla_commit`, `.multiply`, and `.multiply_variable`.
  - `utilities::reduction::ReductionConfig`: `utilities.reduction.reduce`,
    `.base_from_words`, `.base_words`, `.require_base_words`,
    `.require_nonzero`, `.limb_bits`, and `.witness_words`.
- `halo2_gadgets::utilities::cond_swap::CondSwapInstructions::swap` is now a
  provided method, implemented with the new required method
  `swap_with_witnesses`. Implementors of the trait must implement the latter.
- `halo2_gadgets::ecc::chip::EccChip` names the namespace of a fixed-base
  scalar multiplication after the kind of multiplication and the compressed
  encoding of its base point in hexadecimal, as `fixed-base mul of <hex>`,
  `short fixed-base mul of <hex>`, or `base-field elem fixed-base mul of <hex>`.
  It was named with the `Debug` output of the fixed base, which could include
  the base's tables.

### Added
- `halo2_gadgets::ecc::chip::{CompleteAddChip, CompleteAddConfig}` for
  witnessing and adding Pallas points with a degree-6 complete addition gate,
  which represents the identity as `(0, 0)`.
- `halo2_gadgets::ecc::chip::CompleteCurveConfig`, for Sinsemilla hashes and
  commitments and for fixed- and variable-base scalar multiplication, with
  soundness that does not assume discrete logarithms are hard. Additions that
  could meet an exceptional case use complete addition. The remaining
  incomplete additions, in Sinsemilla, in the lower fixed-base windows and in
  `multiply_variable_base_field`, are constrained or shown to be
  non-exceptional without that assumption.
- `halo2_gadgets::blake2b::chip`, a BLAKE2b-512 chip over the Pallas base field
  that takes its personalization as a parameter.
- `halo2_gadgets::blake3::chip`, a single-chunk BLAKE3 derive-key gadget
  over the same lanes.
- `halo2_gadgets::utilities::reduction`, which reduces 512-bit integers modulo
  the Pallas base or scalar field and encodes field elements as limbs and bits.
  Its `CheckedWord` and `CanonicalWords` types carry the range and canonicity
  of the limbs that its methods take.
- `halo2_gadgets::blake2b::chip::Blake2bConfig::hash`, which hashes in a call on a
  layouter.
- An `unstable-binary-circuits` feature, which adds a binary mode of the BLAKE2b
  chip (`Blake2bConfig::with_binary_hash`), in which `Blake2bConfig::hash` has
  the binary circuit of the backend compute the hash in a segment, and the
  gates of BLAKE2b-512 and of the one-block BLAKE3 derive-key function over the
  bits of a segment (`halo2_gadgets::blake2b::chip::binary` and
  `halo2_gadgets::blake3::chip::binary`).
- The binary BLAKE2b-512 and BLAKE3 circuits name their parts for developer
  tooling: each hash, compression, round, mix, and addition is a nested
  segment of the binary circuit, and names its inputs and its outputs.
- `blake2b::chip::Blake2bConfig::hash` takes an annotation that names the call. A lane
  in binary mode builds the hash as a segment of that name, and gives the name
  to the digest cells that it assigns, so that one annotation names the hash
  in both circuits.
- Dependencies on `num-bigint`, for the witnesses of the reduction, and on
  `blake3`.

## [0.6.0] - 2026-09-29
### Changed
- The minimum supported Rust version is now 1.88.
- Migrated to `ff 0.14`, `group 0.14`, `rand 0.10`, `pasta_curves 0.6`,
  `sinsemilla 0.2`.
- The following APIs now have a `pasta_curves::arithmetic::VartimeField` bound
  and make use of variable-time inversions for improved performance:
  - `halo2_gadgets::utilities`:
    - `RangeConstrained::witness_short`
    - `decompose_running_sum::RunningSumConfig`
    - `lookup_range_check::LookupRangeCheck`
- The following APIs now use the new `pasta_curves::arithmetic::VartimeField`
  bound on `pasta_curves::arithmetic::CurveAffine::{Base, ScalarExt}` to use
  variable-time inversions for improved performance:
  - `halo2_gadgets::ecc::chip`:
    - `constants::compute_lagrange_coeffs`
    - `EccPoint::{point, x, y}`
    - `NonIdentityEccPoint::{point, x, y}`
- The following APIs now use the new `pasta_curves::arithmetic::CurveExt`
  variable-time methods for improved performance:
  - `halo2_gadgets::ecc`:
    - `chip::constants::*`
    - `FixedPoint::mul`
    - `FixedPointBaseField::mul`
    - `FixedPointShort::mul`

### Added
- `halo2_gadgets::ecc`:
  - `EccInstructions::witness_point_non_id_from_constant`
  - `NonIdentityPoint::new_from_constant`

### Removed
- The `unstable-sha256-gadget` feature and `halo2_gadgets::sha256` module have
  been removed due to multiple soundness vulnerabilities in the SHA-256 Table16
  circuit implementation:
  - Missing carry range checks in compression gates `s_h_prime`, `s_a_new`, and
    `s_e_new`.
  - Missing copy constraints on final-round outputs.
  - Missing boolean constraints on schedule decomposition bits.

  The carry range check issue has been confirmed exploitable, allowing a
  malicious prover to forge arbitrary SHA-256 digests.

  The gadget was feature-gated as unstable and was not used in Zcash (Orchard
  uses Sinsemilla and Poseidon; Sapling and Sprout do not use Halo 2). Known
  affected downstream users have been notified.

## [0.5.0] - 2026-06-02

### Added
- `halo2_gadgets::ecc`:
  - `CircuitVersion` (re-exported from `ecc::chip`), an enum with variants
    `AnchoredBase` and `InsecureUnanchoredBase` that selects which version of the
    variable-base scalar-multiplication subcircuit the ECC chip synthesizes. The
    two versions share an identical `ConstraintSystem`/`configure` and differ only
    in witness assignment, so a single binary can build and verify against both
    the historical and the fixed verifying keys.

### Changed
- `halo2_gadgets::ecc::chip`:
  - `EccChip::construct` now takes a `CircuitVersion` argument (there is no
    default). Use `CircuitVersion::AnchoredBase` for all proving and current
    verification, and `CircuitVersion::InsecureUnanchoredBase` only to rebuild the
    original verifying key in order to verify proofs produced by the original
    (pre-fix) circuit.

### Fixed
- A critical soundness bug in variable-base scalar multiplication
  (`halo2_gadgets::ecc::chip::mul`). The incomplete double-and-add loop kept the
  per-iteration base `(x_p, y_p)` constant across its rows via `q_mul_2`, but
  never tied it to the real base: the coordinates were written with
  `assign_advice`, and the constancy chain reached neither the doubling-row nor
  the complete-addition base anchors. A malicious prover could therefore run the
  incomplete loop against a free base `B' != base`, making the gadget output
  `[a] base + [b] B'` rather than `[scalar] base`. The base is now anchored into
  the first incomplete-addition row via `copy_advice`, and `q_mul_2` propagates
  the equality to every loop row. This fix changes the verifying key; see
  `CircuitVersion` above for how to verify proofs produced before the fix.

## [0.4.0] - 2025-12-04

### Added
- `halo2_gadgets::ecc`:
  - `Point::new_from_constant`
  - `Point::mul_sign`
- `halo2_gadgets::sinsemilla`:
  - `CommitDomain::blinding_factor`
  - `CommitDomain::hash_with_private_init`
  - `CommitDomain::q_init`
  - `HashDomain::hash_to_point_with_private_init`
  - `merkle::chip::MerkleConfig::cond_swap_config`
- `halo2_gadgets::utilities::cond_swap`:
  - `CondSwapChip::mux_on_points`
  - `CondSwapChip::mux_on_non_identity_points`
- `halo2_gadgets::utilities::lookup_range_check`:
  - `LookupRangeCheck` trait
  - `LookupRangeCheck4_5BConfig<F, K>`, for efficient 4-, 5-, and K-bit lookup
    range checks.
  - `impl LookupRangeCheck for LookupRangeCheckConfig`
  - `PallasLookupRangeCheck: LookupRangeCheck<pallas::Base, { sinsemilla::K }>`
    trait.
  - `PallasLookupRangeCheckConfig` type alias, for
    `LookupRangeCheckConfig<pallas::Base, { sinsemilla::K }>`.
  - `PallasLookupRangeCheck4_5BConfig` type alias, for
    `LookupRangeCheck4_5BConfig<pallas::Base, { sinsemilla::K }>`.

### Changed
- `halo2_gadgets::ecc`:
  - Changes to the `EccInstructions` trait:
    - Added `EccInstructions::witness_point_from_constant`.
    - Added `EccInstructions::mul_sign`.
  - `chip::EccConfig` now has a `Lookup: PallasLookupRangeCheck` generic
    parameter, which defaults to the previous type of the `lookup_config` field
    (`PallasLookupRangeCheckConfig`).
  - `chip::EccChip` now has a `Lookup: PallasLookupRangeCheck` generic
    parameter, which defaults to `PallasLookupRangeCheckConfig`.
- `halo2_gadgets::sinsemilla`:
  - Changes to the `SinsemillaInstructions` trait:
    - Added `SinsemillaInstructions::hash_to_point_with_private_init`.
  - `chip`:
    - `SinsemillaConfig` and `SinsemillaChip` now have a
      `Lookup: PallasLookupRangeCheck` generic parameter, which defaults to
      `PallasLookupRangeCheckConfig`.
    - `SinsemillaConfig::lookup_config` now returns `Lookup`.
    - `SinsemillaChip::configure` now takes `Lookup`, and has a new input
      `allow_init_from_private_point` to enable the evaluation of Sinsemilla
      hash from a private point.
  - `merkle::chip`:
    - `MerkleConfig` and `MerkleChip` now have a `Lookup: PallasLookupRangeCheck`
      generic parameter, which defaults to `PallasLookupRangeCheckConfig`.
- `halo2_gadgets::utilities`:
  - `RangeConstrained::witness_short` now takes a generic
    `Lookup: lookup_range_check::LookupRangeCheck<F, K>` instead of the concrete
    type `lookup_range_check::LookupRangeCheckConfig<F, K>`.
- `halo2_gadgets::utilities::cond_swap`:
  - Changes to the `CondSwapInstructions` trait:
    - Added `CondSwapInstructions::mux`.

## [0.3.1] - 2024-12-16
- `halo2_gadgets::poseidon::primitives` is now a re-export of the new `halo2_poseidon`
  crate.
- `halo2_gadgets::sinsemilla::primitives` is now a re-export of the new `sinsemilla`
  crate.

## [0.3.0] - 2023-03-21
### Added
- `halo2_gadgets::poseidon::primitives::{Mds, generate_constants}`

### Changed
- Migrated to `ff 0.13`, `group 0.13`, `pasta_curves 0.5` and `halo2_proofs 0.3`.
- APIs with `F: pasta_curves::arithmetic::FieldExt` bounds have been changed to
  use `ff` traits directly.

## [0.2.0] - 2022-06-23
### Added
- `halo2_gadgets::utilities::RangeConstrained<F, Value<F>>::bitrange_of`

### Changed
All APIs that represented witnessed values as `Option<V>` now represent them as
`halo2_proofs::circuit::Value<V>`. The core API changes are listed below.

- Migrated to `halo2_proofs 0.2.0`.
- The following APIs now take `Value<_>` instead of `Option<_>`:
  - `halo2_gadgets::ecc`:
    - `EccInstructions::{witness_point, witness_point_non_id}`
    - `EccInstructions::{witness_scalar_var, witness_scalar_fixed}`
    - `ScalarVar::new`
    - `ScalarFixed::new`
    - `NonIdentityPoint::new`
    - `Point::new`
  - `halo2_gadgets::sinsemilla`:
    - `SinsemillaInstructions::witness_message_piece`
    - `MessagePiece::{from_field_elem, from_subpieces}`
  - `halo2_gadgets::sinsemilla::merkle`:
    - `MerklePath::construct`
  - `halo2_gadgets::utilities`:
    - `UtilitiesInstructions::load_private`
    - `RangeConstrained::witness_short`
  - `halo2_gadgets::utilities::cond_swap`:
    - `CondSwapInstructions::swap`
  - `halo2_gadgets::utilities::decompose_running_sum`:
    - `RunningSumConfig::witness_decompose`
  - `halo2_gadgets::utilities::lookup_range_check`:
    - `LookupRangeCheckConfig::{witness_check, witness_short_check}`
- The following APIs now return `Value<_>` instead of `Option<_>`:
  - `halo2_gadgets::ecc::chip`:
    - `EccPoint::{point, is_identity}`
    - `NonIdentityEccPoint::point`
  - `halo2_gadgets::utilities`:
    - `FieldValue::value`
    - `Var::value`
    - `RangeConstrained::value`
- `halo2_gadgets::sha256::BlockWord` is now a newtype wrapper around
  `Value<u32>` instead of `Option<u32>`.

### Removed
- `halo2_gadgets::utilities::RangeConstrained<F, Option<F>>::bitrange_of`

## [0.1.0] - 2022-05-10
### Added
- `halo2_gadgets::utilities`:
  - `FieldValue` trait.
  - `RangeConstrained` newtype wrapper.
- `halo2_gadgets::ecc`:
  - `EccInstructions::witness_scalar_var` API to witness a full-width scalar
    used in variable-base scalar multiplication.
  - `EccInstructions::witness_scalar_fixed`, to witness a full-width scalar
    used in fixed-base scalar multiplication.
  - `EccInstructions::scalar_fixed_from_signed_short`, to construct a signed
    short scalar used in fixed-base scalar multiplication from its magnitude and
    sign.
  - `BaseFitsInScalarInstructions` trait that can be implemented for a curve
    whose base field fits into its scalar field. This provides a method
    `scalar_var_from_base` that converts a base field element that exists as
    a variable in the circuit, into a scalar to be used in variable-base
    scalar multiplication.
  - `ScalarFixed::new`
  - `ScalarFixedShort::new`
  - `ScalarVar::new` and `ScalarVar::from_base` gadget APIs.
- `halo2_gadgets::ecc::chip`:
  - `ScalarVar` enum with `BaseFieldElem` and `FullWidth` variants. `FullWidth`
    is unimplemented for `halo2_gadgets v0.1.0`.
- `halo2_gadgets::poseidon`:
  - `primitives` (moved from `halo2_gadgets::primitives::poseidon`)
- `halo2_gadgets::sinsemilla`:
  - `primitives` (moved from `halo2_gadgets::primitives::sinsemilla`)
  - `MessagePiece::from_subpieces`

### Changed
- `halo2_gadgets::ecc`:
  - `EccInstructions::ScalarVar` is now treated as a full-width scalar, instead
    of being restricted to a base field element.
  - `EccInstructions::mul` now takes a `Self::ScalarVar` as argument, instead
    of assuming that the scalar fits in a base field element `Self::Var`.
  - `EccInstructions::mul_fixed` now takes a `Self::ScalarFixed` as argument,
    instead of requiring that the chip always witness a new scalar.
  - `EccInstructions::mul_fixed_short` now takes a `Self::ScalarFixedShort` as
    argument, instead of the magnitude and sign directly.
  - `FixedPoint::mul` now takes `ScalarFixed` instead of `Option<C::Scalar>`.
  - `FixedPointShort::mul` now takes `ScalarFixedShort` instead of
    `(EccChip::Var, EccChip::Var)`.
- `halo2_gadgets::ecc::chip`:
  - `FixedPoint::u` now returns `Vec<[<C::Base as PrimeField>::Repr; H]>`
    instead of `Vec<[[u8; 32]; H]>`.
  - `ScalarKind` has been renamed to `FixedScalarKind`.
- `halo2_gadgets::sinsemilla`:
  - `CommitDomain::{commit, short_commit}` now take the trapdoor `r` as an
    `ecc::ScalarFixed<C, EccChip>` instead of `Option<C::Scalar>`.
  - `merkle::MerklePath` can now be constructed with more or fewer than two
    `MerkleChip`s.

### Removed
- `halo2_gadgets::primitives` (use `halo2_gadgets::poseidon::primitives` or
  `halo2_gadgets::sinsemilla::primitives` instead).

## [0.1.0-beta.3] - 2022-04-06
### Changed
- Migrated to `halo2_proofs 0.1.0-beta.4`.

## [0.1.0-beta.2] - 2022-03-22
### Changed
- Migrated to `halo2_proofs 0.1.0-beta.3`.

## [0.1.0-beta.1] - 2022-02-14
Initial release!
