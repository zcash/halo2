module

public import Halo2.Gadgets.Utilities.Reduction.Lemmas
public import Halo2.Gadgets.Utilities.Reduction.Canonical

/-!
# The reduction chip: the cells that the chip assigns

The limbs of an integer (`value_word_of_lt`), their bounds and bits, the cells that hold
them (`limbs_word`), that limbs of the same integer are the same limbs
(`eq_of_value_eq`), the carries that the chip
assigns to `enforce_rows` (`Carries.carryOf`), and that the cells satisfy the gates of
`enforce_rows` (`Carries.assignment_constraints`) and of the canonicity check
(`Canonical.complete`).
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- Limbs below `2 ^ 64` encode an integer below `2 ^ (64 n)`. -/
theorem value_lt {n : ℕ} {w : ℕ → ℕ} (h : ∀ i < n, w i < 2 ^ 64) : value n w < 2 ^ (64 * n) := by
  induction n with
  | zero => simp [value]
  | succ n ih =>
    rw [value_succ]
    have h1 := ih fun i hi => h i (Nat.lt_succ_of_lt hi)
    have h2 := h n (Nat.lt_succ_self n)
    calc value n w + w n * 2 ^ (64 * n)
        < 2 ^ (64 * n) + (2 ^ 64 - 1) * 2 ^ (64 * n) := by
          have : w n * 2 ^ (64 * n) ≤ (2 ^ 64 - 1) * 2 ^ (64 * n) :=
            Nat.mul_le_mul_right _ (by omega)
          omega
      _ = 2 ^ (64 * (n + 1)) := by
          rw [Nat.mul_succ, pow_add]
          have : (1 : ℕ) ≤ 2 ^ 64 := Nat.one_le_two_pow
          zify [this]
          ring

/-- The integer that the sums of two sequences of limbs encode. -/
theorem value_add (n : ℕ) (w w' : ℕ → ℕ) :
    value n (fun i => w i + w' i) = value n w + value n w' := by
  simp only [value, add_mul, Finset.sum_add_distrib]

/-- The low `k` limbs encode the integer modulo `2 ^ (64 k)`. -/
theorem value_mod {k n : ℕ} (h : k ≤ n) (w : ℕ → ℕ) :
    value n w % 2 ^ (64 * k) = value k w % 2 ^ (64 * k) := by
  induction n, h using Nat.le_induction with
  | base => rfl
  | succ n hkn ih =>
    obtain ⟨c, hc⟩ : 2 ^ (64 * k) ∣ w n * 2 ^ (64 * n) :=
      Dvd.dvd.mul_left (pow_dvd_pow 2 (by omega)) _
    rw [value_succ, hc, Nat.add_mul_mod_self_left, ih]

/-- The first `n` limbs of an integer encode it modulo `2 ^ (64 n)`. -/
theorem value_word (n x : ℕ) : value n (word x) = x % 2 ^ (64 * n) := by
  induction n with
  | zero => simp [value, Nat.mod_one]
  | succ n ih =>
    rw [value_succ, ih, Nat.mul_succ, pow_add, Nat.mod_mul, word]
    ring

/-- The limbs of an integer below `2 ^ (64 n)` encode it. -/
theorem value_word_of_lt {n x : ℕ} (h : x < 2 ^ (64 * n)) : value n (word x) = x := by
  rw [value_word, Nat.mod_eq_of_lt h]

/-- Bit `i` of limb `k` of an integer is bit `64 k + i` of the integer. -/
theorem testBit_word (N k : ℕ) {i : ℕ} (hi : i < 64) :
    (word N k).testBit i = N.testBit (64 * k + i) := by
  unfold word
  rw [Nat.testBit_mod_two_pow, Nat.testBit_div_two_pow]
  simp [hi, Nat.add_comm]

/-- Integers below `2 ^ 64` with the same 64 bits are equal. -/
theorem word_eq_of_testBit {a b : ℕ} (ha : a < 2 ^ 64) (hb : b < 2 ^ 64)
    (h : ∀ i < 64, a.testBit i = b.testBit i) : a = b := by
  refine Nat.eq_of_testBit_eq fun i => ?_
  by_cases hi : i < 64
  · exact h i hi
  · have h64 : 2 ^ 64 ≤ 2 ^ i := Nat.pow_le_pow_right (by norm_num) (by omega)
    rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le ha h64),
      Nat.testBit_lt_two_pow (lt_of_lt_of_le hb h64)]

