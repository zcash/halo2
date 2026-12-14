module

public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Region
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Rows

/-!
# Sinsemilla `hash_to_point`: the rows of a region are rows of the hash

Lemmas for the proof of `Halo2.Gadgets.Sinsemilla.HashToPoint.Columns.constraints`,
over the columns of a chip (`Columns` of `HashToPoint/Region.lean`).

- `Columns.Polys.rowGate` is the `RowGate` of a row whose selector `q_s1` is enabled,
  from the lookup and the polynomials of the row (`Columns.Polys.rowGate_enabled` for
  a selector that a transcription writes with `enabled`).
- `Columns.RowGate.row` and `Columns.RowGate.row_final` derive a `Row` from the
  `RowGate` of a row, and `Columns.rows` does so for every row of a region.
- `Columns.word_inner`, `Columns.word_last`, and `Columns.pieces_of_q` tie the words
  that the rows look up to the running sums of the pieces, from the value of `q_s2`,
  and `Columns.numWords_piecesOf` counts the words of the pieces.
- `Columns.init`, `Columns.rows_of_q`, `Columns.words`, and `Columns.out_eq` are the
  fields of `Constraints`, from the `RowGate` of every row, the value of `q_s2` on
  every row, the "Initial y_Q" gate, and the cells that the region fixes to the
  coordinates of `Q`.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

namespace Columns

variable {k : Columns} {T : List (Fp × Fp × Fp)} {r : Region Fp}

/-! ## One row -/

