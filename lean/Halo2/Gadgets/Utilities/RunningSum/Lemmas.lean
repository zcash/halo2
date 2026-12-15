module

public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Utilities.RunningSum.Defs

/-!
# Running-sum decomposition: lemmas

Lemmas for the proofs of `Halo2.Gadgets.Utilities.RunningSum`: the digits of
`value`, what a running sum holds at each row (`eq_value`), and the window of a
running sum as a field element (`window_cast`, `window_eq_of_cast`). For the proofs
of `complete`, the running sum `sums` of an element: its windows are the digits of
the element (`sums_window`), each a word (`sums_window_below`), and it ends in zero
when the element is in range (`sums_eq_zero`); `sums_eight`, `sums_window_eight`,
and `sums_window_inRange` are these for windows of three bits.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.RunningSum
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-! ## Digits in a radix -/

variable {b : ℕ} {d : ℕ → ℕ}

@[simp] theorem value_zero (b : ℕ) (d : ℕ → ℕ) (s : ℕ) : value b d 0 s = 0 := rfl

theorem value_succ (b : ℕ) (d : ℕ → ℕ) (m s : ℕ) :
    value b d (m + 1) s = d s + b * value b d m (s + 1) := rfl

theorem value_one (b : ℕ) (d : ℕ → ℕ) (s : ℕ) : value b d 1 s = d s := by
  simp [value]

