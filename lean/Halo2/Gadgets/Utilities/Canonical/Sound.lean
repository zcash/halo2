module

public import Halo2.Gadgets.Utilities.Range

/-!
# Canonical encodings of base-field elements: the lemma of `sound`

A gadget that decomposes a field element into a low part `lo` of 254 bits and a top
bit checks that the decomposition is canonical: when the top bit is set, `lo` is less
than `t_p`, where `p = 2^254 + t_p`. It checks this with a running sum of the shifted
low part `lo + B - t_p`, for a bound `B` that is at least `t_p`: the shifted low part
is below `B` exactly when `lo` is less than `t_p`. The CommitIvk and NoteCommit
gadgets of the Orchard circuit make this check.

`canonical_val` is the argument of a proof of `sound`: a decomposition that passes
the check is the natural number of the field element. The lemmas that a proof of
`complete` needs are in `Halo2/Gadgets/Utilities/Canonical/Assignment.lean`.
Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Canonical
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The canonicity argument. A field element is `lo + 2^254 top` for a number `lo`
below `2^254` and a bit `top`. When `top` is set, `lo` is below a bound `B` of at
most `2^140`, and `lo + B - t_p` is also below `B` as a field element, which makes
`lo` less than `t_p`. Then `lo + 2^254 top` is less than the modulus: it is the
natural number of the field element. -/
theorem canonical_val {x : Fp} {lo top B : ℕ}
    (hx : x = (lo : Fp) + (top : Fp) * ((2 ^ 254 : ℕ) : Fp))
    (hlo : lo < 2 ^ 254) (htop : top ≤ 1) (hB : B ≤ 2 ^ 140)
    (hc : top = 1 → lo < B ∧
      ∃ p : ℕ, p < B ∧ (lo : Fp) + (B : Fp) + ((2 ^ 254 : ℕ) : Fp) = (p : Fp)) :
    x.val = lo + 2 ^ 254 * top := by
  rcases Nat.le_one_iff_eq_zero_or_eq_one.1 htop with rfl | rfl
  · rw [hx]
    simp only [Nat.cast_zero, zero_mul, add_zero, Nat.mul_zero]
    exact val_natCast_of_lt hlo
  · obtain ⟨hloB, p, hp, e⟩ := hc rfl
    have e' : ((lo + B + 2 ^ 254 : ℕ) : Fp) = (p : Fp) := by push_cast; exact e
    have hmod := (ZMod.natCast_eq_natCast_iff' _ _ Pasta.p).1 e'
    have hpq : p < Pasta.p := by have := two_pow_254_lt_p; omega
    rw [Nat.mod_eq_of_lt hpq] at hmod
    have hdm := Nat.div_add_mod (lo + B + 2 ^ 254) Pasta.p
    rw [hmod] at hdm
    generalize (lo + B + 2 ^ 254) / Pasta.p = k at hdm
    have hlt : lo + 2 ^ 254 < Pasta.p := by
      rw [p_eq] at hdm ⊢
      simp only [tp] at hdm ⊢
      rcases Nat.lt_or_ge k 1 with hk | hk
      · obtain rfl : k = 0 := by omega
        omega
      · rcases Nat.lt_or_ge k 2 with hk2 | hk2
        · obtain rfl : k = 1 := by omega
          omega
        · have := Nat.mul_le_mul_left (2 ^ 254 + 0x224698fc094cf91b992d30ed00000001) hk2
          omega
    have hx' : x = ((lo + 2 ^ 254 * 1 : ℕ) : Fp) := by rw [hx]; push_cast; ring
    rw [hx']
    exact ZMod.val_natCast_of_lt (by omega)

end Halo2.Gadgets.Utilities.Canonical
