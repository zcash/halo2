module

public import Halo2.CI.EccChip.RangeCheck
public import Halo2.Proofs.Assigning
public import Halo2.Gadgets.Ecc.WitnessPoint
public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.AddIncomplete
import Mathlib.Tactic.LinearCombination

/-!
# The `EccChip` fixture is satisfiable: points and additions

The regions of the fixture that hold a point, add two points, or negate one, and the
namespaces of the circuit that are made of them alone.

`pointRegion` is a region of `witness_point` or `witness_point_non_id`, `addRegion`
one of `add`, `addIncompleteRegion` one of `add_incomplete`, and `signedRegion` one of
`mul_sign`. Each has a lemma that proves its shape from the constraints of the
gadget, over cells that are variables.

`completeAdditionCells`, `incompleteAdditionCells`, and `signScalarCells` are the
cells of the namespaces `complete addition`, `incomplete addition`, and
`variable-base sign-scalar mul` for honest inputs, and the theorems after each prove
the constraints of the namespace. A result that a later region reads, or that the
circuit constrains equal to a point, is held as the cells of that point, so that
every equality between regions is `rfl`.

The module also has what every lookup of the fixture needs: the table holds every
10-bit word, and the lookup argument in running-sum mode and where it is disabled.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Utilities

/-! ## The lookup table -/

/-- The lookup table of the fixture holds every 10-bit word. -/
theorem lookup_table_idx_fullRangeTable : FullRangeTable 10 (Table.«table_idx» : List Fp) := by
  rw [lookup_table_idx_eq]
  exact rangeTable_fullRangeTable 10

/-- In running-sum mode (both selectors enabled), the lookup holds when the word
`z_i - 2^10 * z_{i+1}` is in the table. -/
theorem Lookup.lookup0.of_running {r : Region Fp} {o : ℤ}
    (h : r.advice 9 o - r.advice 9 (o + 1) * ((2 ^ 10 : ℕ) : Fp) ∈ (Table.«table_idx» : List Fp)) :
    Lookup.lookup0 r o (enabled [0, 1]) := by
  have e : r.advice 9 o - r.advice 9 (o + 1) * ((2 ^ 10 : ℕ) : Fp) =
      enabled [0, 1] 0 * (enabled [0, 1] 1 * (r.advice 9 o - r.advice 9 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled [0, 1] 1) * r.advice 9 o) := by
    simp [enabled]
  rw [e] at h
  exact lookup_of_mem h

/-- Lookup 0 holds of the rows where none of its selectors is enabled: zero is in the
table. -/
theorem Lookup.lookup0.disabled_holds : Lookup.lookup0.disabled (F := Fp) :=
  lookup_of_mem (lookup_table_idx_fullRangeTable _ (Below.natCast (by decide)))

/-- The region of a lookup range check: the running sum `zs` in advice column 9. -/
def runningSumRegion (zs : ℕ → Fp) : Region Fp :=
  Region.ofColumns
    [Column.zero, Column.zero, Column.zero, Column.zero, Column.zero, Column.zero, Column.zero,
      Column.zero, Column.zero, Column.rows zs] []

/-! ## Constraints of the library as gates of the fixture -/

/-- The gate of the library over the operands and the witnessed cells of an offset
and the result cells of the next is the gate `complete addition` at that offset. -/
theorem gate_of_add {r : Region Fp} {o : ℤ}
    (g : Add.Constraints (r.advice 0 o, r.advice 1 o) (r.advice 2 o, r.advice 3 o)
      (r.advice 2 (o + 1), r.advice 3 (o + 1)) (r.advice 4 o) (r.advice 5 o) (r.advice 6 o)
      (r.advice 7 o) (r.advice 8 o)) :
    Gate.«complete addition» r o :=
  ⟨g.c1, g.c2, g.c3a, g.c3b, g.c3c, g.c3d, g.c4a, g.c4b, g.c5a, g.c5b, g.c6a, g.c6b⟩

/-- The gate of the library over the operands of an offset and the result cells of
the next is the gate `incomplete addition` at that offset. -/
theorem gate_of_addIncomplete {r : Region Fp} {o : ℤ}
    (g : AddIncomplete.Constraints (r.advice 0 o, r.advice 1 o) (r.advice 2 o, r.advice 3 o)
      (r.advice 2 (o + 1), r.advice 3 (o + 1))) :
    Gate.«incomplete addition» r o :=
  ⟨g.x_r, g.y_r⟩

/-! ## Regions -/

/-- A region that witnesses a point: its coordinates in advice columns 0 and 1. -/
def pointRegion (p : Fp × Fp) : Region Fp :=
  Region.ofColumns [Column.cells [p.1], Column.cells [p.2]] []

