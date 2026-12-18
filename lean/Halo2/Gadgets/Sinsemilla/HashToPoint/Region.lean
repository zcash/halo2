module

public import Halo2.Proofs.Prelude
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Lemmas

/-!
# Sinsemilla `hash_to_point`: a region, over the columns of a chip

A circuit may configure several Sinsemilla chips, each over its own columns, and a
transcription states the gates and the lookup of each as definitions of its own. What
the cells of a `hash_to_point` region of a chip satisfy is stated here once, over the
columns of the chip (`Columns`), any message, and no transcription, so that a proof
about a circuit shows only what its transcription says of each row.
`Columns.constraints` and `Columns.contract` of `Halo2.Gadgets.Sinsemilla.HashToPoint`
conclude the `Constraints` and the `Contract` of the instruction from these
definitions and the lemmas of `HashToPoint/Sound/Region.lean`. This module holds
what both directions use.

- `Columns.Polys` is the lookup and the two polynomials of the "Sinsemilla gate" on
  one row, as `halo2_gadgets/src/sinsemilla/chip.rs` configures them and so as a
  transcription states them, `Columns.InitialYQ` is the polynomial of the gate
  "Initial y_Q", and `Columns.RowGate` is what a `Polys` says where the selector `q_s1`
  is enabled (`Columns.Polys.rowGate`, and `Columns.Polys.rowGate_enabled` for a
  selector that a transcription writes with `enabled`). `Columns.RowGate.polys` and
  `Columns.RowGate.polys_enabled` are the converses, for a proof that a region
  satisfies its shape.
- `Columns.qOf` is the value that `hash_to_point` fixes `q_s2` to on each row of a
  message, from the number of words of each of its pieces, and `Columns.piecesOf` is
  the pieces of such a message: the cells of the running sum on the first row of each.
  `Columns.qOf_lt`, `Columns.qOf_last`, `Columns.qOf_inner`, `Columns.qOf_piece_last`,
  and `Columns.qOf_rest` give the value of `q_s2` by the place of the row in its piece.

A proof about a circuit gives one lemma for each chip, that its gate and its lookup
are a `Polys`, and for each shape the gate, the lookup, and the `q_s2` cell of every
row, which it reads from the shape by name.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- The columns of a Sinsemilla chip (`SinsemillaConfig`): the advice columns of
`x_a`, `x_p`, the running sum `z` (`bits`), `λ_1`, and `λ_2`, and the fixed columns
of `q_s2` and of the fixed `y_Q`. -/
structure Columns where
  /-- The advice column of the `x`-coordinate of the accumulator. -/
  xA : ℕ
  /-- The advice column of the `x`-coordinate of the looked-up generator. -/
  xP : ℕ
  /-- The advice column of the running sum of a message piece. -/
  z : ℕ
  /-- The advice column of the first slope. -/
  lambda1 : ℕ
  /-- The advice column of the second slope. -/
  lambda2 : ℕ
  /-- The fixed column of `q_s2`. -/
  qS2 : ℕ
  /-- The fixed column of the `y`-coordinate of `Q`. -/
  yQ : ℕ

namespace Columns

/-- The inverse of 2 in the base field, which the chip halves `Y_A` with. -/
abbrev inv2 : Fp :=
  14474011154664524427946373126085988481681528240970780357977338382174983815169

section Polys
variable (k : Columns) (T : List (Fp × Fp × Fp)) (r : Region Fp)

/- Numbers as a transcription writes them: natural numbers cast into the field. -/
local instance (n : Nat) : OfNat Fp n := ⟨((n : Nat) : Fp)⟩

