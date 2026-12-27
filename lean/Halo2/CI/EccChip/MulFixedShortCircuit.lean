module

public import Halo2.CI.EccChip.MulFixedShort
public import Halo2.Gadgets.Pasta.Order

/-!
# Fixed-base scalar multiplication by a short signed scalar from the `EccChip` circuit alone

The first call of `FixedPointShort::mul` in `MyEccCircuit` (`test_mul_fixed_short` in
`halo2_gadgets/src/ecc/chip/mul_fixed/short.rs`) loads its magnitude and its sign in
the regions `magnitude` and `sign` of the namespace `random [a]B #0` of
`signed short fixed-base scalar mul`, and is the namespace `random [a]B #1` there, of
the component `ecc.mul_fixed.short`. The circuit states what the component states of
the call, and the namespace around it has the two equalities that copy the loaded
cells into it, each a field named after the copy. So the contract of the
instruction, over the loaded input cells, follows from `Circuit c instances`, the
window table.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

variable {c : Circuit.Cells Fp} {instances : ℕ → ℕ → Fp}

/-- The call `random [a]B #1` multiplies the base by the magnitude and the sign
loaded in `random [a]B #0`: the magnitude is a number `n` below `2^64`, the sign is
`1` or `-1`, and the output cells of the second region of the call hold `[n] B` or
`[-n] B` accordingly. -/
theorem mulFixedShort_circuit {B : Point} (T : IsWindowTable 21 B shortTable)
    (h : Circuit c instances) :
    Short.Contract B
      (Cell.«load private».«load private»
        c.«signed short fixed-base scalar mul».«random [a]B #0».«magnitude»)
      (Cell.«load private».«load private»
        c.«signed short fixed-base scalar mul».«random [a]B #0».«sign»)
      (Cell.«Short fixed-base mul (most significant word)».«x_r»
          c.«signed short fixed-base scalar mul».«random [a]B #1».«Short fixed-base mul (most significant word)»,
        Cell.«Short fixed-base mul (most significant word)».«y_var»
          c.«signed short fixed-base scalar mul».«random [a]B #1».«Short fixed-base mul (most significant word)») := by
  have hn := h.«signed short fixed-base scalar mul»
  rw [← hn.«random [a]B #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha»,
    ← hn.«random [a]B #1 / Short fixed-base mul (most significant word) / sign»]
  exact mulFixedShort_contract T hn.«random [a]B #1»

end Halo2.CI.EccChip
