module

public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.AddIncomplete
public import Halo2.Gadgets.Ecc.Assignment
public import Halo2.Gadgets.Ecc.MulFixed.Common
public import Halo2.Gadgets.Utilities.RunningSum
import Mathlib.Tactic.LinearCombination

/-!
# Fixed-base scalar multiplication: the rows that the chip assigns

Lemmas for the proofs of `complete` of the three fixed-base scalar multiplications
(`Halo2.Gadgets.Ecc.MulFixed.FullWidth`, `BaseFieldElem`, and `Short`), which share
the rows of `Config::assign_region_inner` (`halo2_gadgets/src/ecc/chip/mul_fixed.rs`)
and the complete addition of the last window.

For a scalar `n` and a multiplication whose last window is window `m`, row `w` holds
the point `windowPoint m B n w` of its window (`rowX`, `rowY`), a square root `rowU`
of `y + z_w`, which the window table says exists, and the accumulator
`accPoint B n w = [partialScalar n w] B` (`accX`, `accY`). The lemmas `row_*` say
that these cells satisfy each field of `Rows`, `rows_complete` collects them, and
`ladder_complete` adds the complete addition of the last window, whose sum is
`[n] B`: the gate `complete addition` holds on the cells of any two points and of
their sum (`CompleteAdd.of_points`).

No incomplete addition of the rows meets an exceptional case. With `a` the scalar of
the window of row `w` and `S` the scalar of the accumulator, for `1 ≤ w ≤ 83`,
`0 < S < a` and `a + S` is less than the group order (`ladder_scalars`), so that
none of `[a] B`, `[S] B`, `[a - S] B`, and `[a + S] B` is the identity. The point of
the last window is `[k * 8^m - Σ_{j < m} 2 * 8^j] B`, whose scalar is negative for
`k = 0` and exceeds the group order for `m = 84` and `k ≥ 5`; it is never a multiple
of the order (`windowScalar_last_not_dvd`).

For a proof that a region of a circuit has its gates, `check_of_interp` is the
converse of `interp_of_check` of `Ecc/MulFixed/Sound.lean`, from the field `checkX`
of `Rows` to the constraint as halo2 expands it, and
`AddWitness.holds_of_completeAdd` restates `CompleteAdd` as the gate of `add`.

