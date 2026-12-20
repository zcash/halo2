module

public import Halo2.Gadgets.Blake3.Spec
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# BLAKE3 over 32-bit words

The functions of `Halo2/Gadgets/Blake3/Spec.lean` over `BitVec 32`, with the
operations of machine words in the order in which a circuit computes them, and the
proofs that they are the functions of the specification.

`deriveKeyBlock` is the one compression that derives a key from 64 bytes of key
material, which is what `halo2_gadgets/src/blake3/chip/binary.rs` builds a
circuit of (`deriveKeyState_eq_deriveKeyBlock`).

The words of an output of the specification are then below `2^32`, so a hash is an
integer below `2^256` (`hash_lt`, `keyedHash_lt`, `deriveKey_lt`).
-/

@[expose] public section

namespace Halo2.Gadgets.Blake3.Words

/-- The quarter-round function `G` on the four words `a`, `b`, `c`, and `d` of the
state, with the message words `x` and `y`. -/
def g (a b c d x y : BitVec 32) : BitVec 32 × BitVec 32 × BitVec 32 × BitVec 32 :=
  let a := a + b + x
  let d := (d ^^^ a).rotateRight 16
  let c := c + d
  let b := (b ^^^ c).rotateRight 12
  let a := a + b + y
  let d := (d ^^^ a).rotateRight 8
  let c := c + d
  let b := (b ^^^ c).rotateRight 7
  (a, b, c, d)

/-- One round, on the message words `m` of the round: `G` on the four columns, then on
the four diagonals. -/
def round (m v : Vector (BitVec 32) 16) : Vector (BitVec 32) 16 :=
  let (v0, v4, v8, v12) := g v[0] v[4] v[8] v[12] m[0] m[1]
  let (v1, v5, v9, v13) := g v[1] v[5] v[9] v[13] m[2] m[3]
  let (v2, v6, v10, v14) := g v[2] v[6] v[10] v[14] m[4] m[5]
  let (v3, v7, v11, v15) := g v[3] v[7] v[11] v[15] m[6] m[7]
  let (v0, v5, v10, v15) := g v0 v5 v10 v15 m[8] m[9]
  let (v1, v6, v11, v12) := g v1 v6 v11 v12 m[10] m[11]
  let (v2, v7, v8, v13) := g v2 v7 v8 v13 m[12] m[13]
  let (v3, v4, v9, v14) := g v3 v4 v9 v14 m[14] m[15]
  #v[v0, v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15]

/-- The message words of the next round. -/
def permute (m : Vector (BitVec 32) 16) : Vector (BitVec 32) 16 :=
  Vector.ofFn fun i : Fin 16 => m[permutation[i]]

/-- The state after `n` rounds, with the message words of the round after them. -/
def rounds (n : ℕ) (m v : Vector (BitVec 32) 16) :
    Vector (BitVec 32) 16 × Vector (BitVec 32) 16 :=
  (List.range n).foldl (fun s _ => (permute s.1, round s.1 s.2)) (m, v)

/-- The initialization vector. -/
def iv : Vector (BitVec 32) 8 := Blake3.iv.map (BitVec.ofNat 32)

/-- The compression function: the chaining value `h`, the block `m`, the counter `t`,
the number `b` of bytes of the block, and the flags `d`. The result is the sixteen
words of the output. -/
def compress (h : Vector (BitVec 32) 8) (m : Vector (BitVec 32) 16) (t : ℕ)
    (b d : BitVec 32) : Vector (BitVec 32) 16 :=
  let v : Vector (BitVec 32) 16 :=
    #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7],
       iv[0], iv[1], iv[2], iv[3],
       BitVec.ofNat 32 t, BitVec.ofNat 32 (t / 2 ^ 32), b, d]
  let v := (rounds 7 m v).2
  Vector.ofFn fun i : Fin 16 =>
    if h8 : i.val < 8 then v[i.val] ^^^ v[i.val + 8] else v[i.val] ^^^ h[i.val - 8]

