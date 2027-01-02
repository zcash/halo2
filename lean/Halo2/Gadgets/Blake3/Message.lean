module

public import Halo2.Gadgets.Blake3.Words
public import Halo2.Proofs.Binary.Words

/-!
# BLAKE3 of the 64 bytes that sixteen words of a binary circuit hold

A binary circuit that derives a key from 64 bytes with BLAKE3 holds them as sixteen
words, and the hash as eight. This file relates that to `Halo2/Gadgets/Blake3/Spec.lean`,
whose input is a bit sequence and whose hash is an integer:

- `block_append_bitList`: the block of two bit sequences of 32 bytes is the words of
  each; and
- `value_map_toNat`: the integer of eight words is that of the bits of each in turn.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake3.Words
open Halo2.Binary

/-- The block of the bit sequences of two words of 32 bytes, one after the other, is the
eight words of the first, then those of the second. -/
theorem block_append_bitList (x y : BitVec 256) :
    block (bitList x ++ bitList y) 0 =
      words (n := 8) (w := 32) x ++ words (n := 8) (w := 32) y := by
  ext j hj : 1
  simp only [block, Blake3.block, Vector.getElem_map, Vector.getElem_ofFn]
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [getLsbD_ofNat_lebs2ip, Vector.getElem_append]
  by_cases h8 : j < 8
  · have hl : 32 * j + i < (bitList x).length := by rw [length_bitList]; omega
    simp only [h8, ↓reduceDIte]
    rw [getElem_words _ _ h8, BitVec.getLsbD_extractLsb']
    simp [hi, List.getD_eq_getElem?_getD, List.getElem?_append_left hl, ← getD_bitList]
  · have hl : (bitList x).length ≤ 32 * j + i := by rw [length_bitList]; omega
    have e : 32 * j + i - 256 = 32 * (j - 8) + i := by omega
    simp only [h8, ↓reduceDIte]
    rw [getElem_words _ _ (by omega), BitVec.getLsbD_extractLsb']
    simp [hi, List.getD_eq_getElem?_getD, List.getElem?_append_right hl, ← getD_bitList,
      length_bitList, e]

/-- The integer of eight words, the least significant first, is the integer of the bits
of each word in turn. -/
theorem value_map_toNat (h : Vector (BitVec 32) 8) :
    Blake3.value (h.map BitVec.toNat) = (unwords h).toNat := by
  have e : ∀ j (hj : j < 8), h[j].toNat = (unwords h).toNat / 2 ^ (32 * j) % 2 ^ 32 := by
    intro j hj
    have := congrArg BitVec.toNat (getElem_words (unwords h) j hj)
    rw [words_unwords, BitVec.extractLsb'_toNat, Nat.shiftRight_eq_div_pow] at this
    exact this
  have lt : (unwords h).toNat < 2 ^ 256 := (unwords h).isLt
  simp only [Blake3.value, List.finRange_succ, List.finRange_zero, List.foldr_cons,
    List.foldr_nil, List.map_cons, List.map_nil, Fin.getElem_fin, Vector.getElem_map]
  simp only [Fin.val_zero, Fin.val_succ, e]
  omega

end Halo2.Gadgets.Blake3.Words
