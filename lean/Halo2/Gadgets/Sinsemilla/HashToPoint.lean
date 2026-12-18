module

public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Lemmas
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Region
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Rows
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Pieces
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Region
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Assignment

/-!
# Sinsemilla: `hash_to_point`

What `SinsemillaInstructions::hash_to_point` of `halo2_gadgets`
(`src/sinsemilla.rs`, implemented by `SinsemillaChip` in
`src/sinsemilla/chip/hash_to_point.rs`) establishes. Its roles are the message
pieces, each a cell holding a number of 10-bit words (`MessagePiece` of
`src/sinsemilla/message.rs`), the running sums that it returns, and the two cells
of the output point. The running sum of a piece of `n` words is the `n` cells
`z_0` to `z_{n-1}`, of which `z_0` is a copy of the piece: the chip assigns no cell
to `z_n`.

- `Contract` says that the pieces are integers of the stated numbers of words, that
  the cell `z_i` of each running sum holds its piece's integer without its `i`
  lowest words, and that the output cells hold `SinsemillaHashToPoint` of the bits
  of those integers, which is then not the identity, whenever that hash is a
  point. The chip constrains nothing useful of the output when the hash is `⊥`.
  `Contract.canonical` restates it with the pieces' own values, for pieces of at
  most 25 words, which is what the Rust API allows.
- `Constraints` is what the rows of the region constrain, with the columns given as
  functions of the row: every row is a `Row`, `Pieces` ties the looked-up words to
  the running sum of each piece, and `sumCells` is the cells of the running sums.
- `sound` derives the contract, under the hypothesis `GeneratorTable` that the
  lookup table holds the generators `S(j)` of the specification
  (`src/sinsemilla/chip/generator_table.rs`).
- `Columns.constraints` and `Columns.contract` are the same of a region, over the
  columns of a chip (`Columns`) and for a message of pieces of any numbers of words:
  from the lookup and the gate of every row (`Columns.RowGate`), the value of `q_s2`
  on every row (`Columns.qOf`), the gate "Initial y_Q" (`Columns.InitialYQ`), and the
  cells that the region fixes to the coordinates of `Q`. A proof about a circuit
  applies these, with the columns of its chip and what its transcription states of
  each row.
- `Gates` is what the gates and the fixed cells of the region state, with every
  column a function of the row: the lookup and the polynomials of every row over
  the cells, the value of `q_s2` on every row, the gate "Initial y_Q", and the cell
  fixed to the `x`-coordinate of `Q`. `Gates.constraints` derives `Constraints` from
  it, `Gates.sound` the contract, and `Gates.region` gives the hypotheses of
  `Columns.constraints` for a region that holds the columns.
- `assignment_gates` says that for every message whose hash is a point the cells
  that `hash_to_point` assigns satisfy `Gates`, with running sums that start at the
  pieces and output cells that hold the hash, under the hypothesis
  `FullGeneratorTable` that the lookup table holds every generator. `complete` is
  the same with the cells existential. That the hash is a point is the one
  exceptional case.

The definitions that `Contract`, `Constraints`, and `sound` use (`GeneratorTable`,
`Row`, `numWords`, `message`, `runningSums`, `Pieces`, and `sumCells`), and
`FullGeneratorTable`, are in `HashToPoint/Defs.lean`: what is claimed is in this
module and that one. What both directions use is in `HashToPoint/Words.lean`,
`HashToPoint/Lemmas.lean`, and `HashToPoint/Region.lean`, which has `Columns` and
the definitions over it. The lemmas of the proofs of `sound` are in
`HashToPoint/Sound/`: `Rows.lean`, whose `Row.of_gate` and `Row.of_gate_final`
derive a `Row` from the polynomials of the gate `Sinsemilla gate` and the lookup,
`Pieces.lean`, and `Region.lean`, with the lemmas for each field of `Constraints`.
The cells that the chip assigns, with the lemmas for each field of `Gates`, are in
`HashToPoint/Assignment.lean`.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- What `hash_to_point` provides, for the generators `S` and `Q` that the circuit
fixes. Each piece of `n` words is an integer less than `2^(10 n)`. The running sums
`zs` that the instruction returns, one list of `n` cells for each piece, are the
`runningSums` of those integers: the cell `z_i` of a piece holds the piece's
integer without its `i` lowest words. If `SinsemillaHashToPoint` of the bits of
those integers is a point, the output cells hold it, and it is not the identity.
Nothing is established of the output when the hash is `⊥`: in particular it need
not be a point of the curve. -/
def Contract (S : ℕ → Point) (Q : Point) (pieces : List (Fp × ℕ)) (zs : List (List Fp))
    (out : Fp × Fp) : Prop :=
  ∃ Ns : List ℕ,
    List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      Ns pieces ∧
    zs = runningSums Ns pieces ∧
    ∀ P : Point, hashToPoint S Q (message Ns pieces) = some P → out = coords P ∧ P ≠ 0

