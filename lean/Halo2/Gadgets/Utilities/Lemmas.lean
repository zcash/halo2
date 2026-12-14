module

import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Utilities.Range

/-!
# Bridges between the transcription's predicates and the base field

`halo2_proofs::dev::lean` states a Boolean check as `IsBool`, a small range check
as `InRange`, and a lookup as the existence of a table row that the looked-up
expressions equal. The lemmas here restate the Boolean check over the Pallas base
field, as a bit and as a root of `x * (1 - x)`, the form in which the gadget modules
state that a cell is a bit. The bridges from each predicate to a bit, a natural
number below a bound, and membership in a list are in
`Halo2/Gadgets/Utilities/Sound.lean`. They also define what it is for a lookup table
to be a table of `K`-bit words, which is all that `LookupRangeCheckConfig`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`) needs of its table, and the
table that the chip assigns (`rangeTable`).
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

end Halo2.Gadgets
