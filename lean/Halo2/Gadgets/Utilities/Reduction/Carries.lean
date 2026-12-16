module

public import Halo2.Gadgets.Utilities.Lemmas

/-!
# The reduction chip: integer equalities with carries

`Carries` is `enforce_rows`, a part of every instruction of `ReductionConfig` but
`base_from_words` and `require_nonzero`: an equality of two integers given by limbs,
checked limb by limb with a carry between consecutive rows, under the gate
`integer equality with carries`. Row `i` adds an addend limb and a sum of products to
the carry into the row, and equates the result to a target limb plus `2 ^ 64` times the
carry out of the row. The first carry and the last are zero, and every other carry is
range-checked to 67 bits, so that each row is an equality of integers and not only of
field elements. `Carries.sound` (`Halo2/Gadgets/Utilities/Reduction/Sound.lean`) is the
equality of integers, and `Carries.assignment_constraints`
(`Halo2/Gadgets/Utilities/Reduction/Assignment.lean`) its converse.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace Carries

/-- The constraints of `enforce_rows` on `n` rows, over the sum of products `prod`, the
addend, the target, and the carry of each row: the gate `integer equality with carries`
on every row, the first carry and the last constrained to zero, and the range check of
every other carry. -/
structure Constraints (n : ℕ) (prod addend target carry : ℕ → Fp) : Prop where
  first : carry 0 = 0
  step : ∀ i < n,
    carry i + addend i - target i - carry (i + 1) * ((2 ^ 64 : ℕ) : Fp) + prod i = 0
  last : carry n = 0
  range : ∀ i < n, Below (2 ^ 67) (carry (i + 1))

end Carries

end Halo2.Gadgets.Utilities.Reduction
