module

public import Halo2.Gadgets.Poseidon.Constants

/-!
# The Poseidon hash that the Pow5 chip computes

The P128Pow5T3 instance of Poseidon over the Pallas base field, as `halo2_poseidon`
specifies it (`P128Pow5T3` in `halo2_poseidon/src/p128pow5t3.rs`, `permute` and
`Hash` in `halo2_poseidon/src/lib.rs`): width 3, rate 2, S-box `x ↦ x^5`, 8 full
rounds, and 56 partial rounds. `permute` is the permutation, and `hash` is the
sponge over it for the domain `ConstantLength<2>`. These are the operations that
the instructions of `halo2_gadgets/src/poseidon.rs` provide in a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta

/-- The state of the permutation. -/
abbrev State := Vector Fp 3

/-- The S-box. -/
def sbox (x : Fp) : Fp := x ^ 5

/-- Multiplication of the state by the MDS matrix. -/
def mix (s : State) : State :=
  Vector.ofFn fun i : Fin 3 => mds[i][0] * s[0] + mds[i][1] * s[1] + mds[i][2] * s[2]

/-- A full round: add the round constants, apply the S-box to every word, and mix. -/
def fullRound (rc : Vector Fp 3) (s : State) : State :=
  mix #v[sbox (s[0] + rc[0]), sbox (s[1] + rc[1]), sbox (s[2] + rc[2])]

/-- A partial round: add the round constants, apply the S-box to the first word,
and mix. -/
def partialRound (rc : Vector Fp 3) (s : State) : State :=
  mix #v[sbox (s[0] + rc[0]), s[1] + rc[1], s[2] + rc[2]]

/-- Round `i` of the permutation: full for the first and the last four rounds. -/
def round (i : Fin 64) (s : State) : State :=
  if i.val < 4 ∨ 60 ≤ i.val then fullRound roundConstants[i] s else partialRound roundConstants[i] s

/-- The permutation: the 64 rounds in order. -/
def permute (s : State) : State :=
  (List.finRange 64).foldl (fun s i => round i s) s

/-- The hash of two field elements to one, for the domain `ConstantLength<2>`: a
sponge with the capacity word set to `2 · 2^64` for the input length 2, one
absorption, and one squeeze. -/
def hash (x y : Fp) : Fp :=
  (permute #v[x, y, ((2 * 2 ^ 64 : ℕ) : Fp)])[0]

end Halo2.Gadgets.Poseidon
