module

public import Halo2.Gadgets.Utilities.RunningSum.Assignment

/-!
# Canonical encodings of base-field elements: the lemmas of `complete`

A gadget that decomposes a field element into a low part `lo` of 254 bits and a top
bit checks that the decomposition is canonical: when the top bit is set, `lo` is less
than `t_p`, where `p = 2^254 + t_p`. It checks this with a running sum of the shifted
low part `lo + B - t_p`, for a bound `B` that is at least `t_p`: the shifted low part
is below `B` exactly when `lo` is less than `t_p`. The CommitIvk and NoteCommit
gadgets of the Orchard circuit make this check.

The lemmas here say, for a proof of `complete`, that the natural number of a field
element passes the check: it is below `2^254 + t_p` (`val_lt_literal`, with `t_p` as
a numeral, and `tp_lt`); the cell that the check multiplies by the top bit is zero
when the bit is set (`top_mul_eq_zero`); and the shifted low part of a canonical
encoding is below its bound (`prime_below`), so its running sum is zero after `n`
words of ten bits (`sums_prime_eq_zero`). The argument of a proof of `sound` is in
`Halo2/Gadgets/Utilities/Canonical/Sound.lean`. Nothing here depends on a
transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Canonical
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The natural number of a field element is below `2^254 + t_p`, with `t_p` as a
numeral. -/
theorem val_lt_literal (x : Fp) : x.val < 2 ^ 254 + 0x224698fc094cf91b992d30ed00000001 := by
  have h : x.val < p := ZMod.val_lt x
  exact lt_of_lt_of_eq h p_eq

/-- `t_p` is below `2^126`. -/
theorem tp_lt : tp < 2 ^ 126 := by
  unfold tp
  norm_num

/-- A canonicity check `top * z = 0` holds when `z` is zero whenever the top bit is
set. -/
theorem top_mul_eq_zero {top : ℕ} {z : Fp} (htop : top ≤ 1) (h : top = 1 → z = 0) :
    (top : Fp) * z = 0 := by
  rcases Nat.le_one_iff_eq_zero_or_eq_one.1 htop with rfl | rfl
  · rw [Nat.cast_zero, zero_mul]
  · rw [h rfl, mul_zero]

/-- The shifted low part of a canonical encoding: for `lo` less than `t_p`, the field
element `lo + B + 2^254`, which is `lo + B - t_p`, is below `B`, for every bound `B`
that is at least `t_p`. -/
theorem prime_below {lo B : ℕ} (hlo : lo < tp) (hB : tp ≤ B) :
    Below B ((lo : Fp) + (B : Fp) + ((2 ^ 254 : ℕ) : Fp)) := by
  obtain ⟨j, hj⟩ : ∃ j, lo + B = j + tp := ⟨lo + B - tp, by omega⟩
  refine ⟨j, by omega, ?_⟩
  have h1 := congrArg (Nat.cast : ℕ → Fp) hj
  have h2 : ((2 ^ 254 + tp : ℕ) : Fp) = 0 := by rw [← p_eq, ZMod.natCast_self]
  push_cast at h1 h2 ⊢
  linear_combination h1 + h2

/-- The running sum of the shifted low part of a canonical encoding is zero after `n`
words of ten bits, when `2^(10 n)` is at least `t_p`. -/
theorem sums_prime_eq_zero {lo n : ℕ} {x : Fp} (hlo : lo < tp) (hn : tp ≤ 2 ^ (10 * n))
    (hx : x = (lo : Fp) + ((2 ^ (10 * n) : ℕ) : Fp) + ((2 ^ 254 : ℕ) : Fp)) :
    RunningSum.sums 10 x n = 0 := by
  refine RunningSum.sums_eq_zero ?_
  rw [← pow_mul, hx]
  exact prime_below hlo hn

end Halo2.Gadgets.Utilities.Canonical
