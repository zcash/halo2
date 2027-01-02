module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.SelectVariable
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Lemmas
public import Halo2.Gadgets.Ecc.AddIncomplete

/-!
# Scalar multiplication over checked bits: the cells that the chip assigns

The cells of the gates `SelectVariable` and `Window`, and the cells that `multiply`
assigns for any digits (`Multiply.complete_of_digits`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace SelectVariable

/-- The cells of a bit, of a point, and of the point that the bit selects satisfy the
gate. -/
theorem complete (b : Bool) (B : Point) :
    Constraints ((b.toNat : ℕ) : Fp) (coords B) (coords (b.toNat • B)) := by
  cases b <;> constructor <;> simp [coords_zero]

end SelectVariable

namespace Window

variable {c : ℕ → Fp × Fp} {k k' : ℕ → Fp} {s : Fp × Fp}

/-- The bit cells of a digit and the cells of its entry satisfy the gate. -/
theorem complete {T : ℕ → Fp × Fp} (table : Interpolates c T) {d : ℕ} (hd : d < 16) :
    Constraints c (digitBits d) (T d) :=
  .of_eq (table d hd).symm

end Window

namespace Multiply

variable {m n : ℕ} {G : Point} {coeff : ℕ → ℕ → Fp × Fp} {k : ℕ → ℕ → Fp}
  {pt acc : ℕ → Fp × Fp} {ind : ℕ → Fp × Fp × Fp} {d : ℕ → ℕ}

/-- The cells that `multiply` assigns for any digits satisfy the fields of its
constraints, and the
result holds the multiple. -/
theorem complete_of_digits (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hd : ∀ w ≤ m, d w < 16) :
    ∃ (pt acc : ℕ → Fp × Fp) (ind : ℕ → Fp × Fp × Fp),
      ((∀ w ≤ m, Window.Constraints (coeff w) (Window.digitBits (d w)) (pt w)) ∧ acc 0 = pt 0 ∧
        (m < 64 → ∀ w, w + 1 < m → AddIncomplete.Constraints (pt (w + 1)) (acc w) (acc (w + 1))) ∧
        ∀ w < m, (m < 64 → w + 1 = m) →
          AddCompact.Constraints (acc w) (pt (w + 1)) (acc (w + 1)) (ind w).1 (ind w).2.1
            (ind w).2.2) ∧
        acc m = coords ((∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w) • G) := by
  refine ⟨fun w => coords (windowScalar m w (d w) • G), fun w => coords (partialSum m d w • G),
    fun w => (AddCompact.indicator (partialSum m d w • G),
      AddCompact.indicator (windowScalar m (w + 1) (d (w + 1)) • G),
      AddCompact.indicator (partialSum m d (w + 1) • G)), ⟨?_, ?_, ?_, ?_⟩, ?_⟩
  · intro w hw
    exact Window.complete (table w hw) (hd w hw)
  · simp [partialSum]
  · intro hm w hw
    obtain ⟨hP, hQ, hne, hneg⟩ := incomplete_operands hG order hm hd hw
    have h := AddIncomplete.complete hP hQ hne hneg
    rwa [← add_zsmul, add_comm (windowScalar m (w + 1) (d (w + 1))), ← partialSum_succ] at h
  · intro w _ _
    have h := AddCompact.assignment_constraints (partialSum m d w • G)
      (windowScalar m (w + 1) (d (w + 1)) • G)
    rwa [← add_zsmul, ← partialSum_succ] at h
  · show coords (partialSum m d m • G) = _
    rw [partialSum_last]

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
