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
A proof reads the fields of a row by name, and `forall_coeff` states what the eight
coefficients say by degree, against `tableCoeff` and `tableZ` of the table.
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

/-- A statement about each of the eight coefficients of a window, from the eight. A
proof that reads the eight cells of a row from fields of their own names states what
they say by degree with it. -/
theorem forall_coeff {P : ℕ → Prop} (c0 : P 0) (c1 : P 1) (c2 : P 2) (c3 : P 3) (c4 : P 4)
    (c5 : P 5) (c6 : P 6) (c7 : P 7) : ∀ j : ℕ, j < 8 → P j
  | 0, _ => c0
  | 1, _ => c1
  | 2, _ => c2
  | 3, _ => c3
  | 4, _ => c4
  | 5, _ => c5
  | 6, _ => c6
  | 7, _ => c7
  | _ + 8, h => absurd h (by omega)

end Halo2.Gadgets.Ecc.MulFixed
