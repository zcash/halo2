module

public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Radix-2^64 limbs and their range checks

What the instructions of `ReductionConfig` (`halo2_gadgets/src/utilities/reduction.rs`)
share: the integer that limbs encode, and the two regions that every instruction is
built from.

A value is held as radix-2^64 limbs, least significant first, and `value n w` is the
integer that the `n` limbs `w` encode.

`Bits` is `assign_bits`: beside a cell, the bits of a `width`-bit integer, each made
Boolean by the gate `bounded integer bit`, with the gate `pack bounded integer` making
the cell their weighted sum. It establishes that the cell holds an integer below
`2 ^ width` and that the bit cells hold its bits. The chip uses it at width 64 for a
limb and at width 67 for a carry.

`Carries` is `enforce_rows`: an equality of two integers given by limbs, checked limb by
limb with a carry between consecutive rows, under the gate
`integer equality with carries`. Row `i` adds an addend limb and a sum of products to the
carry into the row, and equates the result to a target limb plus `2 ^ 64` times the
carry out of the row. The first carry and the last are zero, and every other carry is
range-checked to 67 bits, so that each row is an equality of integers and not only of
field elements.

Each has the converse: the bits of an integer satisfy the gates of `Bits`, and two
sequences of limbs that encode the same integer satisfy those of `Carries` with the
carries `Carries.carryOf`.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The integer that the `n` radix-2^64 limbs `w` encode, least significant first. -/
def value (n : ℕ) (w : ℕ → ℕ) : ℕ := ∑ i ∈ Finset.range n, w i * 2 ^ (64 * i)

theorem value_succ (n : ℕ) (w : ℕ → ℕ) :
    value (n + 1) w = value n w + w n * 2 ^ (64 * n) :=
  Finset.sum_range_succ _ _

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

/-- Limb `i` of an integer. -/
def word (x i : ℕ) : ℕ := x / 2 ^ (64 * i) % 2 ^ 64

theorem word_lt (x i : ℕ) : word x i < 2 ^ 64 := Nat.mod_lt _ (by norm_num)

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

/-! ## Bounded integers -/

namespace Bits

/-- The integer whose bit `i` is `b i`, for `i` below `width`. -/
def ofBits (width : ℕ) (b : ℕ → Bool) : ℕ := ∑ i ∈ Finset.range width, (b i).toNat * 2 ^ i

theorem ofBits_succ (width : ℕ) (b : ℕ → Bool) :
    ofBits (width + 1) b = ofBits width b + (b width).toNat * 2 ^ width :=
  Finset.sum_range_succ _ _

theorem ofBits_lt (width : ℕ) (b : ℕ → Bool) : ofBits width b < 2 ^ width := by
  induction width with
  | zero => simp [ofBits]
  | succ n ih =>
    rw [ofBits_succ, pow_succ]
    have : (b n).toNat ≤ 1 := Bool.toNat_le (b n)
    have : (b n).toNat * 2 ^ n ≤ 1 * 2 ^ n := Nat.mul_le_mul_right _ this
    omega

theorem testBit_ofBits (b : ℕ → Bool) {width i : ℕ} (h : i < width) :
    (ofBits width b).testBit i = b i := by
  induction width with
  | zero => omega
  | succ n ih =>
    rw [ofBits_succ, Nat.add_comm, Nat.mul_comm, Nat.testBit_two_pow_mul_add _ (ofBits_lt n b)]
    by_cases hi : i < n
    · simp only [hi, ↓reduceIte]
      exact ih hi
    · have : i = n := by omega
      subst this
      simp only [Nat.lt_irrefl, ↓reduceIte, Nat.sub_self]
      cases b i <;> rfl

/-- The constraints of `assign_bits`, over the cell `x` and the bit cells `bit`: the gate
`bounded integer bit` on every bit, and the gate `pack bounded integer`. -/
structure Constraints (width : ℕ) (x : Fp) (bit : ℕ → Fp) : Prop where
  bool : ∀ i < width, bit i * (bit i - 1) = 0
  pack : x = ∑ i ∈ Finset.range width, bit i * ((2 ^ i : ℕ) : Fp)

