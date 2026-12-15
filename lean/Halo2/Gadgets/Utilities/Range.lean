module

public import Halo2.Gadgets.Pasta.Curve

/-!
# Range bounds on field elements

`Below n x` says that the field element `x` is a natural number less than `n`.
The file holds what the proofs of both `sound` and `complete` use of it: the casts
of natural numbers less than the modulus, and the bounds of a cast and of the
natural number of a field element. The bounds that the range constraints of the
halo2 gadgets give (a lookup of a 10-bit word, and a running sum of such words) are
for the proofs of `sound`, in `Halo2/Gadgets/Utilities/Sound.lean`. Nothing here
depends on any transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets
open Halo2.Gadgets.Pasta

/-- The field element `x` is the cast of a natural number less than `n`. -/
def Below (n : ℕ) (x : Fp) : Prop := ∃ j : ℕ, j < n ∧ x = (j : Fp)

/-- Natural numbers less than the modulus are equal when their casts are. -/
theorem natCast_inj_of_lt {i j : ℕ} (hi : i < p) (hj : j < p) (h : (i : Fp) = (j : Fp)) :
    i = j := by
  have := (ZMod.natCast_eq_natCast_iff' i j p).1 h
  rwa [Nat.mod_eq_of_lt hi, Nat.mod_eq_of_lt hj] at this

/-- The cast of a natural number is determined by its residue modulo `p`. -/
theorem natCast_eq_of_mod_eq {i j : ℕ} (h : i % p = j % p) : (i : Fp) = (j : Fp) :=
  (ZMod.natCast_eq_natCast_iff' i j p).2 h

/-- `2^254` is less than the modulus of the base field. -/
theorem two_pow_254_lt_p : 2 ^ 254 < p := by norm_num [p]

/-- The modulus of the base field is less than `2^255`. -/
theorem p_lt_two_pow_255 : p < 2 ^ 255 := by norm_num [p]

/-- The natural number of a cast below `2^254`. -/
theorem val_natCast_of_lt {n : ℕ} (hn : n < 2 ^ 254) : ((n : Fp)).val = n :=
  ZMod.val_natCast_of_lt (lt_trans hn two_pow_254_lt_p)

/-- A number below `2^n` and a higher part below `2^k` combine to a number below
`2^(n + k)`. -/
theorem radix_lt {a b n k : ℕ} (ha : a < 2 ^ n) (hb : b < 2 ^ k) :
    a + 2 ^ n * b < 2 ^ (n + k) := by
  calc a + 2 ^ n * b < 2 ^ n + 2 ^ n * b := by omega
    _ = 2 ^ n * (b + 1) := by ring
    _ ≤ 2 ^ n * 2 ^ k := Nat.mul_le_mul_left _ hb
    _ = 2 ^ (n + k) := (pow_add 2 n k).symm

namespace Below

variable {a b c : ℕ} {x y z : Fp}

/-- A bound can be weakened. -/
theorem mono (h : a ≤ b) (hx : Below a x) : Below b x :=
  let ⟨j, hj, e⟩ := hx
  ⟨j, Nat.lt_of_lt_of_le hj h, e⟩

/-- The cast of a natural number less than `a` is below `a`. -/
theorem natCast {j : ℕ} (h : j < a) : Below a (j : Fp) := ⟨j, h, rfl⟩

/-- The natural number of a value below a bound is below it. -/
theorem val_lt (h : Below a x) : x.val < a := by
  obtain ⟨j, hj, rfl⟩ := h
  rw [ZMod.val_natCast]
  exact Nat.lt_of_le_of_lt (Nat.mod_le _ _) hj

end Below

end Halo2.Gadgets
