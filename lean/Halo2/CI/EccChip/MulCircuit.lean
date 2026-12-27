module

public import Halo2.CI.EccChip.WitnessPoint
public import Halo2.CI.EccChip.Mul
public import Halo2.Gadgets.Pasta.Order

/-!
# `mul` from the `EccChip` circuit alone

`MyEccCircuit` (`halo2_gadgets/src/ecc.rs`) witnesses the point `P` with
`witness_point_non_id` in the region `P` of the circuit, and `test_mul`
(`halo2_gadgets/src/ecc/chip/mul.rs`) multiplies it three times with
`NonIdentityPoint::mul`, inside the namespace `variable-base scalar mul`: by a
random scalar (the call `random [a]B #0`, scalar in the region `random scalar`), by
zero (the call `[0]B`, scalar in the region `zero`), and by `-1` (the call
`[-1]B #0`, scalar in the region `-1`). Each call is a namespace of the component
`ecc.mul`.

For each of the three, the theorems here apply `mul_anchored_contract` to the call,
with the equalities that leave it, each a field named after the cell it is about:
the copy of the scalar is a field of the namespace `variable-base scalar mul`, and
the copies of `P` into all seven groups of cells that a multiplication reads the
base from are fields of the circuit (`mul_base_random` and its siblings). The latter
are what `CircuitVersion::AnchoredBase` adds for the cells of the incomplete
additions. `mul_P_random` composes the contract with that of `witness_point_non_id`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- The seven groups of cells that a region of shape `variable-base scalar mul` reads
the base from are anchored to a base when each of their fourteen cells equals the
coordinate of the base that it copies. -/
theorem mulBaseCells_anchored {r : Region Fp} {x y : Fp}
    (double_x_p : Cell.«variable-base scalar mul».«x_p» r = x)
    (double_y_p : Cell.«variable-base scalar mul».«y_p» r = y)
    (double_x_q : Cell.«variable-base scalar mul».«x_q» r = x)
    (double_y_q : Cell.«variable-base scalar mul».«y_q» r = y)
    (incomplete_x : Cell.«variable-base scalar mul».«x_p #1» r = x)
    (incomplete_y : Cell.«variable-base scalar mul».«y_p #1» r = y)
    (complete1_x : Cell.«variable-base scalar mul».«x_p #127» r = x)
    (complete1_y : Cell.«variable-base scalar mul».«Copy `base.y`» r = y)
    (complete2_x : Cell.«variable-base scalar mul».«x_p #129» r = x)
    (complete2_y : Cell.«variable-base scalar mul».«Copy `base.y` #1» r = y)
    (complete3_x : Cell.«variable-base scalar mul».«x_p #131» r = x)
    (complete3_y : Cell.«variable-base scalar mul».«Copy `base.y` #2» r = y)
    (lsb_x : Cell.«variable-base scalar mul».«copy base_x» r = x)
    (lsb_y : Cell.«variable-base scalar mul».«copy base_y» r = y) :
    (mulBaseCells r).Anchored (x, y) :=
  ⟨congrArg₂ Prod.mk double_x_p double_y_p, congrArg₂ Prod.mk double_x_q double_y_q,
    congrArg₂ Prod.mk incomplete_x incomplete_y, congrArg₂ Prod.mk complete1_x complete1_y,
    congrArg₂ Prod.mk complete2_x complete2_y, congrArg₂ Prod.mk complete3_x complete3_y,
    congrArg₂ Prod.mk lsb_x lsb_y⟩

variable {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}

/-! ## The multiplication `random [a]B #0` -/

/-- The circuit copies the cells of `P` into all seven groups of cells that the
multiplication `random [a]B #0` reads the base from. -/
theorem mul_base_random (h : Circuit c instances) :
    (mulBaseCells c.«variable-base scalar mul».«random [a]B #0».«variable-base scalar mul»).Anchored
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P») :=
  mulBaseCells_anchored
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_p»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_q»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_q»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #1»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_p #1»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #127»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y`»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #129»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y` #1»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #131»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y` #2»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / copy base_x»
    h.«variable-base scalar mul / random [a]B #0 / variable-base scalar mul / copy base_y»

/-- In the circuit, the multiplication `random [a]B #0` (by a random scalar) satisfies
the contract of `mul` over the scalar of the region `random scalar`, the cells of `P`,
and its result cells: nothing is assumed but the circuit. -/
theorem mul_contract_random (h : Circuit c instances) :
    Mul.AnchoredContract
      (Cell.«load private».«load private» c.«variable-base scalar mul».«random scalar»)
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P»)
      (Cell.«variable-base scalar mul».«x_r #7»
          c.«variable-base scalar mul».«random [a]B #0».«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7»
          c.«variable-base scalar mul».«random [a]B #0».«variable-base scalar mul») :=
  mul_anchored_contract h.«variable-base scalar mul».«random [a]B #0»
    h.«variable-base scalar mul».«random [a]B #0 / overflow check / overflow check / copy original alpha»
    (mul_base_random h)

/-! ## The multiplication `[0]B` -/

/-- The circuit copies the cells of `P` into all seven groups of cells that the
multiplication `[0]B` reads the base from. -/
theorem mul_base_zero (h : Circuit c instances) :
    (mulBaseCells c.«variable-base scalar mul».«[0]B».«variable-base scalar mul»).Anchored
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P») :=
  mulBaseCells_anchored
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_p»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / y_p»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_q»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / y_q»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_p #1»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / y_p #1»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_p #127»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y`»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_p #129»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y` #1»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / x_p #131»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y` #2»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / copy base_x»
    h.«variable-base scalar mul / [0]B / variable-base scalar mul / copy base_y»

/-- In the circuit, the multiplication `[0]B` (by zero) satisfies the contract of
`mul` over the scalar of the region `zero`, the cells of `P`, and its result cells:
nothing is assumed but the circuit. -/
theorem mul_contract_zero (h : Circuit c instances) :
    Mul.AnchoredContract
      (Cell.«load private».«load private» c.«variable-base scalar mul».«zero»)
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P»)
      (Cell.«variable-base scalar mul».«x_r #7»
          c.«variable-base scalar mul».«[0]B».«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7»
          c.«variable-base scalar mul».«[0]B».«variable-base scalar mul») :=
  mul_anchored_contract h.«variable-base scalar mul».«[0]B»
    h.«variable-base scalar mul».«[0]B / overflow check / overflow check / copy original alpha»
    (mul_base_zero h)

/-! ## The multiplication `[-1]B #0` -/

/-- The circuit copies the cells of `P` into all seven groups of cells that the
multiplication `[-1]B #0` reads the base from. -/
theorem mul_base_neg_one (h : Circuit c instances) :
    (mulBaseCells c.«variable-base scalar mul».«[-1]B #0».«variable-base scalar mul»).Anchored
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P») :=
  mulBaseCells_anchored
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_p»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_q»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_q»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #1»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_p #1»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #127»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y`»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #129»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y` #1»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #131»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y` #2»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / copy base_x»
    h.«variable-base scalar mul / [-1]B #0 / variable-base scalar mul / copy base_y»

/-- In the circuit, the multiplication `[-1]B #0` (by `-1`) satisfies the contract of
`mul` over the scalar of the region `-1`, the cells of `P`, and its result cells:
nothing is assumed but the circuit. -/
theorem mul_contract_neg_one (h : Circuit c instances) :
    Mul.AnchoredContract
      (Cell.«load private».«load private» c.«variable-base scalar mul».«-1»)
      (Cell.«witness non-identity point».«x» c.«P», Cell.«witness non-identity point».«y» c.«P»)
      (Cell.«variable-base scalar mul».«x_r #7»
          c.«variable-base scalar mul».«[-1]B #0».«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7»
          c.«variable-base scalar mul».«[-1]B #0».«variable-base scalar mul») :=
  mul_anchored_contract h.«variable-base scalar mul».«[-1]B #0»
    h.«variable-base scalar mul».«[-1]B #0 / overflow check / overflow check / copy original alpha»
    (mul_base_neg_one h)

/-! ## The multiplication of a witnessed point -/

/-- In the circuit, the cells of the region `P` hold a point `P` other than the
identity, and the result cells of the multiplication `random [a]B #0` hold `[a] P`,
where `a` is the integer that the scalar cell of the
region `random scalar` holds. -/
theorem mul_P_random (h : Circuit c instances) :
    ∃ P : Point, P ≠ 0 ∧
      (Cell.«witness non-identity point».«x» c.«P»,
        Cell.«witness non-identity point».«y» c.«P») = coords P ∧
      (Cell.«variable-base scalar mul».«x_r #7»
          c.«variable-base scalar mul».«random [a]B #0».«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7»
          c.«variable-base scalar mul».«random [a]B #0».«variable-base scalar mul») =
        coords ((Cell.«load private».«load private»
          c.«variable-base scalar mul».«random scalar»).val • P) := by
  obtain ⟨P, hP, eP⟩ := witness_point_non_id_contract h.«P»
  exact ⟨P, hP, eP, mul_contract_random h P hP (q_nsmul P) eP⟩

end Halo2.CI.EccChip
