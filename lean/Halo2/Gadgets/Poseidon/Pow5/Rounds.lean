module

public import Halo2.Gadgets.Poseidon.Pow5.Gates

/-!
# The Pow5 chip: the permutation, round by round

`rounds n` is the first `n` rounds of the permutation of the specification
`Halo2.Gadgets.Poseidon`, which both directions of the proofs about a "permute state"
region use: the row that holds the state after `n` rounds is stated with it.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta

/-- The first `n` rounds of the permutation. -/
def rounds (n : ℕ) (s : State) : State :=
  ((List.finRange 64).take n).foldl (fun s i => round i s) s

/-- No rounds leave the state as it is. -/
theorem rounds_zero (s : State) : rounds 0 s = s := rfl

/-- One more round. -/
theorem rounds_succ {n : ℕ} (h : n < 64) (s : State) :
    rounds (n + 1) s = round ⟨n, h⟩ (rounds n s) := by
  unfold rounds
  rw [List.take_add_one, List.foldl_append]
  simp [h]

/-- The permutation is all 64 rounds. -/
theorem permute_eq_rounds (s : State) : permute s = rounds 64 s := by
  unfold permute rounds
  rw [List.take_of_length_le (by simp)]

end Halo2.Gadgets.Poseidon
