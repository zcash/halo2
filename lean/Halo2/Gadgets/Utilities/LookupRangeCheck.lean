module

public import Halo2.Gadgets.Utilities.RunningSum

/-!
# The lookup range check

`LookupRangeCheckConfig` (`halo2_gadgets/src/utilities/lookup_range_check.rs`)
range-checks a field element with a lookup table of `K`-bit words.

* `copy_check` and `witness_check` (both through `range_check`) lay out a running
  sum `z_0 = element, z_1, …, z_n` and look up each word `z_i - 2^K * z_{i+1}` in
  the table; in strict mode `z_n` is constrained to zero. `RangeCheck` states what
  they provide: the contract of a running-sum decomposition
  (`Halo2.Gadgets.Utilities.RunningSum.Decompose.Contract`) with windows of `K`
  bits, hence in strict mode that the element is below `2^(K n)`.
* `copy_short_check` and `witness_short_check` (both through `short_range_check`)
  look up the element, and the element shifted left by `K - bits` bits, which the
  gate `Short lookup bitshift` ties to the element. `ShortRangeCheck` states what
  they provide: the element is below `2^bits`.

The table is an explicit argument, required only to hold `K`-bit words
(`Halo2.Gadgets.RangeTable`), so that the statements also apply where the range
check shares the first column of the Sinsemilla generator table.

What the chip does not establish: in non-strict mode `range_check` bounds nothing
by itself, since `z_n` is free; the caller must constrain `z_n` (see
`RunningSum.Decompose.Contract.below_mul`).
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.LookupRangeCheck
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace RangeCheck

/-- What `copy_check` and `witness_check` provide, over the checked `element` and
the running sum `zs` that they return: the running sum starts at the element and
decomposes it into `n` words of `K` bits, with `zs n = 0` in strict mode. -/
def Contract (K n : ℕ) (strict : Bool) (element : Fp) (zs : ℕ → Fp) : Prop :=
  zs 0 = element ∧ RunningSum.Decompose.Contract K n strict zs

/-- The constraints of `range_check`: the first cell is (a copy of) the element,
each of the `n` words is looked up in the table, and in strict mode the last
running sum is the constant zero. -/
structure Constraints (K n : ℕ) (strict : Bool) (table : List Fp) (element : Fp)
    (zs : ℕ → Fp) : Prop where
  /-- The running sum starts at the element. -/
  copy : zs 0 = element
  /-- Each word is in the table. -/
  word : ∀ i < n, zs i - zs (i + 1) * ((2 ^ K : ℕ) : Fp) ∈ table
  /-- In strict mode the last running sum is zero. -/
  final : strict = true → zs n = 0

/-- The lookups of `range_check` into a table of `K`-bit words establish its
contract. -/
theorem sound {K n : ℕ} {strict : Bool} {table : List Fp} {element : Fp} {zs : ℕ → Fp}
    (ht : RangeTable K table) (h : Constraints K n strict table element zs) :
    Contract K n strict element zs :=
  ⟨h.copy, RunningSum.Decompose.contract_of_below (fun i hi => ht _ (h.word i hi)) h.final⟩

/-- The running sum of an element satisfies the constraints of `range_check`, with a
table that holds every `K`-bit word: of any element when not strict, and of an
element below `2^(K n)` in strict mode. -/
theorem complete {K n : ℕ} {strict : Bool} {table : List Fp} {element : Fp}
    (ht : FullRangeTable K table) (he : strict = true → Below (2 ^ (K * n)) element) :
    Constraints K n strict table element (RunningSum.sums K element) :=
  ⟨RunningSum.sums_zero K element,
    fun i _ => ht _ (RunningSum.sums_window_below K element i),
    fun hs => RunningSum.sums_eq_zero (by rw [← pow_mul]; exact he hs)⟩

/-- In strict mode, the element is below `2^(K n)`. -/
theorem Contract.below {K n : ℕ} {element : Fp} {zs : ℕ → Fp}
    (h : Contract K n true element zs) : Below (2 ^ (K * n)) element := by
  have hb := h.2.below (Nat.zero_le n)
  rwa [h.1, Nat.sub_zero, ← pow_mul] at hb

