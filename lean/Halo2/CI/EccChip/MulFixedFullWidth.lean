module

import Mathlib.Tactic.IntervalCases
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Ecc.MulFixed.FullWidth
public import Halo2.CI.EccChip.MulFixedCommon
public import Halo2.CI.EccChip.MulFixedTables
public import Halo2.Gadgets.Pasta.Order

/-!
# Full-width fixed-base scalar multiplication in the `EccChip` fixture

`MyEccCircuit` (`halo2_gadgets/src/ecc.rs`) calls `FixedPoint::mul` four times, in
`test_mul_fixed` of `halo2_gadgets/src/ecc/chip/mul_fixed/full_width.rs`, on the test
base `FullWidth`. Each call is a namespace of the component
`ecc.mul_fixed.full_width`, of two regions. The first, of shape "Full-width
fixed-base mul (incomplete addition)", has a row per window: the gate "Full-width
fixed-base scalar mul" on each of its 85 rows, the fixed cells of the window table,
and the gate "incomplete addition" on rows 1 to 83. The second, of shape "Full-width
fixed-base mul (last window, complete addition)", adds the point of the last window
to the accumulator.

`mulFixedFullWidth_contract` proves `FullWidth.Contract` from
`Component.«ecc.mul_fixed.full_width».Constraints`, which states the two shapes and
the four equalities that pass the point of the last window and the accumulator from
the first region to the second. `fullWidthRegion_of_fixture` reads the first shape by
row, each field by its name: the numbers it fixes are those of `fullWidthTable`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- What a region of shape "Full-width fixed-base mul (incomplete addition)" says, for
the window table it fixes. -/
structure FullWidthRegion (t : List (List ℕ)) (rg : Region Fp) : Prop where
  /-- The columns `lagrange_coeffs` hold the coefficients of each row. -/
  coeff : ∀ w : ℕ, w < 85 → ∀ j : ℕ, j < 8 →
    rg.fixed (windowCols.getD j 0) (w : ℤ) = tableCoeff t w j
  /-- The column `fixed_z` holds the `z` of each row. -/
  z : ∀ w : ℕ, w < 85 → rg.fixed 10 (w : ℤ) = tableZ t w
  /-- Every row constrains the point of its window. -/
  row : ∀ w : ℕ, w < 85 → Gate.«Full-width fixed-base scalar mul» rg (w : ℤ)
  /-- Rows 1 to 83 add the point of their window to the accumulator. -/
  add : ∀ w : ℕ, 1 ≤ w → w < 84 → Gate.«incomplete addition» rg (w : ℤ)
  /-- The accumulator starts as the point of window 0. -/
  init : rg.advice 2 1 = rg.advice 0 0 ∧ rg.advice 3 1 = rg.advice 1 0

/-- A region of shape "Full-width fixed-base mul (incomplete addition)", by row: it
fixes `fullWidthTable` in its fixed columns, and has the gates of a full-width
multiplication of 85 windows. -/
theorem fullWidthRegion_of_fixture {rg : Region Fp}
    (hs : Shape.«Full-width fixed-base mul (incomplete addition)» rg) :
    FullWidthRegion fullWidthTable rg where
  coeff := by
    intro w hw
    interval_cases w
    each_field
        c0 := hs "Lagrange interpolation coeff for window: " 0 ", k: 0",
        c1 := hs "Lagrange interpolation coeff for window: " 0 ", k: 1",
        c2 := hs "Lagrange interpolation coeff for window: " 0 ", k: 2",
        c3 := hs "Lagrange interpolation coeff for window: " 0 ", k: 3",
        c4 := hs "Lagrange interpolation coeff for window: " 0 ", k: 4",
        c5 := hs "Lagrange interpolation coeff for window: " 0 ", k: 5",
        c6 := hs "Lagrange interpolation coeff for window: " 0 ", k: 6",
        c7 := hs "Lagrange interpolation coeff for window: " 0 ", k: 7" =>
      exact forall_coeff c0 c1 c2 c3 c4 c5 c6 c7
  z := by
    intro w hw
    interval_cases w
    each_field z := hs "z-value for window: " 0 "" => exact z
  row := by
    intro w hw
    interval_cases w
    each_field g := hs "Full-width fixed-base scalar mul @ " 0 "" => exact g
  add := by
    intro w h1 hw
    interval_cases w
    each_field g := hs "incomplete addition @ " 1 "" => exact g
  init := ⟨hs.«x_q», hs.«y_q»⟩

