module

public import Halo2.Gadgets.Ecc.AddCompact.Lemmas
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Compact complete addition: the cells that the chip assigns

The cells of a point and the indicator that the chip assigns for it satisfy the
constraints of an operand (`operand_constraints`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddCompact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The cells of a point and its indicator satisfy the constraints of an operand. -/
theorem operand_constraints (P : Point) :
    IsBool (indicator P) ∧ indicator P * (coords P).1 = 0 ∧ indicator P * (coords P).2 = 0 ∧
      (coords P).2 * (coords P).2 - (coords P).1 * (coords P).1 * (coords P).1
        - (1 - indicator P) * 5 = 0 := by
  by_cases hP : P = 0
  · subst hP
    rw [indicator_zero, coords_zero]
    exact ⟨isBool_iff.mpr (Or.inr rfl), by simp, by simp, by simp⟩
  · rw [indicator_of_ne_zero hP]
    have h : (coords P).2 ^ 2 = (coords P).1 ^ 3 + 5 := onCurve_coords hP
    exact ⟨isBool_iff.mpr (Or.inl rfl), by simp, by simp, by linear_combination h⟩

end Halo2.Gadgets.Ecc.AddCompact
