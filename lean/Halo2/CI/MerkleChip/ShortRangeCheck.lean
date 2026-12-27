module

public import Halo2.CI.MerkleChip.Transcription
public import Halo2.Gadgets.Utilities.LookupRangeCheck

/-!
# Check of the short range check against the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`. Each level of a path range-checks two
5-bit pieces with `LookupRangeCheck::witness_short_check`
(`halo2_gadgets/src/utilities/lookup_range_check.rs`), which produced the regions
of shape `Range check 5 bits`. The lookup range check of this circuit shares the
first column of the Sinsemilla generator table, so this file first proves that
this column is the table of all 10-bit words, in order, and then proves the
instruction's contract from the shape, over the checked element.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- The first column of the generator table of the fixture is the 10-bit range
table: the words `0, …, 1023` in order. -/
theorem generator_table_words_eq :
    (Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst = rangeTable 10 := by
  decide +kernel

/-- The first column of the generator table of the fixture holds 10-bit words. -/
theorem generator_table_words_rangeTable :
    RangeTable 10 ((Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst) := by
  rw [generator_table_words_eq]
  exact rangeTable_rangeTable 10

variable {r : Region Fp} {o : Int}

/-- In short mode (the lookup selector enabled, the running-sum selector not), the
lookup of the range check puts the cell at its offset in the first column of the
table, whether or not the bitshift selector is also enabled. -/
theorem lookup0_short {on : List Nat} (h : Lookup.lookup0 r o (enabled on))
    (h0 : 0 ∈ on) (h1 : 1 ∉ on) :
    r.advice 9 o ∈ (Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst := by
  have e : r.advice 9 o =
      enabled on 0 * (enabled on 1 * (r.advice 9 o - r.advice 9 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled on 1) * r.advice 9 o) := by
    simp [enabled, h0, h1]
  rw [e]
  exact mem_fst_of_lookup h

/-- A region of `witness_short_check` with five bits makes its element a 5-bit
value. -/
theorem witness_short_check_contract (h : Shape.«Range check 5 bits» r) :
    LookupRangeCheck.ShortRangeCheck.Contract 5
      (Cell.«Range check 5 bits».«Witness element» r) := by
  refine LookupRangeCheck.ShortRangeCheck.sound (K := 10)
    (inv := Cell.«Range check 5 bits».«2^(-5)» r)
    (shifted := Cell.«Range check 5 bits».«element * 2^(10-5)» r)
    generator_table_words_rangeTable (by decide) LookupRangeCheck.ShortRangeCheck.ten_bits
    ⟨lookup0_short h.«lookup0 @ 0» (by decide) (by decide),
      lookup0_short h.«lookup0 @ 1» (by decide) (by decide),
      h.«Short lookup bitshift @ 1».«constraint», ?_⟩
  rw [h.«2^(-5)»]
  decide +kernel

/-- In the circuit, the element of the first short range check, that of `b_1` in
the first level of the path, is a 5-bit value. -/
theorem witness_short_check_below {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    Below (2 ^ 5) (Cell.«Range check 5 bits».«Witness element»
      c.«calculate root».«MerkleCRH(0, left, right)».«b_1») :=
  witness_short_check_contract h.«calculate root».«MerkleCRH(0, left, right)».«b_1»

end Halo2.CI.MerkleChip
