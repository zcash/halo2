module

public import Halo2.Gadgets.Utilities.Bits
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Bridges to the transcription's predicates, for proofs of `complete`

The lemmas of `Halo2/Gadgets/Utilities/Lemmas.lean` that only the proofs of
`complete` use: a bit satisfies the Boolean check, a value below the bound
satisfies the range check, and a row of a table satisfies a lookup into it. The
file ends with a square root of a square of the base field and a fact about
divisibility, which several gadgets use to name the cells they assign, and with the
bound and the bits of `lebs2ip` of a bit sequence. The converses, for the proofs of
`sound`, are in `Halo2/Gadgets/Utilities/Sound.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets
open Halo2 Halo2.Gadgets.Pasta

/-! ## Boolean checks -/

/-- The cast of a natural number that is at most one satisfies the Boolean check. -/
theorem isBool_natCast {n : ℕ} (h : n ≤ 1) : IsBool ((n : Fp)) := by
  rcases Nat.le_one_iff_eq_zero_or_eq_one.1 h with rfl | rfl
  · exact isBool_iff.2 (Or.inl Nat.cast_zero)
  · exact isBool_iff.2 (Or.inr Nat.cast_one)

/-! ## Range checks -/

/-- One of `0, ..., m` is a root of the range polynomial `x * (1 - x) * ... * (m - x)`. -/
theorem rangeProduct_eq_zero_of_le {x : Fp} :
    ∀ m k : ℕ, k ≤ m → x = (k : Fp) → rangeProduct x m = 0
  | 0, k, hk, e => by
    obtain rfl : k = 0 := Nat.le_zero.mp hk
    rw [Nat.cast_zero] at e
    exact e
  | m + 1, k, hk, e => by
    have h' : rangeProduct x (m + 1) = rangeProduct x m * (((m + 1 : ℕ) : Fp) - x) := rfl
    rw [h']
    rcases Nat.lt_or_ge k (m + 1) with hlt | hge
    · rw [rangeProduct_eq_zero_of_le m k (Nat.le_of_lt_succ hlt) e, zero_mul]
    · obtain rfl : k = m + 1 := Nat.le_antisymm hk hge
      rw [e, sub_self, mul_zero]

/-- A value below the bound satisfies the range check. -/
theorem inRange_of_below {n : ℕ} {x : Fp} (h : Below n x) : InRange n x := by
  obtain ⟨k, hk, e⟩ := h
  unfold InRange
  rw [Nat.cast_zero]
  exact rangeProduct_eq_zero_of_le (n - 1) k (by omega) e

/-! ## Lookups -/

/-- A lookup of one expression into a table of one column holds of an expression
in the table. -/
theorem lookup_of_mem {T : List Fp} {e : Fp} (h : e ∈ T) : ∃ f : Fp, All [f ∈ T, e = f] :=
  ⟨e, h, rfl, trivial⟩

/-- A lookup of three expressions into a table of three columns holds of a row. -/
theorem lookup₃_of_mem {T : List (Fp × Fp × Fp)} {e₁ e₂ e₃ : Fp} (h : (e₁, e₂, e₃) ∈ T) :
    ∃ f g k : Fp, All [(f, g, k) ∈ T, e₁ = f, e₂ = g, e₃ = k] :=
  ⟨e₁, e₂, e₃, h, rfl, rfl, rfl, trivial⟩

/-! ## Square roots and divisibility -/

/-- A square root of a square of the base field. -/
noncomputable def sqrtOf (a : Fp) : Fp := Classical.epsilon fun r => a = r * r

/-- `sqrtOf` is a square root of a square. -/
theorem sqrtOf_mul_self {a : Fp} (h : IsSquare a) : sqrtOf a * sqrtOf a = a :=
  (Classical.epsilon_spec h).symm

/-- An integer strictly between two consecutive multiples of `Q`, among `-Q`, `0`,
`Q`, and `2 * Q`, is not a multiple of `Q`. -/
theorem not_dvd_of_between {Q s : ℤ}
    (h : (0 < s ∧ s < Q) ∨ (-Q < s ∧ s < 0) ∨ (Q < s ∧ s < 2 * Q)) : ¬Q ∣ s := by
  intro hd
  rcases h with ⟨h0, h1⟩ | ⟨h0, h1⟩ | ⟨h0, h1⟩
  · exact absurd (Int.le_of_dvd h0 hd) (not_le.mpr h1)
  · exact absurd (Int.le_of_dvd (by omega) (dvd_neg.mpr hd)) (by omega)
  · exact absurd (Int.le_of_dvd (by omega) (dvd_sub hd (dvd_refl Q))) (by omega)

/-! ## Bit sequences -/

/-- The integer of at most `n` bits is below `2^n`. -/
theorem lebs2ip_lt : ∀ (L : List Bool) (n : ℕ), L.length ≤ n → lebs2ip L < 2 ^ n
  | [], n, _ => by simp [lebs2ip]
  | b :: bs, 0, h => by simp at h
  | b :: bs, n + 1, h => by
    have ih := lebs2ip_lt bs n (by simpa using h)
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, pow_succ]
    cases b <;> simp <;> omega

/-- Bit `t` of the integer of a bit sequence is bit `t` of the sequence. -/
theorem testBit_lebs2ip : ∀ (L : List Bool) (t : ℕ), (lebs2ip L).testBit t = L.getD t false
  | [], t => by simp [lebs2ip]
  | b :: bs, 0 => by
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, Nat.testBit_zero]
    cases b <;> simp
  | b :: bs, t + 1 => by
    have e : lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl
    rw [e, Nat.testBit_succ, List.getD_cons_succ, ← testBit_lebs2ip bs t]
    congr 1
    cases b <;> simp
    omega

end Halo2.Gadgets
