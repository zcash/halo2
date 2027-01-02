module

public import Halo2.Gadgets.Utilities.Bits
meta import Halo2.Gadgets.Utilities.Bits

/-!
# The BLAKE3 hash of one chunk

BLAKE3 with a 32-byte output, of an input of at most 1024 bytes, in each of its three
modes, as the BLAKE3 paper (<https://github.com/BLAKE3-team/BLAKE3-specs>, § 2)
specifies it and as `halo2_gadgets/src/blake3/chip.rs` computes its key derivation
in a circuit.

An input of at most 1024 bytes is one chunk, which is the root of its tree: there are
no parent nodes, and the counter of every compression is zero. The compression
function is stated in full, with its counter and its sixteen output words.

A byte sequence is the sequence of its bits, eight to a byte, the least significant
bit of each byte first. A 32-bit word of a block is then `lebs2ip` of 32 consecutive
bits, and padding a block with zero bytes does not change its words.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake3

/-- The initialization vector. -/
def iv : Vector ℕ 8 :=
  #v[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
     0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]

/-- The permutation of the message words between two rounds. -/
def permutation : Vector (Fin 16) 16 :=
  #v[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]

/-! The flags of a compression, which are combined with `|||`. -/

/-- `CHUNK_START`, the flag of the first block of a chunk. -/
def Flag.chunkStart : ℕ := 2 ^ 0

/-- `CHUNK_END`, the flag of the last block of a chunk. -/
def Flag.chunkEnd : ℕ := 2 ^ 1

/-- `PARENT`, the flag of a parent node. -/
def Flag.parent : ℕ := 2 ^ 2

/-- `ROOT`, the flag of the compression that gives the output. -/
def Flag.root : ℕ := 2 ^ 3

/-- `KEYED_HASH`, the flag of the keyed hash mode. -/
def Flag.keyedHash : ℕ := 2 ^ 4

/-- `DERIVE_KEY_CONTEXT`, the flag of the hash of the context string in the key
derivation mode. -/
def Flag.deriveKeyContext : ℕ := 2 ^ 5

/-- `DERIVE_KEY_MATERIAL`, the flag of the hash of the key material in the key
derivation mode. -/
def Flag.deriveKeyMaterial : ℕ := 2 ^ 6

/-- Addition of 32-bit words. -/
def add (a b : ℕ) : ℕ := (a + b) % 2 ^ 32

/-- Rotation of a 32-bit word to the right by `n` bits. -/
def rotr (n w : ℕ) : ℕ := (w >>> n ||| w <<< (32 - n)) % 2 ^ 32

/-- The quarter-round function `G`, on the words of the state at `a`, `b`, `c`, and
`d`, with the message words `x` and `y`. -/
def g (v : Vector ℕ 16) (a b c d : Fin 16) (x y : ℕ) : Vector ℕ 16 :=
  let va := add (add v[a] v[b]) x
  let vd := rotr 16 (v[d] ^^^ va)
  let vc := add v[c] vd
  let vb := rotr 12 (v[b] ^^^ vc)
  let va := add (add va vb) y
  let vd := rotr 8 (vd ^^^ va)
  let vc := add vc vd
  let vb := rotr 7 (vb ^^^ vc)
  (((v.set a va).set b vb).set c vc).set d vd

/-- One round: `G` on the four columns, then on the four diagonals. -/
def round (m : Vector ℕ 16) (v : Vector ℕ 16) : Vector ℕ 16 :=
  let v := g v 0 4 8 12 m[0] m[1]
  let v := g v 1 5 9 13 m[2] m[3]
  let v := g v 2 6 10 14 m[4] m[5]
  let v := g v 3 7 11 15 m[6] m[7]
  let v := g v 0 5 10 15 m[8] m[9]
  let v := g v 1 6 11 12 m[10] m[11]
  let v := g v 2 7 8 13 m[12] m[13]
  g v 3 4 9 14 m[14] m[15]

/-- The message words of the next round. -/
def permute (m : Vector ℕ 16) : Vector ℕ 16 := Vector.ofFn fun i : Fin 16 => m[permutation[i]]

