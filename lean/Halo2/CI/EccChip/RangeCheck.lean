module

import Mathlib.Tactic.IntervalCases
public import Halo2.CI.EccChip.Transcription
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Utilities.LookupRangeCheck

/-!
# Check of `copy_check` and `witness_check` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). Its
variable-base multiplications call `LookupRangeCheck::copy_check`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`) with 13 words in non-strict
mode from `halo2_gadgets/src/ecc/chip/mul/overflow.rs`, which produced the
regions of shape `13 words range check`; its multiplications by a base-field
element call `witness_check` with 13 words in non-strict mode from
`halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`, which produced the
regions of shape `Witness element`. This file proves that the table of the
fixture is the 10-bit range table, proves the contract of each instruction from
its shape, over the checked element and the running sum in advice column 9, and
shows that the namespace `overflow check` of a variable-base multiplication
supplies the copy of the element.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- The lookup table of the fixture is the 10-bit range table: the words
`0, …, 1023` in order. -/
theorem lookup_table_idx_eq : (Table.«table_idx» : List Fp) = rangeTable 10 := by
  decide +kernel

/-- The lookup table of the fixture holds 10-bit words. -/
theorem lookup_table_idx_rangeTable : RangeTable 10 (Table.«table_idx» : List Fp) := by
  rw [lookup_table_idx_eq]
  exact rangeTable_rangeTable 10

/-- The running sum of a lookup range check region: the cells of advice column 9,
by offset. -/
def rangeCheckCells (r : Region Fp) (i : ℕ) : Fp := r.advice 9 i

/-- In running-sum mode (both selectors enabled), the lookup puts the word
`z_i - 2^10 * z_{i+1}` in the table. -/
theorem lookup0_running {r : Region Fp} {o : ℤ} (h : Lookup.lookup0 r o (enabled [0, 1])) :
    r.advice 9 o - r.advice 9 (o + 1) * ((2 ^ 10 : ℕ) : Fp) ∈ (Table.«table_idx» : List Fp) := by
  have e : r.advice 9 o - r.advice 9 (o + 1) * ((2 ^ 10 : ℕ) : Fp) =
      enabled [0, 1] 0 * (enabled [0, 1] 1 * (r.advice 9 o - r.advice 9 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled [0, 1] 1) * r.advice 9 o) := by
    simp [enabled]
  rw [e]
  exact mem_of_lookup h

/-- A region of the non-strict `copy_check` of 13 words: its running sum starts at
the copied element and decomposes it into thirteen 10-bit words and an
unconstrained last cell. The copy constraint is the hypothesis `he`. -/
theorem copy_check_contract {r : Region Fp} (h : Shape.«13 words range check» r)
    {element : Fp} (he : Cell.«13 words range check».«z_0» r = element) :
    LookupRangeCheck.RangeCheck.Contract 10 13 false element (rangeCheckCells r) := by
  refine LookupRangeCheck.RangeCheck.sound lookup_table_idx_rangeTable
    ⟨he, fun i hi => ?_, fun h => nomatch h⟩
  interval_cases i
  each_field g := h "lookup0 @ " 0 "" => exact lookup0_running g

/-- A region of the non-strict `witness_check` of 13 words: its running sum
decomposes the witnessed element into thirteen 10-bit words and an unconstrained
last cell. -/
theorem witness_check_contract {r : Region Fp} (h : Shape.«Witness element» r) :
    LookupRangeCheck.RangeCheck.Contract 10 13 false
      (Cell.«Witness element».«Witness element» r) (rangeCheckCells r) := by
  refine LookupRangeCheck.RangeCheck.sound lookup_table_idx_rangeTable
    ⟨rfl, fun i hi => ?_, fun h => nomatch h⟩
  interval_cases i
  each_field g := h "lookup0 @ " 0 "" => exact lookup0_running g

/-- In the overflow check of a variable-base multiplication, the `copy_check` of the
region `decompose s_{0..=129}` decomposes the cell `s = alpha + k_254 ⋅ 2^130` of
the region of that name: the namespace supplies the copy. -/
theorem copy_check_contract_overflow {n : Namespace.«overflow check».Cells Fp}
    (h : Namespace.«overflow check».Constraints n) :
    LookupRangeCheck.RangeCheck.Contract 10 13 false
      (Cell.«s = alpha + k_254 ⋅ 2^130».«s = alpha + k_254 ⋅ 2^130»
        n.«s = alpha + k_254 ⋅ 2^130»)
      (rangeCheckCells n.«decompose s_{0..=129}») :=
  copy_check_contract h.«decompose s_{0..=129}» h.«decompose s_{0..=129} / z_0»

/-- In the circuit, the same of the first variable-base multiplication, the call
`random [a]B #0` of `variable-base scalar mul`. -/
theorem copy_check_contract_random {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    LookupRangeCheck.RangeCheck.Contract 10 13 false
      (Cell.«s = alpha + k_254 ⋅ 2^130».«s = alpha + k_254 ⋅ 2^130»
        c.«variable-base scalar mul».«random [a]B #0».«overflow check».«s = alpha + k_254 ⋅ 2^130»)
      (rangeCheckCells
        c.«variable-base scalar mul».«random [a]B #0».«overflow check».«decompose s_{0..=129}») :=
  copy_check_contract_overflow h.«variable-base scalar mul».«random [a]B #0».«overflow check»

end Halo2.CI.EccChip
