module

public import Halo2.CI.MerkleChip.Transcription
public import Halo2.Gadgets.Utilities.CondSwap

/-!
# Check of `swap` against the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`, which has two Merkle chips over
disjoint columns. Each level of each path calls `CondSwapChip::swap`
(`halo2_gadgets/src/utilities/cond_swap.rs`), which produced the regions of shape
`swap` (first chip, advice columns 5 to 9) and `swap #1` (second chip, advice
columns 0 to 4). The theorems prove the instruction's contract from each shape,
over the cells that the instruction copies in, witnesses, and returns, and so of
every region that has the shape: `swap_contract_level_0` applies the first to the
region of the first level of the path.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- A `swap` region of the first chip returns its pair in the order its flag, a
bit, selects. -/
theorem swap_contract {r : Region Fp} (h : Shape.«swap» r) :
    CondSwap.Swap.Contract (Cell.«swap».«copy a» r) (Cell.«swap».«witness b» r)
      (Cell.«swap».«swap» r) (Cell.«swap».«a_swapped» r) (Cell.«swap».«b_swapped» r) :=
  let g := h.«a' = b ⋅ swap + a ⋅ (1-swap) @ 0»
  CondSwap.Swap.sound ⟨g.«a check», g.«b check», g.«swap is bool»⟩

/-- A `swap` region of the second chip returns its pair in the order its flag, a
bit, selects. -/
theorem swap_contract' {r : Region Fp} (h : Shape.«swap #1» r) :
    CondSwap.Swap.Contract (Cell.«swap #1».«copy a» r) (Cell.«swap #1».«witness b» r)
      (Cell.«swap #1».«swap» r) (Cell.«swap #1».«a_swapped» r)
      (Cell.«swap #1».«b_swapped» r) :=
  let g := h.«a' = b ⋅ swap + a ⋅ (1-swap) #1 @ 0»
  CondSwap.Swap.sound ⟨g.«a check», g.«b check», g.«swap is bool»⟩

/-- In the circuit, the `swap` of the first level of the path satisfies its
contract. -/
theorem swap_contract_level_0 {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    CondSwap.Swap.Contract (Cell.«swap».«copy a» c.«calculate root».«node position #0»)
      (Cell.«swap».«witness b» c.«calculate root».«node position #0»)
      (Cell.«swap».«swap» c.«calculate root».«node position #0»)
      (Cell.«swap».«a_swapped» c.«calculate root».«node position #0»)
      (Cell.«swap».«b_swapped» c.«calculate root».«node position #0») :=
  swap_contract h.«calculate root».«node position #0»

end Halo2.CI.MerkleChip
