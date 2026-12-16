module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.SelectVariable
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Lemmas
public import Halo2.Gadgets.Ecc.AddIncomplete

/-!
# Scalar multiplication over checked bits: the lemmas of `sound`

The contracts of the gates `SelectVariable` and `Window`, that the gate `Window` reads
only the sixteen coefficients of a region (`Window.Constraints.congr_coeff`), and what
the fields of the constraints of `multiply` provide over the digits of the scalar
(`Multiply.sound_of_digits`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace SelectVariable

variable {bit : Fp} {base sel : Fp × Fp}

theorem sound (h : Constraints bit base sel) : Contract bit base sel := by
  rintro b B rfl rfl
  have hx := h.x
  have hy := h.y
  cases b
  · simp only [Bool.toNat_false, Nat.cast_zero, zero_mul, sub_zero] at hx hy
    rw [Bool.toNat_false, zero_nsmul, coords_zero]
    exact Prod.ext hx hy
  · simp only [Bool.toNat_true, Nat.cast_one, one_mul] at hx hy
    rw [Bool.toNat_true, one_nsmul]
    exact Prod.ext (sub_eq_zero.mp hx) (sub_eq_zero.mp hy)

end SelectVariable

namespace Window

variable {c : ℕ → Fp × Fp} {k k' : ℕ → Fp} {s : Fp × Fp}

/-- What the gate provides when the coefficients interpolate the table `T`: when the
bit cells hold the bits of the digit `d`, the selected cells hold entry `d`. -/
theorem sound {T : ℕ → Fp × Fp} (table : Interpolates c T) (h : Constraints c k s) {d : ℕ}
    (hd : d < 16) (hk : ∀ j < 4, k j = digitBits d j) : s = T d := by
  rw [← table d hd, ← select_congr hk]
  exact h.eq

/-- The gate depends on the sixteen coefficients only. -/
theorem Constraints.congr_coeff {c c' : ℕ → Fp × Fp} (hc : ∀ mask < 16, c mask = c' mask)
    (h : Constraints c k s) : Constraints c' k s := by
  refine .of_eq (h.eq.trans ?_)
  have e1 : ∑ mask ∈ Finset.range 16, (c mask).1 * monomial k mask
      = ∑ mask ∈ Finset.range 16, (c' mask).1 * monomial k mask :=
    Finset.sum_congr rfl fun m hm => by rw [hc m (Finset.mem_range.mp hm)]
  have e2 : ∑ mask ∈ Finset.range 16, (c mask).2 * monomial k mask
      = ∑ mask ∈ Finset.range 16, (c' mask).2 * monomial k mask :=
    Finset.sum_congr rfl fun m hm => by rw [hc m (Finset.mem_range.mp hm)]
  unfold select
  rw [e1, e2]

end Window

namespace Multiply

variable {m n : ℕ} {G : Point} {coeff : ℕ → ℕ → Fp × Fp} {k : ℕ → ℕ → Fp}
  {pt acc : ℕ → Fp × Fp} {ind : ℕ → Fp × Fp × Fp} {d : ℕ → ℕ}

/-- What the fields of `Constraints` provide over the digits of the scalar: when the bit
cells of each window hold the bits of the digit `d w`, the result holds the multiple of
the generator by the integer of those digits. -/
theorem sound_of_digits (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (window : ∀ w ≤ m, Window.Constraints (coeff w) (k w) (pt w)) (first : acc 0 = pt 0)
    (incomplete : m < 64 → ∀ w, w + 1 < m →
      AddIncomplete.Constraints (pt (w + 1)) (acc w) (acc (w + 1)))
    (complete : ∀ w < m, (m < 64 → w + 1 = m) →
      AddCompact.Constraints (acc w) (pt (w + 1)) (acc (w + 1)) (ind w).1 (ind w).2.1 (ind w).2.2)
    (hd : ∀ w ≤ m, d w < 16)
    (hk : ∀ w ≤ m, ∀ j < 4, k w j = Window.digitBits (d w) j) :
    acc m = coords ((∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w) • G) := by
  have pts : ∀ w ≤ m, pt w = coords (windowScalar m w (d w) • G) := fun w hw =>
    Window.sound (table w hw) (window w hw) (hd w hw) (hk w hw)
  have key : ∀ w ≤ m, acc w = coords (partialSum m d w • G) := by
    intro w
    induction w with
    | zero =>
      intro _
      rw [first, pts 0 (Nat.zero_le _)]
      simp [partialSum]
    | succ w ih =>
      intro hw
      have ihw := ih (by omega)
      have hp := pts (w + 1) hw
      by_cases hc : m < 64 ∧ w + 1 < m
      · obtain ⟨hP, hQ, hne, -⟩ := incomplete_operands hG order hc.1 hd hc.2
        rcases AddIncomplete.sound (incomplete hc.1 w hc.2) _ _ hP hQ hp ihw with
          heq | ⟨-, hr, -⟩
        · exact absurd heq hne
        · rw [hr, partialSum_succ, add_zsmul, add_comm (partialSum m d w • G)]
      · obtain ⟨P, Q, hP, hQ, hr⟩ :=
          AddCompact.sound (complete w (by omega) (fun _ => by omega))
        rw [hr, ← coords_injective (ihw.symm.trans hP), ← coords_injective (hp.symm.trans hQ),
          partialSum_succ, add_zsmul]
  rw [key m le_rfl, partialSum_last]

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
