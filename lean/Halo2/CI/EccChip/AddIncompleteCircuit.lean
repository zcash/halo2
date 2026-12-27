module

public import Halo2.CI.EccChip.WitnessPoint
public import Halo2.CI.EccChip.AddIncomplete

/-!
# `add_incomplete` on witnessed points, from the `EccChip` circuit alone

`MyEccCircuit` (`halo2_gadgets/src/ecc.rs`) witnesses `P` and `Q` with
`witness_point_non_id` in the regions `P` and `Q` of the circuit, and
`test_add_incomplete` (`halo2_gadgets/src/ecc/chip/add_incomplete.rs`) adds them
with `add_incomplete` in the region `P + Q` of the namespace
`incomplete addition`. The theorem here composes the contracts of the two
instructions through the copy constraints of the circuit, which are fields of
the circuit named after the operand cells of the addition: nothing is assumed
but the circuit. The circuit does not constrain the two witnesses to differ, so
the case `P = Q`, in which `add_incomplete` constrains nothing, remains in the
statement.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

variable {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}

/-- In the circuit, the cells of the regions `P` and `Q` hold points `P` and `Q`
other than the identity, and unless `P = Q` the result cells of the region
`P + Q` of `incomplete addition` hold `P ⸭ Q = P + Q`, which is not the identity. -/
theorem add_incomplete_P_Q (h : Circuit c instances) :
    ∃ P Q : Point, P ≠ 0 ∧ Q ≠ 0 ∧
      (Cell.«witness non-identity point».«x» c.«P»,
        Cell.«witness non-identity point».«y» c.«P») = coords P ∧
      (Cell.«witness non-identity point».«x» c.«Q»,
        Cell.«witness non-identity point».«y» c.«Q») = coords Q ∧
      (P = Q ∨ (incompleteAdd (some P) (some Q) = some (P + Q) ∧
        (Cell.«incomplete point addition».«x_r» c.«incomplete addition».«P + Q»,
          Cell.«incomplete point addition».«y_r» c.«incomplete addition».«P + Q») =
            coords (P + Q) ∧
        P + Q ≠ 0)) := by
  obtain ⟨P, hP, eP⟩ := witness_point_non_id_contract h.«P»
  obtain ⟨Q, hQ, eQ⟩ := witness_point_non_id_contract h.«Q»
  refine ⟨P, Q, hP, hQ, eP, eQ,
    add_incomplete_contract h.«incomplete addition».«P + Q» P Q hP hQ ?_ ?_⟩
  · rw [h.«incomplete addition / P + Q / x_p», h.«incomplete addition / P + Q / y_p», eP]
  · rw [h.«incomplete addition / P + Q / x_q», h.«incomplete addition / P + Q / y_q», eQ]

end Halo2.CI.EccChip
