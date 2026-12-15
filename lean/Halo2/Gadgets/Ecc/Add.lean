module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound
public import Halo2.Gadgets.Ecc.Assignment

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

Conversely, the cells of any two points and of their sum satisfy the gate
(`complete`), with the slope and the inverses that the chip assigns, which are
`lambda`, `alpha`, `beta`, `gamma`, and `delta` of `Ecc/Assignment.lean`
(`assignment_constraints`).

`AddWitness` is the slope and the inverses as one value, and `AddWitness.Holds` the
gate over it, for a proof that lays out several additions in one region: the
instructions that use the gate state it with some slope and inverses, and
`AddWitness.exists_of_completeAdd` and `Mul.mulAdds_exists` of the variable-base
multiplication, and `AddWitness.holds_of_completeAdd` of the fixed-base
multiplications, give the cells that hold them.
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

/-- The cells of any two points and of their sum satisfy the gate `complete addition`,
with the slope and the inverses that `add` assigns. There is no exceptional case. -/
theorem assignment_constraints (P Q : Point) :
    Constraints (coords P) (coords Q) (coords (P + Q)) (lambda (coords P) (coords Q))
      (alpha (coords P) (coords Q)) (beta (coords P)) (gamma (coords Q))
      (delta (coords P) (coords Q)) :=
  let ⟨c1, c2, c3a, c3b, c3c, c3d, c4a, c4b, c5a, c5b, c6a, c6b⟩ :=
    completeAdd_complete (P := P) (Q := Q) rfl rfl rfl
  ⟨c1, c2, c3a, c3b, c3c, c3d, c4a, c4b, c5a, c5b, c6a, c6b⟩

/-- The cells of any two points and of their sum satisfy the gate `complete addition`,
with some slope and inverses: those of `assignment_constraints`. -/
theorem complete (P Q : Point) :
    ∃ lam alpha beta gamma delta : Fp,
      Constraints (coords P) (coords Q) (coords (P + Q)) lam alpha beta gamma delta :=
  ⟨_, _, _, _, _, assignment_constraints P Q⟩

end Halo2.Gadgets.Ecc.Add

namespace Halo2.Gadgets.Ecc
open Halo2.Gadgets.Pasta

/-! ## The witnessed cells as one value -/

/-- The slope and the inverses that a region of `add` witnesses beside its operands. -/
structure AddWitness where
  lam : Fp
  alpha : Fp
  beta : Fp
  gamma : Fp
  delta : Fp

/-- The gate `complete addition` holds of the operands `p`, `q` and the result `r` with
the witnessed cells `w`. -/
def AddWitness.Holds (w : AddWitness) (p q r : Fp × Fp) : Prop :=
  Add.Constraints p q r w.lam w.alpha w.beta w.gamma w.delta

/-- The slope and the inverses that `add` assigns for two points. -/
noncomputable def AddWitness.ofPoints (P Q : Point) : AddWitness where
  lam := Add.lambda (coords P) (coords Q)
  alpha := Add.alpha (coords P) (coords Q)
  beta := Add.beta (coords P)
  gamma := Add.gamma (coords Q)
  delta := Add.delta (coords P) (coords Q)

/-- The cells of any two points and of their sum satisfy the gate, with the cells that
`add` assigns. -/
theorem AddWitness.ofPoints_holds (P Q : Point) :
    (AddWitness.ofPoints P Q).Holds (coords P) (coords Q) (coords (P + Q)) :=
  Add.assignment_constraints P Q

end Halo2.Gadgets.Ecc
