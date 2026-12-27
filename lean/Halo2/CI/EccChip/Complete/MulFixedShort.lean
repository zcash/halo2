module

public import Halo2.CI.EccChip.Complete.MulFixed
public import Halo2.Gadgets.Ecc.MulFixed.Short
public import Halo2.Gadgets.Pasta.Order

/-!
# The `EccChip` fixture is satisfiable: fixed-base multiplication by a short signed scalar

The converse of `Halo2/CI/EccChip/MulFixedShort.lean`: cells that satisfy the
constraints of `Halo2.Gadgets.Ecc.MulFixed.Short` make a component
`ecc.mul_fixed.short`, and for every honest input the namespace
`signed short fixed-base scalar mul` of the circuit has cells that satisfy it.

`shortRegion_shape` proves the shape of the region of the rows from the constraints,
with the fixed cells that hold `shortTable`, and `shortLastRegion_shape` that of the
region of the most significant word, which adds the point of the last window and
applies the sign. `shortCells` and `shortCells_constraints` are the component,
`shortCall_exists` a call for a magnitude and a sign by `Short.complete`, and
`short_exists` the namespace, with its seven calls.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- Rows that satisfy `Rows` for `shortTable` on the windows of the running sum `z`,
each of three bits, with the running sum ending in zero, make a region of the shape
"Short fixed-base mul (incomplete addition)". -/
theorem shortRegion_shape {z x y u ax ay : ℕ → Fp}
    (h : Rows 21 (tableCoeff shortTable) (tableZ shortTable) (fun w => z w - z (w + 1) * 8)
      x y u ax ay)
    (hr : ∀ w < 22, InRange 8 (z w - z (w + 1) * 8)) (hf : z 22 = 0) :
    Shape.«Short fixed-base mul (incomplete addition)»
      (windowRowsRegion shortTable x y ax ay z u) := by
  constructor
  case «z_22» => exact hf.trans Nat.cast_zero.symm
  case «x_q» => exact h.init.1
  case «y_q» => exact h.init.2
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 0" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 1" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 2" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 3" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 4" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 5" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 6" => exact rfl
  for_fields i < 22, "Lagrange interpolation coeff for window: " 0 ", k: 7" => exact rfl
  for_fields i < 22, "z-value for window: " 0 "" => exact rfl
  for_fields i < 22, "range check @ " 0 "" => exact gate_of_rangeCheck (hr i (by decide))
  for_fields i < 22, "Running sum coordinates check @ " 0 "" =>
    exact gate_of_runningCoords (c := tableCoeff shortTable i) rfl rfl rfl rfl rfl rfl rfl rfl
      (h.checkX i (by decide)) (h.checkY i (by decide)) (h.onCurve i (by decide))
  for_fields i < 20, "incomplete addition @ " 1 "" =>
    exact gate_of_addIncomplete
      ⟨h.addX (i + 1) (by decide) (by decide), h.addY (i + 1) (by decide) (by decide)⟩

/-- The region "Short fixed-base mul (most significant word)": the addition of the
point `p` of the last window to the accumulator `q`, with the cells `w` beside it, in
row 0; and in row 1 the unsigned product `(x_r, y_r)`, the sign, the last window, and
the `y`-coordinate `y_var` of the signed product. -/
def shortLastRegion (p q : Fp × Fp) (w : AddWitness) (x_r y_r sign last y_var : Fp) :
    Region Fp :=
  Region.ofColumns
    [Column.cells [p.1], Column.cells [p.2, y_var], Column.cells [q.1, x_r],
      Column.cells [q.2, y_r], Column.cells [w.lam, sign], Column.cells [w.alpha, last],
      Column.cells [w.beta], Column.cells [w.gamma], Column.cells [w.delta]] []

/-- Cells that satisfy the complete addition and the gate of the short scalar make a
region of the shape "Short fixed-base mul (most significant word)". -/
theorem shortLastRegion_shape {p q : Fp × Fp} {w : AddWitness} {x_r y_r sign last y_var : Fp}
    (add : w.Holds p q (x_r, y_r)) (bool : IsBool last) (sign_check : sign * sign - 1 = 0)
    (y_check : (y_var - y_r) * (y_var + y_r) = 0) (negation : sign * y_var - y_r = 0) :
    Shape.«Short fixed-base mul (most significant word)»
      (shortLastRegion p q w x_r y_r sign last y_var) :=
  ⟨gate_of_add add, ⟨bool, sign_check, y_check, negation⟩⟩

