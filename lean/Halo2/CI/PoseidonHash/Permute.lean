module

import Mathlib.Tactic.IntervalCases
public import Halo2.CI.PoseidonHash.Transcription
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Poseidon.Pow5

/-!
# The `PoseidonHash` fixture computes the Poseidon permutation

The check of `Halo2.Gadgets.Poseidon.Permute` against the "permute state" shape of the
fixture, which is the region that `PoseidonInstructions::permute` of the `Pow5Chip` lays
out (`halo2_gadgets/src/poseidon/pow5.rs`): the rows of the shape satisfy the constraints
of the instruction, so that its last state is the permutation of its first.

The two gates of the chip are gates of `Halo2.Gadgets.Poseidon.Pow5` at any offset
(`fullRound_of_gate`, `partialRounds_of_gate`). `permute_constraints` reads each row's
gate from the field `«<gate> @ <offset>»` of the shape, and each round's constants from
the fields `«round_<round> rc_<word>»`, which the shape names after the round and not
after the row: rows 0 to 3 hold the constants of rounds 0 to 3, row `4 + j` of the 28
rows of partial rounds holds those of round `4 + 2 j` in `rc_a` and of round `5 + 2 j`
in `rc_b`, and rows 32 to 35 hold those of rounds 60 to 63. Each run of fields is read
with `each_field`.
-/

@[expose] public section

namespace Halo2.CI.PoseidonHash
open Halo2 Halo2.Gadgets Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta (Fp)

variable {r : Region Fp}

/-- The "full round" gate at an offset is the gate of the library over the state and
`rc_a` cells of that offset and the state cells of the next. -/
theorem fullRound_of_gate {o : ℤ} (g : Gate.«full round» r o) :
    Pow5.FullRound (r.advice 0 o) (r.advice 1 o) (r.advice 2 o)
      (r.fixed 0 o) (r.fixed 1 o) (r.fixed 2 o)
      (r.advice 0 (o + 1)) (r.advice 1 (o + 1)) (r.advice 2 (o + 1)) :=
  ⟨g.«constraint», g.«constraint #1», g.«constraint #2»⟩

/-- The "partial rounds" gate at an offset is the gate of the library over the state,
`partial_sbox`, `rc_a`, and `rc_b` cells of that offset and the state cells of the
next. -/
theorem partialRounds_of_gate {o : ℤ} (g : Gate.«partial rounds» r o) :
    Pow5.PartialRounds (r.advice 0 o) (r.advice 1 o) (r.advice 2 o) (r.advice 3 o)
      (r.fixed 0 o) (r.fixed 1 o) (r.fixed 2 o) (r.fixed 3 o) (r.fixed 4 o) (r.fixed 5 o)
      (r.advice 0 (o + 1)) (r.advice 1 (o + 1)) (r.advice 2 (o + 1)) :=
  ⟨g.«constraint», g.«constraint #1», g.«constraint #2», g.«constraint #3»⟩

/-- The "permute state" shape satisfies the constraints of the permutation, with the
columns `state` (advice 0 to 2), `partial_sbox` (advice 3), `rc_a` (fixed 0 to 2), and
`rc_b` (fixed 3 to 5). -/
theorem permute_constraints (hs : Shape.«permute state» r) :
    Permute.Constraints
      (fun k => r.advice 0 k) (fun k => r.advice 1 k) (fun k => r.advice 2 k)
      (fun k => r.advice 3 k) (fun k => r.fixed 0 k) (fun k => r.fixed 1 k)
      (fun k => r.fixed 2 k) (fun k => r.fixed 3 k) (fun k => r.fixed 4 k)
      (fun k => r.fixed 5 k) where
  first_full := by
    intro k hk
    interval_cases k
    each_field g := hs "full round @ " 0 "" => exact fullRound_of_gate g
  first_full_rc := by
    intro k hk
    interval_cases k
    each_field c0 := hs "round_" 0 " rc_0", c1 := hs "round_" 0 " rc_1",
        c2 := hs "round_" 0 " rc_2" =>
      exact Pow5.rc_eq c0 c1 c2
  partial_rounds := by
    intro j hj
    interval_cases j
    each_field g := hs "partial rounds @ " 4 "" => exact partialRounds_of_gate g
  partial_rounds_rc_a := by
    intro j hj
    interval_cases j
    each_field c0 := hs "round_" 4 by 2 " rc_0", c1 := hs "round_" 4 by 2 " rc_1",
        c2 := hs "round_" 4 by 2 " rc_2" =>
      exact Pow5.rc_eq c0 c1 c2
  partial_rounds_rc_b := by
    intro j hj
    interval_cases j
    each_field c0 := hs "round_" 5 by 2 " rc_0", c1 := hs "round_" 5 by 2 " rc_1",
        c2 := hs "round_" 5 by 2 " rc_2" =>
      exact Pow5.rc_eq c0 c1 c2
  last_full := by
    intro j hj
    interval_cases j
    each_field g := hs "full round @ " 32 "" => exact fullRound_of_gate g
  last_full_rc := by
    intro j hj
    interval_cases j
    each_field c0 := hs "round_" 60 " rc_0", c1 := hs "round_" 60 " rc_1",
        c2 := hs "round_" 60 " rc_2" =>
      exact Pow5.rc_eq c0 c1 c2

/-- The contract of `permute` for the "permute state" shape: the state of its last row
is the permutation of the state of its first. -/
theorem permute_contract (hs : Shape.«permute state» r) :
    Permute.Contract (Cell.«permute state».«load state_0» r)
      (Cell.«permute state».«load state_1» r) (Cell.«permute state».«load state_2» r)
      (Cell.«permute state».«round_64 state_0» r) (Cell.«permute state».«round_64 state_1» r)
      (Cell.«permute state».«round_64 state_2» r) :=
  Permute.sound (permute_constraints hs)

end Halo2.CI.PoseidonHash
