module

public import Halo2.Gadgets.Blake2b.Range

/-!
# BLAKE2b over 64-bit words

The functions of `Halo2/Gadgets/Blake2b/Spec.lean` over `BitVec 64`, with the
operations of machine words in the order in which a circuit computes them, and the
proofs that they are the functions of the specification.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake2b.Words

/-- The mixing function `G` on the four words `a`, `b`, `c`, and `d` of the working
vector, with the message words `x` and `y`. -/
def g (a b c d x y : BitVec 64) : BitVec 64 × BitVec 64 × BitVec 64 × BitVec 64 :=
  let a := a + b + x
  let d := (d ^^^ a).rotateRight 32
  let c := c + d
  let b := (b ^^^ c).rotateRight 24
  let a := a + b + y
  let d := (d ^^^ a).rotateRight 16
  let c := c + d
  let b := (b ^^^ c).rotateRight 63
  (a, b, c, d)

/-- One round, on the message words `m` in the order of the round's schedule: `G` on
the four columns, then on the four diagonals. -/
def round (m v : Vector (BitVec 64) 16) : Vector (BitVec 64) 16 :=
  let (v0, v4, v8, v12) := g v[0] v[4] v[8] v[12] m[0] m[1]
  let (v1, v5, v9, v13) := g v[1] v[5] v[9] v[13] m[2] m[3]
  let (v2, v6, v10, v14) := g v[2] v[6] v[10] v[14] m[4] m[5]
  let (v3, v7, v11, v15) := g v[3] v[7] v[11] v[15] m[6] m[7]
  let (v0, v5, v10, v15) := g v0 v5 v10 v15 m[8] m[9]
  let (v1, v6, v11, v12) := g v1 v6 v11 v12 m[10] m[11]
  let (v2, v7, v8, v13) := g v2 v7 v8 v13 m[12] m[13]
  let (v3, v4, v9, v14) := g v3 v4 v9 v14 m[14] m[15]
  #v[v0, v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15]

/-- The message words in the order of a schedule. -/
def schedule (m : Vector (BitVec 64) 16) (s : Vector (Fin 16) 16) : Vector (BitVec 64) 16 :=
  Vector.ofFn fun i : Fin 16 => m[s[i]]

/-- The initialization vector. -/
def iv : Vector (BitVec 64) 8 := Blake2b.iv.map (BitVec.ofNat 64)

/-- `G` on the words of the working vector at `a`, `b`, `c`, and `d`. -/
def gAt (v : Vector (BitVec 64) 16) (a b c d : Fin 16) (x y : BitVec 64) :
    Vector (BitVec 64) 16 :=
  let r := g v[a] v[b] v[c] v[d] x y
  (((v.set a r.1).set b r.2.1).set c r.2.2.1).set d r.2.2.2

/-- Addition of the specification on the values of words is addition of the words. -/
theorem add_toNat (a b : BitVec 64) : Blake2b.add a.toNat b.toNat = (a + b).toNat := by
  simp [Blake2b.add]

/-- Rotation of the specification on the value of a word is rotation of the word. -/
theorem rotr_toNat (n : ℕ) (hn : n < 64) (w : BitVec 64) :
    Blake2b.rotr n w.toNat = (w.rotateRight n).toNat := by
  have h : w.toNat >>> n < 2 ^ 64 := lt_of_le_of_lt (Nat.shiftRight_le _ _) w.isLt
  rw [Blake2b.rotr, Nat.or_mod_two_pow, Nat.mod_eq_of_lt h, BitVec.rotateRight_def,
    BitVec.toNat_or, BitVec.toNat_ushiftRight, BitVec.toNat_shiftLeft, Nat.mod_eq_of_lt hn]

/-- `G` of the specification on the values of words is `G` on the words. -/
theorem g_toNat (v : Vector (BitVec 64) 16) (a b c d : Fin 16) (x y : BitVec 64) :
    Blake2b.g (v.map BitVec.toNat) a b c d x.toNat y.toNat =
      (gAt v a b c d x y).map BitVec.toNat := by
  simp only [Blake2b.g, gAt, g, Vector.map_set, Fin.getElem_fin, Vector.getElem_map, add_toNat,
    ← BitVec.toNat_xor, rotr_toNat _ (by decide : 32 < 64), rotr_toNat _ (by decide : 24 < 64),
    rotr_toNat _ (by decide : 16 < 64), rotr_toNat _ (by decide : 63 < 64)]

