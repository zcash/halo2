module

public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Lemmas
public import Halo2.Gadgets.Ecc.AddIncomplete

/-!
# Sinsemilla with distinct `x`-coordinates: the cells that the chip assigns

The cells of the additions region for symbols whose fold is a point
(`SinsemillaHash.fold_complete`). A fold from `⊥` stays `⊥` (`SinsemillaHash.foldl_none`).
A commitment that is a point is a hash that is a point (`SinsemillaCommit.commit_eq_some`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace SinsemillaHash

theorem incompleteAdd_some (P Q : Point) : incompleteAdd (some P) (some Q)
    = if P = 0 ∨ Q = 0 ∨ P = Q ∨ P = -Q then none else some (P + Q) := rfl

theorem incompleteAdd_none (a : Option Point) : incompleteAdd none a = none := rfl

/-- A fold of `SinsemillaHashToPoint` from `⊥` is `⊥`. -/
theorem foldl_none (S : ℕ → Point) (l : List ℕ) :
    l.foldl (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) none = none := by
  induction l with
  | nil => rfl
  | cons m l ih => simpa [incompleteAdd] using ih

/-- Cells of the additions region for `c` symbols whose fold is a point, from any
accumulator and any product that is not zero. -/
theorem fold_complete (S : ℕ → Point) : ∀ (c : ℕ) (f : ℕ → ℕ) (A P : Point) (d0 : Fp),
    d0 ≠ 0 →
    ((List.range c).map f).foldl
      (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) (some A) = some P →
    ∃ (acc sum : ℕ → Fp × Fp) (d : ℕ → Fp), acc 0 = coords A ∧ d 0 = d0 ∧ d c ≠ 0 ∧
      acc c = coords P ∧
      (∀ i < c, AddIncomplete.Constraints (coords (S (f i))) (acc i) (sum i)) ∧
      (∀ i < c, AddIncomplete.Constraints (acc i) (sum i) (acc (i + 1))) ∧
      ∀ i < c, d (i + 1)
        - d i * ((coords (S (f i))).1 - (acc i).1) * ((acc i).1 - (sum i).1) = 0
  | 0, f, A, P, d0, hd0, h => by
    have e : A = P := by simpa using h
    exact ⟨fun _ => coords A, fun _ => (0, 0), fun _ => d0, rfl, rfl, hd0, by rw [e],
      fun i hi => absurd hi (by omega), fun i hi => absurd hi (by omega),
      fun i hi => absurd hi (by omega)⟩
  | c + 1, f, A, P, d0, hd0, h => by
    simp only [List.range_succ_eq_map, List.map_cons, List.map_map, List.foldl_cons] at h
    by_cases hc1 : A = 0 ∨ S (f 0) = 0 ∨ A = S (f 0) ∨ A = -S (f 0)
    · rw [incompleteAdd_some, ite_eq_left hc1, incompleteAdd_none, foldl_none] at h
      cases h
    rw [incompleteAdd_some, ite_eq_right hc1] at h
    by_cases hc2 : A + S (f 0) = 0 ∨ A = 0 ∨ A + S (f 0) = A ∨ A + S (f 0) = -A
    · rw [incompleteAdd_some, ite_eq_left hc2, foldl_none] at h
      cases h
    rw [incompleteAdd_some, ite_eq_right hc2] at h
    simp only [not_or] at hc1 hc2
    obtain ⟨hA, hS, n1, n2⟩ := hc1
    obtain ⟨m1, -, m2, m3⟩ := hc2
    have hSA : S (f 0) ≠ A := Ne.symm n1
    have hSnA : S (f 0) ≠ -A := fun e => n2 (by rw [e, neg_neg])
    have hsum : S (f 0) + A ≠ 0 := by rwa [add_comm]
    have hAs : A ≠ S (f 0) + A := fun e => m2 (by rw [add_comm A, ← e])
    have hAns : A ≠ -(S (f 0) + A) := fun e => m3 (by
      rw [add_comm A]
      exact (neg_eq_iff_eq_neg.mpr e).symm)
    have x1 : (coords (S (f 0))).1 - (coords A).1 ≠ 0 := sub_ne_zero.mpr fun e =>
      (eq_or_eq_neg_of_coords_fst_eq e).elim hSA hSnA
    have x2 : (coords A).1 - (coords (S (f 0) + A)).1 ≠ 0 := sub_ne_zero.mpr fun e =>
      (eq_or_eq_neg_of_coords_fst_eq e).elim hAs hAns
    obtain ⟨acc, sum, d, ha0, hd, hdc, haP, c1, c2, c3⟩ := fold_complete S c (f ∘ Nat.succ)
      (A + S (f 0) + A) P _ (mul_ne_zero (mul_ne_zero hd0 x1) x2) h
    have eA : A + (S (f 0) + A) = A + S (f 0) + A := by abel
    refine ⟨fun | 0 => coords A | i + 1 => acc i, fun | 0 => coords (S (f 0) + A) | i + 1 => sum i,
      fun | 0 => d0 | i + 1 => d i, rfl, rfl, hdc, haP, ?_, ?_, ?_⟩
    · rintro (_ | i) hi
      · exact AddIncomplete.complete hS hA hSA hSnA
      · exact c1 i (by omega)
    · rintro (_ | i) hi
      · have h2 := AddIncomplete.complete hA hsum hAs hAns
        rw [eA, ← ha0] at h2
        exact h2
      · exact c2 i (by omega)
    · rintro (_ | i) hi
      · exact sub_eq_zero.mpr hd
      · exact c3 i (by omega)

/-- The bit cells of the symbols over `n` bit cells depend on those cells only. -/
theorem symbolBit_congr {n : ℕ} {f g : ℕ → Fp} (h : ∀ i < n, f i = g i) :
    symbolBit n f = symbolBit n g := by
  funext i j
  unfold symbolBit
  split_ifs with hlt
  · exact h _ hlt
  · rfl

end SinsemillaHash

namespace SinsemillaCommit

/-- A commitment that is a point is a hash that is a point, plus the multiple of `R` by
the randomness. -/
theorem commit_eq_some {S : ℕ → Point} {Q R P : Point} {r : ℕ} {M : List Bool}
    (h : Sinsemilla.commit S Q R r M = some P) :
    ∃ H : Point, Sinsemilla.hashToPoint S Q M = some H ∧ H + r • R = P := by
  unfold Sinsemilla.commit at h
  exact Option.map_eq_some_iff.mp h

end SinsemillaCommit

end Halo2.Gadgets.Ecc.CompleteCurve
