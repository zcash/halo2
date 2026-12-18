module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound

/-!
# Witnessing a point

The instructions `witness_point` and `witness_point_non_id` of `EccChip`
(`halo2_gadgets/src/ecc/chip.rs`, regions and gates in
`halo2_gadgets/src/ecc/chip/witness_point.rs`). Each assigns the two coordinates
of a point to one row and enables a gate on it: `witness point`, which admits the
identity as `(0, 0)`, or `witness non-identity point`, which does not.

What the chip establishes: the two cells are the representation `coords P` of a
point `P` of the Pallas curve, which for `witness_point_non_id` is not the
identity. The point is unique, since `coords` is injective
(`Halo2.Gadgets.Ecc.coords_injective`). Nothing relates the point to any value
outside the circuit: it is a witness.

Each contract is exact: the cells of every such point satisfy the gate (`complete`),
so the gate holds exactly when the contract does (`constraints_iff`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta

namespace WitnessPoint

/-- What `witness_point` provides, over the returned cells `p = (x, y)`: they hold
a point of the curve, possibly the identity. -/
def Contract (p : Fp × Fp) : Prop := ∃ P : Point, p = coords P

/-- The gate `witness point`. -/
structure Constraints (p : Fp × Fp) : Prop where
  /-- `x = 0` or the curve equation holds. -/
  x_zero_or_on_curve : p.1 * (p.2 * p.2 - p.1 * p.1 * p.1 - 5) = 0
  /-- `y = 0` or the curve equation holds. -/
  y_zero_or_on_curve : p.2 * (p.2 * p.2 - p.1 * p.1 * p.1 - 5) = 0

/-- The gate `witness point` establishes the contract of `witness_point`. -/
theorem sound {p : Fp × Fp} (h : Constraints p) : Contract p := by
  obtain ⟨P, hP⟩ := witnessPoint_exists h.x_zero_or_on_curve h.y_zero_or_on_curve
  exact ⟨P, hP.symm⟩

/-- The cells of any point, the identity included, satisfy the gate `witness point`. -/
theorem complete {p : Fp × Fp} (h : Contract p) : Constraints p := by
  obtain ⟨P, rfl⟩ := h
  by_cases hP : P = 0
  · subst hP
    exact ⟨zero_mul _, zero_mul _⟩
  · have h := onCurve_coords hP
    simp only [OnCurve] at h
    exact ⟨by linear_combination (coords P).1 * h, by linear_combination (coords P).2 * h⟩

/-- The gate `witness point` holds exactly of the cells of a point. -/
theorem constraints_iff {p : Fp × Fp} : Constraints p ↔ Contract p := ⟨sound, complete⟩

end WitnessPoint

namespace WitnessPointNonId

/-- What `witness_point_non_id` provides, over the returned cells `p = (x, y)`:
they hold a point of the curve other than the identity. -/
def Contract (p : Fp × Fp) : Prop := ∃ P : Point, P ≠ 0 ∧ p = coords P

/-- The gate `witness non-identity point`. -/
structure Constraints (p : Fp × Fp) : Prop where
  /-- The curve equation holds. -/
  on_curve : p.2 * p.2 - p.1 * p.1 * p.1 - 5 = 0

/-- The gate `witness non-identity point` establishes the contract of
`witness_point_non_id`. -/
theorem sound {p : Fp × Fp} (h : Constraints p) : Contract p := by
  obtain ⟨P, hP, e⟩ := witnessNonIdentityPoint_exists h.on_curve
  exact ⟨P, hP, e.symm⟩

/-- The cells of a point other than the identity satisfy the gate
`witness non-identity point`. -/
theorem complete {p : Fp × Fp} (h : Contract p) : Constraints p := by
  obtain ⟨P, hP, rfl⟩ := h
  have h := onCurve_coords hP
  simp only [OnCurve] at h
  exact ⟨by linear_combination h⟩

/-- The gate `witness non-identity point` holds exactly of the cells of a point other
than the identity. -/
theorem constraints_iff {p : Fp × Fp} : Constraints p ↔ Contract p := ⟨sound, complete⟩

/-- A non-identity point is in particular a point. -/
theorem Contract.toWitnessPoint {p : Fp × Fp} (h : Contract p) : WitnessPoint.Contract p :=
  let ⟨P, _, e⟩ := h
  ⟨P, e⟩

end WitnessPointNonId

end Halo2.Gadgets.Ecc
