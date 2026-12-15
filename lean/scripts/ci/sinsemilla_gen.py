#!/usr/bin/env python3
"""Generate the readings of the `hash_to_point` shapes of the fixtures.

Usage (from any directory; `regenerate.py` runs it):

    python3 lean/scripts/ci/sinsemilla_gen.py [--check]

For each fixture of `MODULES`, it reads `Halo2/CI/<Fixture>/Transcription.lean` and writes
the modules listed there, each for one or more `hash_to_point` shapes of the fixture:
`SinsemillaChip/HashRows.lean` and `SinsemillaChip/CommitHashRows.lean`, of one shape
each, and `MerkleChip/HashToPointRows.lean`, of the shapes of both chips. For each of
these it also writes the module of the converse, named in `REGIONS`:
`SinsemillaChip/HashRegion.lean`, `SinsemillaChip/CommitHashRegion.lean`, and
`MerkleChip/HashToPointRegion.lean`.

What a `hash_to_point` region establishes is proved once in the library, over the columns
of any chip and any message: `Columns.constraints` and `Columns.contract` of
`Halo2/Gadgets/Sinsemilla/HashToPoint.lean`. A generated module holds only what that
proof needs of each shape, in a namespace `Halo2.CI.<Fixture>.<Tag>` for the shape:

- `chip`, the columns of the shape's chip, and `rowGate`, that the chip's gate and lookup
  are the polynomials that the library is stated over (`Columns.Polys`);
- `gates` and `q_s2`, the gate, the lookup, and the `q_s2` cell of every row, each read
  from the field of the shape that states it; and
- `constraints` and `contract`: a region of the shape satisfies
  `Halo2.Gadgets.Sinsemilla.HashToPoint.Constraints`, and so the contract of
  `hash_to_point`, over the cells of the shape by name.

The module is generated because it spells what only the fixture knows: the columns and
the selector of a chip, the numbers of words of the pieces, the coordinates of `Q`, and
the names of the cells of the pieces and of the output, which carry the numbers of the
transcriber. The gate and the lookup of a row are fields named after the offset of the
row, so `gates` reads them all with one `each_field`. The `q_s2` cell of a row is named
after its value and its number among the cells of that value, which is no run of names
that differ in one number, so `q_s2` lists the field of each row.

The module of the converse holds, in the same namespace, what a proof that the fixture is
satisfiable needs of the shape:

- `yQ`, the `y`-coordinate of `Q` that the shape fixes, and `region`, the region with
  given cells in the columns of the chip, by row, and `yQ` in the cell of the fixed `y_Q`;
  and
- `region_shape`: such a region has the shape, when its columns satisfy
  `Halo2.Gadgets.Sinsemilla.HashToPoint.Gates` for the numbers of words of the pieces and
  the coordinates of `Q` that the shape fixes, by `Gates.region` and
  `Columns.RowGate.polys_enabled` of the library. It proves the field of the `q_s2` cell
  of each row by its name.

Everything is read from the fixture.

- The shapes are those named `hash_to_point` (with whatever number), in the order the
  fixture defines them, which is that of the first region of each. The script fails
  unless there are as many as the fixture has tags in `MODULES`, and unless they keep
  their cells in disjoint advice columns, that is, belong to different chips. The tags
  are theirs in that order: in `SinsemillaChip` the first chip hashes and the second
  commits.
- Of a shape (`read_hash_shape`, which `merkle_gen.py` uses too): the names of its gates
  and of its lookup (from its fields), the columns of the chip (from the polynomials of
  its `Sinsemilla gate` and `Initial y_Q` gates and of its lookup), the number of rows,
  the `q_s2` cell of each row and its value (which gives the message pieces), the
  coordinates of `Q`, and the names of the cells of the pieces and of the output (from
  their columns and rows).

With `--check`, nothing is written: the exit code is 1 if a committed file is not what
its fixture renders to.
"""
import re
import sys
import textwrap

sys.dont_write_bytecode = True  # Leave no `__pycache__` next to the scripts.

import common  # noqa: E402
from common import expect  # noqa: E402

