module

public import Halo2.Gadgets.Poseidon.Pow5.Gates
public import Halo2.Gadgets.Poseidon.Pow5.Rounds

/-!
# The Pow5 chip: the gates compute the rounds

Lemmas for the proof of `Halo2.Gadgets.Poseidon.Permute.sound`.

- `Pow5.rc_eq` says that three cells holding the constants of a round are the
  constants of that round, as a vector.
- `Pow5.FullRound.sound` and `Pow5.PartialRounds.sound` say what a row of each round
  gate of `Pow5/Gates.lean` implies in terms of the specification: one full round, and
  two partial rounds. The second partial round is constrained through the inverse of
  the MDS matrix, which `Pow5.mix_of_inv` undoes with the entries of the product
  `mds * mdsInv`.
- `rounds_step_full` and `rounds_step_partial` advance `rounds`, and the lemmas
  `Permute.state_first`, `state_partial`, and `state_last` say which row of a
  "permute state" region holds the state after which number of rounds. Their
  hypotheses are fields of `Permute.Constraints`.
-/

@[expose] public section

namespace Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta

namespace Pow5

/-! ## The constants of a round -/

/-- Three cells that hold the three constants of a round are the constants of that
round. A region fixes each constant in a cell of its own, and the constraints of the
permutation are stated over the constants of a round as a vector. -/
theorem rc_eq {i : ℕ} {hi : i < 64} {a0 a1 a2 : Fp} (e0 : a0 = roundConstants[i][0])
    (e1 : a1 = roundConstants[i][1]) (e2 : a2 = roundConstants[i][2]) :
    (#v[a0, a1, a2] : Vector Fp 3) = roundConstants[i] :=
  (vector3_congr e0 e1 e2).trans (vector3_eta roundConstants[i]).symm

/-! ## The inverse of the MDS matrix

The "partial rounds" gate multiplies the next state by `mdsInv`. It is the inverse of
`mds`: each entry of the product is computed in `Fp`, by the kernel. -/

/-- Entry (0, 0) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_00 :
    mds[0][0] * mdsInv[0][0] + mds[0][1] * mdsInv[1][0] + mds[0][2] * mdsInv[2][0] = 1 := by
  decide +kernel

/-- Entry (0, 1) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_01 :
    mds[0][0] * mdsInv[0][1] + mds[0][1] * mdsInv[1][1] + mds[0][2] * mdsInv[2][1] = 0 := by
  decide +kernel

/-- Entry (0, 2) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_02 :
    mds[0][0] * mdsInv[0][2] + mds[0][1] * mdsInv[1][2] + mds[0][2] * mdsInv[2][2] = 0 := by
  decide +kernel

/-- Entry (1, 0) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_10 :
    mds[1][0] * mdsInv[0][0] + mds[1][1] * mdsInv[1][0] + mds[1][2] * mdsInv[2][0] = 0 := by
  decide +kernel

/-- Entry (1, 1) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_11 :
    mds[1][0] * mdsInv[0][1] + mds[1][1] * mdsInv[1][1] + mds[1][2] * mdsInv[2][1] = 1 := by
  decide +kernel

/-- Entry (1, 2) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_12 :
    mds[1][0] * mdsInv[0][2] + mds[1][1] * mdsInv[1][2] + mds[1][2] * mdsInv[2][2] = 0 := by
  decide +kernel

/-- Entry (2, 0) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_20 :
    mds[2][0] * mdsInv[0][0] + mds[2][1] * mdsInv[1][0] + mds[2][2] * mdsInv[2][0] = 0 := by
  decide +kernel

/-- Entry (2, 1) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_21 :
    mds[2][0] * mdsInv[0][1] + mds[2][1] * mdsInv[1][1] + mds[2][2] * mdsInv[2][1] = 0 := by
  decide +kernel

/-- Entry (2, 2) of the product of the MDS matrix and its inverse. -/
theorem mds_mul_inv_22 :
    mds[2][0] * mdsInv[0][2] + mds[2][1] * mdsInv[1][2] + mds[2][2] * mdsInv[2][2] = 1 := by
  decide +kernel

/-- A state that the inverse matrix takes to `v` is the MDS matrix applied to `v`. -/
theorem mix_of_inv {v0 v1 v2 n0 n1 n2 : Fp}
    (h1 : v0 - (n0 * mdsInv[0][0] + n1 * mdsInv[0][1] + n2 * mdsInv[0][2]) = 0)
    (h2 : v1 - (n0 * mdsInv[1][0] + n1 * mdsInv[1][1] + n2 * mdsInv[1][2]) = 0)
    (h3 : v2 - (n0 * mdsInv[2][0] + n1 * mdsInv[2][1] + n2 * mdsInv[2][2]) = 0) :
    #v[n0, n1, n2] = mix #v[v0, v1, v2] := by
  have e0 : n0 = v0 * mds[0][0] + v1 * mds[0][1] + v2 * mds[0][2] := by
    linear_combination -(mds[0][0] * h1 + mds[0][1] * h2 + mds[0][2] * h3) -
      (n0 * mds_mul_inv_00 + n1 * mds_mul_inv_01 + n2 * mds_mul_inv_02)
  have e1 : n1 = v0 * mds[1][0] + v1 * mds[1][1] + v2 * mds[1][2] := by
    linear_combination -(mds[1][0] * h1 + mds[1][1] * h2 + mds[1][2] * h3) -
      (n0 * mds_mul_inv_10 + n1 * mds_mul_inv_11 + n2 * mds_mul_inv_12)
  have e2 : n2 = v0 * mds[2][0] + v1 * mds[2][1] + v2 * mds[2][2] := by
    linear_combination -(mds[2][0] * h1 + mds[2][1] * h2 + mds[2][2] * h3) -
      (n0 * mds_mul_inv_20 + n1 * mds_mul_inv_21 + n2 * mds_mul_inv_22)
  rw [mix_apply]
  exact vector3_congr e0 e1 e2

/-! ## The gates compute rounds -/

/-- A row of the "full round" gate computes one full round. -/
theorem FullRound.sound {a0 a1 a2 c0 c1 c2 n0 n1 n2 : Fp}
    (g : FullRound a0 a1 a2 c0 c1 c2 n0 n1 n2) :
    #v[n0, n1, n2] = fullRound #v[c0, c1, c2] #v[a0, a1, a2] := by
  have h0 := g.next0
  have h1 := g.next1
  have h2 := g.next2
  simp only [pow5] at h0 h1 h2
  rw [fullRound_apply, mix_apply]
  exact vector3_congr (sub_eq_zero.mp h0).symm (sub_eq_zero.mp h1).symm (sub_eq_zero.mp h2).symm

/-- A row of the "partial rounds" gate computes two partial rounds. -/
theorem PartialRounds.sound {a0 a1 a2 mid c0 c1 c2 d0 d1 d2 n0 n1 n2 : Fp}
    (g : PartialRounds a0 a1 a2 mid c0 c1 c2 d0 d1 d2 n0 n1 n2) :
    #v[n0, n1, n2] =
      partialRound #v[d0, d1, d2] (partialRound #v[c0, c1, c2] #v[a0, a1, a2]) := by
  have h0 := g.sbox
  have h1 := g.next0
  simp only [pow5] at h0 h1
  obtain rfl : (a0 + c0) ^ 5 = mid := sub_eq_zero.mp h0
  rw [partialRound_apply, mix_apply, partialRound_apply]
  exact mix_of_inv h1 g.next1 g.next2

end Pow5

/-! ## The permutation, round by round -/

/-- No rounds leave the state as it is. -/
theorem rounds_zero (s : State) : rounds 0 s = s := rfl

/-- A state one full round after the first `n` rounds is the state after `n + 1`. -/
theorem rounds_step_full {n m : ℕ} {s t u : State} (h : n < 64) (hf : n < 4 ∨ 60 ≤ n)
    (hm : m = n + 1) (ht : t = rounds n s) (hu : u = fullRound roundConstants[n] t) :
    u = rounds m s := by
  subst hm ht hu
  rw [rounds_succ h]
  exact (ite_eq_left hf).symm

/-- A state two partial rounds after the first `n` rounds is the state after `n + 2`. -/
theorem rounds_step_partial {n n' m : ℕ} {s t u : State} (h : n' < 64) (hn : n' = n + 1)
    (hp : 4 ≤ n ∧ n' < 60) (hm : m = n + 2) (ht : t = rounds n s)
    (hu : u = partialRound roundConstants[n'] (partialRound roundConstants[n] t)) :
    u = rounds m s := by
  subst hn hm ht hu
  rw [rounds_succ h, rounds_succ (Nat.lt_of_succ_lt h)]
  have h0 : ¬(n < 4 ∨ 60 ≤ n) := by omega
  have h1 : ¬(n + 1 < 4 ∨ 60 ≤ n + 1) := by omega
  exact ((ite_eq_right h1).trans (congrArg _ (ite_eq_right h0))).symm

/-! ## The rows of a "permute state" region -/

namespace Permute

variable {state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp}

/-- Row `k` of the first four holds the state after `k` rounds.
The hypotheses are the first two fields of `Constraints`. -/
theorem state_first
    (first_full : ∀ k, k < 4 →
      Pow5.FullRound (state0 k) (state1 k) (state2 k) (rcA0 k) (rcA1 k) (rcA2 k)
        (state0 (k + 1)) (state1 (k + 1)) (state2 (k + 1)))
    (first_full_rc : ∀ k (h : k < 4), #v[rcA0 k, rcA1 k, rcA2 k] = roundConstants[k]) :
    ∀ k, k ≤ 4 →
      (#v[state0 k, state1 k, state2 k] : State) =
        rounds k #v[state0 0, state1 0, state2 0] := by
  intro k
  induction k with
  | zero => exact fun _ => (rounds_zero _).symm
  | succ k ih =>
    intro hk
    have hk' : k < 4 := hk
    refine rounds_step_full (n := k) (by omega) (Or.inl hk') rfl (ih (by omega)) ?_
    rw [← first_full_rc k hk']
    exact (first_full k hk').sound

/-- Row `4 + j` holds the state after `4 + 2 j` rounds.
The hypotheses are the first five fields of `Constraints`. -/
theorem state_partial
    (first_full : ∀ k, k < 4 →
      Pow5.FullRound (state0 k) (state1 k) (state2 k) (rcA0 k) (rcA1 k) (rcA2 k)
        (state0 (k + 1)) (state1 (k + 1)) (state2 (k + 1)))
    (first_full_rc : ∀ k (h : k < 4), #v[rcA0 k, rcA1 k, rcA2 k] = roundConstants[k])
    (partial_rounds : ∀ j, j < 28 →
      Pow5.PartialRounds (state0 (4 + j)) (state1 (4 + j)) (state2 (4 + j)) (partialSbox (4 + j))
        (rcA0 (4 + j)) (rcA1 (4 + j)) (rcA2 (4 + j)) (rcB0 (4 + j)) (rcB1 (4 + j)) (rcB2 (4 + j))
        (state0 (4 + j + 1)) (state1 (4 + j + 1)) (state2 (4 + j + 1)))
    (partial_rounds_rc_a : ∀ j (h : j < 28),
      #v[rcA0 (4 + j), rcA1 (4 + j), rcA2 (4 + j)] = roundConstants[4 + 2 * j])
    (partial_rounds_rc_b : ∀ j (h : j < 28),
      #v[rcB0 (4 + j), rcB1 (4 + j), rcB2 (4 + j)] = roundConstants[4 + 2 * j + 1]) :
    ∀ j, j ≤ 28 →
      (#v[state0 (4 + j), state1 (4 + j), state2 (4 + j)] : State) =
        rounds (4 + 2 * j) #v[state0 0, state1 0, state2 0] := by
  intro j
  induction j with
  | zero => exact fun _ => state_first first_full first_full_rc 4 (le_refl 4)
  | succ j ih =>
    intro hj
    have hj' : j < 28 := hj
    refine rounds_step_partial (n := 4 + 2 * j) (n' := 4 + 2 * j + 1) (by omega) rfl
      (by omega) (by omega) (ih (by omega)) ?_
    rw [← partial_rounds_rc_a j hj', ← partial_rounds_rc_b j hj']
    exact (partial_rounds j hj').sound

/-- Row `32 + j` holds the state after `60 + j` rounds.
The hypotheses are the fields of `Constraints`. -/
theorem state_last
    (first_full : ∀ k, k < 4 →
      Pow5.FullRound (state0 k) (state1 k) (state2 k) (rcA0 k) (rcA1 k) (rcA2 k)
        (state0 (k + 1)) (state1 (k + 1)) (state2 (k + 1)))
    (first_full_rc : ∀ k (h : k < 4), #v[rcA0 k, rcA1 k, rcA2 k] = roundConstants[k])
    (partial_rounds : ∀ j, j < 28 →
      Pow5.PartialRounds (state0 (4 + j)) (state1 (4 + j)) (state2 (4 + j)) (partialSbox (4 + j))
        (rcA0 (4 + j)) (rcA1 (4 + j)) (rcA2 (4 + j)) (rcB0 (4 + j)) (rcB1 (4 + j)) (rcB2 (4 + j))
        (state0 (4 + j + 1)) (state1 (4 + j + 1)) (state2 (4 + j + 1)))
    (partial_rounds_rc_a : ∀ j (h : j < 28),
      #v[rcA0 (4 + j), rcA1 (4 + j), rcA2 (4 + j)] = roundConstants[4 + 2 * j])
    (partial_rounds_rc_b : ∀ j (h : j < 28),
      #v[rcB0 (4 + j), rcB1 (4 + j), rcB2 (4 + j)] = roundConstants[4 + 2 * j + 1])
    (last_full : ∀ j, j < 4 →
      Pow5.FullRound (state0 (32 + j)) (state1 (32 + j)) (state2 (32 + j))
        (rcA0 (32 + j)) (rcA1 (32 + j)) (rcA2 (32 + j))
        (state0 (32 + j + 1)) (state1 (32 + j + 1)) (state2 (32 + j + 1)))
    (last_full_rc : ∀ j (h : j < 4),
      #v[rcA0 (32 + j), rcA1 (32 + j), rcA2 (32 + j)] = roundConstants[60 + j]) :
    ∀ j, j ≤ 4 →
      (#v[state0 (32 + j), state1 (32 + j), state2 (32 + j)] : State) =
        rounds (60 + j) #v[state0 0, state1 0, state2 0] := by
  intro j
  induction j with
  | zero =>
    exact fun _ => state_partial first_full first_full_rc partial_rounds
      partial_rounds_rc_a partial_rounds_rc_b 28 (le_refl 28)
  | succ j ih =>
    intro hj
    have hj' : j < 4 := hj
    refine rounds_step_full (n := 60 + j) (by omega) (Or.inr (by omega)) rfl (ih (by omega)) ?_
    rw [← last_full_rc j hj']
    exact (last_full j hj').sound

end Permute

end Halo2.Gadgets.Poseidon
