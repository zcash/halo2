module

public import Halo2.CI.EccChip.Complete.Points
public import Halo2.CI.EccChip.MulFixedTables
public import Halo2.Gadgets.Ecc.MulFixed.Table
public import Halo2.Gadgets.Ecc.MulFixed.Assignment

/-!
# The `EccChip` fixture is satisfiable: what the fixed-base multiplications share

The three fixed-base multiplications of the fixture have a region with a row per
window, which fixes the window table of the base and holds the point of each window
and the accumulator, and a region that adds the point of the last window.

`windowRowsRegion` is the first region, for a window table of numbers and the cells
of the rows by role. Its fixed columns hold the numbers of the table, so that each
cell that a shape fixes is that number by definition. `gate_of_fullWidth`,
`gate_of_runningCoords`, and `gate_of_rangeCheck` give the gates of a row from the
fields of `Halo2.Gadgets.Ecc.MulFixed.Rows`, with `check_of_interp` of
`Halo2/Gadgets/Ecc/MulFixed/Assignment.lean` from the polynomial of a row at its
window to the constraint as halo2 expands it.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

/-- The region of the rows of a fixed-base multiplication, for the window table `t`:
the point of each window in advice columns 0 and 1, the accumulator in columns 2 and
3, the window or the running sum in column 4, and the square root in column 5; the
eight coefficients of each window in fixed columns 1 to 8, and its `z` in column
10. -/
def windowRowsRegion (t : List (List ℕ)) (x y ax ay k u : ℕ → Fp) : Region Fp :=
  Region.ofColumns
    [Column.rows x, Column.rows y, Column.rows ax, Column.rows ay, Column.rows k, Column.rows u]
    [Column.zero, Column.rows fun w => tableCoeff t w 0, Column.rows fun w => tableCoeff t w 1,
      Column.rows fun w => tableCoeff t w 2, Column.rows fun w => tableCoeff t w 3,
      Column.rows fun w => tableCoeff t w 4, Column.rows fun w => tableCoeff t w 5,
      Column.rows fun w => tableCoeff t w 6, Column.rows fun w => tableCoeff t w 7,
      Column.zero, Column.rows (tableZ t)]

section Gates
variable {r : Region Fp} {o : ℤ} {c : ℕ → Fp}

/-- The gate `Full-width fixed-base scalar mul` of a row, from the coordinate checks
of `Rows` on the window in advice column 4 and its range constraint. -/
theorem gate_of_fullWidth
    (c0 : r.fixed 1 o = c 0) (c1 : r.fixed 2 o = c 1) (c2 : r.fixed 3 o = c 2)
    (c3 : r.fixed 4 o = c 3) (c4 : r.fixed 5 o = c 4) (c5 : r.fixed 6 o = c 5)
    (c6 : r.fixed 7 o = c 6) (c7 : r.fixed 8 o = c 7)
    (hx : interp c (r.advice 4 o) = r.advice 0 o)
    (hy : r.advice 5 o * r.advice 5 o - r.advice 1 o - r.fixed 10 o = 0)
    (hc : r.advice 1 o * r.advice 1 o - r.advice 0 o * r.advice 0 o * r.advice 0 o - 5 = 0)
    (hr : InRange 8 (r.advice 4 o)) :
    Gate.«Full-width fixed-base scalar mul» r o :=
  ⟨check_of_interp c0 c1 c2 c3 c4 c5 c6 c7 hx, hy, hc, hr⟩

/-- The gate `Running sum coordinates check` of a row, from the coordinate checks of
`Rows` on the window that the running sum in advice column 4 gives the row. -/
theorem gate_of_runningCoords
    (c0 : r.fixed 1 o = c 0) (c1 : r.fixed 2 o = c 1) (c2 : r.fixed 3 o = c 2)
    (c3 : r.fixed 4 o = c 3) (c4 : r.fixed 5 o = c 4) (c5 : r.fixed 6 o = c 5)
    (c6 : r.fixed 7 o = c 6) (c7 : r.fixed 8 o = c 7)
    (hx : interp c (r.advice 4 o - r.advice 4 (o + 1) * 8) = r.advice 0 o)
    (hy : r.advice 5 o * r.advice 5 o - r.advice 1 o - r.fixed 10 o = 0)
    (hc : r.advice 1 o * r.advice 1 o - r.advice 0 o * r.advice 0 o * r.advice 0 o - 5 = 0) :
    Gate.«Running sum coordinates check» r o :=
  ⟨check_of_interp c0 c1 c2 c3 c4 c5 c6 c7 hx, hy, hc⟩

/-- The gate `range check` of a row: the window of the running sum is three bits. -/
theorem gate_of_rangeCheck (h : InRange 8 (r.advice 4 o - r.advice 4 (o + 1) * 8)) :
    Gate.«range check» r o :=
  ⟨h⟩

end Gates

end Halo2.CI.EccChip
