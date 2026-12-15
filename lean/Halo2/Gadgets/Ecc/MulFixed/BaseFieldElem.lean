module

public import Halo2.Gadgets.Ecc.MulFixed.Common
public import Halo2.Gadgets.Ecc.MulFixed.Sound
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.Defs
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.Sound
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.Assignment
public import Halo2.Gadgets.Utilities.LookupRangeCheck

/-!
# Fixed-base scalar multiplication by a base-field element

The instruction `FixedPointBaseField::mul` of `halo2_gadgets/src/ecc.rs`, which the
ECC chip implements in `halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`. Its
input is a cell `α` of the base field, and its output is a point.

The chip multiplies with the same 85 rows as a full-width scalar, but the windows
are not witnessed: a running sum `z_0 = α`, `z_{w+1} = (z_w - k_w) / 8`, `z_85 = 0`
is, and row `w` uses `k_w = z_w - 8 * z_{w+1}`, which a range constraint makes a
3-bit window. The windows are then the digits in radix 8 of some `n < 2^255` that is
`α` modulo `p`, of which there are two when `α < 2^255 - p`.

The gate "Canonicity checks" leaves only `n = α`. It splits `z_84`, the last
window, into `α_1` of two bits and the bit `α_2`, the bit 254 of `n`. When
`α_2 = 0`, `n < 2^254 < p`. When `α_2 = 1`, it forces `α_1 = 0`, the windows 44 to
83 to be zero, the window 43 to be a bit, so that the low part `α_0` of `n` is less
than `2^130`, and `α_0 + 2^130 - t_p` to be less than `2^130`, where
`t_p = p - 2^254`; hence `α_0 < t_p` and `n = 2^254 + α_0 < p`.

`Contract` says that the point is `[α] B` for the integer `α`. `Constraints` are the
gates "range check" and "Running sum coordinates check" on the 85 rows, "incomplete
addition" on rows 1 to 83, "complete addition" for the last window, "Canonicity
checks", and what the range check of `α_0 + 2^130 - t_p` in 13 words of ten bits
(`LookupRangeCheck::witness_check`) provides. `Gates` is what the gates state: the
same with the constraints of that range check, its running sum and its lookups into
a table, in place of what it provides. `Gates` give `Constraints` when the table
holds only ten-bit words (`Gates.constraints`).

`sound` says that `Constraints` give the contract, and `Gates.sound` that `Gates`
do. `complete` says that every input has cells that satisfy `Gates`, for a table
that holds every ten-bit word, and whose output is the point of the contract.

`WindowTable`, `Rows`, and `CompleteAdd`, which these statements use, are defined in
`MulFixed/Defs.lean`, and `t_p` in `BaseFieldElem/Defs.lean`. The lemmas of the
proof of `sound` are in `MulFixed/Sound.lean` and `BaseFieldElem/Sound.lean`, which
has the canonicity argument. The rows that the chip assigns are in
`MulFixed/Assignment.lean`, and the cells of the canonicity checks in
`BaseFieldElem/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc
open Halo2.Gadgets.Utilities.RunningSum (sums_eight sums_window_eight sums_window_inRange)

/-- What multiplication of the fixed base `B` by a base-field element provides, over
its roles: `α` is the input cell and `out` are the cells of the output point. The
point is `[α] B` for the integer `α` below `p`; no other representative of `α` modulo
`p` is possible. -/
def Contract (B : Point) (α : Fp) (out : Fp × Fp) : Prop := out = coords (α.val • B)

/-- The constraints of multiplication by a base-field element, for the fixed cells
`coeff` and `zt` of the window table. The running sum is `z`, with `z 0` the input;
`a1`, `a2` are `α_1`, `α_2`; `a0'` is `α_0 + 2^130 - t_p`; and `z13` is the last
running sum of the range check of `a0'` in 13 words of ten bits. -/
structure Constraints (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp) (z x y u ax ay : ℕ → Fp)
    (lam alpha beta gamma delta : Fp) (a0' z13 a1 a2 : Fp) (out : Fp × Fp) : Prop where
  /-- The coordinate checks, on the windows of the running sum, and the incomplete
  additions. -/
  rows : Rows 84 coeff zt (fun w => z w - z (w + 1) * 8) x y u ax ay
  /-- "range check": each window of the running sum is three bits. -/
  range : ∀ w < 85, InRange 8 (z w - z (w + 1) * 8)
  /-- The running sum ends in zero. -/
  final : z 85 = 0
  /-- The complete addition of the last window. -/
  add : CompleteAdd (x 84) (y 84) (ax 84) (ay 84) lam alpha beta gamma delta out.1 out.2
  /-- "MSB = 1 => alpha_1 = 0". -/
  c1 : a2 * a1 = 0
  /-- "MSB = 1 => alpha_0_hi_120 = 0". -/
  c2 : a2 * (z 44 - z 84 * ((2 ^ 120 : ℕ) : Fp)) = 0
  /-- "MSB = 1 => a_43 = 0 or 1". -/
  c3 : a2 * ((z 43 - z 44 * 8) * (1 - (z 43 - z 44 * 8))) = 0
  /-- "MSB = 1 => z_13_alpha_0_prime = 0". -/
  c4 : a2 * z13 = 0
  /-- "alpha_1_range_check". -/
  a1_range : InRange 4 a1
  /-- "alpha_2_range_check". -/
  a2_bool : IsBool a2
  /-- "z_84_alpha_check". -/
  c7 : z 84 - (a1 + a2 * 4) = 0
  /-- "alpha_0_prime check". -/
  c8 : a0' - (z 0 - z 84 * ((2 ^ 252 : ℕ) : Fp) + ((2 ^ 130 : ℕ) : Fp)
    - -((2 ^ 254 : ℕ) : Fp)) = 0
  /-- The range check of `a0'` in 13 words of ten bits: when its last running sum is
  zero, `a0'` is below `2^130`. -/
  prime : z13 = 0 → Below (2 ^ 130) a0'

