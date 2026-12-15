module

public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Ecc.MulFixed.Common
public import Halo2.Gadgets.Ecc.MulFixed.Sound
public import Halo2.Gadgets.Ecc.MulFixed.Short.Sound
public import Halo2.Gadgets.Ecc.MulFixed.Assignment
import Mathlib.Tactic.Ring

/-!
# Fixed-base scalar multiplication by a short signed scalar

The instruction `FixedPointShort::mul` of `halo2_gadgets/src/ecc.rs`, which the ECC
chip implements in `halo2_gadgets/src/ecc/chip/mul_fixed/short.rs`. Its inputs are
two cells, a magnitude and a sign, and its output is a point.

It differs from the full-width multiplication in four ways.

- The magnitude has 22 windows of three bits instead of 85, so the last window is
  window 21.
- The windows are not witnessed but derived from a running sum `z_0, …, z_22` that
  starts at the magnitude and ends at zero: window `w` is `z_w - 8 * z_{w+1}`, and
  each is constrained to three bits.
- The last window, which equals `z_21`, is constrained to one bit, so that the
  magnitude is less than `2 * 8^21 = 2^64`.
- A sign `s` with `s^2 = 1` multiplies the `y`-coordinate of the product, which
  negates the point when `s = -1`.

`Contract` says that the magnitude is a number `n` below `2^64`, that the sign is `1`
or `-1`, and that the point is `[n] B` or `[-n] B` accordingly. `Constraints` are the
gates "range check" and "Running sum coordinates check" on the 22 rows, "incomplete
addition" on rows 1 to 20, "complete addition" for the last window, and "Short
fixed-base mul gate". `sound` says that the constraints give the contract, and
`complete` that every magnitude, sign, and point of the contract have cells that
satisfy the constraints.