/-- Cells that satisfy the gate of `witness_point_non_id` make a region of the shape
`witness non-identity point`. -/
theorem pointRegion_nonId {p : Fp × Fp} (h : WitnessPointNonId.Constraints p) :
    Shape.«witness non-identity point» (pointRegion p) :=
  ⟨⟨h.on_curve⟩⟩

/-- Cells that satisfy the gate of `witness_point` make a region of the shape
`witness point`. -/
theorem pointRegion_point {p : Fp × Fp} (h : WitnessPoint.Constraints p) :
    Shape.«witness point» (pointRegion p) :=
  ⟨⟨h.x_zero_or_on_curve, h.y_zero_or_on_curve⟩⟩

/-- The cells of a point other than the identity make a region of the shape
`witness non-identity point`. -/
theorem pointRegion_coords {P : Point} (hP : P ≠ 0) :
    Shape.«witness non-identity point» (pointRegion (coords P)) :=
  pointRegion_nonId (WitnessPointNonId.complete ⟨P, hP, rfl⟩)

/-- A region that holds one cell, in advice column 0: the region of `load_private`
into the first advice column. -/
def cellRegion (x : Fp) : Region Fp := Region.ofColumns [Column.cells [x]] []

/-- A region of `add`: the operands `p` and `q` and the witnessed slope and inverses
in row 0, and the result `r` in row 1. -/
def addRegion (p q r : Fp × Fp) (lam alpha beta gamma delta : Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [p.1], Column.cells [p.2], Column.cells [q.1, r.1], Column.cells [q.2, r.2],
      Column.cells [lam], Column.cells [alpha], Column.cells [beta], Column.cells [gamma],
      Column.cells [delta]] []

/-- Cells that satisfy the gate of `add` make a region of the shape
`complete point addition`. -/
theorem addRegion_shape {p q r : Fp × Fp} {lam alpha beta gamma delta : Fp}
    (h : Add.Constraints p q r lam alpha beta gamma delta) :
    Shape.«complete point addition» (addRegion p q r lam alpha beta gamma delta) :=
  ⟨gate_of_add h⟩

/-- The region of `add` for two points, with the slope and the inverses that the chip
assigns, whose result cells hold `r`. -/
def addPointsRegion (P Q : Point) (r : Fp × Fp) : Region Fp :=
  addRegion (coords P) (coords Q) r (Add.lambda (coords P) (coords Q))
    (Add.alpha (coords P) (coords Q)) (Add.beta (coords P)) (Add.gamma (coords Q))
    (Add.delta (coords P) (coords Q))

/-- The region of `add` for two points whose sum is `R` has the shape
`complete point addition`. The result is stated as the cells of `R`, so that a region
that reads it finds those cells. -/
theorem addPointsRegion_shape {P Q R : Point} (h : P + Q = R) :
    Shape.«complete point addition» (addPointsRegion P Q (coords R)) := by
  subst h
  exact addRegion_shape (Add.assignment_constraints P Q)

/-- A region of `add_incomplete`: the operands `p` and `q` in row 0, and the result
`r` in row 1. -/
def addIncompleteRegion (p q r : Fp × Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [p.1], Column.cells [p.2], Column.cells [q.1, r.1], Column.cells [q.2, r.2]] []

/-- Cells that satisfy the gate of `add_incomplete` make a region of the shape
`incomplete point addition`. -/
theorem addIncompleteRegion_shape {p q r : Fp × Fp} (h : AddIncomplete.Constraints p q r) :
    Shape.«incomplete point addition» (addIncompleteRegion p q r) :=
  ⟨gate_of_addIncomplete h⟩

/-- A region of `mul_sign`: the sign in advice column 4, the `y`-coordinate of the
point in column 3, that of the result in column 1, and zero in the cell `u=0`. -/
def signedRegion (sign y signed : Fp) : Region Fp :=
  Region.ofColumns
    [Column.zero, Column.cells [signed], Column.zero, Column.cells [y], Column.cells [sign],
      Column.cells [0]] []

/-- A sign that is `1` or `-1`, with the `y`-coordinate `sign * signed`, makes a region
of the shape `Signed point`: the gate `Short fixed-base mul gate` of `mul_sign`. -/
theorem signedRegion_shape {sign y signed : Fp} (hs : sign * sign = 1)
    (hy : sign * signed = y) : Shape.«Signed point» (signedRegion sign y signed) := by
  have e : signed = sign * y := by linear_combination (-signed) * hs + sign * hy
  refine ⟨Nat.cast_zero.symm, ⟨isBool_of_mul (zero_mul _), ?_, ?_, ?_⟩⟩
  · exact sub_eq_zero.mpr hs
  · show (signed - y) * (signed + y) = 0
    rw [e]
    linear_combination (y * y) * hs
  · exact sub_eq_zero.mpr hy

/-! ## The namespace `complete addition` -/

