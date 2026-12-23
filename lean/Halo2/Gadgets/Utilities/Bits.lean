module

public import Mathlib.Data.Nat.Bitwise

/-!
# Bit sequences

The two conversions between integers and bit sequences that the Zcash protocol
specification defines in § 5.1, which the gadgets' specifications are stated with.
-/

@[expose] public section

namespace Halo2.Gadgets

/-- `I2LEBSP_ℓ(n)`: the `ℓ` low bits of `n`, least significant first. -/
def i2lebsp (ℓ n : ℕ) : List Bool := (List.range ℓ).map n.testBit

/-- `LEBS2IP`: the integer that a sequence of bits denotes, least significant first. -/
def lebs2ip (bits : List Bool) : ℕ := bits.foldr (fun b n => b.toNat + 2 * n) 0

end Halo2.Gadgets