`WindowTable`, `Rows`, and `CompleteAdd`, which these statements use, are defined in
`MulFixed/Defs.lean`, the lemmas of the proof of `sound` are in `MulFixed/Sound.lean`
and `Short/Sound.lean`, and the rows that the chip assigns in
`MulFixed/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.Short
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc
open Halo2.Gadgets.Utilities.RunningSum (sums_eight sums_window_eight sums_window_inRange)

/-- What multiplication of the fixed base `B` by a short signed scalar provides, over
its roles: `magnitude` and `sign` are the input cells and `out` are the cells of the
output point.

The chip itself establishes that the magnitude is a number `n` below `2^64` and that
the sign is `1` or `-1`; the point is the integer multiple `[n] B` or `[-n] B`. When
`n = 0` the sign is not determined by the point, which is the identity `(0, 0)`. -/
def Contract (B : Point) (magnitude sign : Fp) (out : Fp × Fp) : Prop :=
  ∃ n : ℕ, n < 2 ^ 64 ∧ magnitude = (n : Fp) ∧
    ((sign = 1 ∧ out = coords ((n : ℤ) • B)) ∨ (sign = -1 ∧ out = coords ((-(n : ℤ)) • B)))

/-- The constraints of multiplication by a short signed scalar, for the fixed cells
`coeff` and `zt` of the window table. The running sum is `z`, with `z 0` the
magnitude; `y_r` is the `y`-coordinate of the unsigned product, whose `x`-coordinate
`out.1` is also that of the output; and `out.2` is the cell `y_var`. -/
structure Constraints (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp) (z x y u ax ay : ℕ → Fp)
    (lam alpha beta gamma delta y_r sign : Fp) (out : Fp × Fp) : Prop where
  /-- The coordinate checks, on the windows of the running sum, and the incomplete
  additions. -/
  rows : Rows 21 coeff zt (fun w => z w - z (w + 1) * 8) x y u ax ay
  /-- "range check": each window of the running sum is three bits. -/
  range : ∀ w < 22, InRange 8 (z w - z (w + 1) * 8)
  /-- The running sum ends in zero. -/
  final : z 22 = 0
  /-- The complete addition of the last window, which gives the unsigned product. -/
  add : CompleteAdd (x 21) (y 21) (ax 21) (ay 21) lam alpha beta gamma delta out.1 y_r
  /-- "last_window_check": the last window is a bit. -/
  last_window_check : IsBool (z 21)
  /-- "sign_check": the sign is `1` or `-1`. -/
  sign_check : sign * sign - 1 = 0
  /-- "y_check": the output's `y` is that of the unsigned product or its negation. -/
  y_check : (out.2 - y_r) * (out.2 + y_r) = 0
  /-- "negation_check": the sign relates the two. -/
  negation_check : sign * out.2 - y_r = 0

/-- Fixed-base scalar multiplication by a short signed scalar is sound: for a base of
the group's order whose window table the fixed cells hold, the constraints give the
contract for the magnitude `z 0`. -/
theorem sound {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {z x y u ax ay : ℕ → Fp}
    {lam alpha beta gamma delta y_r sign : Fp} {out : Fp × Fp}
    (T : WindowTable 21 B coeff zt) (order : q • B = 0)
    (h : Constraints coeff zt z x y u ax ay lam alpha beta gamma delta y_r sign out) :
    Contract B (z 0) sign out := by
  obtain ⟨n, hn, h0, hw⟩ :=
    runningSum_sound (zc := z) (N := 22) (fun w hw => below_of_inRange_eight (h.range w hw))
      h.final
  have h21 : z 21 = ((n / 8 ^ 21 % 8 : ℕ) : Fp) := by
    have h21 := hw 21 (by norm_num)
    rw [show (21 : ℕ) + 1 = 22 from rfl, h.final, zero_mul, sub_zero] at h21
    exact h21
  have hn64 : n < 2 ^ 64 := lt_two_pow_64 hn (eq_zero_or_one_of_isBool h.last_window_check) h21
  have hP : (out.1, y_r) = coords (n • B) :=
    rows_sound T order (by norm_num) (by norm_num) h.rows h.add hn fun w hw21 => hw w (by omega)
  exact ⟨n, hn64, h0, signed_sound h.sign_check hP h.negation_check⟩

/-- Fixed-base scalar multiplication by a short signed scalar is complete: for a base
of the group's order whose window table the fixed cells hold, every magnitude, sign,
and point of the contract have cells that satisfy the constraints, whose running sum
starts at the magnitude. That is every magnitude below `2^64` with either sign,
zero included: the unsigned product is then the identity, which the complete
addition of the last window gives, and no incomplete addition of the rows meets
equal or opposite points or the identity. -/
theorem complete {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {magnitude sign : Fp}
    {out : Fp × Fp} (T : WindowTable 21 B coeff zt) (order : q • B = 0)
    (h : Contract B magnitude sign out) :
    ∃ (z x y u ax ay : ℕ → Fp) (lam alpha beta gamma delta y_r : Fp),
      z 0 = magnitude ∧
      Constraints coeff zt z x y u ax ay lam alpha beta gamma delta y_r sign out := by
  obtain ⟨n, hn, rfl, hs⟩ := h
  have hval : (n : Fp).val = n :=
    ZMod.val_natCast_of_lt (lt_trans hn (by unfold p; norm_num))
  have hn8 : n < 8 ^ (21 + 1) := lt_trans hn (by norm_num)
  obtain ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, hrows, hadd⟩ :=
    ladder_complete
      (k := fun w => Utilities.RunningSum.sums 3 (n : Fp) w
        - Utilities.RunningSum.sums 3 (n : Fp) (w + 1) * 8)
      T order (by norm_num) (by norm_num) hn8
      fun w _ => by rw [sums_window_eight, hval]
  have hfinal : Utilities.RunningSum.sums 3 (n : Fp) 22 = 0 := by
    rw [sums_eight, hval, Nat.div_eq_of_lt hn8, Nat.cast_zero]
  have hlast : IsBool (Utilities.RunningSum.sums 3 (n : Fp) 21) := by
    have h2 : n / 8 ^ 21 < 2 := Nat.div_lt_of_lt_mul (lt_of_lt_of_eq hn (by norm_num))
    have h01 : n / 8 ^ 21 = 0 ∨ n / 8 ^ 21 = 1 := by omega
    rw [isBool_iff, sums_eight, hval]
    rcases h01 with e | e <;> rw [e]
    · exact Or.inl Nat.cast_zero
    · exact Or.inr Nat.cast_one
  rcases hs with ⟨rfl, rfl⟩ | ⟨rfl, rfl⟩
  · rw [natCast_zsmul]
    exact ⟨Utilities.RunningSum.sums 3 (n : Fp), x, y, u, ax, ay, lam, alpha, beta, gamma, delta,
      (coords (n • B)).2, Utilities.RunningSum.sums_zero 3 _, hrows,
      fun w _ => sums_window_inRange _ w, hfinal, hadd, hlast, by ring, by ring, by ring⟩
  · rw [neg_zsmul, natCast_zsmul, coords_neg]
    exact ⟨Utilities.RunningSum.sums 3 (n : Fp), x, y, u, ax, ay, lam, alpha, beta, gamma, delta,
      (coords (n • B)).2, Utilities.RunningSum.sums_zero 3 _, hrows,
      fun w _ => sums_window_inRange _ w, hfinal, hadd, hlast, by ring,
      by dsimp only; ring, by dsimp only; ring⟩

end Halo2.Gadgets.Ecc.MulFixed.Short
