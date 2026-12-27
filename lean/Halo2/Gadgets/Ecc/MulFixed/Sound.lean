module

public import Mathlib.GroupTheory.OrderOfElement
public import Mathlib.Algebra.BigOperators.Intervals
import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Ecc.MulFixed.Defs
public import Halo2.Gadgets.Ecc.MulFixed.Common

/-!
# Fixed-base scalar multiplication: the rows determine the multiple

The lemmas of the proofs of `sound` of the three fixed-base scalar multiplications
of the ECC chip
(`halo2_gadgets/src/ecc/chip/mul_fixed.rs` and `mul_fixed/{full_width,base_field_elem,short}.rs`).
The arithmetic of the windows is in `Common.lean`. A row of
the gadget constrains its point by the polynomials of `Config::coords_check`:

- `x = L_w(k)`, where the fixed cells of the row hold the coefficients of the
  polynomial `L_w` that interpolates the `x`-coordinates of the eight points of the
  window (`compute_lagrange_coeffs`);
- `y^2 = x^3 + 5`, which leaves the sign of `y` open; and
- `y + z_w = u^2` for a witnessed `u` and a fixed `z_w`, which closes it, because
  `z_w` is chosen so that `y + z_w` is a square and `-y + z_w` is not, for each of the
  eight points (`find_zs_and_us`).

The points of the windows before the last are summed by incomplete additions
(`Config::add_incomplete`), which are sound because the running sum is `[s] B` with
`s` strictly between `0` and the scalar of the next window, and no multiple of `B`
by a positive integer less than the group order is the identity. The last window
is added by a complete addition.

This is a module of lemmas that the three instructions share, not the interface of a
gadget: those are `FullWidth.lean`, `BaseFieldElem.lean`, and `Short.lean`. The
definitions that their statements use are in `Defs.lean`: `WindowTable` states what
the argument needs of the fixed cells, a closed statement about constants, and `Rows`
and `CompleteAdd` are the constraints in the form of the chip's gates. Here,
`rows_sound` is what those constraints establish for a scalar whose windows the rows
use, and `forall_coeff` reads the eight coefficients of a row of a window table
given as literals (`Table.lean`). The file ends with the lemmas that recover a scalar
from range-checked three-bit windows and from a running sum, which the variants need.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The window table of a base -/

/-- A multiple of a point other than the identity, by a positive integer less than
the group order, is not the identity. -/
theorem zsmul_ne_zero_of_lt {B : Point} (hB : B ≠ 0) (order : q • B = 0) {m : ℤ}
    (h0 : 0 < m) (hm : m < q) : m • B ≠ 0 := fun h =>
  absurd (Int.le_of_dvd h0 ((zsmul_eq_zero_iff_dvd hB order).mp h)) (not_le.mpr hm)

/-- A statement about each of the eight coefficients of a window, from the eight. A
proof that reads the eight cells of a row from fields of their own names states what
they say by degree with it. -/
theorem forall_coeff {P : ℕ → Prop} (c0 : P 0) (c1 : P 1) (c2 : P 2) (c3 : P 3) (c4 : P 4)
    (c5 : P 5) (c6 : P 6) (c7 : P 7) : ∀ j : ℕ, j < 8 → P j
  | 0, _ => c0
  | 1, _ => c1
  | 2, _ => c2
  | 3, _ => c3
  | 4, _ => c4
  | 5, _ => c5
  | 6, _ => c6
  | 7, _ => c7
  | _ + 8, h => absurd h (by omega)