# For each fixture, its generated modules, and for each module the tags of its
# `hash_to_point` shapes. The tags of a fixture are for its shapes in order of first use.
MODULES = [
    ("SinsemillaChip", [("HashRows", ["HashRows"]), ("CommitHashRows", ["CommitHashRows"])]),
    ("MerkleChip", [("HashToPointRows", ["Chip1", "Chip2"])]),
]

# For each module of `MODULES`, the module of the converse: the regions of its shapes.
REGIONS = {
    "HashRows": "HashRegion",
    "CommitHashRows": "CommitHashRegion",
    "HashToPointRows": "HashToPointRegion",
}

# The inverse of 2 in the Pallas base field, as the lookup's polynomial spells it.
INV2 = "14474011154664524427946373126085988481681528240970780357977338382174983815169"


def tags(fixture):
    """The tags of the `hash_to_point` shapes of a fixture, in order of first use."""
    return [tag for name, modules in MODULES if name == fixture
            for _, module_tags in modules for tag in module_tags]


def hash_shapes(fixture, lines):
    """The `hash_to_point` shapes of a fixture, in order of first use, by tag."""
    shapes = common.shapes_named(lines, "hash_to_point")
    expect(len(shapes) == len(tags(fixture)),
           "%s: expected %d `hash_to_point` shapes, found %d: %s"
           % (fixture, len(tags(fixture)), len(shapes),
              ", ".join("`%s`" % s for s in shapes) or "none"))
    return dict(zip(tags(fixture), shapes))


