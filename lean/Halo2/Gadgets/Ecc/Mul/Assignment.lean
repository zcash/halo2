module

public import Halo2.Gadgets.Ecc.Assignment
public import Halo2.Gadgets.Ecc.Mul.Defs
public import Halo2.Gadgets.Ecc.Mul.Incomplete
public import Halo2.Gadgets.Ecc.Mul.Complete
public import Halo2.Gadgets.Ecc.Mul.Overflow

/-!
# Variable-base scalar multiplication: the cells that the instruction assigns

Lemmas for the proof of `Halo2.Gadgets.Ecc.Mul.complete`: the cells that
`Config::assign` of `halo2_gadgets/src/ecc/chip/mul.rs` assigns for a scalar `α` and
a base `B` of order `q` satisfy the constraints of every part of the instruction,
for every `α`.

The region reads the 255 bits of `k = α + t_q` (`scalar`), most significant first.
After `j` bits the running sum is `runningSum k j`, and the accumulator is
`accPoint B k j`, the multiple of `B` by `2 ⋅ runningSum k j + 2^j + 1`. Bit `j` adds
`signedBase B k j`, which is `B` or `-B`. The cells of a row of incomplete additions
are `accX`, `rowL1`, and `rowL2`, and `accY` is the `y`-coordinate that its gates
derive. `assignmentOf` collects the cells of an instance whose rows read the bits of
a number `k`, and `assignment` is the instance for `k = α + t_q`.

Each part has its own theorem: `Incomplete.complete` for a run of incomplete
additions, `CompleteRound.complete` for a complete round, `Lsb.complete` for the
last bit, and `Overflow.complete` for the overflow check. The incomplete additions
need no hypothesis beyond the order of the base: over the first 251 bits the
accumulator avoids their exceptional cases (`acc_exceptions`).

`MulAdds` states the eight complete additions of an instance over the cells that a
region witnesses beside each, for a proof that a region of a circuit has its gates.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-! ## The bits of the scalar -/

/-- The integer `k = α + t_q` whose 255 bits the region reads: the sum is of
integers, and is not reduced. -/
def scalar (alpha : Fp) : ℕ := alpha.val + tq

/-- The integer `α + t_q` has 255 bits. -/
theorem scalar_lt (alpha : Fp) : scalar alpha < 2 ^ 255 := by
  have ha : alpha.val < p := ZMod.val_lt alpha
  unfold scalar
  generalize alpha.val = a at ha ⊢
  simp only [p, tq] at ha ⊢
  omega

/-- The running sum after `j` of the 255 bits of `k`: the number that those bits
are the digits of. -/
def runningSum (k j : ℕ) : ℕ := k / 2 ^ (255 - j)

/-- Bit `j` of the 255 bits of `k`, counted from the most significant: the bit that
step `j` reads. -/
def bit (k j : ℕ) : ℕ := k / 2 ^ (254 - j) % 2

/-- A bit is `0` or `1`. -/
theorem bit_cases (k j : ℕ) : bit k j = 0 ∨ bit k j = 1 := by
  have : bit k j < 2 := Nat.mod_lt _ (by norm_num)
  omega

/-- A bit satisfies the Boolean constraint. -/
theorem bit_bool (k j : ℕ) : (bit k j : Fp) * (1 - (bit k j : Fp)) = 0 := by
  rcases bit_cases k j with h | h
  · rw [h, Nat.cast_zero, zero_mul]
  · rw [h, Nat.cast_one, sub_self, mul_zero]

/-- A step of the running sum reads one more bit. -/
theorem runningSum_succ (k : ℕ) {j : ℕ} (hj : j ≤ 254) :
    runningSum k (j + 1) = 2 * runningSum k j + bit k j := by
  unfold runningSum bit
  rw [show 255 - (j + 1) = 254 - j by omega, show 255 - j = (254 - j) + 1 by omega, pow_succ,
    ← Nat.div_div_eq_div_mul]
  exact (Nat.div_add_mod _ 2).symm

