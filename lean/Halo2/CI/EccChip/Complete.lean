module

public import Halo2.CI.EccChip.Complete.Points
public import Halo2.CI.EccChip.Complete.Mul
public import Halo2.CI.EccChip.Complete.MulFixedFullWidth
public import Halo2.CI.EccChip.Complete.MulFixedShort
public import Halo2.CI.EccChip.Complete.MulFixedBaseFieldElem
public import Halo2.Gadgets.Pasta.Order

/-!
# The `EccChip` fixture is satisfiable

The converse of the checks of `Halo2/CI/EccChip/`: for every honest input of the test
circuit of `halo2_gadgets/src/ecc.rs` there are cells that satisfy the whole circuit,
and every instruction's result cells hold what the instruction computes.

`Inputs` are the honest inputs, with the relations among them that the circuit
constrains, and `Holds` is what the cells hold. `Circuit.complete` builds the cells of
the circuit from the namespaces of the modules of `Halo2/CI/EccChip/Complete/`:

* `Points` has the regions that witness points and add them, and the namespaces
  `complete addition`, `incomplete addition`, and `variable-base sign-scalar mul`;
* `Mul` has the namespace `variable-base scalar mul`;
* `MulFixedFullWidth`, `MulFixedShort`, and `MulFixedBaseFieldElem` have the
  namespaces of the three fixed-base multiplications, over what `MulFixed` shares.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- The honest inputs of the test circuit, each as general as the circuit allows.

The test circuit takes a random point `P`, its negation, and a random point `Q`; adds
them with the complete and the incomplete addition, and `P` to four images of `P`
under the endomorphism; multiplies `P` by three scalars; applies the two signs to a
point; and multiplies each of three fixed bases by scalars of its kind. Each field
that excludes an input is a constraint of the circuit:

* `P` and `Q` are witnessed as non-identity points, and so are the four points `E`,
  which stand for the images of `P`;
* the incomplete addition `P + Q` is defined when `P` and `Q` are neither equal nor
  opposite, and the circuit witnesses the sum as a non-identity point;
* a product that the circuit witnesses as a non-identity point is not the identity:
  the first and the third variable-base scalar are not zero, and the scalars of the
  fixed bases that the test compares with an expected point do not annihilate the
  base. The other scalars are arbitrary.

The fixed cells of the circuit hold the window table of each fixed base. -/
structure Inputs where
  /-- The point `P`. -/
  P : Point
  /-- The point `Q`. -/
  Q : Point
  /-- The four points that the circuit adds to `P` after `Q`. -/
  E : ℕ → Point
  /-- The point to which the circuit applies each sign, which may be the identity. -/
  S : Point
  /-- The scalars of the three variable-base multiplications. -/
  a : ℕ → Fp
  /-- The base of the full-width multiplications. -/
  fullBase : Point
  /-- The scalars of the four full-width multiplications. -/
  full : ℕ → ℕ
  /-- The base of the multiplications by a short signed scalar. -/
  shortBase : Point
  /-- Whether each of the seven short scalars is negative. -/
  shortNeg : ℕ → Bool
  /-- The magnitudes of the seven short scalars. -/
  short : ℕ → ℕ
  /-- The base of the multiplications by a base-field element. -/
  fieldBase : Point
  /-- The elements of the four multiplications by a base-field element. -/
  field : ℕ → Fp
  P_ne_zero : P ≠ 0
  Q_ne_zero : Q ≠ 0
  P_ne_Q : P ≠ Q
  P_ne_neg_Q : P ≠ -Q
  E_ne_zero : ∀ i < 4, E i ≠ 0
  a_ne_zero₀ : a 0 ≠ 0
  a_ne_zero₂ : a 2 ≠ 0
  fullWindows : IsWindowTable 84 fullBase fullWidthTable
  full_lt : ∀ i < 4, full i < 2 ^ 255
  full_ne_zero₀ : full 0 • fullBase ≠ 0
  full_ne_zero₁ : full 1 • fullBase ≠ 0
  full_ne_zero₃ : full 3 • fullBase ≠ 0
  shortWindows : IsWindowTable 21 shortBase shortTable
  short_lt : ∀ i < 7, short i < 2 ^ 64
  short_ne_zero : ∀ i < 5, short i • shortBase ≠ 0
  fieldWindows : IsWindowTable 84 fieldBase baseFieldTable
  field_ne_zero₀ : (field 0).val • fieldBase ≠ 0
  field_ne_zero₁ : (field 1).val • fieldBase ≠ 0
  field_ne_zero₃ : (field 3).val • fieldBase ≠ 0

