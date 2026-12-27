module

public import Halo2.Gadgets.Ecc.Mul

/-!
# Insecure: `mul` without the copy that anchors its incomplete additions

This module exists only to prove that a circuit built with
`CircuitVersion::InsecureUnanchoredBase` is unsound. Nothing that proves a circuit
sound or complete uses it, and every declaration is in the namespace
`InsecureUnanchored`.

No gate of `mul` relates the base cells of the incomplete additions to the other
groups of base cells (`Halo2.Gadgets.Ecc.Mul`): only a copy constraint of the circuit
does, which `EccChip` with `CircuitVersion::InsecureUnanchoredBase` does not add. This
module shows what the gates then allow: for every scalar `alpha` and every base `B`
other than the identity that `q` annihilates, some cells satisfy the gates with `B` in
every group of base cells but the incomplete one, `-B` in that one, and a result that
is not `[alpha.val] B` in general.

The gate of a row of incomplete additions adds the base with its `y`-coordinate
multiplied by `2 b - 1`, for the bit `b` of the row. Negating the base and
complementing the bit leave that product unchanged. So the rows that read the bits of
`k = α + t_q` (`scalar`) from the running sum, with the base `-B`, have the points of
the rows that read the bits of `flipped k` with the base `B`: `flipped k` complements
the bits that the incomplete additions read, the first 251, and keeps the last four.
`cellsOf` is those cells: the points of `assignmentOf` for `flipped k`, and the
running sums, the overflow check, and the scalar of `assignmentOf` for `k`.
`cellsOf_gates` proves that they satisfy `Gates`, and `complete` states the result,
`[flipped k + 2^254] B`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul.InsecureUnanchored
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-! ## The flipped scalar -/

/-- The bits that the incomplete additions read, bits `0` to `250` counted from the most
significant of 255: as a number, `2^4` to `2^254`. -/
def flipMask : ℕ := (2 ^ 251 - 1) <<< 4

/-- `k` with the bits that the incomplete additions read complemented. -/
def flipped (k : ℕ) : ℕ := k ^^^ flipMask

/-- Bit `j` of `k`, read by `bit`, is the bit `254 - j` of `Nat.testBit`. -/
theorem bit_eq_toNat (k j : ℕ) : bit k j = (k.testBit (254 - j)).toNat :=
  (Nat.toNat_testBit k (254 - j)).symm

/-- `flipped k` complements each bit that the incomplete additions read. -/
theorem bit_flipped_of_le {k j : ℕ} (hj : j ≤ 250) : bit (flipped k) j = 1 - bit k j := by
  rw [bit_eq_toNat, bit_eq_toNat, flipped, Nat.testBit_xor, flipMask, Nat.testBit_shiftLeft,
    Nat.testBit_two_pow_sub_one]
  have h1 : (4 ≤ 254 - j) = True := eq_true (by omega)
  have h2 : (254 - j - 4 < 251) = True := eq_true (by omega)
  simp only [ge_iff_le, h1, h2, decide_true, Bool.and_true, Bool.xor_true]
  cases k.testBit (254 - j) <;> rfl

/-- `flipped k` keeps each bit that the complete rounds and the last bit read. -/
theorem bit_flipped_of_ge {k j : ℕ} (hj : 251 ≤ j) : bit (flipped k) j = bit k j := by
  rw [bit_eq_toNat, bit_eq_toNat, flipped, Nat.testBit_xor, flipMask, Nat.testBit_shiftLeft]
  have h1 : (4 ≤ 254 - j) = False := eq_false (by omega)
  simp [h1]

/-- `flipped k` has 255 bits when `k` does. -/
theorem flipped_lt {k : ℕ} (hk : k < 2 ^ 255) : flipped k < 2 ^ 255 := by
  refine Nat.xor_lt_two_pow hk ?_
  unfold flipMask
  rw [Nat.shiftLeft_eq]
  calc (2 ^ 251 - 1) * 2 ^ 4 < 2 ^ 251 * 2 ^ 4 :=
        Nat.mul_lt_mul_of_pos_right (by norm_num) (by norm_num)
    _ = 2 ^ 255 := by norm_num

/-- The bit that a row reads from the running sums of `k` is bit `j` of `k`. -/
theorem runningSum_bit (k : ℕ) {j : ℕ} (hj : j ≤ 254) :
    ((runningSum k (j + 1) : ℕ) : Fp) - ((runningSum k j : ℕ) : Fp) * 2 = (bit k j : Fp) := by
  rw [runningSum_succ k hj]
  push_cast
  ring

