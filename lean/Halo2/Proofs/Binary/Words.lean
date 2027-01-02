module

public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Proofs.Binary.Bits

/-!
# Words, runs of slots, and bound cells of a binary transcription

What the proofs about the calls of a binary circuit use of the words of a transcription,
with no hash function:

- `words` and `unwords` are inverse (`words_unwords`, `unwords_words`), and a word of
  `words` is a run of the bits (`getElem_words`);
- a run of the slots of a longer run is a run of slots (`Witness.extractLsb'_slots`);
- `bitList` is the bit sequence of a word, as a specification takes a message, and a
  word that a specification reads from it is a run of the bits
  (`ofNat_lebs2ip_bitList`), with the converse (`bitList_ofNat_lebs2ip`);
- what `Binding` and `BindSlices` say of the cells (`Binding.eq`,
  `BindSlices.getElem_eq`), and that bits are bound to a cell that holds their integer,
  when their width keeps them below the modulus (`Binding.of_lt`,
  `BindSlices.of_getElem`); and
- a run of the bits of a word that ends or starts past its end
  (`BitVec.extractLsb'_eq_join_zero`, `BitVec.extractLsb'_eq_zero_of_le`), and a run of
  the bits of each word in turn that is one of the words (`extractLsb'_unwords`).
-/

@[expose] public section

namespace Halo2.Binary
open Halo2.Gadgets

/-- A bit of the bits of each word in turn. -/
theorem getLsbD_unwords {n w : Nat} (v : Vector (BitVec w) n) (i : Nat) :
    (unwords v).getLsbD i = if h : i / w < n then v[i / w].getLsbD (i % w) else false := by
  rw [unwords, getLsbD_bits]
  by_cases hi : i < n * w
  · simp [hi]
  · rcases Nat.eq_zero_or_pos w with rfl | hw
    · simp
    · have h : ¬ i / w < n := by
        rw [Nat.div_lt_iff_lt_mul hw]
        exact hi
      simp [hi, h]

/-- A word of the words of a run of bits. -/
theorem getElem_words {n w : Nat} (x : BitVec (n * w)) (i : Nat) (hi : i < n) :
    (words x)[i] = x.extractLsb' (w * i) w := by
  simp [words]

/-- The words of the bits of each word in turn are the words. -/
theorem words_unwords {n w : Nat} (v : Vector (BitVec w) n) : words (unwords v) = v := by
  ext i hi : 1
  rw [getElem_words _ _ hi]
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  have hw : 0 < w := by omega
  have e1 : (w * i + j) / w = i := by
    rw [Nat.mul_add_div hw, Nat.div_eq_of_lt hj, Nat.add_zero]
  have e2 : (w * i + j) % w = j := by rw [Nat.mul_add_mod, Nat.mod_eq_of_lt hj]
  simp [getLsbD_unwords, hj, e1, e2, hi]

/-- The bits of each word in turn of the words of a run of bits are the run. -/
theorem unwords_words {n w : Nat} (x : BitVec (n * w)) : unwords (words x) = x := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rcases Nat.eq_zero_or_pos w with rfl | hw
  · simp at hi
  · have h : i / w < n := by
      rw [Nat.div_lt_iff_lt_mul hw]
      exact hi
    simp [getLsbD_unwords, h, getElem_words, Nat.mod_lt _ hw, Nat.div_add_mod]

