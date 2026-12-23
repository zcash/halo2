module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Assignment

/-!
# The group law satisfies the elliptic-curve gates

The converses of `Halo2/Gadgets/Ecc/Sound.lean`: the cells that the ECC chip assigns
for points satisfy its addition gates. These are the lemmas of the proofs of
`complete` of `Halo2.Gadgets.Ecc.Add` and `Halo2.Gadgets.Ecc.AddIncomplete`, and of
the instructions that use those gates.

- `ne_neg_self` says that no point other than the identity is its own negation.
- `coords_add_of_fst_ne` and `coords_add_self` are the group law in the coordinates
  that a circuit holds a point in, in the form that the gates state it: the slope of
  the chord or of the tangent as a witness `l` with no division, and the coordinates
  of the sum as polynomials in it.
- `Add.lambda`, `Add.alpha`, `Add.beta`, `Add.gamma`, and `Add.delta` are the slope
  and the inverses that `add` assigns (`halo2_gadgets/src/ecc/chip/add.rs`), and
  `completeAdd_complete` says that they satisfy the gate `complete addition` on the
  cells of any two points and of their sum.
- `lambda1` and `lambda2` are the gradients that a row of double-and-add assigns, in
  the variable-base scalar multiplication and in the Sinsemilla chip, and
  `doubleAndAdd_complete` says that they satisfy the equations of such a row away
  from the exceptional cases of its two incomplete additions.
- `zsmul_add_exceptions` says that two multiples of a point of the group's order,
  by scalars that the fixed-base scalar multiplication adds, meet no exceptional
  case of an incomplete addition.
- `val_nsmul_ne_zero` says that the multiple of such a point by the integer of a
  non-zero base-field element is not the identity, so that a circuit can witness it
  as a non-identity point.
- `incompleteAdd_eq_some` and `incompleteAdd_ne_zero` say that an incomplete
  addition of the specification that is a point is the sum, and not the identity.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta

/-! ## The sum of two points, in coordinates -/

/-- No point other than the identity is its own negation. -/
theorem ne_neg_self {P : Point} (hP : P ≠ 0) : P ≠ -P := by
  intro h
  have e := congrArg (fun R => (coords R).2) h
  simp only [coords_neg] at e
  have h2 : (2 : Fp) * (coords P).2 = 0 := by linear_combination e
  rcases mul_eq_zero.mp h2 with h2 | h2
  · exact two_ne_zero h2
  · exact hP (coords_snd_eq_zero_iff.mp h2)

/-- The chord: the sum of two points other than the identity with different
`x`-coordinates, with the slope `l` of the line through them. The sum is not the
identity. -/
theorem coords_add_of_fst_ne {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0)
    (hx : (coords P).1 ≠ (coords Q).1) :
    ∃ l : Fp, l * ((coords Q).1 - (coords P).1) = (coords Q).2 - (coords P).2 ∧
      (coords (P + Q)).1 = l * l - (coords P).1 - (coords Q).1 ∧
      (coords (P + Q)).2 = l * ((coords P).1 - (coords (P + Q)).1) - (coords P).2 ∧
      P + Q ≠ 0 := by
  have hd : (coords Q).1 - (coords P).1 ≠ 0 := sub_ne_zero.mpr (Ne.symm hx)
  refine ⟨((coords Q).2 - (coords P).2) / ((coords Q).1 - (coords P).1),
    div_mul_cancel₀ _ hd, ?_, ?_, fun e => hx ?_⟩
  · rw [coords_add_chord hP hQ hx]
    simp only [lineSum]
    ring
  · rw [coords_add_chord hP hQ hx]
    rfl
  · rw [eq_neg_of_add_eq_zero_left e]
    rfl

/-- The tangent: the double of a point other than the identity, with the slope `l`
of the tangent at it. The double is not the identity. -/
theorem coords_add_self {P : Point} (hP : P ≠ 0) :
    ∃ l : Fp, l * (2 * (coords P).2) = 3 * ((coords P).1 * (coords P).1) ∧
      (coords (P + P)).1 = l * l - (coords P).1 - (coords P).1 ∧
      (coords (P + P)).2 = l * ((coords P).1 - (coords (P + P)).1) - (coords P).2 ∧
      P + P ≠ 0 := by
  have hy0 : (coords P).2 ≠ 0 := mt coords_snd_eq_zero_iff.mp hP
  have hd : 2 * (coords P).2 ≠ 0 := mul_ne_zero two_ne_zero hy0
  refine ⟨3 * (coords P).1 ^ 2 / (2 * (coords P).2), ?_, ?_, ?_, fun e => ?_⟩
  · rw [div_mul_cancel₀ _ hd]
    ring
  · rw [coords_add_tangent hP]
    simp only [lineSum]
    ring
  · rw [coords_add_tangent hP]
    rfl
  · exact ne_neg_self hP (eq_neg_of_add_eq_zero_left e)

