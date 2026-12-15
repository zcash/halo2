module

public import Mathlib.GroupTheory.OrderOfElement
public import Mathlib.Algebra.BigOperators.Intervals
import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Ecc.MulFixed.Defs

/-!
# The windows of fixed-base scalar multiplication

The three fixed-base scalar multiplications of the ECC chip
(`halo2_gadgets/src/ecc/chip/mul_fixed.rs` and `mul_fixed/{full_width,base_field_elem,short}.rs`)
share the arithmetic of their windows, which this file holds. A scalar is split into
windows of three bits, least significant first. In a multiplication whose last window
is window `m`, window `w` with value `k` contributes the point `[(k + 2) * 8^w] B`,
except the last, which contributes `[k * 8^m - Σ_{j < m} 2 * 8^j] B`, so that the
offsets cancel and the points sum to `[n] B` (`compute_window_table` in
`ecc/chip/constants.rs`).

This is a module of lemmas that both directions of the three instructions use, not
the interface of a gadget: those are `FullWidth.lean`, `BaseFieldElem.lean`, and
`Short.lean`. The definitions are in `Defs.lean`. Here are the facts about the base
of a window table (`WindowTable.base_ne_zero` and `zsmul_ne_zero_of_lt`), about the
scalars of the windows and of the accumulator (`partialScalar`, `partialScalar_bound`,
and `partialScalar_add_last`), and the gate `complete addition` on the cells of two
points (`CompleteAdd.of_points`). What the rows establish for a scalar is in
`Sound.lean`, and the rows that the chip assigns are in `Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## Multiples of a base of prime order -/

/-- A multiple of a point other than the identity, by a positive integer less than
the group order, is not the identity. -/
theorem zsmul_ne_zero_of_lt {B : Point} (hB : B ≠ 0) (order : q • B = 0) {m : ℤ}
    (h0 : 0 < m) (hm : m < q) : m • B ≠ 0 := fun h =>
  absurd (Int.le_of_dvd h0 ((zsmul_eq_zero_iff_dvd hB order).mp h)) (not_le.mpr hm)

/-- The base of a window table is not the identity: `z` and `-0 + z` cannot be a
square and a non-square. -/
theorem WindowTable.base_ne_zero {m : ℕ} {B : Point} {coeff : ℕ → ℕ → Fp} {z : ℕ → Fp}
    (T : WindowTable m B coeff z) : B ≠ 0 := by
  rintro rfl
  have hs := T.square 0 (Nat.zero_le m) 0 (by norm_num)
  have hn := T.nonsquare 0 (Nat.zero_le m) 0 (by norm_num)
  rw [zsmul_zero, coords_zero] at hs hn
  simp only [neg_zero] at hn
  exact hn hs

/-! ## The windows of a scalar -/

/-- The scalar of a window before the last. -/
theorem windowScalar_of_lt {m w : ℕ} (h : w < m) (k : ℕ) :
    windowScalar m w k = ((k : ℤ) + 2) * 8 ^ w :=
  ite_eq_left h

/-- The sum of the offsets in closed form. -/
theorem seven_mul_offsetAcc (m : ℕ) : 7 * offsetAcc m = 2 * 8 ^ m - 2 := by
  induction m with
  | zero => simp [offsetAcc]
  | succ m ih =>
    have e : offsetAcc (m + 1) = offsetAcc m + 2 * 8 ^ m := Finset.sum_range_succ _ _
    rw [e, pow_succ]
    linear_combination ih

/-- The scalar of a window before the last is less than the group order. -/
theorem nine_mul_pow_lt {w : ℕ} (hw : w ≤ 83) : (9 : ℤ) * 8 ^ w < (q : ℕ) := by
  have hp : (8 : ℤ) ^ w ≤ 8 ^ 83 := pow_le_pow_right₀ (by norm_num) hw
  have hq : (9 : ℤ) * 8 ^ 83 < (q : ℕ) := by unfold q; norm_num
  linarith

/-- The sum of the scalars of the first `w` windows of `n`. -/
def partialScalar (n w : ℕ) : ℤ :=
  ∑ j ∈ Finset.range w, (((n / 8 ^ j % 8 : ℕ) : ℤ) + 2) * 8 ^ j

theorem partialScalar_succ (n w : ℕ) :
    partialScalar n (w + 1) = partialScalar n w + (((n / 8 ^ w % 8 : ℕ) : ℤ) + 2) * 8 ^ w :=
  Finset.sum_range_succ _ _

theorem partialScalar_one (n : ℕ) :
    partialScalar n 1 = (((n / 8 ^ 0 % 8 : ℕ) : ℤ) + 2) * 8 ^ 0 := by
  simp [partialScalar]

/-- The running sum is less than the scalar of any value of the next window. -/
theorem partialScalar_bound (n w : ℕ) : 7 * partialScalar n w + 9 ≤ 9 * 8 ^ w := by
  induction w with
  | zero => simp [partialScalar]
  | succ w ih =>
    rw [partialScalar_succ, pow_succ]
    have hd : ((n / 8 ^ w % 8 : ℕ) : ℤ) ≤ 7 := by
      have := Nat.mod_lt (n / 8 ^ w) (by norm_num : 8 > 0)
      omega
    have : (0 : ℤ) < 8 ^ w := by positivity
    nlinarith

/-- The scalar of the accumulator is positive from row `1` on. -/
theorem partialScalar_pos (n : ℕ) {w : ℕ} (hw : 1 ≤ w) : 0 < partialScalar n w := by
  obtain ⟨v, rfl⟩ : ∃ v, w = v + 1 := ⟨w - 1, by omega⟩
  rw [partialScalar_succ]
  have h0 : 0 ≤ partialScalar n v := Finset.sum_nonneg fun j _ => by positivity
  have h1 : (0 : ℤ) < (((n / 8 ^ v % 8 : ℕ) : ℤ) + 2) * 8 ^ v := by positivity
  linarith

/-- The windows of a natural number in radix 8 sum to it. -/
theorem sum_windows (n m : ℕ) :
    ∑ j ∈ Finset.range m, (n / 8 ^ j % 8) * 8 ^ j = n % 8 ^ m := by
  induction m with
  | zero => simp [Nat.mod_one]
  | succ m ih => rw [Finset.sum_range_succ, ih, Nat.mod_pow_succ, Nat.mul_comm]

/-- The scalars of the windows of a number below `8 ^ (m + 1)` sum to it. -/
theorem partialScalar_add_last {m n : ℕ} (hn : n < 8 ^ (m + 1)) :
    windowScalar m m (n / 8 ^ m % 8) + partialScalar n m = (n : ℤ) := by
  have h := sum_windows n (m + 1)
  rw [Nat.mod_eq_of_lt hn, Finset.sum_range_succ] at h
  have hz : ((∑ j ∈ Finset.range m, (n / 8 ^ j % 8) * 8 ^ j : ℕ) : ℤ) +
      ((n / 8 ^ m % 8 : ℕ) : ℤ) * 8 ^ m = (n : ℤ) := by exact_mod_cast h
  have hs : partialScalar n m =
      ((∑ j ∈ Finset.range m, (n / 8 ^ j % 8) * 8 ^ j : ℕ) : ℤ) + offsetAcc m := by
    simp only [partialScalar, offsetAcc]
    push_cast
    rw [← Finset.sum_add_distrib]
    exact Finset.sum_congr rfl fun j _ => by ring
  simp only [windowScalar, lt_irrefl, ite_false]
  rw [hs]
  linear_combination hz

/-! ## The complete addition of the last window -/

/-- The gate `complete addition` on the cells of any two points and of their sum, with
the slope and the inverses that `add` assigns. -/
theorem CompleteAdd.assignment (P Q : Point) :
    CompleteAdd (coords P).1 (coords P).2 (coords Q).1 (coords Q).2
      (Add.lambda (coords P) (coords Q)) (Add.alpha (coords P) (coords Q))
      (Add.beta (coords P)) (Add.gamma (coords Q)) (Add.delta (coords P) (coords Q))
      (coords (P + Q)).1 (coords (P + Q)).2 :=
  let h := Add.assignment_constraints P Q
  ⟨h.c1, h.c2, h.c3a, h.c3b, h.c3c, h.c3d, h.c4a, h.c4b, h.c5a, h.c5b, h.c6a, h.c6b⟩

/-- The gate `complete addition` on the cells of any two points and of their sum, with
some slope and inverses: those of `CompleteAdd.assignment`. -/
theorem CompleteAdd.of_points (P Q : Point) :
    ∃ lam alpha beta gamma delta : Fp,
      CompleteAdd (coords P).1 (coords P).2 (coords Q).1 (coords Q).2 lam alpha beta gamma
        delta (coords (P + Q)).1 (coords (P + Q)).2 :=
  ⟨_, _, _, _, _, CompleteAdd.assignment P Q⟩

end Halo2.Gadgets.Ecc.MulFixed
