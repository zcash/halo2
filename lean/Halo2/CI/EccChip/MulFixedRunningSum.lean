module

public import Halo2.CI.EccChip.MulFixedCommon

/-!
# The rows of a fixed-base multiplication over a running sum in the `EccChip` fixture

The multiplications by a base-field element and by a short signed scalar
(`halo2_gadgets/src/ecc/chip/mul_fixed/{base_field_elem,short}.rs`) lay out their rows
in the same way (`Config::assign_region_inner` of `ecc/chip/mul_fixed.rs` after
`RunningSumConfig::copy_decompose`): advice column 4 holds the running sum, each row
has the gates "range check", which makes `z_w - 8 * z_{w+1}` a 3-bit window, and
"Running sum coordinates check", which constrains the point of that window with the
fixed cells of the window table, and the rows from 1 to the one before the last
have the gate "incomplete addition".

`RunningRegion m t` states this of a region by row, for the index `m` of its last
window and the window table `t` it fixes, and this file proves the library's `Rows`
from it. The two shapes are different structures, so each of
`MulFixedShort.lean` and `MulFixedBaseFieldElem.lean` proves `RunningRegion` of its
own shape, from the fields of the shape.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- What the first region of a multiplication over a running sum says, for the index
`m` of the last window and the window table it fixes. -/
structure RunningRegion (m : ℕ) (t : List (List ℕ)) (rg : Region Fp) : Prop where
  /-- The columns `lagrange_coeffs` hold the coefficients of each row. -/
  coeff : ∀ w : ℕ, w ≤ m → ∀ j : ℕ, j < 8 →
    rg.fixed (windowCols.getD j 0) (w : ℤ) = tableCoeff t w j
  /-- The column `fixed_z` holds the `z` of each row. -/
  z : ∀ w : ℕ, w ≤ m → rg.fixed 10 (w : ℤ) = tableZ t w
  /-- Every row constrains the point of its window. -/
  row : ∀ w : ℕ, w ≤ m → Gate.«Running sum coordinates check» rg (w : ℤ)
  /-- Every row constrains its window to three bits. -/
  range : ∀ w : ℕ, w ≤ m → Gate.«range check» rg (w : ℤ)
  /-- The rows from 1 to `m - 1` add the point of their window to the accumulator. -/
  add : ∀ w : ℕ, 1 ≤ w → w < m → Gate.«incomplete addition» rg (w : ℤ)
  /-- The running sum ends in zero. -/
  last : rg.advice 4 ((m + 1 : ℕ) : ℤ) = 0
  /-- The accumulator starts as the point of window 0. -/
  init : rg.advice 2 1 = rg.advice 0 0 ∧ rg.advice 3 1 = rg.advice 1 0

variable {m : ℕ} {t : List (List ℕ)} {rg : Region Fp}

/-- The gate "range check" on a row of a `RunningRegion`: the window of the row is
three bits. -/
theorem running_range (h : RunningRegion m t rg) {w : ℕ} (hw : w ≤ m) :
    InRange 8 (rg.advice 4 (w : ℤ) - rg.advice 4 ((w + 1 : ℕ) : ℤ) * 8) := by
  have g : InRange 8 (rg.advice 4 (w : ℤ) - rg.advice 4 ((w : ℤ) + 1) * 8) :=
    (h.range w hw).«constraint»
  simp only [Nat.cast_add, Nat.cast_one]
  exact g

/-- The gate "Running sum coordinates check" on a row of a `RunningRegion`, as the
coordinate checks of `Rows` for the window that the running sum gives the row. -/
theorem running_row (h : RunningRegion m t rg) {w : ℕ} (hw : w ≤ m) :
    interp (tableCoeff t w) (rg.advice 4 (w : ℤ) - rg.advice 4 ((w + 1 : ℕ) : ℤ) * 8)
        = rg.advice 0 (w : ℤ) ∧
      rg.advice 5 (w : ℤ) * rg.advice 5 (w : ℤ) - rg.advice 1 (w : ℤ) - tableZ t w = 0 ∧
      rg.advice 1 (w : ℤ) * rg.advice 1 (w : ℤ)
        - rg.advice 0 (w : ℤ) * rg.advice 0 (w : ℤ) * rg.advice 0 (w : ℤ) - 5 = 0 := by
  have g := h.row w hw
  have gy : rg.advice 5 (w : ℤ) * rg.advice 5 (w : ℤ) - rg.advice 1 (w : ℤ)
      - rg.fixed 10 (w : ℤ) = 0 := g.«check y»
  have gx : interp (tableCoeff t w) (rg.advice 4 (w : ℤ) - rg.advice 4 ((w : ℤ) + 1) * 8)
      = rg.advice 0 (w : ℤ) :=
    interp_of_check (h.coeff w hw 0 (by norm_num)) (h.coeff w hw 1 (by norm_num))
      (h.coeff w hw 2 (by norm_num)) (h.coeff w hw 3 (by norm_num))
      (h.coeff w hw 4 (by norm_num)) (h.coeff w hw 5 (by norm_num))
      (h.coeff w hw 6 (by norm_num)) (h.coeff w hw 7 (by norm_num)) g.«check x»
  refine ⟨?_, ?_, g.«on-curve»⟩
  · simp only [Nat.cast_add, Nat.cast_one]
    exact gx
  · rw [← h.z w hw]
    exact gy

/-- The rows of a `RunningRegion` satisfy the library's `Rows`, for the windows of
the running sum in advice column 4. -/
theorem running_rows (h : RunningRegion m t rg) :
    Rows m (tableCoeff t) (tableZ t)
      (fun w => rg.advice 4 (w : ℤ) - rg.advice 4 ((w + 1 : ℕ) : ℤ) * 8)
      (fun w => rg.advice 0 (w : ℤ)) (fun w => rg.advice 1 (w : ℤ)) (fun w => rg.advice 5 (w : ℤ))
      (fun w => rg.advice 2 (w : ℤ)) (fun w => rg.advice 3 (w : ℤ)) :=
  ⟨fun _ hw => (running_row h hw).1, fun _ hw => (running_row h hw).2.1,
    fun _ hw => (running_row h hw).2.2, h.init,
    fun w h1 hw => (incompleteAdd_of_gate (h.add w h1 hw)).1,
    fun w h1 hw => (incompleteAdd_of_gate (h.add w h1 hw)).2⟩

end Halo2.CI.EccChip
