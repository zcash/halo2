module

public import Halo2.Gadgets.Utilities.Reduction.Lemmas
public import Halo2.Gadgets.Utilities.Reduction.Canonical

/-!
# The reduction chip: the lemmas of `sound`

Range-checked cells hold limbs (`exists_limbs`), the gates of `enforce_rows` make the
two sides equal as integers (`Carries.sound`), and the canonicity check bounds the
integer that limbs encode (`Canonical.sound`).
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- Range-checked cells hold limbs. -/
theorem exists_limbs {n : ℕ} {x : ℕ → Fp} (h : ∀ i < n, Below (2 ^ 64) (x i)) :
    ∃ w : ℕ → ℕ, Limbs n x w := by
  have h' : ∀ i, ∃ w : ℕ, i < n → x i = (w : Fp) ∧ w < 2 ^ 64 := by
    intro i
    by_cases hi : i < n
    · obtain ⟨w, hw, e⟩ := h i hi
      exact ⟨w, fun _ => ⟨e, hw⟩⟩
    · exact ⟨0, fun h' => absurd h' hi⟩
  choose w hw using h'
  exact ⟨w, hw⟩

namespace Carries

/-- The gates of `enforce_rows` make the two sides equal as integers, when the cells of
each row hold limbs below `2 ^ 64` and a sum of at most four products of two limbs. -/
theorem sound {n : ℕ} {prod addend target carry : ℕ → Fp}
    (h : Constraints n prod addend target carry)
    {P A D : ℕ → ℕ} (hP : ∀ i < n, prod i = (P i : Fp)) (hPb : ∀ i < n, P i < 2 ^ 130)
    (hA : ∀ i < n, addend i = (A i : Fp)) (hAb : ∀ i < n, A i < 2 ^ 64)
    (hD : ∀ i < n, target i = (D i : Fp)) (hDb : ∀ i < n, D i < 2 ^ 64) :
    value n (fun i => P i + A i) = value n D := by
  have hc : ∀ i, ∃ c : ℕ, i ≤ n → c < 2 ^ 67 ∧ carry i = (c : Fp) := by
    intro i
    by_cases hi : i ≤ n
    · rcases Nat.eq_zero_or_pos i with rfl | hpos
      · exact ⟨0, fun _ => ⟨by norm_num, by simpa using h.first⟩⟩
      · obtain ⟨c, hc, e⟩ := h.range (i - 1) (by omega)
        refine ⟨c, fun _ => ⟨hc, ?_⟩⟩
        rw [← e, Nat.sub_add_cancel hpos]
    · exact ⟨0, fun h' => absurd h' hi⟩
  choose c hc using hc
  have hrow : ∀ i < n, c i + A i + P i = D i + c (i + 1) * 2 ^ 64 := by
    intro i hi
    have e := h.step i hi
    rw [(hc i (Nat.le_of_lt hi)).2, (hc (i + 1) hi).2, hP i hi, hA i hi, hD i hi] at e
    have e' : ((c i + A i + P i : ℕ) : Fp) = ((D i + c (i + 1) * 2 ^ 64 : ℕ) : Fp) := by
      push_cast
      linear_combination e
    have b1 := (hc i (Nat.le_of_lt hi)).1
    have b2 := (hc (i + 1) hi).1
    have b3 := hPb i hi
    have b4 := hAb i hi
    have b5 := hDb i hi
    refine natCast_inj_of_lt ?_ ?_ e'
    · unfold p
      omega
    · unfold p
      omega
  have hsum : ∀ k ≤ n, value k (fun i => P i + A i) = value k D + c k * 2 ^ (64 * k) := by
    intro k
    induction k with
    | zero =>
      intro _
      have h0 : c 0 = 0 := by
        have e := (hc 0 (Nat.zero_le n)).2
        rw [h.first] at e
        exact (natCast_inj_of_lt (by unfold p; omega)
          (lt_of_lt_of_le (hc 0 (Nat.zero_le n)).1 (by unfold p; norm_num)) (by simpa using e)).symm
      simp [value, h0]
    | succ k ih =>
      intro hk
      rw [value_succ, value_succ, ih (Nat.le_of_succ_le hk)]
      have e := hrow k hk
      have : 2 ^ (64 * (k + 1)) = 2 ^ 64 * 2 ^ (64 * k) := by rw [Nat.mul_succ, pow_add, mul_comm]
      rw [this]
      linear_combination (2 ^ (64 * k) : ℕ) * e
  have hn0 : c n = 0 := by
    have e := (hc n le_rfl).2
    rw [h.last] at e
    exact (natCast_inj_of_lt (by unfold p; omega)
      (lt_of_lt_of_le (hc n le_rfl).1 (by unfold p; norm_num)) (by simpa using e)).symm
  have := hsum n le_rfl
  rw [hn0, zero_mul, add_zero] at this
  exact this

end Carries

namespace Canonical

/-- The canonicity check makes limbs encode an integer below the modulus `m`, when
`max` holds the limbs of `m - 1`. -/
theorem sound {r c max carry : ℕ → Fp} (h : Constraints r c max carry) {m : ℕ}
    {w mw : ℕ → ℕ} (hr : Limbs 4 r w) (hmax : Limbs 4 max mw) (hm : value 4 mw + 1 = m) :
    value 4 w < m := by
  obtain ⟨cw, hc⟩ := exists_limbs h.c_range
  have e := Carries.sound h.rows (P := w) (A := cw) (D := mw)
    (fun i hi => (hr i hi).1) (fun i hi => lt_trans (hr i hi).2 (by norm_num))
    (fun i hi => (hc i hi).1) (fun i hi => (hc i hi).2)
    (fun i hi => (hmax i hi).1) (fun i hi => (hmax i hi).2)
  have hle : value 4 w ≤ value 4 (fun i => w i + cw i) :=
    Finset.sum_le_sum fun i _ => Nat.mul_le_mul_right _ (Nat.le_add_right _ _)
  omega

end Canonical

end Halo2.Gadgets.Utilities.Reduction