/-- The lookup and the polynomials of the "Sinsemilla gate" at an offset, as the chip
configures them over its columns, with `s` the value of the selector `q_s1`. -/
structure Polys (o : ℤ) (s : Fp) : Prop where
  /-- The word, and the coordinates of the generator, are a row of the table. -/
  lookup : ∃ fixed1 fixed10 fixed11 : Fp, All [
    (fixed1, fixed10, fixed11) ∈ T,
    (s * (r.advice k.z o - (((r.fixed k.qS2 o - (r.fixed k.qS2 o * (r.fixed k.qS2 o - 1))) *
      r.advice k.z (o + 1)) * 1024))) = fixed1,
    ((s * r.advice k.xP o) + ((1 - s) *
      6200097879647205583499851243213148560621730003917924543823561700220554504799)) = fixed10,
    ((s * ((((r.advice k.lambda1 o + r.advice k.lambda2 o) * (r.advice k.xA o -
      (((r.advice k.lambda1 o * r.advice k.lambda1 o) - r.advice k.xA o) - r.advice k.xP o))) *
      14474011154664524427946373126085988481681528240970780357977338382174983815169) -
      (r.advice k.lambda1 o * (r.advice k.xA o - r.advice k.xP o)))) + ((1 - s) *
      21285653556795296467031706491948305595095309413618206259690549906869937136771)) = fixed11
  ]
  /-- The constraint "Secant line". -/
  secant :
    (s * ((r.advice k.lambda2 o * r.advice k.lambda2 o) - ((r.advice k.xA (o + 1) +
      (((r.advice k.lambda1 o * r.advice k.lambda1 o) - r.advice k.xA o) - r.advice k.xP o)) +
      r.advice k.xA o))) = 0
  /-- The constraint "y check". -/
  ycheck :
    (s * (((r.advice k.lambda2 o * 4) * (r.advice k.xA o - r.advice k.xA (o + 1))) -
      (((((r.advice k.lambda1 o + r.advice k.lambda2 o) * (r.advice k.xA o -
      (((r.advice k.lambda1 o * r.advice k.lambda1 o) - r.advice k.xA o) - r.advice k.xP o))) * 2) +
      ((2 - (r.fixed k.qS2 o * (r.fixed k.qS2 o - 1))) * ((r.advice k.lambda1 (o + 1) +
      r.advice k.lambda2 (o + 1)) * (r.advice k.xA (o + 1) - (((r.advice k.lambda1 (o + 1) *
      r.advice k.lambda1 (o + 1)) - r.advice k.xA (o + 1)) - r.advice k.xP (o + 1)))))) +
      (((r.fixed k.qS2 o * (r.fixed k.qS2 o - 1)) * 2) * r.advice k.lambda1 (o + 1))))) = 0

/-- The polynomial of the "Initial y_Q" gate at an offset, as the chip configures it
over its columns. -/
def InitialYQ (o : ℤ) : Prop :=
  ((r.fixed k.yQ o * 2) - ((r.advice k.lambda1 o + r.advice k.lambda2 o) * (r.advice k.xA o -
    (((r.advice k.lambda1 o * r.advice k.lambda1 o) - r.advice k.xA o) - r.advice k.xP o)))) = 0

end Polys

variable (k : Columns) (T : List (Fp × Fp × Fp)) (r : Region Fp)

/-- The word that the row at offset `o` looks up. -/
def word (o : ℤ) : Fp :=
  r.advice k.z o -
    (r.fixed k.qS2 o - r.fixed k.qS2 o * (r.fixed k.qS2 o - 1)) * r.advice k.z (o + 1) * 1024

/-- The `y`-coordinate of the accumulator on the row at offset `o`: half of `Y_A`. -/
def ya (o : ℤ) : Fp :=
  yA (r.advice k.xA o) (r.advice k.xP o) (r.advice k.lambda1 o) (r.advice k.lambda2 o) * inv2

/-- The `y`-coordinate of the accumulator by row, in a region that hashes `n` words:
half of `Y_A`, and on row `n` the cell that holds the final `y_a`. -/
def yaFn (n i : ℕ) : Fp := if i < n then k.ya r (i : ℤ) else r.advice k.lambda1 (n : ℤ)

