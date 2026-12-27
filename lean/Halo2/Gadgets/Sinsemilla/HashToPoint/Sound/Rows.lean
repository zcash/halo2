module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Ecc.Sound
public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Sinsemilla.Spec
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Lemmas

/-!
# Sinsemilla `hash_to_point`: the rows hash the words they look up

Lemmas for the proof of `Halo2.Gadgets.Sinsemilla.HashToPoint.sound`, and for a
proof that the rows of a region are each a `Row`.

- `GeneratorTable.rangeTable`: the first column of a table of the generators, which
  the range checks of the chip look words up in, is a table of 10-bit words.
- `Row.of_gate` and `Row.of_gate_final` derive a `Row` from the lookup and the
  polynomials of the gate `Sinsemilla gate`, with `yA` the expression `Y_A` of the
  chip. `ne_zero_of_coords` is a fact about the constants of the chip that such a
  proof needs.
- `step` is what one `Row` computes, and `hash_rows` and `hashToPoint_rows` what any
  number of them compute, over `hashWords`, the accumulation of
  `SinsemillaHashToPoint` over words.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-! ## The generator table -/

/-- The first column of a table of the generators is a table of 10-bit words. -/
theorem GeneratorTable.rangeTable {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) : RangeTable 10 (T.map Prod.fst) := by
  intro t ht
  obtain ⟨⟨m, x, y⟩, h, rfl⟩ := List.mem_map.1 ht
  exact tbl.below h

/-! ## One row -/