/-- The first eight words of an output of the compression function. -/
def chainingValue (output : Vector (BitVec 32) 16) : Vector (BitVec 32) 8 :=
  Vector.ofFn fun i : Fin 8 => output[i.val]

/-- The chaining value of the state after the rounds of a compression: the first eight
words of the output, which do not read the chaining value that was compressed. -/
def stateChainingValue (v : Vector (BitVec 32) 16) : Vector (BitVec 32) 8 :=
  #v[v[0] ^^^ v[8], v[1] ^^^ v[9], v[2] ^^^ v[10], v[3] ^^^ v[11],
     v[4] ^^^ v[12], v[5] ^^^ v[13], v[6] ^^^ v[14], v[7] ^^^ v[15]]

/-- The first eight words of an output of the compression function are the chaining
value of the state after the seven rounds. -/
theorem chainingValue_compress (h : Vector (BitVec 32) 8) (m : Vector (BitVec 32) 16) (t : ℕ)
    (b d : BitVec 32) :
    chainingValue (compress h m t b d) =
      stateChainingValue (rounds 7 m
        #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
           BitVec.ofNat 32 t, BitVec.ofNat 32 (t / 2 ^ 32), b, d]).2 := by
  ext i hi
  interval_cases i <;> simp [chainingValue, compress, stateChainingValue]

/-- Block `i` of an input, as its sixteen words. -/
def block (input : List Bool) (i : ℕ) : Vector (BitVec 32) 16 :=
  (Blake3.block input i).map (BitVec.ofNat 32)

/-- The first eight words of the output for an input of at most 1024 bytes under a key
and the flags of a mode. -/
def state (key : Vector (BitVec 32) 8) (flags : BitVec 32) (input : List Bool) :
    Vector (BitVec 32) 8 :=
  let bytes := input.length / 8
  let blocks := max 1 ((bytes + 63) / 64)
  (List.range blocks).foldl
    (fun h i =>
      let flags := if i = 0 then flags ||| BitVec.ofNat 32 Flag.chunkStart else flags
      let flags :=
        if i + 1 = blocks then flags ||| BitVec.ofNat 32 Flag.chunkEnd ||| BitVec.ofNat 32 Flag.root
        else flags
      chainingValue
        (compress h (block input i) 0 (BitVec.ofNat 32 (min 64 (bytes - 64 * i))) flags))
    key

/-- The eight words of a 32-byte key. -/
def keyWords (key : List Bool) : Vector (BitVec 32) 8 :=
  (Blake3.keyWords key).map (BitVec.ofNat 32)

/-- The key of a context string of at most 1024 bytes in the key derivation mode. -/
def contextKey (context : List Bool) : Vector (BitVec 32) 8 :=
  state iv (BitVec.ofNat 32 Flag.deriveKeyContext) context

/-- The words of the key that the key derivation mode derives from a context string and
key material, each of at most 1024 bytes. -/
def deriveKeyState (context material : List Bool) : Vector (BitVec 32) 8 :=
  state (contextKey context) (BitVec.ofNat 32 Flag.deriveKeyMaterial) material