/-- The bit that a row reads from the running sums of `flipped k` is the complement of
the one it reads from those of `k`, for the bits of the incomplete additions. -/
theorem runningSum_bit_flipped (k : ℕ) {j : ℕ} (hj : j ≤ 250) :
    ((runningSum (flipped k) (j + 1) : ℕ) : Fp) - ((runningSum (flipped k) j : ℕ) : Fp) * 2
      = 1 - (((runningSum k (j + 1) : ℕ) : Fp) - ((runningSum k j : ℕ) : Fp) * 2) := by
  rw [runningSum_bit _ (by omega), runningSum_bit _ (by omega), bit_flipped_of_le hj]
  rcases bit_cases k j with h | h <;> simp [h]

/-! ## The parts of the region over other running sums -/

variable {m : ℕ} {xp yp xa l1 l2 z : ℕ → Fp} {ya_init ya_out : Fp}

/-- A run of incomplete additions holds with the base negated, over running sums whose
every bit is the complement of the bit of the run. -/
theorem incomplete_neg_base (h : Incomplete.Constraints m xp yp xa l1 l2 z ya_init ya_out)
    {z' : ℕ → Fp}
    (bool : ∀ i < m, (z' (i + 1) - z' i * 2) * (1 - (z' (i + 1) - z' i * 2)) = 0)
    (flip : ∀ i < m, z (i + 1) - z i * 2 = 1 - (z' (i + 1) - z' i * 2)) :
    Incomplete.Constraints m xp (fun i => -yp i) xa l1 l2 z' ya_init ya_out where
  init := h.init
  base_x := h.base_x
  base_y i hi := by linear_combination -h.base_y i hi
  bool := bool
  gradient_1 i hi := by
    have g := h.gradient_1 i hi
    rw [flip i hi] at g
    linear_combination g
  secant := h.secant
  gradient_2 := h.gradient_2
  gradient_2_last := h.gradient_2_last

/-- A complete round holds over other running sums that read the same bit. -/
theorem completeRound_congr {base : Fp × Fp} {y_p : Fp} {acc sum acc' : Fp × Fp}
    {z z' w w' : Fp} (h : CompleteRound.Constraints base y_p acc z sum acc' z')
    (e : w' - 2 * w = z' - 2 * z) :
    CompleteRound.Constraints base y_p acc w sum acc' w' := by
  obtain ⟨bool, y_switch, add_base, add_acc⟩ := h
  exact ⟨e ▸ bool, e ▸ y_switch, add_base, add_acc⟩

/-- The last bit holds over other running sums that read the same bit. -/
theorem lsb_congr {base l acc result : Fp × Fp} {z z0 w w0 : Fp}
    (h : Lsb.Constraints base l acc z result z0) (e : w0 - w * 2 = z0 - z * 2) :
    Lsb.Constraints base l acc w result w0 := by
  obtain ⟨bool, lsb_x, lsb_y, add⟩ := h
  exact ⟨e ▸ bool, e ▸ lsb_x, e ▸ lsb_y, add⟩

/-! ## The cells -/

/-- The cells of an instance of `mul` with the scalar cell `alpha`, whose running sums
read the bits of `k`, and whose incomplete additions read the base `-B`: the points of
`assignmentOf alpha (flipped k) B`, and the running sums, the overflow check, and the
scalar of `assignmentOf alpha k B`. -/
def cellsOf (alpha : Fp) (k : ℕ) (B : Point) : Cells :=
  { assignmentOf alpha (flipped k) B with
    yP := fun _ => -(coords B).2
    hiZ := fun i => ((runningSum k i : ℕ) : Fp)
    loZ := fun i => ((runningSum k (125 + i) : ℕ) : Fp)
    cZ := fun i => ((runningSum k (251 + i) : ℕ) : Fp)
    z0 := (k : Fp)
    s := overflowS alpha k
    eta := (((k / 2 ^ 130 : ℕ) : Fp))⁻¹
    zs := RunningSum.sums 10 (overflowS alpha k) }

/-- `cellsOf` for the scalar `k = α + t_q` that the chip reads. -/
def cells (alpha : Fp) (B : Point) : Cells := cellsOf alpha (scalar alpha) B

/-- The cells `cellsOf` satisfy the gates of `mul`, for a base `B` other than the
identity that `q` annihilates and a table that holds every 10-bit word. The number `k`
is a variable that `hk` identifies, as in `assignmentOf_gates`. -/
theorem cellsOf_gates {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp)
    {k : ℕ} (hk : k = scalar alpha) {B : Point} (hB : B ≠ 0) (order : q • B = 0) :
    Gates table (cellsOf alpha k B) := by
  have hlt : k < 2 ^ 255 := by
    rw [hk]
    exact scalar_lt alpha
  have hflt := flipped_lt hlt
  have double : CompleteAdd (coords B) (coords B)
      (accX B (flipped k) 0, accY B (flipped k) 0) := by
    rw [acc_coords, accPoint_zero B hflt]
    exact CompleteAdd.of_points B B
  have z_init : ((runningSum k 0 : ℕ) : Fp) = 0 := by
    rw [runningSum_zero hlt, Nat.cast_zero]
  have bool : ∀ j ≤ 254, (((runningSum k (j + 1) : ℕ) : Fp) - ((runningSum k j : ℕ) : Fp) * 2)
      * (1 - (((runningSum k (j + 1) : ℕ) : Fp) - ((runningSum k j : ℕ) : Fp) * 2)) = 0 :=
    fun j hj => by
      rw [runningSum_bit k hj]
      exact bit_bool k j
  have hi := Incomplete.complete order hB hflt (j := 0) (m := 125) (by norm_num) (by norm_num)
  simp only [Nat.zero_add] at hi
  have hi' := incomplete_neg_base hi (z' := fun i => ((runningSum k i : ℕ) : Fp))
    (fun i hi => bool i (by omega)) (fun i hi => runningSum_bit_flipped k (by omega))
  have lo := Incomplete.complete order hB hflt (j := 125) (m := 126) (by norm_num) (by norm_num)
  have lo' := incomplete_neg_base lo (z' := fun i => ((runningSum k (125 + i) : ℕ) : Fp))
    (fun i hi => bool (125 + i) (by omega))
    (fun i hi => runningSum_bit_flipped k (j := 125 + i) (by omega))
  have overflow := Overflow.complete ht alpha
  rw [← hk] at overflow
  refine ⟨double, z_init, rfl, hi', rfl, rfl, lo', rfl, rfl, fun i hi => ?_, ?_, overflow⟩
  · refine completeRound_congr (CompleteRound.complete B (flipped k) (j := 251 + i) (by omega)) ?_
    have e := runningSum_bit k (j := 251 + i) (by omega)
    have e' := runningSum_bit (flipped k) (j := 251 + i) (by omega)
    rw [bit_flipped_of_ge (by omega)] at e'
    dsimp only [cellsOf]
    simp only [← Nat.add_assoc]
    linear_combination e - e'
  · refine lsb_congr (Lsb.complete B (flipped k)) ?_
    have last : ∀ n : ℕ, ((n : ℕ) : Fp) - ((runningSum n 254 : ℕ) : Fp) * 2 = (bit n 254 : Fp) :=
      fun n => by
        have e := runningSum_bit n (j := 254) le_rfl
        rwa [show 254 + 1 = 255 from rfl, runningSum_last] at e
    dsimp only [cellsOf]
    rw [last k, last (flipped k), bit_flipped_of_ge (j := 254) (by omega)]

/-- For every scalar `alpha` and every base `B` other than the identity that `q`
annihilates, some cells satisfy the gates of `mul`, with the scalar `alpha`, the base
`B` in every group of base cells but the incomplete one, `-B` in that one, and
`[flipped k + 2^254] B` in the result, for `k = α + t_q`: the cells `cells alpha B`.
The table holds every 10-bit word. -/
theorem complete {table : List Fp} (ht : FullRangeTable 10 table) (alpha : Fp)
    {B : Point} (hB : B ≠ 0) (order : q • B = 0) :
    ∃ c : Cells, c.alpha = alpha ∧
      c.base = ⟨coords B, coords B, coords (-B), coords B, coords B, coords B, coords B⟩ ∧
      c.result = coords ((flipped (scalar alpha) + 2 ^ 254) • B) ∧ Gates table c :=
  ⟨cells alpha B, rfl, rfl, rfl, cellsOf_gates ht alpha rfl hB order⟩

end Halo2.Gadgets.Ecc.Mul.InsecureUnanchored
