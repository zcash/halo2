module

public import Halo2.Gadgets.Poseidon.Spec
import Mathlib.Tactic.LinearCombination

/-!
# The round gates of the Pow5 chip

The "full round" and "partial rounds" gates that `Pow5Chip::configure` creates in
`halo2_gadgets/src/poseidon/pow5.rs`, as predicates over the values of the cells of one
row and of the state of the next, with the rounds of the specification
`Halo2.Gadgets.Poseidon` on explicit state words, which both directions use. A "full
round" row computes one full round. A "partial rounds" row computes two partial
rounds: it names the S-box output of the first, and constrains the second through the
inverse of the MDS matrix, which `mix_of_inv` of `Pow5/Sound.lean` undoes with the
entries of the product `mds * mdsInv`. That the gates compute the rounds (`FullRound.sound` and
`PartialRounds.sound`) is in `Pow5/Sound.lean`, and that the rounds satisfy the gates
(`FullRound.of_state` and `PartialRounds.of_state`) in `Pow5/Assignment.lean`.

The gates name the entries of the MDS matrix and of its inverse as `mds[i][j]` and
`mdsInv[i][j]` of `Halo2/Gadgets/Poseidon/Constants.lean`. The polynomials of the chip
hold the same entries as numerals, and each entry unfolds to its numeral, so a
constraint of a transcription is a field of a gate here by definition.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon.Pow5
open Halo2.Gadgets.Pasta Halo2.Gadgets.Poseidon

/-- A vector of three elements is the vector of its elements. -/
theorem vector3_eta {α : Type} (v : Vector α 3) : v = #v[v[0], v[1], v[2]] := by
  apply Vector.ext
  intro i hi
  match i, hi with
  | 0, _ => rfl
  | 1, _ => rfl
  | 2, _ => rfl
  | n + 3, hn => exact absurd hn (by omega)

/-- Vectors of three elements are equal when their elements are. -/
theorem vector3_congr {α : Type} {a0 a1 a2 b0 b1 b2 : α} (h0 : a0 = b0) (h1 : a1 = b1)
    (h2 : a2 = b2) : (#v[a0, a1, a2] : Vector α 3) = #v[b0, b1, b2] := by
  subst h0 h1 h2
  rfl

/-! ## The rounds, on explicit state words -/

/-- The fifth power, as the gates multiply it out. -/
theorem pow5 (x : Fp) : x * x * (x * x) * x = x ^ 5 := by ring

/-- Multiplication by the MDS matrix, on explicit state words. -/
theorem mix_apply (x y z : Fp) :
    mix #v[x, y, z] = #v[
      x * mds[0][0] + y * mds[0][1] + z * mds[0][2],
      x * mds[1][0] + y * mds[1][1] + z * mds[1][2],
      x * mds[2][0] + y * mds[2][1] + z * mds[2][2]] := by
  have e : mix #v[x, y, z] = #v[
      mds[0][0] * x + mds[0][1] * y + mds[0][2] * z,
      mds[1][0] * x + mds[1][1] * y + mds[1][2] * z,
      mds[2][0] * x + mds[2][1] * y + mds[2][2] * z] := rfl
  rw [e]
  exact vector3_congr (by ring) (by ring) (by ring)

/-- A full round, on explicit state words and round constants. -/
theorem fullRound_apply (c0 c1 c2 a0 a1 a2 : Fp) :
    fullRound #v[c0, c1, c2] #v[a0, a1, a2] =
      mix #v[(a0 + c0) ^ 5, (a1 + c1) ^ 5, (a2 + c2) ^ 5] := rfl

/-- A partial round, on explicit state words and round constants. -/
theorem partialRound_apply (c0 c1 c2 a0 a1 a2 : Fp) :
    partialRound #v[c0, c1, c2] #v[a0, a1, a2] =
      mix #v[(a0 + c0) ^ 5, a1 + c1, a2 + c2] := rfl

/-! ## The gates -/

