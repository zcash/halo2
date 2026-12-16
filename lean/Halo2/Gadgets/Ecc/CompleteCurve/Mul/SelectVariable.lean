module

public import Halo2.Gadgets.Ecc.Basic

/-!
# Scalar multiplication over checked bits: the gate that selects a variable point

`SelectVariable` is the gate `select variable point or identity`, a part of
`multiply_variable`: a point, or the identity, as a bit says. `SelectVariable.sound`
(`Halo2/Gadgets/Ecc/CompleteCurve/Mul/Sound.lean`) establishes its contract, and
`SelectVariable.complete` (`Halo2/Gadgets/Ecc/CompleteCurve/Mul/Assignment.lean`) is
the converse.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace SelectVariable

/-- The gate `select variable point or identity`, over a bit cell, the cells of the
base, and the cells of the selected point. -/
structure Constraints (bit : Fp) (base sel : Fp × Fp) : Prop where
  x : sel.1 - bit * base.1 = 0
  y : sel.2 - bit * base.2 = 0

/-- What the gate provides: when the bit cell holds the bit `b` and the base holds the
point `B`, the selected cells hold `B` if `b` is set, and the identity otherwise. -/
def Contract (bit : Fp) (base sel : Fp × Fp) : Prop :=
  ∀ (b : Bool) (B : Point), bit = ((b.toNat : ℕ) : Fp) → base = coords B →
    sel = coords (b.toNat • B)

end SelectVariable

end Halo2.Gadgets.Ecc.CompleteCurve
