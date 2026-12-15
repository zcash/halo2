module

public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs

/-!
# The Merkle path gadget: the definitions of its statements

The definitions that the contracts of `Halo2.Gadgets.Sinsemilla.Merkle` are stated
with: `MerkleCRH` of the Zcash protocol specification (`crh`), one layer of a path
as the chip constrains it (`MerkleLevel`), a layer that the chip can assign
(`MerkleLevelDefined`), and a path of such layers (`MerklePath`).
This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Merkle
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-- `MerkleCRH` of the Zcash protocol specification (§ 5.4.1.3) with the generators
as arguments, the layer given as `l = MerkleDepth - 1 - layer`, and `none` for `⊥`.
The specification's function returns `0` where this is `none`. -/
def crh (S : ℕ → Point) (Q : Point) (l : ℕ) (left right : Fp) : Option Fp :=
  (hashToPoint S Q (i2lebsp 10 l ++ i2lebsp 255 left.val ++ i2lebsp 255 right.val)).map
    extract

/-- One layer of a Merkle path as the chip constrains it: `out` is the
`x`-coordinate of the Sinsemilla hash of `l` and of some 255-bit encodings of `left`
and `right`, which need not be the canonical ones, and nothing is required of `out`
when that hash is `⊥`. -/
def MerkleLevel (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp) : Prop :=
  ∃ L R : ℕ, L < 2 ^ 255 ∧ R < 2 ^ 255 ∧ (L : Fp) = left ∧ (R : Fp) = right ∧
    ∀ P : Point,
      hashToPoint S Q (i2lebsp 10 l ++ i2lebsp 255 L ++ i2lebsp 255 R) = some P →
        out = extract P

/-- One layer of a Merkle path whose hash is a point: `out` is the `x`-coordinate of
the Sinsemilla hash of `l` and of some 255-bit encodings `L` and `R` of `left` and
`right`, and that hash is not `⊥`. It is the inputs and the output with which the
chip can assign a layer, and it implies `MerkleLevel`. -/
def MerkleLevelDefined (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp) : Prop :=
  ∃ L R : ℕ, L < 2 ^ 255 ∧ R < 2 ^ 255 ∧ (L : Fp) = left ∧ (R : Fp) = right ∧
    ∃ P : Point,
      hashToPoint S Q (i2lebsp 10 l ++ i2lebsp 255 L ++ i2lebsp 255 R) = some P ∧
        out = extract P

/-- A Merkle path from a leaf to a root, as the gadget constrains it: there are
nodes from the leaf to the root, each a `MerkleLevel` of the one below it and the
sibling the path gives, in the order the position gives. Level `i`, counted from
the leaf, is hashed with `l = i`. The depth is the length of the path. -/
def MerklePath (S : ℕ → Point) (Q : Point) (path : List Fp) (pos : ℕ) (leaf root : Fp) :
    Prop :=
  ∃ node : ℕ → Fp, node 0 = leaf ∧ node path.length = root ∧
    ∀ (i : ℕ) (h : i < path.length),
      MerkleLevel S Q i
        (if pos.testBit i then path[i] else node i)
        (if pos.testBit i then node i else path[i])
        (node (i + 1))

end Halo2.Gadgets.Sinsemilla.Merkle