/-- What the rows of a `hash_to_point` region constrain. The columns are functions
of the row: the looked-up word `m`, the accumulator `(xa, ya)`, the generator's
`xp`, the slopes `l1` and `l2`, and the running sum `z`. The accumulator starts at
`Q`, the returned running sums are the cells of `z` on the rows of each piece, and
the output is the accumulator after the last row. -/
structure Constraints (T : List (Fp × Fp × Fp)) (Q : Point) (pieces : List (Fp × ℕ))
    (zs : List (List Fp)) (out : Fp × Fp) (m xa ya xp l1 l2 z : ℕ → Fp) : Prop where
  init : (xa 0, ya 0) = coords Q
  rows : ∀ i < numWords pieces,
    Row T (m i) (xa i) (ya i) (xp i) (l1 i) (l2 i) (xa (i + 1)) (ya (i + 1))
  words : Pieces z m 0 pieces
  sums : zs = sumCells z 0 pieces
  out : out = (xa (numWords pieces), ya (numWords pieces))

/-- The rows of a `hash_to_point` region establish its contract, when the lookup
table holds the generators `S` and `Q` is not the identity. -/
theorem sound {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {pieces : List (Fp × ℕ)} {zs : List (List Fp)} {out : Fp × Fp}
    {m xa ya xp l1 l2 z : ℕ → Fp} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (c : Constraints T Q pieces zs out m xa ya xp l1 l2 z) : Contract S Q pieces zs out := by
  have hv : ∀ i, 0 ≤ i → i < 0 + numWords pieces → (m i).val < 2 ^ 10 := fun i _ hi =>
    val_lt_of_below (tbl.below (c.rows i (by simpa using hi)).lookup)
  obtain ⟨Ns, hNs, hzs, hch⟩ := Pieces.chunks_message pieces 0 c.words hv
  refine ⟨Ns, hNs, c.sums.trans hzs, fun P hP => ?_⟩
  rw [c.out]
  exact hashToPoint_rows tbl hQ0 m xa ya xp l1 l2 c.init _ c.rows
    (by rw [hch, List.range_eq_range']) hP

/-- A `hash_to_point` region of a chip of columns `k` satisfies the constraints of
the instruction, for a message whose pieces have `ns` words: from the cells that it
fixes to the coordinates `(x, y)` of `Q`, the "Initial y_Q" gate, the lookup and the
gate of every row, and the value of `q_s2` on every row. The pieces are the cells of
the column `z` on the first row of each, the running sums are the cells of `z` on the
rows of each piece, and the output is the final accumulator. -/
theorem Columns.constraints {k : Columns} {T : List (Fp × Fp × Fp)} {r : Region Fp}
    (ns : List ℕ) (hpos : ∀ n ∈ ns, 0 < n) (hne : ns ≠ []) {x y : Fp} {Q : Point}
    (hx : r.advice k.xA 0 = x) (hy : r.fixed k.yQ 0 = y) (hinit : k.InitialYQ r 0)
    (hQ : coords Q = (x, y)) (hg : ∀ i : ℕ, i < ns.sum → k.RowGate T r (i : ℤ))
    (hq : ∀ i : ℕ, i < ns.sum → r.fixed k.qS2 (i : ℤ) = ((Columns.qOf ns i : ℕ) : Fp)) :
    Constraints T Q
      (Columns.piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns)
      (sumCells (fun i : ℕ => r.advice k.z (i : ℤ)) 0
        (Columns.piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns))
      (r.advice k.xA (ns.sum : ℤ), r.advice k.lambda1 (ns.sum : ℤ))
      (fun i : ℕ => k.word r (i : ℤ)) (fun i : ℕ => r.advice k.xA (i : ℤ)) (k.yaFn r ns.sum)
      (fun i : ℕ => r.advice k.xP (i : ℤ)) (fun i : ℕ => r.advice k.lambda1 (i : ℤ))
      (fun i : ℕ => r.advice k.lambda2 (i : ℤ)) (fun i : ℕ => r.advice k.z (i : ℤ)) where
  init := Columns.init ns hpos hne hx hy hinit hQ
  rows := Columns.rows_of_q ns hpos hne hg hq
  words := Columns.words ns hpos hq
  sums := rfl
  out := Columns.out_eq ns

/-- A `hash_to_point` region of a chip of columns `k` establishes the contract of
the instruction, when the lookup table holds the generators `S` and `Q` is not the
identity. -/
theorem Columns.contract {k : Columns} {T : List (Fp × Fp × Fp)} {r : Region Fp}
    (ns : List ℕ) (hpos : ∀ n ∈ ns, 0 < n) (hne : ns ≠ []) {x y : Fp}
    {S : ℕ → Point} {Q : Point} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (hx : r.advice k.xA 0 = x) (hy : r.fixed k.yQ 0 = y) (hinit : k.InitialYQ r 0)
    (hQ : coords Q = (x, y)) (hg : ∀ i : ℕ, i < ns.sum → k.RowGate T r (i : ℤ))
    (hq : ∀ i : ℕ, i < ns.sum → r.fixed k.qS2 (i : ℤ) = ((Columns.qOf ns i : ℕ) : Fp)) :
    Contract S Q
      (Columns.piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns)
      (sumCells (fun i : ℕ => r.advice k.z (i : ℤ)) 0
        (Columns.piecesOf (fun i : ℕ => r.advice k.z (i : ℤ)) 0 ns))
      (r.advice k.xA (ns.sum : ℤ), r.advice k.lambda1 (ns.sum : ℤ)) :=
  sound tbl hQ0 (Columns.constraints ns hpos hne hx hy hinit hQ hg hq)

/-! ## Completeness -/

/-- What the gates and the fixed cells of a `hash_to_point` region state, for a
message whose pieces have `ns` words and the coordinates `(xQ, yQ)` of `Q`. The
columns are functions of the row: the advice columns `x_a`, `x_p`, `λ_1`, `λ_2`, and
the running sum `z`, and the fixed column `q_s2`. Row `ns.sum`, after the last word,
holds the output: `x_a` and, in the column of `λ_1`, the final `y_a`.

Where `Constraints` takes the looked-up word and the `y`-coordinate of the
accumulator as functions of the row, this states the lookup and the two polynomials
of the "Sinsemilla gate" over the cells, as `Columns.RowGate` does, with the value
of `q_s2` on every row and the gate "Initial y_Q". `Gates.constraints` derives
`Constraints` from it, and `Gates.region` gives the hypotheses of
`Columns.constraints` for a region that holds these columns. -/
structure Gates (T : List (Fp × Fp × Fp)) (ns : List ℕ) (xQ yQ : Fp)
    (xa xp l1 l2 z q : ℕ → Fp) : Prop where
  /-- The cell of `x_a` on the first row is fixed to the `x`-coordinate of `Q`. -/
  x_q : xa 0 = xQ
  /-- The gate "Initial y_Q", with the fixed `y_Q`. -/
  initial_y_q : yQ * 2 - (l1 0 + l2 0) * (xa 0 - (l1 0 * l1 0 - xa 0 - xp 0)) = 0
  /-- The value that the region fixes `q_s2` to on each row. -/
  q_s2 : ∀ i < ns.sum, q i = ((Columns.qOf ns i : ℕ) : Fp)
  /-- The lookup of each row: the word, and the coordinates of the generator. -/
  lookup : ∀ i < ns.sum,
    (z i - (q i - q i * (q i - 1)) * z (i + 1) * 1024, xp i,
      (l1 i + l2 i) * (xa i - (l1 i * l1 i - xa i - xp i)) * Columns.inv2 -
        l1 i * (xa i - xp i)) ∈ T
  /-- The constraint "Secant line" of each row. -/
  secant : ∀ i < ns.sum,
    l2 i * l2 i - (xa (i + 1) + (l1 i * l1 i - xa i - xp i) + xa i) = 0
  /-- The constraint "y check" of each row. -/
  ycheck : ∀ i < ns.sum,
    l2 i * 4 * (xa i - xa (i + 1)) -
      ((l1 i + l2 i) * (xa i - (l1 i * l1 i - xa i - xp i)) * 2 +
          (2 - q i * (q i - 1)) *
            ((l1 (i + 1) + l2 (i + 1)) *
              (xa (i + 1) - (l1 (i + 1) * l1 (i + 1) - xa (i + 1) - xp (i + 1)))) +
        q i * (q i - 1) * 2 * l1 (i + 1)) = 0

/-- A region whose cells in the columns `k` of a chip are those of columns that
satisfy `Gates` has what `Columns.constraints` takes: the cell fixed to the
`x`-coordinate of `Q`, the gate "Initial y_Q", the `Columns.RowGate` of every row,
and the value of `q_s2` on every row. -/
theorem Gates.region {T : List (Fp × Fp × Fp)} {ns : List ℕ} {x y : Fp}
    {xa xp l1 l2 z q : ℕ → Fp} (g : Gates T ns x y xa xp l1 l2 z q)
    {k : Columns} {r : Region Fp}
    (hxa : ∀ i : ℕ, r.advice k.xA (i : ℤ) = xa i) (hxp : ∀ i : ℕ, r.advice k.xP (i : ℤ) = xp i)
    (hl1 : ∀ i : ℕ, r.advice k.lambda1 (i : ℤ) = l1 i)
    (hl2 : ∀ i : ℕ, r.advice k.lambda2 (i : ℤ) = l2 i)
    (hz : ∀ i : ℕ, r.advice k.z (i : ℤ) = z i) (hq : ∀ i : ℕ, r.fixed k.qS2 (i : ℤ) = q i)
    (hy : r.fixed k.yQ 0 = y) :
    r.advice k.xA 0 = x ∧ k.InitialYQ r 0 ∧ (∀ i : ℕ, i < ns.sum → k.RowGate T r (i : ℤ)) ∧
      ∀ i : ℕ, i < ns.sum → r.fixed k.qS2 (i : ℤ) = ((Columns.qOf ns i : ℕ) : Fp) := by
  have c0 : ∀ (f : ℤ → Fp) (g : ℕ → Fp), (∀ i : ℕ, f (i : ℤ) = g i) → f 0 = g 0 :=
    fun f g h => h 0
  have c1 : ∀ (f : ℤ → Fp) (g : ℕ → Fp) (i : ℕ), (∀ i : ℕ, f (i : ℤ) = g i) →
      f ((i : ℤ) + 1) = g (i + 1) := fun f g i h => h (i + 1)
  refine ⟨(c0 _ _ hxa).trans g.x_q, ?_, fun i hi => ⟨?_, ?_, ?_⟩,
    fun i hi => (hq i).trans (g.q_s2 i hi)⟩
  · have e := g.initial_y_q
    rw [← hy, ← c0 _ _ hl1, ← c0 _ _ hl2, ← c0 _ _ hxa, ← c0 _ _ hxp] at e
    exact e
  · have e := g.lookup i hi
    rw [← c1 _ _ i hz, ← hz, ← hq, ← hxp, ← hl1, ← hl2, ← hxa] at e
    exact e
  · have e := g.secant i hi
    rw [← c1 _ _ i hxa, ← hl1, ← hl2, ← hxa, ← hxp] at e
    exact e
  · have e := g.ycheck i hi
    rw [← c1 _ _ i hxa, ← c1 _ _ i hl1, ← c1 _ _ i hl2, ← c1 _ _ i hxp, ← hl1, ← hl2, ← hxa,
      ← hxp, ← hq] at e
    exact e

/-- Columns that satisfy `Gates` satisfy `Constraints`: the pieces are the cells of
the running sum on the first row of each, the looked-up word is the expression of
the gate, and the `y`-coordinate of the accumulator is half of `Y_A`, and on the
row after the last word the cell of the final `y_a`. -/
theorem Gates.constraints {T : List (Fp × Fp × Fp)} {ns : List ℕ} {x y : Fp}
    {xa xp l1 l2 z q : ℕ → Fp} (g : Gates T ns x y xa xp l1 l2 z q)
    (hpos : ∀ n ∈ ns, 0 < n) (hne : ns ≠ []) {Q : Point} (hQ : coords Q = (x, y)) :
    Constraints T Q (Columns.piecesOf z 0 ns) (sumCells z 0 (Columns.piecesOf z 0 ns))
      (xa ns.sum, l1 ns.sum)
      (fun i => z i - (q i - q i * (q i - 1)) * z (i + 1) * 1024) xa
      (fun i => if i < ns.sum then yA (xa i) (xp i) (l1 i) (l2 i) * Columns.inv2
        else l1 ns.sum)
      xp l1 l2 z := by
  let r : Region Fp :=
    { advice := fun c o =>
        match c with
        | 0 => xa o.toNat
        | 1 => xp o.toNat
        | 2 => z o.toNat
        | 3 => l1 o.toNat
        | _ => l2 o.toNat
      fixed := fun c o =>
        match c with
        | 0 => q o.toNat
        | _ => y }
  obtain ⟨hx, hinit, hg, hq⟩ := g.region (k := ⟨0, 1, 2, 3, 4, 0, 1⟩) (r := r)
    (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) (fun _ => rfl) rfl
  exact Columns.constraints (k := ⟨0, 1, 2, 3, 4, 0, 1⟩) (r := r) ns hpos hne hx rfl hinit hQ
    hg hq

/-- `sound` from the gates: columns that satisfy `Gates` establish the contract, when
the lookup table holds the generators `S` and `Q`, whose coordinates the region
fixes, is not the identity. -/
theorem Gates.sound {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {ns : List ℕ} {x y : Fp}
    {xa xp l1 l2 z q : ℕ → Fp} (g : Gates T ns x y xa xp l1 l2 z q)
    (hpos : ∀ n ∈ ns, 0 < n) (hne : ns ≠ []) {Q : Point} (hQ : coords Q = (x, y))
    (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0) :
    Contract S Q (Columns.piecesOf z 0 ns) (sumCells z 0 (Columns.piecesOf z 0 ns))
      (xa ns.sum, l1 ns.sum) :=
  HashToPoint.sound tbl hQ0 (g.constraints hpos hne hQ)

/-- For every message whose hash is a point, the cells that `hash_to_point` assigns
(`rowXA`, `rowXP`, `rowLambda1`, `rowLambda2`, and `rowZ` of
`HashToPoint/Assignment.lean`, with `q_s2` as the region fixes it) satisfy its gates
and hold that point in the output cells. The pieces hold integers `Ns` of their
numbers of words, as in `Contract`, each piece has at least one word, and the lookup
table holds every generator.

That `SinsemillaHashToPoint` of the message is a point is the one exceptional case:
where it is `⊥`, an incomplete addition of some row has no slope. It gives that `Q`
and the generators of the words are not the identity. Besides the gates the
conclusion says that the running sums start at the pieces, that their cells are the
`runningSums` of the integers, and that the output cells are the coordinates of the
hash. -/
theorem assignment_gates {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {pieces : List (Fp × ℕ)} {Ns : List ℕ} (tbl : FullGeneratorTable S T)
    (hNs : List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      Ns pieces)
    (hpos : ∀ p ∈ pieces, 0 < p.2) (hne : pieces ≠ [])
    {P : Point} (hP : hashToPoint S Q (message Ns pieces) = some P) :
    Gates T (pieces.map Prod.snd) (coords Q).1 (coords Q).2
        (rowXA S Q (rowWords Ns pieces)) (rowXP S (rowWords Ns pieces))
        (rowLambda1 S Q (rowWords Ns pieces)) (rowLambda2 S Q (rowWords Ns pieces))
        (rowZ Ns pieces) (fun i => ((Columns.qOf (pieces.map Prod.snd) i : ℕ) : Fp)) ∧
      Columns.piecesOf (rowZ Ns pieces) 0 (pieces.map Prod.snd) = pieces ∧
      sumCells (rowZ Ns pieces) 0 pieces = runningSums Ns pieces ∧
      (rowXA S Q (rowWords Ns pieces) (numWords pieces),
        rowLambda1 S Q (rowWords Ns pieces) (numWords pieces)) = coords P := by
  have hws : hashWords S Q (rowWords Ns pieces) = some P := by
    rw [hashToPoint_eq, chunks_message] at hP
    exact hP
  have hlen : (rowWords Ns pieces).length = (pieces.map Prod.snd).sum := rowWords_length hNs
  have hpos' : ∀ n ∈ pieces.map Prod.snd, 0 < n := by
    intro n hn
    obtain ⟨p, hp, rfl⟩ := List.mem_map.1 hn
    exact hpos p hp
  have hne' : pieces.map Prod.snd ≠ [] := by simpa using hne
  have h0 : 0 < (rowWords Ns pieces).length := by
    rw [hlen]
    cases pieces with
    | nil => exact absurd rfl hne
    | cons p ps =>
      have := hpos p (List.mem_cons_self ..)
      rw [List.map_cons, List.sum_cons]
      omega
  have hlt : ∀ i, i < (pieces.map Prod.snd).sum → i < (rowWords Ns pieces).length :=
    fun i hi => by rw [hlen]; exact hi
  refine ⟨⟨rfl, row_initial_y_q hws h0, fun _ _ => rfl, fun i hi => ?_, fun i hi => ?_,
      fun i hi => ?_⟩,
    piecesOf_rowZ hNs hpos _ 0 (fun i => by rw [Nat.zero_add]),
    sumCells_rowZ hNs _ 0 (fun i => by rw [Nat.zero_add]), ?_⟩
  · exact row_lookup tbl hws (hlt i hi) (rowWords_getD_lt ..) (rowZ_word hNs i hi)
  · exact row_secant hws (hlt i hi)
  · refine row_ycheck hws (hlt i hi) ?_
    by_cases h : i + 1 < (pieces.map Prod.snd).sum
    · refine Or.inl ⟨hlt _ h, ?_⟩
      show ((Columns.qOf (pieces.map Prod.snd) i : ℕ) : Fp) = 0 ∨
        ((Columns.qOf (pieces.map Prod.snd) i : ℕ) : Fp) = 1
      rcases Columns.qOf_lt _ i h with v | v <;> rw [v]
      · exact Or.inl Nat.cast_zero
      · exact Or.inr Nat.cast_one
    · have e : i + 1 = (pieces.map Prod.snd).sum := by omega
      refine Or.inr ⟨by rw [hlen]; exact e, ?_⟩
      show ((Columns.qOf (pieces.map Prod.snd) i : ℕ) : Fp) = 2
      rw [Columns.qOf_last _ i hpos' hne' e]
      exact Nat.cast_ofNat
  · have e := row_out hws
    rw [hlen] at e
    exact e

/-- For every message whose hash is a point there are cells of a `hash_to_point`
region that satisfy its gates and hold that point in the output cells: those of
`assignment_gates`, under its hypotheses. -/
theorem complete {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {pieces : List (Fp × ℕ)} {Ns : List ℕ} (tbl : FullGeneratorTable S T)
    (hNs : List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      Ns pieces)
    (hpos : ∀ p ∈ pieces, 0 < p.2) (hne : pieces ≠ [])
    {P : Point} (hP : hashToPoint S Q (message Ns pieces) = some P) :
    ∃ xa xp l1 l2 z q : ℕ → Fp,
      Gates T (pieces.map Prod.snd) (coords Q).1 (coords Q).2 xa xp l1 l2 z q ∧
      Columns.piecesOf z 0 (pieces.map Prod.snd) = pieces ∧
      sumCells z 0 pieces = runningSums Ns pieces ∧
      (xa (numWords pieces), l1 (numWords pieces)) = coords P :=
  ⟨_, _, _, _, _, _, assignment_gates tbl hNs hpos hne hP⟩

/-! ## Corollaries of the contract -/

/-- The contract for pieces of at most 25 words each, the most that the Rust API
lets a piece have: the value of each piece is less than `2^(10 n)`, the cell `z_i`
of its running sum holds that value without its `i` lowest words, and the output
is the hash of the bits of those values, when that is a point. -/
theorem Contract.canonical {S : ℕ → Point} {Q : Point} {pieces : List (Fp × ℕ)}
    {zs : List (List Fp)} {out : Fp × Fp} (h : Contract S Q pieces zs out)
    (hn : ∀ p ∈ pieces, p.2 ≤ 25) :
    (∀ p ∈ pieces, p.1.val < 2 ^ (10 * p.2)) ∧
      zs = (pieces.map fun p =>
        (List.range p.2).map fun i => ((p.1.val / 2 ^ (10 * i) : ℕ) : Fp)) ∧
      ∀ P : Point,
        hashToPoint S Q (pieces.flatMap fun p => i2lebsp (10 * p.2) p.1.val) = some P →
          out = coords P ∧ P ≠ 0 := by
  obtain ⟨Ns, hNs, hzs, hash⟩ := h
  obtain ⟨rfl, hlt⟩ := forall₂_val pieces Ns hNs hn
  rw [message_val] at hash
  rw [runningSums_val] at hzs
  exact ⟨hlt, hzs, hash⟩

end Halo2.Gadgets.Sinsemilla.HashToPoint
