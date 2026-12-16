module

public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.AddCompact.Defs

/-!
# Compact complete addition: what both directions use

The indicator of the identity and of any other point, and what the formulas compute
on the cells of any two points with their indicators (`computes`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddCompact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

theorem indicator_zero : indicator 0 = 1 := by simp [indicator]

theorem indicator_of_ne_zero {P : Point} (h : P ≠ 0) : indicator P = 0 := by simp [indicator, h]

/-- The formulas on two points other than the identity. -/
theorem computes_of_ne_zero {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0) :
    Computes P Q (coords P) (coords Q) 0 0 := by
  unfold Computes
  have c1 := onCurve_coords hP
  have c2 := onCurve_coords hQ
  rcases hp : coords P with ⟨x1, y1⟩
  rcases hq : coords Q with ⟨x2, y2⟩
  rw [hp] at c1
  rw [hq] at c2
  have hy1 : y1 ≠ 0 := y_ne_zero_of_onCurve c1
  simp only [OnCurve] at c1 c2
  by_cases hx : x1 = x2
  · subst hx
    have h2y : 2 * y1 ≠ 0 := mul_ne_zero two_ne_zero hy1
    obtain ⟨lam, hl, hlam⟩ : ∃ lam : Fp, lam = 3 * x1 ^ 2 / (2 * y1) ∧
        lam * (2 * y1) = 3 * x1 ^ 2 := ⟨_, rfl, div_mul_cancel₀ _ h2y⟩
    have hdbl : coords (P + P) = lineSum lam (x1, y1) (x1, y1) := by
      rw [coords_add_tangent hP, hp, hl]
    have hne : P + P ≠ 0 := fun e => ne_neg_self hP (eq_neg_of_add_eq_zero_left e)
    have hy3 : lam * (x1 - (lam ^ 2 - x1 - x1)) - y1 ≠ 0 := by
      intro h1
      refine hne (coords_snd_eq_zero_iff.mp ?_)
      rw [hdbl]
      exact h1
    by_cases hy : y1 = -y2
    · have hy2 : y2 = -y1 := by linear_combination hy
      subst hy2
      have e : Q = -P := coords_injective (by rw [coords_neg, hp, hq])
      refine Or.inl ⟨by rw [e, add_neg_cancel], ?_⟩
      refine ⟨by simp only [sumX]; ring, by simp only [sumZ]; ring, ?_⟩
      have e : sumY (x1, y1) (x1, -y1) 0 0
          = (lam * (x1 - (lam ^ 2 - x1 - x1)) - y1) * (2 * y1) ^ 3 := by
        simp only [sumY]
        linear_combination (4*lam^2*y1^2 + 6*lam*x1^2*y1 + 9*x1^4 - 12*x1*y1^2) * hlam + (-27*x1^3 +
          9*y1^2 + 45) * c1
      rw [e]
      exact mul_ne_zero hy3 (pow_ne_zero 3 h2y)
    · have hyy : y1 = y2 := by
        have h0 : (y1 - y2) * (y1 + y2) = 0 := by linear_combination c1 - c2
        exact sub_eq_zero.mp ((mul_eq_zero.mp h0).resolve_right
          fun e => hy (eq_neg_of_add_eq_zero_left e))
      subst hyy
      obtain rfl : Q = P := coords_injective (hq.trans hp.symm)
      refine Or.inr ⟨hne, ?_⟩
      rw [hdbl]
      have hz : sumZ (x1, y1) (x1, y1) 0 0 = 8 * y1 ^ 3 := by
        simp only [sumZ]
        linear_combination (-6*y1) * c1
      have hz0 : sumZ (x1, y1) (x1, y1) 0 0 ≠ 0 := by
        rw [hz]
        have h8 : (8 : Fp) ≠ 0 := by
          rw [show (8 : Fp) = 2 ^ 3 by norm_num]
          exact pow_ne_zero 3 two_ne_zero
        exact mul_ne_zero h8 (pow_ne_zero 3 hy1)
      refine ⟨hz0, ?_, ?_⟩
      · refine mul_left_cancel₀ (pow_ne_zero 2 h2y) ?_
        simp only [sumX, sumZ, lineSum]
        linear_combination (-12*lam*x1^3*y1^2 - 4*lam*y1^4 - 60*lam*y1^2 - 18*x1^5*y1 - 6*x1^2*y1^3
          - 90*x1^2*y1) * hlam + (54*x1^4*y1 + 24*x1*y1^3) * c1
      · refine mul_left_cancel₀ (pow_ne_zero 3 h2y) ?_
        simp only [sumY, sumZ, lineSum]
        linear_combination (24*lam^2*x1^3*y1^3 + 8*lam^2*y1^5 + 120*lam^2*y1^3 + 36*lam*x1^5*y1^2 +
          12*lam*x1^2*y1^4 + 180*lam*x1^2*y1^2 + 54*x1^7*y1 - 54*x1^4*y1^3 + 270*x1^4*y1 -
          24*x1*y1^5 - 360*x1*y1^3) * hlam + (-162*x1^6*y1 + 24*y1^5 + 360*y1^3) * c1
  · have hd : x1 - x2 ≠ 0 := sub_ne_zero.mpr hx
    have hd' : x2 - x1 ≠ 0 := sub_ne_zero.mpr (Ne.symm hx)
    obtain ⟨lam, hl, hlam⟩ : ∃ lam : Fp, lam = (y2 - y1) / (x2 - x1) ∧
        lam * (x1 - x2) = y1 - y2 :=
      ⟨_, rfl, by linear_combination -(div_mul_cancel₀ (y2 - y1) hd')⟩
    obtain ⟨mu, hm, hmu⟩ : ∃ mu : Fp, mu = (-y2 - y1) / (x2 - x1) ∧
        mu * (x1 - x2) = y1 + y2 :=
      ⟨_, rfl, by linear_combination -(div_mul_cancel₀ (-y2 - y1) hd')⟩
    have hx' : (coords P).1 ≠ (coords Q).1 := by
      rw [hp, hq]
      exact hx
    have hsum : coords (P + Q) = lineSum lam (x1, y1) (x2, y2) := by
      rw [coords_add_chord hP hQ hx', hp, hq, hl]
    have hdiff : coords (P + -Q) = lineSum mu (x1, y1) (x2, -y2) := by
      rw [coords_add_chord hP (neg_ne_zero.mpr hQ) hx', coords_neg, hp, hq, hm]
    have hy4 : mu * (x1 - (mu ^ 2 - x1 - x2)) - y1 ≠ 0 := by
      intro h1
      have e : P + -Q = 0 := coords_snd_eq_zero_iff.mp (by rw [hdiff]; exact h1)
      rw [add_neg_eq_zero.mp e] at hx'
      exact hx' rfl
    refine Or.inr ⟨fun e => hx' (by rw [eq_neg_of_add_eq_zero_left e]; rfl), ?_⟩
    rw [hsum]
    have hz : sumZ (x1, y1) (x2, y2) 0 0
        = -((mu * (x1 - (mu ^ 2 - x1 - x2)) - y1) * (x1 - x2) ^ 3) := by
      simp only [sumZ]
      linear_combination (-mu^2*x1^2 + 2*mu^2*x1*x2 - mu^2*x2^2 - mu*x1*y1 - mu*x1*y2 + mu*x2*y1 +
        mu*x2*y2 + 2*x1^3 - 3*x1^2*x2 + x2^3 - y1^2 - 2*y1*y2 - y2^2) * hmu + (-y1 - 2*y2) * c1 +
        (-2*y1 - y2) * c2
    have hz0 : sumZ (x1, y1) (x2, y2) 0 0 ≠ 0 := by
      rw [hz]
      exact neg_ne_zero.mpr (mul_ne_zero hy4 (pow_ne_zero 3 hd))
    refine ⟨hz0, ?_, ?_⟩
    · refine mul_left_cancel₀ (pow_ne_zero 2 hd) ?_
      simp only [sumX, sumZ, lineSum]
      linear_combination (-3*lam*x1^3*x2*y2 - 3*lam*x1^2*x2^2*y1 + 3*lam*x1^2*x2^2*y2 +
        3*lam*x1*x2^3*y1 - lam*x1*y1^2*y2 - lam*x1*y1*y2^2 - 15*lam*x1*y1 - 15*lam*x1*y2 +
        lam*x2*y1^2*y2 + lam*x2*y1*y2^2 + 15*lam*x2*y1 + 15*lam*x2*y2 - 3*x1^2*x2*y1*y2 +
        3*x1^2*x2*y2^2 - 3*x1*x2^2*y1^2 + 3*x1*x2^2*y1*y2 - y1^3*y2 - 15*y1^2 + y1*y2^3 + 15*y2^2) *
        hlam + (-3*x1^2*x2*y2 - 3*x1*x2^2*y1 + 3*x1*x2^2*y2 + 2*x2^3*y2 - y1^2*y2 + y1*y2^2 - 15*y1
        + y2^3 + 10*y2) * c1 + (3*x1^3*y1 + x1^3*y2 + 3*x1^2*x2*y1 - 3*x1^2*x2*y2 - 3*x1*x2^2*y1 -
        y1*y2^2 + 15*y1 - 10*y2) * c2
    · refine mul_left_cancel₀ (pow_ne_zero 3 hd) ?_
      simp only [sumY, sumZ, lineSum]
      linear_combination (3*lam^2*x1^4*x2*y2 + 3*lam^2*x1^3*x2^2*y1 - 6*lam^2*x1^3*x2^2*y2 -
        6*lam^2*x1^2*x2^3*y1 + 3*lam^2*x1^2*x2^3*y2 + lam^2*x1^2*y1^2*y2 + lam^2*x1^2*y1*y2^2 +
        15*lam^2*x1^2*y1 + 15*lam^2*x1^2*y2 + 3*lam^2*x1*x2^4*y1 - 2*lam^2*x1*x2*y1^2*y2 -
        2*lam^2*x1*x2*y1*y2^2 - 30*lam^2*x1*x2*y1 - 30*lam^2*x1*x2*y2 + lam^2*x2^2*y1^2*y2 +
        lam^2*x2^2*y1*y2^2 + 15*lam^2*x2^2*y1 + 15*lam^2*x2^2*y2 + 3*lam*x1^3*x2*y1*y2 -
        3*lam*x1^3*x2*y2^2 + 3*lam*x1^2*x2^2*y1^2 - 6*lam*x1^2*x2^2*y1*y2 + 3*lam*x1^2*x2^2*y2^2 -
        3*lam*x1*x2^3*y1^2 + 3*lam*x1*x2^3*y1*y2 + lam*x1*y1^3*y2 + 15*lam*x1*y1^2 - lam*x1*y1*y2^3
        - 15*lam*x1*y2^2 - lam*x2*y1^3*y2 - 15*lam*x2*y1^2 + lam*x2*y1*y2^3 + 15*lam*x2*y2^2 -
        6*x1^5*x2*y2 - 6*x1^4*x2^2*y1 + 9*x1^4*x2^2*y2 + 9*x1^3*x2^3*y1 - 2*x1^3*y1^2*y2 -
        2*x1^3*y1*y2^2 - 30*x1^3*y1 - 30*x1^3*y2 - 3*x1^2*x2^4*y2 + 6*x1^2*x2*y1^2*y2 -
        3*x1^2*x2*y1*y2^2 + 45*x1^2*x2*y1 + 3*x1^2*x2*y2^3 + 45*x1^2*x2*y2 - 3*x1*x2^5*y1 +
        3*x1*x2^2*y1^3 - 6*x1*x2^2*y1^2*y2 + 3*x1*x2^2*y1*y2^2 - x2^3*y1^2*y2 - x2^3*y1*y2^2 -
        15*x2^3*y1 - 15*x2^3*y2 + y1^4*y2 - y1^3*y2^2 + 15*y1^3 - y1^2*y2^3 - 15*y1^2*y2 + y1*y2^4 -
        15*y1*y2^2 + 15*y2^3) * hlam + (9*x1^2*x2^4 + 3*x1^2*x2*y1*y2 - 15*x1^2*x2*y2^2 - 6*x1*x2^5
        + 3*x1*x2^2*y1^2 - 6*x1*x2^2*y1*y2 + 15*x1*x2^2*y2^2 + 60*x1*x2^2 - 2*x2^3*y1*y2 -
        2*x2^3*y2^2 - 30*x2^3 + y1^3*y2 - 2*y1^2*y2^2 + 15*y1^2 - 25*y1*y2 + 2*y2^4 - 10*y2^2 + 75)
        * c1 + (-9*x1^5*x2 + 6*x1^4*x2^2 + 2*x1^3*y1*y2 + 2*x1^3*y2^2 + 30*x1^3 + 6*x1^2*x2*y1*y2 -
        3*x1^2*x2*y2^2 - 135*x1^2*x2 - 3*x1*x2^2*y1*y2 + 75*x1*x2^2 - y1*y2^3 + 25*y1*y2 - 5*y2^2 -
        75) * c2

/-- The formulas on any two points. -/
theorem computes (P Q : Point) :
    Computes P Q (coords P) (coords Q) (indicator P) (indicator Q) := by
  by_cases hP : P = 0
  · subst hP
    rw [indicator_zero, coords_zero]
    by_cases hQ : Q = 0
    · subst hQ
      rw [indicator_zero, coords_zero]
      exact Or.inl ⟨zero_add 0, by simp [sumX], by simp [sumZ], by simp [sumY]⟩
    · rw [indicator_of_ne_zero hQ]
      have hy : (coords Q).2 ≠ 0 := fun h0 => hQ (coords_snd_eq_zero_iff.mp h0)
      refine Or.inr ⟨by rwa [zero_add], by simpa [sumZ] using hy, ?_, ?_⟩
      · rw [zero_add]
        simp [sumX, sumZ]
      · rw [zero_add]
        simp [sumY, sumZ]
  by_cases hQ : Q = 0
  · subst hQ
    rw [indicator_zero, coords_zero, indicator_of_ne_zero hP]
    have hy : (coords P).2 ≠ 0 := fun h0 => hP (coords_snd_eq_zero_iff.mp h0)
    refine Or.inr ⟨by rwa [add_zero], by simpa [sumZ] using hy, ?_, ?_⟩
    · rw [add_zero]
      simp [sumX, sumZ]
    · rw [add_zero]
      simp [sumY, sumZ]
  rw [indicator_of_ne_zero hP, indicator_of_ne_zero hQ]
  exact computes_of_ne_zero hP hQ

end Halo2.Gadgets.Ecc.AddCompact
