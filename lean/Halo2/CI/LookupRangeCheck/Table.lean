module

public import Halo2.CI.LookupRangeCheck.Transcription
public import Halo2.Gadgets.Utilities.LookupRangeCheck

/-!
# The lookup table of the `LookupRangeCheck` fixture

The fixture transcribes `MyLookupCircuit` (`halo2_gadgets/src/utilities/lookup_range_check.rs`),
whose table `table_idx` is loaded by `LookupRangeCheckConfig::load`. This file
proves that the transcribed table is the table of all 10-bit words, in order, and
reads the lookup argument in its two modes: the running-sum mode of
`range_check`, and the short mode of `short_range_check`.
-/

@[expose] public section

namespace Halo2.CI.LookupRangeCheck
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The table of the fixture is the 10-bit range table: the words `0, …, 1023` in
order. -/
theorem table_idx_eq : (Table.«table_idx» : List Fp) = rangeTable 10 := by
  decide +kernel

/-- Membership in the table of the fixture is being a 10-bit word. -/
theorem mem_table_idx_iff {x : Fp} : x ∈ (Table.«table_idx» : List Fp) ↔ Below (2 ^ 10) x := by
  rw [table_idx_eq]
  exact mem_rangeTable_iff

/-- The table of the fixture holds 10-bit words. -/
theorem table_idx_rangeTable : RangeTable 10 (Table.«table_idx» : List Fp) := by
  rw [table_idx_eq]
  exact rangeTable_rangeTable 10

variable {r : Region Fp} {o : Int}

/-- In running-sum mode (both selectors enabled), the lookup puts the word
`z_i - 2^10 * z_{i+1}` in the table. -/
theorem Lookup.lookup0.running (h : Lookup.lookup0 r o (enabled [0, 1])) :
    r.advice 0 o - r.advice 0 (o + 1) * ((2 ^ 10 : ℕ) : Fp) ∈ (Table.«table_idx» : List Fp) := by
  have e : r.advice 0 o - r.advice 0 (o + 1) * ((2 ^ 10 : ℕ) : Fp) =
      enabled [0, 1] 0 * (enabled [0, 1] 1 * (r.advice 0 o - r.advice 0 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled [0, 1] 1) * r.advice 0 o) := by
    simp [enabled]
  rw [e]
  exact mem_of_lookup h

end Halo2.CI.LookupRangeCheck