/-! ## Complete addition -/

namespace Add

/-- The cell `α` that `add` assigns for the operands `p` and `q`: the inverse of
`x_q - x_p`, or zero when that is zero. -/
def alpha (p q : Fp × Fp) : Fp := (q.1 - p.1)⁻¹

/-- The cell `β` that `add` assigns: the inverse of `x_p`, or zero when that is
zero. -/
def beta (p : Fp × Fp) : Fp := p.1⁻¹

/-- The cell `γ` that `add` assigns: the inverse of `x_q`, or zero when that is
zero. -/
def gamma (q : Fp × Fp) : Fp := q.1⁻¹

/-- The cell `δ` that `add` assigns: the inverse of `y_q + y_p` when `x_q = x_p`, or
zero when that is zero, and zero otherwise. -/
def delta (p q : Fp × Fp) : Fp := if q.1 = p.1 then (q.2 + p.2)⁻¹ else 0

/-- The cell `λ` that `add` assigns: the slope of the chord when `x_q ≠ x_p`, and
otherwise the slope of the tangent at `p`, or zero when `y_p = 0`. -/
def lambda (p q : Fp × Fp) : Fp :=
  if q.1 = p.1 then (if p.2 = 0 then 0 else 3 * (p.1 * p.1) * (2 * p.2)⁻¹)
  else (q.2 - p.2) * (q.1 - p.1)⁻¹

end Add

