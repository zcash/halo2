module

public import Mathlib.GroupTheory.OrderOfElement
public import Halo2.Gadgets.Ecc.Spec

/-!
# The Pallas curve in the coordinates that a circuit holds a point in

What every statement and proof about the ECC chip uses of the curve, in either
direction: the curve equation, the representation of a point by two cells, the
group law in those cells, the incomplete addition of the specification, and the
multiples of a point of the group's order. Nothing here depends on a circuit or states a gate.

A circuit holds a point as two cells, with the identity as `(0, 0)`, which is
`coords`, and is how CompElliptic represents a point. No point of the curve has
`x = 0`, since `5` is not a square in the base field. No point has `y = 0` either,
since `-5` is not a cube, so no point other than the identity is its own negation.

The lemmas that derive the group law from a gate are in `Halo2/Gadgets/Ecc/Sound.lean`,
and those that say the group law satisfies a gate in
`Halo2/Gadgets/Ecc/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta CompElliptic.Curves.Pasta CompElliptic.CurveForms

/-! ## The base field and the curve equation -/

theorem two_ne_zero : (2 : Fp) ≠ 0 := by
  have h : ((2 : ℕ) : Fp) ≠ 0 := by
    rw [Ne, ZMod.natCast_eq_zero_iff]
    exact fun h => absurd (Nat.le_of_dvd (by norm_num) h) (by norm_num [p])
  exact_mod_cast h

theorem three_ne_zero : (3 : Fp) ≠ 0 := by
  have h : ((3 : ℕ) : Fp) ≠ 0 := by
    rw [Ne, ZMod.natCast_eq_zero_iff]
    exact fun h => absurd (Nat.le_of_dvd (by norm_num) h) (by norm_num [p])
  exact_mod_cast h

theorem five_ne_zero : (5 : Fp) ≠ 0 := by
  have h : ((5 : ℕ) : Fp) ≠ 0 := by
    rw [Ne, ZMod.natCast_eq_zero_iff]
    exact fun h => absurd (Nat.le_of_dvd (by norm_num) h) (by norm_num [p])
  exact_mod_cast h

/-- `5` is not a square in the base field. -/
theorem not_isSquare_five : ¬IsSquare (5 : Fp) := Pallas.five_not_isSquare

/-- `OnCurve` is the curve equation of CompElliptic. -/
theorem onCurve_iff (xy : Fp × Fp) :
    ShortWeierstrass.OnCurve curve.A curve.B xy ↔ OnCurve xy := by
  change xy.2 ^ 2 = xy.1 ^ 3 + (0 : Fp) * xy.1 + 5 ↔ xy.2 ^ 2 = xy.1 ^ 3 + 5
  rw [zero_mul, add_zero]

/-- No point of the curve has `x = 0`. -/
theorem x_ne_zero_of_onCurve {x y : Fp} (h : OnCurve (x, y)) : x ≠ 0 := by
  rintro rfl
  exact Pallas.no_onCurve_x_zero y ((onCurve_iff _).mpr h)

/-- No point of the curve has `y = 0`. -/
theorem y_ne_zero_of_onCurve {x y : Fp} (h : OnCurve (x, y)) : y ≠ 0 := by
  rintro rfl
  exact Pallas.no_onCurve_y_zero x ((onCurve_iff _).mpr h)

/-- `(0, 0)` is not on the curve. -/
theorem not_onCurve_zero : ¬OnCurve ((0, 0) : Fp × Fp) :=
  fun h => x_ne_zero_of_onCurve h rfl

/-! ## The representation of a point by two cells -/

@[simp]
theorem coords_zero : coords (0 : Point) = (0, 0) := rfl

/-- The coordinates of a point other than the identity are on the curve. -/
theorem onCurve_coords {P : Point} (h : P ≠ 0) : OnCurve (coords P) :=
  (onCurve_iff _).mp (ShortWeierstrass.SWPoint.onCurve_of_ne_zero h)

/-- Only the identity is held as `(0, 0)`. -/
theorem coords_eq_zero_iff {P : Point} : coords P = (0, 0) ↔ P = 0 := by
  refine ⟨fun h => ?_, fun h => h ▸ rfl⟩
  by_contra hP
  exact not_onCurve_zero (h ▸ onCurve_coords hP)

/-- The `x`-coordinate of a point is zero only for the identity. -/
theorem coords_fst_eq_zero_iff {P : Point} : (coords P).1 = 0 ↔ P = 0 := by
  refine ⟨fun h => ?_, fun h => h ▸ rfl⟩
  by_contra hP
  exact x_ne_zero_of_onCurve (onCurve_coords hP) h

/-- The `y`-coordinate of a point is zero only for the identity. -/
theorem coords_snd_eq_zero_iff {P : Point} : (coords P).2 = 0 ↔ P = 0 := by
  refine ⟨fun h => ?_, fun h => h ▸ rfl⟩
  by_contra hP
  exact y_ne_zero_of_onCurve (onCurve_coords hP) h

/-- A point is determined by its two cells. -/
theorem coords_injective : Function.Injective coords :=
  fun _ _ h => ShortWeierstrass.SWPoint.ext_pair h

/-- Coordinates on the curve are those of exactly one point, which is not the identity. -/
theorem exists_point_of_onCurve {xy : Fp × Fp} (h : OnCurve xy) :
    ∃ P : Point, P ≠ 0 ∧ coords P = xy := by
  refine ⟨⟨xy.1, xy.2, Or.inl ((onCurve_iff _).mpr h)⟩, fun e => ?_, rfl⟩
  have e' : xy = (0, 0) := congrArg coords e
  exact not_onCurve_zero (e' ▸ h)

/-- Cells that hold the identity or coordinates on the curve hold a point. -/
theorem exists_point_of_onCurve_or_zero {xy : Fp × Fp} (h : OnCurve xy ∨ xy = (0, 0)) :
    ∃ P : Point, coords P = xy := by
  rcases h with h | rfl
  · obtain ⟨P, -, hP⟩ := exists_point_of_onCurve h
    exact ⟨P, hP⟩
  · exact ⟨0, rfl⟩

/-- Negation keeps `x` and negates `y`, also for the identity. -/
theorem coords_neg (P : Point) : coords (-P) = ((coords P).1, -(coords P).2) := rfl

/-- Two points with the same `x`-coordinate are equal or opposite. -/
theorem eq_or_eq_neg_of_coords_fst_eq {P Q : Point} (h : (coords P).1 = (coords Q).1) :
    P = Q ∨ P = -Q := by
  by_cases hP : P = 0
  · subst hP
    exact Or.inl (coords_fst_eq_zero_iff.mp h.symm).symm
  · by_cases hQ : Q = 0
    · subst hQ
      exact Or.inl (coords_fst_eq_zero_iff.mp h)
    · exact ShortWeierstrass.SWPoint.eq_pm_of_x_eq hP hQ h

/-- No point other than the identity is its own negation. -/
theorem ne_neg_self {P : Point} (hP : P ≠ 0) : P ≠ -P := by
  intro h
  have e := congrArg (fun R => (coords R).2) h
  simp only [coords_neg] at e
  have h2 : (2 : Fp) * (coords P).2 = 0 := by linear_combination e
  rcases mul_eq_zero.mp h2 with h2 | h2
  · exact two_ne_zero h2
  · exact hP (coords_snd_eq_zero_iff.mp h2)

/-! ## The group law in the cells of two points -/

/-- The point of the curve that a line of slope `l` through `p` and `q` meets it in
again, negated: the sum of `p` and `q`. -/
def lineSum (l : Fp) (p q : Fp × Fp) : Fp × Fp :=
  (l ^ 2 - p.1 - q.1, l * (p.1 - (l ^ 2 - p.1 - q.1)) - p.2)

/-- The cells of a sum are the addition of CompElliptic on the cells of its
arguments. -/
theorem coords_add (P Q : Point) :
    coords (P + Q) = ShortWeierstrass.add 0 (coords P) (coords Q) := rfl

/-- The chord: the sum of two points other than the identity with different
`x`-coordinates is on the line through them. -/
theorem coords_add_chord {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0)
    (hx : (coords P).1 ≠ (coords Q).1) :
    coords (P + Q) = lineSum (((coords Q).2 - (coords P).2) / ((coords Q).1 - (coords P).1))
      (coords P) (coords Q) := by
  rw [coords_add]
  unfold ShortWeierstrass.add
  rw [ite_eq_right (mt coords_eq_zero_iff.mp hP), ite_eq_right (mt coords_eq_zero_iff.mp hQ),
    ite_eq_right hx]
  rfl

/-- The tangent: the double of a point other than the identity is on the tangent at
it. -/
theorem coords_add_tangent {P : Point} (hP : P ≠ 0) :
    coords (P + P) = lineSum (3 * (coords P).1 ^ 2 / (2 * (coords P).2)) (coords P) (coords P) := by
  have hy : (coords P).2 + (coords P).2 ≠ 0 := by
    intro e
    have h2 : (2 : Fp) * (coords P).2 = 0 := by linear_combination e
    rcases mul_eq_zero.mp h2 with h2 | h2
    · exact two_ne_zero h2
    · exact hP (coords_snd_eq_zero_iff.mp h2)
  rw [coords_add]
  unfold ShortWeierstrass.add
  have h0 := mt coords_eq_zero_iff.mp hP
  rw [ite_eq_right h0, ite_eq_right h0, ite_eq_left rfl, ite_eq_right hy, add_zero]
  rfl

/-! ## The incomplete addition of the specification -/

/-- An incomplete addition that is a point is the sum of its arguments. -/
theorem incompleteAdd_eq_some {P Q R : Point} (h : incompleteAdd (some P) (some Q) = some R) :
    R = P + Q := by
  by_cases c : P = 0 ∨ Q = 0 ∨ P = Q ∨ P = -Q
  · rw [show incompleteAdd (some P) (some Q) = none from ite_eq_left c] at h
    cases h
  · rw [show incompleteAdd (some P) (some Q) = some (P + Q) from ite_eq_right c] at h
    exact (Option.some.inj h).symm

/-- An incomplete addition that is a point is not the identity. -/
theorem incompleteAdd_ne_zero {P Q R : Point} (h : incompleteAdd (some P) (some Q) = some R) :
    R ≠ 0 := by
  by_cases c : P = 0 ∨ Q = 0 ∨ P = Q ∨ P = -Q
  · rw [show incompleteAdd (some P) (some Q) = none from ite_eq_left c] at h
    cases h
  · obtain rfl := incompleteAdd_eq_some h
    exact fun e => c (Or.inr (Or.inr (Or.inr (eq_neg_of_add_eq_zero_left e))))

/-! ## Multiples of a point of the group's order -/

/-- A point other than the identity that the group order annihilates has that
order. -/
theorem addOrderOf_eq_q {B : Point} (hB : B ≠ 0) (order : q • B = 0) : addOrderOf B = q :=
  addOrderOf_eq_prime order hB

/-- A multiple of a point of the group's order is the identity exactly when the
order divides the scalar. -/
theorem zsmul_eq_zero_iff_dvd {B : Point} (hB : B ≠ 0) (order : q • B = 0) {s : ℤ} :
    s • B = 0 ↔ ((q : ℕ) : ℤ) ∣ s := by
  rw [← addOrderOf_eq_q hB order]
  exact addOrderOf_dvd_iff_zsmul_eq_zero.symm

end Halo2.Gadgets.Ecc