def read_hash_shape(lines, shape):
    """What a `hash_to_point` shape lays out: the names of its gates and lookup, the
    columns of its chip, its rows, its message pieces, and the names of its cells."""
    cells = common.shape_cells(lines, shape)

    # The gates and the lookup of the shape, the number of rows, and the cells it fixes.
    ginit = gsin = lk = init_field = None
    rows = 0
    gate, lookup, fixed = {}, {}, {}
    for name, states in common.shape_fields(lines, shape):
        m = re.match(r"Gate\.«(Initial y_Q[^»]*)» r 0$", states)
        if m:
            ginit, init_field = m.group(1), name
            continue
        m = re.match(r"Gate\.«(Sinsemilla gate[^»]*)» r (\d+) \(enabled \[([\d, ]+)\]\)$", states)
        if m:
            gsin = m.group(1)
            gate[int(m.group(2))] = (name, m.group(3).split(", "))
            rows = max(rows, int(m.group(2)) + 1)
            continue
        m = re.match(r"Lookup\.(lookup\d+) r (\d+) \(enabled \[([\d, ]+)\]\)$", states)
        if m:
            lk = m.group(1)
            lookup[int(m.group(2))] = (name, m.group(3).split(", "))
            continue
        m = re.match(r"Cell\.«[^»]*»\.«(.*)» r = (\d+)$", states)
        expect(m and m.group(1) == name and name in cells,
               "the shape `%s` has a field that this script does not know: «%s» : %s"
               % (shape, name, states))
        fixed[cells[name]] = (name, int(m.group(2)))
    expect(ginit and gsin and lk and rows,
           "the shape `%s` lacks an `Initial y_Q` gate, a `Sinsemilla gate`, or a lookup" % shape)

    # The columns, from the polynomials.
    sin = common.declaration(lines, "structure Gate.«%s» " % gsin)
    look = common.declaration(lines, "def Lookup.%s " % lk)
    m = re.search(r"sel (\d+) \* \(\(r\.advice (\d+) offset \* r\.advice \d+ offset\) - "
                  r"\(\(r\.advice (\d+) \(offset \+ 1\) \+ \(\(\(r\.advice (\d+) offset \* "
                  r"r\.advice \d+ offset\) - r\.advice \d+ offset\) - r\.advice (\d+) offset\)\)", sin)
    fq = re.search(r"\(2 - \(r\.fixed (\d+) offset", sin)
    fy = re.search(r"\(\(r\.fixed (\d+) offset \* 2\)",
                   common.declaration(lines, "structure Gate.«%s» " % ginit))
    z = re.search(r"sel \d+ \* \(r\.advice (\d+) offset - \(\(\(r\.fixed", look)
    expect(m and fq and fy and z and INV2 in look,
           "the polynomials of `%s`, `%s`, or `%s` are not those that this script reads the "
           "columns of the chip from" % (gsin, ginit, lk))
    sel, L2, XA, L1, XP = (int(x) for x in m.groups())
    FQ, FY, Z = int(fq.group(1)), int(fy.group(1)), int(z.group(1))

    for what, key in (("`y_Q`", ("fixed", FY, 0)), ("`x_Q`", ("advice", XA, 0))):
        expect(key in fixed, "the shape `%s` does not fix %s" % (shape, what))
    yq_field, yq = fixed["fixed", FY, 0]
    xq_field, xq = fixed["advice", XA, 0]
    for i in range(rows):
        expect(("fixed", FQ, i) in fixed and i in gate and i in lookup,
               "row %d of the shape `%s` lacks its `q_s2` cell, its gate, or its lookup"
               % (i, shape))
        # `gates` reads the two fields of every row by these names, and proves from the
        # selectors that each enables that the selector of the gate is among them.
        expect(gate[i][0] == "%s @ %d" % (gsin, i) and lookup[i][0] == "%s @ %d" % (lk, i),
               "the gate and the lookup of row %d of the shape `%s` are not fields named "
               "after the row" % (i, shape))
        expect(str(sel) in gate[i][1] and str(sel) in lookup[i][1],
               "row %d of the shape `%s` does not enable selector %d" % (i, shape, sel))
    q = [fixed["fixed", FQ, i] for i in range(rows)]
    expect(all(v in (0, 1, 2) for _, v in q) and q[rows - 1][1] == 2
           and all(v != 2 for _, v in q[:-1]),
           "the shape `%s` does not fix `q_s2` to 0 or 1 on each row and to 2 on the last" % shape)

    # The message pieces: a piece ends on a row where `q_s2` is not 1.
    pieces, start = [], 0
    for i in range(rows):
        if q[i][1] != 1:
            pieces.append((start, i + 1 - start))
            start = i + 1
    return dict(
        shape=shape, ginit=ginit, gsin=gsin, lk=lk, sel=sel, rows=rows,
        XA=XA, XP=XP, Z=Z, L1=L1, L2=L2, FQ=FQ, FY=FY, xq=xq, yq=yq,
        xq_field=xq_field, yq_field=yq_field, init_field=init_field,
        pieces=pieces, q_fields=[name for name, _ in q],
        piece_cells=[common.cell_at(lines, shape, "advice", Z, s) for s, _ in pieces],
        out_x=common.cell_at(lines, shape, "advice", XA, rows),
        out_y=common.cell_at(lines, shape, "advice", L1, rows))


