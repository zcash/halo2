module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Bits

/-!
# Sinsemilla with distinct `x`-coordinates: the definitions of its statements

The symbols of a message (`symbol`), the bit cells of a symbol
(`SinsemillaHash.symbolBit`), and what `sinsemilla_hash` needs of the table of
generators: for its contract, that every row whose tag is `1` is a generator
(`SinsemillaHash.GeneratorTable`), and for its converse, that the table holds every
generator (`SinsemillaHash.FullGeneratorTable`). This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- Symbol `i` of a message: the integer of its bits `10 * i` to `10 * i + 9`, with
zero for a bit past the end. -/
def symbol (M : List Bool) (i : ℕ) : ℕ :=
  ∑ j ∈ Finset.range 10, (M.getD (10 * i + j) false).toNat * 2 ^ j

namespace SinsemillaHash

/-- The table holds the Sinsemilla generators `S`: every row whose tag is `1` is
`(1, j, x, y)` for a 10-bit `j`, with `(x, y)` the coordinates of `S(j)`, which is not
the identity. -/
structure GeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp × Fp)) : Prop where
  row : ∀ t ∈ T, t.1 = 1 → ∃ j : ℕ, j < 2 ^ 10 ∧ t = (1, (j : Fp), coords (S j)) ∧ S j ≠ 0

/-- The table holds every Sinsemilla generator `S`: for each 10-bit `j`, the row
`(1, j, x, y)` with `(x, y)` the coordinates of `S(j)`. -/
def FullGeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp × Fp)) : Prop :=
  ∀ j : ℕ, j < 2 ^ 10 → (1, (j : Fp), coords (S j)) ∈ T

/-- The bit cell at position `j` of symbol `i`, for `n` bit cells: the cell of bit
`10 * i + j`, or zero past the last bit. -/
def symbolBit (n : ℕ) (bit : ℕ → Fp) (i j : ℕ) : Fp :=
  if 10 * i + j < n then bit (10 * i + j) else 0

end SinsemillaHash

end Halo2.Gadgets.Ecc.CompleteCurve
