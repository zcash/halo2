module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Window
public import Halo2.Gadgets.Utilities.Reduction

/-!
# Scalar multiplication over checked bits: the definitions of its statements

The multiples of the generator that the windows of `multiply` hold (`Multiply.offset`,
`Multiply.windowScalar`) and that the accumulator holds once a window is added
(`Multiply.partialSum`), what the coefficients that the regions fix say of the generator
(`Multiply.WindowTable`), and the bit cells of a window (`Multiply.windowBit`). This
module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace Multiply

/-- What the table of the last window takes away, for a multiplication whose last
window is window `m`: the offsets of the windows below, when there are at most 64
windows. -/
def offset (m : ℕ) : ℤ := if m < 64 then ∑ j ∈ Finset.range m, 2 * 16 ^ j else 0

/-- The multiple of the generator at entry `d` of the table of window `w`. -/
def windowScalar (m w d : ℕ) : ℤ :=
  if m < 64 ∧ w < m then ((d : ℤ) + 2) * 16 ^ w else (d : ℤ) * 16 ^ w - offset m

/-- The multiple of the generator in the accumulator once the window `w` is added,
for the digits `d`. -/
def partialSum (m : ℕ) (d : ℕ → ℕ) (w : ℕ) : ℤ :=
  ∑ j ∈ Finset.range (w + 1), windowScalar m j (d j)

/-- The coefficients that the regions fix interpolate the tables of the generator
`G`, for a multiplication whose last window is window `m`. -/
def WindowTable (m : ℕ) (G : Point) (coeff : ℕ → ℕ → Fp × Fp) : Prop :=
  ∀ w ≤ m, Window.Interpolates (coeff w) fun d => coords (windowScalar m w d • G)

/-- The bit cell at position `j` of window `w`, for `n` bit cells: the cell of bit
`4 * w + j`, or zero past the last bit. -/
def windowBit (n : ℕ) (bit : ℕ → Fp) (w j : ℕ) : Fp :=
  if 4 * w + j < n then bit (4 * w + j) else 0

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
