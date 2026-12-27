module

/-!
# The definitions a transcription is stated with

Every module that `halo2_proofs::dev::lean` renders imports this one, and it holds
only what a rendered module refers to. It imports nothing. The tactic `each_field`,
for proving something from a transcription, is in `Halo2.Proofs.Reading`.
-/

@[expose] public section

namespace Halo2

/-- The cells of one region, by column and by offset within the region. -/
structure Region (F : Type) where
  advice : Nat → Int → F
  fixed : Nat → Int → F

/-- Every proposition in the list holds. A lookup argument is stated with it. -/
def All (ps : List Prop) : Prop := ps.foldr And True

/-- The polynomial `x * (1 - x) * ... * (m - x)`. -/
def rangeProduct {F : Type} [Sub F] [Mul F] [NatCast F] (x : F) : Nat → F
  | 0 => x
  | m + 1 => rangeProduct x m * (((m + 1 : Nat) : F) - x)

/-- The range check `x * (1 - x) * ... * (n - 1 - x) = 0`. In a field it holds
exactly when `x` is one of `0, ..., n - 1`. -/
def InRange {F : Type} [Sub F] [Mul F] [NatCast F] (n : Nat) (x : F) : Prop :=
  rangeProduct x (n - 1) = ((0 : Nat) : F)

/-- The Boolean check `x * (1 - x) = 0`. In a field it holds exactly when `x` is
`0` or `1`. -/
def IsBool {F : Type} [Sub F] [Mul F] [NatCast F] (x : F) : Prop :=
  x * (((1 : Nat) : F) - x) = ((0 : Nat) : F)

/-- The value of each selector at an offset where exactly the selectors `on` are enabled. -/
def enabled {F : Type} [NatCast F] (on : List Nat) (selector : Nat) : F :=
  ((if selector ∈ on then 1 else 0 : Nat) : F)

end Halo2
