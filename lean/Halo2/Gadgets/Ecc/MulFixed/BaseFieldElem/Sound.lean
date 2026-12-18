module

public import Halo2.Gadgets.Ecc.MulFixed.Sound
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.Defs

/-!
# Fixed-base scalar multiplication by a base-field element: canonicity

Lemmas for the proof of `Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.sound`: the number
`tail` with given digits in radix 8, what a running sum that ends in zero holds
(`runningSum_eq`), and `canonical_windows`, that the gate `Canonicity checks` makes
the windows the digits of the input itself.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## Digits in radix 8 -/

/-- The number whose `m` digits in radix 8, least significant first, are
`d w, …, d (w + m - 1)`. -/
def tail (d : ℕ → ℕ) : ℕ → ℕ → ℕ
  | 0, _ => 0
  | m + 1, w => d w + 8 * tail d m (w + 1)

variable {d : ℕ → ℕ}

theorem tail_one (d : ℕ → ℕ) (w : ℕ) : tail d 1 w = d w := by simp [tail]

/-- A number of `m` digits is less than `8^m`. -/
theorem tail_lt (hd : ∀ w, d w < 8) : ∀ m w, tail d m w < 8 ^ m
  | 0, _ => by simp [tail]
  | m + 1, w => by
    have h1 := tail_lt hd m (w + 1)
    have h2 := hd w
    simp only [tail, pow_succ]
    omega

/-- The low `j` digits and the rest. -/
theorem tail_split (d : ℕ → ℕ) :
    ∀ j m w, tail d (j + m) w = tail d j w + 8 ^ j * tail d m (w + j)
  | 0, m, w => by simp [tail]
  | j + 1, m, w => by
    rw [show j + 1 + m = (j + m) + 1 by omega]
    simp only [tail]
    rw [tail_split d j m (w + 1), show w + 1 + j = w + (j + 1) by omega]
    ring

/-- The digits of the number are the digits it was made of. -/
theorem tail_digit (hd : ∀ w, d w < 8) {j m : ℕ} (w : ℕ) (hj : j < m) :
    tail d m w / 8 ^ j % 8 = d (w + j) := by
  obtain ⟨k, rfl⟩ : ∃ k, m = j + (k + 1) := ⟨m - j - 1, by omega⟩
  rw [tail_split, Nat.add_mul_div_left _ _ (by positivity),
    Nat.div_eq_of_lt (tail_lt hd j w), zero_add]
  simp only [tail]
  rw [Nat.add_mul_mod_self_left, Nat.mod_eq_of_lt (hd _)]

/-! ## The running sum -/

/-- A running sum that ends in zero holds, at each row, the number whose digits are
the windows from that row on. -/
theorem runningSum_eq {z : ℕ → Fp} {e : ℕ}
    (hz : ∀ w < e, z w - z (w + 1) * 8 = (d w : Fp)) (he : z e = 0) :
    ∀ m w, w + m = e → z w = (tail d m w : Fp)
  | 0, w, h => by
    obtain rfl : w = e := by omega
    simpa [tail] using he
  | m + 1, w, h => by
    have ih := runningSum_eq hz he m (w + 1) (by omega)
    have hw := hz w (by omega)
    simp only [tail]
    push_cast
    rw [← ih]
    linear_combination hw

/-! ## Canonicity -/

/-- The bound of the canonicity argument, over the natural numbers: a number of 85
digits whose last digit is less than 4, or is 4 with the part below it less than
`t_p`, is less than `p`. -/
theorem lt_p_of_parts {n L a H t : ℕ}
    (hn : n = L + 8 ^ 43 * a + 8 ^ 44 * H + 8 ^ 84 * t)
    (hL : L < 8 ^ 43) (ha : a < 8) (hH : H < 8 ^ 40)
    (h : t < 4 ∨ (t = 4 ∧ H = 0 ∧ L + 8 ^ 43 * a < tp)) : n < p := by
  rw [p_eq]
  simp only [tp] at h ⊢
  norm_num at hn hL hH h ⊢
  omega

/-- The running sum with the canonicity checks: the windows that the rows of the
multiplication use are the digits in radix 8 of the integer `α = z 0`.