/-- The converse of `completeAdd_sound`: the cells `p` and `q` of any two points and
`r` of their sum satisfy the gate `complete addition`, with the slope and the
inverses that `add` assigns. There is no exceptional case. -/
theorem completeAdd_complete {p q r : Fp × Fp} {P Q : Point} (hp : p = coords P)
    (hq : q = coords Q) (hr : r = coords (P + Q)) :
    (q.1 - p.1) * ((q.1 - p.1) * Add.lambda p q - (q.2 - p.2)) = 0 ∧
      (1 - (q.1 - p.1) * Add.alpha p q) * (2 * p.2 * Add.lambda p q - 3 * (p.1 * p.1)) = 0 ∧
      p.1 * q.1 * (q.1 - p.1) * (Add.lambda p q * Add.lambda p q - p.1 - q.1 - r.1) = 0 ∧
      p.1 * q.1 * (q.1 - p.1) * (Add.lambda p q * (p.1 - r.1) - p.2 - r.2) = 0 ∧
      p.1 * q.1 * (q.2 + p.2) * (Add.lambda p q * Add.lambda p q - p.1 - q.1 - r.1) = 0 ∧
      p.1 * q.1 * (q.2 + p.2) * (Add.lambda p q * (p.1 - r.1) - p.2 - r.2) = 0 ∧
      (1 - p.1 * Add.beta p) * (r.1 - q.1) = 0 ∧
      (1 - p.1 * Add.beta p) * (r.2 - q.2) = 0 ∧
      (1 - q.1 * Add.gamma q) * (r.1 - p.1) = 0 ∧
      (1 - q.1 * Add.gamma q) * (r.2 - p.2) = 0 ∧
      (1 - (q.1 - p.1) * Add.alpha p q - (q.2 + p.2) * Add.delta p q) * r.1 = 0 ∧
      (1 - (q.1 - p.1) * Add.alpha p q - (q.2 + p.2) * Add.delta p q) * r.2 = 0 := by
  subst hp hq hr
  by_cases hP : P = 0
  · subst hP
    rw [zero_add, coords_zero]
    by_cases hQ : Q = 0
    · subst hQ
      rw [coords_zero]
      have el : Add.lambda ((0, 0) : Fp × Fp) (0, 0) = 0 := by simp [Add.lambda]
      have ea : Add.alpha ((0, 0) : Fp × Fp) (0, 0) = 0 := by simp [Add.alpha]
      have eb : Add.beta ((0, 0) : Fp × Fp) = 0 := by simp [Add.beta]
      have eg : Add.gamma ((0, 0) : Fp × Fp) = 0 := by simp [Add.gamma]
      have ed : Add.delta ((0, 0) : Fp × Fp) (0, 0) = 0 := by simp [Add.delta]
      rw [el, ea, eb, eg, ed]
      have z : (0 : Fp) - 0 = 0 := sub_self 0
      have z3 : (0 : Fp) * 0 * (0 - 0) = 0 := by rw [zero_mul, zero_mul]
      have z3' : (0 : Fp) * 0 * (0 + 0) = 0 := by rw [zero_mul, zero_mul]
      exact ⟨mul_eq_zero_of_left z _, mul_eq_zero_of_right _ (by ring),
        mul_eq_zero_of_left z3 _, mul_eq_zero_of_left z3 _, mul_eq_zero_of_left z3' _,
        mul_eq_zero_of_left z3' _, mul_eq_zero_of_right _ z, mul_eq_zero_of_right _ z,
        mul_eq_zero_of_right _ z, mul_eq_zero_of_right _ z, mul_eq_zero_of_right _ rfl,
        mul_eq_zero_of_right _ rfl⟩
    · have hq1 : (coords Q).1 ≠ 0 := mt coords_fst_eq_zero_iff.mp hQ
      have hi : (coords Q).1 * ((coords Q).1)⁻¹ = 1 := mul_inv_cancel₀ hq1
      generalize coords Q = q at *
      have el : Add.lambda ((0, 0) : Fp × Fp) q = q.2 * q.1⁻¹ := by simp [Add.lambda, hq1]
      have ea : Add.alpha ((0, 0) : Fp × Fp) q = q.1⁻¹ := by simp [Add.alpha]
      have eb : Add.beta ((0, 0) : Fp × Fp) = 0 := by simp [Add.beta]
      have ed : Add.delta ((0, 0) : Fp × Fp) q = 0 := by simp [Add.delta, hq1]
      rw [el, ea, eb, ed]
      have f1 : (q.1 - 0) * (q.2 * q.1⁻¹) - (q.2 - 0) = 0 := by linear_combination q.2 * hi
      have f2 : 2 * 0 * (q.2 * q.1⁻¹) - 3 * ((0 : Fp) * 0) = 0 := by ring
      have f3 : ∀ t : Fp, 0 * q.1 * t = 0 := fun t => by rw [zero_mul, zero_mul]
      have f5 : 1 - q.1 * q.1⁻¹ = 0 := by linear_combination -hi
      have f6 : 1 - (q.1 - 0) * q.1⁻¹ - (q.2 + 0) * 0 = 0 := by linear_combination -hi
      exact ⟨mul_eq_zero_of_right _ f1,
        mul_eq_zero_of_right _ f2, mul_eq_zero_of_left (f3 _) _, mul_eq_zero_of_left (f3 _) _,
        mul_eq_zero_of_left (f3 _) _, mul_eq_zero_of_left (f3 _) _,
        mul_eq_zero_of_right _ (sub_self _), mul_eq_zero_of_right _ (sub_self _),
        mul_eq_zero_of_left f5 _, mul_eq_zero_of_left f5 _, mul_eq_zero_of_left f6 _,
        mul_eq_zero_of_left f6 _⟩
  have hp1 : (coords P).1 ≠ 0 := mt coords_fst_eq_zero_iff.mp hP
  by_cases hQ : Q = 0
  · subst hQ
    rw [add_zero, coords_zero]
    have hi : (coords P).1 * ((coords P).1)⁻¹ = 1 := mul_inv_cancel₀ hp1
    generalize coords P = p at *
    have el : Add.lambda p ((0, 0) : Fp × Fp) = p.2 * p.1⁻¹ := by
      simp [Add.lambda, hp1.symm, inv_neg]
    have ea : Add.alpha p ((0, 0) : Fp × Fp) = -p.1⁻¹ := by simp [Add.alpha, inv_neg]
    have eg : Add.gamma ((0, 0) : Fp × Fp) = 0 := by simp [Add.gamma]
    have ed : Add.delta p ((0, 0) : Fp × Fp) = 0 := by simp [Add.delta, hp1.symm]
    rw [el, ea, eg, ed]
    have f1 : (0 - p.1) * (p.2 * p.1⁻¹) - (0 - p.2) = 0 := by linear_combination -p.2 * hi
    have f2 : 1 - (0 - p.1) * -p.1⁻¹ = 0 := by linear_combination -hi
    have f3 : ∀ t : Fp, p.1 * 0 * t = 0 := fun t => by rw [mul_zero, zero_mul]
    have f4 : 1 - p.1 * p.1⁻¹ = 0 := by linear_combination -hi
    have f6 : 1 - (0 - p.1) * -p.1⁻¹ - (0 + p.2) * 0 = 0 := by linear_combination -hi
    exact ⟨mul_eq_zero_of_right _ f1,
      mul_eq_zero_of_left f2 _, mul_eq_zero_of_left (f3 _) _, mul_eq_zero_of_left (f3 _) _,
      mul_eq_zero_of_left (f3 _) _, mul_eq_zero_of_left (f3 _) _,
      mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f4 _,
      mul_eq_zero_of_right _ (sub_self _), mul_eq_zero_of_right _ (sub_self _),
      mul_eq_zero_of_left f6 _, mul_eq_zero_of_left f6 _⟩
  have hb : (coords P).1 * ((coords P).1)⁻¹ = 1 := mul_inv_cancel₀ hp1
  have hg : (coords Q).1 * ((coords Q).1)⁻¹ = 1 :=
    mul_inv_cancel₀ (mt coords_fst_eq_zero_iff.mp hQ)
  by_cases hx : (coords P).1 = (coords Q).1
  · have hp2 : (coords P).2 ≠ 0 := mt coords_snd_eq_zero_iff.mp hP
    have h2y : 2 * (coords P).2 ≠ 0 := mul_ne_zero two_ne_zero hp2
    have hd : (2 * (coords P).2) * (2 * (coords P).2)⁻¹ = 1 := mul_inv_cancel₀ h2y
    have f4 : 1 - (coords P).1 * ((coords P).1)⁻¹ = 0 := by linear_combination -hb
    rcases eq_or_eq_neg_of_coords_fst_eq hx with hPQ | hPQ
    · subst hPQ
      obtain ⟨l, hl, hrx, hry, -⟩ := coords_add_self hP
      generalize coords (P + P) = r at *
      generalize coords P = p at *
      have el : Add.lambda p p = l := by
        unfold Add.lambda
        rw [ite_eq_left rfl, ite_eq_right hp2]
        exact ((eq_mul_inv_iff_mul_eq₀ h2y).mpr hl).symm
      have ea : Add.alpha p p = 0 := by simp [Add.alpha]
      have ed : Add.delta p p = (2 * p.2)⁻¹ := by
        unfold Add.delta
        rw [ite_eq_left rfl, two_mul]
      rw [el, ea, ed]
      have f2 : 2 * p.2 * l - 3 * (p.1 * p.1) = 0 := by linear_combination hl
      have f3 : p.1 * p.1 * (p.1 - p.1) = 0 := by rw [sub_self, mul_zero]
      have f3a : l * l - p.1 - p.1 - r.1 = 0 := by linear_combination -hrx
      have f3b : l * (p.1 - r.1) - p.2 - r.2 = 0 := by linear_combination -hry
      have f6 : 1 - (p.1 - p.1) * 0 - (p.2 + p.2) * (2 * p.2)⁻¹ = 0 := by
        linear_combination -hd
      exact ⟨mul_eq_zero_of_left (sub_self _) _,
        mul_eq_zero_of_right _ f2, mul_eq_zero_of_left f3 _, mul_eq_zero_of_left f3 _,
        mul_eq_zero_of_right _ f3a, mul_eq_zero_of_right _ f3b, mul_eq_zero_of_left f4 _,
        mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f4 _,
        mul_eq_zero_of_left f6 _, mul_eq_zero_of_left f6 _⟩
    · obtain rfl : Q = -P := by rw [hPQ, neg_neg]
      rw [add_neg_cancel, coords_neg, coords_zero]
      generalize coords P = p at *
      have el : Add.lambda p (p.1, -p.2) = 3 * (p.1 * p.1) * (2 * p.2)⁻¹ := by
        simp [Add.lambda, hp2]
      have ea : Add.alpha p (p.1, -p.2) = 0 := by simp [Add.alpha]
      have ed : Add.delta p (p.1, -p.2) = 0 := by simp [Add.delta]
      rw [el, ea, ed]
      have f2 : 2 * p.2 * (3 * (p.1 * p.1) * (2 * p.2)⁻¹) - 3 * (p.1 * p.1) = 0 := by
        linear_combination 3 * (p.1 * p.1) * hd
      have f3 : p.1 * p.1 * (p.1 - p.1) = 0 := by rw [sub_self, mul_zero]
      have f3' : p.1 * p.1 * (-p.2 + p.2) = 0 := by rw [neg_add_cancel, mul_zero]
      exact ⟨mul_eq_zero_of_left (sub_self _) _, mul_eq_zero_of_right _ f2,
        mul_eq_zero_of_left f3 _, mul_eq_zero_of_left f3 _, mul_eq_zero_of_left f3' _,
        mul_eq_zero_of_left f3' _, mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f4 _,
        mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f4 _, mul_eq_zero_of_right _ rfl,
        mul_eq_zero_of_right _ rfl⟩
  · obtain ⟨l, hl, hrx, hry, -⟩ := coords_add_of_fst_ne hP hQ hx
    have hne : (coords Q).1 - (coords P).1 ≠ 0 := sub_ne_zero.mpr (Ne.symm hx)
    have ha : ((coords Q).1 - (coords P).1) * ((coords Q).1 - (coords P).1)⁻¹ = 1 :=
      mul_inv_cancel₀ hne
    generalize coords (P + Q) = r at *
    generalize coords P = p at *
    generalize coords Q = q at *
    have el : Add.lambda p q = l := by
      unfold Add.lambda
      rw [ite_eq_right (Ne.symm hx)]
      exact ((eq_mul_inv_iff_mul_eq₀ hne).mpr hl).symm
    have ed : Add.delta p q = 0 := ite_eq_right (Ne.symm hx)
    rw [el, ed]
    have f1 : (q.1 - p.1) * l - (q.2 - p.2) = 0 := by linear_combination hl
    have f2 : 1 - (q.1 - p.1) * (q.1 - p.1)⁻¹ = 0 := by linear_combination -ha
    have f3a : l * l - p.1 - q.1 - r.1 = 0 := by linear_combination -hrx
    have f3b : l * (p.1 - r.1) - p.2 - r.2 = 0 := by linear_combination -hry
    have f4 : 1 - p.1 * p.1⁻¹ = 0 := by linear_combination -hb
    have f5 : 1 - q.1 * q.1⁻¹ = 0 := by linear_combination -hg
    have f6 : 1 - (q.1 - p.1) * (q.1 - p.1)⁻¹ - (q.2 + p.2) * 0 = 0 := by
      linear_combination -ha
    exact ⟨mul_eq_zero_of_right _ f1,
      mul_eq_zero_of_left f2 _, mul_eq_zero_of_right _ f3a, mul_eq_zero_of_right _ f3b,
      mul_eq_zero_of_right _ f3a, mul_eq_zero_of_right _ f3b, mul_eq_zero_of_left f4 _,
      mul_eq_zero_of_left f4 _, mul_eq_zero_of_left f5 _, mul_eq_zero_of_left f5 _,
      mul_eq_zero_of_left f6 _, mul_eq_zero_of_left f6 _⟩

