module

public import Halo2.Gadgets.Ecc.Assignment
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Lemmas
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Region
import Mathlib.Data.List.GetD

/-!
# Sinsemilla `hash_to_point`: the rows that the hash assigns

Lemmas for the proof of `Halo2.Gadgets.Sinsemilla.HashToPoint.complete`: the cells
that `hash_to_point` assigns for a message, by row, and that they satisfy each field
of `Halo2.Gadgets.Sinsemilla.HashToPoint.Gates`.

- `Columns.RowGate.polys` and `Columns.RowGate.polys_enabled` are the converses of
  `Columns.Polys.rowGate` and `Columns.Polys.rowGate_enabled`: the `RowGate` of a row
  is its lookup and polynomials where the selector is enabled. `Columns.qOf_inner`,
  `Columns.qOf_piece_last`, and `Columns.qOf_rest` give the value of `q_s2` by the
  place of a row in its piece.
- `FullGeneratorTable.fullRangeTable`: the first column of a table that holds every
  generator holds every 10-bit word. Conversely, a table of the generators whose
  first column holds every 10-bit word holds every generator
  (`fullGeneratorTable_of_words`).
- `slopes_of_defined` is the converse of `step`: where one step
  `(Acc ⸭ S) ⸭ Acc` of the specification is a point, the two slopes that the chip
  computes (`lambda1` and `lambda2` of `Ecc/Assignment.lean`) satisfy the equations
  of a `Row`.
- `acc` is the accumulator after each word, and `acc_of_defined` says that every
  step of a hash that is a point is a point. The accumulator that the rows start
  from is an argument, so that the rows of a hash that starts from a point other
  than `Q` are the same.
- `rowXA`, `rowXP`, `rowLambda1`, and `rowLambda2` are the cells of the columns
  `x_a`, `x_p`, `λ_1`, and `λ_2` for a sequence of words, with the row after the
  last word as `hash_to_point` assigns it: the final `y_a` in the column of `λ_1`,
  and zero in those of `x_p` and `λ_2`. `row_initial_y_q`, `row_lookup`,
  `row_secant`, `row_ycheck`, and `row_out` say what they satisfy.
- `chunks_i2lebsp` says that the chunks of the `10 n` low bits of an integer are its
  `n` lowest words. `rowWords` and `rowZ` are the words and the cells of the running
  sums of pieces
  that hold given integers. `chunks_message`, `rowZ_word`, `piecesOf_rowZ`, and
  `sumCells_rowZ` tie them to the message, to the word that each row looks up, and
  to the pieces and the running sums of `Contract`.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla

open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The words of a number -/

/-- The chunks of the `10 n` low bits of an integer are its `n` lowest words. -/
theorem chunks_i2lebsp : ∀ (n N : ℕ),
    chunks (i2lebsp (10 * n) N) = (List.range n).map fun i => N / 2 ^ (10 * i) % 2 ^ 10
  | 0, N => by
    have e : i2lebsp (10 * 0) N = [] := rfl
    rw [e, chunks_nil]
    rfl
  | n + 1, N => by
    have ih := chunks_i2lebsp n (N / 2 ^ 10)
    rw [Nat.mul_succ, Nat.add_comm, i2lebsp_add, chunks_append_word _ _ (i2lebsp_length ..),
      lebs2ip_i2lebsp, ih, List.range_succ_eq_map, List.map_cons, List.map_map]
    refine congrArg₂ List.cons ?_ (List.map_congr_left fun i _ => ?_)
    · rw [Nat.mul_zero, Nat.pow_zero, Nat.div_one]
    · show N / 2 ^ 10 / 2 ^ (10 * i) % 2 ^ 10 = N / 2 ^ (10 * (i + 1)) % 2 ^ 10
      rw [Nat.div_div_eq_div_mul, ← Nat.pow_add, Nat.mul_succ, Nat.add_comm]

end Halo2.Gadgets.Sinsemilla

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

namespace Columns

variable {k : Columns} {T : List (Fp × Fp × Fp)} {r : Region Fp}

