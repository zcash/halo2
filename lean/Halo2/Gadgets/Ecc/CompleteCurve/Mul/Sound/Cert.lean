module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Lemmas
public import Halo2.Gadgets.Ecc.MulFixed.Sound.Cert

/-!
# A certificate that literal coefficients are the window table of a generator

`check b c m t` decides `Multiply.WindowTable m G (coeff t)` for the generator `G`
given by its coordinates `b`, from a certificate `c` that holds what the decision needs
and the table does not: the multiples of the generator that the windows hold, and the
slope of every addition that derives one multiple from another. Every equation it
evaluates is over natural numbers below `p`, without an inversion or an exponentiation,
so the kernel evaluates it. `windowTable` is its soundness: a certificate that passes
proves `WindowTable` of the point `pt b`, which is then not the identity (`ne_zero`).

With `T w = [16^w] G`, window `w` below the last holds `[d + 2] T w` for `d < 16`: the
double of `T w`, then fifteen additions of `T w`, of which the fourteenth result is
`T (w + 1)`. The last window `m` holds `[d] T m - [offset m] G`: the negation of the sum
of the first entries of the windows below, then fifteen additions of `T m`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve.Multiply.Cert
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc
open Halo2.Gadgets.Ecc.MulFixed.Cert (onCurve pt coords_pt chord tangent chord_sound
  tangent_sound all all_eq_true lt_of_onCurve cast_p cast_of_eq_mod)

/-- The coefficients of window `w` in the table `t`, by mask: a row holds the two
coefficients of each of its sixteen masks in turn. -/
def coeff (t : List (List ℕ)) (w mask : ℕ) : Fp × Fp :=
  ((((t.getD w []).getD (2 * mask) 0 : ℕ) : Fp), (((t.getD w []).getD (2 * mask + 1) 0 : ℕ) : Fp))

/-! ## The certificate -/

/-- What `check` needs besides the generator and the table, for a multiplication whose
last window is window `m`. Each list is indexed by window, and then by the digit `d` of
the window. -/
structure _root_.Halo2.Gadgets.Ecc.CompleteCurve.Multiply.Cert where
  /-- `[windowScalar m w d] G`. -/
  points : List (List (ℕ × ℕ))
  /-- The slope of the line that derives each point: the tangent at `[16^w] G` for
  `d = 0` in a window below the last, and otherwise the chord through the point before
  it and `[16^w] G`. The entry for `d = 0` of the last window is not read. -/
  slopes : List (List ℕ)
  /-- `[offsetAcc w] G`, read for `2 ≤ w ≤ m`. -/
  sums : List (ℕ × ℕ)
  /-- The slope of the chord that derives `sums[w + 1]`, read for `1 ≤ w < m`. -/
  sumSlopes : List ℕ

variable (b : ℕ × ℕ) (c : Multiply.Cert)

/-- The point of window `w` for the digit `d`. -/
def point (w d : ℕ) : ℕ × ℕ := (c.points.getD w []).getD d (0, 0)

/-- The slope that derives `point c w d`. -/
def slope (w d : ℕ) : ℕ := (c.slopes.getD w []).getD d 0

/-- `[16^w] G`: the generator, and then the point for `d = 14` of the window below. -/
def power : ℕ → ℕ × ℕ
  | 0 => b
  | w + 1 => point c w 14

/-- The sum of the offsets of the windows below window `w`. -/
def offsetAcc (w : ℕ) : ℤ := ∑ j ∈ Finset.range w, 2 * 16 ^ j

/-- `[offsetAcc w] G` for `1 ≤ w`. -/
def sum (w : ℕ) : ℕ × ℕ := if w = 1 then point c 0 0 else c.sums.getD w (0, 0)

/-- The points of the certificate are the multiples of the generator that the windows of
a multiplication hold. -/
def checkPoints (m : ℕ) : Bool :=
  decide (1 ≤ m) && decide (m < 64) && onCurve b &&
    all (m + 1) (fun w => all 16 fun d => onCurve (point c w d)) &&
    all m (fun w => tangent (power b c w) (point c w 0) (slope c w 0)) &&
    all (m + 1) (fun w => all 15 fun d =>
      chord (point c w d) (power b c w) (point c w (d + 1)) (slope c w (d + 1))) &&
    all m (fun w => onCurve (sum c (w + 1))) &&
    all m (fun w => w == 0 ||
      chord (sum c w) (point c w 0) (sum c (w + 1)) (c.sumSlopes.getD w 0)) &&
    (point c m 0 == ((sum c m).1, (p - (sum c m).2) % p))

/-- `1` when the mask names only bits of the digit `d`, and `0` otherwise: the value of
the monomial of the mask at the bits of `d`. -/
def sub (mask d : ℕ) : ℕ := if mask &&& d = mask then 1 else 0