/-- The running sum after `j` bits of a number of 255 bits has `j` bits. -/
theorem runningSum_lt {k : ℕ} (hk : k < 2 ^ 255) {j : ℕ} (hj : j ≤ 255) :
    runningSum k j < 2 ^ j := by
  unfold runningSum
  rw [Nat.div_lt_iff_lt_mul (Nat.pow_pos (by norm_num)), ← pow_add,
    show j + (255 - j) = 255 by omega]
  exact hk

/-- Before any bit, the running sum is zero. -/
theorem runningSum_zero {k : ℕ} (hk : k < 2 ^ 255) : runningSum k 0 = 0 :=
  Nat.div_eq_of_lt hk

/-- After all 255 bits, the running sum is the number. -/
theorem runningSum_last (k : ℕ) : runningSum k 255 = k := by
  simp [runningSum]

/-! ## The accumulator -/

/-- The point that step `j` adds to the doubled accumulator: `B` for a set bit, and
`-B` otherwise. -/
def signedBase (B : Point) (k j : ℕ) : Point := if bit k j = 1 then B else -B

/-- The point that a step adds is the base or its negation. -/
theorem signedBase_eq (B : Point) (k j : ℕ) : signedBase B k j = B ∨ signedBase B k j = -B :=
  ite_eq_or_eq _ _ _

/-- The signed base has the `x`-coordinate of the base. -/
theorem signedBase_fst (B : Point) (k j : ℕ) : (coords (signedBase B k j)).1 = (coords B).1 := by
  unfold signedBase
  rcases bit_cases k j with h | h
  · rw [h, ite_eq_right Nat.zero_ne_one, coords_neg]
  · rw [h, ite_eq_left rfl]

/-- The `y`-coordinate of the signed base, as the gates of the incomplete additions
write it: the `y`-coordinate of the base with the sign `2 k_j - 1`. -/
theorem signedBase_snd (B : Point) (k j : ℕ) :
    (coords (signedBase B k j)).2 = ((bit k j : Fp) * 2 - 1) * (coords B).2 := by
  unfold signedBase
  rcases bit_cases k j with h | h
  · rw [h, ite_eq_right Nat.zero_ne_one, coords_neg, Nat.cast_zero, zero_mul, zero_sub, neg_one_mul]
  · rw [h, ite_eq_left rfl, Nat.cast_one, one_mul, show (2 : Fp) - 1 = 1 by norm_num, one_mul]

/-- The accumulator after `j` bits of `k`: `[2 n + 2^j + 1] B`, with `n` the running
sum. -/
def accPoint (B : Point) (k j : ℕ) : Point := (2 * runningSum k j + 2 ^ j + 1) • B

/-- Before any bit, the accumulator is `[2] B`. -/
theorem accPoint_zero (B : Point) {k : ℕ} (hk : k < 2 ^ 255) : accPoint B k 0 = B + B := by
  rw [accPoint, runningSum_zero hk, show 2 * 0 + 2 ^ 0 + 1 = 2 by norm_num, two_nsmul]

/-- A step takes the accumulator `A` to `A + (A + U)`, with `U` the signed base. -/
theorem accPoint_succ (B : Point) (k : ℕ) {j : ℕ} (hj : j ≤ 254) :
    accPoint B k (j + 1) = accPoint B k j + (accPoint B k j + signedBase B k j) := by
  obtain ⟨e, he, hU⟩ : ∃ e : ℤ, e = 2 * (bit k j : ℕ) - 1 ∧ signedBase B k j = e • B := by
    unfold signedBase
    rcases bit_cases k j with h | h
    · exact ⟨-1, by rw [h]; norm_num, by rw [h, ite_eq_right Nat.zero_ne_one, neg_one_zsmul]⟩
    · exact ⟨1, by rw [h]; norm_num, by rw [h, ite_eq_left rfl, one_zsmul]⟩
  rw [hU, accPoint, accPoint, runningSum_succ k hj]
  exact (acc_next B j (runningSum k j) (bit k j) e he).symm

