module

public import Halo2.Gadgets.Blake3.Words
public import Halo2.Proofs.Binary.Arx

/-!
# BLAKE3 from the steps of a circuit

A circuit of BLAKE3 computes the function `G`, a round, and a compression step by step,
and names each word on the way. Each theorem here takes the equations of the steps and
gives the function of `Halo2/Gadgets/Blake3/Words.lean` of the inputs.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake3.Words
open Halo2.Binary

/-- `G`, from its eight steps. -/
theorem g_of_steps {a b c d x y a1 d1 c1 b1 a2 d2 c2 b2 : BitVec 32}
    (ha1 : a1 = a + b + x) (hd1 : d1 = (d ^^^ a1).rotateRight 16) (hc1 : c1 = c + d1)
    (hb1 : b1 = (b ^^^ c1).rotateRight 12) (ha2 : a2 = a1 + b1 + y)
    (hd2 : d2 = (d1 ^^^ a2).rotateRight 8) (hc2 : c2 = c1 + d2)
    (hb2 : b2 = (b1 ^^^ c2).rotateRight 7) : (a2, b2, c2, d2) = g a b c d x y := by
  subst ha1 hd1 hc1 hb1 ha2 hd2 hc2 hb2
  rfl

/-- A round, from `G` on the four columns and then on the four diagonals. -/
theorem round_of_g {m v : Vector (BitVec 32) 16}
    {a0 b0 c0 d0 a1 b1 c1 d1 a2 b2 c2 d2 a3 b3 c3 d3 : BitVec 32}
    {a4 b4 c4 d4 a5 b5 c5 d5 a6 b6 c6 d6 a7 b7 c7 d7 : BitVec 32}
    (h0 : (a0, b0, c0, d0) = g (v.get 0) (v.get 4) (v.get 8) (v.get 12) (m.get 0) (m.get 1))
    (h1 : (a1, b1, c1, d1) = g (v.get 1) (v.get 5) (v.get 9) (v.get 13) (m.get 2) (m.get 3))
    (h2 : (a2, b2, c2, d2) = g (v.get 2) (v.get 6) (v.get 10) (v.get 14) (m.get 4) (m.get 5))
    (h3 : (a3, b3, c3, d3) = g (v.get 3) (v.get 7) (v.get 11) (v.get 15) (m.get 6) (m.get 7))
    (h4 : (a4, b4, c4, d4) = g a0 b1 c2 d3 (m.get 8) (m.get 9))
    (h5 : (a5, b5, c5, d5) = g a1 b2 c3 d0 (m.get 10) (m.get 11))
    (h6 : (a6, b6, c6, d6) = g a2 b3 c0 d1 (m.get 12) (m.get 13))
    (h7 : (a7, b7, c7, d7) = g a3 b0 c1 d2 (m.get 14) (m.get 15)) :
    #v[a4, a5, a6, a7, b7, b4, b5, b6, c6, c7, c4, c5, d5, d6, d7, d4] = round m v := by
  simp only [Prod.ext_iff] at h0 h1 h2 h3 h4 h5 h6 h7
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h0
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h1
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h2
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h3
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h4
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h5
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h6
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h7
  rfl

/-- The message words of the next round, word by word. -/
theorem permute_eq (m : Vector (BitVec 32) 16) :
    permute m = #v[m.get 2, m.get 6, m.get 3, m.get 10, m.get 7, m.get 0, m.get 4, m.get 13,
      m.get 1, m.get 11, m.get 12, m.get 5, m.get 9, m.get 14, m.get 15, m.get 8] := by
  ext i hi
  interval_cases i <;> simp [permute, permutation, vector_get]

