module

public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Lemmas
public import Halo2.Gadgets.Ecc.AddIncomplete

/-!
# Sinsemilla with distinct `x`-coordinates: the lemmas of `sound`

No factor of a running product whose last value is not zero is zero
(`SinsemillaHash.factor_ne_zero`), so the gate `Sinsemilla differences are nonzero`
makes the operands of every addition differ in their `x`-coordinates, and the additions
of the symbols then compute the fold of `SinsemillaHashToPoint`
(`SinsemillaHash.fold_sound`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace SinsemillaHash

/-- No factor of a running product whose last value is not zero is zero. -/
theorem factor_ne_zero {c : ℕ} {d a : ℕ → Fp} (chain : ∀ i < c, d (i + 1) - d i * a i = 0)
    (hc : d c ≠ 0) : ∀ i < c, a i ≠ 0 := by
  have key : ∀ t ≤ c, d (c - t) ≠ 0 := by
    intro t
    induction t with
    | zero =>
      intro _
      simpa using hc
    | succ t ih =>
      intro ht
      have h := ih (by omega)
      obtain ⟨i, hi⟩ : ∃ i, i = c - (t + 1) := ⟨_, rfl⟩
      rw [show c - t = i + 1 by omega, sub_eq_zero.mp (chain i (by omega))] at h
      rw [← hi]
      exact left_ne_zero_of_mul h
  intro i hi
  have h := key (c - (i + 1)) (by omega)
  rw [show c - (c - (i + 1)) = i + 1 by omega, sub_eq_zero.mp (chain i hi)] at h
  exact right_ne_zero_of_mul h

/-- The additions of `c` symbols, from an accumulator that holds a point other than
the identity: the fold of `SinsemillaHashToPoint` over the symbols is a point, and
the last accumulator holds it. -/
theorem fold_sound (S : ℕ → Point) : ∀ (c : ℕ) (f : ℕ → ℕ) (gen acc sum : ℕ → Fp × Fp)
    (A : Point), A ≠ 0 → acc 0 = coords A →
    (∀ i < c, gen i = coords (S (f i)) ∧ S (f i) ≠ 0) →
    (∀ i < c, AddIncomplete.Constraints (gen i) (acc i) (sum i)) →
    (∀ i < c, AddIncomplete.Constraints (acc i) (sum i) (acc (i + 1))) →
    (∀ i < c, (gen i).1 ≠ (acc i).1 ∧ (acc i).1 ≠ (sum i).1) →
    ∃ P : Point, ((List.range c).map f).foldl
        (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) (some A) = some P ∧
      acc c = coords P ∧ P ≠ 0
  | 0, f, gen, acc, sum, A, hA, h0, _, _, _, _ => ⟨A, by simp, h0, hA⟩
  | c + 1, f, gen, acc, sum, A, hA, h0, hg, h1, h2, hd => by
    obtain ⟨hgen, hG⟩ := hg 0 (by omega)
    obtain ⟨d1, d2⟩ := hd 0 (by omega)
    rw [hgen, h0] at d1
    obtain ⟨n1, n2⟩ := ne_of_fst_ne d1
    obtain ⟨hs, hs0⟩ := (AddIncomplete.sound (h1 0 (by omega))).of_ne hG hA hgen h0 n1
    rw [h0, hs] at d2
    obtain ⟨n3, n4⟩ := ne_of_fst_ne d2
    obtain ⟨ha, ha0⟩ := (AddIncomplete.sound (h2 0 (by omega))).of_ne hA hs0 h0 hs n3
    have e1 : incompleteAdd (some A) (some (S (f 0))) = some (A + S (f 0)) :=
      incompleteAdd_of_ne hA hG (Ne.symm n1) fun e => n2 (by rw [e, neg_neg])
    have e2 : incompleteAdd (some (A + S (f 0))) (some A) = some (A + S (f 0) + A) :=
      incompleteAdd_of_ne (by rwa [add_comm]) hA (fun e => n3 (by rw [add_comm (S (f 0)), e]))
        fun e => n4 (by rw [add_comm (S (f 0)), e, neg_neg])
    have eA : A + (S (f 0) + A) = A + S (f 0) + A := by abel
    rw [eA] at ha ha0
    simp only [List.range_succ_eq_map, List.map_cons, List.map_map, List.foldl_cons, e1, e2]
    exact fold_sound S c (f ∘ Nat.succ) (fun i => gen (i + 1)) (fun i => acc (i + 1))
      (fun i => sum (i + 1)) _ ha0 ha (fun i hi => hg (i + 1) (by omega))
      (fun i hi => h1 (i + 1) (by omega)) (fun i hi => h2 (i + 1) (by omega))
      (fun i hi => hd (i + 1) (by omega))

end SinsemillaHash

end Halo2.Gadgets.Ecc.CompleteCurve