/-! ## One row of double-and-add -/

/-- The `x`-coordinate of the accumulator after `j` bits: the cell `x_a` of the row
that reads bit `j`. -/
def accX (B : Point) (k j : ℕ) : Fp := (coords (accPoint B k j)).1

/-- The `y`-coordinate of the accumulator after `j` bits. -/
def accY (B : Point) (k j : ℕ) : Fp := (coords (accPoint B k j)).2

/-- The two cells of the accumulator after `j` bits hold `accPoint B k j`. The cells of
an accumulator are stated as this pair, so that reading one of them does not evaluate
the multiple of `B`. -/
theorem acc_coords (B : Point) (k j : ℕ) :
    (accX B k j, accY B k j) = coords (accPoint B k j) := rfl

/-- The cell `lambda_1` of the row that reads bit `j`, as `Config::double_and_add`
assigns it: the slope of the chord through the accumulator and the signed base. -/
def rowL1 (B : Point) (k j : ℕ) : Fp :=
  lambda1 (accX B k j) (accY B k j) (coords (signedBase B k j)).1 (coords (signedBase B k j)).2

/-- The cell `lambda_2` of the row that reads bit `j`, as `Config::double_and_add`
assigns it from `lambda_1`. -/
def rowL2 (B : Point) (k j : ℕ) : Fp :=
  lambda2 (accX B k j) (accY B k j) (coords (signedBase B k j)).1 (rowL1 B k j)

section Order
variable {B : Point} (order : q • B = 0)
include order

/-- The row that reads bit `j` of a number of 255 bits satisfies the constraints of a
row of incomplete double-and-add, for each of the first 251 bits. -/
theorem row_doubleAndAdd (hB : B ≠ 0) {k : ℕ} (hk : k < 2 ^ 255) {j : ℕ} (hj : j ≤ 250) :
    DoubleAndAdd (coords B).1 (coords B).2 (accX B k j) (accY B k j) (rowL1 B k j)
      (rowL2 B k j) (runningSum k j : ℕ) (accX B k (j + 1)) (accY B k (j + 1))
      (runningSum k (j + 1) : ℕ) := by
  have hbit : ((runningSum k (j + 1) : ℕ) : Fp) - ((runningSum k j : ℕ) : Fp) * 2
      = (bit k j : Fp) := by
    rw [runningSum_succ k (by omega)]
    push_cast
    ring
  obtain ⟨hA0, hU0, h1, h2, h3⟩ := acc_exceptions order hB hj (runningSum_lt hk (by omega))
    (signedBase_eq B k j)
  obtain ⟨d, g1, sec, g2⟩ := doubleAndAdd_complete (A := accPoint B k j)
    (U := signedBase B k j) hA0 hU0 h1 h2 h3 (l1 := rowL1 B k j) (l2 := rowL2 B k j) rfl rfl
  rw [← accPoint_succ B k (by omega)] at sec g2
  rw [signedBase_fst] at d g1 sec
  rw [signedBase_snd] at g1
  refine ⟨?_, d, ?_, sec, g2⟩
  · rw [hbit]
    exact bit_bool k j
  · rw [hbit]
    exact g1

namespace Incomplete

