module

public import Halo2.Gadgets.Ecc.MulFixed.Common
public import Halo2.Gadgets.Ecc.MulFixed.Sound
public import Halo2.Gadgets.Ecc.MulFixed.Assignment

/-!
# Full-width fixed-base scalar multiplication

The instruction `FixedPoint::mul` of `halo2_gadgets/src/ecc.rs`, which the ECC chip
implements in `halo2_gadgets/src/ecc/chip/mul_fixed/full_width.rs`. It takes no
cell: the scalar is a private value of the scalar field, which the chip witnesses as
85 windows of three bits. Its outputs are the point and the scalar, that is, the
window cells.

`Contract` says that the windows are the digits in radix 8 of a number below `2^255`
and that the point is that multiple of the base. `Constraints` are the gates
"Full-width fixed-base scalar mul" on the 85 rows, "incomplete addition" on rows 1 to
83, and "complete addition" for the last window. `sound` says that the constraints
give the contract, and `complete` that the window cells and the point of the
contract, for every number below `2^255`, have cells that satisfy the constraints.

`WindowTable`, `Rows`, and `CompleteAdd`, which these statements use, are defined in
`MulFixed/Defs.lean`, the lemmas of the proof of `sound` are in `MulFixed/Sound.lean`,
and the rows that the chip assigns in `MulFixed/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.FullWidth
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- What full-width multiplication of the fixed base `B` provides, over its output
roles: `k w` is the cell of window `w` of the scalar, and `out` are the cells of the
point.

The windows are the 85 digits in radix 8 of a number `n` below `2^255`, and the
point is `[n] B`. Nothing makes `n` less than the group order: the scalar that the
windows denote is `n` modulo the order, and each scalar below `2^255 - q` has two
encodings. -/
def Contract (B : Point) (k : ℕ → Fp) (out : Fp × Fp) : Prop :=
  ∃ n : ℕ, n < 2 ^ 255 ∧ (∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) ∧ out = coords (n • B)

/-- The constraints of full-width multiplication, for the fixed cells `coeff` and
`zt` of the window table: `Rows` with the window cells `k`, the three-bit range
constraint of each window, and the complete addition of the point of window 84 to
the accumulator, whose output is `out`. -/
structure Constraints (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp) (k x y u ax ay : ℕ → Fp)
    (lam alpha beta gamma delta : Fp) (out : Fp × Fp) : Prop where
  /-- The coordinate checks and the incomplete additions. -/
  rows : Rows 84 coeff zt k x y u ax ay
  /-- "window range check": each window is three bits. -/
  range : ∀ w < 85, InRange 8 (k w)
  /-- The complete addition of the last window. -/
  add : CompleteAdd (x 84) (y 84) (ax 84) (ay 84) lam alpha beta gamma delta out.1 out.2

/-- Full-width fixed-base scalar multiplication is sound: for a base of the group's
order whose window table the fixed cells hold, the constraints give the contract. -/
theorem sound {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {k x y u ax ay : ℕ → Fp}
    {lam alpha beta gamma delta : Fp} {out : Fp × Fp}
    (T : WindowTable 84 B coeff zt) (order : q • B = 0)
    (h : Constraints coeff zt k x y u ax ay lam alpha beta gamma delta out) :
    Contract B k out := by
  obtain ⟨n, hn, hk⟩ := exists_scalar_of_windows 85 fun w hw => below_of_inRange_eight (h.range w hw)
  refine ⟨n, by rw [show (2 : ℕ) ^ 255 = 8 ^ 85 by norm_num]; exact hn, hk, ?_⟩
  exact rows_sound T order (by norm_num) (by norm_num) h.rows h.add hn
    fun w hw => hk w (by omega)

/-- Full-width fixed-base scalar multiplication is complete: for a base of the group's
order whose window table the fixed cells hold, the window cells of every number below
`2^255` and the cells of that multiple of the base have cells of the rows and of the
last addition that satisfy the constraints. There is no exceptional scalar: no
incomplete addition of the rows meets equal or opposite points or the identity. -/
theorem complete {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {k : ℕ → Fp} {out : Fp × Fp}
    (T : WindowTable 84 B coeff zt) (order : q • B = 0) (h : Contract B k out) :
    ∃ (x y u ax ay : ℕ → Fp) (lam alpha beta gamma delta : Fp),
      Constraints coeff zt k x y u ax ay lam alpha beta gamma delta out := by
  obtain ⟨n, hn, hk, rfl⟩ := h
  rw [show (2 : ℕ) ^ 255 = 8 ^ (84 + 1) by norm_num] at hn
  obtain ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, hrows, hadd⟩ :=
    ladder_complete T order (by norm_num) (by norm_num) hn fun w hw => hk w (by omega)
  refine ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, hrows, fun w hw => ?_, hadd⟩
  rw [hk w hw]
  exact inRange_of_below (Below.natCast (Nat.mod_lt _ (by norm_num)))

/-- The contract for a known scalar: when the window cells hold the 85 digits in
radix 8 of a number `n` below `2^255`, the point is `[n] B`. -/
theorem Contract.of_windows {B : Point} {k : ℕ → Fp} {out : Fp × Fp} (h : Contract B k out)
    {n : ℕ} (hn : n < 2 ^ 255) (hk : ∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) :
    out = coords (n • B) := by
  obtain ⟨n', hn', hk', hout⟩ := h
  have h8 : (2 : ℕ) ^ 255 = 8 ^ 85 := by norm_num
  rw [h8] at hn hn'
  rw [hout, scalar_unique hn' hn fun w hw => (hk' w hw).symm.trans (hk w hw)]

end Halo2.Gadgets.Ecc.MulFixed.FullWidth