/-- The words of the key that the key derivation mode derives from the key of a
context string and one block of 64 bytes of key material: one compression, of the
first and last block of a chunk that is the root. -/
def deriveKeyBlock (key : Vector (BitVec 32) 8) (m : Vector (BitVec 32) 16) :
    Vector (BitVec 32) 8 :=
  chainingValue (compress key m 0 64#32 75#32)

/-! ## The functions of the specification -/

/-- `G` on the words of the state at `a`, `b`, `c`, and `d`. -/
def gAt (v : Vector (BitVec 32) 16) (a b c d : Fin 16) (x y : BitVec 32) :
    Vector (BitVec 32) 16 :=
  let r := g v[a] v[b] v[c] v[d] x y
  (((v.set a r.1).set b r.2.1).set c r.2.2.1).set d r.2.2.2

/-- Addition of the specification on the values of words is addition of the words. -/
theorem add_toNat (a b : BitVec 32) : Blake3.add a.toNat b.toNat = (a + b).toNat := by
  simp [Blake3.add]

/-- Rotation of the specification on the value of a word is rotation of the word. -/
theorem rotr_toNat (n : ℕ) (hn : n < 32) (w : BitVec 32) :
    Blake3.rotr n w.toNat = (w.rotateRight n).toNat := by
  have h : w.toNat >>> n < 2 ^ 32 := lt_of_le_of_lt (Nat.shiftRight_le _ _) w.isLt
  rw [Blake3.rotr, Nat.or_mod_two_pow, Nat.mod_eq_of_lt h, BitVec.rotateRight_def,
    BitVec.toNat_or, BitVec.toNat_ushiftRight, BitVec.toNat_shiftLeft, Nat.mod_eq_of_lt hn]

/-- `G` of the specification on the values of words is `G` on the words. -/
theorem g_toNat (v : Vector (BitVec 32) 16) (a b c d : Fin 16) (x y : BitVec 32) :
    Blake3.g (v.map BitVec.toNat) a b c d x.toNat y.toNat =
      (gAt v a b c d x y).map BitVec.toNat := by
  simp only [Blake3.g, gAt, g, Vector.map_set, Fin.getElem_fin, Vector.getElem_map, add_toNat,
    ← BitVec.toNat_xor, rotr_toNat _ (by decide : 16 < 32), rotr_toNat _ (by decide : 12 < 32),
    rotr_toNat _ (by decide : 8 < 32), rotr_toNat _ (by decide : 7 < 32)]

/-- A word of the result of `G` at four words: a word of `G`, or the word that was. -/
theorem gAt_getElem (v : Vector (BitVec 32) 16) (a b c d : Fin 16) (x y : BitVec 32) (i : ℕ)
    (hi : i < 16) :
    (gAt v a b c d x y)[i] =
      if d.val = i then (g v[a] v[b] v[c] v[d] x y).2.2.2
      else if c.val = i then (g v[a] v[b] v[c] v[d] x y).2.2.1
      else if b.val = i then (g v[a] v[b] v[c] v[d] x y).2.1
      else if a.val = i then (g v[a] v[b] v[c] v[d] x y).1 else v[i] := by
  simp only [gAt, Vector.getElem_set]

/-- A round is `G` at the four columns, then at the four diagonals. -/
theorem round_eq (m v : Vector (BitVec 32) 16) :
    round m v =
      gAt (gAt (gAt (gAt (gAt (gAt (gAt (gAt v 0 4 8 12 m[0] m[1]) 1 5 9 13 m[2] m[3])
        2 6 10 14 m[4] m[5]) 3 7 11 15 m[6] m[7]) 0 5 10 15 m[8] m[9]) 1 6 11 12 m[10] m[11])
        2 7 8 13 m[12] m[13]) 3 4 9 14 m[14] m[15] := by
  ext i hi
  interval_cases i <;> simp [gAt_getElem, round]

/-- A round of the specification on the values of words is the round on the words. -/
theorem round_toNat (m v : Vector (BitVec 32) 16) :
    Blake3.round (m.map BitVec.toNat) (v.map BitVec.toNat) =
      (round m v).map BitVec.toNat := by
  simp only [Blake3.round, Vector.getElem_map, g_toNat, round_eq]

/-- The permutation of the specification on the values of words is the permutation of
the words. -/
theorem permute_toNat (m : Vector (BitVec 32) 16) :
    Blake3.permute (m.map BitVec.toNat) = (permute m).map BitVec.toNat := by
  ext i hi
  simp [Blake3.permute, permute]

/-- Rounds of the specification on the values of words are the rounds on the words. -/
theorem rounds_toNat (n : ℕ) (m v : Vector (BitVec 32) 16) :
    Blake3.rounds n (m.map BitVec.toNat) (v.map BitVec.toNat) =
      ((rounds n m v).1.map BitVec.toNat, (rounds n m v).2.map BitVec.toNat) := by
  unfold Blake3.rounds rounds
  generalize List.range n = l
  induction l generalizing m v with
  | nil => rfl
  | cons i l ih => rw [List.foldl_cons, List.foldl_cons, permute_toNat, round_toNat, ih]

/-- The compression function of the specification on the values of words is the
compression function on the words. -/
theorem compress_toNat (h : Vector (BitVec 32) 8) (m : Vector (BitVec 32) 16) (t : ℕ)
    (b d : BitVec 32) :
    Blake3.compress (h.map BitVec.toNat) (m.map BitVec.toNat) t b.toNat d.toNat =
      (compress h m t b d).map BitVec.toNat := by
  have h0 : (#v[(h.map BitVec.toNat)[0], (h.map BitVec.toNat)[1], (h.map BitVec.toNat)[2],
      (h.map BitVec.toNat)[3], (h.map BitVec.toNat)[4], (h.map BitVec.toNat)[5],
      (h.map BitVec.toNat)[6], (h.map BitVec.toNat)[7],
      Blake3.iv[0], Blake3.iv[1], Blake3.iv[2], Blake3.iv[3],
      t % 2 ^ 32, t / 2 ^ 32 % 2 ^ 32, b.toNat, d.toNat] : Vector ℕ 16) =
      (#v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
        BitVec.ofNat 32 t, BitVec.ofNat 32 (t / 2 ^ 32), b, d] :
          Vector (BitVec 32) 16).map BitVec.toNat := by
    ext i hi
    interval_cases i <;> simp [iv, Blake3.iv]
  simp only [Blake3.compress, compress, h0, rounds_toNat]
  ext i hi
  simp only [Vector.getElem_ofFn, Vector.getElem_map]
  split_ifs <;> simp