/-- A run of `m` rows of incomplete additions that reads the bits `j, …, j + m - 1` of
a number `k` of 255 bits, within the first 251 bits, satisfies the constraints of
`Config::double_and_add`, with the base `B` in every row: no row meets an exceptional
case. The run starts from the accumulator after `j` bits and returns the one after
`j + m`. -/
theorem complete (hB : B ≠ 0) {k : ℕ} (hk : k < 2 ^ 255) {j m : ℕ} (hm : 0 < m)
    (hj : j + m ≤ 251) :
    Constraints m (fun _ => (coords B).1) (fun _ => (coords B).2) (fun i => accX B k (j + i))
      (fun i => rowL1 B k (j + i)) (fun i => rowL2 B k (j + i))
      (fun i => ((runningSum k (j + i) : ℕ) : Fp)) (accY B k j) (accY B k (j + m)) := by
  have row : ∀ i < m, DoubleAndAdd (coords B).1 (coords B).2 (accX B k (j + i))
      (accY B k (j + i)) (rowL1 B k (j + i)) (rowL2 B k (j + i)) (runningSum k (j + i) : ℕ)
      (accX B k (j + (i + 1))) (accY B k (j + (i + 1))) (runningSum k (j + (i + 1)) : ℕ) :=
    fun i hi => row_doubleAndAdd order hB hk (by omega)
  have hy : ∀ i < m, derivedY (coords B).1 (accX B k (j + i)) (rowL1 B k (j + i))
      (rowL2 B k (j + i)) = accY B k (j + i) :=
    fun i hi => (eq_div_of_mul_eq two_ne_zero (row i hi).derived).symm
  refine ⟨?_, fun _ _ => sub_self _, fun _ _ => sub_self _, fun i hi => (row i hi).bool,
    fun i hi => ?_, fun i hi => (row i hi).secant, fun i hi => ?_, fun i hi => ?_⟩
  · exact sub_eq_zero.mpr (hy 0 hm).symm
  · have g := (row i hi).gradient_1
    rw [← hy i hi] at g
    exact g
  · have g := (row i (by omega)).gradient_2
    rw [← hy i (by omega), ← hy (i + 1) hi] at g
    exact g
  · subst hi
    have g := (row i (by omega)).gradient_2
    rw [← hy i (by omega)] at g
    exact g

end Incomplete

end Order

/-! ## The complete rounds -/

/-- The cells of any two points and of their sum satisfy the gate `complete addition`,
with the slope and the inverses of `Add.assignment_constraints`. -/
theorem CompleteAdd.of_points (P Q : Point) :
    CompleteAdd (coords P) (coords Q) (coords (P + Q)) :=
  Add.complete P Q

/-- An addition that holds with some slope and inverses holds with witnessed cells. -/
theorem _root_.Halo2.Gadgets.Ecc.AddWitness.exists_of_completeAdd {p q s : Fp × Fp}
    (h : CompleteAdd p q s) : ∃ w : AddWitness, w.Holds p q s :=
  let ⟨lam, alpha, beta, gamma, delta, g⟩ := h
  ⟨⟨lam, alpha, beta, gamma, delta⟩, g⟩

namespace CompleteRound

/-- The round that reads bit `j` of `k` satisfies the constraints of a round of
`complete::Config::assign_region`, for any base and any bit: the signed base is added
to the accumulator, and the accumulator to the sum, by complete additions. -/
theorem complete (B : Point) (k : ℕ) {j : ℕ} (hj : j ≤ 254) :
    Constraints (coords B) (coords (signedBase B k j)).2 (accX B k j, accY B k j)
      (runningSum k j : ℕ) (coords (signedBase B k j + accPoint B k j))
      (accX B k (j + 1), accY B k (j + 1)) (runningSum k (j + 1) : ℕ) := by
  have hbit : ((runningSum k (j + 1) : ℕ) : Fp) - 2 * ((runningSum k j : ℕ) : Fp)
      = (bit k j : Fp) := by
    rw [runningSum_succ k hj]
    push_cast
    ring
  have hU : ((coords B).1, (coords (signedBase B k j)).2) = coords (signedBase B k j) := by
    rw [← signedBase_fst B k j]
  refine ⟨?_, ?_, ?_, ?_⟩
  · rw [hbit]
    exact bit_bool k j
  · rw [hbit, signedBase_snd]
    linear_combination 4 * (coords B).2 * bit_bool k j
  · rw [hU, acc_coords]
    exact CompleteAdd.of_points _ _
  · rw [acc_coords, acc_coords, accPoint_succ B k hj,
      add_comm (accPoint B k j) (signedBase B k j)]
    exact CompleteAdd.of_points _ _

