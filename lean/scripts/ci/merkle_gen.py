#!/usr/bin/env python3
"""Generate the modules that read, and that build, the levels of the `MerkleChip`
fixture's path by name.

Usage (from any directory; `regenerate.py` runs it):

    python3 lean/scripts/ci/merkle_gen.py [--check]

It reads `Halo2/CI/MerkleChip/Transcription.lean` and writes
`Halo2/CI/MerkleChip/Levels.lean`: for each variant of the component
`sinsemilla.merkle.hash_layer`, which is one level of the path, `layer_<k>`, the contract
of `hash_layer` from the variant's `Constraints`; then `levels`, the cells of every
level, `level`, the contracts of the swap and the `hash_layer` of each, and `level_next`,
the equality that copies each level's output to the next.

It also writes `Halo2/CI/MerkleChip/LevelRegions.lean`, the converse: for each variant,
`layerCells_<k>`, the cells of the level's `hash_layer` from the cells that the
instruction witnesses, and `layerCells_<k>_constraints`, the variant's `Constraints` of
them from the gates of the instruction; then `pathCells` and `pathCells_constraints`,
the same of the component of the path.

What is generated is only what Lean cannot state once: a transcription gives each level
of the path a component of its own type. Every lemma that the generated proofs apply is
written elsewhere: in the library, in the hand-written `CondSwap.lean`, `HashLayer.lean`,
`Path.lean`, and `Regions.lean`, and in `HashToPointRows.lean` and
`HashToPointRegion.lean`, which `sinsemilla_gen.py` generates for the `hash_to_point`
shapes of the two chips, in the namespaces `Chip1` and `Chip2`.

The script takes every name from the fixture, and finds each thing by what it is:

- The path: the one child of the circuit whose component is
  `sinsemilla.merkle.calculate_root`. Its children alternate between a region whose shape
  is named `swap` and a namespace whose component is `sinsemilla.merkle.hash_layer`, and
  each such pair is a level.
- The chips: the `hash_to_point` shapes of the fixture, as `sinsemilla_gen.py` reads
  them, with the columns of each. The chip of a level is that of its `hash_to_point`
  region, and every chip must have a level.
- The cells of a shape: by their column and offset, from the columns of the chip.
- The fields of a shape or of a `Constraints`: a gate by its offset, an equality by the
  cell that it is for.

It fails with a message if it does not find what it expects. Whether what it found states
what the hand-written lemmas need is for Lean to check.

With `--check`, nothing is written: the exit code is 1 if the committed file is not what
the fixture renders to.
"""
import sys

sys.dont_write_bytecode = True  # Leave no `__pycache__` next to the scripts.

import common  # noqa: E402
import sinsemilla_gen  # noqa: E402
from common import base_name, cell_at, expect  # noqa: E402

FIXTURE = "MerkleChip"
OUT = common.CI / FIXTURE

CALCULATE_ROOT = "sinsemilla.merkle.calculate_root"
HASH_LAYER = "sinsemilla.merkle.hash_layer"

# For the chip of each tag of `sinsemilla_gen.MODULES`: the lemma of `HashLayer.lean` for
# its gate `Decomposition check`, and the suffix of `swap_contract` of `CondSwap.lean`,
# and of `swapRegion` of `Regions.lean`, for its `swap` shape.
CHIPS = {
    "Chip1": dict(decomposition="chip1", suffix=""),
    "Chip2": dict(decomposition="chip2", suffix="'"),
}


