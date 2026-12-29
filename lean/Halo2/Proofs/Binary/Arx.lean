module

public import Halo2.Proofs.Binary.Bits

/-!
# Additions and rotations with folded constants

A binary circuit that folds constants states an addition or a rotation of a word of an
ARX design otherwise than the design does: an addend that is zero is not added, the
rotation of a constant is a constant, and two constant addends of a carry-save adder are
known by their sum alone. Each lemma here turns what such a circuit states into the step
of the design.
-/

@[expose] public section

namespace Halo2.Binary

/-- A bit of a word, from a run of its bits that is a known word. -/
theorem getLsbD_of_extractLsb' {w start n : Nat} {x : BitVec w} {k : BitVec n}
    (h : x.extractLsb' start n = k) (i : Nat) (hi : start ≤ i ∧ i < start + n := by decide) :
    x.getLsbD i = k.getLsbD (i - start) := by
  have h1 : i - start < n := by omega
  have h2 : start + (i - start) = i := by omega
  rw [← h, BitVec.getLsbD_extractLsb', h2]
  simp [h1]

/-- A word of a vector at an index, as `Vector.get` and as `getElem`. -/
theorem vector_get {α : Type} {n : Nat} (v : Vector α n) (i : Fin n) : v.get i = v[i.val] := rfl

/-- A vector is the words that are stated to be its sixteen words. -/
theorem vector16_eq {α : Type} {v : Vector α 16}
    {x0 x1 x2 x3 x4 x5 x6 x7 x8 x9 x10 x11 x12 x13 x14 x15 : α}
    (h0 : v.get 0 = x0) (h1 : v.get 1 = x1) (h2 : v.get 2 = x2) (h3 : v.get 3 = x3)
    (h4 : v.get 4 = x4) (h5 : v.get 5 = x5) (h6 : v.get 6 = x6) (h7 : v.get 7 = x7)
    (h8 : v.get 8 = x8) (h9 : v.get 9 = x9) (h10 : v.get 10 = x10) (h11 : v.get 11 = x11)
    (h12 : v.get 12 = x12) (h13 : v.get 13 = x13) (h14 : v.get 14 = x14)
    (h15 : v.get 15 = x15) :
    v = #v[x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15] := by
  subst h0 h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 h11 h12 h13 h14 h15
  ext i hi
  interval_cases i <;> rfl

/-- A rotation of the sum of two words bit by bit is the sum of their rotations. -/
theorem rotateRight_xor {w : Nat} (x y : BitVec w) (r : Nat) :
    (x ^^^ y).rotateRight r = x.rotateRight r ^^^ y.rotateRight r := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_rotateRight, BitVec.getLsbD_xor]
  split_ifs <;> first | rfl | simp [hi]

/-- The rotation of a word, with the rotation of a constant that is folded. -/
theorem rotateRight_xor_const {w r : Nat} {p k : BitVec w} (q : BitVec w)
    (h : p.rotateRight r = k) : q.rotateRight r ^^^ k = (p ^^^ q).rotateRight r := by
  rw [rotateRight_xor, h, BitVec.xor_comm]

/-- The rotation of a word, with zero that is folded. -/
theorem rotateRight_zero_xor {w r : Nat} (q : BitVec w) :
    q.rotateRight r = (0#w ^^^ q).rotateRight r := by
  rw [BitVec.zero_xor]

/-- A sum of three words of which the first two are constants that are known by their
sum. -/
theorem add_three_of_constants {w : Nat} {a b a' b' c t : BitVec w} (h : a' + b' = a + b)
    (ht : t = a' + b' + c) : t = a + b + c := by
  rw [ht, h]

/-- A sum of three words of which the first is zero and is not added. -/
theorem add_three_of_zero_left {w : Nat} {b c t : BitVec w} (ht : t = b + c) :
    t = 0#w + b + c := by
  rw [ht, BitVec.zero_add]

/-- A sum of three words of which the second is zero and is not added. -/
theorem add_three_of_zero_middle {w : Nat} {a c t : BitVec w} (ht : t = a + c) :
    t = a + 0#w + c := by
  rw [ht, BitVec.add_zero]

/-- A sum of three words of which the third is zero and is not added. -/
theorem add_three_of_zero_right {w : Nat} {a b t : BitVec w} (ht : t = a + b) :
    t = a + b + 0#w := by
  rw [ht, BitVec.add_zero]

/-- The sum bit by bit of three words, the first of which is written last. -/
theorem xor_rotate {w : Nat} (h a b : BitVec w) : a ^^^ b ^^^ h = h ^^^ a ^^^ b := by
  rw [BitVec.xor_comm, BitVec.xor_assoc]

end Halo2.Binary
