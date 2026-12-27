module

public import Halo2.CI.EccChip.Complete.MulFixed
public import Halo2.Gadgets.Ecc.MulFixed.FullWidth
public import Halo2.Gadgets.Pasta.Order

/-!
# The `EccChip` fixture is satisfiable: full-width fixed-base multiplication

The converse of `Halo2/CI/EccChip/MulFixedFullWidth.lean`: cells that satisfy the
constraints of `Halo2.Gadgets.Ecc.MulFixed.FullWidth` make a component
`ecc.mul_fixed.full_width`, and for every honest input the namespace `full_width` of
the circuit has cells that satisfy it.

`fullWidthRegion_shape` proves the shape of the region of the rows from the
constraints, with the fixed cells that hold `fullWidthTable`. `fullWidthCells` and
`fullWidthCells_constraints` are the component, `fullWidthCall_exists` a call for a scalar
by `FullWidth.complete`, and `fullWidth_exists` the namespace, with its four calls.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- Rows that satisfy `Rows` for `fullWidthTable`, with windows of three bits, make a
region of the shape "Full-width fixed-base mul (incomplete addition)": every cell
that the shape fixes is a number of the table, and every gate is a row of `Rows`. -/
theorem fullWidthRegion_shape {k x y u ax ay : ℕ → Fp}
    (h : Rows 84 (tableCoeff fullWidthTable) (tableZ fullWidthTable) k x y u ax ay)
    (hr : ∀ w < 85, InRange 8 (k w)) :
    Shape.«Full-width fixed-base mul (incomplete addition)»
      (windowRowsRegion fullWidthTable x y ax ay k u) := by
  constructor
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
  for_fields i < 85, "Full-width fixed-base scalar mul @ " 0 "" =>
    exact gate_of_fullWidth (c := tableCoeff fullWidthTable i) rfl rfl rfl rfl rfl rfl rfl rfl
      (h.checkX i (by decide)) (h.checkY i (by decide)) (h.onCurve i (by decide))
      (hr i (by decide))
  for_fields i < 83, "incomplete addition @ " 1 "" =>
    exact gate_of_addIncomplete
      ⟨h.addX (i + 1) (by decide) (by decide), h.addY (i + 1) (by decide) (by decide)⟩

/-- The cells of a call of full-width multiplication: the region of the rows, and the
region that adds the point of window 84 to the accumulator, with the result `out`. -/
def fullWidthCells (k x y u ax ay : ℕ → Fp) (w : AddWitness) (out : Fp × Fp) :
    Component.«ecc.mul_fixed.full_width».Cells Fp where
  «Full-width fixed-base mul (incomplete addition)» :=
    windowRowsRegion fullWidthTable x y ax ay k u
  «Full-width fixed-base mul (last window, complete addition)» :=
    addRegion (x 84, y 84) (ax 84, ay 84) out w.lam w.alpha w.beta w.gamma w.delta

/-- Cells that satisfy the constraints of full-width multiplication, for the fixed
cells of `fullWidthTable`, make a component `ecc.mul_fixed.full_width`. -/
theorem fullWidthCells_constraints {k x y u ax ay : ℕ → Fp} {lam alpha beta gamma delta : Fp}
    {out : Fp × Fp}
    (h : FullWidth.Constraints (tableCoeff fullWidthTable) (tableZ fullWidthTable) k x y u ax ay
      lam alpha beta gamma delta out) :
    Component.«ecc.mul_fixed.full_width».Constraints
      (fullWidthCells k x y u ax ay ⟨lam, alpha, beta, gamma, delta⟩ out) where
  «Full-width fixed-base mul (incomplete addition)» := fullWidthRegion_shape h.rows h.range
  «Full-width fixed-base mul (last window, complete addition)» :=
    ⟨gate_of_add (AddWitness.holds_of_completeAdd h.add)⟩
  «Full-width fixed-base mul (last window, complete addition) / x_p» := Eq.refl (x 84)
  «Full-width fixed-base mul (last window, complete addition) / y_p» := Eq.refl (y 84)
  «Full-width fixed-base mul (last window, complete addition) / x_q» := Eq.refl (ax 84)
  «Full-width fixed-base mul (last window, complete addition) / y_q» := Eq.refl (ay 84)

/-- What the cells of a call of full-width multiplication hold, for the base `B` and
the scalar `n`: the window cells hold the 85 digits of `n` in radix 8, and the result
cells hold `[n] B`. -/
structure FullWidthHolds (B : Point) (n : ℕ)
    (c : Component.«ecc.mul_fixed.full_width».Cells Fp) : Prop where
  windows : ∀ w : ℕ, w < 85 →
    c.«Full-width fixed-base mul (incomplete addition)».advice 4 (w : ℤ)
      = ((n / 8 ^ w % 8 : ℕ) : Fp)
  result :
    (Cell.«Full-width fixed-base mul (last window, complete addition)».«x_r»
        c.«Full-width fixed-base mul (last window, complete addition)»,
      Cell.«Full-width fixed-base mul (last window, complete addition)».«y_r»
        c.«Full-width fixed-base mul (last window, complete addition)») = coords (n • B)