end CompleteRound

/-! ## The last bit -/

/-- The point that the last bit adds to the accumulator: the identity for a set bit,
and `-B` otherwise. -/
def lsbPoint (B : Point) (k : ℕ) : Point := if bit k 254 = 1 then 0 else -B

/-- A number is its running sum after 254 bits, doubled, and its last bit. -/
theorem runningSum_lsb (k : ℕ) : k = 2 * runningSum k 254 + bit k 254 := by
  rw [← runningSum_succ k le_rfl]
  exact (runningSum_last k).symm

/-- The last addition gives `[k + 2^254] B`. -/
theorem lsbPoint_add (B : Point) (k : ℕ) :
    lsbPoint B k + accPoint B k 254 = (k + 2 ^ 254) • B := by
  have e := runningSum_lsb k
  unfold lsbPoint accPoint
  rcases bit_cases k 254 with h | h
  · rw [h, ite_eq_right Nat.zero_ne_one, succ_nsmul, neg_add_cancel_comm_assoc,
      show k + 2 ^ 254 = 2 * runningSum k 254 + 2 ^ 254 by omega]
  · rw [h, ite_eq_left rfl, zero_add,
      show k + 2 ^ 254 = 2 * runningSum k 254 + 2 ^ 254 + 1 by omega]

namespace Lsb

/-- The last bit of `k` satisfies the constraints of `Config::process_lsb`, for any
base: the result is `[k + 2^254] B`, and the last running sum is `k`. -/
theorem complete (B : Point) (k : ℕ) :
    Constraints (coords B) (coords (lsbPoint B k)) (accX B k 254, accY B k 254)
      (runningSum k 254 : ℕ) (coords ((k + 2 ^ 254) • B)) (k : Fp) := by
  have hbit : (k : Fp) - ((runningSum k 254 : ℕ) : Fp) * 2 = (bit k 254 : Fp) := by
    have e := congrArg (Nat.cast : ℕ → Fp) (runningSum_lsb k)
    push_cast at e
    linear_combination e
  refine ⟨?_, ?_, ?_, ?_⟩
  · rw [hbit]
    exact bit_bool k 254
  · rw [hbit]
    unfold lsbPoint
    rcases bit_cases k 254 with h | h
    · rw [h, ite_eq_right Nat.zero_ne_one, coords_neg]
      simp
    · rw [h, ite_eq_left rfl, coords_zero]
      simp
  · rw [hbit]
    unfold lsbPoint
    rcases bit_cases k 254 with h | h
    · rw [h, ite_eq_right Nat.zero_ne_one, coords_neg]
      simp
    · rw [h, ite_eq_left rfl, coords_zero]
      simp
  · rw [acc_coords, ← lsbPoint_add]
    exact CompleteAdd.of_points _ _

end Lsb

/-! ## The overflow check -/

/-- The cell `s = α + k_254 ⋅ 2^130` of the overflow check, with `k_254` the first of
the 255 bits of `k`. -/
def overflowS (alpha : Fp) (k : ℕ) : Fp := alpha + ((k / 2 ^ 254 : ℕ) : Fp) * 2 ^ 130

/-- The two cases of the overflow check. When the first bit `k_254` is clear,
`z_130` is zero only for `α` below `2^130`. When it is set, `z_130` is `2^124` and
`α + 2^130` exceeds the modulus by less than `2^130`. -/
theorem scalar_cases (alpha : Fp) :
    (scalar alpha / 2 ^ 254 = 0 ∧ scalar alpha / 2 ^ 130 < p ∧
        (scalar alpha / 2 ^ 130 = 0 → alpha.val < 2 ^ 130)) ∨
      (scalar alpha / 2 ^ 254 = 1 ∧ scalar alpha / 2 ^ 130 = 2 ^ 124 ∧
        p ≤ alpha.val + 2 ^ 130 ∧ alpha.val + 2 ^ 130 - p < 2 ^ 130) := by
  have ha : alpha.val < p := ZMod.val_lt alpha
  unfold scalar
  generalize alpha.val = a at ha ⊢
  simp only [p, tq] at ha ⊢
  omega