/-- What the cells of the circuit hold for the inputs `i`: the regions `P`, `-P`, `Q`,
and `identity` hold those points; the namespaces of the additions and of the signs
are the cells of `Points`, in which each result is the sum or the signed point; and
each multiplication holds its scalar and, in its result cells, the multiple of its
base. -/
structure Holds (i : Inputs) (c : Circuit.Cells Fp) : Prop where
  P : c.«P» = pointRegion (coords i.P)
  negP : c.«-P» = pointRegion (coords (-i.P))
  Q : c.«Q» = pointRegion (coords i.Q)
  identity : c.«identity» = pointRegion (coords (0 : Point))
  completeAddition : c.«complete addition» = completeAdditionCells i.P i.Q i.E
  incompleteAddition : c.«incomplete addition» = incompleteAdditionCells i.P i.Q
  signScalar : c.«variable-base sign-scalar mul» = signScalarCells i.S
  mul : VariableBaseMulHolds i.P (i.a 0) (i.a 1) (i.a 2) c.«variable-base scalar mul»
  fullWidth :
    FullWidthNamespaceHolds i.fullBase (i.full 0) (i.full 1) (i.full 2) (i.full 3)
      c.«full-width fixed-base scalar mul»
  short :
    ShortNamespaceHolds i.shortBase i.shortNeg i.short c.«signed short fixed-base scalar mul»
  field :
    BaseFieldNamespaceHolds i.fieldBase (i.field 0) (i.field 1) (i.field 2) (i.field 3)
      c.«fixed-base scalar mul with base field element»