/-- The gate "Full-width fixed-base scalar mul" on a row of a `FullWidthRegion`, as
the coordinate checks of `Rows`. -/
theorem fullWidth_row {t : List (List ℕ)} {rg : Region Fp} (h : FullWidthRegion t rg)
    {w : ℕ} (hw : w < 85) :
    interp (tableCoeff t w) (rg.advice 4 (w : ℤ)) = rg.advice 0 (w : ℤ) ∧
      rg.advice 5 (w : ℤ) * rg.advice 5 (w : ℤ) - rg.advice 1 (w : ℤ) - tableZ t w = 0 ∧
      rg.advice 1 (w : ℤ) * rg.advice 1 (w : ℤ)
        - rg.advice 0 (w : ℤ) * rg.advice 0 (w : ℤ) * rg.advice 0 (w : ℤ) - 5 = 0 := by
  have g := h.row w hw
  have gy : rg.advice 5 (w : ℤ) * rg.advice 5 (w : ℤ) - rg.advice 1 (w : ℤ)
      - rg.fixed 10 (w : ℤ) = 0 := g.«check y»
  refine ⟨?_, ?_, g.«on-curve»⟩
  · exact interp_of_check (h.coeff w hw 0 (by norm_num)) (h.coeff w hw 1 (by norm_num))
      (h.coeff w hw 2 (by norm_num)) (h.coeff w hw 3 (by norm_num))
      (h.coeff w hw 4 (by norm_num)) (h.coeff w hw 5 (by norm_num))
      (h.coeff w hw 6 (by norm_num)) (h.coeff w hw 7 (by norm_num)) g.«check x»
  · rw [← h.z w hw]
    exact gy

/-- The two regions of a full-width multiplication satisfy the library's constraints,
with the cells of each role read by row. -/
theorem fullWidth_constraints {t : List (List ℕ)} {rg rl : Region Fp}
    (h : FullWidthRegion t rg)
    (hl : Shape.«Full-width fixed-base mul (last window, complete addition)» rl)
    (hxp : rl.advice 0 0 = rg.advice 0 84) (hyp : rl.advice 1 0 = rg.advice 1 84)
    (hxq : rl.advice 2 0 = rg.advice 2 84) (hyq : rl.advice 3 0 = rg.advice 3 84) :
    FullWidth.Constraints (tableCoeff t) (tableZ t)
      (fun w => rg.advice 4 (w : ℤ)) (fun w => rg.advice 0 (w : ℤ))
      (fun w => rg.advice 1 (w : ℤ)) (fun w => rg.advice 5 (w : ℤ))
      (fun w => rg.advice 2 (w : ℤ)) (fun w => rg.advice 3 (w : ℤ))
      (rl.advice 4 0) (rl.advice 5 0) (rl.advice 6 0) (rl.advice 7 0) (rl.advice 8 0)
      (rl.advice 2 1, rl.advice 3 1) := by
  refine ⟨⟨fun w hw => (fullWidth_row h (show w < 85 by omega)).1,
    fun w hw => (fullWidth_row h (show w < 85 by omega)).2.1,
    fun w hw => (fullWidth_row h (show w < 85 by omega)).2.2, h.init,
    fun w h1 hw => (incompleteAdd_of_gate (h.add w h1 hw)).1,
    fun w h1 hw => (incompleteAdd_of_gate (h.add w h1 hw)).2⟩,
    fun w hw => (h.row w hw).«window range check», ?_⟩
  have a := completeAdd_of_gate hl.«complete addition @ 0»
  rw [hxp, hyp, hxq, hyq] at a
  exact a

/-- The check of `FixedPoint::mul` against the fixture: a call provides the contract,
for any base whose window table is `fullWidthTable`. The roles
are the 85 window cells `k[w]` of the first region and the cells `x_r`, `y_r` of the
second. -/
theorem mulFixedFullWidth_contract {B : Point} (T : IsWindowTable 84 B fullWidthTable)
    {n : Component.«ecc.mul_fixed.full_width».Cells Fp}
    (h : Component.«ecc.mul_fixed.full_width».Constraints n) :
    FullWidth.Contract B
      (fun w => n.«Full-width fixed-base mul (incomplete addition)».advice 4 (w : ℤ))
      (Cell.«Full-width fixed-base mul (last window, complete addition)».«x_r»
          n.«Full-width fixed-base mul (last window, complete addition)»,
        Cell.«Full-width fixed-base mul (last window, complete addition)».«y_r»
          n.«Full-width fixed-base mul (last window, complete addition)») :=
  FullWidth.sound T (q_nsmul _)
    (fullWidth_constraints
      (fullWidthRegion_of_fixture h.«Full-width fixed-base mul (incomplete addition)»)
      h.«Full-width fixed-base mul (last window, complete addition)»
      h.«Full-width fixed-base mul (last window, complete addition) / x_p»
      h.«Full-width fixed-base mul (last window, complete addition) / y_p»
      h.«Full-width fixed-base mul (last window, complete addition) / x_q»
      h.«Full-width fixed-base mul (last window, complete addition) / y_q»)

end Halo2.CI.EccChip
