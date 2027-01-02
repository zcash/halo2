module

public import Halo2.Gadgets.Utilities.Reduction.Defs

/-!
# The reduction chip: what both directions use

The integer that limbs encode, by the last limb (`value_succ`); the bound of a limb
(`word_lt`); that cells hold at most one sequence of limbs (`Limbs.unique`); the bits of
`Bits.ofBits`, the integer of a sequence of bits by its first bits and the rest
(`Bits.ofBits_add`), and that the bits of an integer give it back (`Bits.ofBits_testBit`); and the
integer that the rows of a long multiplication encode
(`Reduce.value_products_add`), each row below `2 ^ 130` (`Reduce.products_lt`).
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

theorem value_succ (n : ℕ) (w : ℕ → ℕ) :
    value (n + 1) w = value n w + w n * 2 ^ (64 * n) :=
  Finset.sum_range_succ _ _

theorem word_lt (x i : ℕ) : word x i < 2 ^ 64 := Nat.mod_lt _ (by norm_num)

/-- Cells hold at most one sequence of limbs. -/
theorem Limbs.unique {n : ℕ} {x : ℕ → Fp} {w w' : ℕ → ℕ} (h : Limbs n x w)
    (h' : Limbs n x w') : ∀ i < n, w i = w' i := by
  intro i hi
  have hp : (2 : ℕ) ^ 64 < p := by unfold p; norm_num
  exact natCast_inj_of_lt (lt_trans (h i hi).2 hp) (lt_trans (h' i hi).2 hp)
    ((h i hi).1.symm.trans (h' i hi).1)

/-- Limbs that agree encode the same integer. -/
theorem value_congr {n : ℕ} {w w' : ℕ → ℕ} (h : ∀ i < n, w i = w' i) :
    value n w = value n w' :=
  Finset.sum_congr rfl fun i hi => by rw [h i (Finset.mem_range.mp hi)]

namespace Bits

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

/-- The integer of `a + m` bits, from the integer of the first `a` and that of the
rest. -/
theorem ofBits_add (a m : ℕ) (b : ℕ → Bool) :
    ofBits (a + m) b = ofBits a b + 2 ^ a * ofBits m fun j => b (a + j) := by
  induction m with
  | zero => simp [ofBits]
  | succ m ih =>
    rw [← Nat.add_assoc, ofBits_succ, ofBits_succ, ih]
    ring

/-- The integer of the bits of an integer below `2 ^ width` is that integer. -/
theorem ofBits_testBit {width n : ℕ} (hn : n < 2 ^ width) : ofBits width n.testBit = n := by
  refine Nat.eq_of_testBit_eq fun i => ?_
  by_cases hi : i < width
  · rw [testBit_ofBits _ hi]
  · have hw : 2 ^ width ≤ 2 ^ i := Nat.pow_le_pow_right (by decide) (by omega)
    rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le (ofBits_lt width _) hw),
      Nat.testBit_lt_two_pow (lt_of_lt_of_le hn hw)]

end Bits

namespace Reduce

set_option exponentiation.threshold 512 in
theorem value_products (q m : ℕ → ℕ) :
    value 8 (products q m) = value 5 q * value 4 m := by
  simp only [value, products, Finset.sum_range_succ, Finset.sum_range_zero]
  norm_num
  ring

set_option exponentiation.threshold 512 in
theorem value_products_add (q m r : ℕ → ℕ) :
    value 8 (fun i => products q m i + if i < 4 then r i else 0)
      = value 5 q * value 4 m + value 4 r := by
  rw [← value_products]
  simp only [value, Finset.sum_range_succ, Finset.sum_range_zero]
  norm_num
  ring

/-- A row of the long multiplication of limbs is below `2 ^ 130`. -/
theorem products_lt {q m : ℕ → ℕ} (hq : ∀ i < 5, q i < 2 ^ 64) (hm : ∀ i < 4, m i < 2 ^ 64)
    (i : ℕ) : products q m i < 2 ^ 130 := by
  have hterm : ∀ j ∈ Finset.range 4,
      (if j ≤ i ∧ i - j < 5 then q (i - j) * m j else 0) ≤ (2 ^ 64 - 1) * (2 ^ 64 - 1) := by
    intro j hj
    have hj4 := Finset.mem_range.mp hj
    split_ifs with hc
    · exact Nat.mul_le_mul (Nat.le_pred_of_lt (hq (i - j) hc.2)) (Nat.le_pred_of_lt (hm j hj4))
    · exact Nat.zero_le _
  calc products q m i ≤ ∑ _j ∈ Finset.range 4, (2 ^ 64 - 1) * (2 ^ 64 - 1) :=
        Finset.sum_le_sum hterm
    _ < 2 ^ 130 := by norm_num

end Reduce

end Halo2.Gadgets.Utilities.Reduction