/-- A call of full-width multiplication is satisfiable for every scalar below `2^255`,
for a base whose window table is `fullWidthTable`. There is no
exceptional scalar. -/
theorem fullWidthCall_exists {B : Point} (T : IsWindowTable 84 B fullWidthTable)
    {n : ℕ} (hn : n < 2 ^ 255) :
    ∃ c : Component.«ecc.mul_fixed.full_width».Cells Fp,
      Component.«ecc.mul_fixed.full_width».Constraints c ∧ FullWidthHolds B n c := by
  obtain ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, h⟩ :=
    FullWidth.complete (k := fun w => ((n / 8 ^ w % 8 : ℕ) : Fp)) T (q_nsmul _)
      ⟨n, hn, fun _ _ => rfl, rfl⟩
  exact ⟨_, fullWidthCells_constraints h, fun _ _ => rfl, rfl⟩

/-- What the cells of the namespace `full_width` hold, for the base `B` and the
scalars of its four multiplications. -/
structure FullWidthNamespaceHolds (B : Point) (n₀ n₁ n₂ n₃ : ℕ)
    (c : Namespace.«full_width».Cells Fp) : Prop where
  call₀ : FullWidthHolds B n₀ c.«random [a]B #0»
  call₁ : FullWidthHolds B n₁ c.«mul with double #0»
  call₂ : FullWidthHolds B n₂ c.«mul by zero»
  call₃ : FullWidthHolds B n₃ c.«mul by -1 #0»

/-- The namespace `full_width` is satisfiable for every base
whose window table is `fullWidthTable` and every four scalars below `2^255` of which
the first, the second, and the fourth do not annihilate the base. The test circuit
takes the scalars to be a random scalar, the scalar whose last addition is a
doubling, `0`, and `-1`; it witnesses the first, second, and fourth product as
non-identity points, which excludes the multiples of the group order for them, and no
scalar is otherwise excluded. -/
theorem fullWidth_exists {B : Point} (T : IsWindowTable 84 B fullWidthTable)
    {n₀ n₁ n₂ n₃ : ℕ} (hn₀ : n₀ < 2 ^ 255) (hn₁ : n₁ < 2 ^ 255)
    (hn₂ : n₂ < 2 ^ 255) (hn₃ : n₃ < 2 ^ 255) (h₀ : n₀ • B ≠ 0) (h₁ : n₁ • B ≠ 0)
    (h₃ : n₃ • B ≠ 0) :
    ∃ c : Namespace.«full_width».Cells Fp,
      Namespace.«full_width».Constraints c ∧ FullWidthNamespaceHolds B n₀ n₁ n₂ n₃ c := by
  obtain ⟨c₀, hc₀, hh₀⟩ := fullWidthCall_exists T hn₀
  obtain ⟨c₁, hc₁, hh₁⟩ := fullWidthCall_exists T hn₁
  obtain ⟨c₂, hc₂, hh₂⟩ := fullWidthCall_exists T hn₂
  obtain ⟨c₃, hc₃, hh₃⟩ := fullWidthCall_exists T hn₃
  exact ⟨
    { «random [a]B #0» := c₀
      «random [a]B #1» := ⟨pointRegion (coords (n₀ • B)), Region.ofColumns [] []⟩
      «mul with double #0» := c₁
      «mul with double #1» := ⟨pointRegion (coords (n₁ • B)), Region.ofColumns [] []⟩
      «mul by zero» := c₂
      «mul by -1 #0» := c₃
      «mul by -1 #1» := ⟨pointRegion (coords (n₃ • B)), Region.ofColumns [] []⟩ },
    { «random [a]B #0» := hc₀
      «random [a]B #1» := ⟨pointRegion_coords h₀, ⟨⟩⟩
      «mul with double #0» := hc₁
      «mul with double #1» := ⟨pointRegion_coords h₁, ⟨⟩⟩
      «mul by zero» := hc₂
      «mul by -1 #0» := hc₃
      «mul by -1 #1» := ⟨pointRegion_coords h₃, ⟨⟩⟩
      «random [a]B #1 / expected point / x» := (congrArg Prod.fst hh₀.result).symm
      «random [a]B #1 / expected point / y» := (congrArg Prod.snd hh₀.result).symm
      «mul with double #1 / expected point / x» := (congrArg Prod.fst hh₁.result).symm
      «mul with double #1 / expected point / y» := (congrArg Prod.snd hh₁.result).symm
      «mul by -1 #1 / expected point / x» := (congrArg Prod.fst hh₃.result).symm
      «mul by -1 #1 / expected point / y» := (congrArg Prod.snd hh₃.result).symm },
    ⟨hh₀, hh₁, hh₂, hh₃⟩⟩

end Halo2.CI.EccChip
