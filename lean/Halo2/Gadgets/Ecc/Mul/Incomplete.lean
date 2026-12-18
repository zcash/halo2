module

public import Mathlib.GroupTheory.OrderOfElement
public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Range

/-!
# Variable-base scalar multiplication: the incomplete additions

The variable-base scalar multiplication of `EccChip`
(`halo2_gadgets/src/ecc/chip/mul.rs`) multiplies a base `B` by a base-field element
`α`. It decomposes `k = α + t_q` into 255 bits `k_254, …, k_0`, where
`t_q = q - 2^254`, and keeps a running sum `z` of the bits read so far next to an
accumulator that starts at `[2] B`. Each of the next 254 bits takes the accumulator
`A` to `(A + U) + A`, where `U` is `B` for a set bit and `-B` otherwise; the last
bit adds nothing or `-B`. After `j` bits whose running sum is `n`, the accumulator
therefore holds `[2 n + 2^j + 1] B`, and the result is `[k + 2^254] B = [α + q] B`.

This file states the first 251 of those steps, which
`halo2_gadgets/src/ecc/chip/mul/incomplete.rs` lays out as two runs of rows of
incomplete additions (`Config::double_and_add`, gates `q_mul_1 == 1 checks`,
`q_mul_2 == 1 checks`, and `q_mul_3 == 1 checks`): one row (`DoubleAndAdd`) and one
run (`Incomplete.Constraints`). Incomplete addition is the group law only away from
its exceptional cases. They do not arise because the accumulator is a multiple of
`B` by less than `2^252`, and `B` has order `q` (`acc_exceptions`). That `[q] B` is
the identity is a hypothesis of the theorems that need it.

Every row of a run reads the base from its own pair of cells. The gates make each
row agree with the next, so that the cells of the first row determine the base of
the run: `Incomplete.Constraints.base`. Nothing in the gates relates those cells to
the base that the rest of the multiplication reads.

