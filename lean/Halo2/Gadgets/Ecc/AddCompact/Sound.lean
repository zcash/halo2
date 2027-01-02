module

public import Halo2.Gadgets.Ecc.AddCompact.Lemmas
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Compact complete addition: the lemmas of `sound`

Each is stated over the fields of `Constraints` that it reads. An operand of the gate
holds a point, with the indicator of the point (`operand`). The result cells hold the
coordinates of the sum when `sumZ` is not zero (`result_of_ne_zero`), and the identity
when `sumZ` is zero and `sumY` is not (`result_of_eq_zero`). `sound_of_points`
combines them for the cells of two points.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddCompact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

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
theorem result_of_ne_zero {ip iq : Fp} (h_rz : ir * sumZ p q ip iq = 0)
    (h_x : sumX p q ip iq - r.1 * sumZ p q ip iq = 0)
    (h_y : (1 - ir) * sumY p q ip iq - r.2 * sumZ p q ip iq = 0) {x y : Fp}
    (hz : sumZ p q ip iq ≠ 0) (hx : sumX p q ip iq = x * sumZ p q ip iq)
    (hy : sumY p q ip iq = y * sumZ p q ip iq) : r = (x, y) := by
  have hir : ir = 0 := (mul_eq_zero.mp h_rz).resolve_right hz
  refine Prod.ext (mul_right_cancel₀ hz ?_) (mul_right_cancel₀ hz ?_)
  · linear_combination hx - h_x
  · have hy' := h_y
    rw [hir] at hy'
    linear_combination hy - hy'

/-- The result of the gate when `sumZ` is zero and `sumY` is not. -/
theorem result_of_eq_zero {ip iq : Fp} (h_rx : ir * r.1 = 0) (h_ry : ir * r.2 = 0)
    (h_y : (1 - ir) * sumY p q ip iq - r.2 * sumZ p q ip iq = 0)
    (hz : sumZ p q ip iq = 0) (hy : sumY p q ip iq ≠ 0) : r = (0, 0) := by
  have hy' := h_y
  rw [hz, mul_zero, sub_zero] at hy'
  have hir : ir = 1 := by
    have := (mul_eq_zero.mp hy').resolve_right hy
    linear_combination -this
  have hx := h_rx
  have hy := h_ry
  rw [hir, one_mul] at hx hy
  exact Prod.ext hx hy

end Sum

/-- The gate on cells that hold two points with the indicators of the points: the
result cells hold their sum. -/
theorem sound_of_points {r : Fp × Fp} {ir : Fp} {P Q : Point}
    (h_rx : ir * r.1 = 0) (h_ry : ir * r.2 = 0)
    (h_rz : ir * sumZ (coords P) (coords Q) (indicator P) (indicator Q) = 0)
    (h_x : sumX (coords P) (coords Q) (indicator P) (indicator Q)
      - r.1 * sumZ (coords P) (coords Q) (indicator P) (indicator Q) = 0)
    (h_y : (1 - ir) * sumY (coords P) (coords Q) (indicator P) (indicator Q)
      - r.2 * sumZ (coords P) (coords Q) (indicator P) (indicator Q) = 0) :
    r = coords (P + Q) := by
  rcases computes P Q with ⟨h0, -, hz, hy⟩ | ⟨-, hz, hx, hy⟩
  · rw [h0]
    exact result_of_eq_zero h_rx h_ry h_y hz hy
  · exact result_of_ne_zero h_rz h_x h_y hz hx hy

end Halo2.Gadgets.Ecc.AddCompact
