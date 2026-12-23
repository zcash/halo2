module

public import Halo2.Gadgets.Ecc.Mul.Overflow

/-!
# Variable-base scalar multiplication: the overflow check fixes the bits

The lemmas of the proof of `Halo2.Gadgets.Ecc.Mul.sound` for the overflow check of
`Halo2/Gadgets/Ecc/Mul/Overflow.lean`: when the running sums hold the prefixes of a
255-bit number, that number is the integer `α + t_q` (`Overflow.sound`).
`Overflow.Gates.constraints` derives the constraints over the contract of the range
check from those over its lookups, for a table of 10-bit words.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- The gate `overflow checks`: the 255 bits that the gadget reads, whose value `N` the
running sum `z_0` holds, are the bits of the integer `α + t_q`. Here `z_130` and
`k_254` are the running sums after 125 bits and after one, `s = α + k_254 ⋅ 2^130`, and
a 13-word running sum from `s` leaves `sml` above a low part of 130 bits. -/
theorem overflow_sound {alpha z0 z130 k254 s sml eta : Fp} {N lo : ℕ}
    (hN : N < 2 ^ 255) (hz0 : z0 = (N : Fp)) (hz130 : z130 = ((N / 2 ^ 130 : ℕ) : Fp))
    (hk : k254 = ((N / 2 ^ 254 : ℕ) : Fp))
    (s_check : s - (alpha + k254 * 2 ^ 130) = 0)
    (recovery : z0 - alpha - (tq : Fp) = 0)
    (lo_zero : k254 * (z130 - 2 ^ 124) = 0)
    (s_minus_lo_130_check : k254 * sml = 0)
    (canonicity : (1 - k254) * (1 - z130 * eta) * sml = 0)
    (hlo : lo < 2 ^ 130) (hs : s = (lo : Fp) + sml * 2 ^ 130) :
    N = alpha.val + tq := by
  have ha : alpha.val < p := ZMod.val_lt alpha
  have hae : ((alpha.val : ℕ) : Fp) = alpha := ZMod.natCast_zmod_val alpha
  generalize alpha.val = a at ha hae ⊢
  have hmod : N % p = (a + tq) % p := by
    apply (ZMod.natCast_eq_natCast_iff' _ _ _).mp
    push_cast
    rw [← hz0, hae]
    linear_combination recovery
  simp only [p, tq] at hmod ha ⊢
  have hlop : lo < p := lt_trans hlo (by norm_num [p])
  rcases (by omega : N / 2 ^ 254 = 0 ∨ N / 2 ^ 254 = 1) with hK | hK
  · rw [hK, Nat.cast_zero] at hk
    subst hk
    by_contra hne
    have hsmall : N / 2 ^ 130 = 0 := by omega
    rw [hsmall, Nat.cast_zero] at hz130
    subst hz130
    have hsml : sml = 0 := by simpa using canonicity
    have hal : ((a : ℕ) : Fp) = (lo : Fp) := by
      rw [hae]
      linear_combination hs - s_check + (2 ^ 130) * hsml
    have := natCast_inj_of_lt (by simpa only [p] using ha) hlop hal
    omega
  · rw [hK, Nat.cast_one] at hk
    subst hk
    have hsml : sml = 0 := by simpa using s_minus_lo_130_check
    have hz : ((N / 2 ^ 130 : ℕ) : Fp) = ((2 ^ 124 : ℕ) : Fp) := by
      rw [← hz130]
      push_cast
      linear_combination lo_zero
    have h130 : N / 2 ^ 130 = 2 ^ 124 :=
      natCast_inj_of_lt (lt_of_lt_of_le (by omega : N / 2 ^ 130 < 2 ^ 125) (by norm_num [p]))
        (by norm_num [p]) hz
    have hal : ((a + 2 ^ 130 : ℕ) : Fp) = (lo : Fp) := by
      push_cast
      rw [hae]
      linear_combination hs - s_check + (2 ^ 130) * hsml
    have hmod' := (ZMod.natCast_eq_natCast_iff' _ _ _).mp hal
    simp only [p] at hmod'
    omega

namespace Overflow

/-- The overflow check: when the running sums hold the prefixes of a 255-bit number
`N`, that number is the integer `α + t_q`. -/
theorem sound {alpha z0 z130 k254 s eta : Fp} {zs : ℕ → Fp}
    (h : Constraints alpha z0 z130 k254 s eta zs) {N : ℕ} (hN : N < 2 ^ 255)
    (hz0 : z0 = (N : Fp)) (hz130 : z130 = ((N / 2 ^ 130 : ℕ) : Fp))
    (hk : k254 = ((N / 2 ^ 254 : ℕ) : Fp)) : N = alpha.val + tq := by
  have hlt : RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (13 - 0) 0 < (2 ^ 10) ^ (13 - 0) :=
    RunningSum.Decompose.Contract.value_lt h.range.2 0
  have hs : zs 0 = ((RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (13 - 0) 0 : ℕ) : Fp)
      + zs 13 * (((2 ^ 10) ^ (13 - 0) : ℕ) : Fp) := h.range.2.2.1 0 (Nat.zero_le _)
  generalize RunningSum.value (2 ^ 10) (RunningSum.window 10 zs) (13 - 0) 0 = lo at hlt hs
  have e : (2 ^ 10) ^ (13 - 0) = 2 ^ 130 := by norm_num
  rw [e] at hlt hs
  rw [h.range.1] at hs
  refine overflow_sound hN hz0 hz130 hk h.s_check h.recovery h.lo_zero h.s_minus_lo_130_check
    h.canonicity hlt ?_
  rw [hs]
  push_cast
  ring

/-- With a table of 10-bit words, the constraints over the lookups of the range check
are those over its contract. -/
theorem Gates.constraints {table : List Fp} {alpha z0 z130 k254 s eta : Fp} {zs : ℕ → Fp}
    (ht : RangeTable 10 table) (h : Gates table alpha z0 z130 k254 s eta zs) :
    Constraints alpha z0 z130 k254 s eta zs :=
  ⟨h.s_check, h.recovery, h.lo_zero, h.s_minus_lo_130_check, h.canonicity,
    LookupRangeCheck.RangeCheck.sound ht h.range⟩

/-- `sound` from the gates: with a table of 10-bit words, when the running sums hold
the prefixes of a 255-bit number `N`, that number is the integer `α + t_q`. -/
theorem Gates.sound {table : List Fp} {alpha z0 z130 k254 s eta : Fp} {zs : ℕ → Fp}
    (ht : RangeTable 10 table) (h : Gates table alpha z0 z130 k254 s eta zs) {N : ℕ}
    (hN : N < 2 ^ 255) (hz0 : z0 = (N : Fp)) (hz130 : z130 = ((N / 2 ^ 130 : ℕ) : Fp))
    (hk : k254 = ((N / 2 ^ 254 : ℕ) : Fp)) : N = alpha.val + tq :=
  Overflow.sound (h.constraints ht) hN hz0 hz130 hk

end Overflow

end Halo2.Gadgets.Ecc.Mul
