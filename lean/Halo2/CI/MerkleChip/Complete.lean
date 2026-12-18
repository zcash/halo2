module

public import Halo2.CI.MerkleChip.CalculateRoot
public import Halo2.CI.MerkleChip.LevelRegions
import Mathlib.Data.List.GetD

/-!
# The `MerkleChip` fixture is satisfiable

The converse of `Halo2/CI/MerkleChip/CalculateRoot.lean`: for every leaf, every path
of 32 siblings, and every position there are cells that satisfy the whole circuit, in
which the circuit loads the leaf, the `swap` regions witness the siblings and the bits
of the position, and the output of the last hash is the root, provided that the
Sinsemilla hash of every level is a point.

The test circuit of `halo2_gadgets/src/sinsemilla/merkle.rs` witnesses the leaf, the
position, and the siblings, and constrains nothing else among them: it has no instance
cells and declares no values. Its honest inputs are therefore any leaf, any siblings,
and any position, with the nodes of the path that they determine.

- `CalculateRoot.complete_of_pos` of `Halo2.Gadgets.Sinsemilla.Merkle` gives, for such
  a path, the pair that each level hashes and the cells that its `hash_layer`
  witnesses, which satisfy `CalculateRoot.Gates`.
- `pathCells` of `LevelRegions.lean`, which `scripts/ci/merkle_gen.py` generates, is
  the cells of the component `sinsemilla.merkle.calculate_root` from them, and
  `pathCells_constraints` proves its `Constraints`. The regions are those of
  `Regions.lean` and `HashToPointRegion.lean`.
- `circuitCells` adds the region that loads the leaf, and `Circuit.of_gates` proves
  the circuit of them, with the lookup arguments on the rows where no selector is
  enabled.
- `Circuit.complete` is the statement over a path whose levels are
  `MerkleLevelDefined`, and `Circuit.complete_of_crh` over one whose levels are
  `MerkleCRH` of the canonical encodings, as the test computes the root.

The hypotheses are closed statements about constants, as in the checks:
`FullGeneratorTable S table` says that the fixture's lookup table holds every
generator `S(j)`, and `IsQ Q` says that the coordinates that the `hash_to_point`
shapes fix are those of `Q`. That the hash of a level is `⊥` is the one exceptional
case.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Utilities

/-- The cells of the circuit: the region that loads the leaf `node 0` into the column
of the first chip that the first swap copies it from, and the path of `pathCells`. -/
def circuitCells (node sibling bit left right : ℕ → Fp)
    (cells : ℕ → Merkle.HashLayer.Cells) : Circuit.Cells Fp where
  «namespace» := Region.ofColumns (List.replicate 5 Column.zero ++ [Column.cells [node 0]]) []
  «calculate root» := pathCells node sibling bit left right cells

/-- The `swap` regions of `circuitCells` witness the siblings. -/
theorem siblings_circuitCells (node sibling bit left right : ℕ → Fp)
    (cells : ℕ → Merkle.HashLayer.Cells) :
    siblings (circuitCells node sibling bit left right cells).«calculate root» =
      (List.range 32).map sibling :=
  rfl

/-- The `swap` regions of `circuitCells` witness the position bits. -/
theorem posBits_circuitCells (node sibling bit left right : ℕ → Fp)
    (cells : ℕ → Merkle.HashLayer.Cells) :
    posBits (circuitCells node sibling bit left right cells).«calculate root» =
      (List.range 32).map bit :=
  rfl

/-- Cells that satisfy, at every level, the gate of the conditional swap and the gates
of `hash_layer` from the swapped pair to the next node satisfy the circuit. Each
lookup argument holds of the rows where none of its selectors is enabled. -/
theorem Circuit.of_gates {node sibling bit left right : ℕ → Fp}
    {cells : ℕ → Merkle.HashLayer.Cells}
    (hswap : ∀ i < 32,
      CondSwap.Swap.Constraints (node i) (sibling i) (bit i) (left i) (right i))
    (hhash : ∀ i < 32,
      Merkle.HashLayer.Gates table xQ yQ i (left i) (right i) (node (i + 1)) (cells i))
    (instances : ℕ → ℕ → Fp) :
    Circuit (circuitCells node sibling bit left right cells) instances where
  «namespace» := ⟨⟩
  «calculate root» := pathCells_constraints hswap hhash
  «calculate root / node position #0 / copy a» := rfl
  «lookup0 disabled» := Lookup.lookup0.disabled_holds
  «lookup1 disabled» := Lookup.lookup1.disabled_holds
  «lookup2 disabled» := Lookup.lookup2.disabled_holds

