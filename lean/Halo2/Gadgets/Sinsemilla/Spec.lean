module

public import Halo2.Gadgets.Ecc.Spec
public import Halo2.Gadgets.Utilities.Bits

/-!
# Sinsemilla

`SinsemillaHashToPoint` and `SinsemillaCommit` as the Zcash protocol specification
defines them (§ 5.4.1.9 and § 5.4.8.4), with `none` for `⊥`. Hashing to the curve
is not defined here, so the generators are arguments: `S` gives `S(j)` for a
10-bit `j`, `Q` is `Q(D)` for the domain of a hash, and `R` is the randomness base
of a commitment.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- The message as 10-bit integers. A final short chunk is as if padded with zeros. -/
def chunks (M : List Bool) : List ℕ := (M.toChunks 10).map lebs2ip

/-- `SinsemillaHashToPoint`, given the generators `S` and `Q(D)`. -/
def hashToPoint (S : ℕ → Point) (Q : Point) (M : List Bool) : Option Point :=
  (chunks M).foldl (fun acc m => incompleteAdd (incompleteAdd acc (some (S m))) acc) (some Q)

/-- `SinsemillaCommit_r`, given `S`, `Q(D ‖ "-M")`, and `GroupHash^ℙ(D ‖ "-r", "")`. -/
def commit (S : ℕ → Point) (Q R : Point) (r : ℕ) (M : List Bool) : Option Point :=
  (hashToPoint S Q M).map (· + r • R)

end Halo2.Gadgets.Sinsemilla