/-- Fixed-base scalar multiplication by a base-field element is sound: for a base of
the group's order whose window table the fixed cells hold, the constraints give the
contract for the input `z 0`. -/
theorem sound {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {z x y u ax ay : ℕ → Fp}
    {lam alpha beta gamma delta : Fp} {a0' z13 a1 a2 : Fp} {out : Fp × Fp}
    (T : WindowTable 84 B coeff zt) (order : q • B = 0)
    (h : Constraints coeff zt z x y u ax ay lam alpha beta gamma delta a0' z13 a1 a2 out) :
    Contract B (z 0) out := by
  have hp : p < 8 ^ (84 + 1) := by unfold p; norm_num
  have hk := canonical_windows (fun w hw => below_of_inRange_eight (h.range w hw)) h.final
    h.c1 h.c2 h.c3 h.c4 (below_of_inRange_four h.a1_range) (bit_of_isBool h.a2_bool) h.c7 h.c8
    h.prime
  exact rows_sound T order (by norm_num) (by norm_num) h.rows h.add
    (lt_trans (ZMod.val_lt (z 0)) hp) fun w hw => hk w (by omega)

/-- The constraints of multiplication by a base-field element, with the range check
of `a0'` as the constraints of its region instead of what they provide. The fields
are those of `Constraints`, except that `zs` is the running sum of the range check of
`a0'` in 13 words of ten bits, each looked up in `table`
(`LookupRangeCheck::witness_check`, which is not strict), and `zs 13` is the cell
`z13`. -/
structure Gates (table : List Fp) (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp)
    (z x y u ax ay : ℕ → Fp) (lam alpha beta gamma delta : Fp) (a0' : Fp) (zs : ℕ → Fp)
    (a1 a2 : Fp) (out : Fp × Fp) : Prop where
  /-- The coordinate checks, on the windows of the running sum, and the incomplete
  additions. -/
  rows : Rows 84 coeff zt (fun w => z w - z (w + 1) * 8) x y u ax ay
  /-- "range check": each window of the running sum is three bits. -/
  range : ∀ w < 85, InRange 8 (z w - z (w + 1) * 8)
  /-- The running sum ends in zero. -/
  final : z 85 = 0
  /-- The complete addition of the last window. -/
  add : CompleteAdd (x 84) (y 84) (ax 84) (ay 84) lam alpha beta gamma delta out.1 out.2
  /-- "MSB = 1 => alpha_1 = 0". -/
  c1 : a2 * a1 = 0
  /-- "MSB = 1 => alpha_0_hi_120 = 0". -/
  c2 : a2 * (z 44 - z 84 * ((2 ^ 120 : ℕ) : Fp)) = 0
  /-- "MSB = 1 => a_43 = 0 or 1". -/
  c3 : a2 * ((z 43 - z 44 * 8) * (1 - (z 43 - z 44 * 8))) = 0
  /-- "MSB = 1 => z_13_alpha_0_prime = 0". -/
  c4 : a2 * zs 13 = 0
  /-- "alpha_1_range_check". -/
  a1_range : InRange 4 a1
  /-- "alpha_2_range_check". -/
  a2_bool : IsBool a2
  /-- "z_84_alpha_check". -/
  c7 : z 84 - (a1 + a2 * 4) = 0
  /-- "alpha_0_prime check". -/
  c8 : a0' - (z 0 - z 84 * ((2 ^ 252 : ℕ) : Fp) + ((2 ^ 130 : ℕ) : Fp)
    - -((2 ^ 254 : ℕ) : Fp)) = 0
  /-- The range check of `a0'` in 13 words of ten bits, which is not strict. -/
  prime : Utilities.LookupRangeCheck.RangeCheck.Constraints 10 13 false table a0' zs

/-- With a table of ten-bit words, `Gates` give `Constraints`, with the
last running sum of the range check for `z13`. -/
theorem Gates.constraints {table : List Fp} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp}
    {z x y u ax ay : ℕ → Fp} {lam alpha beta gamma delta : Fp} {a0' : Fp} {zs : ℕ → Fp}
    {a1 a2 : Fp} {out : Fp × Fp} (ht : RangeTable 10 table)
    (h : Gates table coeff zt z x y u ax ay lam alpha beta gamma delta a0' zs a1 a2
      out) :
    Constraints coeff zt z x y u ax ay lam alpha beta gamma delta a0' (zs 13) a1 a2 out :=
  ⟨h.rows, h.range, h.final, h.add, h.c1, h.c2, h.c3, h.c4, h.a1_range, h.a2_bool, h.c7, h.c8,
    fun hz => by
      have hb := (Utilities.LookupRangeCheck.RangeCheck.sound ht h.prime).below_mul (c := 1)
        ⟨0, by norm_num, by rw [hz, Nat.cast_zero]⟩
      rwa [show 2 ^ (10 * 13) * 1 = 2 ^ 130 by norm_num] at hb⟩

/-- `sound` from the gates: for a base of the group's order whose window table the
fixed cells hold, and a table of ten-bit words, `Gates` give the contract for the
input `z 0`. -/
theorem Gates.sound {B : Point} {table : List Fp} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp}
    {z x y u ax ay : ℕ → Fp} {lam alpha beta gamma delta : Fp} {a0' : Fp} {zs : ℕ → Fp}
    {a1 a2 : Fp} {out : Fp × Fp} (T : WindowTable 84 B coeff zt) (order : q • B = 0)
    (ht : RangeTable 10 table)
    (h : Gates table coeff zt z x y u ax ay lam alpha beta gamma delta a0' zs a1 a2 out) :
    Contract B (z 0) out :=
  BaseFieldElem.sound T order (h.constraints ht)

/-- Fixed-base scalar multiplication by a base-field element is complete: for a base
of the group's order whose window table the fixed cells hold, and a table that holds
every ten-bit word, every input `α` has cells that satisfy `Gates`, whose
running sum starts at `α` and whose output cells hold `[α] B`. There is no
exceptional input: no incomplete addition of the rows meets equal or opposite points
or the identity, and the canonicity checks hold on either side of `2^254`. -/
theorem complete {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {table : List Fp}
    (T : WindowTable 84 B coeff zt) (order : q • B = 0) (ht : FullRangeTable 10 table)
    (α : Fp) :
    ∃ (z x y u ax ay zs : ℕ → Fp) (lam alpha beta gamma delta a0' a1 a2 : Fp),
      z 0 = α ∧
      Gates table coeff zt z x y u ax ay lam alpha beta gamma delta a0' zs a1 a2
        (coords (α.val • B)) := by
  have hp : p < 8 ^ (84 + 1) := by unfold p; norm_num
  obtain ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, hrows, hadd⟩ :=
    ladder_complete
      (k := fun w => Utilities.RunningSum.sums 3 α w - Utilities.RunningSum.sums 3 α (w + 1) * 8)
      T order (by norm_num) (by norm_num) (lt_trans (ZMod.val_lt α) hp)
      fun w _ => sums_window_eight α w
  exact ⟨Utilities.RunningSum.sums 3 α, x, y, u, ax, ay,
    Utilities.RunningSum.sums 10 (alpha0Prime α), lam, alpha, beta, gamma, delta, alpha0Prime α,
    alpha1 α, alpha2 α, Utilities.RunningSum.sums_zero 3 α, hrows,
    fun w _ => sums_window_inRange α w, sums_final α, hadd, canon_c1 α, canon_c2 α, canon_c3 α,
    canon_c4 α, alpha1_range α, alpha2_bool α, z84_alpha_check α, alpha0Prime_check α,
    Utilities.LookupRangeCheck.RangeCheck.complete ht fun h => absurd h Bool.false_ne_true⟩

end Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
