module

public import Halo2.Gadgets.Utilities.Lemmas

/-!
# The reduction chip: the definitions of its statements

What the instructions of `ReductionConfig` (`halo2_gadgets/src/utilities/reduction.rs`)
are stated with. A value is held as radix-2^64 limbs, least significant first: `value n w`
is the integer that the `n` limbs `w` encode, `word x i` is limb `i` of the integer `x`,
and `Limbs n x w` says that the cells `x` hold the limbs `w`. `Bits.ofBits` is the
integer of a sequence of bits, and `Reduce.products` the rows of a long multiplication
of limbs. This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The integer that the `n` radix-2^64 limbs `w` encode, least significant first. -/
def value (n : ℕ) (w : ℕ → ℕ) : ℕ := ∑ i ∈ Finset.range n, w i * 2 ^ (64 * i)

/-- Limb `i` of an integer. -/
def word (x i : ℕ) : ℕ := x / 2 ^ (64 * i) % 2 ^ 64

/-- The cells `x` hold the `n` limbs `w`, each below `2 ^ 64`. -/
def Limbs (n : ℕ) (x : ℕ → Fp) (w : ℕ → ℕ) : Prop :=
  ∀ i < n, x i = (w i : Fp) ∧ w i < 2 ^ 64

namespace Bits

/-- The integer whose bit `i` is `b i`, for `i` below `width`. -/
def ofBits (width : ℕ) (b : ℕ → Bool) : ℕ := ∑ i ∈ Finset.range width, (b i).toNat * 2 ^ i

end Bits

namespace Reduce

/-- The sum of the products of row `i` of the long multiplication of the quotient limbs
`q` by the modulus limbs `m`. -/
def products {R : Type} [Semiring R] (q m : ℕ → R) (i : ℕ) : R :=
  ∑ j ∈ Finset.range 4, if j ≤ i ∧ i - j < 5 then q (i - j) * m j else 0

end Reduce

end Halo2.Gadgets.Utilities.Reduction
