module

public import Halo2.Gadgets.Utilities.Reduction.Carries

/-!
# The reduction chip: limbs below a modulus

`Canonical` is the check, a part of `reduce` and of `require_base_words`, that four limbs
encode an integer below a modulus `m`: a range-checked complement `c` with
`r + c = m - 1` as integers. `Canonical.sound`
(`Halo2/Gadgets/Utilities/Reduction/Sound.lean`) is the bound, and `Canonical.complete`
(`Halo2/Gadgets/Utilities/Reduction/Assignment.lean`) its converse.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace Canonical

/-- The constraints of the canonicity check of the limbs `r`, over the complement limbs
`c`, the limbs `max` of the modulus less one, and the carries: the range checks of the
complement, and the rows `r i + c i = max i` of `enforce_rows`. -/
structure Constraints (r c max carry : ℕ → Fp) : Prop where
  c_range : ∀ i < 4, Below (2 ^ 64) (c i)
  rows : Carries.Constraints 4 r c max carry

end Canonical

end Halo2.Gadgets.Utilities.Reduction