/-- The chaining value of the specification on the values of words is the chaining
value on the words. -/
theorem chainingValue_toNat (output : Vector (BitVec 32) 16) :
    Blake3.chainingValue (output.map BitVec.toNat) = (chainingValue output).map BitVec.toNat := by
  ext i hi
  simp [Blake3.chainingValue, chainingValue]

/-- A block of the specification is the values of its words. -/
theorem block_toNat (input : List Bool) (i : ℕ) :
    Blake3.block input i = (block input i).map BitVec.toNat := by
  ext j hj
  simp only [block, Blake3.block, Vector.getElem_map, Vector.getElem_ofFn, BitVec.toNat_ofNat]
  exact (Nat.mod_eq_of_lt (lebs2ip_lt _ 32 (List.length_take_le _ _))).symm

/-- The words of a key of the specification are the values of its words. -/
theorem keyWords_toNat (key : List Bool) :
    Blake3.keyWords key = (keyWords key).map BitVec.toNat := by
  ext j hj
  simp only [keyWords, Blake3.keyWords, Vector.getElem_map, Vector.getElem_ofFn,
    BitVec.toNat_ofNat]
  exact (Nat.mod_eq_of_lt (lebs2ip_lt _ 32 (List.length_take_le _ _))).symm

/-- The initialization vector of the specification is the values of its words. -/
theorem iv_toNat : Blake3.iv = iv.map BitVec.toNat := by
  ext i hi
  interval_cases i <;> simp [iv, Blake3.iv]