/-- The value at the bits of the digit `d` of the polynomial whose coefficients a row
holds at offset `o` of each mask. -/
def entry (row : List ℕ) (d o : ℕ) : ℕ :=
  ((List.range 16).map fun mask => sub mask d * row.getD (2 * mask + o) 0).sum

/-- Every row of the table `t` interpolates its window's points. -/
def checkTable (m : ℕ) (t : List (List ℕ)) : Bool :=
  all (m + 1) fun w => all 16 fun d =>
    (entry (t.getD w []) d 0 % p == (point c w d).1) &&
      (entry (t.getD w []) d 1 % p == (point c w d).2)

/-- The numbers `t` are the window table of the generator with the coordinates `b`, for
a multiplication whose last window is window `m`. -/
def check (m : ℕ) (t : List (List ℕ)) : Bool := checkPoints b c m && checkTable c m t

/-! ## Soundness -/

variable {b c} {m : ℕ}

/-- What `checkPoints` evaluates, as propositions. -/
structure Points (b : ℕ × ℕ) (c : Multiply.Cert) (m : ℕ) : Prop where
  one_le : 1 ≤ m
  lt : m < 64
  base : onCurve b = true
  point : ∀ w < m + 1, ∀ d < 16, onCurve (point c w d) = true
  double : ∀ w < m, tangent (power b c w) (Cert.point c w 0) (slope c w 0) = true
  step : ∀ w < m + 1, ∀ d < 15,
    chord (Cert.point c w d) (power b c w) (Cert.point c w (d + 1)) (slope c w (d + 1)) = true
  sum : ∀ w < m, onCurve (sum c (w + 1)) = true
  sumStep : ∀ w < m, w ≠ 0 →
    chord (Cert.sum c w) (Cert.point c w 0) (Cert.sum c (w + 1)) (c.sumSlopes.getD w 0) = true
  neg : Cert.point c m 0 = ((Cert.sum c m).1, (p - (Cert.sum c m).2) % p)

theorem points_of_check (h : checkPoints b c m = true) : Points b c m := by
  simp only [checkPoints, Bool.and_eq_true, decide_eq_true_eq, all_eq_true, Bool.or_eq_true,
    beq_iff_eq] at h
  obtain ⟨⟨⟨⟨⟨⟨⟨⟨h1, h1'⟩, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩ := h
  exact ⟨h1, h1', h2, h3, h4, h5, h6, fun w hw h0 => (h7 w hw).resolve_left h0, h8⟩

/-- A window below the last holds `[d + 2] T` for its power `T` of the generator. -/
theorem lower (h : Points b c m) {w : ℕ} (hw : w < m) (hT : onCurve (power b c w) = true) :
    ∀ d < 16, pt (point c w d) = (d + 2) • pt (power b c w) := by
  intro d
  induction d with
  | zero =>
    intro _
    rw [← tangent_sound hT (h.point w (by omega) 0 (by omega)) (h.double w hw), two_nsmul]
  | succ d ih =>
    intro hd
    rw [← chord_sound (h.point w (by omega) d (by omega)) hT
      (h.point w (by omega) (d + 1) hd) (h.step w (by omega) d (by omega)), ih (by omega),
      show d + 1 + 2 = d + 2 + 1 from by omega, ← succ_nsmul]

/-- The last window holds its first point and `d` additions of its power of the
generator. -/
theorem upper (h : Points b c m) (hT : onCurve (power b c m) = true) :
    ∀ d < 16, pt (point c m d) = pt (point c m 0) + d • pt (power b c m) := by
  intro d
  induction d with
  | zero => intro _; rw [zero_nsmul, add_zero]
  | succ d ih =>
    intro hd
    rw [← chord_sound (h.point m (by omega) d (by omega)) hT
      (h.point m (by omega) (d + 1) hd) (h.step m (by omega) d (by omega)), ih (by omega),
      succ_nsmul, add_assoc]

/-- `power b c w` is `[16^w] G`. -/
theorem power_spec (h : Points b c m) :
    ∀ w ≤ m, onCurve (power b c w) = true ∧ pt (power b c w) = 16 ^ w • pt b := by
  intro w
  induction w with
  | zero => intro _; exact ⟨h.base, by rw [pow_zero, one_nsmul]; rfl⟩
  | succ w ih =>
    intro hw
    obtain ⟨hT, e⟩ := ih (by omega)
    refine ⟨h.point w (by omega) 14 (by omega), ?_⟩
    change pt (point c w 14) = _
    rw [lower h (by omega) hT 14 (by omega), e, ← mul_nsmul, pow_succ, mul_comm]

/-- `sum c w` is `[offsetAcc w] G`. -/
theorem sum_spec (h : Points b c m) :
    ∀ w, 1 ≤ w → w ≤ m → onCurve (sum c w) = true ∧ pt (sum c w) = offsetAcc w • pt b := by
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

