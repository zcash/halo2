module

public import Halo2.Gadgets.Utilities.LookupRangeCheck
public import Halo2.Gadgets.Ecc.Mul.Incomplete

/-!
# Variable-base scalar multiplication: the overflow check

The variable-base scalar multiplication of `EccChip` reads 255 bits, whose value the
last running sum `z_0` holds as a field element. The overflow check
(`halo2_gadgets/src/ecc/chip/mul/overflow.rs`, `Config::overflow_check`, gate
`overflow checks`) makes those bits the bits of the integer `α + t_q`, and not of
another representative of its residue modulo the base field. It witnesses
`s = α + k_254 ⋅ 2^130`, decomposes the low 130 bits of `s` with
`LookupRangeCheck::copy_check` into 13 words of 10 bits in non-strict mode, and
constrains what the words leave of `s`.

This module states the constraints of the check: `Overflow.Constraints` has the
range check of `s` by its contract, and `Overflow.Gates` by its constraints, with
the lookups into a table. That they make the bits those of `α + t_q`
(`Overflow.sound`, `Overflow.Gates.constraints`, and `Overflow.Gates.sound`) is in
`Mul/Sound/Overflow.lean`, and that the cells that the chip assigns satisfy them
(`Overflow.complete`) in `Mul/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

namespace Overflow

/-- The constraints of `Config::overflow_check`, over the scalar `alpha`, the running
sums `z0`, `z130`, and `k254` of the multiplication (after all 255 bits, after 125, and
after one), the witnessed cell `s`, the witnessed inverse `eta`, and the running sum
`zs` of the 13-word range check of `s`, whose last cell is what the chip calls
`s_minus_lo_130`. The gate `overflow checks` is the first five fields; `range` is the
contract of `LookupRangeCheck::copy_check` on `s`. -/
structure Constraints (alpha z0 z130 k254 s eta : Fp) (zs : ℕ → Fp) : Prop where
  s_check : s - (alpha + k254 * 2 ^ 130) = 0
  recovery : z0 - alpha - (tq : Fp) = 0
  lo_zero : k254 * (z130 - 2 ^ 124) = 0
  s_minus_lo_130_check : k254 * zs 13 = 0
  canonicity : (1 - k254) * (1 - z130 * eta) * zs 13 = 0
  range : LookupRangeCheck.RangeCheck.Contract 10 13 false s zs

/-- What the gates of `Config::overflow_check` state: the fields of `Constraints`,
but with `range` the constraints of `LookupRangeCheck::copy_check` on `s`, with 13
words of 10 bits in non-strict mode, whose lookups are into `table`. -/
structure Gates (table : List Fp) (alpha z0 z130 k254 s eta : Fp) (zs : ℕ → Fp) : Prop where
  s_check : s - (alpha + k254 * 2 ^ 130) = 0
  recovery : z0 - alpha - (tq : Fp) = 0
  lo_zero : k254 * (z130 - 2 ^ 124) = 0
  s_minus_lo_130_check : k254 * zs 13 = 0
  canonicity : (1 - k254) * (1 - z130 * eta) * zs 13 = 0
  range : LookupRangeCheck.RangeCheck.Constraints 10 13 false table s zs

end Overflow

end Halo2.Gadgets.Ecc.Mul
