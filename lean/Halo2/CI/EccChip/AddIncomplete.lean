module

public import Halo2.CI.EccChip.Transcription
public import Halo2.Gadgets.Ecc.AddIncomplete

/-!
# Check of `add_incomplete` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). The region
that `EccChip::add_incomplete` produced has the shape `incomplete point addition`.
The theorem proves the instruction's contract from the shape, over the operand
cells `(x_p, y_p)`, `(x_q, y_q)` and the result cells `(x_r, y_r)`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- A region of `add_incomplete` holds the incomplete sum of its operands, unless
they are the same point. -/
theorem add_incomplete_contract {r : Region Fp} (h : Shape.«incomplete point addition» r) :
    AddIncomplete.Contract
      (Cell.«incomplete point addition».«x_p» r, Cell.«incomplete point addition».«y_p» r)
      (Cell.«incomplete point addition».«x_q» r, Cell.«incomplete point addition».«y_q» r)
      (Cell.«incomplete point addition».«x_r» r, Cell.«incomplete point addition».«y_r» r) :=
  AddIncomplete.sound
    ⟨h.«incomplete addition @ 0».«x_r», h.«incomplete addition @ 0».«y_r»⟩

end Halo2.CI.EccChip
