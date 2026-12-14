module

public import Halo2.Gadgets.Ecc.Mul.Defs
public import Halo2.Gadgets.Ecc.Mul.Incomplete
public import Halo2.Gadgets.Ecc.Mul.Complete
public import Halo2.Gadgets.Ecc.Mul.Overflow
public import Halo2.Gadgets.Ecc.Mul.Sound.Overflow
public import Halo2.Gadgets.Ecc.Mul.Sound.Bits

/-!
# Variable-base scalar multiplication

The instruction `mul` of `EccChip` (`NonIdentityPoint::mul` in
`halo2_gadgets/src/ecc.rs`, with a scalar `ScalarVar::BaseFieldElem`; region and gates
in `halo2_gadgets/src/ecc/chip/mul.rs` and `mul/{incomplete,complete,overflow}.rs`).
It multiplies a base other than the identity by a base-field element `alpha`, read as
the integer `alpha.val`.

What the chip establishes: when the cells that the region reads the base from hold
a point `B` other than the identity with `[q] B = 𝒪`, the result cells hold
`[alpha.val] B`. The result is the identity exactly when `alpha = 0`, and then the
result cells hold `(0, 0)`.

The region reads the base from seven groups of cells, which `BaseCells` names: both
operands of the addition that doubles the base, the first row of the incomplete
additions (whose gates make every later row agree with it), each of the three
complete rounds, and the last bit. No gate relates one group to another: the
contract requires that every group holds the base, and it is the copy constraints
of the circuit that provide this. `EccChip` with `CircuitVersion::AnchoredBase`
copies the base into all seven groups, which gives `AnchoredContract`, the contract
over the base of the instruction. With `CircuitVersion::InsecureUnanchoredBase`
the cells of the group `incomplete` are not copies of the base, and the contract
then says nothing unless the caller shows by other means that they hold it.

What the chip does not establish: that the base is a point, that it is not the
identity, or that it has order `q` (preconditions the caller supplies; the first two
come from `witness_point_non_id`); and anything about a scalar-field scalar, since
the scalar is a base-field element and the multiple is by its canonical integer.

The definitions `BaseCells`, `BaseCells.Hold`, `BaseCells.Anchored`, `Cells`, and
`Cells.base` are in `Mul/Defs.lean`: what is claimed is in this module and that one.
The constraints of the parts of the region are in `Mul/Incomplete.lean`,
`Mul/Complete.lean`, and `Mul/Overflow.lean`. The steps of the proof of `sound` are
in `Mul/Sound/`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- What `mul` provides, over the scalar cell `alpha`, the cells `base` that the region
reads the base from, and the cells `result`: when every group of base cells holds a
point `B` other than the identity that `q` annihilates, the result holds
`[alpha.val] B`. -/
def Contract (alpha : Fp) (base : BaseCells) (result : Fp × Fp) : Prop :=
  ∀ B : Point, B ≠ 0 → q • B = 0 → base.Hold B → result = coords (alpha.val • B)

/-- What `mul` provides when the circuit copies the base of the instruction into every
group of base cells, as `EccChip` does with `CircuitVersion::AnchoredBase`: over the
scalar cell `alpha`, the base cells `base` of the instruction, and the cells `result`,
when the base holds a point `B` other than the identity that `q` annihilates, the
result holds `[alpha.val] B`. -/
def AnchoredContract (alpha : Fp) (base result : Fp × Fp) : Prop :=
  ∀ B : Point, B ≠ 0 → q • B = 0 → base = coords B → result = coords (alpha.val • B)

/-- The constraints of an instance of `mul`, in the order of `Config::assign` in
`halo2_gadgets/src/ecc/chip/mul.rs`: the doubling of the base, the constant that
starts the running sum, the two runs of incomplete additions, the three complete
rounds, the last bit, and the overflow check. The fields `hi_x`, `lo_x`, `lo_z`,
`complete_acc`, and `complete_z` are copy constraints within the region; `hi`, `lo`,
`complete`, `lsb`, and `overflow` are the constraints of the parts. No field relates
the base cells of one part to those of another. -/
structure Constraints (c : Cells) : Prop where
  double : CompleteAdd c.doubleP c.doubleQ c.acc0
  z_init : c.hiZ 0 = 0
  hi_x : c.hiX 0 = c.acc0.1
  hi : Incomplete.Constraints 125 c.xP c.yP c.hiX c.hiL1 c.hiL2 c.hiZ c.acc0.2 c.hiY
  lo_x : c.loX 0 = c.hiX 125
  lo_z : c.loZ 0 = c.hiZ 125
  lo : Incomplete.Constraints 126 c.xP c.yP c.loX c.loL1 c.loL2 c.loZ c.hiY c.loY
  complete_acc : c.cAcc 0 = (c.loX 126, c.loY)
  complete_z : c.cZ 0 = c.loZ 126
  complete : ∀ i < 3, CompleteRound.Constraints (c.cBase i) (c.cYP i) (c.cAcc i) (c.cZ i)
    (c.cSum i) (c.cAcc (i + 1)) (c.cZ (i + 1))
  lsb : Lsb.Constraints c.lsbBase c.lsbL (c.cAcc 3) (c.cZ 3) c.result c.z0
  overflow : Overflow.Constraints c.alpha c.z0 (c.hiZ 125) (c.hiZ 1) c.s c.eta c.zs

/-- The constraints of an instance of `mul` establish its contract, over the cells
that the instance reads the base from. -/
theorem sound {c : Cells} (h : Constraints c) : Contract c.alpha c.base c.result := by
  intro B hB order hb
  obtain ⟨N, hN, hz0, hk, hz130, hres⟩ :=
    bits hB order hb h.double h.z_init h.hi_x h.hi h.lo_x h.lo_z h.lo
      h.complete_acc h.complete_z h.complete h.lsb
  rw [hres, Overflow.sound h.overflow hN hz0 hz130 hk, nsmul_add_tq order]

/-- The contract of a region whose base cells are all copies of the base of the
instruction is the contract over that base. -/
theorem Contract.anchored {alpha : Fp} {cells : BaseCells} {base result : Fp × Fp}
    (h : Contract alpha cells result) (a : cells.Anchored base) :
    AnchoredContract alpha base result :=
  fun B hB order hb => h B hB order
    ⟨a.doubleP.trans hb, a.doubleQ.trans hb, a.incomplete.trans hb, a.complete1.trans hb,
      a.complete2.trans hb, a.complete3.trans hb, a.lsb.trans hb⟩

/-- The constraints of an instance of `mul` whose base cells are all copies of the
base of the instruction establish the contract over that base. -/
theorem sound_anchored {c : Cells} (h : Constraints c) {base : Fp × Fp}
    (a : c.base.Anchored base) : AnchoredContract c.alpha base c.result :=
  (sound h).anchored a

end Halo2.Gadgets.Ecc.Mul
