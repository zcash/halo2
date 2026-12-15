module

public import Halo2.Gadgets.Ecc.MulFixed.Assignment
public import Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.Defs
import Mathlib.Tactic.LinearCombination

/-!
# Fixed-base scalar multiplication by a base-field element: the canonicity cells

Lemmas for the proof of `Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem.complete`: the cells
that `Config::assign` (`halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`)
gives the region "Canonicity checks" for an input `α`, and that they satisfy each
constraint of the gate.

The running sum is `RunningSum.sums 3 α`, whose cell `z_w` holds the integer `α`
without its `w` lowest windows. `alpha1 α` is the bits 252 and 253 of `α`,
`alpha2 α` its bit 254, and `alpha0Prime α` is `α_0 + 2^130 - t_p` for
`α_0 = α - 2^252 * z_84`. When `α < 2^254`, `alpha2 α = 0` and the four conditional
constraints hold of anything. Otherwise `α = 2^254 + r` with `r < t_p < 2^126`, so
that `alpha1 α = 0`, `z_84 = 4`, `z_44 = 2^122`, the window 43 is zero, and
`alpha0Prime α` is the integer `r + 2^130 - t_p`, which is less than `2^130`: its
running sum in 13 words of ten bits ends in zero.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Utilities
open Halo2.Gadgets.Utilities.RunningSum (sums_eight sums_window_eight sums_window_inRange)

/-! ## The cells -/

/-- The cell `α_1`: the bits 252 and 253 of `α`. -/
def alpha1 (α : Fp) : Fp := ((α.val / 2 ^ 252 % 4 : ℕ) : Fp)

/-- The cell `α_2`: the bit 254 of `α`. -/
def alpha2 (α : Fp) : Fp := ((α.val / 2 ^ 254 : ℕ) : Fp)

/-- The cell `α_0 + 2^130 - t_p`, where `α_0 = α - 2^252 * z_84` and `-t_p` is `2^254`
in the base field. -/
def alpha0Prime (α : Fp) : Fp :=
  α - RunningSum.sums 3 α 84 * ((2 ^ 252 : ℕ) : Fp) + ((2 ^ 130 : ℕ) : Fp)
    - -((2 ^ 254 : ℕ) : Fp)

/-! ## The parts of a number below the modulus -/

/-- The last window of a number below `p` is its bits 252 and 253 and its bit 254,
and the latter is a bit. -/
theorem canon_split {v : ℕ} (hv : v < p) :
    v / 8 ^ 84 = v / 2 ^ 252 % 4 + v / 2 ^ 254 * 4 ∧ v / 2 ^ 254 < 2 := by
  rw [p_eq] at hv
  unfold tp at hv
  norm_num at hv ⊢
  omega

/-- A number from `2^254` up to `p` is `2^254 + r` with `r < t_p`: its bits 252 and
253 are zero, its last window is `4`, the windows 44 to 83 and the window 43 are
zero, and `r + 2^130 - t_p` is a natural number less than `2^130`. -/
theorem canon_high {v : ℕ} (hv : v < p) (h : 2 ^ 254 ≤ v) :
    v / 2 ^ 252 % 4 = 0 ∧ v / 8 ^ 84 = 4 ∧ v / 8 ^ 44 = 4 * 2 ^ 120 ∧ v / 8 ^ 43 % 8 = 0 ∧
      tp ≤ v - 2 ^ 254 + 2 ^ 130 ∧ v - 2 ^ 254 + 2 ^ 130 - tp < 2 ^ 130 := by
  have htp : tp ≤ 2 ^ 130 := by unfold tp; norm_num
  rw [p_eq] at hv
  unfold tp at hv
  norm_num at hv h
  refine ⟨?_, ?_, ?_, ?_, le_trans htp (Nat.le_add_left _ _), ?_⟩
  · norm_num
    omega
  · norm_num
    omega
  · norm_num
    omega
  · norm_num
    omega
  · unfold tp
    norm_num
    omega

/-! ## The constraints of the gate -/

/-- "alpha_1_range_check". -/
theorem alpha1_range (α : Fp) : InRange 4 (alpha1 α) :=
  inRange_of_below (Below.natCast (Nat.mod_lt _ (by norm_num)))

/-- "alpha_2_range_check". -/
theorem alpha2_bool (α : Fp) : IsBool (alpha2 α) := by
  have h := (canon_split (ZMod.val_lt α)).2
  have h01 : α.val / 2 ^ 254 = 0 ∨ α.val / 2 ^ 254 = 1 := by omega
  rw [isBool_iff, alpha2]
  rcases h01 with e | e <;> rw [e]
  · exact Or.inl Nat.cast_zero
  · exact Or.inr Nat.cast_one