/-- The first point of the last window is the negation of `[offsetAcc m] G`. -/
theorem neg_spec (h : Points b c m) : pt (point c m 0) = -(offsetAcc m • pt b) := by
  obtain ⟨hS, e⟩ := sum_spec h m h.one_le le_rfl
  rw [← e]
  refine (MulFixed.Cert.eq_pt (h.point m (by omega) 0 (by omega)) ?_).symm
  rw [coords_neg, coords_pt hS, h.neg]
  refine Prod.ext rfl ?_
  change -((sum c m).2 : Fp) = (((p - (sum c m).2) % p : ℕ) : Fp)
  rw [ZMod.natCast_mod, Nat.cast_sub (lt_of_onCurve hS).2.le, cast_p, zero_sub]

/-- The points of a certificate that passes are the multiples of the generator that the
windows hold. -/
theorem point_spec (h : Points b c m) {w d : ℕ} (hw : w ≤ m) (hd : d < 16) :
    onCurve (point c w d) = true ∧ pt (point c w d) = windowScalar m w d • pt b := by
  refine ⟨h.point w (by omega) d hd, ?_⟩
  obtain ⟨hT, e⟩ := power_spec h w hw
  unfold windowScalar
  by_cases hlt : w < m
  · rw [ite_eq_left ⟨h.lt, hlt⟩, lower h hlt hT d hd, e, ← mul_nsmul, ← natCast_zsmul]
    congr 1
    push_cast
    ring
  · obtain rfl : w = m := by omega
    rw [ite_eq_right (by omega), offset, ite_eq_left h.lt, upper h hT d hd, neg_spec h, e,
      ← mul_nsmul, ← natCast_zsmul, ← neg_zsmul, ← add_zsmul]
    congr 1
    simp only [offsetAcc]
    push_cast
    ring

/-- The monomial of a mask at the bits of a digit, over the natural numbers. -/
theorem prod_testBit : ∀ d < 16, ∀ mask < 16,
    (∏ j ∈ Finset.range 4, if mask.testBit j then (d.testBit j).toNat else 1) = sub mask d := by
  decide +kernel

theorem monomial_digitBits {d mask : ℕ} (hd : d < 16) (hm : mask < 16) :
    Window.monomial (Window.digitBits d) mask = ((sub mask d : ℕ) : Fp) := by
  rw [← prod_testBit d hd mask hm]
  simp only [Window.monomial, Window.digitBits, Nat.cast_prod, Nat.cast_ite, Nat.cast_one]

/-- The cells that the coefficients of a row select at the bits of a digit. -/
theorem select_digitBits {t : List (List ℕ)} {w d : ℕ} (hd : d < 16) :
    Window.select (coeff t w) (Window.digitBits d) =
      (((entry (t.getD w []) d 0 : ℕ) : Fp), ((entry (t.getD w []) d 1 : ℕ) : Fp)) := by
  have e : List.range 16 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] := by decide
  have key : ∀ o, (∑ mask ∈ Finset.range 16, (((t.getD w []).getD (2 * mask + o) 0 : ℕ) : Fp) *
      Window.monomial (Window.digitBits d) mask) = ((entry (t.getD w []) d o : ℕ) : Fp) := by
    intro o
    rw [Finset.sum_congr rfl fun mask hmask => by
      rw [monomial_digitBits hd (Finset.mem_range.mp hmask)]]
    simp only [entry, e, List.map_cons, List.map_nil, List.sum_cons, List.sum_nil,
      Finset.sum_range_succ, Finset.sum_range_zero]
    push_cast
    ring
  exact Prod.ext (key 0) (key 1)

/-- A certificate that passes for a table proves that the table is the window table of
the generator with the coordinates `b`. -/
theorem windowTable {t : List (List ℕ)} (h : check b c m t = true) :
    WindowTable m (pt b) (coeff t) := by
  simp only [check, Bool.and_eq_true] at h
  have hp := points_of_check h.1
  have ht := h.2
  simp only [checkTable, all_eq_true, Bool.and_eq_true, beq_iff_eq] at ht
  intro w hw d hd
  obtain ⟨hon, e⟩ := point_spec hp hw hd
  obtain ⟨hx, hy⟩ := ht w (by omega) d hd
  change _ = coords (windowScalar m w d • pt b)
  rw [← e, coords_pt hon, select_digitBits hd]
  exact Prod.ext (cast_of_eq_mod hx.symm).symm (cast_of_eq_mod hy.symm).symm

/-- The generator of a certificate that passes is not the identity. -/
theorem ne_zero {t : List (List ℕ)} (h : check b c m t = true) : pt b ≠ 0 := by
  simp only [check, Bool.and_eq_true] at h
  exact MulFixed.Cert.pt_ne_zero (points_of_check h.1).base

end Halo2.Gadgets.Ecc.CompleteCurve.Multiply.Cert