/-- The cells of the namespace `complete addition` for the points `P` and `Q` of the
circuit and four further points `E₀, …, E₃`, which the test circuit takes to be the
images of `P` and `-P` under the endomorphism and its square. The sum `P + (-P)`,
which the later regions read as the identity, is held as the cells of the identity,
and each sum that is constrained equal to a point as the cells of that point. -/
def completeAdditionCells (P Q : Point) (E : ℕ → Point) :
    Namespace.«complete addition».Cells Fp where
  «P + (-P)» := addPointsRegion P (-P) (coords 0)
  «𝒪 + 𝒪» := addPointsRegion 0 0 (coords 0)
  «𝒪 + 𝒪 = 𝒪» := Region.ofColumns [] []
  «P + Q» := addPointsRegion P Q (coords (P + Q))
  «witnessed P + Q» := pointRegion (coords (P + Q))
  «constrain P + Q» := Region.ofColumns [] []
  «P + P» := addPointsRegion P P (coords (P + P))
  «witnessed P + P» := pointRegion (coords (P + P))
  «constrain P + P» := Region.ofColumns [] []
  «P + 𝒪» := addPointsRegion P 0 (coords P)
  «P + 𝒪 = P» := Region.ofColumns [] []
  «𝒪 + P» := addPointsRegion 0 P (coords P)
  «𝒪 + P = P» := Region.ofColumns [] []
  «endo(P)» := pointRegion (coords (E 0))
  «P + endo(P)» := addPointsRegion P (E 0) (coords (P + E 0))
  «endo(-P)» := pointRegion (coords (E 1))
  «P + endo(-P)» := addPointsRegion P (E 1) (coords (P + E 1))
  «endo^2(P)» := pointRegion (coords (E 2))
  «P + endo^2(P)» := addPointsRegion P (E 2) (coords (P + E 2))
  «endo^2(-P)» := pointRegion (coords (E 3))
  «P + endo^2(-P)» := addPointsRegion P (E 3) (coords (P + E 3))

/-- The namespace `complete addition` is satisfied for every `P` and `Q` whose sum and
whose double are not the identity, which the circuit witnesses as non-identity points,
and every four points other than the identity. No addition has an exceptional case. -/
theorem completeAddition_constraints {P Q : Point} {E : ℕ → Point} (hPQ : P + Q ≠ 0)
    (hPP : P + P ≠ 0) (hE : ∀ i < 4, E i ≠ 0) :
    Namespace.«complete addition».Constraints (completeAdditionCells P Q E) where
  «P + (-P)» := addPointsRegion_shape (add_neg_cancel P)
  «𝒪 + 𝒪» := addPointsRegion_shape (add_zero 0)
  «𝒪 + 𝒪 = 𝒪» := ⟨⟩
  «P + Q» := addPointsRegion_shape rfl
  «witnessed P + Q» := pointRegion_coords hPQ
  «constrain P + Q» := ⟨⟩
  «P + P» := addPointsRegion_shape rfl
  «witnessed P + P» := pointRegion_coords hPP
  «constrain P + P» := ⟨⟩
  «P + 𝒪» := addPointsRegion_shape (add_zero P)
  «P + 𝒪 = P» := ⟨⟩
  «𝒪 + P» := addPointsRegion_shape (zero_add P)
  «𝒪 + P = P» := ⟨⟩
  «endo(P)» := pointRegion_coords (hE 0 (by decide))
  «P + endo(P)» := addPointsRegion_shape rfl
  «endo(-P)» := pointRegion_coords (hE 1 (by decide))
  «P + endo(-P)» := addPointsRegion_shape rfl
  «endo^2(P)» := pointRegion_coords (hE 2 (by decide))
  «P + endo^2(P)» := addPointsRegion_shape rfl
  «endo^2(-P)» := pointRegion_coords (hE 3 (by decide))
  «P + endo^2(-P)» := addPointsRegion_shape rfl
  «𝒪 + 𝒪 / x_p» := rfl
  «𝒪 + 𝒪 / y_p» := rfl
  «𝒪 + 𝒪 / x_q» := rfl
  «𝒪 + 𝒪 / y_q» := rfl
  -- The two sides name the same cell of two regions. Stating the value keeps the kernel
  -- from comparing the regions, whose slopes of the identity it would evaluate.
  «𝒪 + 𝒪 / x_r» := Eq.refl (coords (0 : Point)).1
  «𝒪 + 𝒪 / y_r» := Eq.refl (coords (0 : Point)).2
  «witnessed P + Q / x» := rfl
  «witnessed P + Q / y» := rfl
  «witnessed P + P / x» := rfl
  «witnessed P + P / y» := rfl
  «P + 𝒪 / x_q» := rfl
  «P + 𝒪 / y_q» := rfl
  «𝒪 + P / x_p» := rfl
  «𝒪 + P / y_p» := rfl
  «P + endo(P) / x_q» := rfl
  «P + endo(P) / y_q» := rfl
  «P + endo(-P) / x_q» := rfl
  «P + endo(-P) / y_q» := rfl
  «P + endo^2(P) / x_q» := rfl
  «P + endo^2(P) / y_q» := rfl
  «P + endo^2(-P) / x_q» := rfl
  «P + endo^2(-P) / y_q» := rfl

