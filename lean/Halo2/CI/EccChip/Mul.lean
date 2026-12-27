module

public import Halo2.CI.EccChip.MulRows

/-!
# Check of `mul` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`), whose `EccChip`
uses `CircuitVersion::AnchoredBase`. Each call of `NonIdentityPoint::mul` with a
scalar `ScalarVar::BaseFieldElem` (`test_mul` in `halo2_gadgets/src/ecc/chip/mul.rs`)
is a namespace of the component `ecc.mul`: a region of shape
`variable-base scalar mul`, and the namespace `overflow check`
(`halo2_gadgets/src/ecc/chip/mul/overflow.rs`) of three regions, of shapes
`s = alpha + k_254 ⋅ 2^130`, `13 words range check`, and `overflow check`.

The theorems here prove the constraints and the contract of
`Halo2.Gadgets.Ecc.Mul` from `Component.«ecc.mul».Constraints`, which states the
shapes of the four regions and the equalities between their cells: the overflow
check copies three running sums of the multiplication, the cell `s`, and what the
range check leaves of `s`. The one equality that leaves the component, the copy of
the scalar into the overflow check, is a hypothesis. `mul_contract` is over the
seven groups of cells that the region reads the base from, and assumes nothing
about them. `mul_anchored_contract` takes in addition the copy constraints that
join each group to the base of the instruction, and is over that base.
`MulCircuit.lean` shows that the circuit provides these equalities at each call.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Utilities

/-- The cells of an instance of `mul`, by role: `r` is the region of shape
`variable-base scalar mul`, `rr` the region of shape `13 words range check`, `ro` the
region of shape `overflow check`, and `alpha` the scalar. -/
def mulCells (r rr ro : Region Fp) (alpha : Fp) : Mul.Cells where
  alpha := alpha
  doubleP := (r.advice 0 0, r.advice 1 0)
  doubleQ := (r.advice 2 0, r.advice 3 0)
  acc0 := (r.advice 2 1, r.advice 3 1)
  xP := mulXP r
  yP := mulYP r
  hiX := mulHiX r
  hiL1 := mulHiL1 r
  hiL2 := mulHiL2 r
  hiZ := mulHiZ r
  hiY := r.advice 4 127
  loX := mulLoX r
  loL1 := mulLoL1 r
  loL2 := mulLoL2 r
  loZ := mulLoZ r
  loY := r.advice 8 128
  cBase := mulCBase r
  cYP := mulCYP r
  cSum := mulCSum r
  cAcc := mulCAcc r
  cZ := mulCZ r
  lsbBase := (r.advice 0 136, r.advice 1 136)
  lsbL := (r.advice 0 135, r.advice 1 135)
  result := (r.advice 2 136, r.advice 3 136)
  z0 := r.advice 9 136
  s := ro.advice 8 1
  eta := ro.advice 6 2
  zs := rangeCheckCells rr