/-- Every limb of an integer below `2 ^ (64 k)` from limb `k` on is zero. -/
theorem word_of_lt {N k i : ℕ} (h : N < 2 ^ (64 * k)) (hi : k ≤ i) : word N i = 0 := by
  unfold word
  rw [Nat.div_eq_of_lt (lt_of_lt_of_le h (Nat.pow_le_pow_right (by norm_num) (by omega)))]
  rfl

/-- The cells of the limbs of an integer hold them. -/
theorem limbs_word (n N : ℕ) : Limbs n (fun i => ((word N i : ℕ) : Fp)) (word N) :=
  fun i _ => ⟨rfl, word_lt N i⟩

namespace Carries

/-- The constraints depend on the cells of the rows only. -/
theorem Constraints.congr {n : ℕ} {prod prod' addend addend' target target' carry : ℕ → Fp}
    (h : Constraints n prod addend target carry) (hp : ∀ i < n, prod i = prod' i)
    (ha : ∀ i < n, addend i = addend' i) (ht : ∀ i < n, target i = target' i) :
    Constraints n prod' addend' target' carry where
  first := h.first
  step := fun i hi => by rw [← hp i hi, ← ha i hi, ← ht i hi]; exact h.step i hi
  last := h.last
  range := h.range

/-- The carry into row `i` of the equality whose rows sum to the limbs `S`. -/
def carryOf (S : ℕ → ℕ) (i : ℕ) : ℕ := value i S / 2 ^ (64 * i)

/-- Two sequences of limbs that encode the same integer satisfy the gates of
`enforce_rows`, with the carries that the chip assigns. -/
theorem assignment_constraints {n : ℕ} {P A D : ℕ → ℕ} (hPb : ∀ i < n, P i < 2 ^ 130)
    (hAb : ∀ i < n, A i < 2 ^ 64) (hDb : ∀ i < n, D i < 2 ^ 64)
    (h : value n (fun i => P i + A i) = value n D) :
    Constraints n (fun i => (P i : Fp)) (fun i => (A i : Fp)) (fun i => (D i : Fp))
      (fun i => (carryOf (fun i => P i + A i) i : Fp)) := by
  set S : ℕ → ℕ := fun i => P i + A i with hS
  have hsplit : ∀ k ≤ n, value k S = value k D + carryOf S k * 2 ^ (64 * k) := by
    intro k hk
    have hD : value k D < 2 ^ (64 * k) := value_lt fun i hi => hDb i (lt_of_lt_of_le hi hk)
    have hmod : value k S % 2 ^ (64 * k) = value k D := by
      rw [← value_mod hk S, h, value_mod hk D, Nat.mod_eq_of_lt hD]
    have := Nat.div_add_mod (value k S) (2 ^ (64 * k))
    rw [hmod] at this
    unfold carryOf
    linarith
  have hrow : ∀ i < n, carryOf S i + A i + P i = D i + carryOf S (i + 1) * 2 ^ 64 := by
    intro i hi
    have e0 := hsplit i (Nat.le_of_lt hi)
    have e1 := hsplit (i + 1) hi
    rw [value_succ, value_succ, e0] at e1
    have hpow : 2 ^ (64 * (i + 1)) = 2 ^ 64 * 2 ^ (64 * i) := by
      rw [Nat.mul_succ, pow_add, mul_comm]
    rw [hpow] at e1
    refine Nat.eq_of_mul_eq_mul_right (Nat.two_pow_pos (64 * i)) ?_
    simp only [hS] at e1 ⊢
    linarith
  have hbound : ∀ k ≤ n, value k S < 2 ^ 67 * 2 ^ (64 * k) := by
    intro k
    induction k with
    | zero => intro _; simp [value]
    | succ k ih =>
      intro hk
      have hk' : k < n := hk
      have b := ih (Nat.le_of_lt hk')
      have hs : S k < 2 ^ 130 + 2 ^ 64 := Nat.add_lt_add (hPb k hk') (hAb k hk')
      have hpow : 2 ^ (64 * (k + 1)) = 2 ^ 64 * 2 ^ (64 * k) := by
        rw [Nat.mul_succ, pow_add, mul_comm]
      rw [value_succ, hpow]
      have : S k * 2 ^ (64 * k) ≤ (2 ^ 130 + 2 ^ 64) * 2 ^ (64 * k) :=
        Nat.mul_le_mul_right _ (Nat.le_of_lt hs)
      have hpos := Nat.two_pow_pos (64 * k)
      nlinarith
  refine ⟨by simp [carryOf, value], fun i hi => ?_, ?_, fun i hi => ?_⟩
  · have e := hrow i hi
    have e' : ((carryOf S i + A i + P i : ℕ) : Fp)
        = ((D i + carryOf S (i + 1) * 2 ^ 64 : ℕ) : Fp) := congrArg _ e
    push_cast at e' ⊢
    linear_combination e'
  · have hD : value n D < 2 ^ (64 * n) := value_lt hDb
    have : carryOf S n = 0 := by
      unfold carryOf
      rw [h]
      exact Nat.div_eq_of_lt hD
    simp [this]
  · refine ⟨carryOf S (i + 1), ?_, rfl⟩
    exact Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact hbound (i + 1) hi)

end Carries

namespace Canonical

/-- Limbs that encode an integer below the modulus satisfy the canonicity check, with
the limbs of the complement that the chip assigns. -/
theorem complete {m : ℕ} {w mw : ℕ → ℕ} (hw : ∀ i < 4, w i < 2 ^ 64)
    (hmw : ∀ i < 4, mw i < 2 ^ 64) (hm : value 4 mw + 1 = m) (hlt : value 4 w < m) :
    ∃ c carry : ℕ → Fp,
      Constraints (fun i => (w i : Fp)) c (fun i => (mw i : Fp)) carry := by
  have hc : m - 1 - value 4 w < 2 ^ (64 * 4) := by
    have := value_lt hmw
    omega
  refine ⟨fun i => (word (m - 1 - value 4 w) i : Fp), _,
    fun i _ => ⟨_, word_lt _ i, rfl⟩,
    Carries.assignment_constraints (fun i hi => lt_trans (hw i hi) (by norm_num))
      (fun i _ => word_lt _ i) hmw ?_⟩
  rw [value_add, value_word_of_lt hc]
  omega

end Canonical

namespace Reduce

/-- The products of the field elements of limbs are the field elements of the products. -/
theorem products_cast (q m : ℕ → ℕ) (i : ℕ) :
    products (fun i => (q i : Fp)) (fun i => (m i : Fp)) i = ((products q m i : ℕ) : Fp) := by
  simp only [products, Nat.cast_sum]
  refine Finset.sum_congr rfl fun j _ => ?_
  split_ifs
  · rw [Nat.cast_mul]
  · rw [Nat.cast_zero]

end Reduce

/-- 64-bit limbs that encode the same integer are the same limbs. -/
theorem eq_of_value_eq : ∀ (n : ℕ) {w w' : ℕ → ℕ}, (∀ i < n, w i < 2 ^ 64) →
    (∀ i < n, w' i < 2 ^ 64) → value n w = value n w' → ∀ i < n, w i = w' i
  | 0, _, _, _, _, _, i, hi => absurd hi (Nat.not_lt_zero i)
  | n + 1, w, w', hw, hw', e, i, hi => by
    rw [value_succ, value_succ] at e
    have a := value_lt (n := n) fun j hj => hw j (by omega)
    have a' := value_lt (n := n) fun j hj => hw' j (by omega)
    have low : value n w = value n w' := by
      have := congrArg (· % 2 ^ (64 * n)) e
      simpa [Nat.add_mul_mod_self_right, Nat.mod_eq_of_lt a, Nat.mod_eq_of_lt a'] using this
    have high : w n = w' n := by
      rw [low] at e
      exact Nat.eq_of_mul_eq_mul_right (Nat.two_pow_pos _) (Nat.add_left_cancel e)
    rcases Nat.lt_succ_iff_lt_or_eq.1 hi with h | rfl
    · exact eq_of_value_eq n (fun j hj => hw j (by omega)) (fun j hj => hw' j (by omega)) low i h
    · exact high

end Halo2.Gadgets.Utilities.Reduction
