module

public import Halo2.CI.MerkleChip.Transcription
public import Halo2.Gadgets.Sinsemilla.Merkle

/-!
# The cells of a level of the Merkle path of the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`: one call of `MerklePath::calculate_root`,
which at each level calls `CondSwapChip::swap` and then `MerkleChip::hash_layer`.

`Halo2.Gadgets.Sinsemilla.Merkle` states a path as a list of its levels:
`CalculateRoot.LevelCells` is the cells of one level that the contract of
`calculate_root` names, `CalculateRoot.Level` is what one level establishes, and
`CalculateRoot.Level.path` proves the contract from a `Level` at every level. Here,
`Chip1.levelCells` and `Chip2.levelCells` are the cells of a level on each chip of the
fixture, from its `swap` region and its `hash_to_point` region.

`Levels.lean`, which `scripts/ci/merkle_gen.py` generates, lists the levels of the
fixture and proves `Level` of each, and `CalculateRoot.lean` applies `Level.path`.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.Merkle.CalculateRoot (LevelCells)

/-- The cells of a level on the first chip, from its `swap` region and its
`hash_to_point` region. -/
def Chip1.levelCells (swap hash : Region Fp) : LevelCells where
  node := Cell.«swap».«copy a» swap
  sibling := Cell.«swap».«witness b» swap
  bit := Cell.«swap».«swap» swap
  left := Cell.«swap».«a_swapped» swap
  right := Cell.«swap».«b_swapped» swap
  out := Cell.«hash_to_point».«x_a #51» hash

/-- The cells of a level on the second chip, from its `swap` region and its
`hash_to_point` region. -/
def Chip2.levelCells (swap hash : Region Fp) : LevelCells where
  node := Cell.«swap #1».«copy a» swap
  sibling := Cell.«swap #1».«witness b» swap
  bit := Cell.«swap #1».«swap» swap
  left := Cell.«swap #1».«a_swapped» swap
  right := Cell.«swap #1».«b_swapped» swap
  out := Cell.«hash_to_point #1».«x_a #51» hash

end Halo2.CI.MerkleChip
