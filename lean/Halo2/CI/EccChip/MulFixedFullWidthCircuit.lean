module

public import Halo2.CI.EccChip.MulFixedFullWidth
public import Halo2.Gadgets.Pasta.Order

/-!
# Full-width fixed-base scalar multiplication from the `EccChip` circuit alone

The first call of `FixedPoint::mul` in `MyEccCircuit` (`test_mul_fixed` in
`halo2_gadgets/src/ecc/chip/mul_fixed/full_width.rs`, the multiplication by a random
scalar) is the namespace `random [a]B #0` of `full-width fixed-base scalar mul`, of
the component `ecc.mul_fixed.full_width`. The circuit states what the component
states of it, so the contract of the instruction follows from `Circuit c instances`,
and the window table.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

variable {c : Circuit.Cells Fp} {instances : ℕ → ℕ → Fp}

/-- The call `random [a]B #0` computes a full-width multiple of the base: the window
cells of its first region are the digits of a number `n` below `2^255`, and the
output cells of its second region hold `[n] B`. -/
theorem mulFixedFullWidth_circuit {B : Point} (T : IsWindowTable 84 B fullWidthTable)
    (h : Circuit c instances) :
    FullWidth.Contract B
      (fun w => c.«full-width fixed-base scalar mul».«random [a]B #0».«Full-width fixed-base mul (incomplete addition)».advice
        4 (w : ℤ))
      (Cell.«Full-width fixed-base mul (last window, complete addition)».«x_r»
          c.«full-width fixed-base scalar mul».«random [a]B #0».«Full-width fixed-base mul (last window, complete addition)»,
        Cell.«Full-width fixed-base mul (last window, complete addition)».«y_r»
          c.«full-width fixed-base scalar mul».«random [a]B #0».«Full-width fixed-base mul (last window, complete addition)») :=
  mulFixedFullWidth_contract T h.«full-width fixed-base scalar mul».«random [a]B #0»

end Halo2.CI.EccChip