/-- The cells of a call of multiplication by a short signed scalar: the region of the
rows, and the region of the most significant word. -/
def shortCells (z x y u ax ay : ℕ → Fp) (w : AddWitness) (y_r sign : Fp) (out : Fp × Fp) :
    Component.«ecc.mul_fixed.short».Cells Fp where
  «Short fixed-base mul (incomplete addition)» := windowRowsRegion shortTable x y ax ay z u
  «Short fixed-base mul (most significant word)» :=
    shortLastRegion (x 21, y 21) (ax 21, ay 21) w out.1 y_r sign (z 21) out.2

/-- Cells that satisfy the constraints of multiplication by a short signed scalar, for
the fixed cells of `shortTable`, make a component `ecc.mul_fixed.short`. -/
theorem shortCells_constraints {z x y u ax ay : ℕ → Fp} {lam alpha beta gamma delta y_r sign : Fp}
    {out : Fp × Fp}
    (h : Short.Constraints (tableCoeff shortTable) (tableZ shortTable) z x y u ax ay
      lam alpha beta gamma delta y_r sign out) :
    Component.«ecc.mul_fixed.short».Constraints
      (shortCells z x y u ax ay ⟨lam, alpha, beta, gamma, delta⟩ y_r sign out) where
  «Short fixed-base mul (incomplete addition)» := shortRegion_shape h.rows h.range h.final
  «Short fixed-base mul (most significant word)» :=
    shortLastRegion_shape (AddWitness.holds_of_completeAdd h.add) h.last_window_check
      h.sign_check h.y_check h.negation_check
  «Short fixed-base mul (most significant word) / x_p» := Eq.refl (x 21)
  «Short fixed-base mul (most significant word) / y_p» := Eq.refl (y 21)
  «Short fixed-base mul (most significant word) / x_q» := Eq.refl (ax 21)
  «Short fixed-base mul (most significant word) / y_q» := Eq.refl (ay 21)
  «Short fixed-base mul (most significant word) / last_window» := Eq.refl (z 21)

/-- The cell of the sign of a short scalar: `-1` when it is negative, and `1`
otherwise. -/
def shortSign (neg : Bool) : Fp := if neg then -1 else 1

/-- The integer of a short scalar with the magnitude `n`. -/
def shortScalar (neg : Bool) (n : ℕ) : ℤ := if neg then -(n : ℤ) else (n : ℤ)

/-- What the cells of a call of multiplication by a short signed scalar hold, for the
base `B`, the magnitude `n`, and the sign: the first running sum is the magnitude, the
sign cell is the sign, and the result cells hold the signed multiple of the base. -/
structure ShortHolds (B : Point) (neg : Bool) (n : ℕ)
    (c : Component.«ecc.mul_fixed.short».Cells Fp) : Prop where
  magnitude :
    Cell.«Short fixed-base mul (incomplete addition)».«copy z_0 = alpha»
      c.«Short fixed-base mul (incomplete addition)» = (n : Fp)
  sign :
    Cell.«Short fixed-base mul (most significant word)».«sign»
      c.«Short fixed-base mul (most significant word)» = shortSign neg
  result :
    (Cell.«Short fixed-base mul (most significant word)».«x_r»
        c.«Short fixed-base mul (most significant word)»,
      Cell.«Short fixed-base mul (most significant word)».«y_var»
        c.«Short fixed-base mul (most significant word)») = coords (shortScalar neg n • B)

/-- A call of multiplication by a short signed scalar is satisfiable for every
magnitude below `2^64` and either sign, for a base whose window
table is `shortTable`. There is no exceptional scalar. -/
theorem shortCall_exists {B : Point} (T : IsWindowTable 21 B shortTable)
    (neg : Bool) {n : ℕ} (hn : n < 2 ^ 64) :
    ∃ c : Component.«ecc.mul_fixed.short».Cells Fp,
      Component.«ecc.mul_fixed.short».Constraints c ∧ ShortHolds B neg n c := by
  have hc : Short.Contract B (n : Fp) (shortSign neg) (coords (shortScalar neg n • B)) := by
    refine ⟨n, hn, rfl, ?_⟩
    cases neg
    · exact Or.inl ⟨rfl, rfl⟩
    · exact Or.inr ⟨rfl, rfl⟩
  obtain ⟨z, x, y, u, ax, ay, lam, alpha, beta, gamma, delta, y_r, hz, h⟩ :=
    Short.complete T (q_nsmul _) hc
  exact ⟨_, shortCells_constraints h, hz, rfl, rfl⟩

/-- The signed multiple of the base is the identity only when the multiple by the
magnitude is. -/
theorem shortScalar_smul_ne_zero {B : Point} (neg : Bool) {n : ℕ} (h : n • B ≠ 0) :
    shortScalar neg n • B ≠ 0 := by
  cases neg
  · simpa [shortScalar] using h
  · simpa [shortScalar] using h

