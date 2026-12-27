module

public import Halo2.CI.EccChip.Complete.MulFixed
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
public import Halo2.Gadgets.Pasta.Order

/-!
# The `EccChip` fixture is satisfiable: fixed-base multiplication by a base-field element

The converse of `Halo2/CI/EccChip/MulFixedBaseFieldElem.lean`: cells that satisfy the
gates of `Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem` make a component
`ecc.mul_fixed.base_field_elem`, and for every honest input the namespace
`base_field_elem` of the circuit has cells that satisfy it.

`baseFieldRegion_shape` proves the shape of the region of the rows from the gates,
with the fixed cells that hold `baseFieldTable`; `runningSumRegion_witnessCheck` that
of the range check of `α_0 + 2^130 - t_p`; and `canonicityRegion_shape` that of the
region `Canonicity checks`. `baseFieldCells` and `baseFieldCells_constraints` are the
component, `baseFieldCall_exists` a call for an element by `BaseFieldElem.complete`,
and `baseField_exists` the namespace, with its four calls.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets.Utilities

/-- Rows that satisfy `Rows` for `baseFieldTable` on the windows of the running sum
`z`, each of three bits, with the running sum ending in zero, make a region of the
shape "Base-field elem fixed-base mul (incomplete addition)". -/
theorem baseFieldRegion_shape {z x y u ax ay : ℕ → Fp}
    (h : Rows 84 (tableCoeff baseFieldTable) (tableZ baseFieldTable)
      (fun w => z w - z (w + 1) * 8) x y u ax ay)
    (hr : ∀ w < 85, InRange 8 (z w - z (w + 1) * 8)) (hf : z 85 = 0) :
    Shape.«Base-field elem fixed-base mul (incomplete addition)»
      (windowRowsRegion baseFieldTable x y ax ay z u) := by
  constructor
  case «z_85» => exact hf.trans Nat.cast_zero.symm
  case «x_q» => exact h.init.1
  case «y_q» => exact h.init.2
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 0" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 1" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 2" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 3" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 4" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 5" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 6" => exact rfl
  for_fields i < 85, "Lagrange interpolation coeff for window: " 0 ", k: 7" => exact rfl
  for_fields i < 85, "z-value for window: " 0 "" => exact rfl
  for_fields i < 85, "range check @ " 0 "" => exact gate_of_rangeCheck (hr i (by decide))
  for_fields i < 85, "Running sum coordinates check @ " 0 "" =>
    exact gate_of_runningCoords (c := tableCoeff baseFieldTable i) rfl rfl rfl rfl rfl rfl rfl rfl
      (h.checkX i (by decide)) (h.checkY i (by decide)) (h.onCurve i (by decide))
  for_fields i < 83, "incomplete addition @ " 1 "" =>
    exact gate_of_addIncomplete
      ⟨h.addX (i + 1) (by decide) (by decide), h.addY (i + 1) (by decide) (by decide)⟩

/-- A running sum that satisfies the constraints of a non-strict range check of 13
words makes a region of the shape `Witness element`. -/
theorem runningSumRegion_witnessCheck {element : Fp} {zs : ℕ → Fp}
    (h : LookupRangeCheck.RangeCheck.Constraints 10 13 false Table.«table_idx» element zs) :
    Shape.«Witness element» (runningSumRegion zs) := by
  constructor
  for_fields k < 13, "lookup0 @ " 0 "" => exact Lookup.lookup0.of_running (h.word k (by decide))

