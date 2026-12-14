module

public import Halo2.Gadgets.Ecc.Basic

/-!
# Variable-base scalar multiplication: the definitions of its statements

The definitions that `Contract`, `Constraints`, and `sound` of
`Halo2.Gadgets.Ecc.Mul` are stated with: the cells from which a region of `mul`
reads the base (`BaseCells`), what it is for them to hold a point or to be copies of
one pair of cells (`BaseCells.Hold`, `BaseCells.Anchored`), and the cells of an
instance of `mul` (`Cells`, `Cells.base`). This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The cells from which a region of `mul` reads the base, each group a pair
`(x, y)`. -/
structure BaseCells where
  /-- The first operand of the complete addition that doubles the base. -/
  doubleP : Fp × Fp
  /-- The second operand of the complete addition that doubles the base. -/
  doubleQ : Fp × Fp
  /-- The base of the first row of the incomplete additions. -/
  incomplete : Fp × Fp
  /-- The base of the first complete round. -/
  complete1 : Fp × Fp
  /-- The base of the second complete round. -/
  complete2 : Fp × Fp
  /-- The base of the third complete round. -/
  complete3 : Fp × Fp
  /-- The base that the last bit reads. -/
  lsb : Fp × Fp

/-- Every group of base cells holds the point `B`. -/
structure BaseCells.Hold (b : BaseCells) (B : Point) : Prop where
  doubleP : b.doubleP = coords B
  doubleQ : b.doubleQ = coords B
  incomplete : b.incomplete = coords B
  complete1 : b.complete1 = coords B
  complete2 : b.complete2 = coords B
  complete3 : b.complete3 = coords B
  lsb : b.lsb = coords B

/-- Every group of base cells is a copy of the pair `base`. -/
structure BaseCells.Anchored (b : BaseCells) (base : Fp × Fp) : Prop where
  doubleP : b.doubleP = base
  doubleQ : b.doubleQ = base
  incomplete : b.incomplete = base
  complete1 : b.complete1 = base
  complete2 : b.complete2 = base
  complete3 : b.complete3 = base
  lsb : b.lsb = base

/-- The cells of an instance of `mul`: those of the region `variable-base scalar mul`
and of the overflow check. Cells that the chip constrains to be copies of each other
within the instruction appear once, except where a field of `Constraints` states the
copy. -/
structure Cells where
  /-- The scalar. -/
  alpha : Fp
  /-- The first operand of the complete addition that doubles the base. -/
  doubleP : Fp × Fp
  /-- The second operand of the complete addition that doubles the base. -/
  doubleQ : Fp × Fp
  /-- The result of that addition: the initial accumulator. -/
  acc0 : Fp × Fp
  /-- The base of the incomplete additions, by row: `x`-coordinate. Both halves read
  the same cells; the high half has 125 rows and the low half 126. -/
  xP : ℕ → Fp
  /-- The base of the incomplete additions, by row: `y`-coordinate. -/
  yP : ℕ → Fp
  /-- The high half: the accumulator's `x`-coordinate before each row, and after the
  last. -/
  hiX : ℕ → Fp
  /-- The high half: the first gradient of each row. -/
  hiL1 : ℕ → Fp
  /-- The high half: the second gradient of each row. -/
  hiL2 : ℕ → Fp
  /-- The high half: the running sum before each row, and after the last. -/
  hiZ : ℕ → Fp
  /-- The `y`-coordinate of the accumulator after the high half. -/
  hiY : Fp
  /-- The low half: the accumulator's `x`-coordinate before each row, and after the
  last. -/
  loX : ℕ → Fp
  /-- The low half: the first gradient of each row. -/
  loL1 : ℕ → Fp
  /-- The low half: the second gradient of each row. -/
  loL2 : ℕ → Fp
  /-- The low half: the running sum before each row, and after the last. -/
  loZ : ℕ → Fp
  /-- The `y`-coordinate of the accumulator after the low half. -/
  loY : Fp
  /-- The base of each of the three complete rounds. -/
  cBase : ℕ → Fp × Fp
  /-- The signed `y`-coordinate of the base in each complete round. -/
  cYP : ℕ → Fp
  /-- The result of the first addition of each complete round. -/
  cSum : ℕ → Fp × Fp
  /-- The accumulator before each complete round, and after the last. -/
  cAcc : ℕ → Fp × Fp
  /-- The running sum before each complete round, and after the last. -/
  cZ : ℕ → Fp
  /-- The base that the last bit reads. -/
  lsbBase : Fp × Fp
  /-- The point that the last bit adds. -/
  lsbL : Fp × Fp
  /-- The result of the multiplication. -/
  result : Fp × Fp
  /-- The last running sum, `z_0`. -/
  z0 : Fp
  /-- The cell `s = alpha + k_254 ⋅ 2^130` of the overflow check. -/
  s : Fp
  /-- The cell `η = inv0(z_130)` of the overflow check. -/
  eta : Fp
  /-- The running sum of the 13-word range check of `s`. -/
  zs : ℕ → Fp

/-- The cells from which the instance reads the base. -/
def Cells.base (c : Cells) : BaseCells where
  doubleP := c.doubleP
  doubleQ := c.doubleQ
  incomplete := (c.xP 0, c.yP 0)
  complete1 := c.cBase 0
  complete2 := c.cBase 1
  complete3 := c.cBase 2
  lsb := c.lsbBase

end Halo2.Gadgets.Ecc.Mul
