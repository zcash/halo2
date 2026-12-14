module

public import Halo2.Gadgets.Pasta.Curve

/-!
# Range bounds on field elements

`Below n x` says that the field element `x` is a natural number less than `n`.
The lemmas here derive such bounds from hypotheses in the shape of the range
constraints of the halo2 gadgets: a lookup of a 10-bit word, a running sum of
such words, and the short range check of `LookupRangeCheckConfig`. They do not
depend on any transcription of a circuit.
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

namespace Below

variable {a b c : ℕ} {x y z : Fp}

/-- A bound can be weakened. -/
theorem mono (h : a ≤ b) (hx : Below a x) : Below b x :=
  let ⟨j, hj, e⟩ := hx
  ⟨j, Nat.lt_of_lt_of_le hj h, e⟩

/-- The cast of a natural number less than `a` is below `a`. -/
theorem natCast {j : ℕ} (h : j < a) : Below a (j : Fp) := ⟨j, h, rfl⟩

/-- Zero is below every positive bound. -/
theorem zero (h : 0 < a) : Below a (0 : Fp) := ⟨0, h, by simp⟩

/-- A value below `2` satisfies the Boolean constraint's conclusion. -/
theorem eq_zero_or_one (hx : Below 2 x) : x = 0 ∨ x = 1 := by
  obtain ⟨j, hj, rfl⟩ := hx
  interval_cases j <;> simp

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

/-- The sum of a value below `a` and a value below `b`. -/
theorem add (hx : Below a x) (hy : Below b y) : Below (a + b) (x + y) := by
  obtain ⟨i, hi, rfl⟩ := hx
  obtain ⟨j, hj, rfl⟩ := hy
  exact ⟨i + j, by omega, by push_cast; rfl⟩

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

/-- The short range check of `LookupRangeCheckConfig`: `x` is a 10-bit word, the
"Short lookup bitshift" gate sets `y = x * 2^10 * c` where the fixed cell `c` holds
`inv`, the inverse of `2^k`, and `y` is a 10-bit word. Then `x` is a `k`-bit value. -/
theorem Below.of_short_range_check {k inv : ℕ} {x y c : Fp} (hk : k ≤ 10)
    (hinv : 2 ^ k * inv % p = 1) (hx : Below (2 ^ 10) x) (hc : c = (inv : Fp))
    (gate : x * 1024 * c - y = 0) (hy : Below (2 ^ 10) y) : Below (2 ^ k) x := by
  subst hc
  have hinv' : (2 : Fp) ^ k * (inv : Fp) = 1 := by
    have h := natCast_eq_of_mod_eq (i := 2 ^ k * inv) (j := 1)
      (by rw [hinv, Nat.mod_eq_of_lt (by decide)])
    simpa using h
  have h1024 : (1024 : Fp) = 2 ^ (10 - k) * 2 ^ k := by
    rw [← pow_add, Nat.sub_add_cancel hk]; norm_num
  have hy' : y = x * ((2 ^ (10 - k) : ℕ) : Fp) := by
    rw [← sub_eq_zero.1 gate, h1024]
    push_cast
    linear_combination x * 2 ^ (10 - k) * hinv'
  rw [hy'] at hy
  have hle : 2 ^ (10 - k) ≤ 2 ^ 10 := Nat.pow_le_pow_right (by decide) (Nat.sub_le 10 k)
  refine Below.of_mul (s := 2 ^ (10 - k)) ?_ (by decide) ?_ hx hy
  · exact Nat.le_trans (Nat.mul_le_mul_left _ hle) (by decide)
  · rw [← pow_add, Nat.add_sub_cancel' hk]

end Halo2.Gadgets