The windows of the two variants that derive them from a running sum are those of
`Halo2.Gadgets.Utilities.RunningSum.sums` in windows of three bits
(`sums_eight` in `Utilities/RunningSum/Assignment.lean`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The scalars of the windows and of the accumulator -/

/-- The scalar of a window before the last. -/
theorem windowScalar_of_lt {m w : ℕ} (h : w < m) (k : ℕ) :
    windowScalar m w k = ((k : ℤ) + 2) * 8 ^ w :=
  ite_eq_left h

/-- The sum of the offsets in closed form. -/
theorem seven_mul_offsetAcc (m : ℕ) : 7 * offsetAcc m = 2 * 8 ^ m - 2 := by
  induction m with
  | zero => simp [offsetAcc]
  | succ m ih =>
    have e : offsetAcc (m + 1) = offsetAcc m + 2 * 8 ^ m := Finset.sum_range_succ _ _
    rw [e, pow_succ]
    linear_combination ih

/-- The scalar of the accumulator is positive from row `1` on. -/
theorem partialScalar_pos (n : ℕ) {w : ℕ} (hw : 1 ≤ w) : 0 < partialScalar n w := by
  obtain ⟨v, rfl⟩ : ∃ v, w = v + 1 := ⟨w - 1, by omega⟩
  rw [partialScalar_succ]
  have h0 : 0 ≤ partialScalar n v := Finset.sum_nonneg fun j _ => by positivity
  have h1 : (0 : ℤ) < (((n / 8 ^ v % 8 : ℕ) : ℤ) + 2) * 8 ^ v := by positivity
  linarith

/-- Twice the largest scalar of a window before the last is less than the group
order. -/
theorem eighteen_mul_pow_lt {w : ℕ} (hw : w ≤ 83) : (18 : ℤ) * 8 ^ w < (q : ℕ) := by
  have hp : (8 : ℤ) ^ w ≤ 8 ^ 83 := pow_le_pow_right₀ (by norm_num) hw
  have hq : (18 : ℤ) * 8 ^ 83 < (q : ℕ) := by unfold q; norm_num
  linarith

/-- The scalar of a window before the last is positive and less than the group
order. -/
theorem windowScalar_bounds {w d : ℕ} (hw : w ≤ 83) (hd : d < 8) :
    0 < ((d : ℤ) + 2) * 8 ^ w ∧ ((d : ℤ) + 2) * 8 ^ w < (q : ℕ) := by
  have h9 := nine_mul_pow_lt hw
  have hN : (0 : ℤ) < 8 ^ w := by positivity
  have hd7 : (d : ℤ) + 2 ≤ 9 := by omega
  have hle : ((d : ℤ) + 2) * 8 ^ w ≤ 9 * 8 ^ w := mul_le_mul_of_nonneg_right hd7 hN.le
  exact ⟨by positivity, by linarith⟩

/-- The scalars of an incomplete addition: at row `w`, from `1` to `83`, the scalar
`S` of the accumulator is positive and less than the scalar `a` of the window, and
`a + S` is less than the group order. -/
theorem ladder_scalars (n : ℕ) {w d : ℕ} (hw1 : 1 ≤ w) (hw : w ≤ 83) (hd : d < 8) :
    0 < partialScalar n w ∧ 0 < ((d : ℤ) + 2) * 8 ^ w - partialScalar n w ∧
      ((d : ℤ) + 2) * 8 ^ w + partialScalar n w < (q : ℕ) := by
  have hS := partialScalar_pos n hw1
  have hb := partialScalar_bound n w
  have hq := eighteen_mul_pow_lt hw
  have hN : (0 : ℤ) < 8 ^ w := by positivity
  have hd0 : (0 : ℤ) ≤ (d : ℤ) * 8 ^ w := by positivity
  have hd7 : (d : ℤ) ≤ 7 := by omega
  have hdN : (d : ℤ) * 8 ^ w ≤ 7 * 8 ^ w := mul_le_mul_of_nonneg_right hd7 hN.le
  refine ⟨hS, ?_, ?_⟩ <;> linarith

/-- The scalar of the last window is not a multiple of the group order, for any value
of the window. -/
theorem windowScalar_last_not_dvd {m d : ℕ} (h1 : 1 ≤ m) (hm : m ≤ 84) (hd : d < 8) :
    ¬((q : ℕ) : ℤ) ∣ windowScalar m m d := by
  have hA := seven_mul_offsetAcc m
  have hN8 : (8 : ℤ) ≤ 8 ^ m := by
    calc (8 : ℤ) = 8 ^ 1 := by norm_num
      _ ≤ 8 ^ m := pow_le_pow_right₀ (by norm_num) h1
  have hN84 : (8 : ℤ) ^ m ≤ 8 ^ 84 := pow_le_pow_right₀ (by norm_num) hm
  have q1 : (4 : ℤ) * 8 ^ 84 < (q : ℕ) := by unfold q; norm_num
  have q2 : 7 * ((q : ℕ) : ℤ) < 33 * 8 ^ 84 := by unfold q; norm_num
  have q3 : (7 : ℤ) * 8 ^ 84 < 2 * (q : ℕ) := by unfold q; norm_num
  have hd7 : (d : ℤ) ≤ 7 := by omega
  have hN : (0 : ℤ) < 8 ^ m := by positivity
  simp only [windowScalar, lt_irrefl, ite_false]
  apply not_dvd_of_between
  rcases Nat.eq_zero_or_pos d with rfl | hpos
  · right
    left
    simp only [Nat.cast_zero, zero_mul, zero_sub]
    constructor <;> linarith
  · have hd1 : (1 : ℤ) ≤ d := by omega
    have lo : (8 : ℤ) ^ m ≤ d * 8 ^ m := le_mul_of_one_le_left hN.le hd1
    by_cases hc : m ≤ 83 ∨ d ≤ 4
    · left
      have hi : (d : ℤ) * 8 ^ m < (q : ℕ) := by
        rcases hc with hc | hc
        · have h9 := nine_mul_pow_lt hc
          have h7 : (d : ℤ) * 8 ^ m ≤ 7 * 8 ^ m := mul_le_mul_of_nonneg_right hd7 hN.le
          linarith
        · have h4 : (d : ℤ) ≤ 4 := by omega
          have h44 : (d : ℤ) * 8 ^ m ≤ 4 * 8 ^ 84 := mul_le_mul h4 hN84 hN.le (by norm_num)
          linarith
      constructor <;> linarith
    · right
      right
      obtain rfl : m = 84 := by omega
      have h5 : (5 : ℤ) ≤ d := by omega
      have l5 : 5 * (8 : ℤ) ^ 84 ≤ d * 8 ^ 84 := mul_le_mul_of_nonneg_right h5 hN.le
      have u7 : (d : ℤ) * 8 ^ 84 ≤ 7 * 8 ^ 84 := mul_le_mul_of_nonneg_right hd7 hN.le
      constructor <;> linarith

/-! ## The complete addition of the last window -/

/-- The gate `complete addition` on the cells of any two points and of their sum, with
the slope and the inverses that `add` assigns. -/
theorem CompleteAdd.assignment (P Q : Point) :
    CompleteAdd (coords P).1 (coords P).2 (coords Q).1 (coords Q).2
      (Add.lambda (coords P) (coords Q)) (Add.alpha (coords P) (coords Q))
      (Add.beta (coords P)) (Add.gamma (coords Q)) (Add.delta (coords P) (coords Q))
      (coords (P + Q)).1 (coords (P + Q)).2 :=
  let h := Add.assignment_constraints P Q
  ⟨h.c1, h.c2, h.c3a, h.c3b, h.c3c, h.c3d, h.c4a, h.c4b, h.c5a, h.c5b, h.c6a, h.c6b⟩

/-- The gate `complete addition` on the cells of any two points and of their sum, with
some slope and inverses: those of `CompleteAdd.assignment`. -/
theorem CompleteAdd.of_points (P Q : Point) :
    ∃ lam alpha beta gamma delta : Fp,
      CompleteAdd (coords P).1 (coords P).2 (coords Q).1 (coords Q).2 lam alpha beta gamma
        delta (coords (P + Q)).1 (coords (P + Q)).2 :=
  ⟨_, _, _, _, _, CompleteAdd.assignment P Q⟩

/-! ## The rows -/

/-- The point of window `w` of the scalar `n`, in a multiplication of the base `B`
whose last window is window `m`. -/
def windowPoint (m : ℕ) (B : Point) (n w : ℕ) : Point :=
  windowScalar m w (n / 8 ^ w % 8) • B

/-- The accumulator at row `w`: the sum of the points of the windows before `w`. -/
def accPoint (B : Point) (n w : ℕ) : Point := partialScalar n w • B

/-- The cell `x_p` of row `w`: the `x`-coordinate of the point of the window. -/
def rowX (m : ℕ) (B : Point) (n w : ℕ) : Fp := (coords (windowPoint m B n w)).1

/-- The cell `y_p` of row `w`: the `y`-coordinate of the point of the window. -/
def rowY (m : ℕ) (B : Point) (n w : ℕ) : Fp := (coords (windowPoint m B n w)).2

/-- The cell `u` of row `w`, for the fixed cells `zt`: a square root of `y_p + z_w`. -/
noncomputable def rowU (m : ℕ) (B : Point) (zt : ℕ → Fp) (n w : ℕ) : Fp :=
  sqrtOf (rowY m B n w + zt w)

/-- The cell `x_qr` of row `w`: the `x`-coordinate of the accumulator. -/
def accX (B : Point) (n w : ℕ) : Fp := (coords (accPoint B n w)).1

/-- The cell `y_qr` of row `w`: the `y`-coordinate of the accumulator. -/
def accY (B : Point) (n w : ℕ) : Fp := (coords (accPoint B n w)).2

section Rows

variable {m : ℕ} {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {n : ℕ}

/-- The point of a window is not the identity. -/
theorem windowPoint_ne_zero (T : WindowTable m B coeff zt) (order : q • B = 0) (h1 : 1 ≤ m)
    (hm : m ≤ 84) {w : ℕ} (hw : w ≤ m) : windowPoint m B n w ≠ 0 := by
  intro h
  have hdvd : ((q : ℕ) : ℤ) ∣ windowScalar m w (n / 8 ^ w % 8) :=
    (zsmul_eq_zero_iff_dvd T.base_ne_zero order).mp h
  have hd : n / 8 ^ w % 8 < 8 := Nat.mod_lt _ (by norm_num)
  rcases Nat.lt_or_ge w m with hlt | hge
  · rw [windowScalar_of_lt hlt] at hdvd
    exact not_dvd_of_between (Or.inl (windowScalar_bounds (by omega) hd)) hdvd
  · obtain rfl : w = m := by omega
    exact windowScalar_last_not_dvd h1 hm hd hdvd

/-- The accumulator after a window before the last is the point of the window added
to the accumulator before it. -/
theorem accPoint_succ {w : ℕ} (hw : w < m) :
    accPoint B n (w + 1) = windowPoint m B n w + accPoint B n w := by
  unfold accPoint windowPoint
  rw [partialScalar_succ, windowScalar_of_lt hw, add_zsmul]
  exact add_comm _ _

/-- The points of the last window and of the accumulator beside it sum to `[n] B`. -/
theorem windowPoint_add_accPoint (hn : n < 8 ^ (m + 1)) :
    windowPoint m B n m + accPoint B n m = n • B := by
  unfold windowPoint accPoint
  rw [← add_zsmul, partialScalar_add_last hn, natCast_zsmul]

/-- "check x" of row `w`, for a window cell that holds the window of `n`. -/
theorem row_checkX (T : WindowTable m B coeff zt) {w : ℕ} (hw : w ≤ m) {k : ℕ → Fp}
    (hk : k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) : interp (coeff w) (k w) = rowX m B n w := by
  rw [hk]
  exact T.x w hw _ (Nat.mod_lt _ (by norm_num))

/-- "check y" of row `w`. -/
theorem row_checkY (T : WindowTable m B coeff zt) {w : ℕ} (hw : w ≤ m) :
    rowU m B zt n w * rowU m B zt n w - rowY m B n w - zt w = 0 := by
  have h : rowU m B zt n w * rowU m B zt n w = rowY m B n w + zt w :=
    sqrtOf_mul_self (T.square w hw (n / 8 ^ w % 8) (Nat.mod_lt _ (by norm_num)))
  linear_combination h

/-- "on-curve" of row `w`. -/
theorem row_onCurve (T : WindowTable m B coeff zt) (order : q • B = 0) (h1 : 1 ≤ m)
    (hm : m ≤ 84) {w : ℕ} (hw : w ≤ m) :
    rowY m B n w * rowY m B n w - rowX m B n w * rowX m B n w * rowX m B n w - 5 = 0 := by
  have h : OnCurve (rowX m B n w, rowY m B n w) :=
    onCurve_coords (windowPoint_ne_zero T order h1 hm hw)
  simp only [OnCurve] at h
  linear_combination h

/-- The accumulator starts as the point of window `0`. -/
theorem row_init (h1 : 1 ≤ m) :
    accX B n 1 = rowX m B n 0 ∧ accY B n 1 = rowY m B n 0 := by
  have e : accPoint B n 1 = windowPoint m B n 0 := by
    unfold accPoint windowPoint
    rw [partialScalar_one, windowScalar_of_lt (show 0 < m by omega)]
  unfold accX accY rowX rowY
  rw [e]
  exact ⟨rfl, rfl⟩

/-- The gate `incomplete addition` of row `w`, from `1` to `m - 1`: no exceptional
case arises. -/
theorem row_add (T : WindowTable m B coeff zt) (order : q • B = 0) (hm : m ≤ 84) {w : ℕ}
    (hw1 : 1 ≤ w) (hw : w < m) :
    AddIncomplete.Constraints (rowX m B n w, rowY m B n w) (accX B n w, accY B n w)
      (accX B n (w + 1), accY B n (w + 1)) := by
  obtain ⟨hS, hgap, hsum⟩ :=
    ladder_scalars n hw1 (show w ≤ 83 by omega) (Nat.mod_lt (n / 8 ^ w) (by norm_num : 0 < 8))
  obtain ⟨hP0, hQ0, hne, hneg⟩ := zsmul_add_exceptions T.base_ne_zero order hS hgap hsum
  have h := AddIncomplete.complete hP0 hQ0 hne hneg
  have e : accPoint B n (w + 1) =
      ((((n / 8 ^ w % 8 : ℕ) : ℤ) + 2) * 8 ^ w) • B + partialScalar n w • B := by
    rw [accPoint_succ hw, windowPoint, windowScalar_of_lt hw, accPoint]
  have eP : windowPoint m B n w = ((((n / 8 ^ w % 8 : ℕ) : ℤ) + 2) * 8 ^ w) • B := by
    rw [windowPoint, windowScalar_of_lt hw]
  unfold rowX rowY accX accY
  rw [e, eP]
  exact h

/-- The rows that the chip assigns for the scalar `n` satisfy `Rows`, for window
cells that hold the windows of `n`. -/
theorem rows_complete (T : WindowTable m B coeff zt) (order : q • B = 0) (h1 : 1 ≤ m)
    (hm : m ≤ 84) {k : ℕ → Fp} (hk : ∀ w ≤ m, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) :
    Rows m coeff zt k (rowX m B n) (rowY m B n) (rowU m B zt n) (accX B n) (accY B n) where
  checkX w hw := row_checkX T hw (hk w hw)
  checkY _ hw := row_checkY T hw
  onCurve _ hw := row_onCurve T order h1 hm hw
  init := row_init h1
  addX _ hw1 hw := (row_add T order hm hw1 hw).x_r
  addY _ hw1 hw := (row_add T order hm hw1 hw).y_r

/-- The complete addition of the point of the last window to the accumulator, for a
number `n` below `8 ^ (m + 1)`: its output cells hold `[n] B`. -/
theorem lastAdd_complete (hn : n < 8 ^ (m + 1)) :
    ∃ lam alpha beta gamma delta : Fp,
      CompleteAdd (rowX m B n m) (rowY m B n m) (accX B n m) (accY B n m) lam alpha beta gamma
        delta (coords (n • B)).1 (coords (n • B)).2 := by
  have h := CompleteAdd.of_points (windowPoint m B n m) (accPoint B n m)
  rw [windowPoint_add_accPoint hn] at h
  exact h

/-- The rows and the last addition are complete: for a base of the group's order
whose window table the fixed cells hold, a number `n` below `8 ^ (m + 1)`, and window
cells that hold the windows of `n`, there are cells that satisfy `Rows` and
`CompleteAdd` and whose output is `[n] B`. No incomplete addition meets an
exceptional case. -/
theorem ladder_complete (T : WindowTable m B coeff zt) (order : q • B = 0) (h1 : 1 ≤ m)
    (hm : m ≤ 84) (hn : n < 8 ^ (m + 1)) {k : ℕ → Fp}
    (hk : ∀ w ≤ m, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) :
    ∃ (x y u ax ay : ℕ → Fp) (lam alpha beta gamma delta : Fp),
      Rows m coeff zt k x y u ax ay ∧
      CompleteAdd (x m) (y m) (ax m) (ay m) lam alpha beta gamma delta
        (coords (n • B)).1 (coords (n • B)).2 := by
  obtain ⟨lam, alpha, beta, gamma, delta, hadd⟩ := lastAdd_complete (B := B) hn
  exact ⟨rowX m B n, rowY m B n, rowU m B zt n, accX B n, accY B n, lam, alpha, beta, gamma,
    delta, rows_complete T order h1 hm hk, hadd⟩

end Rows

/-! ## The gates of a region from the constraints -/

/-- That the row's polynomial at the window is the `x`-coordinate is the constraint
that a gate states on the `x`-coordinate of a row, as halo2 expands it, over cells
that hold the coefficients of the row: the converse of `interp_of_check`. -/
theorem check_of_interp {c : ℕ → Fp} {f0 f1 f2 f3 f4 f5 f6 f7 k x : Fp}
    (c0 : f0 = c 0) (c1 : f1 = c 1) (c2 : f2 = c 2) (c3 : f3 = c 3) (c4 : f4 = c 4)
    (c5 : f5 = c 5) (c6 : f6 = c 6) (c7 : f7 = c 7) (h : interp c k = x) :
    (0 : Fp) + 1 * f0 + 1 * k * f1 + 1 * k * k * f2 + 1 * k * k * k * f3
      + 1 * k * k * k * k * f4 + 1 * k * k * k * k * k * f5
      + 1 * k * k * k * k * k * k * f6 + 1 * k * k * k * k * k * k * k * f7 - x = 0 := by
  subst c0 c1 c2 c3 c4 c5 c6 c7
  simp only [interp, Finset.sum_range_succ, Finset.sum_range_zero] at h
  linear_combination h

/-- The gate `complete addition` in the form of `CompleteAdd` is the gate of `add`
with the cells beside it. -/
theorem _root_.Halo2.Gadgets.Ecc.AddWitness.holds_of_completeAdd
    {x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r : Fp}
    (h : CompleteAdd x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r) :
    AddWitness.Holds ⟨lam, alpha, beta, gamma, delta⟩ (x_p, y_p) (x_q, y_q) (x_r, y_r) :=
  ⟨h.h1, h.h2, h.h3a, h.h3b, h.h3c, h.h3d, h.h4a, h.h4b, h.h5a, h.h5b, h.h6a, h.h6b⟩

end Halo2.Gadgets.Ecc.MulFixed