/-- A word of the result of `G` at four words: a word of `G`, or the word that was. -/
theorem gAt_getElem (v : Vector (BitVec 64) 16) (a b c d : Fin 16) (x y : BitVec 64) (i : ℕ)
    (hi : i < 16) :
    (gAt v a b c d x y)[i] =
      if d.val = i then (g v[a] v[b] v[c] v[d] x y).2.2.2
      else if c.val = i then (g v[a] v[b] v[c] v[d] x y).2.2.1
      else if b.val = i then (g v[a] v[b] v[c] v[d] x y).2.1
      else if a.val = i then (g v[a] v[b] v[c] v[d] x y).1 else v[i] := by
  simp only [gAt, Vector.getElem_set]

/-- A round is `G` at the four columns, then at the four diagonals. -/
theorem round_eq (m v : Vector (BitVec 64) 16) :
    round m v =
      gAt (gAt (gAt (gAt (gAt (gAt (gAt (gAt v 0 4 8 12 m[0] m[1]) 1 5 9 13 m[2] m[3])
        2 6 10 14 m[4] m[5]) 3 7 11 15 m[6] m[7]) 0 5 10 15 m[8] m[9]) 1 6 11 12 m[10] m[11])
        2 7 8 13 m[12] m[13]) 3 4 9 14 m[14] m[15] := by
  ext i hi
  interval_cases i <;> simp [gAt_getElem, round]

/-- A round of the specification on the values of words is the round on the words. -/
theorem round_toNat (m : Vector (BitVec 64) 16) (s : Vector (Fin 16) 16)
    (v : Vector (BitVec 64) 16) :
    Blake2b.round (m.map BitVec.toNat) s (v.map BitVec.toNat) =
      (round (schedule m s) v).map BitVec.toNat := by
  simp only [Blake2b.round, Fin.getElem_fin, Vector.getElem_map, g_toNat, round_eq, schedule,
    Vector.getElem_ofFn]

/-- The compression function `F`: the chaining value `h`, the block `m`, the number
`t` of bytes hashed up to the end of the block, and whether the block is the last. -/
def compress (h : Vector (BitVec 64) 8) (m : Vector (BitVec 64) 16) (t : ℕ) (last : Bool) :
    Vector (BitVec 64) 8 :=
  let v : Vector (BitVec 64) 16 :=
    #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7],
       iv[0], iv[1], iv[2], iv[3],
       iv[4] ^^^ BitVec.ofNat 64 t, iv[5] ^^^ BitVec.ofNat 64 (t / 2 ^ 64),
       if last then ~~~iv[6] else iv[6], iv[7]]
  let v := (List.finRange 12).foldl
    (fun v (i : Fin 12) => round (schedule m sigma[i.val % 10]) v) v
  Vector.ofFn fun i : Fin 8 => h[i] ^^^ v[i.val] ^^^ v[i.val + 8]

/-- Rounds of the specification on the values of words are the rounds on the words. -/
theorem rounds_toNat (m : Vector (BitVec 64) 16) (f : Fin 12 → Vector (Fin 16) 16)
    (l : List (Fin 12)) (v : Vector (BitVec 64) 16) :
    l.foldl (fun v i => Blake2b.round (m.map BitVec.toNat) (f i) v) (v.map BitVec.toNat) =
      (l.foldl (fun v i => round (schedule m (f i)) v) v).map BitVec.toNat := by
  induction l generalizing v with
  | nil => rfl
  | cons i l ih => rw [List.foldl_cons, List.foldl_cons, round_toNat, ih]