namespace Overflow

/-- The overflow check is satisfied for every `α`, with a table that holds every
10-bit word: the running sums are those of `k = α + t_q`, `η` is the inverse of
`z_130`, or zero when `z_130` is zero, and the range check decomposes `s` into its
running sum. -/
theorem complete {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp) :
    Gates table alpha (scalar alpha : ℕ) ((scalar alpha / 2 ^ 130 : ℕ) : Fp)
      ((scalar alpha / 2 ^ 254 : ℕ) : Fp) (overflowS alpha (scalar alpha))
      (((scalar alpha / 2 ^ 130 : ℕ) : Fp))⁻¹
      (RunningSum.sums 10 (overflowS alpha (scalar alpha))) := by
  have hae : ((alpha.val : ℕ) : Fp) = alpha := ZMod.natCast_zmod_val alpha
  have hzs : ∀ {x : Fp}, Below (2 ^ 130) x → RunningSum.sums 10 x 13 = 0 := fun h =>
    RunningSum.sums_eq_zero (w := 10) (n := 13) (h.mono (by norm_num))
  have recovery : ((scalar alpha : ℕ) : Fp) - alpha - (tq : Fp) = 0 := by
    rw [scalar, Nat.cast_add, hae]
    ring
  have range := LookupRangeCheck.RangeCheck.complete (n := 13) (strict := false)
    (element := overflowS alpha (scalar alpha)) ht (fun h => absurd h Bool.false_ne_true)
  rcases scalar_cases alpha with ⟨h0, hlt, hsmall⟩ | ⟨h1, h130, hge, hlt⟩
  · refine ⟨sub_self _, recovery, ?_, ?_, ?_, range⟩
    · rw [h0, Nat.cast_zero, zero_mul]
    · rw [h0, Nat.cast_zero, zero_mul]
    · by_cases hz : scalar alpha / 2 ^ 130 = 0
      · have hs : overflowS alpha (scalar alpha) = alpha := by
          rw [overflowS, h0, Nat.cast_zero, zero_mul, add_zero]
        rw [hs, hzs ⟨_, hsmall hz, hae.symm⟩, mul_zero]
      · have hne : ((scalar alpha / 2 ^ 130 : ℕ) : Fp) ≠ 0 := fun h =>
          hz (natCast_inj_of_lt hlt (by norm_num [p]) (h.trans Nat.cast_zero.symm))
        rw [mul_inv_cancel₀ hne, sub_self, mul_zero, zero_mul]
  · refine ⟨sub_self _, recovery, ?_, ?_, ?_, range⟩
    · rw [h1, h130]
      push_cast
      ring
    · have hs : overflowS alpha (scalar alpha) = ((alpha.val + 2 ^ 130 - p : ℕ) : Fp) := by
        rw [overflowS, h1, Nat.cast_sub hge, Nat.cast_add, hae, ZMod.natCast_self]
        push_cast
        ring
      rw [hs, hzs (Below.natCast hlt), mul_zero]
    · rw [h1, Nat.cast_one, sub_self, zero_mul, zero_mul]

end Overflow

/-! ## The cells of an instance -/

