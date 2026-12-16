module

public import Halo2.Gadgets.Ecc.Basic

/-!
# The elliptic-curve gates compute the group law

The gates of the halo2 ECC chip that witness a point and that add two points, as
statements about field elements: each theorem takes a gate's polynomial constraints
as hypotheses over variables, and concludes with the group law of the Pallas curve.
Nothing here depends on a circuit; a transcription instantiates the variables with
its cells.

These are the lemmas of the proofs of `sound` of `Halo2.Gadgets.Ecc.WitnessPoint`,
`Halo2.Gadgets.Ecc.AddIncomplete`, and `Halo2.Gadgets.Ecc.Add`, and of the
instructions that use those gates. The file starts with what those proofs use of
the curve alone: that `5` is not a square in the base field, and that cells on the
curve hold exactly one point. The converses, for the proofs of `complete`, are in
`Halo2/Gadgets/Ecc/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta CompElliptic.Curves.Pasta CompElliptic.CurveForms

/-! ## The curve equation -/

/-- `5` is not a square in the base field. -/
theorem not_isSquare_five : ¬IsSquare (5 : Fp) := Pallas.five_not_isSquare

/-! ## A point from its cells -/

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

/-! ## Witnessing a point -/

/-- The gate `witness point`: the cells hold the identity or coordinates on the curve. -/
theorem witnessPoint_sound {x y : Fp}
    (hx : x * (y * y - x * x * x - 5) = 0)
    (hy : y * (y * y - x * x * x - 5) = 0) :
    OnCurve (x, y) ∨ (x, y) = (0, 0) := by
  by_cases h : y * y - x * x * x - 5 = 0
  · left
    simp only [OnCurve]
    linear_combination h
  · right
    rw [(mul_eq_zero.mp hx).resolve_right h, (mul_eq_zero.mp hy).resolve_right h]

/-- The gate `witness point`: the cells hold a point. -/
theorem witnessPoint_exists {x y : Fp}
    (hx : x * (y * y - x * x * x - 5) = 0)
    (hy : y * (y * y - x * x * x - 5) = 0) :
    ∃ P : Point, coords P = (x, y) :=
  exists_point_of_onCurve_or_zero (witnessPoint_sound hx hy)

/-- The gate `witness non-identity point`: the cells hold coordinates on the curve. -/
theorem witnessNonIdentityPoint_sound {x y : Fp}
    (h : y * y - x * x * x - 5 = 0) : OnCurve (x, y) := by
  simp only [OnCurve]
  linear_combination h

/-- The gate `witness non-identity point`: the cells hold a point other than the identity. -/
theorem witnessNonIdentityPoint_exists {x y : Fp}
    (h : y * y - x * x * x - 5 = 0) : ∃ P : Point, P ≠ 0 ∧ coords P = (x, y) :=
  exists_point_of_onCurve (witnessNonIdentityPoint_sound h)

/-! ## Incomplete addition -/

/-- The gate `incomplete addition` on cells that hold two points other than the
identity with different `x`-coordinates: the output cells hold their sum, which is
not the identity. -/
theorem incompleteAdd_sound {x_p y_p x_q y_q x_r y_r : Fp}
    (hxr : (x_r + x_q + x_p) * (x_p - x_q) * (x_p - x_q) - (y_p - y_q) * (y_p - y_q) = 0)
    (hyr : (y_r + y_q) * (x_p - x_q) - (y_p - y_q) * (x_q - x_r) = 0)
    {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0)
    (hp : (x_p, y_p) = coords P) (hq : (x_q, y_q) = coords Q) (hne : x_p ≠ x_q) :
    (x_r, y_r) = coords (P + Q) ∧ P + Q ≠ 0 := by
  have hx' : (coords P).1 ≠ (coords Q).1 := by
    rw [← hp, ← hq]
    exact hne
  have hd : x_p - x_q ≠ 0 := sub_ne_zero.mpr hne
  refine ⟨?_, fun e => hx' ?_⟩
  · rw [coords_add_chord hP hQ hx', ← hp, ← hq]
    dsimp only [lineSum]
    generalize hl : (y_q - y_p) / (x_q - x_p) = l
    rw [div_eq_iff (sub_ne_zero.mpr (Ne.symm hne))] at hl
    have hx : x_r = l ^ 2 - x_p - x_q := by
      apply mul_left_cancel₀ (mul_ne_zero hd hd)
      linear_combination hxr - (l * (x_p - x_q) + (y_p - y_q)) * hl
    have hy : y_r = l * (x_q - x_r) - y_q := by
      apply mul_left_cancel₀ hd
      linear_combination hyr - (x_q - x_r) * hl
    refine Prod.ext hx ?_
    linear_combination hy - l * hx - hl
  · rw [eq_neg_of_add_eq_zero_left e]
    rfl

/-- The gate `incomplete addition` on cells with the same `x`-coordinate forces the
same `y`-coordinate. With `incompleteAdd_of_eq`, that is all it says in this case. -/
theorem incompleteAdd_y_eq_of_x_eq {x_p y_p x_q y_q x_r : Fp}
    (hxr : (x_r + x_q + x_p) * (x_p - x_q) * (x_p - x_q) - (y_p - y_q) * (y_p - y_q) = 0)
    (heq : x_p = x_q) : y_p = y_q := by
  subst heq
  have h : (y_p - y_q) * (y_p - y_q) = 0 := by linear_combination -hxr
  exact sub_eq_zero.mp (mul_self_eq_zero.mp h)

/-- The gate `incomplete addition` on cells that hold points: the two inputs differ in
`x`, or they are the same point. So an input pair that is neither equal nor opposite
is excluded by nothing but the precondition of `incompleteAdd_sound`, and opposite
points other than the identity are rejected. -/
theorem incompleteAdd_x_ne_or_eq {x_p y_p x_q y_q x_r : Fp}
    (hxr : (x_r + x_q + x_p) * (x_p - x_q) * (x_p - x_q) - (y_p - y_q) * (y_p - y_q) = 0)
    {P Q : Point} (hp : (x_p, y_p) = coords P) (hq : (x_q, y_q) = coords Q) :
    x_p ≠ x_q ∨ P = Q := by
  by_cases heq : x_p = x_q
  · right
    apply coords_injective
    rw [← hp, ← hq, heq, incompleteAdd_y_eq_of_x_eq hxr heq]
  · exact Or.inl heq

/-- The gate `incomplete addition` does not constrain its output when the two inputs
are the same pair of cells: every output satisfies it. -/
theorem incompleteAdd_of_eq (x y x_r y_r : Fp) :
    (x_r + x + x) * (x - x) * (x - x) - (y - y) * (y - y) = 0 ∧
      (y_r + y) * (x - x) - (y - y) * (x - x_r) = 0 := by
  constructor <;> ring

/-! ## Complete addition -/

/-- The gate `complete addition` on cells that hold two points: the output cells hold
their sum. This covers either or both being the identity, doubling, opposite points,
and the generic case. -/
theorem completeAdd_sound {x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r : Fp}
    (h1 : (x_q - x_p) * ((x_q - x_p) * lam - (y_q - y_p)) = 0)
    (h2 : (1 - (x_q - x_p) * alpha) * (2 * y_p * lam - 3 * (x_p * x_p)) = 0)
    (h3a : x_p * x_q * (x_q - x_p) * (lam * lam - x_p - x_q - x_r) = 0)
    (h3b : x_p * x_q * (x_q - x_p) * (lam * (x_p - x_r) - y_p - y_r) = 0)
    (h3c : x_p * x_q * (y_q + y_p) * (lam * lam - x_p - x_q - x_r) = 0)
    (h3d : x_p * x_q * (y_q + y_p) * (lam * (x_p - x_r) - y_p - y_r) = 0)
    (h4a : (1 - x_p * beta) * (x_r - x_q) = 0)
    (h4b : (1 - x_p * beta) * (y_r - y_q) = 0)
    (h5a : (1 - x_q * gamma) * (x_r - x_p) = 0)
    (h5b : (1 - x_q * gamma) * (y_r - y_p) = 0)
    (h6a : (1 - (x_q - x_p) * alpha - (y_q + y_p) * delta) * x_r = 0)
    (h6b : (1 - (x_q - x_p) * alpha - (y_q + y_p) * delta) * y_r = 0)
    {P Q : Point} (hp : (x_p, y_p) = coords P) (hq : (x_q, y_q) = coords Q) :
    (x_r, y_r) = coords (P + Q) := by
  by_cases hP : P = 0
  · subst hP
    rw [coords_zero] at hp
    obtain ⟨rfl, rfl⟩ := Prod.mk.inj hp
    rw [zero_add, ← hq]
    simp only [zero_mul, sub_zero, one_mul] at h4a h4b
    rw [sub_eq_zero.mp h4a, sub_eq_zero.mp h4b]
  by_cases hQ : Q = 0
  · subst hQ
    rw [coords_zero] at hq
    obtain ⟨rfl, rfl⟩ := Prod.mk.inj hq
    rw [add_zero, ← hp]
    simp only [zero_mul, sub_zero, one_mul] at h5a h5b
    rw [sub_eq_zero.mp h5a, sub_eq_zero.mp h5b]
  have hx_p : x_p ≠ 0 := by
    have h := onCurve_coords hP
    rw [← hp] at h
    exact x_ne_zero_of_onCurve h
  have hx_q : x_q ≠ 0 := by
    have h := onCurve_coords hQ
    rw [← hq] at h
    exact x_ne_zero_of_onCurve h
  by_cases hx : x_p = x_q
  · have hx' : (coords P).1 = (coords Q).1 := by
      rw [← hp, ← hq]
      exact hx
    by_cases hy : y_p = -y_q
    · have e : P = -Q := coords_injective (by rw [coords_neg, ← hp, ← hq, hx, hy])
      rw [e, neg_add_cancel, coords_zero]
      subst hx hy
      simp only [sub_self, zero_mul, sub_zero, add_neg_cancel, one_mul] at h6a h6b
      rw [h6a, h6b]
    · have hPQ : P = Q := (eq_or_eq_neg_of_coords_fst_eq hx').resolve_right fun e => hy (by
        have e' := congrArg (fun R => (coords R).2) e
        simp only [coords_neg] at e'
        rw [← hp, ← hq] at e'
        exact e')
      subst hPQ
      obtain ⟨-, hyy⟩ := Prod.mk.inj (hp.trans hq.symm)
      subst hx hyy
      have hyy : y_p + y_p ≠ 0 := fun h => hy (eq_neg_of_add_eq_zero_left h)
      simp only [sub_self, zero_mul, sub_zero, one_mul] at h2
      have hc := mul_ne_zero (mul_ne_zero hx_p hx_p) hyy
      have hx_r := (mul_eq_zero.mp h3c).resolve_left hc
      have hy_r := (mul_eq_zero.mp h3d).resolve_left hc
      rw [coords_add_tangent hP, ← hp]
      dsimp only [lineSum]
      have hl : 3 * x_p ^ 2 / (2 * y_p) = lam := by
        rw [div_eq_iff fun e => hyy (by linear_combination e)]
        linear_combination -h2
      rw [hl]
      refine Prod.ext ?_ ?_
      · linear_combination -hx_r
      · linear_combination -hy_r + lam * hx_r
  · have hd : x_q - x_p ≠ 0 := sub_ne_zero.mpr (Ne.symm hx)
    have hc := mul_ne_zero (mul_ne_zero hx_p hx_q) hd
    have hlam := (mul_eq_zero.mp h1).resolve_left hd
    have hx_r := (mul_eq_zero.mp h3a).resolve_left hc
    have hy_r := (mul_eq_zero.mp h3b).resolve_left hc
    have hx' : (coords P).1 ≠ (coords Q).1 := by
      rw [← hp, ← hq]
      exact hx
    rw [coords_add_chord hP hQ hx', ← hp, ← hq]
    dsimp only [lineSum]
    have hl : (y_q - y_p) / (x_q - x_p) = lam := by
      rw [div_eq_iff hd]
      linear_combination -hlam
    rw [hl]
    refine Prod.ext ?_ ?_
    · linear_combination -hx_r
    · linear_combination -hy_r + lam * hx_r

/-- An incomplete addition that `⸭` defines. -/
theorem incompleteAdd_of_ne {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0) (h1 : P ≠ Q)
    (h2 : P ≠ -Q) : incompleteAdd (some P) (some Q) = some (P + Q) := by
  simp [incompleteAdd, hP, hQ, h1, h2]

/-- Points whose `x`-coordinates differ are neither equal nor opposite. -/
theorem ne_of_fst_ne {P Q : Point} (h : (coords P).1 ≠ (coords Q).1) : P ≠ Q ∧ P ≠ -Q :=
  ⟨fun e => h (by rw [e]), fun e => h (by rw [e, coords_neg])⟩

end Halo2.Gadgets.Ecc
