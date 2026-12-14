module

public import Halo2.Gadgets.Ecc.Sound
public import Halo2.Gadgets.Ecc.MulFixed.Table

/-!
# A certificate that a literal table is the window table of a base

`check c m t` decides `IsWindowTable m B t` for a base given by its coordinates, from
a certificate `c` that holds what the decision needs and the table does not: the
multiples of the base that the rows interpolate, the slope of every addition that
derives one multiple from another, a square root of each `y + z`, and a square root of
each `5 * (z - y)`. Every equation it evaluates is over natural numbers below `p`, without
an inversion or an exponentiation, so the kernel evaluates it. `isWindowTable` is its
soundness: a certificate that passes proves `IsWindowTable` of the point `pt c.base`.

The multiples are derived as the chip's table is laid out
(`halo2_gadgets/src/ecc/chip/constants.rs`). With `T w = [8^w] B`, window `w` below
the last holds `[k + 2] T w` for `k < 8`: the double of `T w`, then seven additions of
`T w`, of which the seventh result but one is `T (w + 1)`. The last window `m` holds
`[k] T m - [offsetAcc m] B`: the negation of the sum of the first entries of the
windows below, then seven additions of `T m`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.Cert
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## Points given by natural numbers -/

/-- Coordinates below `p` that satisfy the curve equation. -/
def onCurve (a : ℕ × ℕ) : Bool :=
  decide (a.1 < p) && decide (a.2 < p) && (a.2 * a.2 % p == (a.1 * a.1 * a.1 + 5) % p)

/-- The coordinates of a point that `onCurve` accepts are below `p`. -/
theorem lt_of_onCurve {a : ℕ × ℕ} (h : onCurve a = true) : a.1 < p ∧ a.2 < p := by
  simp only [onCurve, Bool.and_eq_true, decide_eq_true_eq] at h
  exact ⟨h.1.1, h.1.2⟩

/-- Numbers equal modulo `p` are equal in the base field. -/
theorem cast_eq_of_mod_eq {x y : ℕ} (h : x % p = y % p) : (x : Fp) = (y : Fp) :=
  (ZMod.natCast_eq_natCast_iff' x y p).mpr h

/-- Different numbers below `p` are different in the base field. -/
theorem cast_ne_of_ne {x y : ℕ} (hx : x < p) (hy : y < p) (h : x ≠ y) : (x : Fp) ≠ (y : Fp) := by
  intro e
  have e' := (ZMod.natCast_eq_natCast_iff' x y p).mp e
  rw [Nat.mod_eq_of_lt hx, Nat.mod_eq_of_lt hy] at e'
  exact h e'

/-- `p` is zero in the base field. -/
theorem cast_p : ((p : ℕ) : Fp) = 0 := ZMod.natCast_self p

/-- Coordinates that `onCurve` accepts satisfy the curve equation in the base field. -/
theorem onCurve_cast {a : ℕ × ℕ} (h : onCurve a = true) : OnCurve ((a.1 : Fp), (a.2 : Fp)) := by
  simp only [onCurve, Bool.and_eq_true, beq_iff_eq] at h
  have e := cast_eq_of_mod_eq h.2
  push_cast at e
  unfold OnCurve
  linear_combination e

/-- The point with the coordinates `a`, and the identity if they are not on the
curve. -/
def pt (a : ℕ × ℕ) : Point :=
  if h : onCurve a = true then ⟨a.1, a.2, Or.inl ((onCurve_iff _).mpr (onCurve_cast h))⟩ else 0

/-- The point of coordinates that `onCurve` accepts has those coordinates. -/
theorem coords_pt {a : ℕ × ℕ} (h : onCurve a = true) :
    coords (pt a) = ((a.1 : Fp), (a.2 : Fp)) := by
  unfold pt
  rw [dite_eq_left_of_eq_true (eq_true h)]
  rfl