/-! ## One row of double-and-add -/

/-- The first gradient of a row of double-and-add, as the chips assign it: the slope
of the chord through the accumulator `(xa, ya)` and the point `(xp, yp)` that the
row adds. -/
def lambda1 (xa ya xp yp : Fp) : Fp := (ya - yp) / (xa - xp)

/-- The second gradient of a row of double-and-add, as the chips assign it from the
first: `2 y_A / (x_A - x_R) - λ_1` with `x_R = λ_1^2 - x_A - x_P`, which is the slope
of the chord through the accumulator and its sum with the point of the row. -/
def lambda2 (xa ya xp l1 : Fp) : Fp := 2 * ya / (xa - (l1 * l1 - xa - xp)) - l1

/-- Away from the exceptional cases of the two incomplete additions, the coordinates
of `A`, `U`, and `A + (A + U)` satisfy the equations of a row of double-and-add with
the gradients `lambda1` and `lambda2`. The `y`-coordinate of `A` is the one that the
gradients derive, which is the first equation. -/
theorem doubleAndAdd_complete {A U : Point} (hA0 : A ≠ 0) (hU0 : U ≠ 0) (h1 : A ≠ U)
    (h2 : A ≠ -U) (h3 : A ≠ -(A + U)) {l1 l2 : Fp}
    (e1 : l1 = lambda1 (coords A).1 (coords A).2 (coords U).1 (coords U).2)
    (e2 : l2 = lambda2 (coords A).1 (coords A).2 (coords U).1 l1) :
    (coords A).2 * 2 = (l1 + l2) * ((coords A).1 - (l1 * l1 - (coords A).1 - (coords U).1)) ∧
      l1 * ((coords A).1 - (coords U).1) - (coords A).2 + (coords U).2 = 0 ∧
      l2 * l2 - (coords (A + (A + U))).1 - (l1 * l1 - (coords A).1 - (coords U).1)
        - (coords A).1 = 0 ∧
      l2 * ((coords A).1 - (coords (A + (A + U))).1) - (coords A).2
        - (coords (A + (A + U))).2 = 0 := by
  have hx : (coords A).1 ≠ (coords U).1 := fun h =>
    (eq_or_eq_neg_of_coords_fst_eq h).elim h1 h2
  obtain ⟨l, hl, hTx, hTy, hT0⟩ := coords_add_of_fst_ne hA0 hU0 hx
  have hx' : (coords A).1 ≠ (coords (A + U)).1 := fun h =>
    (eq_or_eq_neg_of_coords_fst_eq h).elim (fun h => hU0 (by simpa using h.symm)) h3
  obtain ⟨l', hl', hRx, hRy, -⟩ := coords_add_of_fst_ne hA0 hT0 hx'
  have e1' : l1 = l := by
    rw [e1, lambda1, div_eq_iff (sub_ne_zero.mpr hx)]
    linear_combination hl
  have hd : (coords A).1 - (l * l - (coords A).1 - (coords U).1) ≠ 0 := by
    rw [← hTx]
    exact sub_ne_zero.mpr hx'
  have e2' : l2 = l' := by
    rw [e2, e1', lambda2, sub_eq_iff_eq_add, div_eq_iff hd]
    linear_combination hl' + hTy - (l' + l) * hTx
  rw [e1', e2']
  generalize coords (A + (A + U)) = r at *
  generalize coords (A + U) = t at *
  generalize coords A = a at *
  generalize coords U = u at *
  refine ⟨?_, ?_, ?_, ?_⟩
  · linear_combination hl' + hTy - (l + l') * hTx
  · linear_combination -hl
  · linear_combination -hRx + hTx
  · linear_combination -hRy

