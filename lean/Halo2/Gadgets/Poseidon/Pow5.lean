module

public import Halo2.Gadgets.Poseidon.Pow5.Gates
public import Halo2.Gadgets.Poseidon.Pow5.Rounds
public import Halo2.Gadgets.Poseidon.Pow5.Sound
public import Halo2.Gadgets.Poseidon.Pow5.Assignment

/-!
# The Pow5 chip computes the Poseidon permutation and hash

What the `Pow5Chip` of `halo2_gadgets/src/poseidon/pow5.rs` establishes for the
instructions of `halo2_gadgets/src/poseidon.rs`, with the P128Pow5T3 specification
of width 3 and rate 2:

- `Permute`: `PoseidonInstructions::permute`, which the chip lays out as one
  "permute state" region of 37 rows. Rows 0 to 3 hold the "full round" gate, rows 4
  to 31 the "partial rounds" gate (two rounds a row), rows 32 to 35 the "full round"
  gate again, and row 36 holds the final state.
- `Hash`: `Hash::init` followed by `Hash::hash` for the domain `ConstantLength<2>`:
  `PoseidonSpongeInstructions::initial_state` loads the constant initial state,
  `add_input` adds the two message words to its rate part under the "pad-and-add"
  gate, `permute` permutes the result, and `get_output` reads word 0.

