module

public import Halo2.Gadgets.Pasta.Order
public meta import Lean.Elab.Command
public meta import Lean.Util.CollectAxioms

/-!
# The axioms that a theorem may depend on

`assert_axioms t₁ t₂ …` fails unless each theorem depends on no axiom other than the
three of Lean (`propext`, `Classical.choice`, and `Quot.sound`) and the one that
`native_decide` adds for `CompElliptic.Curves.Pasta.Pallas.q_nsmul_Gpt`. A `sorry`, a
declared `axiom`, and any other use of `native_decide` are each an axiom that it
rejects.
-/

public section

namespace Halo2.Proofs
open Lean Elab Command

/-- The declaration whose `native_decide` is permitted. -/
meta def nativeOwner : Name := `CompElliptic.Curves.Pasta.Pallas.q_nsmul_Gpt

/-- Whether a theorem may depend on the axiom `ax`. -/
meta def allowedAxiom (ax : Name) : Bool :=
  ax == ``propext || ax == ``Classical.choice || ax == ``Quot.sound ||
    (nativeOwner ++ `_native.native_decide).isPrefixOf (privateToUserName ax.eraseMacroScopes)

/-- Fails unless each of the theorems depends only on the permitted axioms. -/
elab "assert_axioms " ids:(ppSpace ident)+ : command => do
  for id in ids do
    let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
    let axioms ← liftCoreM <| collectAxioms name
    let rejected := axioms.filter (!allowedAxiom ·)
    unless rejected.isEmpty do
      throwErrorAt id "{name} depends on axioms that are not permitted: {rejected.toList}"

end Halo2.Proofs