/-- The key that is derived from a key and one block, from the seven rounds on the
message words of each round and the chaining value of the state after them. -/
theorem deriveKeyBlock_of_rounds {k0 k1 k2 k3 k4 k5 k6 k7 : BitVec 32}
    {m v1 v2 v3 v4 v5 v6 v7 : Vector (BitVec 32) 16} {h : Vector (BitVec 32) 8}
    (h1 : v1 = round m #v[k0, k1, k2, k3, k4, k5, k6, k7, 0x6a09e667#32, 0xbb67ae85#32,
      0x3c6ef372#32, 0xa54ff53a#32, 0#32, 0#32, 64#32, 75#32])
    (h2 : v2 = round #v[m.get 2, m.get 6, m.get 3, m.get 10, m.get 7, m.get 0, m.get 4,
      m.get 13, m.get 1, m.get 11, m.get 12, m.get 5, m.get 9, m.get 14, m.get 15, m.get 8] v1)
    (h3 : v3 = round #v[m.get 3, m.get 4, m.get 10, m.get 12, m.get 13, m.get 2, m.get 7,
      m.get 14, m.get 6, m.get 5, m.get 9, m.get 0, m.get 11, m.get 15, m.get 8, m.get 1] v2)
    (h4 : v4 = round #v[m.get 10, m.get 7, m.get 12, m.get 9, m.get 14, m.get 3, m.get 13,
      m.get 15, m.get 4, m.get 0, m.get 11, m.get 2, m.get 5, m.get 8, m.get 1, m.get 6] v3)
    (h5 : v5 = round #v[m.get 12, m.get 13, m.get 9, m.get 11, m.get 15, m.get 10, m.get 14,
      m.get 8, m.get 7, m.get 2, m.get 5, m.get 3, m.get 0, m.get 1, m.get 6, m.get 4] v4)
    (h6 : v6 = round #v[m.get 9, m.get 14, m.get 11, m.get 5, m.get 8, m.get 12, m.get 15,
      m.get 1, m.get 13, m.get 3, m.get 0, m.get 10, m.get 2, m.get 6, m.get 4, m.get 7] v5)
    (h7 : v7 = round #v[m.get 11, m.get 15, m.get 5, m.get 0, m.get 1, m.get 9, m.get 8,
      m.get 6, m.get 14, m.get 10, m.get 2, m.get 12, m.get 3, m.get 4, m.get 7, m.get 13] v6)
    (hh : h = stateChainingValue v7) :
    h = deriveKeyBlock #v[k0, k1, k2, k3, k4, k5, k6, k7] m := by
  subst h1 h2 h3 h4 h5 h6 h7 hh
  have hv : (#v[(#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[0],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[1],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[2],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[3],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[4],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[5],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[6],
      (#v[k0, k1, k2, k3, k4, k5, k6, k7] : Vector _ 8)[7], iv[0], iv[1], iv[2], iv[3],
      BitVec.ofNat 32 0, BitVec.ofNat 32 (0 / 2 ^ 32), 64#32, 75#32] : Vector (BitVec 32) 16) =
      #v[k0, k1, k2, k3, k4, k5, k6, k7, 0x6a09e667#32, 0xbb67ae85#32,
        0x3c6ef372#32, 0xa54ff53a#32, 0#32, 0#32, 64#32, 75#32] := by
    ext i hi
    interval_cases i <;> simp [iv, Blake3.iv]
  rw [deriveKeyBlock, chainingValue_compress, hv]
  simp only [rounds, List.range_succ, List.range_zero, List.nil_append, List.cons_append,
    List.foldl_cons, List.foldl_nil, permute_eq]
  simp [vector_get]

/-- The words of a run of 256 bits that is stated to be the chaining value of a state. -/
theorem words_eq_stateChainingValue {x : BitVec 256} {v : Vector (BitVec 32) 16}
    (h : x = ((v.get 0 ^^^ v.get 8) +++ (v.get 1 ^^^ v.get 9) +++ (v.get 2 ^^^ v.get 10) +++
      (v.get 3 ^^^ v.get 11) +++ (v.get 4 ^^^ v.get 12) +++ (v.get 5 ^^^ v.get 13) +++
      (v.get 6 ^^^ v.get 14) +++ (v.get 7 ^^^ v.get 15))) :
    words x = stateChainingValue v := by
  subst h
  ext i hi : 1
  simp only [words, Vector.getElem_ofFn, stateChainingValue]
  interval_cases i <;> apply BitVec.eq_of_getLsbD_eq <;> intro j hj <;> interval_cases j <;>
    simp [-BitVec.getLsbD_eq_getElem, getLsbD_join, vector_get]

end Halo2.Gadgets.Blake3.Words
