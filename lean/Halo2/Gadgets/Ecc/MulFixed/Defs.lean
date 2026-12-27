module

public import Mathlib.Algebra.BigOperators.Intervals
public import Halo2.Gadgets.Ecc.Basic

/-!
# Fixed-base scalar multiplication: the definitions of its statements

The definitions that `Constraints` and `sound` of the three fixed-base scalar
multiplications (`Halo2.Gadgets.Ecc.MulFixed.FullWidth`, `BaseFieldElem`, and `Short`)
are stated with: what the argument needs of the fixed cells of a base
(`WindowTable`, over `offsetAcc`, `windowScalar`, and `interp`), and the constraints
of the rows and of the last addition in the form of the chip's gates (`Rows`,
`CompleteAdd`). `Halo2/Gadgets/Ecc/MulFixed/Common.lean` describes the windows. This
module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The window table of a base -/

/-- `Σ_{j < m} 2 * 8^j`, the sum of the offsets of the windows before window `m`. -/
def offsetAcc (m : ℕ) : ℤ := ∑ j ∈ Finset.range m, 2 * 8 ^ j

/-- The multiple of the base that window `w` contributes when its value is `k`, in a
multiplication whose last window is window `m`. -/
def windowScalar (m w k : ℕ) : ℤ :=
  if w < m then ((k : ℤ) + 2) * 8 ^ w else (k : ℤ) * 8 ^ w - offsetAcc m

/-- The polynomial with coefficients `c 0, …, c 7`, lowest degree first. -/
def interp (c : ℕ → Fp) (k : Fp) : Fp := ∑ j ∈ Finset.range 8, c j * k ^ j

/-- What the gadget needs of its fixed cells for the base `B`, when its last window
is window `m`: `coeff w j` is the coefficient of degree `j` in the row of window `w`,
and `z w` is the row's `z`. -/
structure WindowTable (m : ℕ) (B : Point) (coeff : ℕ → ℕ → Fp) (z : ℕ → Fp) : Prop where
  /-- The polynomial of a row interpolates the `x`-coordinates of its window. -/
  x : ∀ w : ℕ, w ≤ m → ∀ k : ℕ, k < 8 →
    interp (coeff w) (k : Fp) = (coords (windowScalar m w k • B)).1
  /-- `y + z` is a square for each point of a window. -/
  square : ∀ w : ℕ, w ≤ m → ∀ k : ℕ, k < 8 →
    IsSquare ((coords (windowScalar m w k • B)).2 + z w)
  /-- `-y + z` is not a square for any point of a window. -/
  nonsquare : ∀ w : ℕ, w ≤ m → ∀ k : ℕ, k < 8 →
    ¬IsSquare (-(coords (windowScalar m w k • B)).2 + z w)

/-! ## The constraints of the rows -/

/-- The constraints on the rows of a fixed-base multiplication whose last window is
window `m`, for the fixed cells `coeff` and `zt` of its window table. Row `w` holds
the window `k w`, the point `(x w, y w)` of the window, the witness `u w` of the sign
of `y w`, and the accumulator `(ax w, ay w)`.

These are the polynomials of `Config::coords_check` in `ecc/chip/mul_fixed.rs` on
every row, and of the gate `incomplete addition` (`ecc/chip/add_incomplete.rs`) on rows
`1` to `m - 1`, with the copy that starts the accumulator as the point of window `0`. -/
structure Rows (m : ℕ) (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp) (k x y u ax ay : ℕ → Fp) :
    Prop where
  /-- "check x": the `x`-coordinate is the row's polynomial at the window. -/
  checkX : ∀ w ≤ m, interp (coeff w) (k w) = x w
  /-- "check y": `y + z` is the square of `u`. -/
  checkY : ∀ w ≤ m, u w * u w - y w - zt w = 0
  /-- "on-curve": the point is on the curve. -/
  onCurve : ∀ w ≤ m, y w * y w - x w * x w * x w - 5 = 0
  /-- The accumulator starts as the point of window `0`. -/
  init : ax 1 = x 0 ∧ ay 1 = y 0
  /-- The `x`-coordinate of the incomplete addition of row `w`. -/
  addX : ∀ w, 1 ≤ w → w < m →
    (ax (w + 1) + ax w + x w) * (x w - ax w) * (x w - ax w)
      - (y w - ay w) * (y w - ay w) = 0
  /-- The `y`-coordinate of the incomplete addition of row `w`. -/
  addY : ∀ w, 1 ≤ w → w < m →
    (ay (w + 1) + ay w) * (x w - ax w) - (y w - ay w) * (ax w - ax (w + 1)) = 0

/-- The constraints of the gate `complete addition` (`ecc/chip/add.rs`), which adds
the point of the last window to the accumulator. -/
structure CompleteAdd (x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r : Fp) : Prop where
  h1 : (x_q - x_p) * ((x_q - x_p) * lam - (y_q - y_p)) = 0
  h2 : (1 - (x_q - x_p) * alpha) * (2 * y_p * lam - 3 * (x_p * x_p)) = 0
  h3a : x_p * x_q * (x_q - x_p) * (lam * lam - x_p - x_q - x_r) = 0
  h3b : x_p * x_q * (x_q - x_p) * (lam * (x_p - x_r) - y_p - y_r) = 0
  h3c : x_p * x_q * (y_q + y_p) * (lam * lam - x_p - x_q - x_r) = 0
  h3d : x_p * x_q * (y_q + y_p) * (lam * (x_p - x_r) - y_p - y_r) = 0
  h4a : (1 - x_p * beta) * (x_r - x_q) = 0
  h4b : (1 - x_p * beta) * (y_r - y_q) = 0
  h5a : (1 - x_q * gamma) * (x_r - x_p) = 0
  h5b : (1 - x_q * gamma) * (y_r - y_p) = 0
  h6a : (1 - (x_q - x_p) * alpha - (y_q + y_p) * delta) * x_r = 0
  h6b : (1 - (x_q - x_p) * alpha - (y_q + y_p) * delta) * y_r = 0

end Halo2.Gadgets.Ecc.MulFixed
