module

public import Halo2.Gadgets.Ecc.MulFixed.Sound

/-!
# Fixed-base scalar multiplication by a short signed scalar: the bound and the sign

Lemmas for the proof of `Halo2.Gadgets.Ecc.MulFixed.Short.sound`: the bound on the
magnitude that the last window gives (`lt_two_pow_64`), and the conditional negation
(`signed_sound`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.Short
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-- A number of 22 three-bit windows whose last window is a bit is below `2^64`. -/
theorem lt_two_pow_64 {n : ℕ} (hn : n < 8 ^ 22) {b : Fp} (hb : b = 0 ∨ b = 1)
    (hl : b = ((n / 8 ^ 21 % 8 : ℕ) : Fp)) : n < 2 ^ 64 := by
  have hp : (8 : ℕ) < p := by unfold p; norm_num
  have h8 : n / 8 ^ 21 % 8 < 8 := Nat.mod_lt _ (by norm_num)
  have h2 : n / 8 ^ 21 % 8 < 2 := by
    rcases hb with hb | hb
    · have : n / 8 ^ 21 % 8 = 0 :=
        natCast_inj_of_lt (lt_trans h8 hp) (by omega) (by rw [← hl, hb, Nat.cast_zero])
      omega
    · have : n / 8 ^ 21 % 8 = 1 :=
        natCast_inj_of_lt (lt_trans h8 hp) (by omega) (by rw [← hl, hb, Nat.cast_one])
      omega
  norm_num at hn h2 ⊢
  omega

/-- The conditional negation: when the cells `(x, y)` hold `[n] B`, `s^2 = 1`, and
`s * y' = y`, the sign is `1` or `-1` and the cells `(x, y')` hold `[n] B` or `[-n] B`
accordingly. When `n = 0` both signs are possible and give the identity. -/
theorem signed_sound {B : Point} {n : ℕ} {s x y y' : Fp} (hs : s * s - 1 = 0)
    (hP : (x, y) = coords (n • B)) (hneg : s * y' - y = 0) :
    (s = 1 ∧ (x, y') = coords ((n : ℤ) • B)) ∨ (s = -1 ∧ (x, y') = coords ((-(n : ℤ)) • B)) := by
  have hs' : (s - 1) * (s + 1) = 0 := by linear_combination hs
  rcases mul_eq_zero.mp hs' with h | h
  · obtain rfl : s = 1 := sub_eq_zero.mp h
    have hy : y' = y := by linear_combination hneg
    exact Or.inl ⟨rfl, by rw [hy, hP, natCast_zsmul]⟩
  · obtain rfl : s = -1 := eq_neg_of_add_eq_zero_left h
    have hy : y' = -y := by linear_combination -hneg
    have hx1 : x = (coords (n • B)).1 := congrArg Prod.fst hP
    have hy1 : y = (coords (n • B)).2 := congrArg Prod.snd hP
    exact Or.inr ⟨rfl, by rw [neg_zsmul, natCast_zsmul, coords_neg, hy, hx1, hy1]⟩

end Halo2.Gadgets.Ecc.MulFixed.Short
