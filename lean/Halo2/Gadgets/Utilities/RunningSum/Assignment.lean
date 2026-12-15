module

public import Halo2.Gadgets.Utilities.Assignment
public import Halo2.Gadgets.Utilities.RunningSum.Defs

/-!
# Running-sum decomposition: the running sum of an element

Lemmas for the proofs of `complete` of `Halo2.Gadgets.Utilities.RunningSum` and of
the gadgets that decompose an element by a running sum: the running sum `sums` of
an element. Its windows are the digits of the element (`sums_window`), each a word
(`sums_window_below`), and it ends in zero when the element is in range
(`sums_eq_zero`); `sums_eight`, `sums_window_eight`, and `sums_window_inRange` are
these for windows of three bits.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.RunningSum
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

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
  rw [Nat.div_eq_of_lt h.val_lt, Nat.cast_zero]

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
