module

public import Halo2.CI.LookupRangeCheck.Table

/-!
# Check of `witness_check` against the `LookupRangeCheck` fixture

The fixture transcribes `MyLookupCircuit` (`halo2_gadgets/src/utilities/lookup_range_check.rs`)
with `num_words = 6`. It calls `LookupRangeCheck::witness_check` twice: in strict
mode, which produced the region `Lookup 6 #0` with the shape `Witness element`, and
in non-strict mode, which produced the region `Lookup 6 #1` with the shape
`Witness element #1`. The theorems prove the instruction's contract from each shape,
over the witnessed element and the running sum in advice column 0, and conclude from
the circuit alone that the element of the first region is below `2^60`.
-/

@[expose] public section

namespace Halo2.CI.LookupRangeCheck
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

variable {r : Region Fp}

/-- The running sum of a region: the cells of advice column 0, by offset. -/
def zs (r : Region Fp) (i : ℕ) : Fp := r.advice 0 i

/-- The strict `witness_check` of six words: its running sum decomposes the
element into six 10-bit words and ends in zero. -/
theorem witness_check_strict_contract (h : Shape.«Witness element» r) :
    LookupRangeCheck.RangeCheck.Contract 10 6 true
      (Cell.«Witness element».«Witness element» r) (zs r) := by
  refine LookupRangeCheck.RangeCheck.sound table_idx_rangeTable ⟨rfl, ?_, fun _ => ?_⟩
  · intro i hi
    interval_cases i
    · exact Lookup.lookup0.running h.«lookup0 @ 0»
    · exact Lookup.lookup0.running h.«lookup0 @ 1»
    · exact Lookup.lookup0.running h.«lookup0 @ 2»
    · exact Lookup.lookup0.running h.«lookup0 @ 3»
    · exact Lookup.lookup0.running h.«lookup0 @ 4»
    · exact Lookup.lookup0.running h.«lookup0 @ 5»
  · exact h.«z_6».trans Nat.cast_zero

/-- The non-strict `witness_check` of six words: its running sum decomposes the
element into six 10-bit words and an unconstrained last cell. -/
theorem witness_check_contract (h : Shape.«Witness element #1» r) :
    LookupRangeCheck.RangeCheck.Contract 10 6 false
      (Cell.«Witness element #1».«Witness element» r) (zs r) := by
  refine LookupRangeCheck.RangeCheck.sound table_idx_rangeTable ⟨rfl, ?_, fun h => nomatch h⟩
  intro i hi
  interval_cases i
  · exact Lookup.lookup0.running h.«lookup0 @ 0»
  · exact Lookup.lookup0.running h.«lookup0 @ 1»
  · exact Lookup.lookup0.running h.«lookup0 @ 2»
  · exact Lookup.lookup0.running h.«lookup0 @ 3»
  · exact Lookup.lookup0.running h.«lookup0 @ 4»
  · exact Lookup.lookup0.running h.«lookup0 @ 5»

/-- In the circuit, the element that the strict check of `Lookup 6 #0` witnesses is
below `2^60`. -/
theorem witness_check_strict_below {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    Below (2 ^ 60) (Cell.«Witness element».«Witness element» c.«Lookup 6 #0») :=
  (witness_check_strict_contract h.«Lookup 6 #0»).below

/-- In the circuit, the element that the non-strict check of `Lookup 6 #1` witnesses is
its six 10-bit words plus `2^60` times its last running sum, which nothing
constrains. -/
theorem witness_check_value {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    Cell.«Witness element #1».«Witness element» c.«Lookup 6 #1» =
      ((RunningSum.value (2 ^ 10) (RunningSum.window 10 (zs c.«Lookup 6 #1»)) 6 0 : ℕ) : Fp) +
        Cell.«Witness element #1».«z_6» c.«Lookup 6 #1» * (((2 ^ 10) ^ 6 : ℕ) : Fp) :=
  (witness_check_contract h.«Lookup 6 #1»).2.2.1 0 (by decide)

end Halo2.CI.LookupRangeCheck
