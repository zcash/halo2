module

public import Halo2.CI.MerkleChip.CondSwap
public import Halo2.CI.MerkleChip.ShortRangeCheck
public import Halo2.CI.MerkleChip.HashLayer
public import Halo2.Proofs.Assigning

/-!
# Regions of the `MerkleChip` fixture are satisfiable

The converses of `Halo2/CI/MerkleChip/CondSwap.lean`,
`Halo2/CI/MerkleChip/ShortRangeCheck.lean`, and the decomposition gate of
`Halo2/CI/MerkleChip/HashLayer.lean`, for the regions of the fixture that are written
once for each chip: the `swap` regions, the "Range check 5 bits" regions, the
`witness message piece` regions, and the "Check piece decomposition" regions. Each
`…Region` is a region with given cells in the columns of the chip, each
`…Region_shape` proves the shape of it from the constraints of the gadget, and each
`…_complete` states the result over honest inputs. The lookup arguments of the circuit
hold of the rows where no selector is enabled (`Lookup.lookup0.disabled_holds` and the
two after it).

The `hash_to_point` regions are those of `HashToPointRegion.lean`, which
`scripts/ci/sinsemilla_gen.py` generates. `LevelRegions.lean`, which
`scripts/ci/merkle_gen.py` generates, builds every level of the path from these
regions, and `Complete.lean` the circuit.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities Halo2.Gadgets.Sinsemilla

/-! ## Conditional swap -/

/-- A `swap` region of the first chip: `a`, `b`, `a_swapped`, `b_swapped`, and the flag
in advice columns 5 to 9. -/
def swapRegion (a b swap a_swapped b_swapped : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 5 Column.zero ++
    [Column.cells [a], Column.cells [b], Column.cells [a_swapped], Column.cells [b_swapped],
      Column.cells [swap]]) []

/-- A `swap` region of the second chip: `a`, `b`, `a_swapped`, `b_swapped`, and the
flag in advice columns 0 to 4. -/
def swapRegion' (a b swap a_swapped b_swapped : Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [a], Column.cells [b], Column.cells [a_swapped], Column.cells [b_swapped],
      Column.cells [swap]] []

/-- Cells that satisfy the gate of the conditional swap make a region of the shape
`swap`. -/
theorem swapRegion_shape {a b swap a_swapped b_swapped : Fp}
    (h : CondSwap.Swap.Constraints a b swap a_swapped b_swapped) :
    Shape.«swap» (swapRegion a b swap a_swapped b_swapped) :=
  ⟨⟨h.a_check, h.b_check, h.swap_is_bool⟩⟩

/-- Cells that satisfy the gate of the conditional swap make a region of the shape
`swap #1`. -/
theorem swapRegion'_shape {a b swap a_swapped b_swapped : Fp}
    (h : CondSwap.Swap.Constraints a b swap a_swapped b_swapped) :
    Shape.«swap #1» (swapRegion' a b swap a_swapped b_swapped) :=
  ⟨⟨h.a_check, h.b_check, h.swap_is_bool⟩⟩

/-- For every pair and every flag that is a bit there is a `swap` region of the first
chip that holds them and returns the pair in the order the flag selects. -/
theorem swap_complete (a b : Fp) {swap : Fp} (hs : swap = 0 ∨ swap = 1) :
    ∃ r : Region Fp, Shape.«swap» r ∧ Cell.«swap».«copy a» r = a ∧
      Cell.«swap».«witness b» r = b ∧ Cell.«swap».«swap» r = swap ∧
      (Cell.«swap».«a_swapped» r, Cell.«swap».«b_swapped» r) =
        if swap = 0 then (a, b) else (b, a) := by
  have hc : CondSwap.Swap.Contract a b swap (if swap = 0 then a else b)
      (if swap = 0 then b else a) := by
    rcases hs with rfl | rfl
    · exact Or.inl ⟨rfl, ite_eq_left rfl, ite_eq_left rfl⟩
    · exact Or.inr ⟨rfl, ite_eq_right one_ne_zero, ite_eq_right one_ne_zero⟩
  exact ⟨_, swapRegion_shape (CondSwap.Swap.complete hc), rfl, rfl, rfl, hc.pair_eq⟩

/-! ## The short range check -/

