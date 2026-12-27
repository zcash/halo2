module

public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Bridges from the transcription's predicates, for proofs of `sound`

The lemmas of `Halo2/Gadgets/Utilities/Lemmas.lean` and `Range.lean` that only the
proofs of `sound` use: from a satisfied Boolean check, range check, or lookup to a
bit, a natural number below a bound, or membership in a table; the table of all
`K`-bit words as a `RangeTable`; the casts of natural numbers below `2^254`; and
the bounds that the range constraints of the gadgets give, as `Below`. The
converses, for the proofs of `complete`, are in `Halo2/Gadgets/Utilities/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets
open Halo2 Halo2.Gadgets.Pasta

/-! ## Boolean checks -/

/-- A satisfied Boolean check is a root of `x * (1 - x)`. -/
theorem mul_of_isBool {x : Fp} (h : IsBool x) : x * (1 - x) = 0 := by
  simpa [IsBool] using h

/-- A satisfied Boolean check holds a natural number that is at most one. -/
theorem exists_le_one_of_isBool {x : Fp} (g : IsBool x) : ∃ n : ℕ, n ≤ 1 ∧ x = (n : Fp) := by
  rcases eq_zero_or_one_of_isBool g with rfl | rfl
  · exact ⟨0, by norm_num, by simp⟩
  · exact ⟨1, le_rfl, by simp⟩

/-! ## Range checks -/

/-- A root of the range polynomial `x * (1 - x) * ... * (m - x)` is one of
`0, ..., m`. -/
theorem exists_le_of_rangeProduct_eq_zero {x : Fp} :
    ∀ m : ℕ, rangeProduct x m = 0 → ∃ k : ℕ, k ≤ m ∧ x = (k : Fp)
  | 0, h => ⟨0, le_rfl, by rw [Nat.cast_zero]; exact h⟩
  | m + 1, h => by
    have h' : rangeProduct x m * (((m + 1 : ℕ) : Fp) - x) = 0 := h
    rcases mul_eq_zero.mp h' with h' | h'
    · obtain ⟨k, hk, e⟩ := exists_le_of_rangeProduct_eq_zero m h'
      exact ⟨k, Nat.le_succ_of_le hk, e⟩
    · exact ⟨m + 1, le_rfl, (sub_eq_zero.mp h').symm⟩

/-- A satisfied range check holds a natural number less than its bound. -/
theorem exists_lt_of_inRange {n : ℕ} (hn : 0 < n) {x : Fp} (g : InRange n x) :
    ∃ k : ℕ, k < n ∧ x = (k : Fp) := by
  unfold InRange at g
  rw [Nat.cast_zero] at g
  obtain ⟨k, hk, e⟩ := exists_le_of_rangeProduct_eq_zero (n - 1) g
  exact ⟨k, by omega, e⟩

/-- A satisfied range check holds a value below its bound. -/
theorem below_of_inRange {n : ℕ} (hn : 0 < n) {x : Fp} (g : InRange n x) : Below n x :=
  exists_lt_of_inRange hn g

/-! ## Lookups -/

/-- A lookup of one expression into a table of one column: the expression is in
the table. -/
theorem mem_of_lookup {T : List Fp} {e : Fp} (h : ∃ f : Fp, All [f ∈ T, e = f]) : e ∈ T := by
  obtain ⟨f, hf, he, -⟩ := h
  exact he ▸ hf

/-- A lookup of one expression into the first column of a table of three columns:
the expression is the first entry of a row. -/
theorem mem_fst_of_lookup {T : List (Fp × Fp × Fp)} {e : Fp}
    (h : ∃ f g k : Fp, All [(f, g, k) ∈ T, e = f]) : e ∈ T.map Prod.fst := by
  obtain ⟨f, g, k, hf, he, -⟩ := h
  exact he ▸ List.mem_map_of_mem (f := Prod.fst) hf

/-- A lookup of three expressions into a table of three columns: they are a row. -/
theorem mem_of_lookup₃ {T : List (Fp × Fp × Fp)} {e₁ e₂ e₃ : Fp}
    (h : ∃ f g k : Fp, All [(f, g, k) ∈ T, e₁ = f, e₂ = g, e₃ = k]) : (e₁, e₂, e₃) ∈ T := by
  obtain ⟨f, g, k, hf, h₁, h₂, h₃, -⟩ := h
  rw [h₁, h₂, h₃]
  exact hf

/-- The table of all `K`-bit words is a table of `K`-bit words. -/
theorem rangeTable_rangeTable (K : ℕ) : RangeTable K (rangeTable K) :=
  fun _ h => mem_rangeTable_iff.mp h

/-! ## Casts of natural numbers below `2^254` -/

/-- A natural number below `2^254` whose cast is zero is zero. -/
theorem eq_zero_of_natCast_eq_zero {n : ℕ} (hn : n < 2 ^ 254) (h : (n : Fp) = 0) : n = 0 := by
  rw [ZMod.natCast_eq_zero_iff] at h
  exact Nat.eq_zero_of_dvd_of_lt h (lt_trans hn two_pow_254_lt_p)

/-- Natural numbers below `2^254` with equal casts are equal. -/
theorem eq_of_natCast_eq {i j : ℕ} (hi : i < 2 ^ 254) (hj : j < 2 ^ 254)
    (h : (i : Fp) = (j : Fp)) : i = j :=
  natCast_inj_of_lt (lt_trans hi two_pow_254_lt_p) (lt_trans hj two_pow_254_lt_p) h

/-- A field element whose natural number is below a bound, as the cast of a number
below that bound. -/
theorem exists_val {x : Fp} {B : ℕ} (h : x.val < B) :
    ∃ X : ℕ, X < B ∧ x = (X : Fp) ∧ x.val = X :=
  ⟨x.val, h, (ZMod.natCast_zmod_val x).symm, rfl⟩

/-! ## Bounds from the range constraints -/

namespace Below

variable {a b c : ℕ} {x y z : Fp}

/-- Zero is below every positive bound. -/
theorem zero (h : 0 < a) : Below a (0 : Fp) := ⟨0, h, by simp⟩

/-- A digit below `a` and a higher part below `b` combine, in radix `a`, to a value
below `a * b`. -/
theorem radix (hx : Below a x) (hy : Below b y) : Below (a * b) (x + y * (a : Fp)) := by
  obtain ⟨i, hi, rfl⟩ := hx
  obtain ⟨j, hj, rfl⟩ := hy
  refine ⟨i + j * a, ?_, by push_cast; rfl⟩
  calc i + j * a < a + j * a := by omega
    _ = (j + 1) * a := by ring
    _ ≤ b * a := Nat.mul_le_mul_right a hj
    _ = a * b := Nat.mul_comm b a

/-- One step of a running sum: if the word `z - z' * a` is below `a`, and the next
running sum `z'` is below `b`, then `z` is below `a * b`. -/
theorem of_sub (hw : Below a (z - y * (a : Fp))) (hy : Below b y) : Below (a * b) z := by
  have := radix hw hy
  rwa [sub_add_cancel] at this

/-- A value below `a` whose multiple by `s` is below `b` is below `c`, when
`b ≤ c * s` and the multiplication cannot wrap around the modulus. -/
theorem of_mul {s : ℕ} (ha : a * s ≤ p) (hb : b ≤ p) (hc : b ≤ c * s)
    (hx : Below a x) (hy : Below b (x * (s : Fp))) : Below c x := by
  obtain ⟨j, hj, rfl⟩ := hx
  obtain ⟨m, hm, e⟩ := hy
  refine ⟨j, ?_, rfl⟩
  rcases Nat.eq_zero_or_pos s with rfl | hs
  · omega
  have hjs : j * s < p := Nat.lt_of_lt_of_le (Nat.mul_lt_mul_of_pos_right hj hs) ha
  have e' : j * s = m :=
    natCast_inj_of_lt hjs (Nat.lt_of_lt_of_le hm hb) (by rw [← e]; push_cast; rfl)
  have : j * s < c * s := by omega
  exact Nat.lt_of_mul_lt_mul_right this

end Below

end Halo2.Gadgets
