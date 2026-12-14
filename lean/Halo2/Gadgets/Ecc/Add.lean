module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound

/-!
# Complete addition

The instruction `add` of `EccChip` (`halo2_gadgets/src/ecc/chip.rs`, region and
gate in `halo2_gadgets/src/ecc/chip/add.rs`). It copies the two operands into one
row, witnesses the slope `λ` and the inverses `α`, `β`, `γ`, and `δ` beside them,
and assigns the sum to the next row, under the gate `complete addition`.

What the chip establishes: when the operand cells hold points, the result cells
hold their sum in the group, in every case of the group law (either operand the
identity, equal operands, opposite operands, and the generic case). The chip does
not itself establish that the operands are points: that is the precondition the
caller supplies, from `witness_point` or from an earlier operation.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Add
open Halo2.Gadgets.Pasta

/-- What `add` provides, over the operands `p`, `q` and the result `r` (each a
pair of cells): when the operands hold points, the result holds their sum. -/
def Contract (p q r : Fp × Fp) : Prop :=
  ∀ P Q : Point, p = coords P → q = coords Q → r = coords (P + Q)

/-- The gate `complete addition`, over the operands, the result, and the
witnessed slope and inverses. -/
structure Constraints (p q r : Fp × Fp) (lam alpha beta gamma delta : Fp) : Prop where
  c1 : (q.1 - p.1) * ((q.1 - p.1) * lam - (q.2 - p.2)) = 0
  c2 : (1 - (q.1 - p.1) * alpha) * (2 * p.2 * lam - 3 * (p.1 * p.1)) = 0
  c3a : p.1 * q.1 * (q.1 - p.1) * (lam * lam - p.1 - q.1 - r.1) = 0
  c3b : p.1 * q.1 * (q.1 - p.1) * (lam * (p.1 - r.1) - p.2 - r.2) = 0
  c3c : p.1 * q.1 * (q.2 + p.2) * (lam * lam - p.1 - q.1 - r.1) = 0
  c3d : p.1 * q.1 * (q.2 + p.2) * (lam * (p.1 - r.1) - p.2 - r.2) = 0
  c4a : (1 - p.1 * beta) * (r.1 - q.1) = 0
  c4b : (1 - p.1 * beta) * (r.2 - q.2) = 0
  c5a : (1 - q.1 * gamma) * (r.1 - p.1) = 0
  c5b : (1 - q.1 * gamma) * (r.2 - p.2) = 0
  c6a : (1 - (q.1 - p.1) * alpha - (q.2 + p.2) * delta) * r.1 = 0
  c6b : (1 - (q.1 - p.1) * alpha - (q.2 + p.2) * delta) * r.2 = 0

/-- The gate `complete addition` establishes the contract of `add`. -/
theorem sound {p q r : Fp × Fp} {lam alpha beta gamma delta : Fp}
    (h : Constraints p q r lam alpha beta gamma delta) : Contract p q r :=
  fun _ _ hp hq =>
    completeAdd_sound h.c1 h.c2 h.c3a h.c3b h.c3c h.c3d h.c4a h.c4b h.c5a h.c5b h.c6a h.c6b
      (x_r := r.1) (y_r := r.2) hp hq

end Halo2.Gadgets.Ecc.Add