/-- The first column of the generator table of the fixture holds every 10-bit word. -/
theorem generator_table_words_fullRangeTable :
    FullRangeTable 10 ((Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst) := by
  rw [generator_table_words_eq]
  exact rangeTable_fullRangeTable 10

/-- In short mode (the lookup selector enabled, the running-sum selector not), the
lookup of the range check holds when the cell at its offset is in the first column of
the table. -/
theorem lookup0_of_short {r : Region Fp} {o : Int} {on : List Nat} (h0 : 0 ∈ on) (h1 : 1 ∉ on)
    (h : r.advice 9 o ∈ (Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst) :
    Lookup.lookup0 r o (enabled on) := by
  have e : r.advice 9 o =
      enabled on 0 * (enabled on 1 * (r.advice 9 o - r.advice 9 (o + 1) * ((1024 : ℕ) : Fp))
        + (((1 : ℕ) : Fp) - enabled on 1) * r.advice 9 o) := by
    simp [enabled, h0, h1]
  rw [e] at h
  exact lookup_of_mem_fst h

/-- A "Range check 5 bits" region: the element, the shifted element, and the inverse of
`2^5` in advice column 9. -/
def shortRangeCheckRegion (element shifted inv : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 9 Column.zero ++ [Column.cells [element, shifted, inv]]) []

/-- Cells that satisfy the constraints of a short range check of five bits make a
region of the shape "Range check 5 bits". The cell that the shape fixes is the inverse
of `2^5`, which the constraints determine. -/
theorem shortRangeCheckRegion_shape {element shifted inv : Fp}
    (h : LookupRangeCheck.ShortRangeCheck.Constraints 10 5
      ((Table.«generator_table» : List (Fp × Fp × Fp)).map Prod.fst) element shifted inv) :
    Shape.«Range check 5 bits» (shortRangeCheckRegion element shifted inv) where
  «2^(-5)» := by
    have e : ((28043396612162516079146097931791602683257960966880886943581093115464031141889 : ℕ)
        : Fp) * ((2 ^ 5 : ℕ) : Fp) = 1 := by decide +kernel
    exact mul_right_cancel₀ (natCast_two_pow_ne_zero 5) (h.inv_mul.trans e.symm)
  «lookup0 @ 0» := lookup0_of_short (by decide) (by decide) h.element_word
  «Short lookup bitshift @ 1» := ⟨h.bitshift⟩
  «lookup0 @ 1» := lookup0_of_short (by decide) (by decide) h.shifted_word

/-- For every element below `2^5` there is a "Range check 5 bits" region that witnesses
it. -/
theorem witness_short_check_complete {element : Fp} (he : Below (2 ^ 5) element) :
    ∃ r : Region Fp, Shape.«Range check 5 bits» r ∧
      Cell.«Range check 5 bits».«Witness element» r = element :=
  ⟨_, shortRangeCheckRegion_shape (LookupRangeCheck.ShortRangeCheck.complete
    generator_table_words_fullRangeTable (by decide) he), rfl⟩

/-! ## The lookup arguments where no selector is enabled -/

/-- Lookup 0 holds of the rows where none of its selectors is enabled: zero is in the
first column of the table. -/
theorem Lookup.lookup0.disabled_holds : Lookup.lookup0.disabled (F := Fp) :=
  lookup_of_mem_fst (generator_table_words_fullRangeTable _ (Below.natCast (by decide)))

/-- Lookup 1 holds of the rows where its selector is not enabled: its constant inputs
are the first row of the table. -/
theorem Lookup.lookup1.disabled_holds : Lookup.lookup1.disabled (F := Fp) :=
  lookup₃_of_mem (by decide +kernel)

/-- Lookup 2 holds of the rows where its selector is not enabled: its constant inputs
are the first row of the table. -/
theorem Lookup.lookup2.disabled_holds : Lookup.lookup2.disabled (F := Fp) :=
  lookup₃_of_mem (by decide +kernel)

/-! ## The regions of a layer

A `hash_layer` witnesses the cells of `Merkle.HashLayer.Cells`. Its three
`witness message piece` regions hold the pieces, and its "Check piece decomposition"
region holds the pieces, the pair that the layer hashes, the copies of two cells of
the running sums, the cells `b_1` and `b_2`, and the level. -/

/-- A `witness message piece` region of the first chip: the piece in advice column 7. -/
def Chip1.pieceRegion (piece : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 7 Column.zero ++ [Column.cells [piece]]) []

/-- A `witness message piece` region of the second chip: the piece in advice column 2. -/
def Chip2.pieceRegion (piece : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 2 Column.zero ++ [Column.cells [piece]]) []

/-- A "Check piece decomposition" region of the first chip, in advice columns 5 to 9:
`a`, `b`, `c`, `left`, and `right` in row 0, and `z1_a`, `z1_b`, `b_1`, `b_2`, and the
level `l` in row 1. -/
def Chip1.decompositionRegion (w : Merkle.HashLayer.Cells) (l left right : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 5 Column.zero ++
    [Column.cells [w.a, w.z1_a], Column.cells [w.b, w.z1_b], Column.cells [w.c, w.b1],
      Column.cells [left, w.b2], Column.cells [right, l]]) []

/-- A "Check piece decomposition" region of the second chip, in advice columns 0 to 4:
`a`, `b`, `c`, `left`, and `right` in row 0, and `z1_a`, `z1_b`, `b_1`, `b_2`, and the
level `l` in row 1. -/
def Chip2.decompositionRegion (w : Merkle.HashLayer.Cells) (l left right : Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [w.a, w.z1_a], Column.cells [w.b, w.z1_b], Column.cells [w.c, w.b1],
      Column.cells [left, w.b2], Column.cells [right, l]] []

/-- Cells that satisfy the gates of a layer satisfy the gate "Decomposition check" of
the first chip, in the region that holds them. -/
theorem Chip1.decomposition_gate {T : List (Fp × Fp × Fp)} {xQ yQ : Fp} {l : ℕ}
    {left right out : Fp} {w : Merkle.HashLayer.Cells}
    (g : Merkle.HashLayer.Gates T xQ yQ l left right out w) :
    Gate.«Decomposition check» (Chip1.decompositionRegion w (l : Fp) left right) 0 :=
  ⟨g.l_check, g.left_check, g.right_check, g.b1_b2_check⟩

/-- Cells that satisfy the gates of a layer satisfy the gate "Decomposition check" of
the second chip, in the region that holds them. -/
theorem Chip2.decomposition_gate {T : List (Fp × Fp × Fp)} {xQ yQ : Fp} {l : ℕ}
    {left right out : Fp} {w : Merkle.HashLayer.Cells}
    (g : Merkle.HashLayer.Gates T xQ yQ l left right out w) :
    Gate.«Decomposition check #1» (Chip2.decompositionRegion w (l : Fp) left right) 0 :=
  ⟨g.l_check, g.left_check, g.right_check, g.b1_b2_check⟩

end Halo2.CI.MerkleChip