def read_layer(lines, k, definition, chips):
    """One level's `hash_layer`: the names that `layer_<k>` reads, and its chip."""
    fields = common.structure_fields(lines, "%s.Constraints" % definition)
    kids = common.children(fields)

    def region(base):
        found = [(name, shape) for name, kind, shape in kids
                 if kind == "region" and base_name(shape) == base]
        expect(len(found) == 1, "`%s` does not have one region of a shape named `%s`"
               % (definition, base))
        return found[0]

    hash_field, hash_shape = region("hash_to_point")
    dec_field, dec_shape = region("Check piece decomposition")
    tag = [tag for tag, chip in chips.items() if chip["shape"] == hash_shape]
    expect(len(tag) == 1, "the shape `%s` of level %d is not one that `sinsemilla_gen.py` "
           "reads" % (hash_shape, k))
    chip = chips[tag[0]]

    # The decomposition region: its gate, the level it fixes, and its inputs.
    dec_fields = common.shape_fields(lines, dec_shape)
    l_cell = cell_at(lines, dec_shape, "advice", chip["L2"], 1)
    value = [type_.rpartition(" = ")[2] for field, type_ in dec_fields if field == l_cell]
    expect(value == [str(k)], "the shape `%s` of level %d does not fix `l` to %d"
           % (dec_shape, k, k))

    # The equalities, by the cell that each is for.
    eqs = common.equalities(fields)

    def eq_for(field, shape, kind, column, offset):
        cell = cell_at(lines, shape, kind, column, offset)
        found = [(eq, earlier) for eq, later, earlier in eqs
                 if later == (shape, cell, [field]) and earlier]
        expect(len(found) == 1, "`%s` does not have one equality for the cell `%s` of `%s`"
               % (definition, cell, field))
        return found[0]

    expect([n for _, n in chip["pieces"]] == [25, 2, 25],
           "the shape `%s` does not hash pieces of 25, 2, and 25 words" % hash_shape)
    j = [eq_for(hash_field, hash_shape, "advice", chip["Z"], s) for s, _ in chip["pieces"]]
    copies = [eq_for(dec_field, dec_shape, "advice", chip[c], 0) for c in ("XA", "XP", "Z")]
    sums = [eq_for(dec_field, dec_shape, "advice", chip[c], 1) for c in ("XA", "XP")]
    checks = [eq_for(dec_field, dec_shape, "advice", chip[c], 1) for c in ("Z", "L1")]
    for (_, piece), (_, copy) in zip(j, copies):
        expect(piece == copy, "`%s` does not copy the same pieces into its hash and its "
               "decomposition" % definition)
    for _, (shape, _, path) in checks:
        expect(base_name(shape) == "Range check 5 bits" and len(path) == 1,
               "`%s` does not range-check `b_1` and `b_2` in regions of its own" % definition)
    return dict(
        k=k, definition=definition, tag=tag[0], **CHIPS[tag[0]],
        hash=hash_field, hash_shape=hash_shape, out=chip["out_x"],
        dec=dec_field, dec_shape=dec_shape, l=l_cell,
        gate=common.applied_at(dec_fields, dec_shape, "Decomposition check", 0),
        left=cell_at(lines, dec_shape, "advice", chip["L1"], 0),
        right=cell_at(lines, dec_shape, "advice", chip["L2"], 0),
        b1=checks[0][1][2][0], b2=checks[1][1][2][0],
        pieces=[piece[2][0] for _, piece in j],
        eqs=[eq for eq, _ in j + copies + sums + checks])


