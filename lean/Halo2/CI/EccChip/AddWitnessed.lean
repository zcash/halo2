module

public import Halo2.CI.EccChip.AddCircuit
public import Halo2.CI.EccChip.ConstrainEqual

/-!
# The sum that `test_add` witnesses, from the `EccChip` circuit alone

`test_add` (`halo2_gadgets/src/ecc/chip/add.rs`) computes `P + Q` with `add` in the
region `P + Q` of the namespace `complete addition`, witnesses the expected sum in
the region `witnessed P + Q`, and constrains the two to be equal with
`constrain_equal` in the region `constrain P + Q`. The theorem here chains the
contracts of `witness_point_non_id`, `add`, and `constrain_equal`: the point of
the region `witnessed P + Q` is the sum of the points of the regions `P` and `Q`
of the circuit.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

variable {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}

/-- In the circuit, the cells of the region `witnessed P + Q` of `complete addition`
hold the sum of the points held in the cells of the regions `P` and `Q`. -/
theorem add_P_Q_witnessed (h : Circuit c instances) :
    ∃ P Q : Point, P ≠ 0 ∧ Q ≠ 0 ∧
      (Cell.«witness non-identity point».«x» c.«P»,
        Cell.«witness non-identity point».«y» c.«P») = coords P ∧
      (Cell.«witness non-identity point».«x» c.«Q»,
        Cell.«witness non-identity point».«y» c.«Q») = coords Q ∧
      (Cell.«witness non-identity point».«x» c.«complete addition».«witnessed P + Q»,
        Cell.«witness non-identity point».«y» c.«complete addition».«witnessed P + Q») =
          coords (P + Q) := by
  obtain ⟨P, Q, hP, hQ, eP, eQ, eR⟩ := add_P_Q h
  exact ⟨P, Q, hP, hQ, eP, eQ,
    (constrain_equal_contract h.«complete addition»).symm.trans eR⟩

end Halo2.CI.EccChip