/-- A fold of the specification on the values of words is the fold on the words, if
each step is. -/
theorem fold_toNat (f : Vector ℕ 8 → ℕ → Vector ℕ 8)
    (f' : Vector (BitVec 32) 8 → ℕ → Vector (BitVec 32) 8)
    (hf : ∀ h k, f (h.map BitVec.toNat) k = (f' h k).map BitVec.toNat) (l : List ℕ)
    (h : Vector (BitVec 32) 8) :
    l.foldl f (h.map BitVec.toNat) = (l.foldl f' h).map BitVec.toNat := by
  induction l generalizing h with
  | nil => rfl
  | cons k l ih => rw [List.foldl_cons, List.foldl_cons, hf, ih]

/-- The output of the specification for the values of the words of a key and of the
flags is the values of the words of the output. -/
theorem state_toNat (key : Vector (BitVec 32) 8) (flags : BitVec 32) (input : List Bool) :
    Blake3.state (key.map BitVec.toNat) flags.toNat input =
      (state key flags input).map BitVec.toNat := by
  unfold Blake3.state state
  refine fold_toNat _ _ (fun h k => ?_) _ _
  have hb : min 64 (input.length / 8 - 64 * k) < 2 ^ 32 := by omega
  have hc := compress_toNat h (block input k) 0
    (BitVec.ofNat 32 (min 64 (input.length / 8 - 64 * k)))
  rw [BitVec.toNat_ofNat, Nat.mod_eq_of_lt hb] at hc
  have e1 (f : BitVec 32) :
      f.toNat ||| Flag.chunkStart = (f ||| BitVec.ofNat 32 Flag.chunkStart).toNat := by
    simp [Flag.chunkStart]
  have e2 (f : BitVec 32) : f.toNat ||| Flag.chunkEnd ||| Flag.root =
      (f ||| BitVec.ofNat 32 Flag.chunkEnd ||| BitVec.ofNat 32 Flag.root).toNat := by
    simp [Flag.chunkEnd, Flag.root]
  simp only [block_toNat]
  split_ifs <;> simp only [e1, e2, hc, chainingValue_toNat]

/-- The key of a context string of the specification is the values of its words. -/
theorem contextKey_toNat (context : List Bool) :
    Blake3.contextKey context = (contextKey context).map BitVec.toNat := by
  have h := state_toNat iv (BitVec.ofNat 32 Flag.deriveKeyContext) context
  rw [← iv_toNat] at h
  exact h

/-- The words of a derived key of the specification are the values of its words. -/
theorem deriveKeyState_toNat (context material : List Bool) :
    Blake3.deriveKeyState context material =
      (deriveKeyState context material).map BitVec.toNat := by
  have h := state_toNat (contextKey context) (BitVec.ofNat 32 Flag.deriveKeyMaterial) material
  rw [← contextKey_toNat] at h
  exact h

/-- A key that is derived from 64 bytes of key material is derived by one compression
of the block of the key material. -/
theorem deriveKeyState_eq_deriveKeyBlock (context material : List Bool)
    (h : material.length = 512) :
    deriveKeyState context material = deriveKeyBlock (contextKey context) (block material 0) := by
  simp [deriveKeyState, state, deriveKeyBlock, h, Flag.deriveKeyMaterial, Flag.chunkStart,
    Flag.chunkEnd, Flag.root]

/-- The integer of the values of eight words is below `2^256`. -/
theorem value_lt (h : Vector (BitVec 32) 8) : value (h.map BitVec.toNat) < 2 ^ 256 := by
  have hw := words_lt (B := 2 ^ 32) (h.map BitVec.toNat)
    (fun i => by simp only [Fin.getElem_fin, Vector.getElem_map]; exact h[i.val].isLt)
    (List.finRange 8)
  rw [List.length_finRange, ← pow_mul] at hw
  exact hw

/-- A BLAKE3 hash is below `2^256`. -/
theorem hash_lt (input : List Bool) : hash input < 2 ^ 256 := by
  have h : Blake3.state Blake3.iv 0 input = _ := iv_toNat ▸ state_toNat iv 0 input
  rw [hash, h]
  exact value_lt _

/-- A BLAKE3 keyed hash is below `2^256`. -/
theorem keyedHash_lt (key input : List Bool) : keyedHash key input < 2 ^ 256 := by
  have h : Blake3.state (Blake3.keyWords key) Flag.keyedHash input = _ :=
    keyWords_toNat key ▸ state_toNat (keyWords key) (BitVec.ofNat 32 Flag.keyedHash) input
  rw [keyedHash, h]
  exact value_lt _

/-- A key that BLAKE3 derives is below `2^256`. -/
theorem deriveKey_lt (context material : List Bool) : deriveKey context material < 2 ^ 256 := by
  rw [deriveKey, deriveKeyState_toNat]
  exact value_lt _

end Halo2.Gadgets.Blake3.Words