def read_path(lines):
    """The component of the path, and its levels."""
    chips = sinsemilla_gen.read_fixture(FIXTURE)
    expect(set(chips) == set(CHIPS), "`sinsemilla_gen.py` does not read the chips %s of the "
           "fixture" % ", ".join("`%s`" % tag for tag in CHIPS))
    root = [definition
            for _, kind, definition in common.children(common.structure_fields(lines, "Circuit"))
            if kind == "namespace" and common.component(definition) == CALCULATE_ROOT]
    expect(len(root) == 1, "expected one child of the circuit of the component `%s`, found %d"
           % (CALCULATE_ROOT, len(root)))
    fields = common.structure_fields(lines, "%s.Constraints" % root[0])
    kids = common.children(fields)
    eqs = common.equalities(fields)
    expect(kids and len(kids) % 2 == 0, "`%s` is not a list of pairs of children" % root[0])
    levels = []
    for k in range(len(kids) // 2):
        (swap, kind, swap_shape), (layer, kind2, definition) = kids[2 * k], kids[2 * k + 1]
        expect(kind == "region" and base_name(swap_shape) == "swap" and kind2 == "namespace"
               and common.component(definition) == HASH_LAYER,
               "level %d of `%s` is not a `swap` region and then a `%s`" % (k, root[0], HASH_LAYER))
        lv = read_layer(lines, k, definition, chips)
        lv.update(swap=swap, swap_shape=swap_shape, layer=layer)
        # The swapped pair is copied to the inputs of the layer.
        for side, out in (("left", "a_swapped"), ("right", "b_swapped")):
            found = [eq for eq, later, earlier in eqs
                     if later == (lv["dec_shape"], lv[side], [layer, lv["dec"]])
                     and earlier == (swap_shape, out, [swap])]
            expect(len(found) == 1, "level %d: `%s` is not a copy of `%s` of the swap"
                   % (k, side, out))
            lv["eq_" + side] = found[0]
        # The node that the level starts from is the output of the level before.
        if levels:
            prev = levels[-1]
            found = [eq for eq, later, earlier in eqs
                     if later[2] == [swap] and earlier
                     == (prev["hash_shape"], prev["out"], [prev["layer"], prev["hash"]])]
            expect(len(found) == 1, "the swap of level %d does not start from the output of "
                   "level %d" % (k, k - 1))
            prev["eq_next"] = found[0]
        levels.append(lv)
    expect({lv["tag"] for lv in levels} == set(CHIPS),
           "not every chip of the fixture has a level of the path")
    return root[0], levels


def render_levels(root, levels):
    depth = len(levels)
    out = ["""-- Generated by `scripts/ci/merkle_gen.py`. Do not edit.
module

public import Halo2.CI.MerkleChip.CondSwap
public import Halo2.CI.MerkleChip.HashLayer
public import Halo2.CI.MerkleChip.Path

/-!
# The `MerkleChip` fixture: the levels of the path

The path that `MerklePath::calculate_root` (`halo2_gadgets/src/sinsemilla/merkle.rs`)
lays out in the test circuit has {depth} levels. The transcription states the
`hash_layer` of each as a variant of the component `{layer}`, a type of
its own, so what is said of every level is said here of each:

- `layer_<k>` proves the contract of the `hash_layer` of level `k` from the
  `Constraints` of its variant, by `hash_layer_contract` of `HashLayer.lean`, over the
  cells `left` and `right` of its decomposition region and the cell of the hash's
  output.
- `levels` is the cells of every level, from the leaf up, `level` proves
  `CalculateRoot.Level` of `Halo2.Gadgets.Sinsemilla.Merkle` of each, and `level_next`
  is the equality that copies the output of each to the node that the next starts
  from, all from the `Constraints` of the component `{root}`.

Every hypothesis is a field of a `Constraints`, read by its name.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.Merkle.CalculateRoot (LevelCells Level)
""".format(depth=depth, layer=HASH_LAYER, root=CALCULATE_ROOT)]
    for lv in levels:
        out.append("""
/-- The `hash_layer` of level {k}. -/
theorem layer_{k} {{n : {definition}.Cells Fp}}
    (h : {definition}.Constraints n)
    {{S : ℕ → Point}} {{Q : Point}} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    Merkle.HashLayer.Contract S Q {k}
      (Cell.«{dec_shape}».«{left}» n.«{dec}»)
      (Cell.«{dec_shape}».«{right}» n.«{dec}»)
      (Cell.«{hash_shape}».«{out}» n.«{hash}») :=
  hash_layer_contract (k := {tag}.chip) (l := {k}) (by norm_num)
{reads}
""".format(reads=common.wrap(
            ["(%s.contract h.«%s» tbl hQ)" % (lv["tag"], lv["hash"]),
             "(.%s h.«%s».«%s»)" % (lv["decomposition"], lv["dec"], lv["gate"]),
             "h.«%s».«%s»" % (lv["dec"], lv["l"]), "h.«%s»" % lv["b1"], "h.«%s»" % lv["b2"]]
            + ["h.«%s»" % eq for eq in lv["eqs"]], "    ", separator=""), **lv))
    cells = ["%s.levelCells n.«%s» n.«%s».«%s»" % (lv["tag"], lv["swap"], lv["layer"], lv["hash"])
             for lv in levels]
    facts = [".of_copies (swap_contract%s h.«%s»)\n      (layer_%d h.«%s» tbl hQ)\n"
             "      h.«%s»\n      h.«%s»"
             % (lv["suffix"], lv["swap"], lv["k"], lv["layer"], lv["eq_left"], lv["eq_right"])
             for lv in levels]
    out.append("""
/-- The cells of each level of the path, from the leaf up. -/
def levels (n : {root}.Cells Fp) : List LevelCells :=
  [{cells}]

variable {{n : {root}.Cells Fp}}

/-- Each level of the path: the contract of its swap, and the contract of its
`hash_layer` over the pair that the swap returns. -/
theorem level (h : {root}.Constraints n)
    {{S : ℕ → Point}} {{Q : Point}} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    ∀ (i : ℕ) (hi : i < (levels n).length), Level S Q i (levels n)[i] := by
  intro i hi
  have hi : i < {depth} := hi
  interval_cases i
  exacts [
{facts}]

/-- The output of each level is the node that the next starts from. -/
theorem level_next (h : {root}.Constraints n) :
    ∀ (i : ℕ) (hi : i + 1 < (levels n).length), (levels n)[i + 1].node = (levels n)[i].out := by
  intro i hi
  have hi : i < {last} := Nat.lt_pred_iff.2 hi
  interval_cases i
  exacts [
{nexts}]

end Halo2.CI.MerkleChip
""".format(root=root, depth=depth, last=depth - 1,
           cells=",\n   ".join(cells), facts=",\n".join("    " + f for f in facts),
           nexts=",\n".join("    h.«%s»" % lv["eq_next"] for lv in levels[:-1])))
    return "".join(out)


def render_level_regions(root, levels):
    depth = len(levels)
    out = ["""-- Generated by `scripts/ci/merkle_gen.py`. Do not edit.
module

public import Halo2.CI.MerkleChip.HashToPointRegion
public import Halo2.CI.MerkleChip.Regions

/-!
# The `MerkleChip` fixture: the regions of every level of the path

The converse of `Levels.lean`. The path that `MerklePath::calculate_root`
(`halo2_gadgets/src/sinsemilla/merkle.rs`) lays out in the test circuit has {depth}
levels, and the transcription states the `hash_layer` of each as a variant of the
component `{layer}`, a type of its own, so the cells of every
level are built here for each:

- `layerCells_<k>` is the cells of the `hash_layer` of level `k`, from the cells `w`
  that the instruction witnesses (`Merkle.HashLayer.Cells`) and the pair that it
  hashes: the regions of `Regions.lean` and of `HashToPointRegion.lean`, in the columns
  of the chip of the level.
- `layerCells_<k>_constraints` proves the `Constraints` of the variant of them, when
  `w` satisfies the gates of the instruction (`Merkle.HashLayer.Gates`) for the level.
- `pathCells` is the cells of the component `{root}`,
  from the nodes, the siblings, the position bits, and the swapped pairs by level, and
  the cells that the layer of each level witnesses. `pathCells_constraints` proves the
  `Constraints` of the component of them, from the gate of the conditional swap and
  the gates of the layer of every level.

Every field is proved by its name.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Sinsemilla Halo2.Gadgets.Utilities
""".format(depth=depth, layer=HASH_LAYER, root=CALCULATE_ROOT)]
    for lv in levels:
        pa, pb, pc = lv["pieces"]
        ea, eb, ec, ca, cb, cc, za, zb, c1, c2 = lv["eqs"]
        out.append("""
/-- The cells of the `hash_layer` of level {k}, for the cells `w` that the instruction
witnesses and the pair `left`, `right` that it hashes. -/
def layerCells_{k} (w : Merkle.HashLayer.Cells) (left right : Fp) :
    {definition}.Cells Fp where
  «{pa}» := {tag}.pieceRegion w.a
  «{b1}» := shortRangeCheckRegion w.b1 w.b1_shifted w.b1_inv
  «{b2}» := shortRangeCheckRegion w.b2 w.b2_shifted w.b2_inv
  «{pb}» := {tag}.pieceRegion w.b
  «{pc}» := {tag}.pieceRegion w.c
  «{hash}» := {tag}.region w.xa w.xp w.lambda1 w.lambda2 w.z w.q
  «{dec}» := {tag}.decompositionRegion w {k} left right

/-- Cells that satisfy the gates of `hash_layer` for level {k} make the `hash_layer` of
level {k}. -/
theorem layerCells_{k}_constraints {{left right out : Fp}} {{w : Merkle.HashLayer.Cells}}
    (g : Merkle.HashLayer.Gates table xQ yQ {k} left right out w) :
    {definition}.Constraints (layerCells_{k} w left right) where
  «{pa}» := ⟨⟩
  «{b1}» := shortRangeCheckRegion_shape g.b1_check
  «{b2}» := shortRangeCheckRegion_shape g.b2_check
  «{pb}» := ⟨⟩
  «{pc}» := ⟨⟩
  «{hash}» := {tag}.region_shape g.hash
  «{dec}» :=
    {{ «{l}» := rfl, «{gate}» := {tag}.decomposition_gate g }}
  «{ea}» := g.a_copy
  «{eb}» := g.b_copy
  «{ec}» := g.c_copy
  «{ca}» := rfl
  «{cb}» := rfl
  «{cc}» := rfl
  «{za}» := g.z1_a_copy
  «{zb}» := g.z1_b_copy
  «{c1}» := rfl
  «{c2}» := rfl
""".format(pa=pa, pb=pb, pc=pc, ea=ea, eb=eb, ec=ec, ca=ca, cb=cb, cc=cc, za=za, zb=zb,
           c1=c1, c2=c2, **lv))
    cells, facts = [], []
    for lv in levels:
        k = lv["k"]
        cells.append("  «%s» := swapRegion%s (node %d) (sibling %d) (bit %d) (left %d) (right %d)"
                     % (lv["swap"], lv["suffix"], k, k, k, k, k))
        cells.append("  «%s» := layerCells_%d (cells %d) (left %d) (right %d)"
                     % (lv["layer"], k, k, k, k))
        facts.append("  «%s» := swapRegion%s_shape (hswap %d (by decide))"
                     % (lv["swap"], lv["suffix"], k))
        facts.append("  «%s» := layerCells_%d_constraints (hhash %d (by decide))"
                     % (lv["layer"], k, k))
    for lv in levels:
        facts.append("  «%s» := rfl" % lv["eq_left"])
        facts.append("  «%s» := rfl" % lv["eq_right"])
        if "eq_next" in lv:
            facts.append("  «%s» := (hhash %d (by decide)).out" % (lv["eq_next"], lv["k"]))
    out.append("""
/-- The cells of the path: at each level `i`, the `swap` region of the node `node i`,
the sibling `sibling i`, and the position bit `bit i`, which returns the pair `left i`,
`right i`, and the `hash_layer` of that pair with the cells `cells i`. -/
def pathCells (node sibling bit left right : ℕ → Fp) (cells : ℕ → Merkle.HashLayer.Cells) :
    {root}.Cells Fp where
{cells}

/-- Cells that satisfy, at every level, the gate of the conditional swap and the gates
of `hash_layer` from the swapped pair to the next node make the path. -/
theorem pathCells_constraints {{node sibling bit left right : ℕ → Fp}}
    {{cells : ℕ → Merkle.HashLayer.Cells}}
    (hswap : ∀ i < {depth},
      CondSwap.Swap.Constraints (node i) (sibling i) (bit i) (left i) (right i))
    (hhash : ∀ i < {depth},
      Merkle.HashLayer.Gates table xQ yQ i (left i) (right i) (node (i + 1)) (cells i)) :
    {root}.Constraints
      (pathCells node sibling bit left right cells) where
{facts}

end Halo2.CI.MerkleChip
""".format(root=root, depth=depth, cells="\n".join(cells), facts="\n".join(facts)))
    return "".join(out)


def render():
    lines = common.read_fixture(FIXTURE)
    root, levels = read_path(lines)
    return {OUT / "Levels.lean": render_levels(root, levels),
            OUT / "LevelRegions.lean": render_level_regions(root, levels)}


if __name__ == "__main__":
    sys.exit(common.run(__doc__, render))
