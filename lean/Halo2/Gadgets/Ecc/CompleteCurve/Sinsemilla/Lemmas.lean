module

public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Defs
public import Halo2.Gadgets.Utilities.Reduction
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words

/-!
# Sinsemilla with distinct `x`-coordinates: what both directions use

The chunks of a message are its symbols (`chunks_eq_symbols`), each below `2 ^ 10`, and
the bit cells of a symbol hold its bits (`SinsemillaHash.symbolBit_eq`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

/-! ## The symbols of a message -/

/-- The integer of at most `w` bits, as a sum over `w` positions. -/
theorem lebs2ip_eq_sum : ∀ (L : List Bool) (w : ℕ), L.length ≤ w →
    lebs2ip L = ∑ j ∈ Finset.range w, (L.getD j false).toNat * 2 ^ j
  | [], w, _ => by simp [lebs2ip]
  | a :: L, 0, h => by simp at h
  | a :: L, w + 1, h => by
    have e : lebs2ip (a :: L) = a.toNat + 2 * lebs2ip L := rfl
    rw [e, lebs2ip_eq_sum L w (by simpa using h), Finset.sum_range_succ', Finset.mul_sum]
    simp only [List.getD_cons_succ, List.getD_cons_zero, pow_zero, mul_one, pow_succ]
    rw [add_comm]
    congr 1
    exact Finset.sum_congr rfl fun j _ => by ring

theorem symbol_lt (M : List Bool) (i : ℕ) : symbol M i < 2 ^ 10 :=
  Bits.ofBits_lt 10 fun j => M.getD (10 * i + j) false

/-- The chunks of a message are its symbols. -/
theorem chunks_eq_symbols (M : List Bool) :
    Sinsemilla.chunks M = (List.range ((M.length + 9) / 10)).map (symbol M) := by
  suffices h : ∀ (n : ℕ) (M : List Bool), M.length = n →
      Sinsemilla.chunks M = (List.range ((n + 9) / 10)).map (symbol M) from h _ M rfl
  intro n
  induction n using Nat.strong_induction_on with
  | _ n ih =>
    intro M hM
    obtain _ | ⟨a, as⟩ := M
    · subst hM
      simp [Sinsemilla.chunks_nil]
    · have hn : 0 < n := by
        rw [← hM]
        simp
      have hd := ih (n - 10) (by omega) ((a :: as).drop 10) (by
        simp only [List.length_cons] at hM
        simp only [List.drop_succ_cons, List.length_drop]
        omega)
      have ht : (a :: as).toChunks 10
          = (a :: as).take 10 :: ((a :: as).drop 10).toChunks 10 :=
        Sinsemilla.toChunks_cons 9 a as
      unfold Sinsemilla.chunks at hd ⊢
      rw [ht, List.map_cons, hd,
        show (n + 9) / 10 = (n - 10 + 9) / 10 + 1 by omega, List.range_succ_eq_map,
        List.map_cons, List.map_map]
      congr 1
      · rw [lebs2ip_eq_sum _ 10 (by simp)]
        refine Finset.sum_congr rfl fun j hj => ?_
        have hj' := Finset.mem_range.mp hj
        obtain _ | j := j
        · simp
        · have hj9 : j < 9 := by omega
          simp [List.getD_eq_getElem?_getD, hj9]
      · refine List.map_congr_left fun i _ => ?_
        simp only [Function.comp, symbol, List.getD_eq_getElem?_getD, List.drop_succ_cons,
          List.getElem?_drop]
        refine Finset.sum_congr rfl fun x _ => ?_
        rw [show 10 * i.succ + x = 9 + (10 * i + x) + 1 by omega, List.getElem?_cons_succ]

namespace SinsemillaHash

theorem symbolBit_eq {n : ℕ} {bit : ℕ → Fp} {M : List Bool} (hM : M.length = n)
    (hb : ∀ i < n, bit i = (((M.getD i false).toNat : ℕ) : Fp)) (i j : ℕ) :
    symbolBit n bit i j = (((M.getD (10 * i + j) false).toNat : ℕ) : Fp) := by
  unfold symbolBit
  split_ifs with hlt
  · exact hb _ hlt
  · have hlen : M.length ≤ 10 * i + j := by omega
    simp [List.getD_eq_getElem?_getD, List.getElem?_eq_none hlen]

theorem symbol_cast (M : List Bool) (i : ℕ) :
    ((symbol M i : ℕ) : Fp)
      = ∑ j ∈ Finset.range 10,
          (((M.getD (10 * i + j) false).toNat : ℕ) : Fp) * ((2 ^ j : ℕ) : Fp) := by
  unfold symbol
  push_cast
  rfl

end SinsemillaHash

end Halo2.Gadgets.Ecc.CompleteCurve