/-- In non-strict mode, a bound on the last running sum gives one on the element. -/
theorem Contract.below_mul {K n : ℕ} {strict : Bool} {element : Fp} {zs : ℕ → Fp}
    (h : Contract K n strict element zs) {c : ℕ} (hz : Below c (zs n)) :
    Below (2 ^ (K * n) * c) element := by
  have hb := h.2.below_mul hz (Nat.zero_le n)
  rwa [h.1, Nat.sub_zero, ← pow_mul] at hb

/-- In non-strict mode, a last running sum of zero bounds the element by the words
that it has. -/
theorem Contract.below_of_eq_zero {K n : ℕ} {strict : Bool} {element : Fp} {zs : ℕ → Fp}
    (h : Contract K n strict element zs) (h0 : zs n = 0) :
    Below (2 ^ (K * n)) element := by
  have hb := h.below_mul (c := 1) (by rw [h0]; exact Below.zero (by norm_num))
  rwa [Nat.mul_one] at hb

/-- A strict range check of 10-bit words whose running sum is zero after `m` words
bounds its element by those words. -/
theorem Contract.below_of_eq_zero_at {n m : ℕ} {element : Fp} {zs : ℕ → Fp}
    (h : Contract 10 n true element zs) (hm : m ≤ n)
    (hn : 10 * (n - m) ≤ 254) (h0 : zs m = 0) : Below (2 ^ (10 * m)) element := by
  obtain ⟨h0e, hc⟩ := h
  have hw := hc.1
  have e0 := hc.eq_value (Nat.zero_le n)
  have em := hc.eq_value hm
  rw [h0] at em
  have hlt : RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (n - m) m <
      (2 ^ 10) ^ (n - m) :=
    RunningSum.value_lt _ _ fun i _ hi => hw i (by omega)
  have hp : (2 : ℕ) ^ 254 < p := by norm_num [p]
  have hv : RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (n - m) m < p :=
    lt_of_lt_of_le hlt (le_trans (by rw [← pow_mul]; exact Nat.pow_le_pow_right (by norm_num) hn)
      hp.le)
  have hz : RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (n - m) m = 0 :=
    natCast_inj_of_lt hv (lt_of_le_of_lt (Nat.zero_le _) hv) (by rw [Nat.cast_zero]; exact em.symm)
  have hsplit := RunningSum.value_split (2 ^ 10) (RunningSum.window 10 zs) m (n - m) 0
  rw [show m + (n - m) = n by omega, Nat.zero_add, hz, Nat.mul_zero, Nat.add_zero] at hsplit
  refine ⟨RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) m 0, ?_, ?_⟩
  · have := RunningSum.value_lt (b := 2 ^ 10) (d := RunningSum.window 10 zs) m 0
      fun i _ hi => hw i (by omega)
    rwa [← pow_mul] at this
  · rw [← h0e, e0, Nat.sub_zero, hsplit]

end RangeCheck

namespace ShortRangeCheck

/-- What `copy_short_check` and `witness_short_check` provide, over the checked
`element`: it is below `2^bits`. -/
def Contract (bits : ℕ) (element : Fp) : Prop := Below (2 ^ bits) element

/-- The constraints of `short_range_check`: the element and the shifted element
are looked up in the table, the gate `Short lookup bitshift` relates them through
the fixed cell `inv`, and that cell holds the inverse of `2^bits`. -/
structure Constraints (K bits : ℕ) (table : List Fp) (element shifted inv : Fp) : Prop where
  /-- The element is in the table. -/
  element_word : element ∈ table
  /-- The shifted element is in the table. -/
  shifted_word : shifted ∈ table
  /-- The gate `Short lookup bitshift`. -/
  bitshift : element * ((2 ^ K : ℕ) : Fp) * inv - shifted = 0
  /-- The fixed cell holds `2^(-bits)`. -/
  inv_mul : inv * ((2 ^ bits : ℕ) : Fp) = 1

