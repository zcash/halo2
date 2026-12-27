module

public import Halo2.Gadgets.Ecc.MulFixed.Common

/-!
# The window table of a fixed base as a literal

A region of a fixed-base multiplication fixes nine cells in each of its rows: the
eight coefficients of the row's interpolation polynomial and the row's `z`
(`Config::assign_fixed_constants` in `halo2_gadgets/src/ecc/chip/mul_fixed.rs`, into
the columns `lagrange_coeffs` and `fixed_z`). `IsWindowTable` is `WindowTable` of the
numbers in a table, one list of nine per row: a statement about a base and literals
only.

A transcription states each of the nine in a field of a shape, named after its cell.
A proof of `sound` reads the fields of a row by name, and states what the eight
coefficients say by degree, against `tableCoeff` and `tableZ` of the table, with
`forall_coeff` of `Sound.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed
open Halo2 Halo2.Gadgets.Pasta

/-- The coefficient of degree `j` in row `w` of a table. -/
def tableCoeff (t : List (List ℕ)) (w j : ℕ) : Fp := (((t.getD w []).getD j 0 : ℕ) : Fp)

/-- The `z` of row `w` of a table. -/
def tableZ (t : List (List ℕ)) (w : ℕ) : Fp := (((t.getD w []).getD 8 0 : ℕ) : Fp)

/-- The numbers of a table are a window table of the base `B`, for a multiplication
whose last window is window `m`. -/
def IsWindowTable (m : ℕ) (B : Point) (t : List (List ℕ)) : Prop :=
  WindowTable m B (tableCoeff t) (tableZ t)

end Halo2.Gadgets.Ecc.MulFixed