/-! ## A row of a region -/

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

/-! ## The generator table -/

/-- The first column of a table that holds every generator holds every 10-bit
word. -/
theorem FullGeneratorTable.fullRangeTable {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : FullGeneratorTable S T) : FullRangeTable 10 (T.map Prod.fst) := by
  rintro t ⟨j, hj, rfl⟩
  exact List.mem_map.2 ⟨_, tbl j hj, rfl⟩

/-- A table of the generators whose first column holds every 10-bit word holds every
generator: the row of a word is the row of its generator. -/
theorem fullGeneratorTable_of_words {S : ℕ → Point} {T : List (Fp × Fp × Fp)}
    (tbl : GeneratorTable S T) (full : FullRangeTable 10 (T.map Prod.fst)) :
    FullGeneratorTable S T := by
  intro j hj
  obtain ⟨t, ht, e⟩ := List.mem_map.1 (full _ ⟨j, hj, rfl⟩)
  obtain ⟨j', hj', rfl, -⟩ := tbl.row t ht
  have hp : (2 : ℕ) ^ 10 < p := by norm_num [p]
  obtain rfl : j' = j := natCast_inj_of_lt (Nat.lt_trans hj' hp) (Nat.lt_trans hj hp) e
  exact ht

/-! ## One step of the hash -/

