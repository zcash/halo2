module

public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Utilities.RunningSum.Defs

/-!
# Running-sum decomposition: lemmas

Lemmas for the proofs of `Halo2.Gadgets.Utilities.RunningSum`: the digits of
`value`, what a running sum holds at each row (`eq_value`), and the window of a
running sum as a field element (`window_cast`, `window_eq_of_cast`).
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

end Halo2.Gadgets.Utilities.RunningSum