This module holds what both directions use. That a run reads its bits into the
accumulator (`Incomplete.sound`) is in `Mul/Sound/Incomplete.lean`, and that the
rows that the chip assigns satisfy a run (`Incomplete.complete`) in
`Mul/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- `t_q`, the difference between the group order and `2^254`. -/
def tq : ℕ := 45560315531506369815346746415080538113

theorem tq_add : tq + 2 ^ 254 = q := by norm_num [tq, q]

/-! ## Multiples of a point of prime order -/

section Order
variable {B : Point} (order : q • B = 0)
include order

/-- A point other than the identity that `q` annihilates has order `q`. -/
theorem addOrderOf_eq (hB : B ≠ 0) : addOrderOf B = q :=
  addOrderOf_eq_q hB order

/-- A multiple of a point other than the identity by a positive integer less than `q`
is not the identity. -/
theorem zsmul_ne_zero (hB : B ≠ 0) {i : ℤ} (h0 : 0 < i) (hlt : i < q) : i • B ≠ 0 := by
  intro h
  have hdvd := addOrderOf_dvd_iff_zsmul_eq_zero.mpr h
  rw [addOrderOf_eq order hB] at hdvd
  exact absurd (Int.le_of_dvd h0 hdvd) (not_le.mpr hlt)

/-- Multiples of a point other than the identity by integers less than `q` apart
differ. -/
theorem zsmul_ne_zsmul (hB : B ≠ 0) {a b : ℤ} (h0 : 0 < a - b) (hlt : a - b < q) :
    a • B ≠ b • B := by
  intro h
  apply zsmul_ne_zero order hB h0 hlt
  rw [sub_zsmul, h]
  exact sub_self _

/-- The result of the gadget: the multiple by `α + t_q + 2^254` is the multiple by `α`. -/
theorem nsmul_add_tq (a : ℕ) : (a + tq + 2 ^ 254) • B = a • B := by
  rw [add_assoc, tq_add, add_nsmul, order, add_zero]

end Order

/-! ## One row of double-and-add -/

/-- The constraints of a row of incomplete double-and-add, in the shape of the gates
`q_mul_2 == 1 checks` and `q_mul_3 == 1 checks`: `z` and `z'` are the running sum
before and after the row, and `y_a`, `y_a'` the derived `y`-coordinates of the
accumulator. -/
structure DoubleAndAdd (x_p y_p x_a y_a l1 l2 z x_a' y_a' z' : Fp) : Prop where
  bool : (z' - z * 2) * (1 - (z' - z * 2)) = 0
  derived : y_a * 2 = (l1 + l2) * (x_a - (l1 * l1 - x_a - x_p))
  gradient_1 : l1 * (x_a - x_p) - y_a + ((z' - z * 2) * 2 - 1) * y_p = 0
  secant : l2 * l2 - x_a' - (l1 * l1 - x_a - x_p) - x_a = 0
  gradient_2 : l2 * (x_a - x_a') - y_a - y_a' = 0

/-! ## The accumulator -/

/-- The accumulator after one more bit `k`, read with the base negated when the bit is
clear: `e = 2 k - 1`. -/
theorem acc_next (B : Point) (j n k : ℕ) (e : ℤ) (he : e = 2 * k - 1) :
    (2 * n + 2 ^ j + 1) • B + ((2 * n + 2 ^ j + 1) • B + e • B) =
      (2 * (2 * n + k) + 2 ^ (j + 1) + 1) • B := by
  rw [← natCast_zsmul, ← natCast_zsmul, ← add_zsmul, ← add_zsmul]
  congr 1
  subst he
  push_cast
  ring

/-- Over the first 251 bits, the accumulator `A = [2 n + 2^j + 1] B` and the signed
base `U`, which is `B` or `-B`, avoid every exceptional case of the two incomplete
additions of a row: neither is the identity, `A ≠ ± U`, and `A ≠ -(A + U)`. With
`m = 2 n + 2^j + 1`, these say that none of `m`, `m - 1`, `m + 1`, `2 m - 1`, and
`2 m + 1` is a multiple of `q`, which holds because `2 ≤ m < 2^252`. -/
theorem acc_exceptions {B : Point} (order : q • B = 0) (hB : B ≠ 0) {j n : ℕ} (hj : j ≤ 250)
    (hn : n < 2 ^ j) {U : Point} (hU : U = B ∨ U = -B) :
    (2 * n + 2 ^ j + 1) • B ≠ 0 ∧ U ≠ 0 ∧ (2 * n + 2 ^ j + 1) • B ≠ U ∧
      (2 * n + 2 ^ j + 1) • B ≠ -U ∧
      (2 * n + 2 ^ j + 1) • B ≠ -((2 * n + 2 ^ j + 1) • B + U) := by
  obtain ⟨e, he_lo, he_hi, rfl, hU0⟩ : ∃ e : ℤ, -1 ≤ e ∧ e ≤ 1 ∧ U = e • B ∧ e • B ≠ 0 := by
    rcases hU with h | h
    · exact ⟨1, by norm_num, by norm_num, h.trans (one_zsmul B).symm, by rwa [one_zsmul]⟩
    · exact ⟨-1, by norm_num, by norm_num, h.trans (neg_one_zsmul B).symm,
        by rw [neg_one_zsmul]; exact neg_ne_zero.mpr hB⟩
  rw [← natCast_zsmul]
  set m : ℤ := ((2 * n + 2 ^ j + 1 : ℕ) : ℤ) with hm
  have hpow : (2 : ℤ) ^ j ≤ 2 ^ 250 := pow_le_pow_right₀ (by norm_num) hj
  have hpos : (1 : ℤ) ≤ 2 ^ j := one_le_pow₀ (by norm_num)
  have hn' : (n : ℤ) < 2 ^ j := by exact_mod_cast hn
  have hm2 : m = 2 * n + 2 ^ j + 1 := by rw [hm]; push_cast; ring
  have hq : (2 : ℤ) ^ 254 < q := by norm_num [q]
  have hn0 : (0 : ℤ) ≤ n := Int.natCast_nonneg n
  have hm_lo : 2 ≤ m := by linarith
  have hm_hi : m < 2 ^ 252 := by linarith
  have hA0 : m • B ≠ 0 := zsmul_ne_zero order hB (by linarith) (by linarith)
  have h1 : m • B ≠ e • B := zsmul_ne_zsmul order hB (by linarith) (by linarith)
  have h2 : m • B ≠ -(e • B) := by
    rw [← neg_zsmul]
    exact zsmul_ne_zsmul order hB (by linarith) (by linarith)
  have h3 : m • B ≠ -(m • B + e • B) := by
    rw [← add_zsmul, ← neg_zsmul]
    exact zsmul_ne_zsmul order hB (by linarith) (by linarith)
  exact ⟨hA0, hU0, h1, h2, h3⟩

/-! ## A run of incomplete additions -/

namespace Incomplete

/-- The `y`-coordinate of the accumulator at a row, which is not a cell: the gates
derive it from the base, the accumulator's `x`-coordinate, and the two gradients, as
`Y_A = (λ_1 + λ_2) ⋅ (x_A - x_T) / 2` with `x_T = λ_1^2 - x_A - x_P`. -/
def derivedY (x_p x_a l1 l2 : Fp) : Fp := (l1 + l2) * (x_a - (l1 * l1 - x_a - x_p)) / 2

/-- The constant that the gates halve with is the inverse of `2`. -/
theorem half_mul_two :
    (14474011154664524427946373126085988481681528240970780357977338382174983815169 : Fp) * 2
      = 1 := by
  have h := natCast_eq_of_mod_eq
    (i := 14474011154664524427946373126085988481681528240970780357977338382174983815169 * 2)
    (j := 1) (by norm_num [p])
  exact_mod_cast h

/-- The derived `y`-coordinate, as the gates write it: with the constant
`pallas::Base::TWO_INV`. -/
theorem derivedY_eq (x_p x_a l1 l2 : Fp) :
    derivedY x_p x_a l1 l2 = (l1 + l2) * (x_a - (l1 * l1 - x_a - x_p))
      * 14474011154664524427946373126085988481681528240970780357977338382174983815169 := by
  rw [derivedY, div_eq_iff two_ne_zero]
  linear_combination (-((l1 + l2) * (x_a - (l1 * l1 - x_a - x_p)))) * half_mul_two

/-- The constraints of one run of `m` rows of `Config::double_and_add`
(`halo2_gadgets/src/ecc/chip/mul/incomplete.rs`), over the cells of the run by row:
the base `(xp i, yp i)`, the accumulator's `x`-coordinate `xa i` (with `xa m` the one
the run returns), the gradients `l1 i` and `l2 i`, and the running sum `z i` before
row `i` (with `z m` the last). The cell `ya_init` holds the `y`-coordinate of the
accumulator that the run starts from, and `ya_out` that of the one it returns.

The gate `q_mul_1 == 1 checks` is `init`; `q_mul_2 == 1 checks`, on every row but the
last, is `base_x`, `base_y`, `bool`, `gradient_1`, `secant`, and `gradient_2`;
`q_mul_3 == 1 checks`, on the last row, is `bool`, `gradient_1`, `secant`, and
`gradient_2_last`. -/
structure Constraints (m : ℕ) (xp yp xa l1 l2 z : ℕ → Fp) (ya_init ya_out : Fp) : Prop where
  init : ya_init - derivedY (xp 0) (xa 0) (l1 0) (l2 0) = 0
  base_x : ∀ i, i + 1 < m → xp i - xp (i + 1) = 0
  base_y : ∀ i, i + 1 < m → yp i - yp (i + 1) = 0
  bool : ∀ i < m, (z (i + 1) - z i * 2) * (1 - (z (i + 1) - z i * 2)) = 0
  gradient_1 : ∀ i < m, l1 i * (xa i - xp i) - derivedY (xp i) (xa i) (l1 i) (l2 i)
    + ((z (i + 1) - z i * 2) * 2 - 1) * yp i = 0
  secant : ∀ i < m, l2 i * l2 i - xa (i + 1) - (l1 i * l1 i - xa i - xp i) - xa i = 0
  gradient_2 : ∀ i, i + 1 < m → l2 i * (xa i - xa (i + 1))
    - derivedY (xp i) (xa i) (l1 i) (l2 i)
    - derivedY (xp (i + 1)) (xa (i + 1)) (l1 (i + 1)) (l2 (i + 1)) = 0
  gradient_2_last : ∀ i, i + 1 = m → l2 i * (xa i - xa (i + 1))
    - derivedY (xp i) (xa i) (l1 i) (l2 i) - ya_out = 0

variable {m : ℕ} {xp yp xa l1 l2 z : ℕ → Fp} {ya_init ya_out : Fp}

/-- Every row of a run reads the base from cells that hold what those of its first row
hold. -/
theorem Constraints.base (h : Constraints m xp yp xa l1 l2 z ya_init ya_out) {b : Fp × Fp}
    (h0 : (xp 0, yp 0) = b) : ∀ i < m, (xp i, yp i) = b := by
  intro i
  induction i with
  | zero => intro _; exact h0
  | succ i ih =>
    intro hi
    rw [← ih (by omega), show xp (i + 1) = xp i by linear_combination -h.base_x i hi,
      show yp (i + 1) = yp i by linear_combination -h.base_y i hi]

end Incomplete

end Halo2.Gadgets.Ecc.Mul