The hypotheses are the range checks of the 85 windows, `z_85 = 0`, the constraints
of the gate `Canonicity checks` in its order, where `a1`, `a2` are `α_1`, `α_2`, `a0'`
is `α_0 + 2^130 - t_p`, and `z13` is the last running sum of the range check of
`a0'` in 13 words of ten bits, and what that range check establishes. -/
theorem canonical_windows {z : ℕ → Fp} {a0' z13 a1 a2 : Fp}
    (hk : ∀ w < 85, Below 8 (z w - z (w + 1) * 8))
    (h85 : z 85 = 0)
    (c1 : a2 * a1 = 0)
    (c2 : a2 * (z 44 - z 84 * ((2 ^ 120 : ℕ) : Fp)) = 0)
    (c3 : a2 * ((z 43 - z 44 * 8) * (1 - (z 43 - z 44 * 8))) = 0)
    (c4 : a2 * z13 = 0)
    (ha1 : Below 4 a1) (ha2 : a2 = 0 ∨ a2 = 1)
    (c7 : z 84 - (a1 + a2 * 4) = 0)
    (c8 : a0' - (z 0 - z 84 * ((2 ^ 252 : ℕ) : Fp) + ((2 ^ 130 : ℕ) : Fp)
      - -((2 ^ 254 : ℕ) : Fp)) = 0)
    (hr : z13 = 0 → Below (2 ^ 130) a0') :
    ∀ w < 85, z w - z (w + 1) * 8 = (((z 0).val / 8 ^ w % 8 : ℕ) : Fp) := by
  have p8 : 8 < p := by unfold p; norm_num
  let d : ℕ → ℕ := fun w => if w < 85 then (z w - z (w + 1) * 8).val else 0
  have hd : ∀ w, d w < 8 := by
    intro w
    by_cases h : w < 85
    · obtain ⟨j, hj, e⟩ := hk w h
      simp only [d, ite_eq_left h]
      rw [e, ZMod.val_natCast_of_lt (by omega)]
      exact hj
    · simp only [d, ite_eq_right h]
      norm_num
  have hdz : ∀ w < 85, z w - z (w + 1) * 8 = (d w : Fp) := by
    intro w h
    simp only [d, ite_eq_left h]
    exact (ZMod.natCast_zmod_val _).symm
  have hz := runningSum_eq hdz h85
  have s1 : tail d 85 0 = tail d 43 0 + 8 ^ 43 * tail d 42 43 := tail_split d 43 42 0
  have s2 : tail d 42 43 = tail d 1 43 + 8 ^ 1 * tail d 41 44 := tail_split d 1 41 43
  have s3 : tail d 41 44 = tail d 40 44 + 8 ^ 40 * tail d 1 84 := tail_split d 40 1 44
  rw [tail_one] at s2 s3
  have hn : tail d 85 0 = tail d 43 0 + 8 ^ 43 * d 43 + 8 ^ 44 * tail d 40 44 + 8 ^ 84 * d 84 := by
    rw [s1, s2, s3]
    ring
  have hL := tail_lt hd 43 0
  have hH := tail_lt hd 40 44
  have z0 : z 0 = (tail d 85 0 : Fp) := hz 85 0 rfl
  have z84 : z 84 = (d 84 : Fp) := by rw [hz 1 84 rfl, tail_one]
  have z44 : z 44 = ((tail d 40 44 + 8 ^ 40 * d 84 : ℕ) : Fp) := by rw [hz 41 44 rfl, s3]
  have hlt : tail d 85 0 < p := by
    refine lt_p_of_parts hn hL (hd 43) hH ?_
    obtain ⟨i, hi, rfl⟩ := ha1
    have h84 := hd 84
    rcases ha2 with rfl | rfl
    · left
      have e : (d 84 : Fp) = (i : Fp) := by rw [← z84]; linear_combination c7
      rw [natCast_inj_of_lt (by omega) (by omega) e]
      exact hi
    · right
      have i0 : i = 0 := natCast_inj_of_lt (by omega) (by omega)
        (by rw [Nat.cast_zero]; linear_combination c1)
      subst i0
      have t4 : d 84 = 4 := natCast_inj_of_lt (by omega) (by omega)
        (by rw [← z84]; push_cast; linear_combination c7)
      have H0 : tail d 40 44 = 0 := by
        have e : ((tail d 40 44 + 8 ^ 40 * d 84 : ℕ) : Fp) = ((4 * 2 ^ 120 : ℕ) : Fp) := by
          have c := c2
          rw [z84, t4] at c
          rw [← z44]
          push_cast at c ⊢
          linear_combination c
        have := natCast_inj_of_lt (by rw [t4, p_eq]; norm_num at hH ⊢; omega)
          (by unfold p; norm_num) e
        rw [t4] at this
        norm_num at this hH ⊢
        omega
      have a43 : d 43 ≤ 1 := by
        have e := hdz 43 (by norm_num)
        rw [show (43 : ℕ) + 1 = 44 from rfl] at e
        rw [e, one_mul] at c3
        have h43 := hd 43
        rcases mul_eq_zero.mp c3 with h | h
        · have : d 43 = 0 := natCast_inj_of_lt (by omega) (by omega) (by rw [h, Nat.cast_zero])
          omega
        · have : d 43 = 1 := natCast_inj_of_lt (by omega) (by omega)
            (by rw [Nat.cast_one]; linear_combination -h)
          omega
      obtain ⟨m, hm, rfl⟩ := hr (by rw [one_mul] at c4; exact c4)
      have hpF : ((2 ^ 254 : ℕ) : Fp) + (tp : Fp) = 0 := by
        rw [← Nat.cast_add, ← p_eq]
        exact ZMod.natCast_self p
      have e : ((m + tp : ℕ) : Fp) = ((tail d 43 0 + 8 ^ 43 * d 43 + 2 ^ 130 : ℕ) : Fp) := by
        rw [z0, hn, z84, t4, H0] at c8
        push_cast at c8 hpF ⊢
        linear_combination c8 + hpF
      have := natCast_inj_of_lt
        (by rw [p_eq]; unfold tp; norm_num at hm ⊢; omega)
        (by rw [p_eq]; unfold tp; norm_num at hL ⊢; omega) e
      refine ⟨t4, H0, ?_⟩
      omega
  intro w hw
  rw [hdz w hw, z0, ZMod.val_natCast_of_lt hlt, tail_digit hd 0 hw, zero_add]

end Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
