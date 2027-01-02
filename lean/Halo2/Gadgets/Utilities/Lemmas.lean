module

import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Utilities.Bits
public import Halo2.Gadgets.Utilities.Range

/-!
# Bridges between the transcription's predicates and the base field

`halo2_proofs::dev::lean` states a Boolean check as `IsBool`, a small range check
as `InRange`, and a lookup as the existence of a table row that the looked-up
expressions equal. The lemmas here are those that the proofs of both `sound` and
`complete` use: a Boolean check as a bit, and a lookup into the first column of a
table of three columns. The other bridges are in `Halo2/Gadgets/Utilities/Sound.lean`,
from each predicate to a bit, a natural number below a bound, and membership in a
list, and in `Halo2/Gadgets/Utilities/Assignment.lean`, back to each predicate.

They also define what `LookupRangeCheckConfig`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`) needs of its table: that it
holds only `K`-bit words (`RangeTable`), for `sound`, and that it holds every
`K`-bit word (`FullRangeTable`), for `complete`, with the table that the chip
assigns (`rangeTable`).

The last section is about `lebs2ip`: the integer of a concatenation of bit sequences,
its bound, its bits, and that it determines a bit sequence of a given length; and about
the integer of words below a bound (`words_lt`).
-/

@[expose] public section

namespace Halo2.Gadgets
open Halo2 Halo2.Gadgets.Pasta

/-! ## Boolean checks -/

/-- A satisfied Boolean check holds a bit. -/
theorem eq_zero_or_one_of_isBool {x : Fp} (g : IsBool x) : x = 0 ∨ x = 1 := by
  unfold IsBool at g
  rw [Nat.cast_one, Nat.cast_zero] at g
  rcases mul_eq_zero.mp g with g | g
  · exact Or.inl g
  · exact Or.inr (sub_eq_zero.mp g).symm

/-- The Boolean check holds exactly of a bit. -/
theorem isBool_iff {x : Fp} : IsBool x ↔ x = 0 ∨ x = 1 := by
  refine ⟨eq_zero_or_one_of_isBool, fun h => ?_⟩
  unfold IsBool
  rw [Nat.cast_one, Nat.cast_zero]
  rcases h with rfl | rfl <;> simp

/-- The Boolean check holds of a root of `x * (1 - x)`, the form in which the gadget
modules state that a cell is a bit. -/
theorem isBool_of_mul {x : Fp} (h : x * (1 - x) = 0) : IsBool x := by
  simpa [IsBool] using h

/-! ## Range checks -/

/-- No power of two is zero in the base field. -/
theorem natCast_two_pow_ne_zero (k : ℕ) : ((2 ^ k : ℕ) : Fp) ≠ 0 := by
  have h : ((2 : ℕ) : Fp) ≠ 0 := by
    rw [Ne, ZMod.natCast_eq_zero_iff]
    exact fun h => absurd (Nat.le_of_dvd (by norm_num) h) (by norm_num [p])
  rw [Nat.cast_pow]
  exact pow_ne_zero _ h

/-! ## Lookups -/

/-- The words of a lookup table column are all `K`-bit: what a range check by
lookup needs of its table. -/
def RangeTable (K : ℕ) (T : List Fp) : Prop := ∀ t ∈ T, Below (2 ^ K) t

/-- The table of all `K`-bit words, in order, as `LookupRangeCheckConfig::load`
assigns it. -/
def rangeTable (K : ℕ) : List Fp := (List.range (2 ^ K)).map fun j : ℕ => (j : Fp)

/-- Membership in the table of all `K`-bit words is being a `K`-bit word. -/
theorem mem_rangeTable_iff {K : ℕ} {x : Fp} : x ∈ rangeTable K ↔ Below (2 ^ K) x := by
  unfold rangeTable Below
  constructor
  · intro h
    obtain ⟨j, hj, e⟩ := List.mem_map.mp h
    exact ⟨j, List.mem_range.mp hj, e.symm⟩
  · rintro ⟨j, hj, e⟩
    exact List.mem_map.mpr ⟨j, List.mem_range.mpr hj, e.symm⟩

/-- Every `K`-bit word is in the lookup table column: what a range check by lookup
needs of its table to accept every value in range. -/
def FullRangeTable (K : ℕ) (T : List Fp) : Prop := ∀ t, Below (2 ^ K) t → t ∈ T

/-- The table of all `K`-bit words holds every `K`-bit word. -/
theorem rangeTable_fullRangeTable (K : ℕ) : FullRangeTable K (rangeTable K) :=
  fun _ h => mem_rangeTable_iff.mpr h

/-- A lookup of one expression into the first column of a table of three columns
holds of the first entry of a row. -/
theorem lookup_of_mem_fst {T : List (Fp × Fp × Fp)} {e : Fp} (h : e ∈ T.map Prod.fst) :
    ∃ f g k : Fp, All [(f, g, k) ∈ T, e = f] := by
  obtain ⟨⟨f, g, k⟩, hmem, rfl⟩ := List.mem_map.mp h
  exact ⟨f, g, k, hmem, rfl, trivial⟩

/-! ## Bit sequences -/

/-- The integer of a concatenation of bit sequences. -/
theorem lebs2ip_append : ∀ a b : List Bool,
    lebs2ip (a ++ b) = lebs2ip a + 2 ^ a.length * lebs2ip b
  | [], b => by simp [lebs2ip]
  | x :: a, b => by
    have e : ∀ (y : Bool) (L : List Bool), lebs2ip (y :: L) = y.toNat + 2 * lebs2ip L :=
      fun _ _ => rfl
    rw [List.cons_append, e, e, lebs2ip_append a b, List.length_cons]
    ring

/-- Bit sequences of one length with one value are equal. -/
theorem bits_eq_of_lebs2ip : ∀ {L M : List Bool}, L.length = M.length →
    lebs2ip L = lebs2ip M → L = M
  | [], [], _, _ => rfl
  | [], _ :: _, h, _ => by simp at h
  | _ :: _, [], h, _ => by simp at h
  | x :: L, y :: M, h, e => by
    have c : ∀ (z : Bool) (N : List Bool), lebs2ip (z :: N) = z.toNat + 2 * lebs2ip N :=
      fun _ _ => rfl
    rw [c, c] at e
    have hl : L.length = M.length := by simpa using h
    have : x = y ∧ lebs2ip L = lebs2ip M := by
      cases x <;> cases y <;> simp only [Bool.toNat_false, Bool.toNat_true] at e <;>
        simp <;> omega
    rw [this.1, bits_eq_of_lebs2ip hl this.2]

/-- The integer of a bit sequence is below two to its length. -/
theorem lebs2ip_lt_pow : ∀ L : List Bool, lebs2ip L < 2 ^ L.length
  | [] => by simp [lebs2ip]
  | x :: L => by
    have := lebs2ip_lt_pow L
    have e : lebs2ip (x :: L) = x.toNat + 2 * lebs2ip L := rfl
    rw [e, List.length_cons, pow_succ]
    cases x <;> simp <;> omega

/-- The integer of at most `n` bits is below `2^n`. -/
theorem lebs2ip_lt : ∀ (L : List Bool) (n : ℕ), L.length ≤ n → lebs2ip L < 2 ^ n
  | [], n, _ => by simp [lebs2ip]
  | b :: bs, 0, h => by simp at h
  | b :: bs, n + 1, h => by
    have ih := lebs2ip_lt bs n (by simpa using h)
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, pow_succ]
    cases b <;> simp <;> omega

/-- Bit `t` of the integer of a bit sequence is bit `t` of the sequence. -/
theorem testBit_lebs2ip : ∀ (L : List Bool) (t : ℕ), (lebs2ip L).testBit t = L.getD t false
  | [], t => by simp [lebs2ip]
  | b :: bs, 0 => by
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, Nat.testBit_zero]
    cases b <;> simp
  | b :: bs, t + 1 => by
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, Nat.testBit_succ, List.getD_cons_succ, ← testBit_lebs2ip bs t]
    congr 1
    cases b <;> simp
    omega

/-- The integer of words below `B`, the least significant first, is below `B` to the
number of words. -/
theorem words_lt {B : ℕ} (s : Vector ℕ 8) (hs : ∀ i : Fin 8, s[i] < B) : ∀ l : List (Fin 8),
    l.foldr (fun i n => s[i] + B * n) 0 < B ^ l.length
  | [] => by simp
  | i :: l => by
    have ih := words_lt s hs l
    have hi := hs i
    rw [List.foldr_cons, List.length_cons, pow_succ]
    calc s[i] + B * _ < B * (_ + 1) := by rw [Nat.mul_succ]; omega
      _ ≤ B * B ^ l.length := Nat.mul_le_mul_left _ ih
      _ = B ^ l.length * B := Nat.mul_comm _ _

end Halo2.Gadgets