Each instruction has a `Contract` over its input and output cells, `Constraints`
over the values of the chip's columns by row, a proof that the constraints imply the
contract (`sound`), and a proof that for every input there are cells that satisfy
the constraints and hold the output (`complete`). `Constraints` is what the gates
state, so there is no separate `Gates`. The gates `Pow5.FullRound` and
`Pow5.PartialRounds` are in `Pow5/Gates.lean`, and the rounds of the permutation
(`rounds`) in `Pow5/Rounds.lean`. The lemmas of the proofs of `sound`, which compose
the permutation round by round, are in `Pow5/Sound.lean`, and the rows that the
permutation assigns (`Permute.assignment_constraints`) in `Pow5/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta

/-! ## The permutation -/

namespace Permute

/-- What `PoseidonInstructions::permute` provides: the output state is the
permutation of the input state. The roles are the three words of the `initial_state`
argument and the three words of the returned state. There is no precondition: any
three field elements are a state. -/
def Contract (initial0 initial1 initial2 output0 output1 output2 : Fp) : Prop :=
  (#v[output0, output1, output2] : State) = permute #v[initial0, initial1, initial2]

/-- The constraints of a "permute state" region, over the values of the chip's
columns by row of the region: the three `state` columns, the `partial_sbox` column,
and the fixed columns `rc_a` and `rc_b` of round constants. -/
structure Constraints
    (state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp) : Prop where
  /-- Rows 0 to 3 hold the "full round" gate. -/
  first_full : ∀ k, k < 4 →
    Pow5.FullRound (state0 k) (state1 k) (state2 k) (rcA0 k) (rcA1 k) (rcA2 k)
      (state0 (k + 1)) (state1 (k + 1)) (state2 (k + 1))
  /-- Row `k` of the first four holds the constants of round `k`. -/
  first_full_rc : ∀ k (h : k < 4), #v[rcA0 k, rcA1 k, rcA2 k] = roundConstants[k]
  /-- Rows 4 to 31 hold the "partial rounds" gate. -/
  partial_rounds : ∀ j, j < 28 →
    Pow5.PartialRounds (state0 (4 + j)) (state1 (4 + j)) (state2 (4 + j)) (partialSbox (4 + j))
      (rcA0 (4 + j)) (rcA1 (4 + j)) (rcA2 (4 + j)) (rcB0 (4 + j)) (rcB1 (4 + j)) (rcB2 (4 + j))
      (state0 (4 + j + 1)) (state1 (4 + j + 1)) (state2 (4 + j + 1))
  /-- Row `4 + j` holds the constants of round `4 + 2 j` in `rc_a`. -/
  partial_rounds_rc_a : ∀ j (h : j < 28),
    #v[rcA0 (4 + j), rcA1 (4 + j), rcA2 (4 + j)] = roundConstants[4 + 2 * j]
  /-- Row `4 + j` holds the constants of round `5 + 2 j` in `rc_b`. -/
  partial_rounds_rc_b : ∀ j (h : j < 28),
    #v[rcB0 (4 + j), rcB1 (4 + j), rcB2 (4 + j)] = roundConstants[4 + 2 * j + 1]
  /-- Rows 32 to 35 hold the "full round" gate. -/
  last_full : ∀ j, j < 4 →
    Pow5.FullRound (state0 (32 + j)) (state1 (32 + j)) (state2 (32 + j))
      (rcA0 (32 + j)) (rcA1 (32 + j)) (rcA2 (32 + j))
      (state0 (32 + j + 1)) (state1 (32 + j + 1)) (state2 (32 + j + 1))
  /-- Row `32 + j` holds the constants of round `60 + j`. -/
  last_full_rc : ∀ j (h : j < 4),
    #v[rcA0 (32 + j), rcA1 (32 + j), rcA2 (32 + j)] = roundConstants[60 + j]

/-- The last row of a "permute state" region holds the permutation of its first. -/
theorem sound {state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp}
    (h : Constraints state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) :
    Contract (state0 0) (state1 0) (state2 0) (state0 36) (state1 36) (state2 36) :=
  (state_last h.first_full h.first_full_rc h.partial_rounds h.partial_rounds_rc_a
    h.partial_rounds_rc_b h.last_full h.last_full_rc 4 (le_refl 4)).trans
    (permute_eq_rounds _).symm

/-- The rows that `Pow5Chip::permute` assigns for an initial state `s` satisfy the
constraints of a "permute state" region: the states `rowState s`, the S-box outputs
`rowSbox s`, and the round constants `rowRc` and `rowRcB` of
`Pow5/Assignment.lean`. -/
theorem assignment_constraints (s : State) :
    Constraints (fun k => (rowState s k)[0]) (fun k => (rowState s k)[1])
      (fun k => (rowState s k)[2]) (rowSbox s) (fun k => (rowRc k)[0]) (fun k => (rowRc k)[1])
      (fun k => (rowRc k)[2]) (fun k => (rowRcB k)[0]) (fun k => (rowRcB k)[1])
      (fun k => (rowRcB k)[2]) :=
  ⟨row_first_full s, row_first_full_rc, row_partial_rounds s, row_partial_rounds_rc_a,
    row_partial_rounds_rc_b, row_last_full s, row_last_full_rc⟩

/-- For every initial state there are rows of a "permute state" region that satisfy
its constraints, start at that state, and end at its permutation: those of
`assignment_constraints`. There is no exceptional input. -/
theorem complete {initial0 initial1 initial2 output0 output1 output2 : Fp}
    (h : Contract initial0 initial1 initial2 output0 output1 output2) :
    ∃ state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp,
      Constraints state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 ∧
      (state0 0 = initial0 ∧ state1 0 = initial1 ∧ state2 0 = initial2) ∧
      (state0 36 = output0 ∧ state1 36 = output1 ∧ state2 36 = output2) := by
  let s : State := #v[initial0, initial1, initial2]
  have e : rowState s 36 = #v[output0, output1, output2] := (rowState_last s).trans h.symm
  exact ⟨_, _, _, _, _, _, _, _, _, _, assignment_constraints s,
    ⟨rfl, rfl, rfl⟩, ⟨congrArg (·[0]) e, congrArg (·[1]) e, congrArg (·[2]) e⟩⟩

end Permute

/-! ## The hash of two field elements -/

namespace Pow5

/-- The "pad-and-add" gate for a message of two words, which fills the rate with no
padding: `s` is the state before, `i` the two input words, and `o` the state after.
The capacity word has no input. -/
structure PadAndAdd (s0 s1 s2 i0 i1 o0 o1 o2 : Fp) : Prop where
  /-- Word 0 of the rate. -/
  add0 : s0 + i0 - o0 = 0
  /-- Word 1 of the rate. -/
  add1 : s1 + i1 - o1 = 0
  /-- The capacity word. -/
  capacity : s2 - o2 = 0

end Pow5

namespace Hash

/-- What `Hash::hash` provides for the domain `ConstantLength<2>`: the output is the
hash of the two message words. The roles are the two cells of the `message` argument
and the returned cell. There is no precondition: any two field elements are a
message. -/
def Contract (message0 message1 output : Fp) : Prop :=
  output = hash message0 message1

/-- The constraints of one hash of two words: the constants of the "initial state"
region, the "pad-and-add" gate of the "add input" region, which takes the initial
state and the message to the first row of the "permute state" region, and the
constraints of that region. -/
structure Constraints (message0 message1 initial0 initial1 initial2 : Fp)
    (state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp) : Prop where
  /-- Word 0 of the initial state is the constant 0. -/
  initial0_eq : initial0 = 0
  /-- Word 1 of the initial state is the constant 0. -/
  initial1_eq : initial1 = 0
  /-- The capacity word of the initial state is the constant `2^65`, which encodes
  the input length 2. -/
  initial2_eq : initial2 = ((2 ^ 65 : ℕ) : Fp)
  /-- The message is added to the rate part of the initial state. -/
  pad_and_add : Pow5.PadAndAdd initial0 initial1 initial2 message0 message1
    (state0 0) (state1 0) (state2 0)
  /-- The state with the message added is permuted. -/
  permute : Permute.Constraints state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2

/-- Word 0 of the last row of the "permute state" region is the hash of the message. -/
theorem sound {message0 message1 initial0 initial1 initial2 : Fp}
    {state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp}
    (h : Constraints message0 message1 initial0 initial1 initial2
      state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) :
    Contract message0 message1 (state0 36) := by
  have p : (#v[state0 36, state1 36, state2 36] : State) =
      Poseidon.permute #v[state0 0, state1 0, state2 0] := Permute.sound h.permute
  have e0 : state0 0 = message0 := by
    have g := h.pad_and_add.add0
    rw [h.initial0_eq, zero_add, sub_eq_zero] at g
    exact g.symm
  have e1 : state1 0 = message1 := by
    have g := h.pad_and_add.add1
    rw [h.initial1_eq, zero_add, sub_eq_zero] at g
    exact g.symm
  have e2 : state2 0 = ((2 * 2 ^ 64 : ℕ) : Fp) := by
    have g := h.pad_and_add.capacity
    rw [h.initial2_eq, sub_eq_zero] at g
    exact g.symm
  rw [e0, e1, e2] at p
  rw [Contract, hash, ← p]
  rfl

/-- For every message of two words there are cells of the three regions of a hash
that satisfy its constraints and whose output cell holds the hash. There is no
exceptional input. -/
theorem complete {message0 message1 output : Fp} (h : Contract message0 message1 output) :
    ∃ (initial0 initial1 initial2 : Fp)
      (state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp),
      Constraints message0 message1 initial0 initial1 initial2
        state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 ∧
      state0 36 = output := by
  let t : State := Poseidon.permute #v[message0, message1, ((2 ^ 65 : ℕ) : Fp)]
  obtain ⟨state0, state1, state2, partialSbox, rcA0, rcA1, rcA2, rcB0, rcB1, rcB2, hc,
      ⟨e0, e1, e2⟩, ⟨o0, -, -⟩⟩ :=
    Permute.complete (initial0 := message0) (initial1 := message1)
      (initial2 := ((2 ^ 65 : ℕ) : Fp)) (output0 := t[0]) (output1 := t[1]) (output2 := t[2])
      (Pow5.vector3_eta t).symm
  refine ⟨0, 0, ((2 ^ 65 : ℕ) : Fp), state0, state1, state2, partialSbox, rcA0, rcA1, rcA2,
    rcB0, rcB1, rcB2, ⟨rfl, rfl, rfl, ⟨?_, ?_, ?_⟩, hc⟩, o0.trans h.symm⟩
  · rw [e0, zero_add, sub_self]
  · rw [e1, zero_add, sub_self]
  · rw [e2, sub_self]

end Hash

end Halo2.Gadgets.Poseidon