/-- The region `Canonicity checks`: the copies of the input `α` and of `z_84` in row
0; the copy of `α_0 + 2^130 - t_p` and the cells `α_1` and `α_2` in row 1; and the
copies of the last running sum of the range check, of `z_44`, and of `z_43` in
row 2. -/
def canonicityRegion (α z84 a0' a1 a2 z13 z44 z43 : Fp) : Region Fp :=
  Region.ofColumns
    [Column.zero, Column.zero, Column.zero, Column.zero, Column.zero, Column.zero,
      Column.cells [α, a0', z13], Column.cells [0, a1, z44], Column.cells [z84, a2, z43]] []

/-- The cells of a call of multiplication by a base-field element: the region of the
rows, the region that adds the point of window 84, the range check of
`α_0 + 2^130 - t_p`, and the canonicity checks. -/
def baseFieldCells (z x y u ax ay zs : ℕ → Fp) (w : AddWitness) (a0' a1 a2 : Fp)
    (out : Fp × Fp) : Component.«ecc.mul_fixed.base_field_elem».Cells Fp where
  «Base-field elem fixed-base mul (incomplete addition)» :=
    windowRowsRegion baseFieldTable x y ax ay z u
  «Base-field elem fixed-base mul (complete addition)» :=
    addRegion (x 84, y 84) (ax 84, ay 84) out w.lam w.alpha w.beta w.gamma w.delta
  «Lookup range check alpha_0 + 2^130 - t_p» := runningSumRegion zs
  «Canonicity checks» := canonicityRegion (z 0) (z 84) a0' a1 a2 (zs 13) (z 44) (z 43)

/-- Cells that satisfy the gates of multiplication by a base-field element, for the
fixed cells of `baseFieldTable` and the lookup table of the fixture, make a component
`ecc.mul_fixed.base_field_elem`. -/
theorem baseFieldCells_constraints {z x y u ax ay zs : ℕ → Fp}
    {lam alpha beta gamma delta a0' a1 a2 : Fp} {out : Fp × Fp}
    (h : BaseFieldElem.Gates Table.«table_idx» (tableCoeff baseFieldTable)
      (tableZ baseFieldTable) z x y u ax ay lam alpha beta gamma delta a0' zs a1 a2 out) :
    Component.«ecc.mul_fixed.base_field_elem».Constraints
      (baseFieldCells z x y u ax ay zs ⟨lam, alpha, beta, gamma, delta⟩ a0' a1 a2 out) where
  «Base-field elem fixed-base mul (incomplete addition)» :=
    baseFieldRegion_shape h.rows h.range h.final
  «Base-field elem fixed-base mul (complete addition)» :=
    ⟨gate_of_add (AddWitness.holds_of_completeAdd h.add)⟩
  «Lookup range check alpha_0 + 2^130 - t_p» := runningSumRegion_witnessCheck h.prime
  «Canonicity checks» := ⟨⟨h.c1, h.c2, h.c3, h.c4, h.a1_range, h.a2_bool, h.c7, h.c8⟩⟩
  «Base-field elem fixed-base mul (complete addition) / x_p» := Eq.refl (x 84)
  «Base-field elem fixed-base mul (complete addition) / y_p» := Eq.refl (y 84)
  «Base-field elem fixed-base mul (complete addition) / x_q» := Eq.refl (ax 84)
  «Base-field elem fixed-base mul (complete addition) / y_q» := Eq.refl (ay 84)
  «Canonicity checks / Copy α» := Eq.refl (z 0)
  «Canonicity checks / Copy z_84_alpha» := Eq.refl (z 84)
  «Canonicity checks / Copy α_0 + 2^130 - t_p» := h.prime.copy.symm
  «Canonicity checks / Copy z_13_alpha_0_prime» := Eq.refl (zs 13)
  «Canonicity checks / Copy z_44_alpha» := Eq.refl (z 44)
  «Canonicity checks / Copy z_43_alpha» := Eq.refl (z 43)

/-- What the cells of a call of multiplication by a base-field element hold, for the
base `B` and the element `α`: the first running sum is `α`, and the result cells hold
the multiple of the base by the integer of `α`. -/
structure BaseFieldHolds (B : Point) (α : Fp)
    (c : Component.«ecc.mul_fixed.base_field_elem».Cells Fp) : Prop where
  input :
    Cell.«Base-field elem fixed-base mul (incomplete addition)».«copy z_0 = alpha»
      c.«Base-field elem fixed-base mul (incomplete addition)» = α
  result :
    (Cell.«Base-field elem fixed-base mul (complete addition)».«x_r»
        c.«Base-field elem fixed-base mul (complete addition)»,
      Cell.«Base-field elem fixed-base mul (complete addition)».«y_r»
        c.«Base-field elem fixed-base mul (complete addition)») = coords (α.val • B)

/-- A call of multiplication by a base-field element is satisfiable for every element,
for a base whose window table is `baseFieldTable`. There is no
exceptional element. -/
theorem baseFieldCall_exists {B : Point} (T : IsWindowTable 84 B baseFieldTable) (α : Fp) :
    ∃ c : Component.«ecc.mul_fixed.base_field_elem».Cells Fp,
      Component.«ecc.mul_fixed.base_field_elem».Constraints c ∧ BaseFieldHolds B α c := by
  obtain ⟨z, x, y, u, ax, ay, zs, lam, alpha, beta, gamma, delta, a0', a1, a2, hz, h⟩ :=
    BaseFieldElem.complete T (q_nsmul _) lookup_table_idx_fullRangeTable α
  exact ⟨_, baseFieldCells_constraints h, hz, rfl⟩

/-- What the cells of the namespace `base_field_elem` hold, for the base `B` and the
elements of its four multiplications. -/
structure BaseFieldNamespaceHolds (B : Point) (α₀ α₁ α₂ α₃ : Fp)
    (c : Namespace.«base_field_elem».Cells Fp) : Prop where
  call₀ : BaseFieldHolds B α₀ c.«random [a]B #0»
  call₁ : BaseFieldHolds B α₁ c.«mul with double #1»
  call₂ : BaseFieldHolds B α₂ c.«mul by zero»
  call₃ : BaseFieldHolds B α₃ c.«mul by -1 #0»

/-- The namespace `base_field_elem` is satisfiable for every base
whose window table is `baseFieldTable` and every four elements of which the integers
of the first, the second, and the fourth do not annihilate the base. The test circuit
takes the elements to be a random element, the element whose last addition is a
doubling, `0`, and `-1`; it witnesses the first, second, and fourth product as
non-identity points, which excludes the element zero for them, and no element is
otherwise excluded. -/
theorem baseField_exists {B : Point} (T : IsWindowTable 84 B baseFieldTable)
    {α₀ α₁ α₃ : Fp} (α₂ : Fp) (h₀ : α₀.val • B ≠ 0) (h₁ : α₁.val • B ≠ 0)
    (h₃ : α₃.val • B ≠ 0) :
    ∃ c : Namespace.«base_field_elem».Cells Fp,
      Namespace.«base_field_elem».Constraints c ∧ BaseFieldNamespaceHolds B α₀ α₁ α₂ α₃ c := by
  obtain ⟨c₀, hc₀, hh₀⟩ := baseFieldCall_exists T α₀
  obtain ⟨c₁, hc₁, hh₁⟩ := baseFieldCall_exists T α₁
  obtain ⟨c₂, hc₂, hh₂⟩ := baseFieldCall_exists T α₂
  obtain ⟨c₃, hc₃, hh₃⟩ := baseFieldCall_exists T α₃
  exact ⟨
    { «random base field element» := cellRegion α₀
      «random [a]B #0» := c₀
      «random [a]B #1» := ⟨pointRegion (coords (α₀.val • B)), Region.ofColumns [] []⟩
      «mul with double #0» := cellRegion α₁
      «mul with double #1» := c₁
      «mul with double #2» := ⟨pointRegion (coords (α₁.val • B)), Region.ofColumns [] []⟩
      «zero» := cellRegion α₂
      «mul by zero» := c₂
      «-1» := cellRegion α₃
      «mul by -1 #0» := c₃
      «mul by -1 #1» := ⟨pointRegion (coords (α₃.val • B)), Region.ofColumns [] []⟩ },
    { «random base field element» := ⟨⟩
      «random [a]B #0» := hc₀
      «random [a]B #1» := ⟨pointRegion_coords h₀, ⟨⟩⟩
      «mul with double #0» := ⟨⟩
      «mul with double #1» := hc₁
      «mul with double #2» := ⟨pointRegion_coords h₁, ⟨⟩⟩
      «zero» := ⟨⟩
      «mul by zero» := hc₂
      «-1» := ⟨⟩
      «mul by -1 #0» := hc₃
      «mul by -1 #1» := ⟨pointRegion_coords h₃, ⟨⟩⟩
      «random [a]B #0 / Base-field elem fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₀.input
      «random [a]B #1 / expected point / x» := (congrArg Prod.fst hh₀.result).symm
      «random [a]B #1 / expected point / y» := (congrArg Prod.snd hh₀.result).symm
      «mul with double #1 / Base-field elem fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₁.input
      «mul with double #2 / expected point / x» := (congrArg Prod.fst hh₁.result).symm
      «mul with double #2 / expected point / y» := (congrArg Prod.snd hh₁.result).symm
      «mul by zero / Base-field elem fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₂.input
      «mul by -1 #0 / Base-field elem fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₃.input
      «mul by -1 #1 / expected point / x» := (congrArg Prod.fst hh₃.result).symm
      «mul by -1 #1 / expected point / y» := (congrArg Prod.snd hh₃.result).symm },
    ⟨hh₀, hh₁, hh₂, hh₃⟩⟩

end Halo2.CI.EccChip
