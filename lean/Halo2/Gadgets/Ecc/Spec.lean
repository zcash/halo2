module

public import Halo2.Gadgets.Pasta.Curve

/-!
# What the ECC gadget's cells denote

A point is held in two cells, its affine coordinates, with `(0, 0)` for the
identity. `coords` is that representation, and the operations here are the ones
the gadget's instructions are specified to compute, as the Zcash protocol
specification defines them (§ 5.4.9.6 and § 5.4.9.7).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta

/-- `(Select_x(P), Select_y(P))`, and `(0, 0)` for `𝒪_ℙ`. -/
def coords (P : Point) : Fp × Fp := (P.x, P.y)

/-- `Extract_ℙ(P)`: the `x`-coordinate, and `0` for `𝒪_ℙ`. -/
def extract (P : Point) : Fp := (coords P).1

/-- Incomplete addition `⸭`: `⊥` if either argument is `⊥` or `𝒪_ℙ`, or if the two
have the same `x`-coordinate. -/
def incompleteAdd : Option Point → Option Point → Option Point
  | some P, some Q => if P = 0 ∨ Q = 0 ∨ P = Q ∨ P = -Q then none else some (P + Q)
  | _, _ => none

end Halo2.Gadgets.Ecc
