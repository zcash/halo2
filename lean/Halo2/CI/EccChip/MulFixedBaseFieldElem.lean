module

import Mathlib.Tactic.IntervalCases
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
public import Halo2.CI.EccChip.MulFixedRunningSum
public import Halo2.CI.EccChip.MulFixedTables
public import Halo2.CI.EccChip.RangeCheck
public import Halo2.Gadgets.Pasta.Order

/-!
# Fixed-base scalar multiplication by a base-field element in the `EccChip` fixture

`MyEccCircuit` (`halo2_gadgets/src/ecc.rs`) calls `FixedPointBaseField::mul` four
times, in `test_mul_fixed_base_field` of
`halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`, on the test base
`BaseField`. Each call is a namespace of the component
`ecc.mul_fixed.base_field_elem`, of four regions:

- "Base-field elem fixed-base mul (incomplete addition)", with a row per window over
  the running sum of `α`;
- "Base-field elem fixed-base mul (complete addition)", which adds the point of the
  last window to the accumulator;
- "Witness element", the range check of `α_0 + 2^130 - t_p` in 13 words of ten bits,
  whose contract is `witness_check_contract` of `Halo2/CI/EccChip/RangeCheck.lean`; and
- "Canonicity checks", with the gate of that name on copies of cells of the first
  and the third.

`mulFixedBaseField_contract` proves `BaseFieldElem.Contract` from
`Component.«ecc.mul_fixed.base_field_elem».Constraints`, which states the four shapes
and the equalities between their cells. `baseFieldRegion_of_fixture` reads the first
shape by row, each field by its name: the numbers it fixes are those of
`baseFieldTable`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets.Utilities

/-- A region of shape "Base-field elem fixed-base mul (incomplete addition)", by row:
it fixes `baseFieldTable` in its fixed columns, and has the gates of a multiplication
over a running sum of 85 windows. -/
theorem baseFieldRegion_of_fixture {rg : Region Fp}
    (hs : Shape.«Base-field elem fixed-base mul (incomplete addition)» rg) :
    RunningRegion 84 baseFieldTable rg where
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
    each_field g := hs "Running sum coordinates check @ " 0 "" => exact g
  range := by
    intro w hw
    interval_cases w
    each_field g := hs "range check @ " 0 "" => exact g
  add := by
    intro w h1 hw
    interval_cases w
    each_field g := hs "incomplete addition @ " 1 "" => exact g
  last := hs.«z_85».trans Nat.cast_zero
  init := ⟨hs.«x_q», hs.«y_q»⟩

/-- The region that range-checks `α_0 + 2^130 - t_p`: when its last running sum is
zero, its element is less than `2^130`. -/
theorem witness_element_below {rw : Region Fp} (h : Shape.«Witness element» rw)
    (h13 : rw.advice 9 13 = 0) : Below (2 ^ 130) (rw.advice 9 0) := by
  have hz : Below 1 (rangeCheckCells rw 13) := by
    have e : rangeCheckCells rw 13 = 0 := h13
    rw [e]
    exact Below.zero (by norm_num)
  exact Below.mono (by norm_num) ((witness_check_contract h).below_mul hz)