/-- A row of the gadget holds the point of its window, which is not the identity. -/
theorem windowRow_sound {m : ℕ} {B : Point} {coeff : ℕ → ℕ → Fp} {z : ℕ → Fp}
    (T : WindowTable m B coeff z) {w k : ℕ} (hw : w ≤ m) (hk : k < 8) {x y u : Fp}
    (hx : interp (coeff w) (k : Fp) = x) (hy : u * u - y - z w = 0)
    (hc : y * y - x * x * x - 5 = 0) :
    (x, y) = coords (windowScalar m w k • B) ∧ windowScalar m w k • B ≠ 0 := by
  have hx' : (coords (windowScalar m w k • B)).1 = x := (T.x w hw k hk).symm.trans hx
  have hne : windowScalar m w k • B ≠ 0 := by
    intro h0
    rw [h0] at hx'
    have hx0 : x = 0 := hx'.symm
    subst hx0
    exact not_isSquare_five ⟨y, by linear_combination -hc⟩
  refine ⟨?_, hne⟩
  have hon := onCurve_coords hne
  generalize hcd : coords (windowScalar m w k • B) = c at hx' hon
  obtain ⟨cx, cy⟩ := c
  simp only at hx'
  subst hx'
  simp only [OnCurve] at hon
  have hsq : (y - cy) * (y + cy) = 0 := by linear_combination hc - hon
  rcases mul_eq_zero.mp hsq with h | h
  · rw [sub_eq_zero.mp h]
  · exfalso
    have hns := T.nonsquare w hw k hk
    rw [hcd] at hns
    exact hns ⟨u, by linear_combination -hy - h⟩

/-! ## The windows of a scalar -/

/-- The scalar of a window exceeds the running sum before it by a positive integer
less than the group order. -/
theorem scalar_gap {S d p R : ℤ} (hb : 7 * S + 9 ≤ 9 * p) (hS : 0 ≤ S) (hd0 : 0 ≤ d)
    (hd : d ≤ 7) (hr : 9 * p < R) :
    0 < (d + 2) * p - S ∧ (d + 2) * p - S < R := by
  constructor <;> nlinarith

/-- Any `m` digits below `b` are the digits in radix `b` of a number below `b ^ m`. -/
theorem exists_digits (b : ℕ) (m : ℕ) : ∀ f : ℕ → ℕ, (∀ i, f i < b) →
    ∃ n, n < b ^ m ∧ ∀ i, i < m → n / b ^ i % b = f i := by
  induction m with
  | zero => exact fun f _ => ⟨0, by simp, fun i hi => absurd hi (Nat.not_lt_zero i)⟩
  | succ m ih =>
    intro f hf
    have hb : 0 < b := Nat.zero_lt_of_lt (hf 0)
    obtain ⟨n, hn, hd⟩ := ih (fun i => f (i + 1)) (fun i => hf (i + 1))
    refine ⟨f 0 + b * n, ?_, ?_⟩
    · have h1 : f 0 + b * n < b * (n + 1) := by
        have := hf 0
        rw [Nat.mul_succ]
        omega
      calc f 0 + b * n < b * (n + 1) := h1
        _ ≤ b * b ^ m := Nat.mul_le_mul_left b hn
        _ = b ^ (m + 1) := by rw [pow_succ, mul_comm]
    · intro i hi
      cases i with
      | zero =>
        simp only [pow_zero, Nat.div_one, Nat.add_mul_mod_self_left]
        exact Nat.mod_eq_of_lt (hf 0)
      | succ i =>
        rw [pow_succ', ← Nat.div_div_eq_div_mul, Nat.add_mul_div_left _ _ hb,
          Nat.div_eq_of_lt (hf 0), zero_add]
        exact hd i (Nat.lt_of_succ_lt_succ hi)

/-! ## The complete addition of the last window -/

/-- The gate `complete addition` on cells that hold two points: the output cells hold
their sum. -/
theorem CompleteAdd.sound {x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r : Fp}
    (h : CompleteAdd x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r) {P Q : Point}
    (hp : (x_p, y_p) = coords P) (hq : (x_q, y_q) = coords Q) :
    (x_r, y_r) = coords (P + Q) :=
  completeAdd_sound h.h1 h.h2 h.h3a h.h3b h.h3c h.h3d h.h4a h.h4b h.h5a h.h5b h.h6a h.h6b hp hq

/-! ## The accumulation -/

section Accumulation

