#!/usr/bin/env python3
"""Lift the window tables of the fixtures' fixed-base multiplications into Lean.

Usage (from any directory; `regenerate.py` runs it):

    python3 lean/scripts/ci/mulfixed_gen_tables.py [--check]

Reads `Halo2/CI/EccChip/Transcription.lean` (the transcription of `MyEccCircuit` in
`halo2_gadgets/src/ecc.rs`) and writes `Halo2/CI/EccChip/MulFixedTables.lean`, with one
table per shape that fixes a window table:

- `fullWidthTable`, from "Full-width fixed-base mul (incomplete addition)";
- `baseFieldTable`, from "Base-field elem fixed-base mul (incomplete addition)"; and
- `shortTable`, from "Short fixed-base mul (incomplete addition)".

It also reads `Halo2/CI/SinsemillaChip/Transcription.lean` (the transcription of
`MySinsemillaCircuit` in `halo2_gadgets/src/sinsemilla.rs`) and writes
`Halo2/CI/SinsemillaChip/MulFixedTable.lean`, with the one table of that fixture:

- `fullWidthTable`, from "Full-width fixed-base mul (incomplete addition)", the shape of
  the multiplication `[r] R` of its commitment.

A row is the eight coefficients of the window's interpolation polynomial, lowest degree
first, then the window's `z`. The number of windows of a table is read from the shape.

A shape states each of these numbers in a field of its own, named after the cell that
holds it:

    «Lagrange interpolation coeff for window: <w>, k: <k>» : Cell.«<shape>».«…» r = <number>
    «z-value for window: <w>» : Cell.«<shape>».«…» r = <number>

A table whose rows are those of a table before it is defined as that table, so that the
numbers are written out once: the test bases of the fixture are one point, so the tables
of two multiplications over the same number of windows agree. The script finds this in
the numbers and assumes nothing of it.

The tables are whatever numbers the fixture fixes: the script copies them and checks
nothing about them but that every window has its nine. That they are the window table of
a base (`Halo2.Gadgets.Ecc.MulFixed.WindowTable`, which `IsWindowTable` states of a
table of numbers) is not proved in Lean. It stays a hypothesis of the theorems that use
the tables, such as `mulFixedFullWidth_contract (T : IsWindowTable 84 B fullWidthTable)`.
That a region of the shape holds the numbers of its table is proved in Lean, from the
fields above, by the modules that import the tables.

With `--check`, nothing is written: the exit code is 1 if the committed file is not what
the fixture renders to.
"""
import re
import sys

sys.dont_write_bytecode = True  # Leave no `__pycache__` next to the scripts.

import common  # noqa: E402
from common import expect  # noqa: E402

# The name of each table, the shape that fixes it, and what the shape multiplies by.
TABLES = [
    ("fullWidthTable", "Full-width fixed-base mul (incomplete addition)",
     "full-width scalar multiplication"),
    ("baseFieldTable", "Base-field elem fixed-base mul (incomplete addition)",
     "multiplication by a base-field element"),
    ("shortTable", "Short fixed-base mul (incomplete addition)",
     "multiplication by a short signed scalar"),
]