/-- What `assign_bits` provides: the cell holds an integer below `2 ^ width`, and the
bit cells hold its bits. -/
def Contract (width : ℕ) (x : Fp) (bit : ℕ → Fp) : Prop :=
  ∃ n : ℕ, n < 2 ^ width ∧ x = (n : Fp) ∧ ∀ i < width, bit i = (((n.testBit i).toNat : ℕ) : Fp)

theorem Contract.below {width : ℕ} {x : Fp} {bit : ℕ → Fp} (h : Contract width x bit) :
    Below (2 ^ width) x :=
  let ⟨n, hn, hx, _⟩ := h
  ⟨n, hn, hx⟩

/-- The gates of `assign_bits` establish its contract. -/
theorem sound {width : ℕ} {x : Fp} {bit : ℕ → Fp} (h : Constraints width x bit) :
    Contract width x bit := by
  have hb : ∀ i, ∃ b : Bool, i < width → bit i = ((b.toNat : ℕ) : Fp) := by
    intro i
    by_cases hi : i < width
    · rcases mul_eq_zero.mp (h.bool i hi) with h0 | h1
      · exact ⟨false, fun _ => by simpa using h0⟩
      · exact ⟨true, fun _ => by simpa using sub_eq_zero.mp h1⟩
    · exact ⟨false, fun h' => absurd h' hi⟩
  choose b hb using hb
  refine ⟨ofBits width b, ofBits_lt width b, ?_, fun i hi => ?_⟩
  · rw [h.pack, ofBits, Nat.cast_sum]
    refine Finset.sum_congr rfl fun i hi => ?_
    rw [hb i (Finset.mem_range.mp hi), Nat.cast_mul]
  · rw [testBit_ofBits b hi, hb i hi]

/-- The bits of an integer below `2 ^ width` satisfy the gates of `assign_bits`. -/
theorem assignment_constraints {width n : ℕ} (hn : n < 2 ^ width) :
    Constraints width (n : Fp) fun i => (((n.testBit i).toNat : ℕ) : Fp) where
  bool := by
    intro i _
    cases n.testBit i <;> simp
  pack := by
    have e : n = ofBits width n.testBit := by
      refine Nat.eq_of_testBit_eq fun i => ?_
      by_cases hi : i < width
      · rw [testBit_ofBits _ hi]
      · have h1 : n.testBit i = false :=
          Nat.testBit_lt_two_pow (lt_of_lt_of_le hn (Nat.pow_le_pow_right (by decide) (by omega)))
        have h2 : (ofBits width n.testBit).testBit i = false :=
          Nat.testBit_lt_two_pow (lt_of_lt_of_le (ofBits_lt width _)
            (Nat.pow_le_pow_right (by decide) (by omega)))
        rw [h1, h2]
    conv_lhs => rw [e]
    rw [ofBits, Nat.cast_sum]
    exact Finset.sum_congr rfl fun i _ => by rw [Nat.cast_mul]

end Bits

/-! ## Integer equalities with carries -/

namespace Carries

/-- The constraints of `enforce_rows` on `n` rows, over the sum of products `prod`, the
addend, the target, and the carry of each row: the gate `integer equality with carries`
on every row, the first carry and the last constrained to zero, and the range check of
every other carry. -/
structure Constraints (n : ℕ) (prod addend target carry : ℕ → Fp) : Prop where
  first : carry 0 = 0
  step : ∀ i < n,
    carry i + addend i - target i - carry (i + 1) * ((2 ^ 64 : ℕ) : Fp) + prod i = 0
  last : carry n = 0
  range : ∀ i < n, Below (2 ^ 67) (carry (i + 1))

