module

import Mathlib.Tactic.LinearCombination
public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Utilities.Range

/-!
# Bridges from the transcription's predicates to the base field

`halo2_proofs::dev::lean` states a Boolean check as `IsBool`, a small range check
as `InRange`, and a lookup as the existence of a table row that the looked-up
expressions equal. The lemmas here restate each of them, over the Pallas base
field, in the form the gadget modules use: a bit, a natural number below a bound,
and membership in a list. They also define what it is for a lookup table to be a
table of `K`-bit words, which is all that `LookupRangeCheckConfig`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`) needs of its table.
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

/-- A satisfied Boolean check holds a value below `2`. -/
theorem below_two_of_isBool {x : Fp} (g : IsBool x) : Below 2 x := by
  rcases eq_zero_or_one_of_isBool g with rfl | rfl
  · exact ⟨0, by decide, by simp⟩
  · exact ⟨1, by decide, by simp⟩

/-! ## Range checks -/

/-- A root of the range polynomial `x * (1 - x) * ... * (m - x)` is one of
`0, ..., m`. -/
theorem exists_le_of_rangeProduct_eq_zero {x : Fp} :
    ∀ m : ℕ, rangeProduct x m = 0 → ∃ k : ℕ, k ≤ m ∧ x = (k : Fp)
  | 0, h => ⟨0, le_rfl, by rw [Nat.cast_zero]; exact h⟩
  | m + 1, h => by
    have h' : rangeProduct x m * (((m + 1 : ℕ) : Fp) - x) = 0 := h
    rcases mul_eq_zero.mp h' with h' | h'
    · obtain ⟨k, hk, e⟩ := exists_le_of_rangeProduct_eq_zero m h'
      exact ⟨k, Nat.le_succ_of_le hk, e⟩
    · exact ⟨m + 1, le_rfl, (sub_eq_zero.mp h').symm⟩

/-- A satisfied range check holds a natural number less than its bound. -/
theorem exists_lt_of_inRange {n : ℕ} (hn : 0 < n) {x : Fp} (g : InRange n x) :
    ∃ k : ℕ, k < n ∧ x = (k : Fp) := by
  unfold InRange at g
  rw [Nat.cast_zero] at g
  obtain ⟨k, hk, e⟩ := exists_le_of_rangeProduct_eq_zero (n - 1) g
  exact ⟨k, by omega, e⟩

/-- A satisfied range check holds a value below its bound. -/
theorem below_of_inRange {n : ℕ} (hn : 0 < n) {x : Fp} (g : InRange n x) : Below n x :=
  exists_lt_of_inRange hn g

/-! ## Lookups -/

/-- A lookup of one expression into a table of one column: the expression is in
the table. -/
theorem mem_of_lookup {T : List Fp} {e : Fp} (h : ∃ f : Fp, All [f ∈ T, e = f]) : e ∈ T := by
  obtain ⟨f, hf, he, -⟩ := h
  exact he ▸ hf

/-- A lookup of one expression into the first column of a table of three columns:
the expression is the first entry of a row. -/
theorem mem_fst_of_lookup {T : List (Fp × Fp × Fp)} {e : Fp}
    (h : ∃ f g k : Fp, All [(f, g, k) ∈ T, e = f]) : e ∈ T.map Prod.fst := by
  obtain ⟨f, g, k, hf, he, -⟩ := h
  exact he ▸ List.mem_map_of_mem (f := Prod.fst) hf

/-- A lookup of three expressions into a table of three columns: they are a row. -/
theorem mem_of_lookup₃ {T : List (Fp × Fp × Fp)} {e₁ e₂ e₃ : Fp}
    (h : ∃ f g k : Fp, All [(f, g, k) ∈ T, e₁ = f, e₂ = g, e₃ = k]) : (e₁, e₂, e₃) ∈ T := by
  obtain ⟨f, g, k, hf, h₁, h₂, h₃, -⟩ := h
  rw [h₁, h₂, h₃]
  exact hf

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

/-- The table of all `K`-bit words is a table of `K`-bit words. -/
theorem rangeTable_rangeTable (K : ℕ) : RangeTable K (rangeTable K) :=
  fun _ h => mem_rangeTable_iff.mp h

end Halo2.Gadgets
