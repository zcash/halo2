module

import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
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

end Halo2.Gadgets