SECTION = """
namespace {tag}

/-- The columns of the chip that lays out the shape `{shape}`. -/
abbrev chip : Columns :=
  {{ xA := {XA}, xP := {XP}, z := {Z}, lambda1 := {L1}, lambda2 := {L2}, qS2 := {FQ}, yQ := {FY} }}

/-- The lookup table of the fixture, over the base field. -/
abbrev table : List (Fp × Fp × Fp) := Table.«generator_table»

variable {{r : Region Fp}}

/-- The gate and the lookup of the chip on a row that enables their selector are what
`Columns.RowGate` states of the row. -/
theorem rowGate {{o : ℤ}} {{on : List ℕ}} (hs : {sel} ∈ on)
    (g : Gate.«{gsin}» r o (enabled on)) (lk : Lookup.{lk} r o (enabled on)) :
    chip.RowGate table r o :=
  Columns.Polys.rowGate_enabled ⟨lk, g.«Secant line», g.«y check»⟩ hs

/-- The gate and the lookup of each of the {rows} rows of a region of the shape. -/
theorem gates (h : Shape.«{shape}» r) : ∀ i : ℕ, i < {rows} →
    chip.RowGate table r (i : ℤ) := by
  intro i hi
  interval_cases i
  each_field g := h "{gsin} @ " 0 "", lk := h "{lk} @ " 0 "" =>
    exact rowGate (by decide) g lk

/-- The `q_s2` cell of each row holds the value of a message of pieces of {words} words. -/
theorem q_s2 (h : Shape.«{shape}» r) : ∀ i : ℕ, i < {rows} →
    r.fixed {FQ} (i : ℤ) = ((Columns.qOf [{ns}] i : ℕ) : Fp) := by
  intro i hi
  interval_cases i
  exacts [
{q_terms}]

/-- A region of the shape satisfies the constraints of `hash_to_point`, for the
`Q` whose coordinates the shape fixes. The pieces are the cells that the message
pieces are copied to, the running sums are the cells of the column `z` on the rows
of each piece, and the output is the final accumulator. -/
theorem constraints (h : Shape.«{shape}» r) {{Q : Point}}
    (hQ : coords Q =
      ((({xq} : ℕ) : Fp),
       (({yq} : ℕ) : Fp))) :
    HashToPoint.Constraints table Q
      [{piece_list}]
      [{sum_list}]
      ({out})
      (fun i : ℕ => chip.word r (i : ℤ)) (fun i : ℕ => r.advice {XA} (i : ℤ)) (chip.yaFn r {rows})
      (fun i : ℕ => r.advice {XP} (i : ℤ)) (fun i : ℕ => r.advice {L1} (i : ℤ))
      (fun i : ℕ => r.advice {L2} (i : ℤ)) (fun i : ℕ => r.advice {Z} (i : ℤ)) :=
  Columns.constraints (k := chip) [{ns}] (by decide) (by decide) h.«{xq_field}» h.«{yq_field}»
    h.«{init_field}».«init_y_q_check» hQ (gates h) (q_s2 h)

/-- A region of the shape establishes the contract of `hash_to_point`, when the
lookup table holds the generators `S` and `Q` is the point whose coordinates the
shape fixes. -/
theorem contract (h : Shape.«{shape}» r) {{S : ℕ → Point}} {{Q : Point}}
    (tbl : GeneratorTable S table)
    (hQ : coords Q =
      ((({xq} : ℕ) : Fp),
       (({yq} : ℕ) : Fp))) :
    HashToPoint.Contract S Q
      [{piece_list}]
      [{sum_list}]
      ({out}) :=
  HashToPoint.sound tbl (ne_zero_of_coords hQ (by norm_num) (by norm_num [p])) (constraints h hQ)

end {tag}
"""


def listed(numbers):
    """Numbers as a sentence lists them: `1, 25, and 25`."""
    words = [str(n) for n in numbers]
    if len(words) < 3:
        return " and ".join(words)
    return ", ".join(words[:-1]) + ", and " + words[-1]


def render_section(tag, d):
    """The namespace of one shape."""
    cell = "Cell.«%s».«%%s» r" % d["shape"]
    return SECTION.format(
        tag=tag, ns=", ".join(str(n) for _, n in d["pieces"]),
        words=listed(n for _, n in d["pieces"]),
        q_terms=common.wrap(["h.«%s»" % name for name in d["q_fields"]], "    "),
        piece_list=",\n       ".join(
            "(%s, %d)" % (cell % c, n) for c, (_, n) in zip(d["piece_cells"], d["pieces"])),
        sum_list=",\n       ".join(
            "(List.range' %d %d).map fun i : ℕ => r.advice %d (i : ℤ)" % (s, n, d["Z"])
            for s, n in d["pieces"]),
        out="%s, %s" % (cell % d["out_x"], cell % d["out_y"]),
        **d)


def describe(tag, d):
    """The entry of one shape in the description of a module."""
    text = ("- `%s`: the shape `%s`, of %d rows that hash a word each and one more that holds "
            "the output, for a message of pieces of %s words, from rows %s. Its chip keeps "
            "`x_a`, `x_p`, the running sum `z`, `λ_1`, and `λ_2` in advice columns %d, %d, %d, "
            "%d, and %d, `q_s2` in fixed column %d, and the fixed `y_Q` in fixed column %d."
            % (tag, d["shape"], d["rows"], listed(n for _, n in d["pieces"]),
               listed(s for s, _ in d["pieces"]),
               d["XA"], d["XP"], d["Z"], d["L1"], d["L2"], d["FQ"], d["FY"]))
    return textwrap.fill(text, width=90, subsequent_indent="  ", break_on_hyphens=False)