/-- The cells from which a region of shape `variable-base scalar mul` reads the base,
under the names that the fixture gives them. -/
def mulBaseCells (r : Region Fp) : Mul.BaseCells where
  doubleP := (Cell.«variable-base scalar mul».«x_p» r,
    Cell.«variable-base scalar mul».«y_p» r)
  doubleQ := (Cell.«variable-base scalar mul».«x_q» r,
    Cell.«variable-base scalar mul».«y_q» r)
  incomplete := (Cell.«variable-base scalar mul».«x_p #1» r,
    Cell.«variable-base scalar mul».«y_p #1» r)
  complete1 := (Cell.«variable-base scalar mul».«x_p #127» r,
    Cell.«variable-base scalar mul».«Copy `base.y`» r)
  complete2 := (Cell.«variable-base scalar mul».«x_p #129» r,
    Cell.«variable-base scalar mul».«Copy `base.y` #1» r)
  complete3 := (Cell.«variable-base scalar mul».«x_p #131» r,
    Cell.«variable-base scalar mul».«Copy `base.y` #2» r)
  lsb := (Cell.«variable-base scalar mul».«copy base_x» r,
    Cell.«variable-base scalar mul».«copy base_y» r)

/-- The base cells of `mulCells` are the named cells of the region. -/
theorem mulCells_base (r rr ro : Region Fp) (alpha : Fp) :
    (mulCells r rr ro alpha).base = mulBaseCells r := rfl

section Regions
variable {r rr ro : Region Fp} {alpha : Fp}

/-- The overflow check, over the cells of the three regions. The hypotheses are the
copy constraints between them. -/
theorem mul_overflow (hr : Shape.«13 words range check» rr) (ho : Shape.«overflow check» ro)
    (hz0 : Cell.«overflow check».«copy z_0» ro = Cell.«variable-base scalar mul».«z_0» r)
    (hz130 : Cell.«overflow check».«copy z_130» ro =
      Cell.«variable-base scalar mul».«z #124» r)
    (hk254 : Cell.«overflow check».«copy k_254» ro =
      Cell.«variable-base scalar mul».«z» r)
    (halpha : Cell.«overflow check».«copy original alpha» ro = alpha)
    (hsml : Cell.«overflow check».«copy s_minus_lo_130» ro =
      Cell.«13 words range check».«z_13» rr)
    (hs : Cell.«13 words range check».«z_0» rr = Cell.«overflow check».«copy s» ro) :
    Mul.Overflow.Constraints alpha (r.advice 9 136) (mulHiZ r 125) (mulHiZ r 1)
      (ro.advice 8 1) (ro.advice 6 2) (rangeCheckCells rr) := by
  have g := ho.«overflow checks @ 1»
  have s_check : ro.advice 8 1 - (ro.advice 7 1
      + ro.advice 7 0 * (((2 ^ 124 : ℕ) : Fp) * 64)) = 0 := g.«s_check»
  have recovery : ro.advice 6 0 - ro.advice 7 1
      - 45560315531506369815346746415080538113 = 0 := g.«recovery»
  have lo_zero : ro.advice 7 0 * (ro.advice 6 1 - ((2 ^ 124 : ℕ) : Fp)) = 0 := g.«lo_zero»
  have s_minus_lo : ro.advice 7 0 * ro.advice 7 2 = 0 := g.«s_minus_lo_130_check»
  have canonicity : (1 - ro.advice 7 0) * (1 - ro.advice 6 1 * ro.advice 6 2)
      * ro.advice 7 2 = 0 := g.«canonicity»
  have e0 : ro.advice 6 0 = r.advice 9 136 := hz0
  have e130 : ro.advice 6 1 = mulHiZ r 125 := hz130
  have ek : ro.advice 7 0 = mulHiZ r 1 := hk254
  have ea : ro.advice 7 1 = alpha := halpha
  have esml : ro.advice 7 2 = rangeCheckCells rr 13 := hsml
  rw [e0, ea] at recovery
  rw [ek, ea] at s_check
  rw [ek, e130] at lo_zero
  rw [ek, esml] at s_minus_lo
  rw [ek, e130, esml] at canonicity
  refine ⟨?_, ?_, ?_, s_minus_lo, canonicity, copy_check_contract hr hs⟩
  · push_cast at s_check
    linear_combination s_check
  · rw [Mul.tq]
    push_cast
    linear_combination recovery
  · push_cast at lo_zero
    linear_combination lo_zero

end Regions

section Component
variable {n : Component.«ecc.mul».Cells Fp} {alpha : Fp}

/-- The cells of a call of `mul`, by role, for the scalar `alpha`. -/
def mulComponentCells (n : Component.«ecc.mul».Cells Fp) (alpha : Fp) : Mul.Cells :=
  mulCells n.«variable-base scalar mul» n.«overflow check».«decompose s_{0..=129}»
    n.«overflow check».«overflow check» alpha

/-- A call of `mul` satisfies the constraints of the instruction. The component
states every copy constraint between its regions; the hypothesis is the one that
leaves it, the copy of the scalar into the overflow check. -/
theorem mul_constraints (h : Component.«ecc.mul».Constraints n)
    (halpha : Cell.«overflow check».«copy original alpha»
      n.«overflow check».«overflow check» = alpha) :
    Mul.Constraints (mulComponentCells n alpha) where
  double := mul_completeAdd h.«variable-base scalar mul».«complete addition @ 0»
  z_init := mul_z_init h.«variable-base scalar mul»
  hi_x := mul_start_hi_x h.«variable-base scalar mul»
  hi := mul_hi h.«variable-base scalar mul»
  lo_x := mul_start_lo_x h.«variable-base scalar mul»
  lo_z := mul_start_lo_z h.«variable-base scalar mul»
  lo := mul_lo h.«variable-base scalar mul»
  complete_acc := rfl
  complete_z := mul_start_complete_z h.«variable-base scalar mul»
  complete := mul_complete h.«variable-base scalar mul»
  lsb := mul_lsb h.«variable-base scalar mul»
  overflow :=
    mul_overflow h.«overflow check».«decompose s_{0..=129}»
      h.«overflow check».«overflow check»
      h.«overflow check / overflow check / copy z_0»
      h.«overflow check / overflow check / copy z_130»
      h.«overflow check / overflow check / copy k_254»
      halpha
      h.«overflow check».«overflow check / copy s_minus_lo_130»
      (h.«overflow check».«decompose s_{0..=129} / z_0».trans
        h.«overflow check».«overflow check / copy s».symm)

/-- A call of `mul`: when the seven groups of cells that the region reads the base
from hold a point `B` other than the identity that `q` annihilates, the result cells
hold `[alpha.val] B`. The hypothesis after the component is the copy of the scalar
into the overflow check. -/
theorem mul_contract (h : Component.«ecc.mul».Constraints n)
    (halpha : Cell.«overflow check».«copy original alpha»
      n.«overflow check».«overflow check» = alpha) :
    Mul.Contract alpha (mulBaseCells n.«variable-base scalar mul»)
      (Cell.«variable-base scalar mul».«x_r #7» n.«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7» n.«variable-base scalar mul») :=
  Mul.sound (mul_constraints h halpha)

/-- A call of `mul` whose seven groups of base cells are copies of the base `base`
of the instruction, as `CircuitVersion::AnchoredBase` makes them: when the base
holds a point `B` other than the identity that `q` annihilates, the result cells
hold `[alpha.val] B`. -/
theorem mul_anchored_contract (h : Component.«ecc.mul».Constraints n)
    (halpha : Cell.«overflow check».«copy original alpha»
      n.«overflow check».«overflow check» = alpha)
    {base : Fp × Fp} (hbase : (mulBaseCells n.«variable-base scalar mul»).Anchored base) :
    Mul.AnchoredContract alpha base
      (Cell.«variable-base scalar mul».«x_r #7» n.«variable-base scalar mul»,
        Cell.«variable-base scalar mul».«y_r #7» n.«variable-base scalar mul») :=
  Mul.sound_anchored (mul_constraints h halpha) hbase

end Component

end Halo2.CI.EccChip