variable {m : ℕ} {B : Point} {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {n : ℕ}
  {k x y u ax ay : ℕ → Fp}

/-- The running sum of the incomplete additions: at row `w`, from `1` to `m`, the
accumulator cells hold `[s] B` for `s` the sum of the scalars of the windows before
`w`, which is not the identity. -/
theorem accumulator_sound (T : WindowTable m B coeff zt) (order : q • B = 0) (hm : m ≤ 84)
    (h : Rows m coeff zt k x y u ax ay)
    (hk : ∀ w ≤ m, k w = ((n / 8 ^ w % 8 : ℕ) : Fp))
    (w : ℕ) (h1 : 1 ≤ w) (hwm : w ≤ m) :
    (ax w, ay w) = coords (partialScalar n w • B) ∧ partialScalar n w • B ≠ 0 := by
  have row : ∀ w ≤ m, (x w, y w) = coords (windowScalar m w (n / 8 ^ w % 8) • B) ∧
      windowScalar m w (n / 8 ^ w % 8) • B ≠ 0 := fun w hw =>
    windowRow_sound T hw (Nat.mod_lt _ (by norm_num)) (by rw [← hk w hw]; exact h.checkX w hw)
      (h.checkY w hw) (h.onCurve w hw)
  have hB : B ≠ 0 := by
    rintro rfl
    exact (row 0 (Nat.zero_le _)).2 (zsmul_zero _)
  induction w, h1 using Nat.le_induction with
  | base =>
    have h01 : windowScalar m 0 (n / 8 ^ 0 % 8) = (((n / 8 ^ 0 % 8 : ℕ) : ℤ) + 2) * 8 ^ 0 := by
      simp only [windowScalar, ite_eq_left (show 0 < m by omega)]
    rw [partialScalar_one, h.init.1, h.init.2, ← h01]
    exact row 0 (Nat.zero_le _)
  | succ w h1 ih =>
    obtain ⟨hacc, hacc0⟩ := ih (by omega)
    obtain ⟨hrow, hrow0⟩ := row w (by omega)
    have hws : windowScalar m w (n / 8 ^ w % 8) = (((n / 8 ^ w % 8 : ℕ) : ℤ) + 2) * 8 ^ w := by
      simp only [windowScalar, ite_eq_left (show w < m by omega)]
    have hne : x w ≠ ax w := by
      refine (incompleteAdd_x_ne_or_eq (h.addX w h1 (by omega)) hrow hacc).resolve_right ?_
      intro heq
      have hd : (windowScalar m w (n / 8 ^ w % 8) - partialScalar n w) • B = 0 := by
        rw [sub_zsmul, heq]
        exact add_neg_cancel _
      have hd7 : ((n / 8 ^ w % 8 : ℕ) : ℤ) ≤ 7 := by
        have := Nat.mod_lt (n / 8 ^ w) (by norm_num : 8 > 0)
        omega
      obtain ⟨hpos, hlt⟩ := scalar_gap (partialScalar_bound n w)
        (Finset.sum_nonneg fun j _ => by positivity) (Int.natCast_nonneg _) hd7
        (nine_mul_pow_lt (w := w) (by omega))
      rw [hws] at hd
      exact zsmul_ne_zero_of_lt hB order hpos hlt hd
    obtain ⟨hsum, hsum0⟩ :=
      incompleteAdd_sound (h.addX w h1 (by omega)) (h.addY w h1 (by omega)) hrow0 hacc0
        hrow hacc hne
    have he : partialScalar n (w + 1) • B =
        windowScalar m w (n / 8 ^ w % 8) • B + partialScalar n w • B := by
      rw [partialScalar_succ, hws, add_zsmul, add_comm]
    rw [he]
    exact ⟨hsum, hsum0⟩

/-- The rows and the last addition: when the windows of the rows are those of a
number `n` below `8 ^ (m + 1)`, the output cells of the complete addition of the
point of the last window to the accumulator hold `[n] B`. -/
theorem rows_sound (T : WindowTable m B coeff zt) (order : q • B = 0) (h1 : 1 ≤ m)
    (hm : m ≤ 84) (h : Rows m coeff zt k x y u ax ay)
    {lam alpha beta gamma delta x_r y_r : Fp}
    (hadd : CompleteAdd (x m) (y m) (ax m) (ay m) lam alpha beta gamma delta x_r y_r)
    (hn : n < 8 ^ (m + 1)) (hk : ∀ w ≤ m, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) :
    (x_r, y_r) = coords (n • B) := by
  obtain ⟨hacc, -⟩ := accumulator_sound T order hm h hk m h1 le_rfl
  obtain ⟨hrow, -⟩ := windowRow_sound T (w := m) (k := n / 8 ^ m % 8) le_rfl
    (Nat.mod_lt _ (by norm_num)) (by rw [← hk m le_rfl]; exact h.checkX m le_rfl)
    (h.checkY m le_rfl) (h.onCurve m le_rfl)
  have hsum := hadd.sound hrow hacc
  rwa [← add_zsmul, partialScalar_add_last hn, natCast_zsmul] at hsum

end Accumulation

/-! ## The constraint on the `x`-coordinate of a row -/

/-- The constraint that a gate states on the `x`-coordinate of a row, as halo2 expands
it, is that the row's polynomial at the window is the `x`-coordinate. -/
theorem interp_of_check {c : ℕ → Fp} {f0 f1 f2 f3 f4 f5 f6 f7 k x : Fp}
    (c0 : f0 = c 0) (c1 : f1 = c 1) (c2 : f2 = c 2) (c3 : f3 = c 3) (c4 : f4 = c 4)
    (c5 : f5 = c 5) (c6 : f6 = c 6) (c7 : f7 = c 7)
    (g : (0 : Fp) + 1 * f0 + 1 * k * f1 + 1 * k * k * f2 + 1 * k * k * k * f3
      + 1 * k * k * k * k * f4 + 1 * k * k * k * k * k * f5
      + 1 * k * k * k * k * k * k * f6 + 1 * k * k * k * k * k * k * k * f7 - x = 0) :
    interp c k = x := by
  subst c0 c1 c2 c3 c4 c5 c6 c7
  simp only [interp, Finset.sum_range_succ, Finset.sum_range_zero]
  linear_combination g

/-! ## Range constraints on windows -/

/-- A satisfied 2-bit range constraint holds a number less than 4. -/
theorem below_of_inRange_four {x : Fp} (g : InRange 4 x) : Below 4 x := by
  have g' : x * (((1 : ℕ) : Fp) - x) * (((2 : ℕ) : Fp) - x) * (((3 : ℕ) : Fp) - x) = 0 := by
    have g0 : rangeProduct x 3 = ((0 : ℕ) : Fp) := g
    rw [Nat.cast_zero] at g0
    exact g0
  simp only [mul_eq_zero, sub_eq_zero] at g'
  rcases g' with ((g | g) | g) | g
  · exact ⟨0, by decide, by rw [g, Nat.cast_zero]⟩
  · exact ⟨1, by decide, g.symm⟩
  · exact ⟨2, by decide, g.symm⟩
  · exact ⟨3, by decide, g.symm⟩

/-- A satisfied 3-bit range constraint holds a 3-bit window. -/
theorem below_of_inRange_eight {x : Fp} (g : InRange 8 x) : Below 8 x := by
  have g' : x * (((1 : ℕ) : Fp) - x) * (((2 : ℕ) : Fp) - x) * (((3 : ℕ) : Fp) - x) *
      (((4 : ℕ) : Fp) - x) * (((5 : ℕ) : Fp) - x) * (((6 : ℕ) : Fp) - x) *
      (((7 : ℕ) : Fp) - x) = 0 := by
    have g0 : rangeProduct x 7 = ((0 : ℕ) : Fp) := g
    rw [Nat.cast_zero] at g0
    exact g0
  simp only [mul_eq_zero, sub_eq_zero] at g'
  rcases g' with ((((((g | g) | g) | g) | g) | g) | g) | g
  · exact ⟨0, by decide, by rw [g, Nat.cast_zero]⟩
  · exact ⟨1, by decide, g.symm⟩
  · exact ⟨2, by decide, g.symm⟩
  · exact ⟨3, by decide, g.symm⟩
  · exact ⟨4, by decide, g.symm⟩
  · exact ⟨5, by decide, g.symm⟩
  · exact ⟨6, by decide, g.symm⟩
  · exact ⟨7, by decide, g.symm⟩

/-- Windows that are each below 8 are the digits in radix 8 of a number below
`8 ^ N`. -/
theorem exists_scalar_of_windows {k : ℕ → Fp} (N : ℕ) (hk : ∀ w < N, Below 8 (k w)) :
    ∃ n : ℕ, n < 8 ^ N ∧ ∀ w < N, k w = ((n / 8 ^ w % 8 : ℕ) : Fp) := by
  classical
  let f : ℕ → ℕ := fun w => if h : w < N then Classical.choose (hk w h) else 0
  have hf8 : ∀ w, f w < 8 := by
    intro w
    by_cases h : w < N
    · simp only [f, dite_eq_left h]
      exact (Classical.choose_spec (hk w h)).1
    · simp only [f, dite_eq_right h]
      norm_num
  obtain ⟨n, hn, hdig⟩ := exists_digits 8 N f hf8
  refine ⟨n, hn, fun w h => ?_⟩
  rw [hdig w h]
  simp only [f, dite_eq_left h]
  exact (Classical.choose_spec (hk w h)).2

/-- A number below `8 ^ N` is determined by the casts of its `N` windows. -/
theorem scalar_unique {N n n' : ℕ} (hn : n < 8 ^ N) (hn' : n' < 8 ^ N)
    (h : ∀ w < N, ((n / 8 ^ w % 8 : ℕ) : Fp) = ((n' / 8 ^ w % 8 : ℕ) : Fp)) : n = n' := by
  have hp : 8 < p := by unfold p; norm_num
  have hd : ∀ w < N, n / 8 ^ w % 8 = n' / 8 ^ w % 8 := fun w hw =>
    natCast_inj_of_lt (lt_trans (Nat.mod_lt _ (by norm_num)) hp)
      (lt_trans (Nat.mod_lt _ (by norm_num)) hp) (h w hw)
  rw [← Nat.mod_eq_of_lt hn, ← Nat.mod_eq_of_lt hn', ← sum_windows, ← sum_windows]
  exact Finset.sum_congr rfl fun w hw => by rw [hd w (Finset.mem_range.mp hw)]

/-! ## Running sums -/

/-- A running sum unrolled `j` steps: its start is the sum of `j` windows and the
rest. -/
theorem runningSum_unroll {zc : ℕ → Fp} {d : ℕ → ℕ} {N : ℕ}
    (hd : ∀ w, w < N → zc w - zc (w + 1) * 8 = (d w : Fp)) (j : ℕ) (hj : j ≤ N) :
    zc 0 = ((∑ w ∈ Finset.range j, d w * 8 ^ w : ℕ) : Fp) + zc j * 8 ^ j := by
  induction j with
  | zero => simp
  | succ j ih =>
    rw [ih (by omega), Finset.sum_range_succ]
    push_cast
    linear_combination (8 : Fp) ^ j * hd j (by omega)

/-- A running sum of `N` three-bit windows that ends at zero starts at a number below
`8 ^ N`, whose windows are those of the running sum. -/
theorem runningSum_sound {zc : ℕ → Fp} {N : ℕ}
    (hr : ∀ w, w < N → Below 8 (zc w - zc (w + 1) * 8)) (hz : zc N = 0) :
    ∃ n : ℕ, n < 8 ^ N ∧ zc 0 = (n : Fp) ∧
      ∀ w, w < N → zc w - zc (w + 1) * 8 = ((n / 8 ^ w % 8 : ℕ) : Fp) := by
  obtain ⟨n, hn, hw⟩ := exists_scalar_of_windows (k := fun w => zc w - zc (w + 1) * 8) N hr
  refine ⟨n, hn, ?_, hw⟩
  rw [runningSum_unroll hw N le_rfl, hz, zero_mul, add_zero, sum_windows, Nat.mod_eq_of_lt hn]

end Halo2.Gadgets.Ecc.MulFixed
