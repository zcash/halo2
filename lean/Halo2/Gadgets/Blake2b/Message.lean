module

public import Halo2.Gadgets.Blake2b.Words
public import Halo2.Gadgets.Utilities.Reduction.Lemmas
public import Halo2.Proofs.Binary.Words

/-!
# BLAKE2b-512 of the message that a word of a binary circuit holds

A binary circuit that hashes with BLAKE2b holds the message as one word, the bits of the
bytes in order, and gives each compression sixteen runs of 64 of its bits, with zeros
past its end. This file relates that to `Halo2/Gadgets/Blake2b/Words.lean`, whose
message is the bit sequence of the word (`Halo2.Binary.bitList`):

- `words_extractLsb'_eq_block` and `eq_block_bitList`: the runs are the block of the
  specification;
- `eq_state_of_one_block` and `eq_state_of_two_blocks`: one compression, or two, give the
  chaining value after the message; and
- `blake2b512_eq_value`: the hash is the integer whose 64-bit limbs are the words.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake2b.Words
open Halo2.Binary Halo2.Gadgets.Utilities

/-- A word of a block of the bit sequence of a word: a run of its bits, with zeros past
its end. -/
theorem block_bitList_getElem {n : ℕ} (x : BitVec n) (i j : ℕ) (hj : j < 16) :
    (block (bitList x) i)[j] = x.extractLsb' (1024 * i + 64 * j) 64 := by
  simp only [block, Blake2b.block, Vector.getElem_map, Vector.getElem_ofFn]
  exact ofNat_lebs2ip_bitList x _ 64

/-- The words of 1024 bits of a word, from a multiple of 1024 on, are a block of its bit
sequence. -/
theorem words_extractLsb'_eq_block {n : ℕ} (x : BitVec n) (i : ℕ) :
    words (n := 16) (w := 64) (x.extractLsb' (1024 * i) 1024) = block (bitList x) i := by
  ext j hj : 1
  rw [getElem_words _ _ hj, block_bitList_getElem x i j hj]
  apply BitVec.eq_of_getLsbD_eq
  intro b hb
  have h : 64 * j + b < 1024 := by omega
  simp [h, Nat.add_assoc]

/-- Sixteen words that are each stated to be a run of 64 bits of a word are a block of
its bit sequence. -/
theorem eq_block_bitList {n i : ℕ} {x : BitVec n} {m : Vector (BitVec 64) 16}
    (h0 : m.get 0 = x.extractLsb' (1024 * i + 64 * 0) 64)
    (h1 : m.get 1 = x.extractLsb' (1024 * i + 64 * 1) 64)
    (h2 : m.get 2 = x.extractLsb' (1024 * i + 64 * 2) 64)
    (h3 : m.get 3 = x.extractLsb' (1024 * i + 64 * 3) 64)
    (h4 : m.get 4 = x.extractLsb' (1024 * i + 64 * 4) 64)
    (h5 : m.get 5 = x.extractLsb' (1024 * i + 64 * 5) 64)
    (h6 : m.get 6 = x.extractLsb' (1024 * i + 64 * 6) 64)
    (h7 : m.get 7 = x.extractLsb' (1024 * i + 64 * 7) 64)
    (h8 : m.get 8 = x.extractLsb' (1024 * i + 64 * 8) 64)
    (h9 : m.get 9 = x.extractLsb' (1024 * i + 64 * 9) 64)
    (h10 : m.get 10 = x.extractLsb' (1024 * i + 64 * 10) 64)
    (h11 : m.get 11 = x.extractLsb' (1024 * i + 64 * 11) 64)
    (h12 : m.get 12 = x.extractLsb' (1024 * i + 64 * 12) 64)
    (h13 : m.get 13 = x.extractLsb' (1024 * i + 64 * 13) 64)
    (h14 : m.get 14 = x.extractLsb' (1024 * i + 64 * 14) 64)
    (h15 : m.get 15 = x.extractLsb' (1024 * i + 64 * 15) 64) :
    m = block (bitList x) i := by
  ext j hj : 1
  rw [block_bitList_getElem x i j hj]
  interval_cases j
  · exact h0
  · exact h1
  · exact h2
  · exact h3
  · exact h4
  · exact h5
  · exact h6
  · exact h7
  · exact h8
  · exact h9
  · exact h10
  · exact h11
  · exact h12
  · exact h13
  · exact h14
  · exact h15

/-- The chaining value after a message of at most 128 bytes is one compression. -/
theorem state_of_one_block (personal message : List Bool) (h : message.length / 8 ≤ 128) :
    state personal message =
      compress (initial personal) (block message 0) (message.length / 8) true := by
  have hb : max 1 ((message.length / 8 + 127) / 128) = 1 := by omega
  simp [state, hb]

/-- The chaining value after a message of more than 128 and at most 256 bytes is two
compressions. -/
theorem state_of_two_blocks (personal message : List Bool) (h : 128 < message.length / 8)
    (h' : message.length / 8 ≤ 256) :
    state personal message =
      compress (compress (initial personal) (block message 0) 128 false) (block message 1)
        (message.length / 8) true := by
  have hb : max 1 ((message.length / 8 + 127) / 128) = 2 := by omega
  simp [state, hb, List.range_succ]

/-- The words that one compression gives of the message that a word of at most 128 bytes
holds are the chaining value after the message. -/
theorem eq_state_of_one_block {personal : List Bool} {n t : ℕ} {x : BitVec n}
    {h0 d : Vector (BitVec 64) 8} {m : Vector (BitVec 64) 16} (hi : initial personal = h0)
    (ht : n / 8 = t) (hle : t ≤ 128) (hm : m = block (bitList x) 0)
    (hd : d = compress h0 m t true) : d = state personal (bitList x) := by
  subst hi ht hm
  rw [hd, state_of_one_block _ _ (by rw [length_bitList]; exact hle), length_bitList]

/-- The words that two compressions give of the message that a word of more than 128 and
at most 256 bytes holds are the chaining value after the message. -/
theorem eq_state_of_two_blocks {personal : List Bool} {n t : ℕ} {x : BitVec n}
    {h0 c d : Vector (BitVec 64) 8} {m0 m1 : Vector (BitVec 64) 16}
    (hi : initial personal = h0) (ht : n / 8 = t) (hlt : 128 < t) (hle : t ≤ 256)
    (hm0 : m0 = block (bitList x) 0) (hm1 : m1 = block (bitList x) 1)
    (hc : c = compress h0 m0 128 false) (hd : d = compress c m1 t true) :
    d = state personal (bitList x) := by
  subst hi ht hm0 hm1 hc
  rw [hd, state_of_two_blocks _ _ (by rw [length_bitList]; exact hlt)
    (by rw [length_bitList]; exact hle), length_bitList]

set_option exponentiation.threshold 512 in
/-- A BLAKE2b-512 hash is the integer whose 64-bit limbs are the words of the chaining
value after the message. -/
theorem blake2b512_eq_value (personal message : List Bool) :
    blake2b512 personal message =
      Reduction.value 8 fun i => ((state personal message)[i]?.getD 0).toNat := by
  rw [blake2b512_eq]
  simp [Reduction.value, Finset.sum_range_succ, List.finRange_succ]
  ring

end Halo2.Gadgets.Blake2b.Words
