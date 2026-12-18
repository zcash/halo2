module

public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Compact complete addition

The gate `complete Pallas addition` of `CompactAddition`
(`halo2_gadgets/src/ecc/chip/add/compact.rs`), which `CompleteAddChip` and
`CompleteCurveChip` configure for the instruction `add`. It copies the two operands
into one row, witnesses beside them one indicator for each operand and one for the
sum, each `1` for the identity and `0` otherwise, and assigns the sum to the next
row.

The gate reads an operand `(x, y)` with the indicator `i` as the projective point
`(x : y + i : 1 - i)`, which is `(0 : 1 : 0)` for the identity, and evaluates the
complete addition formulas of Renes, Costello, and Batina (Algorithm 7, for `a = 0`)
on the two. `sumX`, `sumY`, and `sumZ` are the coordinates of the result.

What the gate establishes (`sound`): the operand cells hold points, and the result
cells hold their sum in the group, in every case of the group law. Unlike the gate
`complete addition` (`Halo2/Gadgets/Ecc/Add.lean`), this gate itself makes the
operands points, so its contract has no precondition, and it implies the contract
of that gate (`Contract.add`).

The formulas are complete because the curve has no point with `y = 0`: for points
`P` and `Q` with different `x`-coordinates, `sumZ` is the `y`-coordinate of `P - Q`
times the cube of the difference of the `x`-coordinates, and for `Q = -P`, `sumY` is
the `y`-coordinate of `2P` times the cube of that of `2y`.

