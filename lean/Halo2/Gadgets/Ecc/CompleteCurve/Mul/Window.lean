module

public import Halo2.Gadgets.Ecc.Basic

/-!
# Scalar multiplication over checked bits: the gate that selects a fixed-base window

`Window` is the gate `select a fixed-base window`, a part of `multiply`: an entry of a
table of sixteen points, as four bits say. The region fixes the coefficients of the two
polynomials in the four bits (`select`) that interpolate the coordinates of the table
(`Interpolates`). `Window.sound` (`Halo2/Gadgets/Ecc/CompleteCurve/Mul/Sound.lean`)
reads the entry that the bits of a digit select, and `Window.complete`
(`Halo2/Gadgets/Ecc/CompleteCurve/Mul/Assignment.lean`) is the converse.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace Window

/-- The product of the bit cells that a mask names. -/
def monomial (k : ℕ → Fp) (mask : ℕ) : Fp :=
  ∏ j ∈ Finset.range 4, if mask.testBit j then k j else 1

/-- The values at the bit cells `k` of the two polynomials whose coefficients are
`c`, one pair for each mask. -/
def select (c : ℕ → Fp × Fp) (k : ℕ → Fp) : Fp × Fp :=
  (∑ mask ∈ Finset.range 16, (c mask).1 * monomial k mask,
    ∑ mask ∈ Finset.range 16, (c mask).2 * monomial k mask)

/-- The gate `select a fixed-base window`, over the coefficients that the region
fixes, the four bit cells, and the cells of the selected point. -/
structure Constraints (c : ℕ → Fp × Fp) (k : ℕ → Fp) (s : Fp × Fp) : Prop where
  x : s.1 - (select c k).1 = 0
  y : s.2 - (select c k).2 = 0

/-- Bit `j` of the digit `d`, as a bit cell holds it. -/
def digitBits (d j : ℕ) : Fp := (((d.testBit j).toNat : ℕ) : Fp)

/-- The coefficients `c` interpolate the table `T`. -/
def Interpolates (c : ℕ → Fp × Fp) (T : ℕ → Fp × Fp) : Prop :=
  ∀ d < 16, select c (digitBits d) = T d

end Window

end Halo2.Gadgets.Ecc.CompleteCurve