/-- The lookup and the polynomials of a row whose selector is enabled. -/
theorem Polys.rowGate {o : ℤ} {s : Fp} (h : k.Polys T r o s) (hs : s = 1) :
    k.RowGate T r o := by
  subst hs
  obtain ⟨⟨f0, f1, f2, hmem, e0, e1, e2, -⟩, sec, yc⟩ := h
  rw [one_mul] at e0 e1 e2 sec yc
  have e0' : k.word r o = f0 := e0
  have e1' : r.advice k.xP o + ((1 : Fp) - 1) *
      6200097879647205583499851243213148560621730003917924543823561700220554504799 = f1 := e1
  have e2' : (r.advice k.lambda1 o + r.advice k.lambda2 o) *
          (r.advice k.xA o -
            (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
          inv2 -
        r.advice k.lambda1 o * (r.advice k.xA o - r.advice k.xP o) +
      ((1 : Fp) - 1) *
        21285653556795296467031706491948305595095309413618206259690549906869937136771 = f2 := e2
  rw [sub_self, zero_mul, add_zero] at e1' e2'
  subst e0' e1' e2'
  exact ⟨hmem, sec, yc⟩

/-- The lookup and the polynomials of a row, with the selectors as a transcription
states them: `q_s1` is among those that the row enables. -/
theorem Polys.rowGate_enabled {o : ℤ} {on : List ℕ} {sel : ℕ}
    (h : k.Polys T r o (enabled on sel)) (hs : sel ∈ on) : k.RowGate T r o :=
  h.rowGate (by simp [enabled, hs])

/-- A row that is not the last of the hash: `q_s2` is `0` or `1`. -/
theorem RowGate.row {o : ℤ} (g : k.RowGate T r o)
    (hq : r.fixed k.qS2 o = 0 ∨ r.fixed k.qS2 o = 1) :
    Row T (k.word r o) (r.advice k.xA o) (k.ya r o) (r.advice k.xP o)
      (r.advice k.lambda1 o) (r.advice k.lambda2 o) (r.advice k.xA (o + 1)) (k.ya r (o + 1)) :=
  Row.of_gate two_mul_inv_two hq g.mem g.secant g.ycheck

/-- The last row of the hash: `q_s2` is `2`, and the next row holds the final `y_a`
in the column of `λ_1`. -/
theorem RowGate.row_final {o : ℤ} (g : k.RowGate T r o) (hq : r.fixed k.qS2 o = 2) :
    Row T (k.word r o) (r.advice k.xA o) (k.ya r o) (r.advice k.xP o)
      (r.advice k.lambda1 o) (r.advice k.lambda2 o) (r.advice k.xA (o + 1))
      (r.advice k.lambda1 (o + 1)) :=
  Row.of_gate_final two_mul_inv_two hq g.mem g.secant g.ycheck

/-- The word of a row within a message piece. -/
theorem word_inner {o : ℤ} (hq : r.fixed k.qS2 o = 1) :
    k.word r o = r.advice k.z o - r.advice k.z (o + 1) * 1024 := by
  unfold word; rw [hq]; ring

/-- The word of the last row of a message piece. -/
theorem word_last {o : ℤ} (hq : r.fixed k.qS2 o = 0 ∨ r.fixed k.qS2 o = 2) :
    k.word r o = r.advice k.z o := by
  unfold word; rcases hq with hq | hq <;> rw [hq] <;> ring

/-- The gate "Initial y_Q": the accumulator starts with the fixed `y_Q`. -/
theorem ya_init (g : k.InitialYQ r 0) : k.ya r 0 = r.fixed k.yQ 0 := by
  have e : r.fixed k.yQ 0 * 2 -
      (r.advice k.lambda1 0 + r.advice k.lambda2 0) *
        (r.advice k.xA 0 -
          (r.advice k.lambda1 0 * r.advice k.lambda1 0 - r.advice k.xA 0 - r.advice k.xP 0)) =
      0 := g
  unfold ya yA
  linear_combination (-inv2 : Fp) * e + r.fixed k.yQ 0 * two_mul_inv_two

/-! ## The pieces on the rows -/

/-- The number of words of the pieces is the sum of the numbers of words. -/
theorem numWords_piecesOf (z : ℕ → Fp) : ∀ (ns : List ℕ) (s : ℕ),
    numWords (piecesOf z s ns) = ns.sum
  | [], _ => rfl
  | n :: ns, s => by
    have ih := numWords_piecesOf z ns (s + n)
    unfold numWords at ih ⊢
    simp only [piecesOf, List.map_cons, List.sum_cons, ih]

/-- Rows whose `q_s2` is that of a message tie the looked-up words to the running
sums of its pieces. -/
theorem pieces_of_q {z m q : ℕ → Fp}
    (hinner : ∀ i, q i = 1 → m i = z i - z (i + 1) * 1024)
    (hlast : ∀ i, q i = 0 ∨ q i = 2 → m i = z i) :
    ∀ (ns : List ℕ) (s : ℕ), (∀ n ∈ ns, 0 < n) →
      (∀ i < ns.sum, q (s + i) = ((qOf ns i : ℕ) : Fp)) → Pieces z m s (piecesOf z s ns)
  | [], _, _, _ => trivial
  | n :: ns, s, hpos, hq => by
    have hn : 0 < n := hpos n (by simp)
    show 0 < n ∧ z s = z s ∧ (∀ i, s ≤ i → i + 1 < s + n → m i = z i - z (i + 1) * 1024) ∧
      m (s + n - 1) = z (s + n - 1) ∧ Pieces z m (s + n) (piecesOf z (s + n) ns)
    refine ⟨hn, rfl, fun i h1 h2 => ?_, ?_,
      pieces_of_q hinner hlast ns (s + n) (fun m hm => hpos m (List.mem_cons_of_mem _ hm))
        fun i hi => ?_⟩
    · have e := hq (i - s) (by rw [List.sum_cons]; omega)
      have v : qOf (n :: ns) (i - s) = 1 := by unfold qOf; rw [ite_eq_left (by omega)]
      rw [v, show s + (i - s) = i by omega, Nat.cast_one] at e
      exact hinner i e
    · have e := hq (n - 1) (by rw [List.sum_cons]; omega)
      have v : qOf (n :: ns) (n - 1) = 0 ∨ qOf (n :: ns) (n - 1) = 2 := by
        unfold qOf
        rw [ite_eq_right (by omega), ite_eq_left (by omega)]
        cases ns <;> simp
      rw [show s + (n - 1) = s + n - 1 by omega] at e
      refine hlast _ ?_
      rcases v with v | v <;> rw [v] at e
      · exact Or.inl (e.trans Nat.cast_zero)
      · exact Or.inr (e.trans Nat.cast_ofNat)
    · have e := hq (n + i) (by rw [List.sum_cons]; omega)
      have v : qOf (n :: ns) (n + i) = qOf ns i := by
        conv_lhs => unfold qOf
        rw [ite_eq_right (by omega), ite_eq_right (by omega), Nat.add_sub_cancel_left]
      rw [v, ← Nat.add_assoc] at e
      exact e

/-! ## The region -/

/-- The rows of a region that hashes `n` words: each is a `Row`, over the cells of
the chip's columns by offset. -/
theorem rows {n : ℕ} (hg : ∀ i : ℕ, i < n → k.RowGate T r (i : ℤ))
    (hq : ∀ i : ℕ, i + 1 < n → r.fixed k.qS2 (i : ℤ) = 0 ∨ r.fixed k.qS2 (i : ℤ) = 1)
    (hq' : ∀ i : ℕ, i + 1 = n → r.fixed k.qS2 (i : ℤ) = 2) : ∀ i : ℕ, i < n →
    Row T (k.word r (i : ℤ)) (r.advice k.xA (i : ℤ)) (k.yaFn r n i)
      (r.advice k.xP (i : ℤ)) (r.advice k.lambda1 (i : ℤ)) (r.advice k.lambda2 (i : ℤ))
      (r.advice k.xA ((i + 1 : ℕ) : ℤ)) (k.yaFn r n (i + 1)) := by
  intro i hi
  unfold yaFn
  rw [ite_eq_left hi]
  by_cases h : i + 1 < n
  · rw [ite_eq_left h, Nat.cast_succ]
    exact (hg i hi).row (hq i h)
  · have e : i + 1 = n := by omega
    rw [ite_eq_right h, ← e, Nat.cast_succ]
    exact (hg i hi).row_final (hq' i e)

/-! ## The fields of the constraints -/

section Fields
variable (ns : List ℕ) (hpos : ∀ n ∈ ns, 0 < n)
include hpos

/-- The accumulator of the first row is `Q`: from the cells that the region fixes to
the coordinates `(x, y)` of `Q`, and the "Initial y_Q" gate. -/
theorem init (hne : ns ≠ []) {x y : Fp} {Q : Point} (hx : r.advice k.xA 0 = x)
    (hy : r.fixed k.yQ 0 = y) (hinit : k.InitialYQ r 0) (hQ : coords Q = (x, y)) :
    (r.advice k.xA ((0 : ℕ) : ℤ), k.yaFn r ns.sum 0) = coords Q := by
  have h0 : 0 < ns.sum := by
    cases ns with
    | nil => exact absurd rfl hne
    | cons n ns =>
      have := hpos n (by simp)
      rw [List.sum_cons]
      omega
  rw [hQ]
  unfold yaFn
  rw [ite_eq_left h0, Nat.cast_zero]
  exact Prod.ext hx ((ya_init hinit).trans hy)

/-- Every row of a message whose pieces have `ns` words is a `Row`: from the lookup
and the gate of every row, and the value of `q_s2` on every row. -/
theorem rows_of_q (hne : ns ≠ []) (hg : ∀ i : ℕ, i < ns.sum → k.RowGate T r (i : ℤ))
    (hq : ∀ i : ℕ, i < ns.sum → r.fixed k.qS2 (i : ℤ) = ((qOf ns i : ℕ) : Fp)) :
    ∀ i : ℕ, i < numWords (piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns) →
      Row T (k.word r (i : ℤ)) (r.advice k.xA (i : ℤ)) (k.yaFn r ns.sum i)
        (r.advice k.xP (i : ℤ)) (r.advice k.lambda1 (i : ℤ)) (r.advice k.lambda2 (i : ℤ))
        (r.advice k.xA ((i + 1 : ℕ) : ℤ)) (k.yaFn r ns.sum (i + 1)) := by
  rw [numWords_piecesOf]
  refine rows hg (fun i hi => ?_) (fun i hi => ?_)
  · have e := hq i (by omega)
    rcases qOf_lt ns i hi with v | v <;> rw [v] at e
    · exact Or.inl (e.trans Nat.cast_zero)
    · exact Or.inr (e.trans Nat.cast_one)
  · have e := hq i (by omega)
    rw [qOf_last ns i hpos hne hi] at e
    exact e.trans Nat.cast_ofNat

/-- The words that the rows look up are those of the running sums of the pieces: from
the value of `q_s2` on every row. -/
theorem words
    (hq : ∀ i : ℕ, i < ns.sum → r.fixed k.qS2 (i : ℤ) = ((qOf ns i : ℕ) : Fp)) :
    Pieces (fun i : ℕ => r.advice k.z (i : ℤ)) (fun i : ℕ => k.word r (i : ℤ)) 0
      (piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns) := by
  refine pieces_of_q (q := fun i : ℕ => r.fixed k.qS2 (i : ℤ)) (fun i h => ?_)
    (fun i h => word_last h) ns 0 hpos (fun i hi => ?_)
  · show k.word r (i : ℤ) = r.advice k.z (i : ℤ) - r.advice k.z ((i + 1 : ℕ) : ℤ) * 1024
    rw [Nat.cast_succ]
    exact word_inner h
  · show r.fixed k.qS2 ((0 + i : ℕ) : ℤ) = _
    rw [Nat.zero_add]
    exact hq i hi

omit hpos in
/-- The output is the accumulator after the last row, whose `y`-coordinate the
region holds in the column of `λ_1`. -/
theorem out_eq :
    (r.advice k.xA (ns.sum : ℤ), r.advice k.lambda1 (ns.sum : ℤ)) =
      (r.advice k.xA ((numWords (piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns) : ℕ) : ℤ),
        k.yaFn r ns.sum (numWords (piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns))) := by
  rw [numWords_piecesOf]
  unfold yaFn
  rw [ite_eq_right (lt_irrefl _)]

end Fields

end Columns

end Halo2.Gadgets.Sinsemilla.HashToPoint
