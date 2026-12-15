module

public import Halo2.Gadgets.Pasta.Curve

/-!
# Running-sum decomposition: the definitions of its statements

The definitions that `Decompose.Contract` of `Halo2.Gadgets.Utilities.RunningSum` is
stated with: the number with given digits in a radix (`value`), and the window of a
running sum as a number (`window`), and the running sum of an element (`sums`),
which `Decompose.complete` is stated with. This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.RunningSum
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The number whose `m` digits in radix `b`, least significant first, are
`d s, …, d (s + m - 1)`. -/
def value (b : ℕ) (d : ℕ → ℕ) : ℕ → ℕ → ℕ
  | 0, _ => 0
  | m + 1, s => d s + b * value b d m (s + 1)

/-- The window `k_i = z_i - 2^w * z_{i+1}` of a running sum, as the canonical
representative of that field element. -/
def window (w : ℕ) (z : ℕ → Fp) (i : ℕ) : ℕ := (z i - z (i + 1) * ((2 ^ w : ℕ) : Fp)).val

/-- The running sum of `x` in windows of `w` bits, as the chips assign it: the cell
`z_i` holds the canonical representative of `x` without its `i` lowest windows. -/
def sums (w : ℕ) (x : Fp) (i : ℕ) : Fp := ((x.val / (2 ^ w) ^ i : ℕ) : Fp)

end Halo2.Gadgets.Utilities.RunningSum