/-- The value depends only on the digits it is made of. -/
theorem value_congr {d' : ℕ → ℕ} :
    ∀ m s, (∀ i, s ≤ i → i < s + m → d i = d' i) → value b d m s = value b d' m s
  | 0, _, _ => rfl
  | m + 1, s, h => by
    rw [value_succ, value_succ, h s le_rfl (by omega),
      value_congr m (s + 1) fun i h₁ h₂ => h i (by omega) (by omega)]

/-- A number of `m` digits is less than `b^m`. -/
theorem value_lt : ∀ m s, (∀ i, s ≤ i → i < s + m → d i < b) → value b d m s < b ^ m
  | 0, _, _ => by simp
  | m + 1, s, hd => by
    have h1 := value_lt m (s + 1) fun i h₁ h₂ => hd i (by omega) (by omega)
    have h2 := hd s le_rfl (by omega)
    rw [value_succ, pow_succ]
    calc d s + b * value b d m (s + 1) < b + b * value b d m (s + 1) :=
          Nat.add_lt_add_right h2 _
      _ = b * (value b d m (s + 1) + 1) := by ring
      _ ≤ b * b ^ m := Nat.mul_le_mul_left _ h1
      _ = b ^ m * b := Nat.mul_comm _ _

/-- The low `j` digits and the rest. -/
theorem value_split (b : ℕ) (d : ℕ → ℕ) :
    ∀ j m s, value b d (j + m) s = value b d j s + b ^ j * value b d m (s + j)
  | 0, m, s => by simp
  | j + 1, m, s => by
    rw [show j + 1 + m = (j + m) + 1 by omega, value_succ, value_succ,
      value_split b d j m (s + 1), show s + 1 + j = s + (j + 1) by omega]
    ring

/-- The digits of the number are the digits it was made of. -/
theorem value_digit {j m : ℕ} (s : ℕ) (hd : ∀ i, s ≤ i → i < s + m → d i < b) (hj : j < m) :
    value b d m s / b ^ j % b = d (s + j) := by
  obtain ⟨k, rfl⟩ : ∃ k, m = j + (k + 1) := ⟨m - j - 1, by omega⟩
  have hdj := hd (s + j) (by omega) (by omega)
  have hb : 0 < b := by omega
  rw [value_split, Nat.add_mul_div_left _ _ (pow_pos hb j),
    Nat.div_eq_of_lt (value_lt j s fun i h₁ h₂ => hd i h₁ (by omega)), zero_add, value_succ,
    Nat.add_mul_mod_self_left, Nat.mod_eq_of_lt hdj]

/-! ## The running sum -/

/-- A value below a bound has a canonical representative below it. -/
theorem val_lt_of_below {n : ℕ} {x : Fp} (h : Below n x) : x.val < n := by
  obtain ⟨j, hj, rfl⟩ := h
  rw [ZMod.val_natCast]
  exact Nat.lt_of_le_of_lt (Nat.mod_le _ _) hj

/-- A running sum holds, at each row, the number whose digits are the windows from
that row on, plus the last cell shifted past them. -/
theorem eq_value {z : ℕ → Fp} {n : ℕ}
    (hz : ∀ i < n, z i - z (i + 1) * (b : Fp) = (d i : Fp)) :
    ∀ m s, s + m = n → z s = ((value b d m s : ℕ) : Fp) + z n * ((b ^ m : ℕ) : Fp)
  | 0, s, h => by
    obtain rfl : s = n := by omega
    simp
  | m + 1, s, h => by
    have ih := eq_value hz m (s + 1) (by omega)
    have hs := hz s (by omega)
    have hp : (((b ^ m : ℕ) : Fp)) = (b : Fp) ^ m := by push_cast; rfl
    rw [value_succ]
    push_cast
    rw [hp] at ih
    linear_combination hs + (b : Fp) * ih

/-- The window, as a field element, is the expression the gates use for it. -/
theorem window_cast (w : ℕ) (z : ℕ → Fp) (i : ℕ) :
    ((window w z i : ℕ) : Fp) = z i - z (i + 1) * ((2 ^ w : ℕ) : Fp) :=
  ZMod.natCast_zmod_val _

/-- A window that is below a bound, as a field element, is that number. -/
theorem window_eq_of_cast {w : ℕ} {z : ℕ → Fp} {i k : ℕ} (hk : k < p)
    (h : z i - z (i + 1) * ((2 ^ w : ℕ) : Fp) = (k : Fp)) : window w z i = k := by
  rw [window, h, ZMod.val_natCast, Nat.mod_eq_of_lt hk]

/-! ## The running sum of an element -/

/-- The running sum of an element starts at the element. -/
theorem sums_zero (w : ℕ) (x : Fp) : sums w x 0 = x := by
  unfold sums
  rw [pow_zero, Nat.div_one, ZMod.natCast_zmod_val]

/-- The window `z_i - 2^w * z_{i+1}` of the running sum of an element is the `i`-th
digit of the element in radix `2^w`. -/
theorem sums_window (w : ℕ) (x : Fp) (i : ℕ) :
    sums w x i - sums w x (i + 1) * ((2 ^ w : ℕ) : Fp) =
      ((x.val / (2 ^ w) ^ i % 2 ^ w : ℕ) : Fp) := by
  unfold sums
  rw [sub_eq_iff_eq_add, ← Nat.cast_mul, ← Nat.cast_add, pow_succ, ← Nat.div_div_eq_div_mul,
    Nat.mod_add_div']

/-- Each window of the running sum of an element is a `w`-bit word. -/
theorem sums_window_below (w : ℕ) (x : Fp) (i : ℕ) :
    Below (2 ^ w) (sums w x i - sums w x (i + 1) * ((2 ^ w : ℕ) : Fp)) := by
  rw [sums_window]
  exact Below.natCast (Nat.mod_lt _ (Nat.pow_pos (by decide)))

/-- The running sum of an element below `2^(w n)` ends in zero after `n` windows. -/
theorem sums_eq_zero {w n : ℕ} {x : Fp} (h : Below ((2 ^ w) ^ n) x) : sums w x n = 0 := by
  unfold sums
  rw [Nat.div_eq_of_lt (val_lt_of_below h), Nat.cast_zero]

/-! ## The running sum of an element in windows of three bits -/

/-- The cell `z_i` of the running sum of `x` in windows of three bits. -/
theorem sums_eight (x : Fp) (i : ℕ) : sums 3 x i = ((x.val / 8 ^ i : ℕ) : Fp) := by
  unfold sums
  rw [show (2 : ℕ) ^ 3 = 8 by norm_num]

/-- The window of row `w` of the running sum of `x` in windows of three bits, as the
gates state it, is the digit `w` of `x` in radix 8. -/
theorem sums_window_eight (x : Fp) (w : ℕ) :
    sums 3 x w - sums 3 x (w + 1) * 8 = ((x.val / 8 ^ w % 8 : ℕ) : Fp) := by
  have h := sums_window 3 x w
  rw [show (2 : ℕ) ^ 3 = 8 by norm_num] at h
  exact_mod_cast h

/-- The range constraint of a window of the running sum of an element in windows of
three bits. -/
theorem sums_window_inRange (x : Fp) (w : ℕ) :
    InRange 8 (sums 3 x w - sums 3 x (w + 1) * 8) := by
  rw [sums_window_eight]
  exact inRange_of_below (Below.natCast (Nat.mod_lt _ (by norm_num)))

end Halo2.Gadgets.Utilities.RunningSum
