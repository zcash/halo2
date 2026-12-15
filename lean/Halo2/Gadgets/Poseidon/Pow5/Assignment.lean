module

public import Halo2.Gadgets.Poseidon.Pow5.Rounds
import Mathlib.Tactic.LinearCombination

/-!
# The Pow5 chip: the rows that the permutation assigns

Lemmas for the proof of `Halo2.Gadgets.Poseidon.Permute.complete`. The converses of
`Pow5.FullRound.sound` and `Pow5.PartialRounds.sound` (`Pow5.FullRound.of_state` and
`Pow5.PartialRounds.of_state`) say that a round of the specification satisfies its
gate, with the entries of the product `mdsInv * mds`. `Permute.rowState`, `Permute.rowSbox`, and
`Permute.rowRc` are the cells of a "permute state" region, by row, that
`Pow5Chip::permute` assigns for an initial state, and the lemmas `Permute.row_*` say
that they satisfy each field of `Permute.Constraints`.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta

namespace Pow5

/-! ## The inverse of the MDS matrix, on the left

The "partial rounds" gate multiplies the next state, which is the MDS matrix applied
to a vector, by `mdsInv`. Each entry of the product is computed in `Fp`, by the
kernel. -/

/-- Entry (0, 0) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_00 :
    mdsInv[0][0] * mds[0][0] + mdsInv[0][1] * mds[1][0] + mdsInv[0][2] * mds[2][0] = 1 := by
  decide +kernel

/-- Entry (0, 1) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_01 :
    mdsInv[0][0] * mds[0][1] + mdsInv[0][1] * mds[1][1] + mdsInv[0][2] * mds[2][1] = 0 := by
  decide +kernel

/-- Entry (0, 2) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_02 :
    mdsInv[0][0] * mds[0][2] + mdsInv[0][1] * mds[1][2] + mdsInv[0][2] * mds[2][2] = 0 := by
  decide +kernel

/-- Entry (1, 0) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_10 :
    mdsInv[1][0] * mds[0][0] + mdsInv[1][1] * mds[1][0] + mdsInv[1][2] * mds[2][0] = 0 := by
  decide +kernel

/-- Entry (1, 1) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_11 :
    mdsInv[1][0] * mds[0][1] + mdsInv[1][1] * mds[1][1] + mdsInv[1][2] * mds[2][1] = 1 := by
  decide +kernel

/-- Entry (1, 2) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_12 :
    mdsInv[1][0] * mds[0][2] + mdsInv[1][1] * mds[1][2] + mdsInv[1][2] * mds[2][2] = 0 := by
  decide +kernel

/-- Entry (2, 0) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_20 :
    mdsInv[2][0] * mds[0][0] + mdsInv[2][1] * mds[1][0] + mdsInv[2][2] * mds[2][0] = 0 := by
  decide +kernel

/-- Entry (2, 1) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_21 :
    mdsInv[2][0] * mds[0][1] + mdsInv[2][1] * mds[1][1] + mdsInv[2][2] * mds[2][1] = 0 := by
  decide +kernel

/-- Entry (2, 2) of the product of the inverse and the MDS matrix. -/
theorem mdsInv_mul_22 :
    mdsInv[2][0] * mds[0][2] + mdsInv[2][1] * mds[1][2] + mdsInv[2][2] * mds[2][2] = 1 := by
  decide +kernel

/-! ## A round satisfies its gate -/