def render_module(fixture, sections):
    """The text of a module: the namespaces of its shapes, as pairs of a tag and what
    `read_hash_shape` gives."""
    return """-- Generated by `scripts/ci/sinsemilla_gen.py`. Do not edit.
module

import Mathlib.Tactic.IntervalCases
public import Halo2.CI.{fixture}.Transcription
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Sinsemilla.HashToPoint

/-!
# The `{fixture}` fixture: the rows of {title}

A check of `Halo2.Gadgets.Sinsemilla.HashToPoint` against the transcription of the
Rust: a region of a `hash_to_point` shape, which `SinsemillaChip::hash_to_point`
(`halo2_gadgets/src/sinsemilla/chip/hash_to_point.rs`) lays out, satisfies the
`Constraints` of the instruction, and so its `Contract`. What such a region
establishes is proved in the library over the columns of any chip
(`Columns.constraints` and `Columns.contract`). This module reads what that proof
needs from the fields of each shape, in a namespace for the shape:

{shapes}

In each namespace, `chip` is the columns of the chip, `rowGate` states the gate and
the lookup of the chip as the library's `Columns.RowGate`, `gates` and `q_s2` read the
gate, the lookup, and the `q_s2` cell of every row from the fields of the shape, and
`constraints` and `contract` conclude over the cells that the shape names.
-/

@[expose] public section

namespace Halo2.CI.{fixture}
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint
{sections}
end Halo2.CI.{fixture}
""".format(fixture=fixture,
           title=("the shape `%s`" % sections[0][1]["shape"] if len(sections) == 1
                  else "the `hash_to_point` shapes"),
           shapes="\n".join(describe(tag, d) for tag, d in sections),
           sections="".join(render_section(tag, d) for tag, d in sections))


REGION_SECTION = """
namespace {tag}

/-- The `y`-coordinate of `Q` that the shape `{shape}` fixes. -/
abbrev yQ : ℕ :=
  {yq}

/-- A region of the columns of the chip that lays out the shape `{shape}`: `x_a`,
`x_p`, the running sum `z`, `λ_1`, and `λ_2` in advice columns {XA}, {XP}, {Z}, {L1}, and {L2},
and `q_s2` in fixed column {FQ}, each by row, and `yQ` in row 0 of fixed column {FY}. -/
def region (xa xp l1 l2 z q : ℕ → Fp) : Region Fp :=
  Region.ofColumns
{advice}
{fixed}

/-- Columns that satisfy the gates of `hash_to_point`, for a message of pieces of
{words} words and the `Q` whose coordinates the shape fixes, make a region of the
shape `{shape}`. -/
theorem region_shape {{xa xp l1 l2 z q : ℕ → Fp}}
    (g : HashToPoint.Gates table [{ns}]
      (({xq} : ℕ) : Fp)
      (({yq} : ℕ) : Fp)
      xa xp l1 l2 z q) :
    Shape.«{shape}» (region xa xp l1 l2 z q) := by
  obtain ⟨hx, hinit, hg, -⟩ := g.region (k := chip) (r := region xa xp l1 l2 z q)
    (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) rfl
  constructor
  case «{yq_field}» => rfl
  case «{xq_field}» => exact hx
  case «{init_field}» => exact ⟨hinit⟩
  for_fields k < {rows}, "{gsin} @ " 0 "" =>
    exact ⟨((hg k (by decide)).polys_enabled (by decide)).secant,
      ((hg k (by decide)).polys_enabled (by decide)).ycheck⟩
  for_fields k < {rows}, "{lk} @ " 0 "" =>
    exact ((hg k (by decide)).polys_enabled (by decide)).lookup
{q_cases}

end {tag}
"""


