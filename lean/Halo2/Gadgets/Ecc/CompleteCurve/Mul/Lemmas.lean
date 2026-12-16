module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Defs
public import Halo2.Gadgets.Ecc.AddCompact

/-!
# Scalar multiplication over checked bits: what both directions use

The bits and the base-16 digits of an integer, the equalities of the gate `Window`, and
the multiples of the generator in the accumulator of `multiply`. With at most 64
windows, the accumulator below window `w` is a multiple of `G` by a positive integer
below `2 * 16 ^ w`, and the entry of window `w` a multiple by one of at least that, so
the two are neither equal nor opposite (`Multiply.incomplete_operands`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

/-! ## A multiple of a point of the group's order by a small integer -/

/-- A multiple of a point of the group's order by a positive integer below the order
is not the identity. -/
theorem zsmul_ne_zero_of_lt {G : Point} (hG : G ≠ 0) (order : q • G = 0) {s : ℤ}
    (h0 : 0 < s) (h1 : s < ((q : ℕ) : ℤ)) : s • G ≠ 0 := fun h =>
  not_dvd_of_between (Or.inl ⟨h0, h1⟩) ((zsmul_eq_zero_iff_dvd hG order).mp h)

/-! ## Bits and digits -/

/-- The integer above bit `i` of an integer, from the integer above bit `i + 1` and
bit `i`. -/
theorem div_two_pow (N i : ℕ) :
    N / 2 ^ i = 2 * (N / 2 ^ (i + 1)) + (N.testBit i).toNat := by
  rw [pow_succ, ← Nat.div_div_eq_div_mul, Nat.testBit_eq_decide_div_mod_eq]
  rcases Nat.mod_two_eq_zero_or_one (N / 2 ^ i) with h | h <;> simp [h] <;> omega

/-- The top bit of an integer of `m + 1` bits. -/
theorem ofBits_div_top (m : ℕ) (b : ℕ → Bool) : Bits.ofBits (m + 1) b / 2 ^ m = (b m).toNat := by
  rw [Bits.ofBits_succ, Nat.add_mul_div_right _ _ (by positivity),
    Nat.div_eq_of_lt (Bits.ofBits_lt m b), zero_add]

/-- Bit `j` of the base-16 digit `w` of an integer is bit `4 * w + j` of the
integer. -/
theorem testBit_digit (N w : ℕ) {j : ℕ} (hj : j < 4) :
    (N / 16 ^ w % 16).testBit j = N.testBit (4 * w + j) := by
  rw [show (16 : ℕ) = 2 ^ 4 by norm_num, ← pow_mul, Nat.testBit_mod_two_pow,
    Nat.testBit_div_two_pow]
  simp [hj, Nat.add_comm]

/-- The base-16 digits of an integer below `16 ^ s` add up to it. -/
theorem sum_digits (N s : ℕ) :
    ∑ w ∈ Finset.range s, N / 16 ^ w % 16 * 16 ^ w = N % 16 ^ s := by
  induction s with
  | zero => simp [Nat.mod_one]
  | succ s ih =>
    rw [Finset.sum_range_succ, ih, Nat.mod_pow_succ]
    ring

/-- `sum_digits` over the integers, for an integer that the digits hold whole. -/
theorem sum_digits_cast {N m : ℕ} (hN : N < 16 ^ (m + 1)) :
    ∑ w ∈ Finset.range (m + 1), ((N / 16 ^ w % 16 : ℕ) : ℤ) * 16 ^ w = (N : ℤ) := by
  have h := sum_digits N (m + 1)
  rw [Nat.mod_eq_of_lt hN] at h
  exact_mod_cast h

namespace Window

variable {c : ℕ → Fp × Fp} {k k' : ℕ → Fp} {s : Fp × Fp}

theorem select_congr (h : ∀ j < 4, k j = k' j) : select c k = select c k' := by
  have e : ∀ mask, monomial k mask = monomial k' mask := fun mask =>
    Finset.prod_congr rfl fun j hj => by rw [h j (Finset.mem_range.mp hj)]
  simp only [select, e]

theorem Constraints.eq (h : Constraints c k s) : s = select c k :=
  Prod.ext (sub_eq_zero.mp h.x) (sub_eq_zero.mp h.y)

theorem Constraints.of_eq (h : s = select c k) : Constraints c k s :=
  ⟨by rw [h, sub_self], by rw [h, sub_self]⟩

theorem Constraints.congr (hk : ∀ j < 4, k j = k' j) (h : Constraints c k s) :
    Constraints c k' s :=
  .of_eq (by rw [← select_congr hk]; exact h.eq)

end Window

namespace Multiply

variable {m n : ℕ} {G : Point} {d : ℕ → ℕ} {bit : ℕ → Fp}

theorem partialSum_succ (m : ℕ) (d : ℕ → ℕ) (w : ℕ) :
    partialSum m d (w + 1) = partialSum m d w + windowScalar m (w + 1) (d (w + 1)) :=
  Finset.sum_range_succ _ _

/-- Over every window, the offsets cancel. -/
theorem partialSum_last (m : ℕ) (d : ℕ → ℕ) :
    partialSum m d m = ∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w := by
  unfold partialSum
  by_cases hm : m < 64
  · have h : ∑ w ∈ Finset.range m, windowScalar m w (d w)
        = ∑ w ∈ Finset.range m, (d w : ℤ) * 16 ^ w + ∑ w ∈ Finset.range m, 2 * 16 ^ w := by
      rw [← Finset.sum_add_distrib]
      refine Finset.sum_congr rfl fun w hw => ?_
      rw [windowScalar, ite_eq_left ⟨hm, Finset.mem_range.mp hw⟩]
      ring
    rw [Finset.sum_range_succ, Finset.sum_range_succ, h, windowScalar, ite_eq_right (by omega),
      offset, ite_eq_left hm]
    ring
  · refine Finset.sum_congr rfl fun w _ => ?_
    rw [windowScalar, ite_eq_right (by omega), offset, ite_eq_right hm, sub_zero]

/-- With at most 64 windows, the accumulator below the last window is a multiple of
the generator by a positive integer below the least entry of the next window. -/
theorem partialSum_bounds (hm : m < 64) (hd : ∀ w ≤ m, d w < 16) :
    ∀ w < m, 0 < partialSum m d w ∧ partialSum m d w < 2 * 16 ^ (w + 1) := by
  intro w
  induction w with
  | zero =>
    intro hw
    have e : partialSum m d 0 = (d 0 : ℤ) + 2 := by
      simp [partialSum, windowScalar, hm, hw]
    have := hd 0 (Nat.zero_le _)
    rw [e]
    constructor <;> omega
  | succ w ih =>
    intro hw
    obtain ⟨h0, h1⟩ := ih (by omega)
    have hdw : (d (w + 1) : ℤ) < 16 := by exact_mod_cast hd (w + 1) (by omega)
    have hd0 : (0 : ℤ) ≤ d (w + 1) := Int.natCast_nonneg _
    have hX : (0 : ℤ) < 16 ^ (w + 1) := by positivity
    rw [partialSum_succ, windowScalar, ite_eq_left ⟨hm, hw⟩, pow_succ (16 : ℤ) (w + 1)]
    generalize (16 : ℤ) ^ (w + 1) = X at h1 hX ⊢
    generalize partialSum m d w = S at h0 h1 ⊢
    generalize (d (w + 1) : ℤ) = e at hdw hd0 ⊢
    constructor <;> nlinarith [mul_nonneg hd0 hX.le, mul_nonneg (by linarith : 0 ≤ 15 - e) hX.le]

/-- The operands of an incomplete addition are not the identity, and are neither
equal nor opposite. -/
theorem incomplete_operands (hG : G ≠ 0) (order : q • G = 0) (hm : m < 64)
    (hd : ∀ w ≤ m, d w < 16) {w : ℕ} (hw : w + 1 < m) :
    windowScalar m (w + 1) (d (w + 1)) • G ≠ 0 ∧ partialSum m d w • G ≠ 0 ∧
      windowScalar m (w + 1) (d (w + 1)) • G ≠ partialSum m d w • G ∧
      windowScalar m (w + 1) (d (w + 1)) • G ≠ -(partialSum m d w • G) := by
  obtain ⟨h0, h1⟩ := partialSum_bounds hm hd w (by omega)
  have hdw : (d (w + 1) : ℤ) < 16 := by exact_mod_cast hd (w + 1) (by omega)
  have hd0 : (0 : ℤ) ≤ d (w + 1) := Int.natCast_nonneg _
  have hX : (0 : ℤ) < 16 ^ (w + 1) := by positivity
  have hC : (16 : ℤ) ^ (w + 1) ≤ 16 ^ 62 := pow_le_pow_right₀ (by norm_num) (by omega)
  have hq : ∀ s : ℤ, s ≤ 19 * 16 ^ 62 → s < ((q : ℕ) : ℤ) := fun s hs =>
    lt_of_le_of_lt hs (by
      unfold q
      norm_num)
  rw [windowScalar, ite_eq_left ⟨hm, hw⟩]
  generalize (16 : ℤ) ^ 62 = C at hC hq
  generalize (16 : ℤ) ^ (w + 1) = X at h1 hX hC ⊢
  generalize partialSum m d w = S at h0 h1 ⊢
  generalize (d (w + 1) : ℤ) = e at hdw hd0 ⊢
  have l : 2 * X ≤ (e + 2) * X := mul_le_mul_of_nonneg_right (by linarith) hX.le
  have u : (e + 2) * X ≤ 17 * X := mul_le_mul_of_nonneg_right (by linarith) hX.le
  refine ⟨zsmul_ne_zero_of_lt hG order (by linarith) (hq _ (by linarith)),
    zsmul_ne_zero_of_lt hG order h0 (hq _ (by linarith)), fun he => ?_, fun he => ?_⟩
  · exact zsmul_ne_zero_of_lt hG order (s := (e + 2) * X - S) (by linarith)
      (hq _ (by linarith)) (by rw [sub_zsmul, he, add_neg_cancel])
  · exact zsmul_ne_zero_of_lt hG order (s := (e + 2) * X + S) (by linarith)
      (hq _ (by linarith)) (by rw [add_zsmul, he, neg_add_cancel])

/-- The bit cells of a window hold the bits of a base-16 digit of the scalar. -/
theorem windowBit_eq {b : ℕ → Bool} (hb : ∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) (w : ℕ)
    {j : ℕ} (hj : j < 4) :
    windowBit n bit w j = Window.digitBits (Bits.ofBits n b / 16 ^ w % 16) j := by
  unfold windowBit Window.digitBits
  rw [testBit_digit _ _ hj]
  split_ifs with h
  · rw [hb _ h, Bits.testBit_ofBits b h]
  · rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le (Bits.ofBits_lt n b)
      (Nat.pow_le_pow_right (by norm_num) (by omega)))]
    simp

theorem ofBits_lt_sixteen_pow (hn : n ≤ 4 * (m + 1)) (b : ℕ → Bool) :
    Bits.ofBits n b < 16 ^ (m + 1) := by
  rw [show (16 : ℕ) = 2 ^ 4 by norm_num, ← pow_mul]
  exact lt_of_lt_of_le (Bits.ofBits_lt n b) (Nat.pow_le_pow_right (by norm_num) hn)

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
