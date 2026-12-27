module

public import Halo2.CI.EccChip.Transcription
public import Halo2.Gadgets.Ecc.ConstrainEqual

/-!
# Check of `constrain_equal` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). A region of
`EccChip::constrain_equal` has the empty shape `constrain equal`: what the
instruction produces is two copy constraints, which the transcription states as
equalities of the namespace that holds both points. The theorems here prove the
instruction's contract for two of its uses, each from the namespace of its test:
in `complete addition`, where `test_add` constrains the result of `add` in the
region `P + Q` to equal the point of the region `witnessed P + Q`, and in
`incomplete addition`, where `test_add_incomplete` does the same for the result
of `add_incomplete`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- The `constrain_equal` of `test_add`: the result of the addition in the region
`P + Q` is the point witnessed in the region `witnessed P + Q`. -/
theorem constrain_equal_contract {n : Namespace.«complete addition».Cells Fp}
    (h : Namespace.«complete addition».Constraints n) :
    ConstrainEqual.Contract
      (Cell.«complete point addition».«x_r» n.«P + Q»,
        Cell.«complete point addition».«y_r» n.«P + Q»)
      (Cell.«witness non-identity point».«x» n.«witnessed P + Q»,
        Cell.«witness non-identity point».«y» n.«witnessed P + Q») :=
  ConstrainEqual.sound ⟨h.«witnessed P + Q / x».symm, h.«witnessed P + Q / y».symm⟩

/-- The `constrain_equal` of `test_add_incomplete`: the result of the incomplete
addition in the region `P + Q` is the point witnessed in the region
`witnessed P + Q`. -/
theorem constrain_equal_contract_incomplete {n : Namespace.«incomplete addition».Cells Fp}
    (h : Namespace.«incomplete addition».Constraints n) :
    ConstrainEqual.Contract
      (Cell.«incomplete point addition».«x_r» n.«P + Q»,
        Cell.«incomplete point addition».«y_r» n.«P + Q»)
      (Cell.«witness non-identity point».«x» n.«witnessed P + Q»,
        Cell.«witness non-identity point».«y» n.«witnessed P + Q») :=
  ConstrainEqual.sound ⟨h.«witnessed P + Q / x».symm, h.«witnessed P + Q / y».symm⟩

end Halo2.CI.EccChip