/-- "z_84_alpha_check". -/
theorem z84_alpha_check (α : Fp) :
    RunningSum.sums 3 α 84 - (alpha1 α + alpha2 α * 4) = 0 := by
  rw [sums_eight, (canon_split (ZMod.val_lt α)).1, alpha1, alpha2]
  push_cast
  ring

/-- "alpha_0_prime check". -/
theorem alpha0Prime_check (α : Fp) :
    alpha0Prime α - (RunningSum.sums 3 α 0 - RunningSum.sums 3 α 84 * ((2 ^ 252 : ℕ) : Fp)
      + ((2 ^ 130 : ℕ) : Fp) - -((2 ^ 254 : ℕ) : Fp)) = 0 := by
  rw [RunningSum.sums_zero]
  exact sub_self _

/-- The bit 254 of an element is zero, or the element is at least `2^254`. -/
theorem alpha2_eq_zero_or (α : Fp) : alpha2 α = 0 ∨ 2 ^ 254 ≤ α.val := by
  rcases Nat.lt_or_ge α.val (2 ^ 254) with h | h
  · left
    rw [alpha2, Nat.div_eq_of_lt h, Nat.cast_zero]
  · exact Or.inr h

/-- For an element that is at least `2^254`, `α_0 + 2^130 - t_p` is less than
`2^130`. -/
theorem alpha0Prime_below {α : Fp} (h : 2 ^ 254 ≤ α.val) : Below (2 ^ 130) (alpha0Prime α) := by
  obtain ⟨-, h84, -, -, htp, hlt⟩ := canon_high (ZMod.val_lt α) h
  have hpF : ((2 ^ 254 : ℕ) : Fp) + (tp : Fp) = 0 := by
    rw [← Nat.cast_add, ← p_eq]
    exact ZMod.natCast_self p
  have hα : ((α.val - 2 ^ 254 : ℕ) : Fp) = α - ((2 ^ 254 : ℕ) : Fp) := by
    rw [Nat.cast_sub h, ZMod.natCast_zmod_val]
  refine ⟨α.val - 2 ^ 254 + 2 ^ 130 - tp, hlt, ?_⟩
  rw [Nat.cast_sub htp, Nat.cast_add, hα, alpha0Prime, sums_eight, h84]
  push_cast at hpF ⊢
  linear_combination hpF

/-- "MSB = 1 => alpha_1 = 0". -/
theorem canon_c1 (α : Fp) : alpha2 α * alpha1 α = 0 := by
  rcases alpha2_eq_zero_or α with h | h
  · rw [h, zero_mul]
  · rw [alpha1, (canon_high (ZMod.val_lt α) h).1, Nat.cast_zero, mul_zero]

/-- "MSB = 1 => alpha_0_hi_120 = 0". -/
theorem canon_c2 (α : Fp) :
    alpha2 α * (RunningSum.sums 3 α 44 - RunningSum.sums 3 α 84 * ((2 ^ 120 : ℕ) : Fp)) = 0 := by
  rcases alpha2_eq_zero_or α with h | h
  · rw [h, zero_mul]
  · obtain ⟨-, h84, h44, -⟩ := canon_high (ZMod.val_lt α) h
    rw [sums_eight, sums_eight, h44, h84]
    push_cast
    ring

/-- "MSB = 1 => a_43 = 0 or 1". -/
theorem canon_c3 (α : Fp) :
    alpha2 α * ((RunningSum.sums 3 α 43 - RunningSum.sums 3 α 44 * 8) *
      (1 - (RunningSum.sums 3 α 43 - RunningSum.sums 3 α 44 * 8))) = 0 := by
  rcases alpha2_eq_zero_or α with h | h
  · rw [h, zero_mul]
  · obtain ⟨-, -, -, h43, -⟩ := canon_high (ZMod.val_lt α) h
    rw [sums_window_eight, h43, Nat.cast_zero, zero_mul, mul_zero]

/-- "MSB = 1 => z_13_alpha_0_prime = 0". -/
theorem canon_c4 (α : Fp) : alpha2 α * RunningSum.sums 10 (alpha0Prime α) 13 = 0 := by
  rcases alpha2_eq_zero_or α with h | h
  · rw [h, zero_mul]
  · rw [RunningSum.sums_eq_zero (by rw [← pow_mul]; exact alpha0Prime_below h), mul_zero]

/-- The running sum of an element in 85 windows of three bits ends in zero. -/
theorem sums_final (α : Fp) : RunningSum.sums 3 α 85 = 0 :=
  RunningSum.sums_eq_zero ⟨α.val, lt_trans (ZMod.val_lt α) (by unfold p; norm_num),
    (ZMod.natCast_zmod_val α).symm⟩

end Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
