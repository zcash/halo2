module

public import Halo2.CI.LookupRangeCheck.WitnessCheck
public import Halo2.Proofs.Assigning

/-!
# The `LookupRangeCheck` fixture is satisfiable

The converse of `Halo2/CI/LookupRangeCheck/WitnessCheck.lean`: for every element below
`2^60` for the strict `witness_check` of the fixture, and every element for the
non-strict one, there are cells that satisfy the whole circuit, in which the two
regions witness those elements and hold their running sums.

The proof has the three layers of a proof that a circuit is satisfiable.
`LookupRangeCheck.RangeCheck.complete` gives running sums that satisfy the
constraints of the instruction. `rangeCheckRegion` is the region with a running sum
in the column of the chip, and `rangeCheckRegion_strict` and `rangeCheckRegion_shape`
prove a shape of it from those constraints. `Circuit.complete` builds the cells of
the circuit from the two regions.
-/

@[expose] public section

namespace Halo2.CI.LookupRangeCheck
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- The table of the fixture holds every 10-bit word. -/
theorem table_idx_fullRangeTable : FullRangeTable 10 (Table.«table_idx» : List Fp) :=
  fun _ h => mem_table_idx_iff.mpr h

/-- In running-sum mode (both selectors enabled), the lookup holds when the word
`z_i - 2^10 * z_{i+1}` is in the table. -/
theorem Lookup.lookup0.of_running {r : Region Fp} {o : Int}
    (h : r.advice 0 o - r.advice 0 (o + 1) * ((2 ^ 10 : ℕ) : Fp) ∈ (Table.«table_idx» : List Fp)) :
    Lookup.lookup0 r o (enabled [0, 1]) := by
  have e : r.advice 0 o - r.advice 0 (o + 1) * ((2 ^ 10 : ℕ) : Fp) =
      enabled [0, 1] 0 * (enabled [0, 1] 1 * (r.advice 0 o - r.advice 0 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled [0, 1] 1) * r.advice 0 o) := by
    simp [enabled]
  rw [e] at h
  exact lookup_of_mem h

/-- Lookup 0 holds of the rows where none of its selectors is enabled: zero is in the
table. -/
theorem Lookup.lookup0.disabled_holds : Lookup.lookup0.disabled (F := Fp) :=
  lookup_of_mem (mem_table_idx_iff.mpr (Below.natCast (by decide)))

/-- The region of a `range_check`: the running sum `zs` in advice column 0. -/
def rangeCheckRegion (zs : ℕ → Fp) : Region Fp := Region.ofColumns [Column.rows zs] []

/-- The running sum of the region of a `range_check` is the one it was built from. -/
theorem zs_rangeCheckRegion (f : ℕ → Fp) : zs (rangeCheckRegion f) = f := rfl

/-- A running sum that satisfies the constraints of a strict `range_check` of six
words makes a region of the shape `Witness element`. -/
theorem rangeCheckRegion_strict {element : Fp} {f : ℕ → Fp}
    (h : LookupRangeCheck.RangeCheck.Constraints 10 6 true Table.«table_idx» element f) :
    Shape.«Witness element» (rangeCheckRegion f) := by
  constructor
  case «z_6» => exact (h.final rfl).trans Nat.cast_zero.symm
  for_fields k < 6, "lookup0 @ " 0 "" => exact Lookup.lookup0.of_running (h.word k (by decide))

/-- A running sum that satisfies the constraints of a non-strict `range_check` of six
words makes a region of the shape `Witness element #1`. -/
theorem rangeCheckRegion_shape {element : Fp} {f : ℕ → Fp}
    (h : LookupRangeCheck.RangeCheck.Constraints 10 6 false Table.«table_idx» element f) :
    Shape.«Witness element #1» (rangeCheckRegion f) := by
  constructor
  for_fields k < 6, "lookup0 @ " 0 "" => exact Lookup.lookup0.of_running (h.word k (by decide))

/-- The fixture is satisfiable for every pair of honest inputs: an element `x` below
`2^60` for the strict check and any element `y` for the non-strict check. The cells
witness `x` and `y`, and hold the running sums that `witness_check` returns. -/
theorem Circuit.complete {x : Fp} (hx : Below (2 ^ 60) x) (y : Fp) (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧
      Cell.«Witness element».«Witness element» c.«Lookup 6 #0» = x ∧
      zs c.«Lookup 6 #0» = RunningSum.sums 10 x ∧
      Cell.«Witness element #1».«Witness element» c.«Lookup 6 #1» = y ∧
      zs c.«Lookup 6 #1» = RunningSum.sums 10 y := by
  have h0 := LookupRangeCheck.RangeCheck.complete (n := 6) (strict := true)
    table_idx_fullRangeTable (fun _ => hx)
  have h1 := LookupRangeCheck.RangeCheck.complete (n := 6) (strict := false) (element := y)
    table_idx_fullRangeTable (fun h => nomatch h)
  exact ⟨⟨rangeCheckRegion (RunningSum.sums 10 x), rangeCheckRegion (RunningSum.sums 10 y)⟩,
    ⟨rangeCheckRegion_strict h0, rangeCheckRegion_shape h1, Lookup.lookup0.disabled_holds⟩,
    h0.copy, rfl, h1.copy, rfl⟩

end Halo2.CI.LookupRangeCheck