/-- The "full round" gate on one row: `a` is the state of the row, `c` its round
constants (`rc_a`), and `n` the state of the next row. -/
structure FullRound (a0 a1 a2 c0 c1 c2 n0 n1 n2 : Fp) : Prop where
  /-- Word 0 of the next state is row 0 of the MDS matrix applied to the S-box outputs. -/
  next0 : (a0 + c0) * (a0 + c0) * ((a0 + c0) * (a0 + c0)) * (a0 + c0) * mds[0][0] +
      (a1 + c1) * (a1 + c1) * ((a1 + c1) * (a1 + c1)) * (a1 + c1) * mds[0][1] +
      (a2 + c2) * (a2 + c2) * ((a2 + c2) * (a2 + c2)) * (a2 + c2) * mds[0][2] - n0 = 0
  /-- Word 1 of the next state is row 1 of the MDS matrix applied to the S-box outputs. -/
  next1 : (a0 + c0) * (a0 + c0) * ((a0 + c0) * (a0 + c0)) * (a0 + c0) * mds[1][0] +
      (a1 + c1) * (a1 + c1) * ((a1 + c1) * (a1 + c1)) * (a1 + c1) * mds[1][1] +
      (a2 + c2) * (a2 + c2) * ((a2 + c2) * (a2 + c2)) * (a2 + c2) * mds[1][2] - n1 = 0
  /-- Word 2 of the next state is row 2 of the MDS matrix applied to the S-box outputs. -/
  next2 : (a0 + c0) * (a0 + c0) * ((a0 + c0) * (a0 + c0)) * (a0 + c0) * mds[2][0] +
      (a1 + c1) * (a1 + c1) * ((a1 + c1) * (a1 + c1)) * (a1 + c1) * mds[2][1] +
      (a2 + c2) * (a2 + c2) * ((a2 + c2) * (a2 + c2)) * (a2 + c2) * mds[2][2] - n2 = 0

/-- The "partial rounds" gate on one row: `a` is the state of the row, `mid` its
`partial_sbox` cell, `c` the constants of the first round (`rc_a`), `d` those of the
second (`rc_b`), and `n` the state of the next row. -/
structure PartialRounds (a0 a1 a2 mid c0 c1 c2 d0 d1 d2 n0 n1 n2 : Fp) : Prop where
  /-- The `partial_sbox` cell is the S-box output of the first round. -/
  sbox : (a0 + c0) * (a0 + c0) * ((a0 + c0) * (a0 + c0)) * (a0 + c0) - mid = 0
  /-- The S-box of the second round, on word 0 of the state after the first, is row 0
  of the inverse matrix applied to the next state. -/
  next0 :
    (mid * mds[0][0] + (a1 + c1) * mds[0][1] + (a2 + c2) * mds[0][2] + d0) *
        (mid * mds[0][0] + (a1 + c1) * mds[0][1] + (a2 + c2) * mds[0][2] + d0) *
        ((mid * mds[0][0] + (a1 + c1) * mds[0][1] + (a2 + c2) * mds[0][2] + d0) *
          (mid * mds[0][0] + (a1 + c1) * mds[0][1] + (a2 + c2) * mds[0][2] + d0)) *
        (mid * mds[0][0] + (a1 + c1) * mds[0][1] + (a2 + c2) * mds[0][2] + d0) -
      (n0 * mdsInv[0][0] + n1 * mdsInv[0][1] + n2 * mdsInv[0][2]) = 0
  /-- Word 1 of the state after the first round, with its constant of the second
  added, is row 1 of the inverse matrix applied to the next state. -/
  next1 : mid * mds[1][0] + (a1 + c1) * mds[1][1] + (a2 + c2) * mds[1][2] + d1 -
      (n0 * mdsInv[1][0] + n1 * mdsInv[1][1] + n2 * mdsInv[1][2]) = 0
  /-- Word 2 of the state after the first round, with its constant of the second
  added, is row 2 of the inverse matrix applied to the next state. -/
  next2 : mid * mds[2][0] + (a1 + c1) * mds[2][1] + (a2 + c2) * mds[2][2] + d2 -
      (n0 * mdsInv[2][0] + n1 * mdsInv[2][1] + n2 * mdsInv[2][2]) = 0

end Halo2.Gadgets.Poseidon.Pow5