/-- The constraints depend on the cells of the rows only. -/
theorem Constraints.congr {n : ℕ} {prod prod' addend addend' target target' carry : ℕ → Fp}
    (h : Constraints n prod addend target carry) (hp : ∀ i < n, prod i = prod' i)
    (ha : ∀ i < n, addend i = addend' i) (ht : ∀ i < n, target i = target' i) :
    Constraints n prod' addend' target' carry where
  first := h.first
  step := fun i hi => by rw [← hp i hi, ← ha i hi, ← ht i hi]; exact h.step i hi
  last := h.last
  range := h.range

/-- The gates of `enforce_rows` make the two sides equal as integers, when the cells of
each row hold limbs below `2 ^ 64` and a sum of at most four products of two limbs. -/
theorem sound {n : ℕ} {prod addend target carry : ℕ → Fp}
    (h : Constraints n prod addend target carry)
    {P A D : ℕ → ℕ} (hP : ∀ i < n, prod i = (P i : Fp)) (hPb : ∀ i < n, P i < 2 ^ 130)
    (hA : ∀ i < n, addend i = (A i : Fp)) (hAb : ∀ i < n, A i < 2 ^ 64)
    (hD : ∀ i < n, target i = (D i : Fp)) (hDb : ∀ i < n, D i < 2 ^ 64) :
    value n (fun i => P i + A i) = value n D := by
  have hc : ∀ i, ∃ c : ℕ, i ≤ n → c < 2 ^ 67 ∧ carry i = (c : Fp) := by
    intro i
    by_cases hi : i ≤ n
    · rcases Nat.eq_zero_or_pos i with rfl | hpos
      · exact ⟨0, fun _ => ⟨by norm_num, by simpa using h.first⟩⟩
      · obtain ⟨c, hc, e⟩ := h.range (i - 1) (by omega)
        refine ⟨c, fun _ => ⟨hc, ?_⟩⟩
        rw [← e, Nat.sub_add_cancel hpos]
    · exact ⟨0, fun h' => absurd h' hi⟩
  choose c hc using hc
  have hrow : ∀ i < n, c i + A i + P i = D i + c (i + 1) * 2 ^ 64 := by
    intro i hi
    have e := h.step i hi
    rw [(hc i (Nat.le_of_lt hi)).2, (hc (i + 1) hi).2, hP i hi, hA i hi, hD i hi] at e
    have e' : ((c i + A i + P i : ℕ) : Fp) = ((D i + c (i + 1) * 2 ^ 64 : ℕ) : Fp) := by
      push_cast
      linear_combination e
    have b1 := (hc i (Nat.le_of_lt hi)).1
    have b2 := (hc (i + 1) hi).1
    have b3 := hPb i hi
    have b4 := hAb i hi
    have b5 := hDb i hi
    refine natCast_inj_of_lt ?_ ?_ e'
    · unfold p
      omega
    · unfold p
      omega
  have hsum : ∀ k ≤ n, value k (fun i => P i + A i) = value k D + c k * 2 ^ (64 * k) := by
    intro k
    induction k with
    | zero =>
      intro _
      have h0 : c 0 = 0 := by
        have e := (hc 0 (Nat.zero_le n)).2
        rw [h.first] at e
        exact (natCast_inj_of_lt (by unfold p; omega)
          (lt_of_lt_of_le (hc 0 (Nat.zero_le n)).1 (by unfold p; norm_num)) (by simpa using e)).symm
      simp [value, h0]
    | succ k ih =>
      intro hk
      rw [value_succ, value_succ, ih (Nat.le_of_succ_le hk)]
      have e := hrow k hk
      have : 2 ^ (64 * (k + 1)) = 2 ^ 64 * 2 ^ (64 * k) := by rw [Nat.mul_succ, pow_add, mul_comm]
      rw [this]
      linear_combination (2 ^ (64 * k) : ℕ) * e
  have hn0 : c n = 0 := by
    have e := (hc n le_rfl).2
    rw [h.last] at e
    exact (natCast_inj_of_lt (by unfold p; omega)
      (lt_of_lt_of_le (hc n le_rfl).1 (by unfold p; norm_num)) (by simpa using e)).symm
  have := hsum n le_rfl
  rw [hn0, zero_mul, add_zero] at this
  exact this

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

end Halo2.Gadgets.Utilities.Reduction
