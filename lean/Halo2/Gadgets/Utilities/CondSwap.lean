module

public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Conditional swap and multiplexer

`CondSwapChip` (`halo2_gadgets/src/utilities/cond_swap.rs`) has one gate,
`a' = b ⋅ swap + a ⋅ (1-swap)`, over the cells `a`, `b`, `swap`, `a_swapped`, and
`b_swapped` of one row. Its instruction `swap` copies in `a`, witnesses `b` and
the flag, and returns the pair in order or swapped; its instruction `mux` copies
in `left`, `right`, and `choice` and returns one of the two.

What the chip establishes: the flag is a bit, and the outputs are the inputs in
the order the flag selects. The flag of `swap` and the value `b` are witnessed in
the region, so a caller that needs them to be particular values must constrain
the returned cells.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.CondSwap
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace Swap

/-- What `swap` provides, over the pair `(a, b)`, the flag `swap`, and the
returned pair `(a_swapped, b_swapped)`: the flag is a bit, and the returned pair
is `(a, b)` when it is `0` and `(b, a)` when it is `1`. -/
def Contract (a b swap a_swapped b_swapped : Fp) : Prop :=
  (swap = 0 ∧ a_swapped = a ∧ b_swapped = b) ∨ (swap = 1 ∧ a_swapped = b ∧ b_swapped = a)

/-- The gate `a' = b ⋅ swap + a ⋅ (1-swap)`. -/
structure Constraints (a b swap a_swapped b_swapped : Fp) : Prop where
  /-- `a_swapped` is `b` when swapping and `a` otherwise. -/
  a_check : a_swapped - (swap * b + (1 - swap) * a) = 0
  /-- `b_swapped` is `a` when swapping and `b` otherwise. -/
  b_check : b_swapped - (swap * a + (1 - swap) * b) = 0
  /-- The flag satisfies the Boolean check. -/
  swap_is_bool : IsBool swap

/-- The gate of the conditional swap establishes the contract of `swap`. -/
theorem sound {a b swap a_swapped b_swapped : Fp}
    (h : Constraints a b swap a_swapped b_swapped) : Contract a b swap a_swapped b_swapped := by
  rcases eq_zero_or_one_of_isBool h.swap_is_bool with hs | hs
  · refine Or.inl ⟨hs, ?_, ?_⟩
    · linear_combination h.a_check + (b - a) * hs
    · linear_combination h.b_check + (a - b) * hs
  · refine Or.inr ⟨hs, ?_, ?_⟩
    · linear_combination h.a_check + (b - a) * (hs)
    · linear_combination h.b_check + (a - b) * (hs)

/-- A flag that is a bit, with the pair returned in the order it selects, satisfies
the gate of the conditional swap. -/
theorem complete {a b swap a_swapped b_swapped : Fp}
    (h : Contract a b swap a_swapped b_swapped) : Constraints a b swap a_swapped b_swapped := by
  rcases h with ⟨rfl, rfl, rfl⟩ | ⟨rfl, rfl, rfl⟩
  · exact ⟨by ring, by ring, isBool_iff.mpr (Or.inl rfl)⟩
  · exact ⟨by ring, by ring, isBool_iff.mpr (Or.inr rfl)⟩

/-- The gate of the conditional swap holds exactly when the contract of `swap` does. -/
theorem constraints_iff {a b swap a_swapped b_swapped : Fp} :
    Constraints a b swap a_swapped b_swapped ↔ Contract a b swap a_swapped b_swapped :=
  ⟨sound, complete⟩

/-- The returned pair, as a function of the flag. -/
theorem Contract.pair_eq {a b swap a_swapped b_swapped : Fp}
    (h : Contract a b swap a_swapped b_swapped) :
    (a_swapped, b_swapped) = if swap = 0 then (a, b) else (b, a) := by
  rcases h with ⟨hs, ha, hb⟩ | ⟨hs, ha, hb⟩
  · rw [ite_eq_left hs, ha, hb]
  · rw [ite_eq_right (by rw [hs]; exact one_ne_zero), ha, hb]

end Swap

namespace Mux

/-- What `mux` provides, over `choice`, `left`, `right`, and the returned cell
`out`: the choice is a bit, and the returned cell is `left` when it is `0` and
`right` when it is `1`. -/
def Contract (choice left right out : Fp) : Prop :=
  (choice = 0 ∧ out = left) ∨ (choice = 1 ∧ out = right)

/-- The constraints of `mux`: the gate of the conditional swap, with `left`,
`right`, and `choice` in the cells of `a`, `b`, and `swap`, the returned cell in
that of `a_swapped`, and some value in that of `b_swapped`. -/
def Constraints (choice left right out : Fp) : Prop :=
  ∃ other : Fp, Swap.Constraints left right choice out other

/-- The gate of the conditional swap establishes the contract of `mux`. -/
theorem sound {choice left right out : Fp} (h : Constraints choice left right out) :
    Contract choice left right out := by
  obtain ⟨other, h⟩ := h
  rcases Swap.sound h with ⟨hs, ha, -⟩ | ⟨hs, ha, -⟩
  · exact Or.inl ⟨hs, ha⟩
  · exact Or.inr ⟨hs, ha⟩

/-- A choice that is a bit, with the input it selects returned, satisfies the
constraints of `mux`: the cell of `b_swapped` holds the other input. -/
theorem complete {choice left right out : Fp} (h : Contract choice left right out) :
    Constraints choice left right out := by
  rcases h with ⟨hc, ho⟩ | ⟨hc, ho⟩
  · exact ⟨right, Swap.complete (Or.inl ⟨hc, ho, rfl⟩)⟩
  · exact ⟨left, Swap.complete (Or.inr ⟨hc, ho, rfl⟩)⟩

/-- The constraints of `mux` hold exactly when its contract does. -/
theorem constraints_iff {choice left right out : Fp} :
    Constraints choice left right out ↔ Contract choice left right out :=
  ⟨sound, complete⟩

end Mux

end Halo2.Gadgets.Utilities.CondSwap