/-! ## The namespace `incomplete addition` -/

/-- The cells of the namespace `incomplete addition` for the points `P` and `Q` of the
circuit. -/
def incompleteAdditionCells (P Q : Point) : Namespace.«incomplete addition».Cells Fp where
  «P + Q» := addIncompleteRegion (coords P) (coords Q) (coords (P + Q))
  «witnessed P + Q» := pointRegion (coords (P + Q))
  «constrain P + Q» := Region.ofColumns [] []

/-- The namespace `incomplete addition` is satisfied for points other than the
identity that are neither equal nor opposite: the inputs on which `add_incomplete` is
defined. Their sum is then not the identity. -/
theorem incompleteAddition_constraints {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0) (hne : P ≠ Q)
    (hneg : P ≠ -Q) :
    Namespace.«incomplete addition».Constraints (incompleteAdditionCells P Q) where
  «P + Q» := addIncompleteRegion_shape (AddIncomplete.complete hP hQ hne hneg)
  «witnessed P + Q» := pointRegion_coords fun h => hneg (eq_neg_of_add_eq_zero_left h)
  «constrain P + Q» := ⟨⟩
  «witnessed P + Q / x» := rfl
  «witnessed P + Q / y» := rfl

/-! ## The namespace `variable-base sign-scalar mul` -/

/-- The cells of the namespace `variable-base sign-scalar mul` for a point `P`: the
regions witness `P`, `-P`, and the identity, load the signs `1` and `-1`, and
multiply `P` and the identity by each sign. The region `-P` holds the cells of `-P`
as the `x`-coordinate of `P` and the negation of its `y`-coordinate. -/
def signScalarCells (P : Point) : Namespace.«variable-base sign-scalar mul».Cells Fp where
  «P» := pointRegion (coords P)
  «-P» := pointRegion ((coords P).1, -(coords P).2)
  «identity» := pointRegion (0, 0)
  «positive sign» := cellRegion 1
  «negative sign» := Region.ofColumns [Column.zero, Column.cells [-1]] []
  «[1] P #0» := signedRegion 1 (coords P).2 (coords P).2
  «constrain [1] P #0» := Region.ofColumns [] []
  «[1] P #1» := signedRegion (-1) (coords P).2 (-(coords P).2)
  «constrain [1] P #1» := Region.ofColumns [] []
  «[1] O» := signedRegion 1 0 0
  «constrain [1] 0 #0» := Region.ofColumns [] []
  «[-1] O» := signedRegion (-1) 0 0
  «constrain [1] 0 #1» := Region.ofColumns [] []

/-- The namespace `variable-base sign-scalar mul` is satisfied for every point, the
identity included. -/
theorem signScalar_constraints (P : Point) :
    Namespace.«variable-base sign-scalar mul».Constraints (signScalarCells P) where
  «P» := pointRegion_point (WitnessPoint.complete ⟨P, rfl⟩)
  «-P» := pointRegion_point (WitnessPoint.complete ⟨-P, (coords_neg P).symm⟩)
  «identity» := pointRegion_point (WitnessPoint.complete ⟨0, rfl⟩)
  «positive sign» := ⟨⟩
  «negative sign» := ⟨⟩
  «[1] P #0» := signedRegion_shape (one_mul 1) (one_mul _)
  «constrain [1] P #0» := ⟨⟩
  «[1] P #1» := signedRegion_shape (by ring) (by ring)
  «constrain [1] P #1» := ⟨⟩
  «[1] O» := signedRegion_shape (one_mul 1) (one_mul _)
  «constrain [1] 0 #0» := ⟨⟩
  «[-1] O» := signedRegion_shape (by ring) (by ring)
  «constrain [1] 0 #1» := ⟨⟩
  «[1] P #0 / sign» := rfl
  «[1] P #0 / unsigned y» := rfl
  «[1] P #0 / signed y» := rfl
  «[1] P #1 / sign» := rfl
  «[1] P #1 / unsigned y» := rfl
  «-P / x» := rfl
  «[1] P #1 / signed y» := rfl
  «[1] O / sign» := rfl
  «[1] O / unsigned y» := rfl
  «[1] O / signed y» := rfl
  «[-1] O / sign» := rfl
  «[-1] O / unsigned y» := rfl
  «[-1] O / signed y» := rfl

end Halo2.CI.EccChip