/-- The cells of an instance of `mul` with the scalar cell `alpha` and the base `B` in
every group of base cells, whose rows read the 255 bits of `k`. Row `i` of the high
half reads bit `i`, row `i` of the low half bit `125 + i`, and complete round `i` bit
`251 + i`. The cells that the chip assigns are those for `k = scalar alpha`, which is
`assignment`. Statements about the cells are over a `k` that is a variable, since
`scalar alpha` unfolds to a sum with the numeral `t_q`. -/
def assignmentOf (alpha : Fp) (k : ℕ) (B : Point) : Cells where
  alpha := alpha
  doubleP := coords B
  doubleQ := coords B
  acc0 := (accX B k 0, accY B k 0)
  xP := fun _ => (coords B).1
  yP := fun _ => (coords B).2
  hiX := fun i => accX B k i
  hiL1 := fun i => rowL1 B k i
  hiL2 := fun i => rowL2 B k i
  hiZ := fun i => ((runningSum k i : ℕ) : Fp)
  hiY := accY B k 125
  loX := fun i => accX B k (125 + i)
  loL1 := fun i => rowL1 B k (125 + i)
  loL2 := fun i => rowL2 B k (125 + i)
  loZ := fun i => ((runningSum k (125 + i) : ℕ) : Fp)
  loY := accY B k 251
  cBase := fun _ => coords B
  cYP := fun i => (coords (signedBase B k (251 + i))).2
  cSum := fun i => coords (signedBase B k (251 + i) + accPoint B k (251 + i))
  cAcc := fun i => (accX B k (251 + i), accY B k (251 + i))
  cZ := fun i => ((runningSum k (251 + i) : ℕ) : Fp)
  lsbBase := coords B
  lsbL := coords (lsbPoint B k)
  result := coords ((k + 2 ^ 254) • B)
  z0 := (k : Fp)
  s := overflowS alpha k
  eta := (((k / 2 ^ 130 : ℕ) : Fp))⁻¹
  zs := RunningSum.sums 10 (overflowS alpha k)

/-- The cells that `mul` assigns for the scalar `alpha` and the base `B`: those whose
rows read the bits of `α + t_q`. -/
def assignment (alpha : Fp) (B : Point) : Cells := assignmentOf alpha (scalar alpha) B

/-- The scalar cell of the assignment holds the scalar. -/
theorem assignment_alpha (alpha : Fp) (B : Point) : (assignment alpha B).alpha = alpha := rfl

/-- Every group of base cells of the assignment is the base. -/
theorem assignmentOf_base (alpha : Fp) (k : ℕ) (B : Point) :
    (assignmentOf alpha k B).base.Anchored (coords B) :=
  ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩

/-- Every group of base cells of the assignment is the base. -/
theorem assignment_base (alpha : Fp) (B : Point) :
    (assignment alpha B).base.Anchored (coords B) :=
  assignmentOf_base alpha (scalar alpha) B

/-- The result cells of the assignment hold `[α] B`, for a base that `q` annihilates. -/
theorem assignment_result (alpha : Fp) {B : Point} (order : q • B = 0) :
    (assignment alpha B).result = coords (alpha.val • B) :=
  congrArg coords (nsmul_add_tq order alpha.val)

/-! ## The complete additions of a region -/

/-- The eight complete additions of an instance of `mul`, over the cells `w j` that
the region witnesses beside addition `j`: the doubling of the base (`w 0`), the two
additions of each complete round (`w 1` to `w 6`), and the addition of the last bit
(`w 7`). The gates state each with some slope and inverses (`CompleteAdd`), and a
region holds them in cells. -/
structure MulAdds (c : Cells) (w : ℕ → AddWitness) : Prop where
  double : (w 0).Holds c.doubleP c.doubleQ c.acc0
  base0 : (w 1).Holds ((c.cBase 0).1, c.cYP 0) (c.cAcc 0) (c.cSum 0)
  acc0 : (w 2).Holds (c.cAcc 0) (c.cSum 0) (c.cAcc 1)
  base1 : (w 3).Holds ((c.cBase 1).1, c.cYP 1) (c.cAcc 1) (c.cSum 1)
  acc1 : (w 4).Holds (c.cAcc 1) (c.cSum 1) (c.cAcc 2)
  base2 : (w 5).Holds ((c.cBase 2).1, c.cYP 2) (c.cAcc 2) (c.cSum 2)
  acc2 : (w 6).Holds (c.cAcc 2) (c.cSum 2) (c.cAcc 3)
  lsb : (w 7).Holds c.lsbL (c.cAcc 3) c.result

end Halo2.Gadgets.Ecc.Mul