/-- A row of the chip that is not the last of the hash (`q_s2` is `0` or `1`), from
its lookup and the polynomials of the Sinsemilla gate. The `y`-coordinates of the
accumulator on this row and the next are `Y_A / 2`. -/
theorem Row.of_gate {T : List (Fp × Fp × Fp)} {inv2 qs m xa xp l1 l2 xa' xp' l1' l2' : Fp}
    (h2 : 2 * inv2 = 1) (hqs : qs = 0 ∨ qs = 1)
    (lookup : (m, xp, (l1 + l2) * (xa - (l1 * l1 - xa - xp)) * inv2 - l1 * (xa - xp)) ∈ T)
    (secant : l2 * l2 - (xa' + (l1 * l1 - xa - xp) + xa) = 0)
    (ycheck : l2 * 4 * (xa - xa') -
      ((l1 + l2) * (xa - (l1 * l1 - xa - xp)) * 2 +
        (2 - qs * (qs - 1)) * ((l1' + l2') * (xa' - (l1' * l1' - xa' - xp'))) +
        qs * (qs - 1) * 2 * l1') = 0) :
    Row T m xa (yA xa xp l1 l2 * inv2) xp l1 l2 xa' (yA xa' xp' l1' l2' * inv2) where
  lookup := lookup
  ya_eq := by unfold yA; linear_combination (l1 + l2) * (xa - (l1 * l1 - xa - xp)) * h2
  secant := by linear_combination secant
  y_eq := by
    unfold yA
    rcases hqs with rfl | rfl
    · linear_combination inv2 * inv2 * ycheck +
        (-(l2 * (xa - xa')) * (2 * inv2 + 1) +
          ((l1 + l2) * (xa - (l1 * l1 - xa - xp)) +
            (l1' + l2') * (xa' - (l1' * l1' - xa' - xp'))) * inv2) * h2
    · linear_combination inv2 * inv2 * ycheck +
        (-(l2 * (xa - xa')) * (2 * inv2 + 1) +
          ((l1 + l2) * (xa - (l1 * l1 - xa - xp)) +
            (l1' + l2') * (xa' - (l1' * l1' - xa' - xp'))) * inv2) * h2

/-- The last row of a hash (`q_s2 = 2`), from its lookup and the polynomials of the
Sinsemilla gate. The `y`-coordinate of the final accumulator is the cell `ya'`,
which the chip holds in the `λ_1` column of the next row. -/
theorem Row.of_gate_final {T : List (Fp × Fp × Fp)}
    {inv2 qs m xa xp l1 l2 xa' xp' ya' l2' : Fp}
    (h2 : 2 * inv2 = 1) (hqs : qs = 2)
    (lookup : (m, xp, (l1 + l2) * (xa - (l1 * l1 - xa - xp)) * inv2 - l1 * (xa - xp)) ∈ T)
    (secant : l2 * l2 - (xa' + (l1 * l1 - xa - xp) + xa) = 0)
    (ycheck : l2 * 4 * (xa - xa') -
      ((l1 + l2) * (xa - (l1 * l1 - xa - xp)) * 2 +
        (2 - qs * (qs - 1)) * ((ya' + l2') * (xa' - (ya' * ya' - xa' - xp'))) +
        qs * (qs - 1) * 2 * ya') = 0) :
    Row T m xa (yA xa xp l1 l2 * inv2) xp l1 l2 xa' ya' where
  lookup := lookup
  ya_eq := by unfold yA; linear_combination (l1 + l2) * (xa - (l1 * l1 - xa - xp)) * h2
  secant := by linear_combination secant
  y_eq := by
    unfold yA
    subst hqs
    linear_combination inv2 * inv2 * ycheck +
      (-(l2 * (xa - xa') - ya') * (2 * inv2 + 1) +
        (l1 + l2) * (xa - (l1 * l1 - xa - xp)) * inv2) * h2

/-- One row computes `(Acc ⸭ S) ⸭ Acc`, when that is a point: the next accumulator
cells hold it, and it is not the identity. When it is `⊥` the row constrains
nothing useful. -/
theorem step {xa ya xp yp l1 l2 xa' ya' : Fp} {A S : Point}
    (hA : (xa, ya) = coords A) (hA0 : A ≠ 0) (hS : (xp, yp) = coords S) (hS0 : S ≠ 0)
    (hyp : yp = ya - l1 * (xa - xp))
    (hya : 2 * ya = (l1 + l2) * (xa - (l1 * l1 - xa - xp)))
    (hsec : l2 * l2 = xa' + (l1 * l1 - xa - xp) + xa)
    (hy : l2 * (xa - xa') = ya + ya')
    {A' : Point} (h : incompleteAdd (incompleteAdd (some A) (some S)) (some A) = some A') :
    (xa', ya') = coords A' ∧ A' ≠ 0 := by
  by_cases c1 : A = 0 ∨ S = 0 ∨ A = S ∨ A = -S
  · rw [show incompleteAdd (some A) (some S) = none from ite_eq_left c1] at h
    cases h
  rw [show incompleteAdd (some A) (some S) = some (A + S) from ite_eq_right c1] at h
  have hne : xa ≠ xp := by
    intro e
    have := eq_or_eq_neg_of_coords_fst_eq (P := A) (Q := S) (by rw [← hA, ← hS]; exact e)
    exact c1 (Or.inr (Or.inr this))
  obtain ⟨hR, hR0⟩ := incompleteAdd_sound (x_p := xa) (y_p := ya) (x_q := xp) (y_q := yp)
    (x_r := l1 * l1 - xa - xp) (y_r := l1 * (xa - (l1 * l1 - xa - xp)) - ya)
    (by subst hyp; ring) (by subst hyp; ring) hA0 hS0 hA hS hne
  by_cases c2 : A + S = 0 ∨ A = 0 ∨ A + S = A ∨ A + S = -A
  · rw [show incompleteAdd (some (A + S)) (some A) = none from ite_eq_left c2] at h
    cases h
  have hne' : l1 * l1 - xa - xp ≠ xa := by
    intro e
    have := eq_or_eq_neg_of_coords_fst_eq (P := A + S) (Q := A) (by rw [← hA, ← hR]; exact e)
    exact c2 (Or.inr (Or.inr this))
  rw [show incompleteAdd (some (A + S)) (some A) = some (A + S + A) from ite_eq_right c2] at h
  obtain rfl := Option.some.inj h
  have key : l2 * (xa - (l1 * l1 - xa - xp)) =
      ya - (l1 * (xa - (l1 * l1 - xa - xp)) - ya) := by linear_combination -hya
  have e1 : (xa' + xa + (l1 * l1 - xa - xp)) * (l1 * l1 - xa - xp - xa) *
      (l1 * l1 - xa - xp - xa) - (l1 * (xa - (l1 * l1 - xa - xp)) - ya - ya) *
      (l1 * (xa - (l1 * l1 - xa - xp)) - ya - ya) = 0 := by
    linear_combination
      (-((l1 * l1 - xa - xp - xa) * (l1 * l1 - xa - xp - xa))) * hsec +
        (l2 * (xa - (l1 * l1 - xa - xp)) +
          (ya - (l1 * (xa - (l1 * l1 - xa - xp)) - ya))) * key
  have e2 : (ya' + ya) * (l1 * l1 - xa - xp - xa) -
      (l1 * (xa - (l1 * l1 - xa - xp)) - ya - ya) * (xa - xa') = 0 := by
    linear_combination (-(l1 * l1 - xa - xp - xa)) * hy - (xa - xa') * key
  exact incompleteAdd_sound e1 e2 hR0 hA0 hR hA hne'

/-! ## Any number of rows -/

/-- Rows `0` to `n - 1` of the chip, starting from `Q`, hash the words they look
up: if the hash of those words is a point, then the accumulator cells of row `n`
hold it, and it is not the identity. The columns are given as functions of the
row, and the word of row `i` is the natural number `(m i).val`. -/
theorem hash_rows {S : ℕ → Point} {T : List (Fp × Fp × Fp)} (tbl : GeneratorTable S T)
    {Q : Point} (hQ0 : Q ≠ 0) (m xa ya xp l1 l2 : ℕ → Fp) (hQ : (xa 0, ya 0) = coords Q) :
    ∀ n : ℕ,
      (∀ i < n, Row T (m i) (xa i) (ya i) (xp i) (l1 i) (l2 i) (xa (i + 1)) (ya (i + 1))) →
      ∀ P : Point, hashWords S Q ((List.range n).map fun i => (m i).val) = some P →
        (xa n, ya n) = coords P ∧ P ≠ 0 := by
  intro n
  induction n with
  | zero =>
    intro _ P h
    obtain rfl : Q = P := by simpa [hashWords] using h
    exact ⟨hQ, hQ0⟩
  | succ n ih =>
    intro hrow P h
    rw [List.range_succ, List.map_append, List.map_singleton, hashWords_append_singleton] at h
    cases hacc : hashWords S Q ((List.range n).map fun i => (m i).val) with
    | none => rw [hacc] at h; simp [incompleteAdd] at h
    | some A =>
      rw [hacc] at h
      obtain ⟨hA, hA0⟩ := ih (fun i hi => hrow i (Nat.lt_succ_of_lt hi)) A hacc
      have row := hrow n (Nat.lt_succ_self n)
      obtain ⟨j, hj, e, hS0⟩ := tbl.row _ row.lookup
      obtain ⟨hm, hS⟩ := Prod.mk.inj e
      have hval : (m n).val = j := by
        rw [hm, ZMod.val_natCast_of_lt (Nat.lt_trans hj (by norm_num [p]))]
      rw [hval] at h
      exact step hA hA0 hS hS0 rfl row.ya_eq row.secant row.y_eq h

/-- `hash_rows` for `SinsemillaHashToPoint` of a message whose chunks are the words
that the rows look up. -/
theorem hashToPoint_rows {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) {Q : Point} (hQ0 : Q ≠ 0) (m xa ya xp l1 l2 : ℕ → Fp)
    (hQ : (xa 0, ya 0) = coords Q) (n : ℕ)
    (hrow : ∀ i < n,
      Row T (m i) (xa i) (ya i) (xp i) (l1 i) (l2 i) (xa (i + 1)) (ya (i + 1)))
    {M : List Bool} (hM : chunks M = (List.range n).map fun i => (m i).val)
    {P : Point} (h : hashToPoint S Q M = some P) :
    (xa n, ya n) = coords P ∧ P ≠ 0 := by
  rw [hashToPoint_eq, hM] at h
  exact hash_rows tbl hQ0 m xa ya xp l1 l2 hQ n hrow P h

/-! ## Constants of the chip -/

/-- A point whose `x`-coordinate cell holds a nonzero constant is not the identity. -/
theorem ne_zero_of_coords {Q : Point} {x y : ℕ} (h : coords Q = ((x : Fp), (y : Fp)))
    (h0 : 0 < x) (hp : x < p) : Q ≠ 0 := by
  intro e
  rw [e] at h
  have e1 : ((x : ℕ) : Fp) = 0 := (congrArg Prod.fst h).symm
  rw [ZMod.natCast_eq_zero_iff] at e1
  exact absurd (Nat.le_of_dvd h0 e1) (Nat.not_le.2 hp)

end Halo2.Gadgets.Sinsemilla.HashToPoint
