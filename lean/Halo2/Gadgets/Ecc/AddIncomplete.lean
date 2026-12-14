module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound

/-!
# Incomplete addition

The instruction `add_incomplete` of `EccChip` (`halo2_gadgets/src/ecc/chip.rs`,
region and gate in `halo2_gadgets/src/ecc/chip/add_incomplete.rs`). It copies two
non-identity points into one row and assigns their sum to the next row, under the
gate `incomplete addition`.

What the chip establishes, for operand cells that hold points `P` and `Q` other
than the identity: either `P = Q`, or the incomplete addition `P ⸭ Q` of the
Zcash protocol specification is defined and the result cells hold it, a point
other than the identity. In particular opposite operands are rejected.

What it does not establish: when `P = Q` the gate is satisfied by every value of
the result cells (`Halo2.Gadgets.Ecc.incompleteAdd_of_eq`), so the result is then
unconstrained, and need not be a point. A caller must rule out equal operands by
other means. As for `add`, that the operands are non-identity points is a
precondition.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddIncomplete
open Halo2.Gadgets.Pasta

/-- What `add_incomplete` provides, over the operands `p`, `q` and the result `r`
(each a pair of cells): when the operands hold points other than the identity,
either these are the same point, or their incomplete addition is defined, and the
result holds it and is not the identity. -/
def Contract (p q r : Fp × Fp) : Prop :=
  ∀ P Q : Point, P ≠ 0 → Q ≠ 0 → p = coords P → q = coords Q →
    P = Q ∨ (incompleteAdd (some P) (some Q) = some (P + Q) ∧ r = coords (P + Q) ∧ P + Q ≠ 0)

/-- The gate `incomplete addition`. -/
structure Constraints (p q r : Fp × Fp) : Prop where
  /-- The constraint on the `x`-coordinate of the result. -/
  x_r : (r.1 + q.1 + p.1) * (p.1 - q.1) * (p.1 - q.1) - (p.2 - q.2) * (p.2 - q.2) = 0
  /-- The constraint on the `y`-coordinate of the result. -/
  y_r : (r.2 + q.2) * (p.1 - q.1) - (p.2 - q.2) * (q.1 - r.1) = 0

/-- The gate `incomplete addition` establishes the contract of `add_incomplete`. -/
theorem sound {p q r : Fp × Fp} (h : Constraints p q r) : Contract p q r := by
  intro P Q hP hQ hp hq
  rcases incompleteAdd_x_ne_or_eq (x_p := p.1) (y_p := p.2) (x_q := q.1) (y_q := q.2)
    h.x_r hp hq with hne | heq
  · right
    obtain ⟨hr, hPQ⟩ := incompleteAdd_sound (x_r := r.1) (y_r := r.2) h.x_r h.y_r hP hQ hp hq hne
    refine ⟨?_, hr, hPQ⟩
    have h1 : P ≠ Q := by
      rintro rfl
      exact hne (by rw [hp, hq])
    have h2 : P ≠ -Q := by
      rintro rfl
      apply hne
      rw [hp, hq, coords_neg]
    simp only [incompleteAdd, hP, hQ, h1, h2, or_self, ite_false]
  · exact Or.inl heq

/-- For distinct operands, the result is their sum. -/
theorem Contract.of_ne {p q r : Fp × Fp} (h : Contract p q r) {P Q : Point}
    (hP : P ≠ 0) (hQ : Q ≠ 0) (hp : p = coords P) (hq : q = coords Q) (hne : P ≠ Q) :
    r = coords (P + Q) ∧ P + Q ≠ 0 :=
  ((h P Q hP hQ hp hq).resolve_left hne).2

end Halo2.Gadgets.Ecc.AddIncomplete
