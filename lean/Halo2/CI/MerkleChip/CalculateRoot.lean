module

public import Halo2.CI.MerkleChip.Levels

/-!
# Check of `calculate_root` against the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`: one call of `MerklePath::calculate_root`
for a path of depth 32, over two Merkle chips. The transcription states the call as
the component `sinsemilla.merkle.calculate_root`, the child `calculate root` of the
circuit.

- `calculate_root_contract` proves the contract of the call from the `Constraints`
  of the component alone: every level's conditional swap and `hash_layer`, and the
  equalities that copy each level's output into the next. Its roles are the cell
  that the first swap copies the leaf to, the cell of the root (the output of the
  last hash), and the cells that each level's swap witnesses: the sibling and the
  position bit.
- `calculate_root_circuit` is the same of the circuit, from `Circuit c instances`
  alone, over the cell that the circuit loads the leaf into.

The levels are those of `Levels.lean`, which `scripts/ci/merkle_gen.py` generates,
and `CalculateRoot.Level.path` of `Halo2.Gadgets.Sinsemilla.Merkle` joins them.

The hypotheses are closed statements about constants: `GeneratorTable S table` says
that the fixture's lookup table holds the generators `S(j)`, and `IsQ Q` says that
the coordinates that the `hash_to_point` shapes fix are those of `Q`.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- The cells that hold the siblings: the `witness b` cell of each `swap` region,
from the leaf up. -/
def siblings (n : Component.«sinsemilla.merkle.calculate_root».Cells Fp) : List Fp :=
  (levels n).map (·.sibling)

/-- The cells that hold the bits of the position: the `swap` cell of each `swap`
region, from the leaf up. -/
def posBits (n : Component.«sinsemilla.merkle.calculate_root».Cells Fp) : List Fp :=
  (levels n).map (·.bit)

/-- The path has 32 levels. -/
theorem siblings_length (n : Component.«sinsemilla.merkle.calculate_root».Cells Fp) :
    (siblings n).length = 32 :=
  rfl

/-- The sibling of the first level is the `witness b` cell of the first swap. -/
theorem siblings_head (n : Component.«sinsemilla.merkle.calculate_root».Cells Fp) :
    (siblings n)[0]? = some (Cell.«swap».«witness b» n.«node position #0») :=
  rfl

/-- The position bit of the last level is the `swap` cell of the last swap, which is
on the second chip. -/
theorem posBits_last (n : Component.«sinsemilla.merkle.calculate_root».Cells Fp) :
    (posBits n)[31]? = some (Cell.«swap #1».«swap» n.«node position #31») :=
  rfl

/-- The call of `calculate_root`: the output of the last hash is the root of a
Merkle path of depth 32 from the node that the first swap starts from, with the
siblings and the position that the swap regions witness. -/
theorem calculate_root_contract {n : Component.«sinsemilla.merkle.calculate_root».Cells Fp}
    (h : Component.«sinsemilla.merkle.calculate_root».Constraints n)
    {S : ℕ → Point} {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    Merkle.CalculateRoot.Contract S Q (siblings n) (posBits n)
      (Cell.«swap».«copy a» n.«node position #0»)
      (Cell.«hash_to_point #1».«x_a #51» n.«MerkleCRH(31, left, right)».«hash at l = 31») :=
  Merkle.CalculateRoot.Level.path (Ls := levels n) (Nat.succ_pos 31) rfl (level h tbl hQ)
    (level_next h)

/-- The whole path of the fixture: the output of the last hash is the root of a
Merkle path of depth 32 from the leaf that the circuit loads, with the siblings and
the position that the swap regions witness. -/
theorem calculate_root_circuit {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) {S : ℕ → Point} {Q : Point}
    (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    Merkle.CalculateRoot.Contract S Q (siblings c.«calculate root»)
      (posBits c.«calculate root») (Cell.«load private».«load private» c.«namespace»)
      (Cell.«hash_to_point #1».«x_a #51»
        c.«calculate root».«MerkleCRH(31, left, right)».«hash at l = 31») :=
  h.«calculate root / node position #0 / copy a» ▸
    calculate_root_contract h.«calculate root» tbl hQ

end Halo2.CI.MerkleChip
