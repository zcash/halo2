module

public import Halo2.CI.EccChip.WitnessPoint
public import Halo2.CI.EccChip.Add

/-!
# `add` on witnessed points, from the `EccChip` circuit alone

`MyEccCircuit` (`halo2_gadgets/src/ecc.rs`) witnesses `P` and `Q` with
`witness_point_non_id` in the regions `P` and `Q` of the circuit, and `test_add`
(`halo2_gadgets/src/ecc/chip/add.rs`) adds them with `add` in the region `P + Q`
of the namespace `complete addition`. The theorem here composes the contracts of
the two instructions through the copy constraints of the circuit, which are
fields of the circuit named after the operand cells of the addition: nothing is
assumed but the circuit.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

variable {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}

/-- In the circuit, the cells of the regions `P` and `Q` hold points `P` and `Q`
other than the identity, and the result cells of the region `P + Q` of
`complete addition` hold `P + Q`. -/
theorem add_P_Q (h : Circuit c instances) :
    ∃ P Q : Point, P ≠ 0 ∧ Q ≠ 0 ∧
      (Cell.«witness non-identity point».«x» c.«P»,
        Cell.«witness non-identity point».«y» c.«P») = coords P ∧
      (Cell.«witness non-identity point».«x» c.«Q»,
        Cell.«witness non-identity point».«y» c.«Q») = coords Q ∧
      (Cell.«complete point addition».«x_r» c.«complete addition».«P + Q»,
        Cell.«complete point addition».«y_r» c.«complete addition».«P + Q») =
          coords (P + Q) := by
  obtain ⟨P, hP, eP⟩ := witness_point_non_id_contract h.«P»
  obtain ⟨Q, hQ, eQ⟩ := witness_point_non_id_contract h.«Q»
  refine ⟨P, Q, hP, hQ, eP, eQ, add_contract h.«complete addition».«P + Q» P Q ?_ ?_⟩
  · rw [h.«complete addition / P + Q / x_p», h.«complete addition / P + Q / y_p», eP]
  · rw [h.«complete addition / P + Q / x_q», h.«complete addition / P + Q / y_q», eQ]

end Halo2.CI.EccChip
