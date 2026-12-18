module

public import CompElliptic.Curves.PastaOrder
public import Halo2.Gadgets.Pasta.Curve

/-!
# The order of the Pallas group

Every point of the curve is annihilated by `q`: the group has `q` elements
(`Pallas.card_eq` of CompElliptic). One step of that proof, `Pallas.q_nsmul_Gpt`, is
by `native_decide`, so a theorem that uses `q_nsmul` depends on the axiom it adds.
-/

@[expose] public section

namespace Halo2.Gadgets.Pasta
open CompElliptic.Curves.Pasta

/-- `[q] P = 𝒪_ℙ` for every point `P`. -/
theorem q_nsmul (P : Point) : q • P = 0 := by
  have h : Nat.card Point • P = 0 := card_nsmul_eq_zero'
  rwa [Pallas.card_eq] at h

end Halo2.Gadgets.Pasta