/-- One step of the hash that is a point is the accumulator, plus the generator,
plus the accumulator. -/
theorem step_eq_some {B : Option Point} {G A' : Point}
    (h : incompleteAdd (incompleteAdd B (some G)) B = some A') :
    ∃ A : Point, B = some A ∧ A' = A + G + A := by
  cases B with
  | none => cases h
  | some A =>
    cases hX : incompleteAdd (some A) (some G) with
    | none => rw [hX] at h; cases h
    | some X =>
      rw [hX] at h
      obtain rfl := incompleteAdd_eq_some hX
      exact ⟨A, rfl, incompleteAdd_eq_some h⟩

/-- Where one step `(A ⸭ G) ⸭ A` of the hash is a point `A'`, the slopes that the
chip assigns satisfy the equations of a row, over the coordinates of `A`, `G`, and
`A'`. That the step is a point is what rules out the divisions by zero: `A` and `G`
have different `x`-coordinates, and so have `A + G` and `A`. -/
theorem slopes_of_defined {A G A' : Point}
    (h : incompleteAdd (incompleteAdd (some A) (some G)) (some A) = some A') :
    ∃ l1 l2 : Fp,
      l1 = lambda1 (coords A).1 (coords A).2 (coords G).1 (coords G).2 ∧
      l2 = lambda2 (coords A).1 (coords A).2 (coords G).1 l1 ∧
      l1 * ((coords A).1 - (coords G).1) = (coords A).2 - (coords G).2 ∧
      (l1 + l2) * ((coords A).1 - (l1 * l1 - (coords A).1 - (coords G).1)) =
        2 * (coords A).2 ∧
      l2 * l2 = (coords A').1 + (l1 * l1 - (coords A).1 - (coords G).1) + (coords A).1 ∧
      l2 * ((coords A).1 - (coords A').1) = (coords A).2 + (coords A').2 := by
  by_cases c1 : A = 0 ∨ G = 0 ∨ A = G ∨ A = -G
  · rw [show incompleteAdd (some A) (some G) = none from ite_eq_left c1] at h
    cases h
  rw [show incompleteAdd (some A) (some G) = some (A + G) from ite_eq_right c1] at h
  by_cases c2 : A + G = 0 ∨ A = 0 ∨ A + G = A ∨ A + G = -A
  · rw [show incompleteAdd (some (A + G)) (some A) = none from ite_eq_left c2] at h
    cases h
  rw [show incompleteAdd (some (A + G)) (some A) = some (A + G + A) from ite_eq_right c2] at h
  obtain rfl := Option.some.inj h
  obtain ⟨d, g1, sec, g2⟩ := doubleAndAdd_complete (A := A) (U := G)
    (fun e => c1 (Or.inl e)) (fun e => c1 (Or.inr (Or.inl e)))
    (fun e => c1 (Or.inr (Or.inr (Or.inl e)))) (fun e => c1 (Or.inr (Or.inr (Or.inr e))))
    (fun e => c2 (Or.inr (Or.inr (Or.inr (neg_eq_iff_eq_neg.mpr e).symm))))
    (l1 := lambda1 (coords A).1 (coords A).2 (coords G).1 (coords G).2) (l2 := _) rfl rfl
  rw [add_comm (A + G) A]
  exact ⟨_, _, rfl, rfl, by linear_combination g1, by linear_combination -d,
    by linear_combination sec, by linear_combination g2⟩

/-! ## The accumulator -/

section Rows
variable (S : ℕ → Point) (A : Point) (ws : List ℕ)

/-- The accumulator after the first `i` of the words `ws`, starting from `A`, where
every step is a point. -/
def acc : ℕ → Point
  | 0 => A
  | i + 1 => acc i + S (ws.getD i 0) + acc i

/-- The accumulator after `i` words depends only on those words. -/
theorem acc_append (ws' : List ℕ) : ∀ i ≤ ws.length, acc S A (ws ++ ws') i = acc S A ws i
  | 0, _ => rfl
  | i + 1, hi => by
    have ih := acc_append ws' i (Nat.le_of_succ_le hi)
    have e : (ws ++ ws').getD i 0 = ws.getD i 0 := List.getD_append _ _ _ _ hi
    show acc S A (ws ++ ws') i + S ((ws ++ ws').getD i 0) + acc S A (ws ++ ws') i =
      acc S A ws i + S (ws.getD i 0) + acc S A ws i
    rw [ih, e]

variable {S A ws}

/-- Where the hash of the words is a point, every step of it is a point, the next
accumulator, and the hash is the last accumulator. -/
theorem acc_of_defined : ∀ {ws : List ℕ} {P : Point}, hashWords S A ws = some P →
    (∀ i < ws.length,
      incompleteAdd (incompleteAdd (some (acc S A ws i)) (some (S (ws.getD i 0))))
        (some (acc S A ws i)) = some (acc S A ws (i + 1))) ∧
      acc S A ws ws.length = P := by
  intro ws
  induction ws using List.reverseRecOn with
  | nil =>
    intro P h
    refine ⟨fun i hi => absurd hi (Nat.not_lt_zero i), ?_⟩
    exact Option.some.inj h
  | append_singleton ws w ih =>
    intro P h
    rw [hashWords_append_singleton] at h
    obtain ⟨B, hB, rfl⟩ := step_eq_some h
    obtain ⟨hstep, hlast⟩ := ih hB
    have hw : (ws ++ [w]).getD ws.length 0 = w := by
      rw [List.getD_append_right _ _ _ _ (Nat.le_refl _), Nat.sub_self]
      rfl
    have hfin : acc S A (ws ++ [w]) (ws ++ [w]).length = B + S w + B := by
      rw [List.length_append, List.length_singleton]
      show acc S A (ws ++ [w]) ws.length + S ((ws ++ [w]).getD ws.length 0) +
        acc S A (ws ++ [w]) ws.length = B + S w + B
      rw [acc_append S A ws [w] _ (Nat.le_refl _), hlast, hw]
    refine ⟨fun i hi => ?_, hfin⟩
    rw [List.length_append, List.length_singleton] at hi
    rcases Nat.lt_succ_iff_lt_or_eq.1 hi with hlt | rfl
    · rw [acc_append S A ws [w] i (Nat.le_of_lt hlt), acc_append S A ws [w] (i + 1) hlt,
        List.getD_append _ _ _ _ hlt]
      exact hstep i hlt
    · have e : acc S A (ws ++ [w]) (ws.length + 1) = B + S w + B := by
        rw [← hfin, List.length_append, List.length_singleton]
      rw [e, acc_append S A ws [w] _ (Nat.le_refl _), hlast, hw, ← hB]
      rw [hB] at h ⊢
      exact h

/-- The hash of at least one word, where it is a point, is not the identity. -/
theorem hashWords_ne_zero {ws : List ℕ} {P : Point} (h : hashWords S A ws = some P)
    (h0 : 0 < ws.length) : P ≠ 0 := by
  obtain ⟨hstep, hlast⟩ := acc_of_defined h
  have e := hstep (ws.length - 1) (by omega)
  rw [show ws.length - 1 + 1 = ws.length by omega, hlast] at e
  cases hX : incompleteAdd (some (acc S A ws (ws.length - 1)))
      (some (S (ws.getD (ws.length - 1) 0))) with
  | none => rw [hX] at e; cases e
  | some X => rw [hX] at e; exact incompleteAdd_ne_zero e

variable (S A ws)

/-! ## The cells of the rows -/

/-- The cell of `x_a` on row `i`: the `x`-coordinate of the accumulator. -/
def rowXA (i : ℕ) : Fp := (coords (acc S A ws i)).1

/-- The `y`-coordinate of the accumulator on row `i`, which no cell holds but on the
row after the last word. -/
def rowYA (i : ℕ) : Fp := (coords (acc S A ws i)).2

/-- The cell of `x_p` on row `i`: the `x`-coordinate of the generator of the word of
the row, and zero on the row after the last word. -/
def rowXP (i : ℕ) : Fp := if i < ws.length then (coords (S (ws.getD i 0))).1 else 0

/-- The cell of `λ_1` on row `i`, and the final `y_a` on the row after the last
word. -/
def rowLambda1 (i : ℕ) : Fp :=
  if i < ws.length then
    lambda1 (rowXA S A ws i) (rowYA S A ws i) (coords (S (ws.getD i 0))).1
      (coords (S (ws.getD i 0))).2
  else rowYA S A ws i

/-- The cell of `λ_2` on row `i`, and zero on the row after the last word. -/
def rowLambda2 (i : ℕ) : Fp :=
  if i < ws.length then
    lambda2 (rowXA S A ws i) (rowYA S A ws i) (rowXP S ws i) (rowLambda1 S A ws i)
  else 0

variable {S A ws}

/-- The equations of a row of a hash that is a point, over the cells of the row and
the accumulator of the next. -/
theorem row_slopes {P : Point} (h : hashWords S A ws = some P) {i : ℕ} (hi : i < ws.length) :
    rowLambda1 S A ws i * (rowXA S A ws i - rowXP S ws i) =
        rowYA S A ws i - (coords (S (ws.getD i 0))).2 ∧
      (rowLambda1 S A ws i + rowLambda2 S A ws i) *
          (rowXA S A ws i -
            (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i)) =
        2 * rowYA S A ws i ∧
      rowLambda2 S A ws i * rowLambda2 S A ws i =
        rowXA S A ws (i + 1) +
            (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i) +
          rowXA S A ws i ∧
      rowLambda2 S A ws i * (rowXA S A ws i - rowXA S A ws (i + 1)) =
        rowYA S A ws i + rowYA S A ws (i + 1) := by
  obtain ⟨l1, l2, e1, e2, ha, hb, hc, hd⟩ := slopes_of_defined ((acc_of_defined h).1 i hi)
  have x1 : rowXP S ws i = (coords (S (ws.getD i 0))).1 := ite_eq_left hi
  have x2 : rowLambda1 S A ws i = l1 := (ite_eq_left hi).trans e1.symm
  have x3 : rowLambda2 S A ws i = l2 := by
    unfold rowLambda2
    rw [ite_eq_left hi, x2, x1]
    exact e2.symm
  rw [x1, x2, x3]
  exact ⟨ha, hb, hc, hd⟩

/-- The gate "Initial y_Q": the first row starts from the accumulator `A`. -/
theorem row_initial_y_q {P : Point} (h : hashWords S A ws = some P) (h0 : 0 < ws.length) :
    (coords A).2 * 2 -
      (rowLambda1 S A ws 0 + rowLambda2 S A ws 0) *
        (rowXA S A ws 0 -
          (rowLambda1 S A ws 0 * rowLambda1 S A ws 0 - rowXA S A ws 0 - rowXP S ws 0)) =
      0 := by
  obtain ⟨-, hb, -, -⟩ := row_slopes h h0
  have e : rowYA S A ws 0 = (coords A).2 := rfl
  rw [e] at hb
  linear_combination -hb

/-- The lookup of a row: the word `m` of the row, the cell of `x_p`, and the
expression of the generator's `y`-coordinate are a row of a table that holds every
generator. -/
theorem row_lookup {T : List (Fp × Fp × Fp)} (tbl : FullGeneratorTable S T) {P : Point}
    (h : hashWords S A ws = some P) {i : ℕ} (hi : i < ws.length)
    (hw : ws.getD i 0 < 2 ^ 10) {m : Fp} (hm : m = ((ws.getD i 0 : ℕ) : Fp)) :
    (m, rowXP S ws i,
      (rowLambda1 S A ws i + rowLambda2 S A ws i) *
          (rowXA S A ws i -
            (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i)) *
          Columns.inv2 -
        rowLambda1 S A ws i * (rowXA S A ws i - rowXP S ws i)) ∈ T := by
  obtain ⟨ha, hb, -, -⟩ := row_slopes h hi
  have x1 : rowXP S ws i = (coords (S (ws.getD i 0))).1 := ite_eq_left hi
  have e : (rowLambda1 S A ws i + rowLambda2 S A ws i) *
          (rowXA S A ws i -
            (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i)) *
          Columns.inv2 -
        rowLambda1 S A ws i * (rowXA S A ws i - rowXP S ws i) =
      (coords (S (ws.getD i 0))).2 := by
    linear_combination (Columns.inv2 : Fp) * hb - ha + rowYA S A ws i * two_mul_inv_two
  rw [e, x1, hm]
  exact tbl _ hw

/-- The constraint "Secant line" of a row. -/
theorem row_secant {P : Point} (h : hashWords S A ws = some P) {i : ℕ} (hi : i < ws.length) :
    rowLambda2 S A ws i * rowLambda2 S A ws i -
      (rowXA S A ws (i + 1) +
          (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i) +
        rowXA S A ws i) = 0 := by
  obtain ⟨-, -, hc, -⟩ := row_slopes h hi
  linear_combination hc

/-- The constraint "y check" of a row, with `q` the value of `q_s2` on it: `0` or `1`
on a row before the last, whose next row has slopes of its own, and `2` on the last
row, whose next row holds the final `y_a` in the column of `λ_1`. -/
theorem row_ycheck {P : Point} (h : hashWords S A ws = some P) {i : ℕ} (hi : i < ws.length)
    {q : Fp} (hq : i + 1 < ws.length ∧ (q = 0 ∨ q = 1) ∨ i + 1 = ws.length ∧ q = 2) :
    rowLambda2 S A ws i * 4 * (rowXA S A ws i - rowXA S A ws (i + 1)) -
      ((rowLambda1 S A ws i + rowLambda2 S A ws i) *
            (rowXA S A ws i -
              (rowLambda1 S A ws i * rowLambda1 S A ws i - rowXA S A ws i - rowXP S ws i)) *
            2 +
          (2 - q * (q - 1)) *
            ((rowLambda1 S A ws (i + 1) + rowLambda2 S A ws (i + 1)) *
              (rowXA S A ws (i + 1) -
                (rowLambda1 S A ws (i + 1) * rowLambda1 S A ws (i + 1) - rowXA S A ws (i + 1) -
                  rowXP S ws (i + 1)))) +
        q * (q - 1) * 2 * rowLambda1 S A ws (i + 1)) = 0 := by
  obtain ⟨-, hb, -, hd⟩ := row_slopes h hi
  rcases hq with ⟨hn, hq⟩ | ⟨hn, rfl⟩
  · obtain ⟨-, hb', -, -⟩ := row_slopes h hn
    rcases hq with rfl | rfl
    · linear_combination 4 * hd - 2 * hb - 2 * hb'
    · linear_combination 4 * hd - 2 * hb - 2 * hb'
  · have e : rowLambda1 S A ws (i + 1) = rowYA S A ws (i + 1) :=
      ite_eq_right (by rw [hn]; exact Nat.lt_irrefl _)
    rw [e]
    linear_combination 4 * hd - 2 * hb

/-- The cells of the output: the accumulator after the last word is the hash. -/
theorem row_out {P : Point} (h : hashWords S A ws = some P) :
    (rowXA S A ws ws.length, rowLambda1 S A ws ws.length) = coords P := by
  have e : rowLambda1 S A ws ws.length = rowYA S A ws ws.length :=
    ite_eq_right (Nat.lt_irrefl _)
  rw [e, ← (acc_of_defined h).2]
  rfl

end Rows

/-! ## The words and the running sums of the pieces -/

/-- The words of a message whose pieces hold the integers `Ns`: those of a piece of
`n` words holding `N` are the `n` lowest 10-bit words of `N`. -/
def rowWords : List ℕ → List (Fp × ℕ) → List ℕ
  | N :: Ns, p :: ps => ((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10) ++ rowWords Ns ps
  | _, _ => []

/-- The cell of the running sum on row `i` of a message whose pieces hold the
integers `Ns`: on row `i` of a piece holding `N`, the integer `N` without its `i`
lowest words. -/
def rowZ : List ℕ → List (Fp × ℕ) → ℕ → Fp
  | N :: Ns, p :: ps, i =>
    if i < p.2 then ((N / 2 ^ (10 * i) : ℕ) : Fp) else rowZ Ns ps (i - p.2)
  | _, _, _ => 0

/-- The relation of `Contract` between a piece and the integer it holds. -/
abbrev Holds (N : ℕ) (p : Fp × ℕ) : Prop := N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1

/-- The chunks of the message are the words of the pieces. -/
theorem chunks_message : ∀ (Ns : List ℕ) (ps : List (Fp × ℕ)),
    chunks (message Ns ps) = rowWords Ns ps
  | [], _ => by
    have e : ∀ ps : List (Fp × ℕ), message [] ps = [] := fun ps => by simp [message]
    rw [e, chunks_nil]
    rfl
  | _ :: _, [] => by
    have e : ∀ Ns : List ℕ, message Ns [] = [] := fun Ns => by simp [message]
    rw [e, chunks_nil]
    rfl
  | N :: Ns, p :: ps => by
    have e : message (N :: Ns) (p :: ps) = i2lebsp (10 * p.2) N ++ message Ns ps := by
      simp [message]
    rw [e, chunks_append p.2 _ _ (i2lebsp_length ..), chunks_i2lebsp, chunks_message Ns ps]
    rfl

/-- Every word of the pieces is a 10-bit word. -/
theorem rowWords_lt : ∀ (Ns : List ℕ) (ps : List (Fp × ℕ)), ∀ w ∈ rowWords Ns ps, w < 2 ^ 10
  | [], _, w, h => by
    have e : ∀ ps : List (Fp × ℕ), rowWords [] ps = [] := fun ps => rfl
    rw [e] at h
    cases h
  | _ :: _, [], w, h => by cases h
  | N :: Ns, p :: ps, w, h => by
    have e : rowWords (N :: Ns) (p :: ps) =
        ((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10) ++ rowWords Ns ps := rfl
    rw [e, List.mem_append] at h
    rcases h with h | h
    · obtain ⟨i, -, rfl⟩ := List.mem_map.1 h
      exact Nat.mod_lt _ (by decide)
    · exact rowWords_lt Ns ps w h

/-- The pieces have as many words as their numbers of words say. -/
theorem rowWords_length {Ns : List ℕ} {ps : List (Fp × ℕ)} (h : List.Forall₂ Holds Ns ps) :
    (rowWords Ns ps).length = numWords ps := by
  induction h with
  | nil => rfl
  | @cons N p Ns ps _ _ ih =>
    have e : rowWords (N :: Ns) (p :: ps) =
        ((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10) ++ rowWords Ns ps := rfl
    have e' : numWords (p :: ps) = p.2 + numWords ps := by simp [numWords]
    rw [e, e', List.length_append, List.length_map, List.length_range, ih]

/-- The word of a row is a 10-bit word. -/
theorem rowWords_getD_lt (Ns : List ℕ) (ps : List (Fp × ℕ)) (i : ℕ) :
    (rowWords Ns ps).getD i 0 < 2 ^ 10 := by
  by_cases hi : i < (rowWords Ns ps).length
  · rw [List.getD_eq_getElem _ _ hi]
    exact rowWords_lt Ns ps _ (List.getElem_mem hi)
  · rw [List.getD_eq_default _ _ (Nat.le_of_not_lt hi)]
    decide

/-! ## The cells of the running sums -/

/-- The word that each row looks up, which the gate states over the cells of the
running sum and `q_s2`, is the word of the row. -/
theorem rowZ_word {Ns : List ℕ} {ps : List (Fp × ℕ)} (h : List.Forall₂ Holds Ns ps) :
    ∀ i < numWords ps,
      rowZ Ns ps i -
          (((Columns.qOf (ps.map Prod.snd) i : ℕ) : Fp) -
              ((Columns.qOf (ps.map Prod.snd) i : ℕ) : Fp) *
                (((Columns.qOf (ps.map Prod.snd) i : ℕ) : Fp) - 1)) *
            rowZ Ns ps (i + 1) * 1024 =
        (((rowWords Ns ps).getD i 0 : ℕ) : Fp) := by
  induction h with
  | nil =>
    intro i hi
    exact absurd hi (Nat.not_lt_zero i)
  | @cons N p Ns ps hd tl ih =>
    intro i hi
    have e' : numWords (p :: ps) = p.2 + numWords ps := by simp [numWords]
    rw [e'] at hi
    have ew : rowWords (N :: Ns) (p :: ps) =
        ((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10) ++ rowWords Ns ps := rfl
    have ez : ∀ j, rowZ (N :: Ns) (p :: ps) j =
        if j < p.2 then ((N / 2 ^ (10 * j) : ℕ) : Fp) else rowZ Ns ps (j - p.2) := fun j => rfl
    have hlen : ((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10).length = p.2 := by
      simp
    rw [List.map_cons, ew, ez i]
    by_cases h1 : i < p.2
    · have hget : (((List.range p.2).map fun i => N / 2 ^ (10 * i) % 2 ^ 10) ++
          rowWords Ns ps).getD i 0 = N / 2 ^ (10 * i) % 2 ^ 10 := by
        rw [List.getD_append _ _ _ _ (by rw [hlen]; exact h1),
          List.getD_eq_getElem _ _ (by rw [hlen]; exact h1)]
        simp
      rw [hget, ite_eq_left h1]
      by_cases h2 : i + 1 < p.2
      · rw [Columns.qOf_inner _ h2, ez (i + 1), ite_eq_left h2]
        have hdiv : N / 2 ^ (10 * (i + 1)) = N / 2 ^ (10 * i) / 2 ^ 10 := by
          rw [Nat.div_div_eq_div_mul, ← Nat.pow_add, Nat.mul_succ]
        have hdm := congrArg (Nat.cast : ℕ → Fp) (Nat.div_add_mod (N / 2 ^ (10 * i)) (2 ^ 10))
        rw [hdiv]
        push_cast at hdm ⊢
        linear_combination -hdm
      · have h3 : i + 1 = p.2 := by omega
        have hmod : N / 2 ^ (10 * i) % 2 ^ 10 = N / 2 ^ (10 * i) := by
          apply Nat.mod_eq_of_lt
          rw [Nat.div_lt_iff_lt_mul (Nat.pow_pos (by decide)), ← Nat.pow_add,
            show 10 + 10 * i = 10 * p.2 by omega]
          exact hd.1
        rw [hmod]
        rcases Columns.qOf_piece_last (ps.map Prod.snd) h3 with v | v <;> rw [v] <;>
          push_cast <;> ring
    · have h1' : p.2 ≤ i := Nat.le_of_not_lt h1
      rw [ite_eq_right h1, ez (i + 1), ite_eq_right (by omega), Columns.qOf_rest _ h1',
        List.getD_append_right _ _ _ _ (by rw [hlen]; exact h1'), hlen,
        show i + 1 - p.2 = i - p.2 + 1 by omega]
      exact ih (i - p.2) (by omega)

/-- The pieces are the cells of the running sum on the first row of each. -/
theorem piecesOf_rowZ {Ns : List ℕ} {ps : List (Fp × ℕ)} (h : List.Forall₂ Holds Ns ps)
    (hpos : ∀ p ∈ ps, 0 < p.2) : ∀ (z : ℕ → Fp) (s : ℕ), (∀ i, z (s + i) = rowZ Ns ps i) →
      Columns.piecesOf z s (ps.map Prod.snd) = ps := by
  induction h with
  | nil => intro z s _; rfl
  | @cons N p Ns ps hd tl ih =>
    intro z s hz
    have hp : 0 < p.2 := hpos p (List.mem_cons_self ..)
    have e0 : z s = p.1 := by
      have := hz 0
      rw [Nat.add_zero] at this
      rw [this, ← hd.2]
      show (if 0 < p.2 then ((N / 2 ^ (10 * 0) : ℕ) : Fp) else rowZ Ns ps (0 - p.2)) = (N : Fp)
      rw [ite_eq_left hp, Nat.mul_zero, Nat.pow_zero, Nat.div_one]
    have ih := ih (fun q hq => hpos q (List.mem_cons_of_mem _ hq)) z (s + p.2) (fun i => by
      rw [Nat.add_assoc, hz (p.2 + i)]
      show (if p.2 + i < p.2 then ((N / 2 ^ (10 * (p.2 + i)) : ℕ) : Fp)
        else rowZ Ns ps (p.2 + i - p.2)) = rowZ Ns ps i
      rw [ite_eq_right (by omega), Nat.add_sub_cancel_left])
    show (z s, p.2) :: Columns.piecesOf z (s + p.2) (ps.map Prod.snd) = p :: ps
    rw [ih, e0]

/-- The cells of the running sums are the running sums of the integers that the
pieces hold. -/
theorem sumCells_rowZ {Ns : List ℕ} {ps : List (Fp × ℕ)} (h : List.Forall₂ Holds Ns ps) :
    ∀ (z : ℕ → Fp) (s : ℕ), (∀ i, z (s + i) = rowZ Ns ps i) →
      sumCells z s ps = runningSums Ns ps := by
  induction h with
  | nil => intro z s _; rfl
  | @cons N p Ns ps hd tl ih =>
    obtain ⟨c, n⟩ := p
    intro z s hz
    have ih := ih z (s + n) (fun i => by
      rw [Nat.add_assoc, hz (n + i)]
      show (if n + i < n then ((N / 2 ^ (10 * (n + i)) : ℕ) : Fp)
        else rowZ Ns ps (n + i - n)) = rowZ Ns ps i
      rw [ite_eq_right (by omega), Nat.add_sub_cancel_left])
    have e : runningSums (N :: Ns) ((c, n) :: ps) =
        ((List.range n).map fun i => ((N / 2 ^ (10 * i) : ℕ) : Fp)) :: runningSums Ns ps := rfl
    show (List.range' s n).map z :: sumCells z (s + n) ps = _
    rw [e, ih, List.range'_eq_map_range, List.map_map]
    congr 1
    apply List.map_congr_left
    intro i hi
    show z (s + i) = _
    rw [hz i]
    show (if i < n then ((N / 2 ^ (10 * i) : ℕ) : Fp) else rowZ Ns ps (i - n)) = _
    rw [ite_eq_left (List.mem_range.1 hi)]

end Halo2.Gadgets.Sinsemilla.HashToPoint