/-- The state after `n` rounds, with the message words of the round after them. -/
def rounds (n : ℕ) (m v : Vector ℕ 16) : Vector ℕ 16 × Vector ℕ 16 :=
  (List.range n).foldl (fun s _ => (permute s.1, round s.1 s.2)) (m, v)

/-- The compression function: the chaining value `h`, the block `m`, the counter `t`,
the number `b` of bytes of the block, and the flags `d`. The result is the sixteen
words of the output. -/
def compress (h : Vector ℕ 8) (m : Vector ℕ 16) (t b d : ℕ) : Vector ℕ 16 :=
  let v : Vector ℕ 16 :=
    #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7],
       iv[0], iv[1], iv[2], iv[3],
       t % 2 ^ 32, t / 2 ^ 32 % 2 ^ 32, b, d]
  let v := (rounds 7 m v).2
  Vector.ofFn fun i : Fin 16 =>
    if h8 : i.val < 8 then v[i.val] ^^^ v[i.val + 8] else v[i.val] ^^^ h[i.val - 8]

/-- The first eight words of an output of the compression function: a chaining value,
or the first 32 bytes of the output of a root. -/
def chainingValue (output : Vector ℕ 16) : Vector ℕ 8 :=
  Vector.ofFn fun i : Fin 8 => output[i.val]

/-- Block `i` of an input, as its sixteen words. -/
def block (input : List Bool) (i : ℕ) : Vector ℕ 16 :=
  Vector.ofFn fun j : Fin 16 => lebs2ip ((input.drop (512 * i + 32 * j.val)).take 32)

/-- The first eight words of the output for an input of at most 1024 bytes under a key
and the flags of a mode. The input is one chunk, which is hashed in blocks of 64 bytes
with the counter zero, and the empty input has one block. The chunk is the root. -/
def state (key : Vector ℕ 8) (flags : ℕ) (input : List Bool) : Vector ℕ 8 :=
  let bytes := input.length / 8
  let blocks := max 1 ((bytes + 63) / 64)
  (List.range blocks).foldl
    (fun h i =>
      let flags := if i = 0 then flags ||| Flag.chunkStart else flags
      let flags := if i + 1 = blocks then flags ||| Flag.chunkEnd ||| Flag.root else flags
      chainingValue (compress h (block input i) 0 (min 64 (bytes - 64 * i)) flags))
    key

/-- `LEOS2IP_256` of eight words, the least significant first. -/
def value (h : Vector ℕ 8) : ℕ := (List.finRange 8).foldr (fun i n => h[i] + 2 ^ 32 * n) 0

/-- `LEOS2IP_256` of the BLAKE3 hash of an input of at most 1024 bytes. -/
def hash (input : List Bool) : ℕ := value (state iv 0 input)

/-- The eight words of a 32-byte key. -/
def keyWords (key : List Bool) : Vector ℕ 8 :=
  Vector.ofFn fun j : Fin 8 => lebs2ip ((key.drop (32 * j.val)).take 32)

/-- `LEOS2IP_256` of the BLAKE3 keyed hash of an input of at most 1024 bytes under a
32-byte key. -/
def keyedHash (key input : List Bool) : ℕ := value (state (keyWords key) Flag.keyedHash input)

/-- The key of a context string of at most 1024 bytes in the key derivation mode: its
hash under the flag of a context. -/
def contextKey (context : List Bool) : Vector ℕ 8 := state iv Flag.deriveKeyContext context

/-- The words of the key that the key derivation mode derives from a context string and
key material, each of at most 1024 bytes. -/
def deriveKeyState (context material : List Bool) : Vector ℕ 8 :=
  state (contextKey context) Flag.deriveKeyMaterial material

/-- `LEOS2IP_256` of the key that the key derivation mode derives from a context string
and key material, each of at most 1024 bytes. -/
def deriveKey (context material : List Bool) : ℕ := value (deriveKeyState context material)

/-- The byte sequence of a list of bytes. -/
def ofBytes (bytes : List ℕ) : List Bool := bytes.flatMap (i2lebsp 8)

/-- The byte sequence of a string of ASCII characters: one byte to a character, which
is the string's UTF-8 encoding. -/
def ofString (s : String) : List Bool := ofBytes (s.toList.map Char.toNat)

