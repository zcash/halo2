module

public import Halo2.CI.EccChip.Transcription
public import Halo2.Gadgets.Ecc.Add

/-!
# Check of `add` against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). Every region
that `EccChip::add` produced has the shape `complete point addition`. The theorem
proves the instruction's contract from the shape, over the operand cells
`(x_p, y_p)`, `(x_q, y_q)` and the result cells `(x_r, y_r)`.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- A region of `add` holds the sum of its operands. -/
theorem add_contract {r : Region Fp} (h : Shape.«complete point addition» r) :
    Add.Contract
      (Cell.«complete point addition».«x_p» r, Cell.«complete point addition».«y_p» r)
      (Cell.«complete point addition».«x_q» r, Cell.«complete point addition».«y_q» r)
      (Cell.«complete point addition».«x_r» r, Cell.«complete point addition».«y_r» r) :=
  have g := h.«complete addition @ 0»
  Add.sound (lam := Cell.«complete point addition».«λ» r)
    (alpha := Cell.«complete point addition».«α» r)
    (beta := Cell.«complete point addition».«β» r)
    (gamma := Cell.«complete point addition».«γ» r)
    (delta := Cell.«complete point addition».«δ» r)
    ⟨g.«1», g.«2», g.«3a», g.«3b», g.«3c», g.«3d», g.«4a», g.«4b», g.«5a», g.«5b», g.«6a»,
      g.«6b»⟩

end Halo2.CI.EccChip
