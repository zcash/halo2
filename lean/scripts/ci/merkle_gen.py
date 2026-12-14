#!/usr/bin/env python3
"""Generate the module that reads the levels of the `MerkleChip` fixture's path by name.

Usage (from any directory; `regenerate.py` runs it):

    python3 lean/scripts/ci/merkle_gen.py [--check]

It reads `Halo2/CI/MerkleChip/Transcription.lean` and writes
`Halo2/CI/MerkleChip/Levels.lean`: for each variant of the component
`sinsemilla.merkle.hash_layer`, which is one level of the path, `layer_<k>`, the contract
of `hash_layer` from the variant's `Constraints`; then `levels`, the cells of every
level, `level`, the contracts of the swap and the `hash_layer` of each, and `level_next`,
the equality that copies each level's output to the next.

What is generated is only what Lean cannot state once: a transcription gives each level
of the path a component of its own type. Every lemma that the generated proofs apply is
written elsewhere: in the library, in the hand-written `CondSwap.lean`, `HashLayer.lean`,
and `Path.lean`, and in `HashToPointRows.lean`, which `sinsemilla_gen.py` generates for
the `hash_to_point` shapes of the two chips, in the namespaces `Chip1` and `Chip2`.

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
# its gate `Decomposition check`, and the suffix of `swap_contract` of `CondSwap.lean`
# for its `swap` shape.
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


def render():
    lines = common.read_fixture(FIXTURE)
    root, levels = read_path(lines)
    return {OUT / "Levels.lean": render_levels(root, levels)}


if __name__ == "__main__":
    sys.exit(common.run(__doc__, render))
