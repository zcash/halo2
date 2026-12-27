module

import Mathlib.Tactic.IntervalCases
public import Halo2.CI.EccChip.Transcription
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Ecc.MulFixed.Table
public import Halo2.Gadgets.Ecc.MulFixed.Sound

/-!
# Fixed-base scalar multiplication in the `EccChip` fixture: shared parts

What the checks of the three fixed-base multiplications against the fixture
(`MyEccCircuit` in `halo2_gadgets/src/ecc.rs`) share: the fixed columns that hold a
window table, and the gates `complete addition` and `incomplete addition` in the form
of the library's constraints.

A shape that fixes a window table states each number in a field named after its cell,
`«Lagrange interpolation coeff for window: <w>, k: <k>»` and
`«z-value for window: <w>»`. The modules that import this one read those fields by
name, a window at a time (`each_field` of `Halo2.Proofs.Reading`, and `forall_coeff` of
`Halo2.Gadgets.Ecc.MulFixed.Table` for the eight coefficients of a window), and state
what they say of the fixed columns by row against the table of numbers that
`scripts/ci/mulfixed_gen_tables.py` lifts from the same fields (`MulFixedTables.lean`):
each field is that statement by definition, so Lean checks every number of a table
against the shape.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc.MulFixed

/-- The fixed columns of a window table in this circuit: the eight columns
`lagrange_coeffs`, then the column `fixed_z`. -/
def windowCols : List ℕ := [1, 2, 3, 4, 5, 6, 7, 8, 10]

/-- The gate `complete addition` is the library's `CompleteAdd` of its cells. -/
theorem completeAdd_of_gate {rg : Region Fp} {off : ℤ} (g : Gate.«complete addition» rg off) :
    CompleteAdd (rg.advice 0 off) (rg.advice 1 off) (rg.advice 2 off) (rg.advice 3 off)
      (rg.advice 4 off) (rg.advice 5 off) (rg.advice 6 off) (rg.advice 7 off) (rg.advice 8 off)
      (rg.advice 2 (off + 1)) (rg.advice 3 (off + 1)) :=
  ⟨g.«1», g.«2», g.«3a», g.«3b», g.«3c», g.«3d», g.«4a», g.«4b», g.«5a», g.«5b», g.«6a», g.«6b»⟩

/-- The gate `incomplete addition` on row `w`, over cell functions of the row. -/
theorem incompleteAdd_of_gate {rg : Region Fp} {w : ℕ}
    (g : Gate.«incomplete addition» rg (w : ℤ)) :
    ((rg.advice 2 ((w + 1 : ℕ) : ℤ) + rg.advice 2 (w : ℤ) + rg.advice 0 (w : ℤ))
        * (rg.advice 0 (w : ℤ) - rg.advice 2 (w : ℤ)) * (rg.advice 0 (w : ℤ) - rg.advice 2 (w : ℤ))
        - (rg.advice 1 (w : ℤ) - rg.advice 3 (w : ℤ)) * (rg.advice 1 (w : ℤ) - rg.advice 3 (w : ℤ))
        = 0) ∧
      ((rg.advice 3 ((w + 1 : ℕ) : ℤ) + rg.advice 3 (w : ℤ))
        * (rg.advice 0 (w : ℤ) - rg.advice 2 (w : ℤ))
        - (rg.advice 1 (w : ℤ) - rg.advice 3 (w : ℤ))
          * (rg.advice 2 (w : ℤ) - rg.advice 2 ((w + 1 : ℕ) : ℤ)) = 0) := by
  have gx := g.«x_r»
  have gy := g.«y_r»
  simp only [Nat.cast_add, Nat.cast_one]
  exact ⟨gx, gy⟩

end Halo2.CI.EccChip