/-! ## Incomplete addition of two multiples of a base -/

/-- Two multiples of a point of the group's order, by scalars `a` and `S` with
`0 < S < a` and `a + S` less than the order, meet no exceptional case of an
incomplete addition: neither is the identity, and they are neither equal nor
opposite. -/
theorem zsmul_add_exceptions {B : Point} (hB : B ≠ 0) (order : q • B = 0) {a S : ℤ}
    (hS : 0 < S) (hgap : 0 < a - S) (hsum : a + S < (q : ℕ)) :
    a • B ≠ 0 ∧ S • B ≠ 0 ∧ a • B ≠ S • B ∧ a • B ≠ -(S • B) := by
  have hz := fun s : ℤ => (zsmul_eq_zero_iff_dvd hB order (s := s)).mp
  refine ⟨?_, ?_, ?_, ?_⟩
  · exact fun h => not_dvd_of_between (Or.inl ⟨by linarith, by linarith⟩) (hz a h)
  · exact fun h => not_dvd_of_between (Or.inl ⟨hS, by linarith⟩) (hz S h)
  · intro h
    have h0 : (a - S) • B = 0 := by
      rw [sub_zsmul]
      exact sub_eq_zero.mpr h
    exact not_dvd_of_between (Or.inl ⟨hgap, by linarith⟩) (hz _ h0)
  · intro h
    have h0 : (a + S) • B = 0 := by
      rw [add_zsmul]
      exact add_eq_zero_iff_eq_neg.mpr h
    exact not_dvd_of_between (Or.inl ⟨by linarith, hsum⟩) (hz _ h0)

/-- The integer of a non-zero base-field element is not a multiple of the order of a
point other than the identity that `q` annihilates: the modulus `p` is less than
`q`. -/
theorem val_nsmul_ne_zero {B : Point} (hB : B ≠ 0) (order : q • B = 0) {a : Fp} (ha : a ≠ 0) :
    a.val • B ≠ 0 := by
  intro h
  have hpos : 0 < a.val := Nat.pos_of_ne_zero fun h => ha ((ZMod.val_eq_zero a).mp h)
  have hlt : a.val < q := lt_trans (ZMod.val_lt a) (by norm_num [p, q])
  have hdvd := addOrderOf_dvd_iff_nsmul_eq_zero.mpr h
  rw [addOrderOf_eq_q hB order] at hdvd
  exact absurd (Nat.le_of_dvd hpos hdvd) (not_le.mpr hlt)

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

end Halo2.Gadgets.Ecc
