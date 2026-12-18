module

public import Halo2.Gadgets.Ecc.Basic

/-!
# Constraining two points to be equal

The instruction `constrain_equal` of `EccChip` (`halo2_gadgets/src/ecc/chip.rs`).
Its region `constrain equal` has no cells of its own: it adds two copy
constraints, between the `x`-coordinate cells and between the `y`-coordinate
cells of the two points.

What the chip establishes: the two pairs of cells are equal, hence so are the
points they hold. The contract is exact: equal cells satisfy the copy constraints
(`complete`), so the constraints hold exactly when the contract does
(`constraints_iff`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.ConstrainEqual
open Halo2.Gadgets.Pasta

/-- What `constrain_equal` provides, over the two points `a`, `b` (each a pair of
cells): the cells are equal. -/
def Contract (a b : Fp × Fp) : Prop := a = b

/-- The copy constraints of `constrain_equal`. -/
structure Constraints (a b : Fp × Fp) : Prop where
  /-- The `x`-coordinate cells are equal. -/
  x : a.1 = b.1
  /-- The `y`-coordinate cells are equal. -/
  y : a.2 = b.2

/-- The copy constraints establish the contract of `constrain_equal`. -/
theorem sound {a b : Fp × Fp} (h : Constraints a b) : Contract a b :=
  Prod.ext h.x h.y

/-- Equal cells satisfy the copy constraints. -/
theorem complete {a b : Fp × Fp} (h : Contract a b) : Constraints a b :=
  ⟨congrArg Prod.fst h, congrArg Prod.snd h⟩

/-- The copy constraints hold exactly of equal cells. -/
theorem constraints_iff {a b : Fp × Fp} : Constraints a b ↔ Contract a b := ⟨sound, complete⟩

/-- Points held in equal cells are equal. -/
theorem Contract.point_eq {a b : Fp × Fp} (h : Contract a b) {P Q : Point}
    (ha : a = coords P) (hb : b = coords Q) : P = Q :=
  coords_injective (ha.symm.trans (h.trans hb))

end Halo2.Gadgets.Ecc.ConstrainEqual