/-- `LEOS2IP` of the bytes that a string of lowercase hexadecimal digits gives, two
digits to a byte: the integer of a hash as it is published. -/
def ofHex (s : String) : ℕ :=
  let digit (c : Char) : ℕ := if c.isDigit then c.toNat - 48 else c.toNat - 87
  let rec go : List Char → ℕ
    | hi :: lo :: rest => 16 * digit hi + digit lo + 256 * go rest
    | _ => 0
  go s.toList

/-- The input of `n` bytes of the published test vectors: byte `i` is `i % 251`. -/
private def testInput (n : ℕ) : List Bool := ofBytes ((List.range n).map (· % 251))

/-- The key of the published test vectors. -/
private def testKey : List Bool := ofString "whats the Elvish word for friend"

/-- The context string of the published test vectors. -/
private def testContext : List Bool := ofString "BLAKE3 2019-12-27 16:29:52 test vectors context"

-- The byte sequence of the context string is that of its UTF-8 encoding.
#guard testContext = ofBytes ("BLAKE3 2019-12-27 16:29:52 test vectors context".toUTF8.toList.map
  UInt8.toNat)

-- The first 32 bytes of `hash`, `keyed_hash`, and `derive_key` of `test_vectors.json`
-- of the reference implementation, for inputs of no bytes, of one byte, of one block
-- less a byte, of one block, of one block and a byte, and of one chunk.
#guard hash (testInput 0) =
  ofHex "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
#guard hash (testInput 1) =
  ofHex "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213"
#guard hash (testInput 63) =
  ofHex "e9bc37a594daad83be9470df7f7b3798297c3d834ce80ba85d6e207627b7db7b"
#guard hash (testInput 64) =
  ofHex "4eed7141ea4a5cd4b788606bd23f46e212af9cacebacdc7d1f4c6dc7f2511b98"
#guard hash (testInput 65) =
  ofHex "de1e5fa0be70df6d2be8fffd0e99ceaa8eb6e8c93a63f2d8d1c30ecb6b263dee"
#guard hash (testInput 1024) =
  ofHex "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7"
#guard keyedHash testKey (testInput 0) =
  ofHex "92b2b75604ed3c761f9d6f62392c8a9227ad0ea3f09573e783f1498a4ed60d26"
#guard keyedHash testKey (testInput 1) =
  ofHex "6d7878dfff2f485635d39013278ae14f1454b8c0a3a2d34bc1ab38228a80c95b"
#guard keyedHash testKey (testInput 63) =
  ofHex "bb1eb5d4afa793c1ebdd9fb08def6c36d10096986ae0cfe148cd101170ce37ae"
#guard keyedHash testKey (testInput 64) =
  ofHex "ba8ced36f327700d213f120b1a207a3b8c04330528586f414d09f2f7d9ccb7e6"
#guard keyedHash testKey (testInput 65) =
  ofHex "c0a4edefa2d2accb9277c371ac12fcdbb52988a86edc54f0716e1591b4326e72"
#guard keyedHash testKey (testInput 1024) =
  ofHex "75c46f6f3d9eb4f55ecaaee480db732e6c2105546f1e675003687c31719c7ba4"
#guard deriveKey testContext (testInput 0) =
  ofHex "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d"
#guard deriveKey testContext (testInput 1) =
  ofHex "b3e2e340a117a499c6cf2398a19ee0d29cca2bb7404c73063382693bf66cb06c"
#guard deriveKey testContext (testInput 63) =
  ofHex "b6451e30b953c206e34644c6803724e9d2725e0893039cfc49584f991f451af3"
#guard deriveKey testContext (testInput 64) =
  ofHex "a5c4a7053fa86b64746d4bb688d06ad1f02a18fce9afd3e818fefaa7126bf73e"
#guard deriveKey testContext (testInput 65) =
  ofHex "51fd05c3c1cfbc8ed67d139ad76f5cf8236cd2acd26627a30c104dfd9d3ff8a8"
#guard deriveKey testContext (testInput 1024) =
  ofHex "7356cd7720d5b66b6d0697eb3177d9f8d73a4a5c5e968896eb6a689684302706"

end Halo2.Gadgets.Blake3
