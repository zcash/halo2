module

public import Halo2.Gadgets.Ecc.Mul.Complete
public import Halo2.Gadgets.Ecc.Mul.Sound.Incomplete

/-!
# Variable-base scalar multiplication: the complete rounds and the last bit read the bits

The lemmas of the proof of `Halo2.Gadgets.Ecc.Mul.sound` for the complete rounds and
the last bit of `Halo2/Gadgets/Ecc/Mul/Complete.lean`: each complete round reads one
more bit into the accumulator `Acc` (`CompleteRound.sound`), and the last bit gives
the result `[N + 2^254] B` for the number `N` whose bits the region read
(`Lsb.sound`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The gate `complete addition` adds the points that its operands hold. -/
theorem CompleteAdd.sound {p q s : Fp × Fp} (h : CompleteAdd p q s) : Add.Contract p q s := by
  obtain ⟨lam, alpha, beta, gamma, delta, h⟩ := h
  exact Add.sound h

/-! ## The complete rounds -/

/-- A round of complete double-and-add reads one more bit into the accumulator. The
gate `Decompose scalar for complete bits of variable-base mul` makes the bit Boolean
and chooses the sign of the base by it; `hsum` is the two complete additions. -/
theorem Acc.complete_step {B : Point} {x_p y_b y_p x y z x' y' z' : Fp} {j n : ℕ}
    (hBc : (x_p, y_b) = coords B) (h : Acc B j n x y z)
    (bool : (z' - 2 * z) * (1 - (z' - 2 * z)) = 0)
    (y_switch : (z' - 2 * z) * (y_b - y_p) + (1 - (z' - 2 * z)) * (y_b + y_p) = 0)
    (hsum : ∀ U A : Point, (x_p, y_p) = coords U → (x, y) = coords A →
      (x', y') = coords (A + (U + A))) :
    ∃ k < 2, Acc B (j + 1) (2 * n + k) x' y' z' := by
  obtain ⟨hn, hz, hA⟩ := h
  obtain ⟨k, hk2, e, he, hkz, hU⟩ : ∃ k : ℕ, k < 2 ∧ ∃ e : ℤ, e = 2 * k - 1 ∧
      z' = z * 2 + (k : Fp) ∧ (x_p, y_p) = coords (e • B) := by
    rcases eq_zero_or_one_of_isBool (isBool_of_mul bool) with h0 | h1
    · refine ⟨0, by norm_num, -1, by norm_num, by push_cast; linear_combination h0, ?_⟩
      rw [h0] at y_switch
      have hy : y_p = -y_b := by linear_combination y_switch
      rw [neg_one_zsmul, coords_neg, ← hBc, hy]
    · refine ⟨1, by norm_num, 1, by norm_num, by push_cast; linear_combination h1, ?_⟩
      rw [h1] at y_switch
      have hy : y_p = y_b := by linear_combination -y_switch
      rw [one_zsmul, ← hBc, hy]
  refine ⟨k, hk2, ?_, ?_, ?_⟩
  · rw [pow_succ]
    omega
  · rw [hkz, hz]
    push_cast
    ring
  · rw [hsum _ _ hU hA, add_comm (e • B), acc_next B j n k e he]

namespace CompleteRound

/-- A complete round whose base cells hold `B` reads one more bit into the
accumulator. -/
theorem sound {base : Fp × Fp} {y_p : Fp} {acc : Fp × Fp} {z : Fp} {sum acc' : Fp × Fp}
    {z' : Fp} (h : Constraints base y_p acc z sum acc' z') {B : Point}
    (hB : base = coords B) {j n : ℕ} (hacc : Acc B j n acc.1 acc.2 z) :
    ∃ k < 2, Acc B (j + 1) (2 * n + k) acc'.1 acc'.2 z' :=
  Acc.complete_step (x_p := base.1) (y_b := base.2) hB hacc h.bool h.y_switch
    fun U A hU hA => h.add_acc.sound A (U + A) hA (h.add_base.sound U A hU hA)

end CompleteRound

/-! ## The last bit -/

/-- The last bit: the gate `LSB check` makes it Boolean and makes the cells `x_l`,
`y_l` hold the identity when it is set and `-B` otherwise; `hsum` is the complete
addition of that point to the accumulator. The 255 bits are those of `N`, and the
result is `[N + 2^254] B`. -/
theorem Acc.lsb {B : Point} {x_b y_b x_l y_l x y z x' y' z' : Fp} {n : ℕ}
    (hBc : (x_b, y_b) = coords B) (h : Acc B 254 n x y z)
    (bool : (z' - z * 2) * (1 - (z' - z * 2)) = 0)
    (lsb_x : (z' - z * 2) * x_l + (1 - (z' - z * 2)) * (x_l - x_b) = 0)
    (lsb_y : (z' - z * 2) * y_l + (1 - (z' - z * 2)) * (y_l + y_b) = 0)
    (hsum : ∀ L A : Point, (x_l, y_l) = coords L → (x, y) = coords A →
      (x', y') = coords (L + A)) :
    ∃ N, N < 2 ^ 255 ∧ N / 2 = n ∧ z' = (N : Fp) ∧ (x', y') = coords ((N + 2 ^ 254) • B) := by
  obtain ⟨hn, hz, hA⟩ := h
  rcases eq_zero_or_one_of_isBool (isBool_of_mul bool) with h0 | h1
  · refine ⟨2 * n, by omega, by omega, ?_, ?_⟩
    · rw [show z' = z * 2 by linear_combination h0, hz]
      push_cast
      ring
    · rw [h0] at lsb_x lsb_y
      have hL : (x_l, y_l) = coords (-B) := by
        rw [coords_neg, ← hBc, show x_l = x_b by linear_combination lsb_x,
          show y_l = -y_b by linear_combination lsb_y]
      rw [hsum _ _ hL hA, neg_add_eq_sub, succ_nsmul, add_sub_cancel_right]
  · refine ⟨2 * n + 1, by omega, by omega, ?_, ?_⟩
    · rw [show z' = z * 2 + 1 by linear_combination h1, hz]
      push_cast
      ring
    · rw [h1] at lsb_x lsb_y
      have hL : (x_l, y_l) = coords (0 : Point) := by
        rw [coords_zero, show x_l = 0 by linear_combination lsb_x,
          show y_l = 0 by linear_combination lsb_y]
      rw [hsum _ _ hL hA, zero_add, add_right_comm]

namespace Lsb

/-- The last bit, read from base cells that hold `B`: the 255 bits are those of some
`N`, which the last running sum holds, and the result is `[N + 2^254] B`. -/
theorem sound {base l acc : Fp × Fp} {z : Fp} {result : Fp × Fp} {z0 : Fp}
    (h : Constraints base l acc z result z0) {B : Point} (hB : base = coords B) {n : ℕ}
    (hacc : Acc B 254 n acc.1 acc.2 z) :
    ∃ N, N < 2 ^ 255 ∧ N / 2 = n ∧ z0 = (N : Fp) ∧ result = coords ((N + 2 ^ 254) • B) :=
  Acc.lsb (x_b := base.1) (y_b := base.2) (x_l := l.1) (y_l := l.2) hB hacc h.bool h.lsb_x
    h.lsb_y fun L A hL hA => h.add.sound L A hL hA

end Lsb

end Halo2.Gadgets.Ecc.Mul