/-- The fixture is satisfiable for every honest input: there are cells of the circuit
that satisfy it and hold, for each instruction, its inputs and what it computes. The
circuit has no instance cells. -/
theorem Circuit.complete (i : Inputs) (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧ Holds i c := by
  obtain ⟨m, hm, hs⟩ :=
    variableBaseMul_exists i.P_ne_zero i.a_ne_zero₀ (i.a 1) i.a_ne_zero₂
  obtain ⟨f, hf, hfs⟩ :=
    fullWidth_exists i.fullWindows (i.full_lt 0 (by decide))
      (i.full_lt 1 (by decide)) (i.full_lt 2 (by decide)) (i.full_lt 3 (by decide))
      i.full_ne_zero₀ i.full_ne_zero₁ i.full_ne_zero₃
  obtain ⟨s, hsc, hss⟩ :=
    short_exists i.shortWindows i.shortNeg i.short_lt i.short_ne_zero
  obtain ⟨b, hb, hbs⟩ :=
    baseField_exists i.fieldWindows (i.field 2) i.field_ne_zero₀
      i.field_ne_zero₁ i.field_ne_zero₃
  have hPP : i.P + i.P ≠ 0 := by
    have h := Mul.zsmul_ne_zero (q_nsmul _) i.P_ne_zero (i := 2) (by norm_num) (by norm_num [q])
    rwa [two_zsmul] at h
  have hPQ : i.P + i.Q ≠ 0 := fun h => i.P_ne_neg_Q (eq_neg_of_add_eq_zero_left h)
  have neg_ne_zero : -i.P ≠ 0 := neg_ne_zero.mpr i.P_ne_zero
  exact ⟨
    { «P» := pointRegion (coords i.P)
      «-P» := pointRegion (coords (-i.P))
      «Q» := pointRegion (coords i.Q)
      «identity» := pointRegion (coords (0 : Point))
      «complete addition» := completeAdditionCells i.P i.Q i.E
      «incomplete addition» := incompleteAdditionCells i.P i.Q
      «variable-base scalar mul» := m
      «variable-base sign-scalar mul» := signScalarCells i.S
      «full-width fixed-base scalar mul» := f
      «signed short fixed-base scalar mul» := s
      «fixed-base scalar mul with base field element» := b },
    { «P» := pointRegion_coords i.P_ne_zero
      «-P» := pointRegion_coords neg_ne_zero
      «Q» := pointRegion_coords i.Q_ne_zero
      «identity» := pointRegion_point (WitnessPoint.complete ⟨0, rfl⟩)
      «complete addition» := completeAddition_constraints hPQ hPP i.E_ne_zero
      «incomplete addition» :=
        incompleteAddition_constraints i.P_ne_zero i.Q_ne_zero i.P_ne_Q i.P_ne_neg_Q
      «variable-base scalar mul» := hm
      «variable-base sign-scalar mul» := signScalar_constraints i.S
      «full-width fixed-base scalar mul» := hf
      «signed short fixed-base scalar mul» := hsc
      «fixed-base scalar mul with base field element» := hb
      «complete addition / P + (-P) / x_p» := rfl
      «complete addition / P + (-P) / y_p» := rfl
      «complete addition / P + (-P) / x_q» := rfl
      «complete addition / P + (-P) / y_q» := rfl
      «complete addition / P + Q / x_p» := rfl
      «complete addition / P + Q / y_p» := rfl
      «complete addition / P + Q / x_q» := rfl
      «complete addition / P + Q / y_q» := rfl
      «complete addition / P + P / x_p» := rfl
      «complete addition / P + P / y_p» := rfl
      «complete addition / P + P / x_q» := rfl
      «complete addition / P + P / y_q» := rfl
      «complete addition / P + 𝒪 / x_p» := rfl
      «complete addition / P + 𝒪 / y_p» := rfl
      «complete addition / P + 𝒪 / x_r» := rfl
      «complete addition / P + 𝒪 / y_r» := rfl
      «complete addition / 𝒪 + P / x_q» := rfl
      «complete addition / 𝒪 + P / y_q» := rfl
      «complete addition / 𝒪 + P / x_r» := rfl
      «complete addition / 𝒪 + P / y_r» := rfl
      «complete addition / P + endo(P) / x_p» := rfl
      «complete addition / P + endo(P) / y_p» := rfl
      «complete addition / P + endo(-P) / x_p» := rfl
      «complete addition / P + endo(-P) / y_p» := rfl
      «complete addition / P + endo^2(P) / x_p» := rfl
      «complete addition / P + endo^2(P) / y_p» := rfl
      «complete addition / P + endo^2(-P) / x_p» := rfl
      «complete addition / P + endo^2(-P) / y_p» := rfl
      «incomplete addition / P + Q / x_p» := rfl
      «incomplete addition / P + Q / y_p» := rfl
      «incomplete addition / P + Q / x_q» := rfl
      «incomplete addition / P + Q / y_q» := rfl
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p» :=
        hs.base₀.«x_p»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_p» :=
        hs.base₀.«y_p»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_q» :=
        hs.base₀.«x_q»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_q» :=
        hs.base₀.«y_q»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #1» :=
        hs.base₀.«x_p #1»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / y_p #1» :=
        hs.base₀.«y_p #1»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y`» :=
        hs.base₀.«Copy `base.y`»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #127» :=
        hs.base₀.«x_p #127»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y` #1» :=
        hs.base₀.«Copy `base.y` #1»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #129» :=
        hs.base₀.«x_p #129»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / Copy `base.y` #2» :=
        hs.base₀.«Copy `base.y` #2»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / x_p #131» :=
        hs.base₀.«x_p #131»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / copy base_x» :=
        hs.base₀.«copy base_x»
      «variable-base scalar mul / random [a]B #0 / variable-base scalar mul / copy base_y» :=
        hs.base₀.«copy base_y»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_p» := hs.base₁.«x_p»
      «variable-base scalar mul / [0]B / variable-base scalar mul / y_p» := hs.base₁.«y_p»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_q» := hs.base₁.«x_q»
      «variable-base scalar mul / [0]B / variable-base scalar mul / y_q» := hs.base₁.«y_q»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_p #1» := hs.base₁.«x_p #1»
      «variable-base scalar mul / [0]B / variable-base scalar mul / y_p #1» := hs.base₁.«y_p #1»
      «variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y`» :=
        hs.base₁.«Copy `base.y`»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_p #127» :=
        hs.base₁.«x_p #127»
      «variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y` #1» :=
        hs.base₁.«Copy `base.y` #1»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_p #129» :=
        hs.base₁.«x_p #129»
      «variable-base scalar mul / [0]B / variable-base scalar mul / Copy `base.y` #2» :=
        hs.base₁.«Copy `base.y` #2»
      «variable-base scalar mul / [0]B / variable-base scalar mul / x_p #131» :=
        hs.base₁.«x_p #131»
      «variable-base scalar mul / [0]B / variable-base scalar mul / copy base_x» :=
        hs.base₁.«copy base_x»
      «variable-base scalar mul / [0]B / variable-base scalar mul / copy base_y» :=
        hs.base₁.«copy base_y»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p» := hs.base₂.«x_p»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_p» := hs.base₂.«y_p»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_q» := hs.base₂.«x_q»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_q» := hs.base₂.«y_q»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #1» :=
        hs.base₂.«x_p #1»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / y_p #1» :=
        hs.base₂.«y_p #1»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y`» :=
        hs.base₂.«Copy `base.y`»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #127» :=
        hs.base₂.«x_p #127»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y` #1» :=
        hs.base₂.«Copy `base.y` #1»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #129» :=
        hs.base₂.«x_p #129»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / Copy `base.y` #2» :=
        hs.base₂.«Copy `base.y` #2»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / x_p #131» :=
        hs.base₂.«x_p #131»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / copy base_x» :=
        hs.base₂.«copy base_x»
      «variable-base scalar mul / [-1]B #0 / variable-base scalar mul / copy base_y» :=
        hs.base₂.«copy base_y»
      «lookup0 disabled» := Lookup.lookup0.disabled_holds },
    { P := rfl
      negP := rfl
      Q := rfl
      identity := rfl
      completeAddition := rfl
      incompleteAddition := rfl
      signScalar := rfl
      mul := hs
      fullWidth := hfs
      short := hss
      field := hbs }⟩

end Halo2.CI.EccChip
