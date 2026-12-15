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
and membership in a list. Each is given in both directions: from the predicate, for
a proof of `sound`, and to the predicate, for a proof of `complete` or of a shape.

They also define what `LookupRangeCheckConfig`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`) needs of its table: that it
holds only `K`-bit words (`RangeTable`), for `sound`, and that it holds every
`K`-bit word (`FullRangeTable`), for `complete`. The file ends with a square root of
a square of the base field and a fact about divisibility, which several gadgets use.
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

/-- A satisfied Boolean check holds a value below `2`. -/
theorem below_two_of_isBool {x : Fp} (g : IsBool x) : Below 2 x := by
  rcases eq_zero_or_one_of_isBool g with rfl | rfl
  · exact ⟨0, by decide, by simp⟩
  · exact ⟨1, by decide, by simp⟩

/-! ## Range checks -/

/-- No power of two is zero in the base field. -/
theorem natCast_two_pow_ne_zero (k : ℕ) : ((2 ^ k : ℕ) : Fp) ≠ 0 := by
  have h : ((2 : ℕ) : Fp) ≠ 0 := by
    rw [Ne, ZMod.natCast_eq_zero_iff]
    exact fun h => absurd (Nat.le_of_dvd (by norm_num) h) (by norm_num [p])
  rw [Nat.cast_pow]
  exact pow_ne_zero _ h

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

/-- One of `0, ..., m` is a root of the range polynomial `x * (1 - x) * ... * (m - x)`. -/
theorem rangeProduct_eq_zero_of_le {x : Fp} :
    ∀ m k : ℕ, k ≤ m → x = (k : Fp) → rangeProduct x m = 0
  | 0, k, hk, e => by
    obtain rfl : k = 0 := Nat.le_zero.mp hk
    rw [Nat.cast_zero] at e
    exact e
  | m + 1, k, hk, e => by
    have h' : rangeProduct x (m + 1) = rangeProduct x m * (((m + 1 : ℕ) : Fp) - x) := rfl
    rw [h']
    rcases Nat.lt_or_ge k (m + 1) with hlt | hge
    · rw [rangeProduct_eq_zero_of_le m k (Nat.le_of_lt_succ hlt) e, zero_mul]
    · obtain rfl : k = m + 1 := Nat.le_antisymm hk hge
      rw [e, sub_self, mul_zero]

/-- A value below the bound satisfies the range check. -/
theorem inRange_of_below {n : ℕ} {x : Fp} (h : Below n x) : InRange n x := by
  obtain ⟨k, hk, e⟩ := h
  unfold InRange
  rw [Nat.cast_zero]
  exact rangeProduct_eq_zero_of_le (n - 1) k (by omega) e

/-- The range check holds exactly of a value below its bound. -/
theorem inRange_iff {n : ℕ} (hn : 0 < n) {x : Fp} : InRange n x ↔ Below n x :=
  ⟨below_of_inRange hn, inRange_of_below⟩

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

/-- Every `K`-bit word is in the lookup table column: what a range check by lookup
needs of its table to accept every value in range. -/
def FullRangeTable (K : ℕ) (T : List Fp) : Prop := ∀ t, Below (2 ^ K) t → t ∈ T

/-- The table of all `K`-bit words holds every `K`-bit word. -/
theorem rangeTable_fullRangeTable (K : ℕ) : FullRangeTable K (rangeTable K) :=
  fun _ h => mem_rangeTable_iff.mpr h

/-- A lookup of one expression into a table of one column holds of an expression
in the table. -/
theorem lookup_of_mem {T : List Fp} {e : Fp} (h : e ∈ T) : ∃ f : Fp, All [f ∈ T, e = f] :=
  ⟨e, h, rfl, trivial⟩

/-- A lookup of one expression into the first column of a table of three columns
holds of the first entry of a row. -/
theorem lookup_of_mem_fst {T : List (Fp × Fp × Fp)} {e : Fp} (h : e ∈ T.map Prod.fst) :
    ∃ f g k : Fp, All [(f, g, k) ∈ T, e = f] := by
  obtain ⟨⟨f, g, k⟩, hmem, rfl⟩ := List.mem_map.mp h
  exact ⟨f, g, k, hmem, rfl, trivial⟩

/-- A lookup of three expressions into a table of three columns holds of a row. -/
theorem lookup₃_of_mem {T : List (Fp × Fp × Fp)} {e₁ e₂ e₃ : Fp} (h : (e₁, e₂, e₃) ∈ T) :
    ∃ f g k : Fp, All [(f, g, k) ∈ T, e₁ = f, e₂ = g, e₃ = k] :=
  ⟨e₁, e₂, e₃, h, rfl, rfl, rfl, trivial⟩

/-! ## Square roots and divisibility -/

/-- A square root of a square of the base field. -/
noncomputable def sqrtOf (a : Fp) : Fp := Classical.epsilon fun r => a = r * r

theorem sqrtOf_mul_self {a : Fp} (h : IsSquare a) : sqrtOf a * sqrtOf a = a :=
  (Classical.epsilon_spec h).symm

/-- An integer strictly between two consecutive multiples of `Q`, among `-Q`, `0`,
`Q`, and `2 * Q`, is not a multiple of `Q`. -/
theorem not_dvd_of_between {Q s : ℤ}
    (h : (0 < s ∧ s < Q) ∨ (-Q < s ∧ s < 0) ∨ (Q < s ∧ s < 2 * Q)) : ¬Q ∣ s := by
  intro hd
  rcases h with ⟨h0, h1⟩ | ⟨h0, h1⟩ | ⟨h0, h1⟩
  · exact absurd (Int.le_of_dvd h0 hd) (not_le.mpr h1)
  · exact absurd (Int.le_of_dvd (by omega) (dvd_neg.mpr hd)) (by omega)
  · exact absurd (Int.le_of_dvd (by omega) (dvd_sub hd (dvd_refl Q))) (by omega)

end Halo2.Gadgets