Conversely, the cells of any two points and of their sum satisfy the gate
(`assignment_constraints`), with the indicators that the chip assigns (`indicator`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Add.Compact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The `X` coordinate of the sum of the operands `p` and `q` with the indicators
`ip` and `iq`. -/
def sumX (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  (p.1 * (q.2 + iq) + q.1 * (p.2 + ip)) * ((p.2 + ip) * (q.2 + iq) - (1 - ip) * (1 - iq) * 15)
    - ((p.2 + ip) * (1 - iq) + (q.2 + iq) * (1 - ip)) * ((p.1 * (1 - iq) + q.1 * (1 - ip)) * 15)

/-- The `Y` coordinate of the sum. -/
def sumY (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  ((p.2 + ip) * (q.2 + iq) + (1 - ip) * (1 - iq) * 15)
      * ((p.2 + ip) * (q.2 + iq) - (1 - ip) * (1 - iq) * 15)
    + p.1 * q.1 * 3 * ((p.1 * (1 - iq) + q.1 * (1 - ip)) * 15)

/-- The `Z` coordinate of the sum. -/
def sumZ (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  ((p.2 + ip) * (1 - iq) + (q.2 + iq) * (1 - ip))
      * ((p.2 + ip) * (q.2 + iq) + (1 - ip) * (1 - iq) * 15)
    + p.1 * q.1 * 3 * (p.1 * (q.2 + iq) + q.1 * (p.2 + ip))

/-- What `add` provides, over the operands `p`, `q` and the result `r` (each a pair
of cells): the operands hold points, and the result holds their sum. -/
def Contract (p q r : Fp × Fp) : Prop :=
  ∃ P Q : Point, p = coords P ∧ q = coords Q ∧ r = coords (P + Q)

/-- The contract of the compact gate implies that of the gate `complete addition`. -/
theorem Contract.add {p q r : Fp × Fp} (h : Contract p q r) : Add.Contract p q r := by
  obtain ⟨P, Q, hp, hq, hr⟩ := h
  intro P' Q' hp' hq'
  rw [coords_injective (hp'.symm.trans hp), coords_injective (hq'.symm.trans hq)]
  exact hr

/-- The gate `complete Pallas addition`, over the operands, the result, and the
witnessed indicators of the operands and of the result. -/
structure Constraints (p q r : Fp × Fp) (ip iq ir : Fp) : Prop where
  p_bool : IsBool ip
  p_x : ip * p.1 = 0
  p_y : ip * p.2 = 0
  p_curve : p.2 * p.2 - p.1 * p.1 * p.1 - (1 - ip) * 5 = 0
  q_bool : IsBool iq
  q_x : iq * q.1 = 0
  q_y : iq * q.2 = 0
  q_curve : q.2 * q.2 - q.1 * q.1 * q.1 - (1 - iq) * 5 = 0
  r_bool : IsBool ir
  r_x : ir * r.1 = 0
  r_y : ir * r.2 = 0
  r_z : ir * sumZ p q ip iq = 0
  x : sumX p q ip iq - r.1 * sumZ p q ip iq = 0
  y : (1 - ir) * sumY p q ip iq - r.2 * sumZ p q ip iq = 0

/-- The indicator that the chip assigns for a point. -/
noncomputable def indicator (P : Point) : Fp := open Classical in if P = 0 then 1 else 0

theorem indicator_zero : indicator 0 = 1 := by simp [indicator]

theorem indicator_of_ne_zero {P : Point} (h : P ≠ 0) : indicator P = 0 := by simp [indicator, h]

/-- An operand of the gate holds a point, and its indicator is that of the point. -/
theorem operand {xy : Fp × Fp} {i : Fp} (hb : IsBool i) (hx : i * xy.1 = 0)
    (hy : i * xy.2 = 0) (hc : xy.2 * xy.2 - xy.1 * xy.1 * xy.1 - (1 - i) * 5 = 0) :
    ∃ P : Point, xy = coords P ∧ i = indicator P := by
  rcases isBool_iff.mp hb with rfl | rfl
  · have h : OnCurve xy := by
      unfold OnCurve
      linear_combination hc
    obtain ⟨P, hP, hxy⟩ := exists_point_of_onCurve h
    exact ⟨P, hxy.symm, (indicator_of_ne_zero hP).symm⟩
  · refine ⟨0, Prod.ext ?_ ?_, indicator_zero.symm⟩
    · simpa using hx
    · simpa using hy

section Sum

variable {p q r : Fp × Fp} {ir : Fp}

/-- The result of the gate when `sumZ` is not zero. -/
theorem result_of_ne_zero {ip iq : Fp} (h : Constraints p q r ip iq ir) {x y : Fp}
    (hz : sumZ p q ip iq ≠ 0) (hx : sumX p q ip iq = x * sumZ p q ip iq)
    (hy : sumY p q ip iq = y * sumZ p q ip iq) : r = (x, y) := by
  have hir : ir = 0 := (mul_eq_zero.mp h.r_z).resolve_right hz
  refine Prod.ext (mul_right_cancel₀ hz ?_) (mul_right_cancel₀ hz ?_)
  · linear_combination hx - h.x
  · have hy' := h.y
    rw [hir] at hy'
    linear_combination hy - hy'

/-- The result of the gate when `sumZ` is zero and `sumY` is not. -/
theorem result_of_eq_zero {ip iq : Fp} (h : Constraints p q r ip iq ir)
    (hz : sumZ p q ip iq = 0) (hy : sumY p q ip iq ≠ 0) : r = (0, 0) := by
  have hy' := h.y
  rw [hz, mul_zero, sub_zero] at hy'
  have hir : ir = 1 := by
    have := (mul_eq_zero.mp hy').resolve_right hy
    linear_combination -this
  have hx := h.r_x
  have hy := h.r_y
  rw [hir, one_mul] at hx hy
  exact Prod.ext hx hy

end Sum

/-- What the formulas compute on the cells of two points `P` and `Q`, with the
indicators of the points: nothing but `sumY` when the sum is the identity, and
otherwise the coordinates of the sum, each scaled by `sumZ`. -/
def Computes (P Q : Point) (p q : Fp × Fp) (ip iq : Fp) : Prop :=
  (P + Q = 0 ∧ sumX p q ip iq = 0 ∧ sumZ p q ip iq = 0 ∧ sumY p q ip iq ≠ 0) ∨
    (P + Q ≠ 0 ∧ sumZ p q ip iq ≠ 0 ∧
      sumX p q ip iq = (coords (P + Q)).1 * sumZ p q ip iq ∧
      sumY p q ip iq = (coords (P + Q)).2 * sumZ p q ip iq)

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

/-- The gate on cells that hold two points with the indicators of the points: the
result cells hold their sum. -/
theorem sound_of_points {r : Fp × Fp} {ir : Fp} {P Q : Point}
    (h : Constraints (coords P) (coords Q) r (indicator P) (indicator Q) ir) :
    r = coords (P + Q) := by
  rcases computes P Q with ⟨h0, -, hz, hy⟩ | ⟨-, hz, hx, hy⟩
  · rw [h0]
    exact result_of_eq_zero h hz hy
  · exact result_of_ne_zero h hz hx hy

/-- The gate `complete Pallas addition` establishes the contract of `add`. -/
theorem sound {p q r : Fp × Fp} {ip iq ir : Fp} (h : Constraints p q r ip iq ir) :
    Contract p q r := by
  obtain ⟨P, rfl, rfl⟩ := operand h.p_bool h.p_x h.p_y h.p_curve
  obtain ⟨Q, rfl, rfl⟩ := operand h.q_bool h.q_x h.q_y h.q_curve
  exact ⟨P, Q, rfl, rfl, sound_of_points h⟩

/-- The cells of a point and its indicator satisfy the constraints of an operand. -/
theorem operand_constraints (P : Point) :
    IsBool (indicator P) ∧ indicator P * (coords P).1 = 0 ∧ indicator P * (coords P).2 = 0 ∧
      (coords P).2 * (coords P).2 - (coords P).1 * (coords P).1 * (coords P).1
        - (1 - indicator P) * 5 = 0 := by
  by_cases hP : P = 0
  · subst hP
    rw [indicator_zero, coords_zero]
    exact ⟨isBool_iff.mpr (Or.inr rfl), by simp, by simp, by simp⟩
  · rw [indicator_of_ne_zero hP]
    have h : (coords P).2 ^ 2 = (coords P).1 ^ 3 + 5 := onCurve_coords hP
    exact ⟨isBool_iff.mpr (Or.inl rfl), by simp, by simp, by linear_combination h⟩

/-- The cells of any two points and of their sum satisfy the gate
`complete Pallas addition`, with the indicators that `add` assigns. There is no
exceptional case. -/
theorem assignment_constraints (P Q : Point) :
    Constraints (coords P) (coords Q) (coords (P + Q)) (indicator P) (indicator Q)
      (indicator (P + Q)) := by
  obtain ⟨pb, px, py, pc⟩ := operand_constraints P
  obtain ⟨qb, qx, qy, qc⟩ := operand_constraints Q
  obtain ⟨rb, rx, ry, -⟩ := operand_constraints (P + Q)
  rcases computes P Q with ⟨h0, hx, hz, -⟩ | ⟨h0, -, hx, hy⟩
  · have hi : indicator (P + Q) = 1 := by rw [h0, indicator_zero]
    refine ⟨pb, px, py, pc, qb, qx, qy, qc, rb, rx, ry, ?_, ?_, ?_⟩
    · rw [hz, mul_zero]
    · rw [hx, hz, mul_zero, sub_zero]
    · rw [hi, hz]
      ring
  · have hi := indicator_of_ne_zero h0
    refine ⟨pb, px, py, pc, qb, qx, qy, qc, rb, rx, ry, ?_, ?_, ?_⟩
    · rw [hi, zero_mul]
    · linear_combination hx
    · rw [hi]
      linear_combination hy

/-- The cells of any two points and of their sum satisfy the gate, with some
indicators: those of `assignment_constraints`. -/
theorem complete (P Q : Point) :
    ∃ ip iq ir : Fp, Constraints (coords P) (coords Q) (coords (P + Q)) ip iq ir :=
  ⟨_, _, _, assignment_constraints P Q⟩

end Halo2.Gadgets.Ecc.Add.Compact