/-- The compression function of the specification on the values of words is the
compression function on the words. -/
theorem compress_toNat (h : Vector (BitVec 64) 8) (m : Vector (BitVec 64) 16) (t : ℕ)
    (last : Bool) :
    Blake2b.compress (h.map BitVec.toNat) (m.map BitVec.toNat) t last =
      (compress h m t last).map BitVec.toNat := by
  have h0 : (#v[(h.map BitVec.toNat)[0], (h.map BitVec.toNat)[1], (h.map BitVec.toNat)[2],
      (h.map BitVec.toNat)[3], (h.map BitVec.toNat)[4], (h.map BitVec.toNat)[5],
      (h.map BitVec.toNat)[6], (h.map BitVec.toNat)[7],
      Blake2b.iv[0], Blake2b.iv[1], Blake2b.iv[2], Blake2b.iv[3],
      Blake2b.iv[4] ^^^ (t % 2 ^ 64), Blake2b.iv[5] ^^^ (t / 2 ^ 64 % 2 ^ 64),
      if last then Blake2b.iv[6] ^^^ (2 ^ 64 - 1) else Blake2b.iv[6], Blake2b.iv[7]] :
        Vector ℕ 16) =
      (#v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
        iv[4] ^^^ BitVec.ofNat 64 t, iv[5] ^^^ BitVec.ofNat 64 (t / 2 ^ 64),
        if last then ~~~iv[6] else iv[6], iv[7]] : Vector (BitVec 64) 16).map BitVec.toNat := by
    ext i hi
    interval_cases i <;> cases last <;> simp [iv, Blake2b.iv]
  simp only [Blake2b.compress, compress, h0, rounds_toNat]
  ext i hi
  simp

/-- The initial chaining value for a 64-byte output, no key, no salt, and the
16-byte personalization `personal`. -/
def initial (personal : List Bool) : Vector (BitVec 64) 8 :=
  (Blake2b.initial personal).map (BitVec.ofNat 64)

/-- Block `i` of a message, as its sixteen words. -/
def block (message : List Bool) (i : ℕ) : Vector (BitVec 64) 16 :=
  (Blake2b.block message i).map (BitVec.ofNat 64)

/-- The chaining value after the whole of a message, which is hashed in blocks of
128 bytes. The empty message has one block. -/
def state (personal message : List Bool) : Vector (BitVec 64) 8 :=
  let bytes := message.length / 8
  let blocks := max 1 ((bytes + 127) / 128)
  (List.range blocks).foldl
    (fun h i =>
      if i + 1 = blocks then compress h (block message i) bytes true
      else compress h (block message i) (128 * (i + 1)) false)
    (initial personal)

/-- The initial chaining value of the specification is the values of its words. -/
theorem initial_toNat (personal : List Bool) :
    Blake2b.initial personal = (initial personal).map BitVec.toNat := by
  ext i hi
  simp only [initial, Vector.getElem_map, BitVec.toNat_ofNat]
  exact (Nat.mod_eq_of_lt (initial_lt personal ⟨i, hi⟩)).symm

/-- A block of the specification is the values of its words. -/
theorem block_toNat (message : List Bool) (i : ℕ) :
    Blake2b.block message i = (block message i).map BitVec.toNat := by
  ext j hj
  simp only [block, Blake2b.block, Vector.getElem_map, Vector.getElem_ofFn, BitVec.toNat_ofNat]
  exact (Nat.mod_eq_of_lt (lebs2ip_lt _ 64 (List.length_take_le _ _))).symm

/-- A fold of the specification on the values of words is the fold on the words, if
each step is. -/
theorem fold_toNat (f : Vector ℕ 8 → ℕ → Vector ℕ 8)
    (f' : Vector (BitVec 64) 8 → ℕ → Vector (BitVec 64) 8)
    (hf : ∀ h k, f (h.map BitVec.toNat) k = (f' h k).map BitVec.toNat) (l : List ℕ)
    (h : Vector (BitVec 64) 8) :
    l.foldl f (h.map BitVec.toNat) = (l.foldl f' h).map BitVec.toNat := by
  induction l generalizing h with
  | nil => rfl
  | cons k l ih => rw [List.foldl_cons, List.foldl_cons, hf, ih]

/-- The chaining value of the specification after a message is the values of the words
after it. -/
theorem state_toNat (personal message : List Bool) :
    Blake2b.state personal message = (state personal message).map BitVec.toNat := by
  unfold Blake2b.state state
  rw [initial_toNat]
  refine fold_toNat _ _ (fun h k => ?_) _ _
  simp only [block_toNat, compress_toNat]
  split_ifs <;> rfl

/-- A BLAKE2b-512 hash is the integer of the eight words of the final chaining value,
the least significant first. -/
theorem blake2b512_eq (personal message : List Bool) :
    blake2b512 personal message =
      (List.finRange 8).foldr (fun i n => (state personal message)[i].toNat + 2 ^ 64 * n) 0 := by
  simp only [blake2b512, state_toNat, Fin.getElem_fin, Vector.getElem_map]

end Halo2.Gadgets.Blake2b.Words
