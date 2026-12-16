module

public import Halo2.Gadgets.Utilities.Bits
meta import Halo2.Gadgets.Utilities.Bits

/-!
# The BLAKE2b-512 hash that the BLAKE2b chip computes

BLAKE2b with a 64-byte output, no key, no salt, and a personalization, as RFC 7693
specifies it and as `halo2_gadgets/src/blake2b/chip.rs` computes it in a circuit.

A byte sequence is the sequence of its bits, eight to a byte, the least significant
bit of each byte first. A 64-bit word of a block is then `lebs2ip` of 64 consecutive
bits, and padding a block with zero bytes does not change its words.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake2b

/-- The initialization vector. -/
def iv : Vector ℕ 8 :=
  #v[0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
     0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179]

/-- The message word schedule of each round. Rounds 10 and 11 use rows 0 and 1. -/
def sigma : Vector (Vector (Fin 16) 16) 10 :=
  #v[#v[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
     #v[14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
     #v[11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
     #v[7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
     #v[9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
     #v[2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
     #v[12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
     #v[13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
     #v[6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
     #v[10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0]]

/-- Addition of 64-bit words. -/
def add (a b : ℕ) : ℕ := (a + b) % 2 ^ 64

/-- Rotation of a 64-bit word to the right by `n` bits. -/
def rotr (n w : ℕ) : ℕ := (w >>> n ||| w <<< (64 - n)) % 2 ^ 64

/-- The mixing function `G`, on the words of the working vector at `a`, `b`, `c`,
and `d`, with the message words `x` and `y`. -/
def g (v : Vector ℕ 16) (a b c d : Fin 16) (x y : ℕ) : Vector ℕ 16 :=
  let va := add (add v[a] v[b]) x
  let vd := rotr 32 (v[d] ^^^ va)
  let vc := add v[c] vd
  let vb := rotr 24 (v[b] ^^^ vc)
  let va := add (add va vb) y
  let vd := rotr 16 (vd ^^^ va)
  let vc := add vc vd
  let vb := rotr 63 (vb ^^^ vc)
  (((v.set a va).set b vb).set c vc).set d vd

/-- One round: `G` on the four columns, then on the four diagonals. -/
def round (m : Vector ℕ 16) (s : Vector (Fin 16) 16) (v : Vector ℕ 16) : Vector ℕ 16 :=
  let v := g v 0 4 8 12 m[s[0]] m[s[1]]
  let v := g v 1 5 9 13 m[s[2]] m[s[3]]
  let v := g v 2 6 10 14 m[s[4]] m[s[5]]
  let v := g v 3 7 11 15 m[s[6]] m[s[7]]
  let v := g v 0 5 10 15 m[s[8]] m[s[9]]
  let v := g v 1 6 11 12 m[s[10]] m[s[11]]
  let v := g v 2 7 8 13 m[s[12]] m[s[13]]
  g v 3 4 9 14 m[s[14]] m[s[15]]

/-- The compression function `F`: the chaining value `h`, the block `m`, the number
`t` of bytes hashed up to the end of the block, and whether the block is the last. -/
def compress (h : Vector ℕ 8) (m : Vector ℕ 16) (t : ℕ) (last : Bool) : Vector ℕ 8 :=
  let v : Vector ℕ 16 :=
    #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7],
       iv[0], iv[1], iv[2], iv[3],
       iv[4] ^^^ (t % 2 ^ 64), iv[5] ^^^ (t / 2 ^ 64 % 2 ^ 64),
       if last then iv[6] ^^^ (2 ^ 64 - 1) else iv[6], iv[7]]
  let v := (List.finRange 12).foldl (fun v (i : Fin 12) => round m sigma[i.val % 10] v) v
  Vector.ofFn fun i : Fin 8 => h[i] ^^^ v[i.val] ^^^ v[i.val + 8]

/-- The initial chaining value for a 64-byte output, no key, no salt, and the
16-byte personalization `personal`. -/
def initial (personal : List Bool) : Vector ℕ 8 :=
  #v[iv[0] ^^^ 0x01010040, iv[1], iv[2], iv[3], iv[4], iv[5],
     iv[6] ^^^ lebs2ip (personal.take 64), iv[7] ^^^ lebs2ip ((personal.drop 64).take 64)]

/-- Block `i` of a message, as its sixteen words. -/
def block (message : List Bool) (i : ℕ) : Vector ℕ 16 :=
  Vector.ofFn fun j : Fin 16 => lebs2ip ((message.drop (1024 * i + 64 * j.val)).take 64)

/-- The chaining value after the whole of a message, which is hashed in blocks of
128 bytes. The empty message has one block. -/
def state (personal message : List Bool) : Vector ℕ 8 :=
  let bytes := message.length / 8
  let blocks := max 1 ((bytes + 127) / 128)
  (List.range blocks).foldl
    (fun h i =>
      if i + 1 = blocks then compress h (block message i) bytes true
      else compress h (block message i) (128 * (i + 1)) false)
    (initial personal)

/-- `LEOS2IP_512` of the BLAKE2b-512 hash of a message under a personalization: the
eight words of the final chaining value, the least significant first. -/
def blake2b512 (personal message : List Bool) : ℕ :=
  (List.finRange 8).foldr (fun i n => (state personal message)[i] + 2 ^ 64 * n) 0

/-- The byte sequence of a list of bytes. -/
def ofBytes (bytes : List ℕ) : List Bool := bytes.flatMap (i2lebsp 8)

/-- The personalization `"Zcash_ExpandSeed"`, for the checks below. -/
private def expandSeed : List Bool :=
  ofBytes [90, 99, 97, 115, 104, 95, 69, 120, 112, 97, 110, 100, 83, 101, 101, 100]

-- BLAKE2b-512 of "abc" (RFC 7693, appendix A), of the empty message, and of a
-- message of more than one block, the last two under a personalization.
#guard blake2b512 (ofBytes (List.replicate 16 0)) (ofBytes [0x61, 0x62, 0x63]) =
  1864401202816984862877408775686447461080310228870100852685626711402904103602382352750688971679968010671105076184911503564887622896034594161466767239905466
#guard blake2b512 expandSeed [] =
  3368021451762525071602846267378017853403544892565639741724262179217032935552692143504665766874045213800767288400375125217871535219361586494772936192171265
#guard blake2b512 expandSeed
    (ofBytes (List.range 200)) =
  5124475760963593418412556476937056889925851563705496495726211429755944729489910150395697992284301100060141316281055383373717785091201822591790044824015875

end Halo2.Gadgets.Blake2b
