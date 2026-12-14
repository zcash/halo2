module

public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Lemmas
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Region
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Rows
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Pieces
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Sound.Region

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

The definitions that `Contract`, `Constraints`, and `sound` use (`GeneratorTable`,
`Row`, `numWords`, `message`, `runningSums`, `Pieces`, and `sumCells`) are in
`HashToPoint/Defs.lean`: what is claimed is in this module and that one. The facts
about words, the generator table, and the hash over words are in
`HashToPoint/Words.lean` and `HashToPoint/Lemmas.lean`, and
`HashToPoint/Region.lean` has `Columns` and the definitions over it. The lemmas of
the proofs of `sound` are in `HashToPoint/Sound/`: `Rows.lean`, whose `Row.of_gate`
and `Row.of_gate_final` derive a `Row` from the polynomials of the gate
`Sinsemilla gate` and the lookup, `Pieces.lean`, and `Region.lean`, with the lemmas
for each field of `Constraints`.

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