# For each fixture: the module that holds its tables, the tables, and the description of
# the module.
FIXTURES = [
    ("EccChip", "MulFixedTables", TABLES,
     "/-!\n# The window tables of the `EccChip` fixture\n\n"
     "The numbers that the regions of the fixed-base scalar multiplications of the\n"
     "fixture fix: one row per window, the eight coefficients of the row's interpolation\n"
     "polynomial, lowest degree first, then the row's `z`. They are copied from the\n"
     "fixture's transcription, so they are what `halo2_gadgets/src/ecc/chip/mul_fixed.rs`\n"
     "assigns in `assign_fixed_constants` for the test bases of `halo2_gadgets/src/ecc.rs`\n"
     "(`FullWidth`, `BaseField`, and `Short`, each the Pallas generator). That each is\n"
     "the window table of its base is not proved: the theorems that use the tables take\n"
     "it as a hypothesis. A table that repeats the rows of one before it is defined from\n"
     "that one.\n-/\n"),
    ("SinsemillaChip", "MulFixedTable",
     [("fullWidthTable", "Full-width fixed-base mul (incomplete addition)",
       "the full-width scalar multiplication `[r] R` of the commitment")],
     "/-!\n# The window table of the `SinsemillaChip` fixture\n\n"
     "The numbers that the region of the fixed-base scalar multiplication `[r] R` of the\n"
     "fixture's commitment fixes: one row per window, the eight coefficients of the row's\n"
     "interpolation polynomial, lowest degree first, then the row's `z`. They are copied\n"
     "from the fixture's transcription, so they are what\n"
     "`halo2_gadgets/src/ecc/chip/mul_fixed.rs` assigns in `assign_fixed_constants` for\n"
     "the randomness base of the test's commitment domain\n"
     "(`halo2_gadgets/src/sinsemilla.rs`). That they are the window table of that base\n"
     "is not proved: the theorems that use the table take it as a hypothesis.\n-/\n"),
]


def table(lines, shape):
    """The rows that a shape fixes: for each window, its eight coefficients and its `z`."""
    fixed = {}
    for name, states in common.shape_fields(lines, shape):
        m = re.fullmatch(r"Lagrange interpolation coeff for window: (\d+), k: (\d+)", name)
        key = (int(m[1]), int(m[2])) if m else None
        m = re.fullmatch(r"z-value for window: (\d+)", name)
        key = (int(m[1]), 8) if m else key
        if key is None:
            continue
        m = re.fullmatch(r"Cell\.«%s»\.«%s» r = (\d+)" % (re.escape(shape), re.escape(name)), states)
        expect(m, "the field `%s` of the shape `%s` does not fix its cell to a number"
               % (name, shape))
        expect(key not in fixed, "the shape `%s` has two fields `%s`" % (shape, name))
        fixed[key] = int(m[1])
    expect(fixed, "the shape `%s` fixes no window table" % shape)
    windows = max(window for window, _ in fixed) + 1
    expect(sorted(fixed) == [(w, k) for w in range(windows) for k in range(9)],
           "the shape `%s` does not fix nine numbers for each of its %d windows" % (shape, windows))
    return [[fixed[w, k] for k in range(9)] for w in range(windows)]


def render_fixture(fixture, tables, description):
    """The text of the module of the tables of one fixture."""
    lines = common.read_fixture(fixture)
    out = []
    out.append("-- Generated by `scripts/ci/mulfixed_gen_tables.py`; do not edit.")
    out.append("module\n")
    out.append("public import Mathlib.Data.Nat.Notation\n")
    out.append(description)
    out.append("@[expose] public section\n")
    out.append("namespace Halo2.CI.%s\n" % fixture)
    written = []
    for name, shape, doc in tables:
        rows = table(lines, shape)
        out.append("/-- The window table that the shape \"%s\" fixes, for %s. -/" % (shape, doc))
        same = [other for other, theirs in written if theirs == rows]
        if same:
            out.append("def %s : List (List ℕ) := %s\n" % (name, same[0]))
        else:
            out.append("def %s : List (List ℕ) := [" % name)
            for i, row in enumerate(rows):
                out.append("  [" + ",\n   ".join(str(v) for v in row) + "]"
                           + ("," if i < len(rows) - 1 else ""))
            out.append("]\n")
        written.append((name, rows))
    out.append("end Halo2.CI.%s" % fixture)
    return "\n".join(out) + "\n"


def render():
    return {common.CI / fixture / (module + ".lean"): render_fixture(fixture, tables, doc)
            for fixture, module, tables, doc in FIXTURES}


if __name__ == "__main__":
    sys.exit(common.run(__doc__, render))