/-- The fixture is satisfiable for every leaf, every path of 32 siblings, and every
position whose levels all have hashes that are points: there are cells of the circuit
that satisfy it, in which the circuit loads the leaf `node 0`, the `swap` regions
witness the siblings `path` and the bits of `pos`, from the leaf up, and the output of
the last hash is the root `node 32`.

The nodes `node` of the path are given: level `i` hashes `node i` and the sibling
`path[i]` in the order that bit `i` of `pos` gives, and is a `MerkleLevelDefined` from
that pair to `node (i + 1)`. That hypothesis gives 255-bit encodings of the pair, which
need not be the canonical ones, and says that the hash of the level is not `⊥`: the one
exceptional case. The circuit constrains no relation among the leaf, the siblings, and
the position, and has no instance cells. -/
theorem Circuit.complete {S : ℕ → Point} {Q : Point}
    (tbl : HashToPoint.FullGeneratorTable S table) (hQ : IsQ Q)
    {path : List Fp} (hlen : path.length = 32) (pos : ℕ) {node : ℕ → Fp}
    (hdef : ∀ (i : ℕ) (h : i < path.length),
      Merkle.MerkleLevelDefined S Q i
        (if pos.testBit i then path[i] else node i)
        (if pos.testBit i then node i else path[i])
        (node (i + 1)))
    (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧
      Cell.«load private».«load private» c.«namespace» = node 0 ∧
      siblings c.«calculate root» = path ∧
      posBits c.«calculate root» =
        (List.range 32).map (fun i => if pos.testBit i then (1 : Fp) else 0) ∧
      Cell.«hash_to_point #1».«x_a #51»
        c.«calculate root».«MerkleCRH(31, left, right)».«hash at l = 31» = node 32 := by
  obtain ⟨left, right, cells, g⟩ :=
    Merkle.CalculateRoot.complete_of_pos (T := table) tbl (by rw [hlen]; decide) hdef
  rw [hQ] at g
  refine ⟨circuitCells node (fun i => path.getD i 0)
      (fun i => if pos.testBit i then 1 else 0) left right cells,
    Circuit.of_gates (fun i hi => ?_) (fun i hi => g.hash i (hlen ▸ hi)) instances, rfl,
    Merkle.map_range_getD hlen, rfl, ((g.hash 31 (hlen ▸ by decide)).out).symm⟩
  have h : i < path.length := hlen ▸ hi
  have e := g.swap i h (by rw [List.length_map, List.length_range]; exact h)
  rw [List.getElem_map, List.getElem_range, ← List.getD_eq_getElem _ 0 h] at e
  exact e

/-- `Circuit.complete` for a path whose levels are `MerkleCRH` of the specification,
of the canonical encodings of each pair, as the test circuit computes the root: level
`i` hashes `node i` and the sibling `path[i]` in the order that bit `i` of `pos` gives,
and `MerkleCRH` of that pair is `node (i + 1)`, and not `⊥`. -/
theorem Circuit.complete_of_crh {S : ℕ → Point} {Q : Point}
    (tbl : HashToPoint.FullGeneratorTable S table) (hQ : IsQ Q)
    {path : List Fp} (hlen : path.length = 32) (pos : ℕ) {node : ℕ → Fp}
    (hcrh : ∀ (i : ℕ) (h : i < path.length),
      Merkle.crh S Q i
        (if pos.testBit i then path[i] else node i)
        (if pos.testBit i then node i else path[i]) = some (node (i + 1)))
    (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧
      Cell.«load private».«load private» c.«namespace» = node 0 ∧
      siblings c.«calculate root» = path ∧
      posBits c.«calculate root» =
        (List.range 32).map (fun i => if pos.testBit i then (1 : Fp) else 0) ∧
      Cell.«hash_to_point #1».«x_a #51»
        c.«calculate root».«MerkleCRH(31, left, right)».«hash at l = 31» = node 32 :=
  Circuit.complete tbl hQ hlen pos (fun i h => .of_crh (hcrh i h)) instances

end Halo2.CI.MerkleChip