/-- What the cells of the namespace `signed short fixed-base scalar mul` hold, for the
base `B` and the signs and magnitudes of its seven multiplications, in the order in
which the circuit makes them. -/
structure ShortNamespaceHolds (B : Point) (neg : ℕ → Bool) (n : ℕ → ℕ)
    (c : Namespace.«signed short fixed-base scalar mul».Cells Fp) : Prop where
  call₀ : ShortHolds B (neg 0) (n 0) c.«random [a]B #1»
  call₁ : ShortHolds B (neg 1) (n 1) c.«[2^64 - 1]B #1»
  call₂ : ShortHolds B (neg 2) (n 2) c.«-[2^64 - 1]B #1»
  call₃ : ShortHolds B (neg 3) (n 3) c.«mul_with_double #1»
  call₄ : ShortHolds B (neg 4) (n 4) c.«mul_with_double negative #1»
  call₅ : ShortHolds B (neg 5) (n 5) c.«mul by +zero #1»
  call₆ : ShortHolds B (neg 6) (n 6) c.«mul by -zero #1»

/-- The namespace `signed short fixed-base scalar mul` is satisfiable for every base
whose window table is `shortTable` and every seven signs and
magnitudes below `2^64` of which the first five magnitudes do not annihilate the
base. The test circuit takes a random scalar, the magnitude `2^64 - 1` and the
magnitude whose last addition is a doubling with either sign, and zero with either
sign; it witnesses the first five products as non-identity points, which excludes the
magnitudes that annihilate the base for them, and no scalar is otherwise excluded. -/
theorem short_exists {B : Point} (T : IsWindowTable 21 B shortTable)
    (neg : ℕ → Bool) {n : ℕ → ℕ} (hn : ∀ i < 7, n i < 2 ^ 64) (h0 : ∀ i < 5, n i • B ≠ 0) :
    ∃ c : Namespace.«signed short fixed-base scalar mul».Cells Fp,
      Namespace.«signed short fixed-base scalar mul».Constraints c
        ∧ ShortNamespaceHolds B neg n c := by
  obtain ⟨c₀, hc₀, hh₀⟩ := shortCall_exists T (neg 0) (hn 0 (by decide))
  obtain ⟨c₁, hc₁, hh₁⟩ := shortCall_exists T (neg 1) (hn 1 (by decide))
  obtain ⟨c₂, hc₂, hh₂⟩ := shortCall_exists T (neg 2) (hn 2 (by decide))
  obtain ⟨c₃, hc₃, hh₃⟩ := shortCall_exists T (neg 3) (hn 3 (by decide))
  obtain ⟨c₄, hc₄, hh₄⟩ := shortCall_exists T (neg 4) (hn 4 (by decide))
  obtain ⟨c₅, hc₅, hh₅⟩ := shortCall_exists T (neg 5) (hn 5 (by decide))
  obtain ⟨c₆, hc₆, hh₆⟩ := shortCall_exists T (neg 6) (hn 6 (by decide))
  have point : ∀ i < 5,
      Shape.«witness non-identity point» (pointRegion (coords (shortScalar (neg i) (n i) • B))) :=
    fun i hi => pointRegion_coords (shortScalar_smul_ne_zero (neg i) (h0 i hi))
  exact ⟨
    { «random [a]B #0» := ⟨cellRegion (n 0 : Fp), cellRegion (shortSign (neg 0))⟩
      «random [a]B #1» := c₀
      «random [a]B #2» :=
        ⟨pointRegion (coords (shortScalar (neg 0) (n 0) • B)), Region.ofColumns [] []⟩
      «[2^64 - 1]B #0» := ⟨cellRegion (n 1 : Fp), cellRegion (shortSign (neg 1))⟩
      «[2^64 - 1]B #1» := c₁
      «[2^64 - 1]B #2» :=
        ⟨pointRegion (coords (shortScalar (neg 1) (n 1) • B)), Region.ofColumns [] []⟩
      «-[2^64 - 1]B #0» := ⟨cellRegion (n 2 : Fp), cellRegion (shortSign (neg 2))⟩
      «-[2^64 - 1]B #1» := c₂
      «-[2^64 - 1]B #2» :=
        ⟨pointRegion (coords (shortScalar (neg 2) (n 2) • B)), Region.ofColumns [] []⟩
      «mul_with_double #0» := ⟨cellRegion (n 3 : Fp), cellRegion (shortSign (neg 3))⟩
      «mul_with_double #1» := c₃
      «mul_with_double #2» :=
        ⟨pointRegion (coords (shortScalar (neg 3) (n 3) • B)), Region.ofColumns [] []⟩
      «mul_with_double negative #0» := ⟨cellRegion (n 4 : Fp), cellRegion (shortSign (neg 4))⟩
      «mul_with_double negative #1» := c₄
      «mul_with_double negative #2» :=
        ⟨pointRegion (coords (shortScalar (neg 4) (n 4) • B)), Region.ofColumns [] []⟩
      «mul by +zero #0» := ⟨cellRegion (n 5 : Fp), cellRegion (shortSign (neg 5))⟩
      «mul by +zero #1» := c₅
      «mul by -zero #0» := ⟨cellRegion (n 6 : Fp), cellRegion (shortSign (neg 6))⟩
      «mul by -zero #1» := c₆ },
    { «random [a]B #0» := ⟨⟨⟩, ⟨⟩⟩
      «random [a]B #1» := hc₀
      «random [a]B #2» := ⟨point 0 (by decide), ⟨⟩⟩
      «[2^64 - 1]B #0» := ⟨⟨⟩, ⟨⟩⟩
      «[2^64 - 1]B #1» := hc₁
      «[2^64 - 1]B #2» := ⟨point 1 (by decide), ⟨⟩⟩
      «-[2^64 - 1]B #0» := ⟨⟨⟩, ⟨⟩⟩
      «-[2^64 - 1]B #1» := hc₂
      «-[2^64 - 1]B #2» := ⟨point 2 (by decide), ⟨⟩⟩
      «mul_with_double #0» := ⟨⟨⟩, ⟨⟩⟩
      «mul_with_double #1» := hc₃
      «mul_with_double #2» := ⟨point 3 (by decide), ⟨⟩⟩
      «mul_with_double negative #0» := ⟨⟨⟩, ⟨⟩⟩
      «mul_with_double negative #1» := hc₄
      «mul_with_double negative #2» := ⟨point 4 (by decide), ⟨⟩⟩
      «mul by +zero #0» := ⟨⟨⟩, ⟨⟩⟩
      «mul by +zero #1» := hc₅
      «mul by -zero #0» := ⟨⟨⟩, ⟨⟩⟩
      «mul by -zero #1» := hc₆
      «random [a]B #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₀.magnitude
      «random [a]B #1 / Short fixed-base mul (most significant word) / sign» := hh₀.sign
      «random [a]B #2 / expected point / x» := (congrArg Prod.fst hh₀.result).symm
      «random [a]B #2 / expected point / y» := (congrArg Prod.snd hh₀.result).symm
      «[2^64 - 1]B #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₁.magnitude
      «[2^64 - 1]B #1 / Short fixed-base mul (most significant word) / sign» := hh₁.sign
      «[2^64 - 1]B #2 / expected point / x» := (congrArg Prod.fst hh₁.result).symm
      «[2^64 - 1]B #2 / expected point / y» := (congrArg Prod.snd hh₁.result).symm
      «-[2^64 - 1]B #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₂.magnitude
      «-[2^64 - 1]B #1 / Short fixed-base mul (most significant word) / sign» := hh₂.sign
      «-[2^64 - 1]B #2 / expected point / x» := (congrArg Prod.fst hh₂.result).symm
      «-[2^64 - 1]B #2 / expected point / y» := (congrArg Prod.snd hh₂.result).symm
      «mul_with_double #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₃.magnitude
      «mul_with_double #1 / Short fixed-base mul (most significant word) / sign» := hh₃.sign
      «mul_with_double #2 / expected point / x» := (congrArg Prod.fst hh₃.result).symm
      «mul_with_double #2 / expected point / y» := (congrArg Prod.snd hh₃.result).symm
      «mul_with_double negative #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₄.magnitude
      «mul_with_double negative #1 / Short fixed-base mul (most significant word) / sign» :=
        hh₄.sign
      «mul_with_double negative #2 / expected point / x» := (congrArg Prod.fst hh₄.result).symm
      «mul_with_double negative #2 / expected point / y» := (congrArg Prod.snd hh₄.result).symm
      «mul by +zero #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₅.magnitude
      «mul by +zero #1 / Short fixed-base mul (most significant word) / sign» := hh₅.sign
      «mul by -zero #1 / Short fixed-base mul (incomplete addition) / copy z_0 = alpha» :=
        hh₆.magnitude
      «mul by -zero #1 / Short fixed-base mul (most significant word) / sign» := hh₆.sign },
    ⟨hh₀, hh₁, hh₂, hh₃, hh₄, hh₅, hh₆⟩⟩

end Halo2.CI.EccChip
