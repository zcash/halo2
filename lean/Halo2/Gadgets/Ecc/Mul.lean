module

public import Halo2.Gadgets.Ecc.Mul.Defs
public import Halo2.Gadgets.Ecc.Mul.Incomplete
public import Halo2.Gadgets.Ecc.Mul.Complete
public import Halo2.Gadgets.Ecc.Mul.Overflow
public import Halo2.Gadgets.Ecc.Mul.Sound.Overflow
public import Halo2.Gadgets.Ecc.Mul.Sound.Bits
public import Halo2.Gadgets.Ecc.Mul.Assignment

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
`Mul/InsecureUnanchored.lean`, which exists only to prove such a circuit unsound,
shows that the gates then hold with the negated base in that group, and a result that
is not `[alpha.val] B` in general.

What the chip does not establish: that the base is a point, that it is not the
identity, or that it has order `q` (preconditions the caller supplies; the first two
come from `witness_point_non_id`); and anything about a scalar-field scalar, since
the scalar is a base-field element and the multiple is by its canonical integer.

`Constraints` has the range check of the overflow check by its contract. `Gates` is
what the gates state: the same, with that range check by its lookups into a table.
With a table of 10-bit words, `Gates` gives `Constraints` (`Gates.constraints`) and
so the contract (`Gates.sound`).

Conversely, for every scalar `alpha` and every base `B` other than the identity with
`[q] B = 𝒪`, the cells that the chip assigns (`assignment`) satisfy `Gates`, with a
table that holds every 10-bit word, and hold `[alpha.val] B` in the result
(`assignment_gates` and `complete`). No scalar is excluded: the incomplete additions
never meet an exceptional case, and the overflow check is satisfied for every
base-field element.

The definitions `BaseCells`, `BaseCells.Hold`, `BaseCells.Anchored`, `Cells`, and
`Cells.base` are in `Mul/Defs.lean`: what is claimed is in this module and that one.
The constraints of the parts of the region are in `Mul/Incomplete.lean`,
`Mul/Complete.lean`, and `Mul/Overflow.lean`. The steps of the proof of `sound` are
in `Mul/Sound/`. The cells that the chip assigns, and the theorems that each part of
the region is satisfied by them, are in `Mul/Assignment.lean`.

A region holds the slope and the inverses of each of its eight complete additions in
cells, which `Gates` states only to exist: `mulAdds_exists` gives them, as the
`MulAdds` of `Mul/Assignment.lean`.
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

/-- What the gates of an instance of `mul` state: the fields of `Constraints`, but
with `overflow` over the lookups of the range check of the overflow check into
`table` (`Overflow.Gates`). -/
structure Gates (table : List Fp) (c : Cells) : Prop where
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
  overflow : Overflow.Gates table c.alpha c.z0 (c.hiZ 125) (c.hiZ 1) c.s c.eta c.zs

/-- With a table of 10-bit words, the constraints over the lookups of the range check
are those over its contract. -/
theorem Gates.constraints {table : List Fp} {c : Cells} (ht : RangeTable 10 table)
    (h : Gates table c) : Constraints c :=
  ⟨h.double, h.z_init, h.hi_x, h.hi, h.lo_x, h.lo_z, h.lo, h.complete_acc, h.complete_z,
    h.complete, h.lsb, h.overflow.constraints ht⟩

/-- `sound` from the gates: with a table of 10-bit words, the gates of an instance of
`mul` establish its contract, over the cells that the instance reads the base from. -/
theorem Gates.sound {table : List Fp} {c : Cells} (ht : RangeTable 10 table)
    (h : Gates table c) : Contract c.alpha c.base c.result :=
  Mul.sound (h.constraints ht)

