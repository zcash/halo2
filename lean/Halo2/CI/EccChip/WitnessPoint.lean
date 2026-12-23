module

public import Halo2.CI.EccChip.Transcription
public import Halo2.Gadgets.Ecc.WitnessPoint

/-!
# Check of `witness_point` and `witness_point_non_id` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). Every region
that `EccChip::witness_point` produced has the shape `witness point`, and every
region that `EccChip::witness_point_non_id` produced has the shape
`witness non-identity point`. Each theorem proves the instruction's contract from
the shape, over the cells `x` and `y` that the instruction returns.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- A region of `witness_point` holds a point of the curve. -/
theorem witness_point_contract {r : Region Fp} (h : Shape.«witness point» r) :
    WitnessPoint.Contract (Cell.«witness point».«x» r, Cell.«witness point».«y» r) :=
  WitnessPoint.sound
    ⟨h.«witness point @ 0».«x == 0 v on_curve», h.«witness point @ 0».«y == 0 v on_curve»⟩

/-- A region of `witness_point_non_id` holds a point of the curve other than the
identity. -/
theorem witness_point_non_id_contract {r : Region Fp}
    (h : Shape.«witness non-identity point» r) :
    WitnessPointNonId.Contract
      (Cell.«witness non-identity point».«x» r, Cell.«witness non-identity point».«y» r) :=
  WitnessPointNonId.sound ⟨h.«witness non-identity point @ 0».«on_curve»⟩

end Halo2.CI.EccChip