def render_region_section(tag, d):
    """The namespace of the region of one shape."""
    advice = {d["XA"]: "xa", d["XP"]: "xp", d["Z"]: "z", d["L1"]: "l1", d["L2"]: "l2"}
    fixed = {d["FQ"]: "Column.rows q", d["FY"]: "Column.cells [(yQ : Fp)]"}
    expect(len(advice) == 5 and len(fixed) == 2,
           "the shape `%s` does not keep its cells in columns of their own" % d["shape"])

    def columns(named):
        return ["Column.rows %s" % named[c] if named.get(c, "").isalnum()
                else named.get(c, "Column.zero") for c in range(max(named) + 1)]

    def listed_columns(terms):
        text = common.wrap(terms, "     ")
        return "    [" + text[5:] + "]"

    return REGION_SECTION.format(
        tag=tag, ns=", ".join(str(n) for _, n in d["pieces"]),
        words=listed(n for _, n in d["pieces"]),
        advice=listed_columns(columns(advice)), fixed=listed_columns(columns(fixed)),
        q_cases="\n".join("  case «%s» => exact g.q_s2 %d (by decide)" % (name, i)
                          for i, name in enumerate(d["q_fields"])),
        **d)


def render_region_module(fixture, rows_module, sections):
    """The text of the module of the converse: the namespaces of the regions of its
    shapes, as pairs of a tag and what `read_hash_shape` gives."""
    return """-- Generated by `scripts/ci/sinsemilla_gen.py`. Do not edit.
module

public import Halo2.CI.{fixture}.{rows_module}
public import Halo2.Proofs.Assigning

/-!
# The `{fixture}` fixture: a region of {title}

The converse of `{rows_module}.lean`: a region whose cells are columns that satisfy
`Halo2.Gadgets.Sinsemilla.HashToPoint.Gates` has the `hash_to_point` shape of its chip,
which `SinsemillaChip::hash_to_point`
(`halo2_gadgets/src/sinsemilla/chip/hash_to_point.rs`) lays out. The cells that the
chip assigns satisfy `Gates` (`HashToPoint.assignment_gates`), so this is the step from
the instruction to its region in a proof that the fixture is satisfiable.

In the namespace of each shape, beside the `chip` and the `table` of `{rows_module}.lean`,
`yQ` is the `y`-coordinate of `Q` that the shape fixes, `region` is the region with
given cells in the columns of the chip and `yQ` in the cell of the fixed `y_Q`, and
`region_shape` proves the shape of it: the gate and the lookup of every row from
`Gates.region` and `Columns.RowGate.polys_enabled` of the library, and the `q_s2` cell
of every row from the field `q_s2` of `Gates`, each by the name of its field.
-/

@[expose] public section

namespace Halo2.CI.{fixture}
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint
{sections}
end Halo2.CI.{fixture}
""".format(fixture=fixture, rows_module=rows_module,
           title=("the shape `%s`" % sections[0][1]["shape"] if len(sections) == 1
                  else "each `hash_to_point` shape"),
           sections="".join(render_region_section(tag, d) for tag, d in sections))


def read_fixture(fixture):
    """The `hash_to_point` shapes of a fixture, by tag, each as `read_hash_shape` gives it."""
    lines = common.read_fixture(fixture)
    read = {tag: read_hash_shape(lines, shape)
            for tag, shape in hash_shapes(fixture, lines).items()}
    used = {}
    for d in read.values():
        columns = {d["XA"], d["XP"], d["Z"], d["L1"], d["L2"]}
        for other, theirs in used.items():
            expect(not columns & theirs,
                   "%s: the shapes `%s` and `%s` share advice columns, so they are not of "
                   "different chips" % (fixture, other, d["shape"]))
        used[d["shape"]] = columns
    return read


def render():
    rendered = {}
    for fixture, modules in MODULES:
        read = read_fixture(fixture)
        for module, module_tags in modules:
            rendered[common.CI / fixture / (module + ".lean")] = render_module(
                fixture, [(tag, read[tag]) for tag in module_tags])
            rendered[common.CI / fixture / (REGIONS[module] + ".lean")] = render_region_module(
                fixture, module, [(tag, read[tag]) for tag in module_tags])
    return rendered


if __name__ == "__main__":
    sys.exit(common.run(__doc__, render))