/-- The cells of an instance whose rows read the bits of `k = α + t_q` satisfy the
constraints, for a base `B` other than the identity that `q` annihilates and a table
that holds every 10-bit word. The number `k` is a variable that `hk` identifies, so
that the cells are compared without unfolding `scalar alpha`. -/
theorem assignmentOf_gates {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp)
    {k : ℕ} (hk : k = scalar alpha) {B : Point} (hB : B ≠ 0) (order : q • B = 0) :
    Gates table (assignmentOf alpha k B) := by
  have hlt : k < 2 ^ 255 := by
    rw [hk]
    exact scalar_lt alpha
  have double : CompleteAdd (coords B) (coords B) (accX B k 0, accY B k 0) := by
    rw [acc_coords, accPoint_zero B hlt]
    exact CompleteAdd.of_points B B
  have z_init : ((runningSum k 0 : ℕ) : Fp) = 0 := by
    rw [runningSum_zero hlt, Nat.cast_zero]
  have hi := Incomplete.complete order hB hlt (j := 0) (m := 125) (by norm_num) (by norm_num)
  simp only [Nat.zero_add] at hi
  have lo := Incomplete.complete order hB hlt (j := 125) (m := 126) (by norm_num) (by norm_num)
  have overflow := Overflow.complete ht alpha
  rw [← hk] at overflow
  exact ⟨double, z_init, rfl, hi, rfl, rfl, lo, rfl, rfl,
    fun i hi => CompleteRound.complete B k (j := 251 + i) (by omega), Lsb.complete B k,
    overflow⟩

/-- The cells that `mul` assigns for a scalar `alpha` and a base `B` other than the
identity that `q` annihilates satisfy the constraints, with a table that holds every
10-bit word. -/
theorem assignment_gates {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp)
    {B : Point} (hB : B ≠ 0) (order : q • B = 0) :
    Gates table (assignment alpha B) :=
  assignmentOf_gates ht alpha rfl hB order

/-- For every scalar `alpha` and every base `B` other than the identity that `q`
annihilates, there are cells that satisfy the constraints of `mul`, with the scalar
`alpha`, the base `B` in every group of base cells, and `[alpha.val] B` in the result:
the cells `assignment alpha B`. The table holds every 10-bit word. -/
theorem complete {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp) {B : Point}
    (hB : B ≠ 0) (order : q • B = 0) :
    ∃ c : Cells, c.alpha = alpha ∧ c.base.Anchored (coords B) ∧
      c.result = coords (alpha.val • B) ∧ Gates table c :=
  ⟨assignment alpha B, assignment_alpha alpha B, assignment_base alpha B,
    assignment_result alpha order, assignment_gates ht alpha hB order⟩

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

/-- The gates of an instance of `mul` give the cells that a region witnesses beside
its complete additions. -/
theorem mulAdds_exists {table : List Fp} {c : Cells} (h : Gates table c) :
    ∃ w : ℕ → AddWitness, MulAdds c w := by
  obtain ⟨w0, h0⟩ := AddWitness.exists_of_completeAdd h.double
  obtain ⟨w1, h1⟩ := AddWitness.exists_of_completeAdd (h.complete 0 (by decide)).add_base
  obtain ⟨w2, h2⟩ := AddWitness.exists_of_completeAdd (h.complete 0 (by decide)).add_acc
  obtain ⟨w3, h3⟩ := AddWitness.exists_of_completeAdd (h.complete 1 (by decide)).add_base
  obtain ⟨w4, h4⟩ := AddWitness.exists_of_completeAdd (h.complete 1 (by decide)).add_acc
  obtain ⟨w5, h5⟩ := AddWitness.exists_of_completeAdd (h.complete 2 (by decide)).add_base
  obtain ⟨w6, h6⟩ := AddWitness.exists_of_completeAdd (h.complete 2 (by decide)).add_acc
  obtain ⟨w7, h7⟩ := AddWitness.exists_of_completeAdd h.lsb.add
  exact ⟨fun j => [w0, w1, w2, w3, w4, w5, w6, w7].getD j ⟨0, 0, 0, 0, 0⟩,
    h0, h1, h2, h3, h4, h5, h6, h7⟩

end Halo2.Gadgets.Ecc.Mul
