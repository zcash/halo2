module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Sinsemilla.Spec
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs

/-!
# Sinsemilla `hash_to_point`: lemmas of both directions

Facts that the proofs of `sound` and of `complete` of
`Halo2.Gadgets.Sinsemilla.HashToPoint`, and of the gadgets that use it, share.

- The generator table: its words are 10-bit words (`GeneratorTable.below`), so its
  first column, which the range checks of the chip look words up in, is a table of
  10-bit words (`GeneratorTable.rangeTable`), and holds every one when the table
  holds every generator (`FullGeneratorTable.fullRangeTable`). Conversely, a table
  of the generators whose first column holds every 10-bit word holds every generator
  (`fullGeneratorTable_of_words`).
- `hashWords`: it is `SinsemillaHashToPoint` on the chunks of a message
  (`hashToPoint_eq`), and one more word is one more step
  (`hashWords_append_singleton`).
- `two_mul_inv_two`: the constant that the chip halves `Y_A` with is the inverse
  of `2`.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-! ## The generator table -/

/-- The word of a row of the generator table is a 10-bit word. -/
theorem GeneratorTable.below {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) {m x y : Fp} (h : (m, x, y) ∈ T) : Below (2 ^ 10) m := by
  obtain ⟨j, hj, e, -⟩ := tbl.row _ h
  exact ⟨j, hj, (Prod.mk.inj e).1⟩

/-- The natural number that a 10-bit word of the field denotes. -/
theorem val_lt_of_below {m : Fp} (h : Below (2 ^ 10) m) : m.val < 2 ^ 10 := by
  obtain ⟨j, hj, rfl⟩ := h
  rwa [ZMod.val_natCast_of_lt (Nat.lt_trans hj (by norm_num [p]))]

/-- The first column of a table of the generators is a table of 10-bit words. -/
theorem GeneratorTable.rangeTable {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) : RangeTable 10 (T.map Prod.fst) := by
  intro t ht
  obtain ⟨⟨m, x, y⟩, h, rfl⟩ := List.mem_map.1 ht
  exact tbl.below h

/-- The first column of a table that holds every generator holds every 10-bit
word. -/
theorem FullGeneratorTable.fullRangeTable {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : FullGeneratorTable S T) : FullRangeTable 10 (T.map Prod.fst) := by
  rintro t ⟨j, hj, rfl⟩
  exact List.mem_map.2 ⟨_, tbl j hj, rfl⟩

/-- A table of the generators whose first column holds every 10-bit word holds every
generator: the row of a word is the row of its generator. -/
theorem fullGeneratorTable_of_words {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) (full : FullRangeTable 10 (T.map Prod.fst)) :
    FullGeneratorTable S T := by
  intro j hj
  obtain ⟨t, ht, e⟩ := List.mem_map.1 (full _ ⟨j, hj, rfl⟩)
  obtain ⟨j', hj', rfl, -⟩ := tbl.row t ht
  have hp : (2 : ℕ) ^ 10 < p := by norm_num [p]
  obtain rfl : j' = j := natCast_inj_of_lt (Nat.lt_trans hj' hp) (Nat.lt_trans hj hp) e
  exact ht

/-! ## The hash over words -/

theorem hashToPoint_eq (S : ℕ → Point) (Q : Point) (M : List Bool) :
    hashToPoint S Q M = hashWords S Q (chunks M) := rfl

theorem hashWords_append_singleton (S : ℕ → Point) (Q : Point) (ws : List ℕ) (w : ℕ) :
    hashWords S Q (ws ++ [w]) =
      incompleteAdd (incompleteAdd (hashWords S Q ws) (some (S w)))
        (hashWords S Q ws) := by
  simp [hashWords, List.foldl_append]

/-! ## Constants of the chip -/

/-- The constant that the chip halves `Y_A` with, in the lookup of the `y`-coordinate
of the generator, is the inverse of `2`. -/
theorem two_mul_inv_two :
    2 * (14474011154664524427946373126085988481681528240970780357977338382174983815169 : Fp)
      = 1 := by
  have h := natCast_eq_of_mod_eq
    (i := 2 * 14474011154664524427946373126085988481681528240970780357977338382174983815169)
    (j := 1) (by norm_num [p])
  exact_mod_cast h

end Halo2.Gadgets.Sinsemilla.HashToPoint