/-- The point of coordinates that `onCurve` accepts is not the identity. -/
theorem pt_ne_zero {a : ℕ × ℕ} (h : onCurve a = true) : pt a ≠ 0 := by
  intro e
  have e' := congrArg coords e
  rw [coords_pt h, coords_zero] at e'
  exact not_onCurve_zero (e' ▸ onCurve_cast h)

/-- A point with the coordinates `a` is `pt a`. -/
theorem eq_pt {a : ℕ × ℕ} {R : Point} (h : onCurve a = true)
    (e : coords R = ((a.1 : Fp), (a.2 : Fp))) : R = pt a :=
  coords_injective (e.trans (coords_pt h).symm)

/-! ## One addition, with its slope -/

/-- `c` is the sum of `a` and `b`, which have different `x`-coordinates, on the line
of slope `l`. -/
def chord (a b c : ℕ × ℕ) (l : ℕ) : Bool :=
  (a.1 != b.1) && (l * (b.1 + p - a.1) % p == (b.2 + p - a.2) % p) &&
    (c.1 == (l * l + 2 * p - a.1 - b.1) % p) && (c.2 == (l * (a.1 + p - c.1) + p - a.2) % p)

/-- `c` is the double of `a`, on the tangent of slope `l`. -/
def tangent (a c : ℕ × ℕ) (l : ℕ) : Bool :=
  (l * (2 * a.2) % p == 3 * a.1 * a.1 % p) &&
    (c.1 == (l * l + 2 * p - a.1 - a.1) % p) && (c.2 == (l * (a.1 + p - c.1) + p - a.2) % p)

/-- The subtraction that `chord` and `tangent` compute with natural numbers is the
subtraction in the base field. -/
theorem cast_add_p_sub {x y : ℕ} (hy : y < p) : ((x + p - y : ℕ) : Fp) = (x : Fp) - (y : Fp) := by
  rw [Nat.cast_sub (by omega), Nat.cast_add, cast_p]
  ring

/-- The double subtraction that `chord` and `tangent` compute with natural numbers is
the subtraction in the base field. -/
theorem cast_add_two_p_sub {x y z : ℕ} (hy : y < p) (hz : z < p) :
    ((x + 2 * p - y - z : ℕ) : Fp) = (x : Fp) - (y : Fp) - (z : Fp) := by
  rw [Nat.cast_sub (by omega), Nat.cast_sub (by omega), Nat.cast_add, Nat.cast_mul, cast_p]
  ring

/-- A number that is another modulo `p` is equal to it in the base field. -/
theorem cast_of_eq_mod {x y : ℕ} (h : x = y % p) : (x : Fp) = (y : Fp) := by
  rw [h]
  exact ZMod.natCast_mod y p

/-- When `chord` accepts, the point of `c` is the sum of the points of `a` and `b`. -/
theorem chord_sound {a b c : ℕ × ℕ} {l : ℕ} (ha : onCurve a = true) (hb : onCurve b = true)
    (hc : onCurve c = true) (h : chord a b c l = true) : pt a + pt b = pt c := by
  simp only [chord, Bool.and_eq_true, bne_iff_ne, beq_iff_eq, ne_eq] at h
  obtain ⟨⟨⟨hne, hl⟩, hx⟩, hy⟩ := h
  obtain ⟨ha1, ha2⟩ := lt_of_onCurve ha
  obtain ⟨hb1, hb2⟩ := lt_of_onCurve hb
  obtain ⟨hc1, -⟩ := lt_of_onCurve hc
  have hne' : (a.1 : Fp) ≠ (b.1 : Fp) := cast_ne_of_ne ha1 hb1 hne
  have el := cast_eq_of_mod_eq hl
  rw [Nat.cast_mul, cast_add_p_sub ha1, cast_add_p_sub ha2] at el
  have ex := cast_of_eq_mod hx
  rw [cast_add_two_p_sub ha1 hb1, Nat.cast_mul] at ex
  have ey := cast_of_eq_mod hy
  rw [cast_add_p_sub ha2, Nat.cast_mul, cast_add_p_sub hc1] at ey
  have hd : ((b.1 : Fp) - (a.1 : Fp)) ≠ 0 := sub_ne_zero.mpr (Ne.symm hne')
  have hs : ((b.2 : Fp) - (a.2 : Fp)) / ((b.1 : Fp) - (a.1 : Fp)) = (l : Fp) := by
    rw [div_eq_iff hd]
    exact el.symm
  refine eq_pt hc ?_
  have hx : (coords (pt a)).1 ≠ (coords (pt b)).1 := by
    rw [coords_pt ha, coords_pt hb]
    exact hne'
  rw [coords_add_chord (pt_ne_zero ha) (pt_ne_zero hb) hx, coords_pt ha, coords_pt hb]
  simp only [hs, lineSum]
  refine Prod.ext ?_ ?_
  · simp only
    linear_combination -ex
  · simp only
    linear_combination -ey + (l : Fp) * ex

/-- When `tangent` accepts, the point of `c` is the double of the point of `a`. -/
theorem tangent_sound {a c : ℕ × ℕ} {l : ℕ} (ha : onCurve a = true) (hc : onCurve c = true)
    (h : tangent a c l = true) : pt a + pt a = pt c := by
  simp only [tangent, Bool.and_eq_true, beq_iff_eq] at h
  obtain ⟨⟨hl, hx⟩, hy⟩ := h
  obtain ⟨ha1, ha2⟩ := lt_of_onCurve ha
  obtain ⟨hc1, -⟩ := lt_of_onCurve hc
  have el := cast_eq_of_mod_eq hl
  push_cast at el
  have ex := cast_of_eq_mod hx
  rw [cast_add_two_p_sub ha1 ha1, Nat.cast_mul] at ex
  have ey := cast_of_eq_mod hy
  rw [cast_add_p_sub ha2, Nat.cast_mul, cast_add_p_sub hc1] at ey
  have hd : (2 : Fp) * (a.2 : Fp) ≠ 0 :=
    mul_ne_zero two_ne_zero (y_ne_zero_of_onCurve (onCurve_cast ha))
  have hs : 3 * (a.1 : Fp) ^ 2 / (2 * (a.2 : Fp)) = (l : Fp) := by
    rw [div_eq_iff hd]
    linear_combination -el
  refine eq_pt hc ?_
  rw [coords_add_tangent (pt_ne_zero ha), coords_pt ha]
  simp only [hs, lineSum]
  refine Prod.ext ?_ ?_
  · simp only
    linear_combination -ex
  · simp only
    linear_combination -ey + (l : Fp) * ex

/-! ## The certificate -/

/-- What `check` needs besides the table, for a multiplication whose last window is
window `m`. Each list is indexed by window, and then by the value `k` of the window. -/
structure _root_.Halo2.Gadgets.Ecc.MulFixed.Cert where
  /-- The coordinates of the base `B`. -/
  base : ℕ × ℕ
  /-- `[windowScalar m w k] B`. -/
  points : List (List (ℕ × ℕ))
  /-- The slope of the line that derives each point: the tangent at `[8^w] B` for
  `k = 0` in a window below the last, and otherwise the chord through the point
  before it and `[8^w] B`. The entry for `k = 0` of the last window is not read. -/
  slopes : List (List ℕ)
  /-- `[offsetAcc w] B`, read for `2 ≤ w ≤ m`. -/
  sums : List (ℕ × ℕ)
  /-- The slope of the chord that derives `sums[w + 1]`, read for `1 ≤ w < m`. -/
  sumSlopes : List ℕ
  /-- A square root of `y + z` for each point. -/
  roots : List (List ℕ)
  /-- A square root of `5 * (z - y)` for each point. -/
  nonRoots : List (List ℕ)

variable (c : MulFixed.Cert)

/-- The point of window `w` for the value `k`. -/
def point (w k : ℕ) : ℕ × ℕ := (c.points.getD w []).getD k (0, 0)

/-- The slope that derives `point c w k`. -/
def slope (w k : ℕ) : ℕ := (c.slopes.getD w []).getD k 0

/-- `[8^w] B`: the base, and then the point for `k = 6` of the window below. -/
def power : ℕ → ℕ × ℕ
  | 0 => c.base
  | w + 1 => point c w 6

/-- `[offsetAcc w] B` for `1 ≤ w`. -/
def sum (w : ℕ) : ℕ × ℕ := if w = 1 then point c 0 0 else c.sums.getD w (0, 0)

/-- `f` holds of every number below `n`. -/
def all (n : ℕ) (f : ℕ → Bool) : Bool := (List.range n).all f

/-- `all n f` is the proposition that `f` holds of every number below `n`. -/
theorem all_eq_true {n : ℕ} {f : ℕ → Bool} : all n f = true ↔ ∀ i < n, f i = true := by
  simp [all]

/-- The points of the certificate are the multiples of the base that the windows of a
multiplication hold. -/
def checkPoints (m : ℕ) : Bool :=
  decide (1 ≤ m) && onCurve c.base &&
    all (m + 1) (fun w => all 8 fun k => onCurve (point c w k)) &&
    all m (fun w => tangent (power c w) (point c w 0) (slope c w 0)) &&
    all (m + 1) (fun w => all 7 fun k =>
      chord (point c w k) (power c w) (point c w (k + 1)) (slope c w (k + 1))) &&
    all m (fun w => onCurve (sum c (w + 1))) &&
    all m (fun w => w == 0 ||
      chord (sum c w) (point c w 0) (sum c (w + 1)) (c.sumSlopes.getD w 0)) &&
    (point c m 0 == ((sum c m).1, (p - (sum c m).2) % p))

/-- A row of the table interpolates the `x`-coordinate of the point `a` at `k`, and
its `z` makes `y + z` the square of `u` and `5 * (z - y)` the square of `r`, with
`z - y` not zero. -/
def checkEntry (row : List ℕ) (k : ℕ) (a : ℕ × ℕ) (u r : ℕ) : Bool :=
  ((row.getD 0 0 + row.getD 1 0 * k + row.getD 2 0 * k ^ 2 + row.getD 3 0 * k ^ 3 +
      row.getD 4 0 * k ^ 4 + row.getD 5 0 * k ^ 5 + row.getD 6 0 * k ^ 6 +
      row.getD 7 0 * k ^ 7) % p == a.1) &&
    (u * u % p == (a.2 + row.getD 8 0) % p) &&
    ((row.getD 8 0 + p - a.2) % p != 0) &&
    (r * r % p == 5 * (row.getD 8 0 + p - a.2) % p)

/-- Every row of the table `t` is the row of its window's points. -/
def checkTable (m : ℕ) (t : List (List ℕ)) : Bool :=
  all (m + 1) fun w => all 8 fun k =>
    checkEntry (t.getD w []) k (point c w k) ((c.roots.getD w []).getD k 0)
      ((c.nonRoots.getD w []).getD k 0)

/-- The numbers `t` are the window table of the base of the certificate, for a
multiplication whose last window is window `m`. -/
def check (m : ℕ) (t : List (List ℕ)) : Bool := checkPoints c m && checkTable c m t

/-! ## Soundness -/

variable {c} {m : ℕ}

/-- What `checkPoints` evaluates, as propositions. -/
structure Points (c : MulFixed.Cert) (m : ℕ) : Prop where
  one_le : 1 ≤ m
  base : onCurve c.base = true
  point : ∀ w < m + 1, ∀ k < 8, onCurve (point c w k) = true
  double : ∀ w < m, tangent (power c w) (Cert.point c w 0) (slope c w 0) = true
  step : ∀ w < m + 1, ∀ k < 7,
    chord (Cert.point c w k) (power c w) (Cert.point c w (k + 1)) (slope c w (k + 1)) = true
  sum : ∀ w < m, onCurve (sum c (w + 1)) = true
  sumStep : ∀ w < m, w ≠ 0 →
    chord (Cert.sum c w) (Cert.point c w 0) (Cert.sum c (w + 1)) (c.sumSlopes.getD w 0) = true
  neg : Cert.point c m 0 = ((Cert.sum c m).1, (p - (Cert.sum c m).2) % p)

/-- When `checkPoints` evaluates to `true`, `Points` holds. -/
theorem points_of_check (h : checkPoints c m = true) : Points c m := by
  simp only [checkPoints, Bool.and_eq_true, decide_eq_true_eq, all_eq_true, Bool.or_eq_true,
    beq_iff_eq] at h
  obtain ⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩ := h
  exact ⟨h1, h2, h3, h4, h5, h6, fun w hw h0 => (h7 w hw).resolve_left h0, h8⟩

/-- A window below the last holds `[k + 2] T` for its power `T` of the base. -/
theorem lower (h : Points c m) {w : ℕ} (hw : w < m) (hT : onCurve (power c w) = true) :
    ∀ k < 8, pt (point c w k) = (k + 2) • pt (power c w) := by
  intro k
  induction k with
  | zero =>
    intro _
    rw [← tangent_sound hT (h.point w (by omega) 0 (by omega)) (h.double w hw), two_nsmul]
  | succ k ih =>
    intro hk
    rw [← chord_sound (h.point w (by omega) k (by omega)) hT
      (h.point w (by omega) (k + 1) hk) (h.step w (by omega) k (by omega)), ih (by omega),
      show k + 1 + 2 = k + 2 + 1 from by omega, ← succ_nsmul]

/-- The last window holds its first point and `k` additions of its power of the
base. -/
theorem upper (h : Points c m) (hT : onCurve (power c m) = true) :
    ∀ k < 8, pt (point c m k) = pt (point c m 0) + k • pt (power c m) := by
  intro k
  induction k with
  | zero => intro _; rw [zero_nsmul, add_zero]
  | succ k ih =>
    intro hk
    rw [← chord_sound (h.point m (by omega) k (by omega)) hT
      (h.point m (by omega) (k + 1) hk) (h.step m (by omega) k (by omega)), ih (by omega),
      succ_nsmul, add_assoc]

/-- `power c w` is `[8^w] B`. -/
theorem power_spec (h : Points c m) :
    ∀ w ≤ m, onCurve (power c w) = true ∧ pt (power c w) = 8 ^ w • pt c.base := by
  intro w
  induction w with
  | zero => intro _; exact ⟨h.base, by rw [pow_zero, one_nsmul]; rfl⟩
  | succ w ih =>
    intro hw
    obtain ⟨hT, e⟩ := ih (by omega)
    refine ⟨h.point w (by omega) 6 (by omega), ?_⟩
    change pt (point c w 6) = _
    rw [lower h (by omega) hT 6 (by omega), e, ← mul_nsmul, pow_succ, mul_comm]

/-- `sum c w` is `[offsetAcc w] B`. -/
theorem sum_spec (h : Points c m) :
    ∀ w, 1 ≤ w → w ≤ m → onCurve (sum c w) = true ∧ pt (sum c w) = offsetAcc w • pt c.base := by
  intro w hw
  induction w, hw using Nat.le_induction with
  | base =>
    intro _
    have h0 := h.one_le
    obtain ⟨hT, e⟩ := power_spec h 0 (by omega)
    refine ⟨h.sum 0 (by omega), ?_⟩
    have e2 : sum c 1 = point c 0 0 := ite_eq_left rfl
    rw [e2, lower h (by omega) hT 0 (by omega), e, ← mul_nsmul, ← natCast_zsmul]
    congr 1
  | succ w hw ih =>
    intro hm
    obtain ⟨hS, e⟩ := ih (by omega)
    obtain ⟨hT, eT⟩ := power_spec h w (by omega)
    refine ⟨h.sum w (by omega), ?_⟩
    rw [← chord_sound hS (h.point w (by omega) 0 (by omega)) (h.sum w (by omega))
      (h.sumStep w (by omega) (by omega)), e, lower h (by omega) hT 0 (by omega), eT,
      ← mul_nsmul, ← natCast_zsmul, ← add_zsmul]
    congr 1
    simp only [offsetAcc, Finset.sum_range_succ]
    push_cast
    ring

/-- The first point of the last window is the negation of `[offsetAcc m] B`. -/
theorem neg_spec (h : Points c m) : pt (point c m 0) = -(offsetAcc m • pt c.base) := by
  obtain ⟨hS, e⟩ := sum_spec h m h.one_le le_rfl
  rw [← e]
  refine (eq_pt (h.point m (by omega) 0 (by omega)) ?_).symm
  rw [coords_neg, coords_pt hS, h.neg]
  refine Prod.ext rfl ?_
  change -((sum c m).2 : Fp) = (((p - (sum c m).2) % p : ℕ) : Fp)
  rw [ZMod.natCast_mod, Nat.cast_sub (lt_of_onCurve hS).2.le, cast_p, zero_sub]

/-- The points of a certificate that passes are the multiples of its base that the
windows hold. -/
theorem point_spec (h : Points c m) {w k : ℕ} (hw : w ≤ m) (hk : k < 8) :
    onCurve (point c w k) = true ∧ pt (point c w k) = windowScalar m w k • pt c.base := by
  refine ⟨h.point w (by omega) k hk, ?_⟩
  obtain ⟨hT, e⟩ := power_spec h w hw
  unfold windowScalar
  by_cases hlt : w < m
  · rw [ite_eq_left hlt, lower h hlt hT k hk, e, ← mul_nsmul, ← natCast_zsmul]
    congr 1
    push_cast
    ring
  · obtain rfl : w = m := by omega
    rw [ite_eq_right hlt, upper h hT k hk, neg_spec h, e, ← mul_nsmul, ← natCast_zsmul, ← neg_zsmul,
      ← add_zsmul]
    congr 1
    push_cast
    ring

/-- When `checkEntry` accepts a row of the table, the row interpolates the
`x`-coordinate of `a` at `k`, and its `z` makes `y + z` a square and `-y + z` not
one. -/
theorem entry_sound {t : List (List ℕ)} {w k : ℕ} {a : ℕ × ℕ} {u r : ℕ}
    (ha : onCurve a = true) (h : checkEntry (t.getD w []) k a u r = true) :
    interp (tableCoeff t w) (k : Fp) = (a.1 : Fp) ∧ IsSquare ((a.2 : Fp) + tableZ t w) ∧
      ¬IsSquare (-(a.2 : Fp) + tableZ t w) := by
  simp only [checkEntry, Bool.and_eq_true, beq_iff_eq, bne_iff_ne, ne_eq] at h
  obtain ⟨⟨⟨hx, hu⟩, hz⟩, hr⟩ := h
  obtain ⟨-, ha2⟩ := lt_of_onCurve ha
  have ex := cast_of_eq_mod hx.symm
  have eu := cast_eq_of_mod_eq hu
  have er := cast_eq_of_mod_eq hr
  rw [Nat.cast_mul, Nat.cast_mul, cast_add_p_sub ha2] at er
  have ez : ((t.getD w []).getD 8 0 : Fp) - (a.2 : Fp) ≠ 0 := by
    rw [← cast_add_p_sub ha2, Ne, ZMod.natCast_eq_zero_iff, Nat.dvd_iff_mod_eq_zero]
    exact hz
  push_cast at ex eu er
  refine ⟨?_, ⟨(u : Fp), ?_⟩, ?_⟩
  · simp only [interp, tableCoeff, Finset.sum_range_succ, Finset.sum_range_zero]
    linear_combination -ex
  · simp only [tableZ]
    linear_combination -eu
  · rintro ⟨s, hs⟩
    simp only [tableZ] at hs
    have hs0 : s ≠ 0 := by
      rintro rfl
      exact ez (by linear_combination hs)
    refine not_isSquare_five ⟨(r : Fp) / s, ?_⟩
    field_simp
    linear_combination -er - 5 * hs

/-- A certificate that passes for a table proves that the table is the window table
of the certificate's base. -/
theorem isWindowTable {c : MulFixed.Cert} {m : ℕ} {t : List (List ℕ)}
    (h : check c m t = true) : IsWindowTable m (pt c.base) t := by
  simp only [check, Bool.and_eq_true] at h
  have hp := points_of_check h.1
  have ht : ∀ w ≤ m, ∀ k < 8,
      checkEntry (t.getD w []) k (point c w k) ((c.roots.getD w []).getD k 0)
        ((c.nonRoots.getD w []).getD k 0) = true := by
    have := h.2
    simp only [checkTable, all_eq_true] at this
    exact fun w hw k hk => this w (by omega) k hk
  have key : ∀ w ≤ m, ∀ k < 8,
      coords (windowScalar m w k • pt c.base) = (((point c w k).1 : Fp), ((point c w k).2 : Fp)) :=
    fun w hw k hk => by
      obtain ⟨hon, e⟩ := point_spec hp hw hk
      rw [← e, coords_pt hon]
  refine ⟨fun w hw k hk => ?_, fun w hw k hk => ?_, fun w hw k hk => ?_⟩
  · rw [key w hw k hk]
    exact (entry_sound (hp.point w (by omega) k hk) (ht w hw k hk)).1
  · rw [key w hw k hk]
    exact (entry_sound (hp.point w (by omega) k hk) (ht w hw k hk)).2.1
  · rw [key w hw k hk]
    exact (entry_sound (hp.point w (by omega) k hk) (ht w hw k hk)).2.2

end Halo2.Gadgets.Ecc.MulFixed.Cert