/-- A run of the slots of a run of slots. -/
theorem Witness.extractLsb'_slots (w : Witness) (k n start len : Nat) (h : start + len ≤ n) :
    (w.slots k : BitVec n).extractLsb' start len = w.slots (k + start) := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  have h' : start + i < n := by omega
  rw [BitVec.getLsbD_extractLsb', Witness.getLsbD_slots, Witness.getLsbD_slots]
  simp [hi, h', Nat.add_assoc]

/-- The bit sequence of a word, the least significant bit first. -/
def bitList {n : Nat} (x : BitVec n) : List Bool := (List.range n).map x.getLsbD

/-- The bit sequence of a word has its width. -/
theorem length_bitList {n : Nat} (x : BitVec n) : (bitList x).length = n := by
  simp [bitList]

/-- A bit of the bit sequence of a word. -/
theorem getD_bitList {n : Nat} (x : BitVec n) (i : Nat) :
    (bitList x).getD i false = x.getLsbD i := by
  by_cases hi : i < n
  · simp [bitList, List.getD_eq_getElem?_getD, hi]
  · simp [bitList, List.getD_eq_getElem?_getD, hi, BitVec.getLsbD_of_ge x i (by omega)]

/-- `I2LEBSP` is the bit sequence of the word of an integer. -/
theorem i2lebsp_eq_bitList (n x : Nat) : i2lebsp n x = bitList (BitVec.ofNat n x) := by
  refine List.map_congr_left fun i hi => ?_
  rw [BitVec.getLsbD_ofNat]
  simp [List.mem_range.1 hi]

/-- A bit of the word that a specification reads from a bit sequence. -/
theorem getLsbD_ofNat_lebs2ip (L : List Bool) (k w i : Nat) :
    (BitVec.ofNat w (lebs2ip ((L.drop k).take w))).getLsbD i =
      (decide (i < w) && L.getD (k + i) false) := by
  rw [BitVec.getLsbD_ofNat, testBit_lebs2ip]
  by_cases hi : i < w
  · simp [hi, List.getD_eq_getElem?_getD, List.getElem?_drop]
  · simp [hi]

/-- The word that a specification reads from the bit sequence of a word is a run of its
bits, with zeros past its end. -/
theorem ofNat_lebs2ip_bitList {n : Nat} (x : BitVec n) (k w : Nat) :
    BitVec.ofNat w (lebs2ip (((bitList x).drop k).take w)) = x.extractLsb' k w := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [getLsbD_ofNat_lebs2ip, getD_bitList, BitVec.getLsbD_extractLsb']

/-- The integer that a run of the bit sequence of a word encodes. -/
theorem lebs2ip_bitList {n : Nat} (x : BitVec n) (k w : Nat) :
    lebs2ip (((bitList x).drop k).take w) = (x.extractLsb' k w).toNat := by
  rw [← ofNat_lebs2ip_bitList, BitVec.toNat_ofNat, Nat.mod_eq_of_lt]
  exact lebs2ip_lt _ _ (List.length_take_le _ _)

/-- The integer of the bits that are bound to a cell is the one that the cell holds. -/
theorem Binding.eq {F : Type} [NatCast F] {n modulus : Nat} {x : F} {b : BitVec n}
    (h : Binding modulus x b) : x = (b.toNat : F) := h.2

/-- A cell of a vector of cells that runs of bits are bound to holds its run. -/
theorem BindSlices.getElem_eq {F : Type} [NatCast F] {m modulus : Nat} {cells : Vector F m}
    {n : Nat} {b : BitVec (m * n)} (h : BindSlices modulus cells n b) (i : Nat) (hi : i < m) :
    cells[i] = ((b.extractLsb' (n * i) n).toNat : F) := (h ⟨i, hi⟩).2

/-- A run of the bits of a word that ends past its end is the bits that it has, then
zeros. -/
theorem BitVec.extractLsb'_eq_join_zero {n : Nat} (x : BitVec n) (k a b : Nat)
    (h : n ≤ k + a) : x.extractLsb' k (a + b) = (x.extractLsb' k a) +++ 0#b := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [BitVec.getLsbD_extractLsb', getLsbD_join, BitVec.getLsbD_extractLsb']
  by_cases ha : i < a
  · simp [ha, hi]
  · simp [ha, BitVec.getLsbD_of_ge x (k + i) (by omega)]

/-- A run of the bits of a word that starts past its end is zero. -/
theorem BitVec.extractLsb'_eq_zero_of_le {n : Nat} (x : BitVec n) (k w : Nat) (h : n ≤ k) :
    x.extractLsb' k w = 0#w := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp [BitVec.getLsbD_of_ge x (k + i) (by omega)]

/-- The zeros that follow a run of bits. -/
theorem extractLsb'_join_zero {a : Nat} (lo : BitVec a) (b : Nat) :
    (lo +++ 0#b).extractLsb' a b = 0#b := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [BitVec.getLsbD_extractLsb', getLsbD_join]
  simp

/-- The words of a run of bits that is stated to be the bits of each word in turn. -/
theorem words_of_eq_unwords {n w : Nat} {x : BitVec (n * w)} {v : Vector (BitVec w) n}
    (h : x = unwords v) : words x = v := by
  rw [h, words_unwords]

/-- The bit sequence of the word of the integer that a bit sequence encodes is that bit
sequence. -/
theorem bitList_ofNat_lebs2ip (L : List Bool) {n : Nat} (h : L.length = n) :
    bitList (BitVec.ofNat n (lebs2ip L)) = L := by
  subst h
  apply List.ext_getElem
  · simp [bitList]
  · intro i _ hi
    simp only [bitList, List.getElem_map, List.getElem_range]
    rw [BitVec.getLsbD_ofNat, testBit_lebs2ip]
    simp [hi]

/-- A run of the bits of each word in turn that is the bits of one word is that word. -/
theorem extractLsb'_unwords {n w : Nat} (v : Vector (BitVec w) n) (i : Nat) (hi : i < n) :
    (unwords v).extractLsb' (w * i) w = v[i] := by
  rw [← getElem_words _ _ hi, words_unwords]

/-- Bits whose integer is below the modulus are bound to the cell that holds the
integer. -/
theorem Binding.of_lt {F : Type} [NatCast F] {n modulus : Nat} {x : F} {b : BitVec n}
    (hlt : b.toNat < modulus) (h : x = (b.toNat : F)) : Binding modulus x b := ⟨hlt, h⟩

/-- Runs of bits that are too short to reach the modulus are bound to the cells of a
vector, each of which holds the integer of its run. -/
theorem BindSlices.of_getElem {F : Type} [NatCast F] {m modulus : Nat} {cells : Vector F m}
    {n : Nat} {b : BitVec (m * n)} (hn : 2 ^ n ≤ modulus)
    (h : ∀ (i : Nat) (hi : i < m), cells[i] = ((b.extractLsb' (n * i) n).toNat : F)) :
    BindSlices modulus cells n b :=
  fun i => ⟨Nat.lt_of_lt_of_le (BitVec.isLt _) hn, h i.val i.isLt⟩

end Halo2.Binary