/-- The lookups and the gate of `short_range_check`, with a table of `K`-bit words
and at most `K` bits, establish its contract. The hypothesis `hK` says that a
`K`-bit word shifted by up to `K` bits does not wrap around the modulus. -/
theorem sound {K bits : ℕ} {table : List Fp} {element shifted inv : Fp}
    (ht : RangeTable K table) (hk : bits ≤ K) (hK : 2 ^ K * 2 ^ K ≤ p)
    (h : Constraints K bits table element shifted inv) : Contract bits element := by
  have hx := ht _ h.element_word
  have hy := ht _ h.shifted_word
  have hpow : ((2 ^ K : ℕ) : Fp) = ((2 ^ (K - bits) : ℕ) : Fp) * ((2 ^ bits : ℕ) : Fp) := by
    rw [← Nat.cast_mul, ← pow_add, Nat.sub_add_cancel hk]
  have hs : shifted = element * ((2 ^ (K - bits) : ℕ) : Fp) := by
    rw [← sub_eq_zero.1 h.bitshift, hpow]
    linear_combination element * ((2 ^ (K - bits) : ℕ) : Fp) * h.inv_mul
  rw [hs] at hy
  have hle : 2 ^ (K - bits) ≤ 2 ^ K := Nat.pow_le_pow_right (by decide) (Nat.sub_le K bits)
  have hKp : 2 ^ K ≤ p :=
    Nat.le_trans (Nat.le_mul_of_pos_right _ (Nat.pow_pos (by decide))) hK
  refine Below.of_mul (s := 2 ^ (K - bits)) ?_ hKp ?_ hx hy
  · exact Nat.le_trans (Nat.mul_le_mul_left _ hle) hK
  · rw [← pow_add, Nat.add_sub_cancel' hk]

/-- An element below `2^bits` satisfies the constraints of `short_range_check`, with
a table that holds every `K`-bit word and at most `K` bits: the shifted element is
the element times `2^(K - bits)`, and the fixed cell is the inverse of `2^bits`. -/
theorem complete {K bits : ℕ} {table : List Fp} {element : Fp}
    (ht : FullRangeTable K table) (hk : bits ≤ K) (he : Below (2 ^ bits) element) :
    Constraints K bits table element (element * ((2 ^ (K - bits) : ℕ) : Fp))
      (((2 ^ bits : ℕ) : Fp)⁻¹) := by
  have hpow : ((2 ^ K : ℕ) : Fp) = ((2 ^ (K - bits) : ℕ) : Fp) * ((2 ^ bits : ℕ) : Fp) := by
    rw [← Nat.cast_mul, ← pow_add, Nat.sub_add_cancel hk]
  have hinv : (((2 ^ bits : ℕ) : Fp))⁻¹ * ((2 ^ bits : ℕ) : Fp) = 1 :=
    inv_mul_cancel₀ (natCast_two_pow_ne_zero bits)
  refine ⟨ht _ (he.mono (Nat.pow_le_pow_right (by decide) hk)), ht _ ?_, ?_, hinv⟩
  · obtain ⟨j, hj, rfl⟩ := he
    rw [← Nat.cast_mul]
    refine Below.natCast ?_
    calc j * 2 ^ (K - bits) < 2 ^ bits * 2 ^ (K - bits) :=
          Nat.mul_lt_mul_of_pos_right hj (Nat.pow_pos (by decide))
      _ = 2 ^ K := by rw [← pow_add, Nat.add_sub_cancel' hk]
  · rw [hpow]
    linear_combination element * ((2 ^ (K - bits) : ℕ) : Fp) * hinv

/-- Two `10`-bit words shifted against each other do not wrap around the modulus:
the side condition of `sound` for the table that every halo2 gadget uses. -/
theorem ten_bits : 2 ^ 10 * 2 ^ 10 ≤ p := by
  unfold p
  norm_num

end ShortRangeCheck

end Halo2.Gadgets.Utilities.LookupRangeCheck