/-- What the lookup and the "Sinsemilla gate" say of the row at offset `o` where the
selector `q_s1` is enabled. -/
structure RowGate (o : ℤ) : Prop where
  /-- The word and the coordinates of the generator are a row of the table. -/
  mem : (k.word r o, r.advice k.xP o,
    (r.advice k.lambda1 o + r.advice k.lambda2 o) *
        (r.advice k.xA o -
          (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
        inv2 -
      r.advice k.lambda1 o * (r.advice k.xA o - r.advice k.xP o)) ∈ T
  /-- The secant-line polynomial. -/
  secant : r.advice k.lambda2 o * r.advice k.lambda2 o -
    (r.advice k.xA (o + 1) +
        (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o) +
      r.advice k.xA o) = 0
  /-- The `y`-check polynomial. -/
  ycheck : r.advice k.lambda2 o * 4 * (r.advice k.xA o - r.advice k.xA (o + 1)) -
    ((r.advice k.lambda1 o + r.advice k.lambda2 o) *
          (r.advice k.xA o -
            (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
          2 +
        (2 - r.fixed k.qS2 o * (r.fixed k.qS2 o - 1)) *
          ((r.advice k.lambda1 (o + 1) + r.advice k.lambda2 (o + 1)) *
            (r.advice k.xA (o + 1) -
              (r.advice k.lambda1 (o + 1) * r.advice k.lambda1 (o + 1) - r.advice k.xA (o + 1) -
                r.advice k.xP (o + 1)))) +
      r.fixed k.qS2 o * (r.fixed k.qS2 o - 1) * 2 * r.advice k.lambda1 (o + 1)) = 0

variable {k T r}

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

/-- The converse of `Polys.rowGate`: a row that has the lookup and the polynomials
of a `RowGate` satisfies the lookup and the "Sinsemilla gate" as the chip configures
them, where the selector is enabled. -/
theorem RowGate.polys {o : ℤ} {s : Fp} (g : k.RowGate T r o) (hs : s = 1) :
    k.Polys T r o s := by
  subst hs
  have e0 : (1 : Fp) * k.word r o = k.word r o := one_mul _
  have e1 : (1 : Fp) * r.advice k.xP o + ((1 : Fp) - 1) *
      6200097879647205583499851243213148560621730003917924543823561700220554504799 =
      r.advice k.xP o := by
    rw [one_mul, sub_self, zero_mul, add_zero]
  have e2 : (1 : Fp) * ((r.advice k.lambda1 o + r.advice k.lambda2 o) *
          (r.advice k.xA o -
            (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
          inv2 -
        r.advice k.lambda1 o * (r.advice k.xA o - r.advice k.xP o)) +
      ((1 : Fp) - 1) *
        21285653556795296467031706491948305595095309413618206259690549906869937136771 =
      (r.advice k.lambda1 o + r.advice k.lambda2 o) *
          (r.advice k.xA o -
            (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
          inv2 -
        r.advice k.lambda1 o * (r.advice k.xA o - r.advice k.xP o) := by
    rw [one_mul, sub_self, zero_mul, add_zero]
  have sec : (1 : Fp) * (r.advice k.lambda2 o * r.advice k.lambda2 o -
      (r.advice k.xA (o + 1) +
          (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o) +
        r.advice k.xA o)) = 0 := by
    rw [one_mul]
    exact g.secant
  have yc : (1 : Fp) * (r.advice k.lambda2 o * 4 * (r.advice k.xA o - r.advice k.xA (o + 1)) -
      ((r.advice k.lambda1 o + r.advice k.lambda2 o) *
            (r.advice k.xA o -
              (r.advice k.lambda1 o * r.advice k.lambda1 o - r.advice k.xA o - r.advice k.xP o)) *
            2 +
          (2 - r.fixed k.qS2 o * (r.fixed k.qS2 o - 1)) *
            ((r.advice k.lambda1 (o + 1) + r.advice k.lambda2 (o + 1)) *
              (r.advice k.xA (o + 1) -
                (r.advice k.lambda1 (o + 1) * r.advice k.lambda1 (o + 1) - r.advice k.xA (o + 1) -
                  r.advice k.xP (o + 1)))) +
        r.fixed k.qS2 o * (r.fixed k.qS2 o - 1) * 2 * r.advice k.lambda1 (o + 1))) = 0 := by
    rw [one_mul]
    exact g.ycheck
  exact ⟨⟨_, _, _, g.mem, e0, e1, e2, trivial⟩, sec, yc⟩

/-- The converse of `Polys.rowGate_enabled`, with the selectors as a transcription
states them: `q_s1` is among those that the row enables. -/
theorem RowGate.polys_enabled {o : ℤ} {on : List ℕ} {sel : ℕ} (g : k.RowGate T r o)
    (hs : sel ∈ on) : k.Polys T r o (enabled on sel) :=
  g.polys (by simp [enabled, hs])

/-! ## The value of `q_s2` on each row -/

/-- The value that `hash_to_point` fixes `q_s2` to on row `i` of a message whose
pieces have `ns` words: `1` within a piece, `0` on the last row of a piece that is
not the last, and `2` on the last row of the message. -/
def qOf : List ℕ → ℕ → ℕ
  | [], _ => 1
  | n :: ns, i =>
    if i + 1 < n then 1
    else if i + 1 = n then (if ns.isEmpty then 2 else 0)
    else qOf ns (i - n)

/-- The pieces of a message as the rows from `s` on lay them out, with running sum
`z`: a piece of `n` words is the cell of `z` on its first row. -/
def piecesOf (z : ℕ → Fp) : ℕ → List ℕ → List (Fp × ℕ)
  | _, [] => []
  | s, n :: ns => (z s, n) :: piecesOf z (s + n) ns

/-- The number of words of the pieces is the sum of the numbers of words. -/
theorem numWords_piecesOf (z : ℕ → Fp) : ∀ (ns : List ℕ) (s : ℕ),
    numWords (piecesOf z s ns) = ns.sum
  | [], _ => rfl
  | n :: ns, s => by
    have ih := numWords_piecesOf z ns (s + n)
    unfold numWords at ih ⊢
    simp only [piecesOf, List.map_cons, List.sum_cons, ih]

/-- On a row that is not the last of the message, `q_s2` is `0` or `1`. -/
theorem qOf_lt : ∀ (ns : List ℕ) (i : ℕ), i + 1 < ns.sum → qOf ns i = 0 ∨ qOf ns i = 1
  | [], i, h => by simp at h
  | n :: ns, i, h => by
    rw [List.sum_cons] at h
    unfold qOf
    by_cases h1 : i + 1 < n
    · rw [ite_eq_left h1]; exact Or.inr rfl
    · rw [ite_eq_right h1]
      by_cases h2 : i + 1 = n
      · rw [ite_eq_left h2]
        cases ns with
        | nil => simp at h; omega
        | cons _ _ => exact Or.inl rfl
      · rw [ite_eq_right h2]
        exact qOf_lt ns (i - n) (by omega)

/-- On the last row of the message, `q_s2` is `2`. -/
theorem qOf_last : ∀ (ns : List ℕ) (i : ℕ), (∀ n ∈ ns, 0 < n) → ns ≠ [] → i + 1 = ns.sum →
    qOf ns i = 2
  | [], _, _, hne, _ => absurd rfl hne
  | n :: ns, i, hpos, _, h => by
    rw [List.sum_cons] at h
    unfold qOf
    cases ns with
    | nil =>
      simp at h
      rw [ite_eq_right (by omega), ite_eq_left h]
      rfl
    | cons n' ns' =>
      have hn' : 0 < n' := hpos n' (by simp)
      rw [List.sum_cons] at h
      rw [ite_eq_right (by omega), ite_eq_right (by omega)]
      exact qOf_last (n' :: ns') (i - n) (fun m hm => hpos m (List.mem_cons_of_mem _ hm))
        (by simp) (by rw [List.sum_cons]; omega)

/-- Within the first piece, `q_s2` is `1`. -/
theorem qOf_inner {n : ℕ} (ns : List ℕ) {i : ℕ} (h : i + 1 < n) : qOf (n :: ns) i = 1 := by
  unfold qOf
  rw [ite_eq_left h]

/-- On the last row of the first piece, `q_s2` is `0` or `2`. -/
theorem qOf_piece_last {n : ℕ} (ns : List ℕ) {i : ℕ} (h : i + 1 = n) :
    qOf (n :: ns) i = 0 ∨ qOf (n :: ns) i = 2 := by
  unfold qOf
  rw [ite_eq_right (by omega), ite_eq_left h]
  cases ns <;> simp

/-- After the first piece, `q_s2` is that of the other pieces. -/
theorem qOf_rest {n : ℕ} (ns : List ℕ) {i : ℕ} (h : n ≤ i) :
    qOf (n :: ns) i = qOf ns (i - n) := by
  conv_lhs => unfold qOf
  rw [ite_eq_right (by omega), ite_eq_right (by omega)]

end Columns

end Halo2.Gadgets.Sinsemilla.HashToPoint
