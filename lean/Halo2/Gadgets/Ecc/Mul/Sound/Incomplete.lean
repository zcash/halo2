module

public import Halo2.Gadgets.Ecc.Sound
public import Halo2.Gadgets.Ecc.Mul.Incomplete
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Variable-base scalar multiplication: the incomplete additions read the bits

The lemmas of the proof of `Halo2.Gadgets.Ecc.Mul.sound` for the incomplete
additions of `Halo2/Gadgets/Ecc/Mul/Incomplete.lean`.

After `j` bits whose running sum is `n`, the accumulator holds
`[2 n + 2^j + 1] B`, which is the invariant `Acc`. A row of incomplete
double-and-add reads one more bit into it (`Acc.step`), and a run of `m` rows reads
`m` (`Incomplete.sound`), within the first 251 bits, where the accumulator avoids
the exceptional cases of incomplete addition. Every row of the run reads the base
that its first row reads (`Incomplete.Constraints.base`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-! ## One row of double-and-add -/

/-- The constraints of a row of incomplete double-and-add, at the point level: from an
accumulator `A` and a signed base `U` to `A + (A + U)`, away from the exceptional cases
of the two additions. The `y`-coordinate of the accumulator is not a cell: it is
derived from the two gradients, which is `hy`. -/
theorem doubleAndAdd_sound {x_p y_u x_a y_a l1 l2 x_a' y_a' : Fp}
    (hy : y_a * 2 = (l1 + l2) * (x_a - (l1 * l1 - x_a - x_p)))
    (g1 : l1 * (x_a - x_p) - y_a + y_u = 0)
    (sec : l2 * l2 - x_a' - (l1 * l1 - x_a - x_p) - x_a = 0)
    (g2 : l2 * (x_a - x_a') - y_a - y_a' = 0)
    {A U : Point} (hA : (x_a, y_a) = coords A) (hU : (x_p, y_u) = coords U)
    (hA0 : A ≠ 0) (hU0 : U ≠ 0) (h1 : A ≠ U) (h2 : A ≠ -U) (h3 : A ≠ -(A + U)) :
    (x_a', y_a') = coords (A + (A + U)) := by
  have hx : x_a ≠ x_p := by
    intro hx
    have hfst : (coords A).1 = (coords U).1 := by rw [← hA, ← hU]; exact hx
    rcases eq_or_eq_neg_of_coords_fst_eq hfst with h | h
    · exact h1 h
    · exact h2 h
  obtain ⟨hR, hR0⟩ := incompleteAdd_sound
    (x_p := x_a) (y_p := y_a) (x_q := x_p) (y_q := y_u) (x_r := l1 * l1 - x_a - x_p)
    (y_r := l1 * (x_a - (l1 * l1 - x_a - x_p)) - y_a)
    (by linear_combination (l1 * (x_a - x_p) + (y_a - y_u)) * g1)
    (by linear_combination (x_a - (l1 * l1 - x_a - x_p)) * g1) hA0 hU0 hA hU hx
  have hx' : x_a ≠ l1 * l1 - x_a - x_p := by
    intro hx'
    have hfst : (coords A).1 = (coords (A + U)).1 := by rw [← hA, ← hR]; exact hx'
    rcases eq_or_eq_neg_of_coords_fst_eq hfst with h | h
    · exact hU0 (by simpa using h.symm)
    · exact h3 h
  exact (incompleteAdd_sound
    (x_p := x_a) (y_p := y_a) (x_q := l1 * l1 - x_a - x_p)
    (y_q := l1 * (x_a - (l1 * l1 - x_a - x_p)) - y_a) (x_r := x_a') (y_r := y_a')
    (by linear_combination (-(x_a - (l1 * l1 - x_a - x_p)) ^ 2) * sec
          - (l2 * (x_a - (l1 * l1 - x_a - x_p))
            + (2 * y_a - l1 * (x_a - (l1 * l1 - x_a - x_p)))) * hy)
    (by linear_combination (-(x_a - (l1 * l1 - x_a - x_p))) * g2 - (x_a - x_a') * hy)
    hA0 hR0 hA hR hx').1

/-! ## The accumulator -/

/-- After `j` bits of the scalar with running sum `n`, held in `z`, the cells `x`, `y`
hold the accumulator `[2 n + 2^j + 1] B`. -/
def Acc (B : Point) (j n : ℕ) (x y z : Fp) : Prop :=
  n < 2 ^ j ∧ z = (n : Fp) ∧ (x, y) = coords ((2 * n + 2 ^ j + 1) • B)

/-- Before any bit, the accumulator is `[2] B`. -/
theorem Acc.init {B : Point} {x y z : Fp} (hz : z = 0) (h : (x, y) = coords (B + B)) :
    Acc B 0 0 x y z :=
  ⟨by norm_num, by simpa using hz, by simpa [two_nsmul] using h⟩

/-- The same accumulator in other cells. -/
theorem Acc.congr {B : Point} {j n : ℕ} {x y z x' y' z' : Fp} (h : Acc B j n x y z)
    (hx : x' = x) (hy : y' = y) (hz : z' = z) : Acc B j n x' y' z' := by
  subst hx hy hz
  exact h

section Order
variable {B : Point} (order : q • B = 0)
include order

/-- A row of incomplete double-and-add reads one more bit into the accumulator. It is
sound for the first 251 bits. -/
theorem Acc.step (hB : B ≠ 0) {x_p y_p x_a y_a l1 l2 z x_a' y_a' z' : Fp}
    (hBc : (x_p, y_p) = coords B) {j n : ℕ} (hj : j ≤ 250) (h : Acc B j n x_a y_a z)
    (row : DoubleAndAdd x_p y_p x_a y_a l1 l2 z x_a' y_a' z') :
    ∃ k < 2, Acc B (j + 1) (2 * n + k) x_a' y_a' z' := by
  obtain ⟨hn, hz, hA⟩ := h
  obtain ⟨k, hk2, e, he, hkz, hU⟩ : ∃ k : ℕ, k < 2 ∧ ∃ e : ℤ, e = 2 * k - 1 ∧
      z' = z * 2 + (k : Fp) ∧ (x_p, ((z' - z * 2) * 2 - 1) * y_p) = coords (e • B) := by
    rcases eq_zero_or_one_of_isBool (isBool_of_mul row.bool) with h0 | h1
    · refine ⟨0, by norm_num, -1, by norm_num, by push_cast; linear_combination h0, ?_⟩
      rw [h0, neg_one_zsmul, coords_neg, ← hBc]
      norm_num
    · refine ⟨1, by norm_num, 1, by norm_num, by push_cast; linear_combination h1, ?_⟩
      rw [h1, one_zsmul, ← hBc]
      norm_num
  have hUB : e • B = B ∨ e • B = -B := by
    have : k = 0 ∨ k = 1 := by omega
    rcases this with rfl | rfl
    · right
      rw [he]
      exact neg_one_zsmul B
    · left
      rw [he]
      exact one_zsmul B
  obtain ⟨hA0, hU0, h1, h2, h3⟩ := acc_exceptions order hB hj hn hUB
  have hsum := doubleAndAdd_sound row.derived row.gradient_1 row.secant row.gradient_2 hA hU
    hA0 hU0 h1 h2 h3
  refine ⟨k, hk2, ?_, ?_, ?_⟩
  · rw [pow_succ]
    omega
  · rw [hkz, hz]
    push_cast
    ring
  · rw [hsum, acc_next B j n k e he]

/-- A run of rows of incomplete double-and-add, each with the base in its own cells:
the accumulator after the run, and every running sum along it as a prefix of the last. -/
theorem Acc.chain (hB : B ≠ 0) (xp yp xa ya l1 l2 z : ℕ → Fp) (m : ℕ)
    (base : ∀ i < m, (xp i, yp i) = coords B)
    (rows : ∀ i < m, DoubleAndAdd (xp i) (yp i) (xa i) (ya i) (l1 i) (l2 i) (z i)
      (xa (i + 1)) (ya (i + 1)) (z (i + 1)))
    {j n : ℕ} (hj : j + m ≤ 251) (h : Acc B j n (xa 0) (ya 0) (z 0)) :
    ∃ n', Acc B (j + m) n' (xa m) (ya m) (z m) ∧ n' / 2 ^ m = n ∧
      ∀ i ≤ m, z i = ((n' / 2 ^ (m - i) : ℕ) : Fp) := by
  induction m with
  | zero =>
    refine ⟨n, h, by simp, fun i hi => ?_⟩
    obtain rfl : i = 0 := by omega
    simpa using h.2.1
  | succ m ih =>
    obtain ⟨n₁, hacc, hdiv, hz⟩ := ih (fun i hi => base i (by omega))
      (fun i hi => rows i (by omega)) (by omega)
    obtain ⟨k, hk, hacc'⟩ := Acc.step order hB (base m (by omega)) (by omega) hacc
      (rows m (by omega))
    have hhalf : (2 * n₁ + k) / 2 = n₁ := by omega
    refine ⟨2 * n₁ + k, hacc', ?_, fun i hi => ?_⟩
    · rw [pow_succ', ← Nat.div_div_eq_div_mul, hhalf, hdiv]
    · rcases Nat.eq_or_lt_of_le hi with rfl | hi'
      · simpa using hacc'.2.1
      · rw [hz i (by omega), show m + 1 - i = (m - i) + 1 by omega, pow_succ',
          ← Nat.div_div_eq_div_mul, hhalf]

end Order

/-! ## A run of incomplete additions -/

namespace Incomplete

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

/-- A run of incomplete additions that starts within the first 251 bits and whose first
row reads the base `B` reads `m` more bits into the accumulator. Every running sum
along the run is a prefix of the last. -/
theorem sound {B : Point} (order : q • B = 0) (hB : B ≠ 0)
    (h : Constraints m xp yp xa l1 l2 z ya_init ya_out) (hm : 0 < m)
    (base : (xp 0, yp 0) = coords B) {j n : ℕ} (hj : j + m ≤ 251)
    (acc : Acc B j n (xa 0) ya_init (z 0)) :
    ∃ n', Acc B (j + m) n' (xa m) ya_out (z m) ∧ n' / 2 ^ m = n ∧
      ∀ i ≤ m, z i = ((n' / 2 ^ (m - i) : ℕ) : Fp) := by
  have key := Acc.chain order hB xp yp xa
    (fun i => if i = m then ya_out else derivedY (xp i) (xa i) (l1 i) (l2 i)) l1 l2 z m
    (h.base base)
    (fun i hi => by
      have hne : i ≠ m := by omega
      refine ⟨h.bool i hi, ?_, ?_, h.secant i hi, ?_⟩
      · simp only [ite_eq_right hne]
        rw [derivedY, div_mul_cancel₀ _ two_ne_zero]
      · simp only [ite_eq_right hne]
        exact h.gradient_1 i hi
      · simp only [ite_eq_right hne]
        by_cases hl : i + 1 = m
        · rw [ite_eq_left hl]
          exact h.gradient_2_last i hl
        · rw [ite_eq_right hl]
          exact h.gradient_2 i (by omega))
    (j := j) (n := n) hj
    (by
      have hne : (0 : ℕ) ≠ m := by omega
      simp only [ite_eq_right hne]
      exact acc.congr rfl (by linear_combination -h.init) rfl)
  simpa using key

end Incomplete

end Halo2.Gadgets.Ecc.Mul