/-- The words of equal vectors of three elements are equal. -/
theorem vector3_inj {α : Type} {a0 a1 a2 b0 b1 b2 : α}
    (h : (#v[a0, a1, a2] : Vector α 3) = #v[b0, b1, b2]) : a0 = b0 ∧ a1 = b1 ∧ a2 = b2 :=
  ⟨congrArg (·[0]) h, congrArg (·[1]) h, congrArg (·[2]) h⟩

/-- Word 0 of a vector that three cells are the words of. With `rc_get1` and `rc_get2`,
it reads the constant of one cell from a field of `Permute.Constraints` that states the
constants of a round as a vector. -/
theorem rc_get0 {a0 a1 a2 : Fp} {v : Vector Fp 3} (h : #v[a0, a1, a2] = v) : a0 = v[0] :=
  congrArg (·[0]) h

/-- Word 1 of a vector that three cells are the words of. -/
theorem rc_get1 {a0 a1 a2 : Fp} {v : Vector Fp 3} (h : #v[a0, a1, a2] = v) : a1 = v[1] :=
  congrArg (·[1]) h

/-- Word 2 of a vector that three cells are the words of. -/
theorem rc_get2 {a0 a1 a2 : Fp} {v : Vector Fp 3} (h : #v[a0, a1, a2] = v) : a2 = v[2] :=
  congrArg (·[2]) h

/-- A state that is one full round after another satisfies the "full round" gate. -/
theorem FullRound.of_eq {a0 a1 a2 c0 c1 c2 n0 n1 n2 : Fp}
    (h : #v[n0, n1, n2] = fullRound #v[c0, c1, c2] #v[a0, a1, a2]) :
    FullRound a0 a1 a2 c0 c1 c2 n0 n1 n2 := by
  rw [fullRound_apply, mix_apply] at h
  obtain ⟨h0, h1, h2⟩ := vector3_inj h
  refine ⟨?_, ?_, ?_⟩
  · rw [pow5, pow5, pow5]
    exact sub_eq_zero.mpr h0.symm
  · rw [pow5, pow5, pow5]
    exact sub_eq_zero.mpr h1.symm
  · rw [pow5, pow5, pow5]
    exact sub_eq_zero.mpr h2.symm

/-- The inverse matrix takes the MDS matrix applied to `v` back to `v`. -/
theorem inv_of_mix {v0 v1 v2 n0 n1 n2 : Fp} (h : #v[n0, n1, n2] = mix #v[v0, v1, v2]) :
    v0 - (n0 * mdsInv[0][0] + n1 * mdsInv[0][1] + n2 * mdsInv[0][2]) = 0 ∧
      v1 - (n0 * mdsInv[1][0] + n1 * mdsInv[1][1] + n2 * mdsInv[1][2]) = 0 ∧
      v2 - (n0 * mdsInv[2][0] + n1 * mdsInv[2][1] + n2 * mdsInv[2][2]) = 0 := by
  rw [mix_apply] at h
  obtain ⟨rfl, rfl, rfl⟩ := vector3_inj h
  refine ⟨?_, ?_, ?_⟩
  · linear_combination -(v0 * mdsInv_mul_00 + v1 * mdsInv_mul_01 + v2 * mdsInv_mul_02)
  · linear_combination -(v0 * mdsInv_mul_10 + v1 * mdsInv_mul_11 + v2 * mdsInv_mul_12)
  · linear_combination -(v0 * mdsInv_mul_20 + v1 * mdsInv_mul_21 + v2 * mdsInv_mul_22)

/-- A state that is two partial rounds after another satisfies the "partial rounds"
gate, with the S-box output of the first round in the `partial_sbox` cell. -/
theorem PartialRounds.of_eq {a0 a1 a2 mid c0 c1 c2 d0 d1 d2 n0 n1 n2 : Fp}
    (hmid : mid = (a0 + c0) ^ 5)
    (h : #v[n0, n1, n2] =
      partialRound #v[d0, d1, d2] (partialRound #v[c0, c1, c2] #v[a0, a1, a2])) :
    PartialRounds a0 a1 a2 mid c0 c1 c2 d0 d1 d2 n0 n1 n2 := by
  rw [partialRound_apply, mix_apply, partialRound_apply, ← hmid] at h
  obtain ⟨g0, g1, g2⟩ := inv_of_mix h
  refine ⟨?_, ?_, g1, g2⟩
  · rw [pow5, hmid, sub_self]
  · rw [pow5]
    exact g0

/-- The "full round" gate over the words of three vectors. -/
theorem FullRound.of_state {a c n : Vector Fp 3} (h : n = fullRound c a) :
    FullRound a[0] a[1] a[2] c[0] c[1] c[2] n[0] n[1] n[2] := by
  apply FullRound.of_eq
  rw [← vector3_eta, ← vector3_eta, ← vector3_eta]
  exact h

/-- The "partial rounds" gate over the words of four vectors. -/
theorem PartialRounds.of_state {a c d n : Vector Fp 3} {mid : Fp} (hmid : mid = (a[0] + c[0]) ^ 5)
    (h : n = partialRound d (partialRound c a)) :
    PartialRounds a[0] a[1] a[2] mid c[0] c[1] c[2] d[0] d[1] d[2] n[0] n[1] n[2] := by
  apply PartialRounds.of_eq hmid
  rw [← vector3_eta, ← vector3_eta, ← vector3_eta, ← vector3_eta]
  exact h

end Pow5

/-! ## The rows of a "permute state" region -/

namespace Permute

/-- The constants of round `i`, and zeros past the last round. -/
def rc (i : ℕ) : Vector Fp 3 := if h : i < 64 then roundConstants[i] else #v[0, 0, 0]

/-- The number of rounds before row `k`: one per row up to row 4, two per row up to
row 32, and one per row after. -/
def roundOfRow (k : ℕ) : ℕ := if k ≤ 4 then k else if k ≤ 32 then 2 * k - 4 else k + 28

/-- The state in row `k` of the region whose first row holds `s`. -/
def rowState (s : State) (k : ℕ) : State := rounds (roundOfRow k) s

/-- The constants of the round that row `k` begins with: its `rc_a` cells. -/
def rowRc (k : ℕ) : Vector Fp 3 := rc (roundOfRow k)

/-- The constants of the round after the one that row `k` begins with: the `rc_b`
cells of a row of partial rounds. -/
def rowRcB (k : ℕ) : Vector Fp 3 := rc (roundOfRow k + 1)

/-- The `partial_sbox` cell of row `k`: the S-box output of its first round. -/
def rowSbox (s : State) (k : ℕ) : Fp := ((rowState s k)[0] + (rowRc k)[0]) ^ 5

/-- The constants of a round of the permutation. -/
theorem rc_of_lt {i : ℕ} (h : i < 64) : rc i = roundConstants[i] := by
  unfold rc
  exact dite_eq_left_of_eq_true (eq_true h)

/-- The first row holds the initial state. -/
theorem rowState_zero (s : State) : rowState s 0 = s := rfl

/-- The last row holds the permutation of the initial state. -/
theorem rowState_last (s : State) : rowState s 36 = permute s := (permute_eq_rounds s).symm

/-- One more full round. -/
theorem rounds_succ_full {n : ℕ} (h : n < 64) (hf : n < 4 ∨ 60 ≤ n) (s : State) :
    rounds (n + 1) s = fullRound (rc n) (rounds n s) := by
  rw [rounds_succ h, rc_of_lt h]
  exact ite_eq_left hf

/-- One more partial round. -/
theorem rounds_succ_partial {n : ℕ} (h : n < 64) (hp : 4 ≤ n ∧ n < 60) (s : State) :
    rounds (n + 1) s = partialRound (rc n) (rounds n s) := by
  rw [rounds_succ h, rc_of_lt h]
  have hn : ¬(n < 4 ∨ 60 ≤ n) := by omega
  exact ite_eq_right hn

/-- The row after a row of the "full round" gate holds the state one full round later. -/
theorem rowState_succ_full (s : State) {k : ℕ} (hk : k < 4 ∨ 32 ≤ k ∧ k < 36) :
    rowState s (k + 1) = fullRound (rowRc k) (rowState s k) := by
  have e : roundOfRow (k + 1) = roundOfRow k + 1 := by
    unfold roundOfRow
    split_ifs <;> omega
  have hn : roundOfRow k < 64 ∧ (roundOfRow k < 4 ∨ 60 ≤ roundOfRow k) := by
    unfold roundOfRow
    split_ifs <;> omega
  unfold rowState rowRc
  rw [e]
  exact rounds_succ_full hn.1 hn.2 s

/-- The row after a row of the "partial rounds" gate holds the state two partial
rounds later. -/
theorem rowState_succ_partial (s : State) {k : ℕ} (hk : 4 ≤ k ∧ k < 32) :
    rowState s (k + 1) = partialRound (rowRcB k) (partialRound (rowRc k) (rowState s k)) := by
  have e : roundOfRow (k + 1) = roundOfRow k + 1 + 1 := by
    unfold roundOfRow
    split_ifs <;> omega
  have hn : 4 ≤ roundOfRow k ∧ roundOfRow k + 1 < 60 := by
    unfold roundOfRow
    split_ifs <;> omega
  unfold rowState rowRc rowRcB
  rw [e, rounds_succ_partial (by omega) (by omega), rounds_succ_partial (by omega) (by omega)]

variable (s : State)

/-- The field `first_full` of `Constraints`, of the rows that the permutation assigns. -/
theorem row_first_full : ∀ k, k < 4 →
    Pow5.FullRound (rowState s k)[0] (rowState s k)[1] (rowState s k)[2]
      (rowRc k)[0] (rowRc k)[1] (rowRc k)[2]
      (rowState s (k + 1))[0] (rowState s (k + 1))[1] (rowState s (k + 1))[2] :=
  fun _ hk => Pow5.FullRound.of_state (rowState_succ_full s (Or.inl hk))

/-- The field `first_full_rc` of `Constraints`. -/
theorem row_first_full_rc : ∀ k (h : k < 4),
    #v[(rowRc k)[0], (rowRc k)[1], (rowRc k)[2]] = roundConstants[k] := by
  intro k h
  have e : rowRc k = roundConstants[k] := by
    unfold rowRc
    rw [rc_of_lt (by unfold roundOfRow; split_ifs <;> omega)]
    congr 1
    unfold roundOfRow
    split_ifs <;> omega
  rw [← Pow5.vector3_eta, e]

/-- The field `partial_rounds` of `Constraints`, of the rows that the permutation
assigns. -/
theorem row_partial_rounds : ∀ j, j < 28 →
    Pow5.PartialRounds (rowState s (4 + j))[0] (rowState s (4 + j))[1] (rowState s (4 + j))[2]
      (rowSbox s (4 + j)) (rowRc (4 + j))[0] (rowRc (4 + j))[1] (rowRc (4 + j))[2]
      (rowRcB (4 + j))[0] (rowRcB (4 + j))[1] (rowRcB (4 + j))[2]
      (rowState s (4 + j + 1))[0] (rowState s (4 + j + 1))[1] (rowState s (4 + j + 1))[2] :=
  fun _ hj => Pow5.PartialRounds.of_state rfl (rowState_succ_partial s (by omega))

/-- The field `partial_rounds_rc_a` of `Constraints`. -/
theorem row_partial_rounds_rc_a : ∀ j (h : j < 28),
    #v[(rowRc (4 + j))[0], (rowRc (4 + j))[1], (rowRc (4 + j))[2]] =
      roundConstants[4 + 2 * j] := by
  intro j h
  have e : rowRc (4 + j) = roundConstants[4 + 2 * j] := by
    unfold rowRc
    rw [rc_of_lt (by unfold roundOfRow; split_ifs <;> omega)]
    congr 1
    unfold roundOfRow
    split_ifs <;> omega
  rw [← Pow5.vector3_eta, e]

/-- The field `partial_rounds_rc_b` of `Constraints`. -/
theorem row_partial_rounds_rc_b : ∀ j (h : j < 28),
    #v[(rowRcB (4 + j))[0], (rowRcB (4 + j))[1], (rowRcB (4 + j))[2]] =
      roundConstants[4 + 2 * j + 1] := by
  intro j h
  have e : rowRcB (4 + j) = roundConstants[4 + 2 * j + 1] := by
    unfold rowRcB
    rw [rc_of_lt (by unfold roundOfRow; split_ifs <;> omega)]
    congr 1
    unfold roundOfRow
    split_ifs <;> omega
  rw [← Pow5.vector3_eta, e]

/-- The field `last_full` of `Constraints`, of the rows that the permutation assigns. -/
theorem row_last_full : ∀ j, j < 4 →
    Pow5.FullRound (rowState s (32 + j))[0] (rowState s (32 + j))[1] (rowState s (32 + j))[2]
      (rowRc (32 + j))[0] (rowRc (32 + j))[1] (rowRc (32 + j))[2]
      (rowState s (32 + j + 1))[0] (rowState s (32 + j + 1))[1] (rowState s (32 + j + 1))[2] :=
  fun _ hj => Pow5.FullRound.of_state (rowState_succ_full s (Or.inr (by omega)))

/-- The field `last_full_rc` of `Constraints`. -/
theorem row_last_full_rc : ∀ j (h : j < 4),
    #v[(rowRc (32 + j))[0], (rowRc (32 + j))[1], (rowRc (32 + j))[2]] =
      roundConstants[60 + j] := by
  intro j h
  have e : rowRc (32 + j) = roundConstants[60 + j] := by
    unfold rowRc
    rw [rc_of_lt (by unfold roundOfRow; split_ifs <;> omega)]
    congr 1
    unfold roundOfRow
    split_ifs <;> omega
  rw [← Pow5.vector3_eta, e]

end Permute

end Halo2.Gadgets.Poseidon