/-- The four regions of a multiplication by a base-field element satisfy the
library's constraints, with the cells of each role read by row. -/
theorem baseField_constraints {t : List (List ℕ)} {rg rl rw rc : Region Fp}
    (h : RunningRegion 84 t rg)
    (hl : Shape.«Base-field elem fixed-base mul (complete addition)» rl)
    (hw : Shape.«Witness element» rw)
    (hc : Shape.«Canonicity checks» rc)
    (hxp : rl.advice 0 0 = rg.advice 0 84) (hyp : rl.advice 1 0 = rg.advice 1 84)
    (hxq : rl.advice 2 0 = rg.advice 2 84) (hyq : rl.advice 3 0 = rg.advice 3 84)
    (hα : rc.advice 6 0 = rg.advice 4 0)
    (h84 : rc.advice 8 0 = rg.advice 4 84)
    (h44 : rc.advice 7 2 = rg.advice 4 44)
    (h43 : rc.advice 8 2 = rg.advice 4 43)
    (hprime : rc.advice 6 1 = rw.advice 9 0)
    (h13 : rc.advice 6 2 = rw.advice 9 13) :
    BaseFieldElem.Constraints (tableCoeff t) (tableZ t)
      (fun w => rg.advice 4 (w : ℤ)) (fun w => rg.advice 0 (w : ℤ))
      (fun w => rg.advice 1 (w : ℤ)) (fun w => rg.advice 5 (w : ℤ))
      (fun w => rg.advice 2 (w : ℤ)) (fun w => rg.advice 3 (w : ℤ))
      (rl.advice 4 0) (rl.advice 5 0) (rl.advice 6 0) (rl.advice 7 0) (rl.advice 8 0)
      (rw.advice 9 0) (rw.advice 9 13) (rc.advice 7 1) (rc.advice 8 1)
      (rl.advice 2 1, rl.advice 3 1) := by
  have g := hc.«Canonicity checks @ 1»
  have c1 : rc.advice 8 1 * rc.advice 7 1 = 0 := g.«MSB = 1 => alpha_1 = 0»
  have c2 : rc.advice 8 1 * (rc.advice 7 2 - rc.advice 8 0 * ((2 ^ 120 : ℕ) : Fp)) = 0 :=
    g.«MSB = 1 => alpha_0_hi_120 = 0»
  have c3 : rc.advice 8 1 * ((rc.advice 8 2 - rc.advice 7 2 * ((8 : ℕ) : Fp)) *
      (((1 : ℕ) : Fp) - (rc.advice 8 2 - rc.advice 7 2 * ((8 : ℕ) : Fp)))) = 0 :=
    g.«MSB = 1 => a_43 = 0 or 1»
  have c4 : rc.advice 8 1 * rc.advice 6 2 = 0 := g.«MSB = 1 => z_13_alpha_0_prime = 0»
  have c7 : rc.advice 8 0 - (rc.advice 7 1 + rc.advice 8 1 * ((4 : ℕ) : Fp)) = 0 :=
    g.«z_84_alpha_check»
  have c8 : rc.advice 6 1 - (rc.advice 6 0 - rc.advice 8 0 * ((2 ^ 252 : ℕ) : Fp)
      + ((2 ^ 130 : ℕ) : Fp) - -((2 ^ 254 : ℕ) : Fp)) = 0 := g.«alpha_0_prime check»
  rw [h44, h43] at c3
  rw [h84, h44] at c2
  rw [h13] at c4
  rw [h84] at c7
  rw [hprime, hα, h84] at c8
  simp only [Nat.cast_ofNat, Nat.cast_one] at c3 c7
  have a := completeAdd_of_gate hl.«complete addition @ 0»
  rw [hxp, hyp, hxq, hyq] at a
  exact
    { rows := running_rows h
      range := fun w hw => running_range h (show w ≤ 84 by omega)
      final := h.last
      add := a
      c1 := c1
      c2 := c2
      c3 := c3
      c4 := c4
      a1_range := g.«alpha_1_range_check»
      a2_bool := g.«alpha_2_range_check»
      c7 := c7
      c8 := c8
      prime := fun h0 => witness_element_below hw h0 }

/-- The check of `FixedPointBaseField::mul` against the fixture: a call provides the
contract, for any base whose window table is `baseFieldTable`.
The roles are the cell `copy z_0 = alpha` of the first region, a copy of the input,
and the cells `x_r`, `y_r` of the second. -/
theorem mulFixedBaseField_contract {B : Point} (T : IsWindowTable 84 B baseFieldTable)
    {n : Component.«ecc.mul_fixed.base_field_elem».Cells Fp}
    (h : Component.«ecc.mul_fixed.base_field_elem».Constraints n) :
    BaseFieldElem.Contract B
      (Cell.«Base-field elem fixed-base mul (incomplete addition)».«copy z_0 = alpha»
        n.«Base-field elem fixed-base mul (incomplete addition)»)
      (Cell.«Base-field elem fixed-base mul (complete addition)».«x_r»
          n.«Base-field elem fixed-base mul (complete addition)»,
        Cell.«Base-field elem fixed-base mul (complete addition)».«y_r»
          n.«Base-field elem fixed-base mul (complete addition)») :=
  BaseFieldElem.sound T (q_nsmul _)
    (baseField_constraints
      (baseFieldRegion_of_fixture h.«Base-field elem fixed-base mul (incomplete addition)»)
      h.«Base-field elem fixed-base mul (complete addition)»
      h.«Lookup range check alpha_0 + 2^130 - t_p»
      h.«Canonicity checks»
      h.«Base-field elem fixed-base mul (complete addition) / x_p»
      h.«Base-field elem fixed-base mul (complete addition) / y_p»
      h.«Base-field elem fixed-base mul (complete addition) / x_q»
      h.«Base-field elem fixed-base mul (complete addition) / y_q»
      h.«Canonicity checks / Copy α»
      h.«Canonicity checks / Copy z_84_alpha»
      h.«Canonicity checks / Copy z_44_alpha»
      h.«Canonicity checks / Copy z_43_alpha»
      h.«Canonicity checks / Copy α_0 + 2^130 - t_p»
      h.«Canonicity checks / Copy z_13_alpha_0_prime»)

end Halo2.CI.EccChip
