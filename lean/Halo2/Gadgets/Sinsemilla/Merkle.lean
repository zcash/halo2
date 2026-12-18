module

public import Halo2.Gadgets.Sinsemilla.HashToPoint
public import Halo2.Gadgets.Utilities.CondSwap
public import Halo2.Gadgets.Sinsemilla.Merkle.Defs
public import Halo2.Gadgets.Sinsemilla.Merkle.Sound
public import Halo2.Gadgets.Sinsemilla.Merkle.Assignment
public import Halo2.Gadgets.Utilities.LookupRangeCheck
import Mathlib.Data.List.GetD

/-!
# The Merkle path gadget

What the Merkle gadget of `halo2_gadgets` establishes: `MerkleInstructions::hash_layer`
(`src/sinsemilla/merkle.rs`, implemented by `MerkleChip` in
`src/sinsemilla/merkle/chip.rs`) and `MerklePath::calculate_root`, which calls it
once for each layer after a conditional swap.

The chip hashes three message pieces, `a = l ‖ left[0..240)`,
`b = left[240..250) ‖ left[250..255) ‖ right[0..5)`, and `c = right[5..255)`, and its
gate `Decomposition check` ties them to `left` and `right` as field elements. The
pieces therefore hold some 255-bit encodings of `left` and `right`, which need not be
the canonical ones, and the hash is unconstrained when it is `⊥`.

- `MerkleLevel` says exactly that of one layer, and is the `HashLayer.Contract`.
  `MerkleLevel.eq_crh` gives the conditions under which it is `MerkleCRH` of the
  Zcash protocol specification (§ 5.4.1.3), here `crh`.
- `MerklePath` is a path of any depth of such layers, and `CalculateRoot.Contract`
  says that the root is that of such a path from the leaf, for the siblings and the
  position that the witnessed cells hold.
- `HashLayer.Constraints` is what the regions of one layer constrain: its
  `hash_to_point` by its contract, the copies of the cells of index 1 of the
  running sums of `a` and `b` that the hash returns, the two 5-bit range checks,
  and the four polynomials of the gate. `CalculateRoot.Constraints` is a conditional swap and a
  layer at each level, each by its contract.
- `CalculateRoot.Level.path` is `CalculateRoot.sound` for a path given as a list of
  its levels: `CalculateRoot.LevelCells` is the cells of one level, and
  `CalculateRoot.Level` the contracts of its swap and of its layer. A proof about a
  circuit, which states each level over cells of its own, applies this form.
- `HashLayer.Gates` and `CalculateRoot.Gates` are what the gates of the regions
  state: the gates of the `hash_to_point` region (`HashToPoint.Gates`), the
  constraints of the two short range checks, and the gate of the conditional swap,
  in the place of their contracts. `HashLayer.Cells` is the cells that a layer
  witnesses. `HashLayer.Gates.constraints` and `CalculateRoot.Gates.constraints`
  derive the `Constraints` from them, and `HashLayer.Gates.sound` and
  `CalculateRoot.Gates.sound` the contracts.
- `HashLayer.assignment` and `CalculateRoot.assignment` are the cells that the chip
  assigns for given 255-bit encodings of the nodes, canonical or not, and
  `HashLayer.assignment_gates` and `CalculateRoot.assignment_gates` say that they
  satisfy the gates when the hash of each layer is a point. That the hash is not
  `⊥` is the one exceptional case.
- `HashLayer.complete` and `CalculateRoot.complete` say that there are cells that
  satisfy the gates, for every layer that is a `MerkleLevelDefined`: one with
  255-bit encodings of `left` and `right` whose hash is a point with the
  `x`-coordinate `out`. `MerkleLevelDefined.of_crh` gives it from `crh`, and
  `CalculateRoot.complete_of_pos` states the path by its position.

The definitions `crh`, `MerkleLevel`, `MerkleLevelDefined`, and `MerklePath` are in
`Merkle/Defs.lean`: what is claimed is in this module and that one. The lemmas of
the proofs of `sound` are in `Merkle/Sound.lean`, and the pieces that a layer
assigns in `Merkle/Assignment.lean`.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Merkle
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-! ## `hash_layer` -/

namespace HashLayer

/-- What `MerkleInstructions::hash_layer` provides, for the generators `S` and `Q`
that the circuit fixes and the level `l`: the output is a `MerkleLevel` of `left` and
`right`. -/
def Contract (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp) : Prop :=
  MerkleLevel S Q l left right out

/-- What the regions of one `hash_layer` constrain. The `hash_to_point` of the
pieces `a` (25 words), `b` (2 words), and `c` (25 words) is given by its contract:
its running sums are `zs_a`, `zs_b`, and `zs_c`, its output cells are `hash`, and
`out` is the `x`-coordinate of that output. The cells `z1_a` and `z1_b` are copies
of the cells of index 1 of the running sums of `a` and `b`. The cells `b1` and `b2`
are range-checked to 5 bits, and the four equations are those of the gate
`Decomposition check`. -/
structure Constraints (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp)
    (a b c z1_a z1_b b1 b2 : Fp) (zs_a zs_b zs_c : List Fp) (hash : Fp × Fp) : Prop where
  hash_contract :
    HashToPoint.Contract S Q [(a, 25), (b, 2), (c, 25)] [zs_a, zs_b, zs_c] hash
  out : out = hash.1
  z1_a_copy : zs_a[1]? = some z1_a
  z1_b_copy : zs_b[1]? = some z1_b
  b1_below : Below (2 ^ 5) b1
  b2_below : Below (2 ^ 5) b2
  l_check : a - z1_a * 1024 - (l : Fp) = 0
  left_check : z1_a + (b - z1_b * 1024 + b1 * 1024) * ((2 ^ 240 : ℕ) : Fp) - left = 0
  right_check : b2 + c * 32 - right = 0
  b1_b2_check : z1_b - (b1 + b2 * 32) = 0

/-- The regions of one `hash_layer` establish its contract, when `l` is a 10-bit
value. -/
theorem sound {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    {a b c z1_a z1_b b1 b2 : Fp} {zs_a zs_b zs_c : List Fp} {hash : Fp × Fp}
    (hl : l < 2 ^ 10)
    (h : Constraints S Q l left right out a b c z1_a z1_b b1 b2 zs_a zs_b zs_c hash) :
    Contract S Q l left right out :=
  HashLayer.merkleLevel hl h.hash_contract h.out h.z1_a_copy h.z1_b_copy h.b1_below h.b2_below
    h.l_check h.left_check h.right_check h.b1_b2_check

/-- The cells that one `hash_layer` witnesses: the message pieces `a`, `b`, and `c`,
the copies `z1_a` and `z1_b` of cells of the running sums, the cells `b1` and `b2`
with the shifted element and the fixed inverse of `2^5` of the short range check of
each, and the columns of the `hash_to_point` region, as functions of the row. -/
structure Cells where
  /-- The message piece `a`. -/
  a : Fp
  /-- The message piece `b`. -/
  b : Fp
  /-- The message piece `c`. -/
  c : Fp
  /-- The copy of the cell of index 1 of the running sum of `a`. -/
  z1_a : Fp
  /-- The copy of the cell of index 1 of the running sum of `b`. -/
  z1_b : Fp
  /-- The cell `b_1`. -/
  b1 : Fp
  /-- The cell `b_2`. -/
  b2 : Fp
  /-- The shifted element of the short range check of `b_1`. -/
  b1_shifted : Fp
  /-- The fixed cell of the short range check of `b_1`. -/
  b1_inv : Fp
  /-- The shifted element of the short range check of `b_2`. -/
  b2_shifted : Fp
  /-- The fixed cell of the short range check of `b_2`. -/
  b2_inv : Fp
  /-- The column `x_a` of the hash. -/
  xa : ℕ → Fp
  /-- The column `x_p` of the hash. -/
  xp : ℕ → Fp
  /-- The column `λ_1` of the hash. -/
  lambda1 : ℕ → Fp
  /-- The column `λ_2` of the hash. -/
  lambda2 : ℕ → Fp
  /-- The column of the running sums of the hash. -/
  z : ℕ → Fp
  /-- The fixed column `q_s2` of the hash. -/
  q : ℕ → Fp

/-- What the gates of the regions of one `hash_layer` state of its cells `w`, with
`(xQ, yQ)` the coordinates of `Q`. Where `Constraints` takes the `hash_to_point` by
its contract and the two range checks by their conclusions, this has the gates of
the hash (`HashToPoint.Gates`, for pieces of 25, 2, and 25 words, whose running sums
start on rows 0, 25, and 27 and whose output is on row 52) and the constraints of
the two short range checks, which look up the first column of the generator table.
`Gates.constraints` derives `Constraints` from it. -/
structure Gates (T : List (Fp × Fp × Fp)) (xQ yQ : Fp) (l : ℕ) (left right out : Fp)
    (w : Cells) : Prop where
  /-- The gates of the `hash_to_point` region. -/
  hash : HashToPoint.Gates T [25, 2, 25] xQ yQ w.xa w.xp w.lambda1 w.lambda2 w.z w.q
  /-- The running sum of `a` starts at the piece. -/
  a_copy : w.z 0 = w.a
  /-- The running sum of `b` starts at the piece. -/
  b_copy : w.z 25 = w.b
  /-- The running sum of `c` starts at the piece. -/
  c_copy : w.z 27 = w.c
  /-- The output is the `x`-coordinate of the hash. -/
  out : out = w.xa 52
  /-- The copy of the cell of index 1 of the running sum of `a`. -/
  z1_a_copy : w.z1_a = w.z 1
  /-- The copy of the cell of index 1 of the running sum of `b`. -/
  z1_b_copy : w.z1_b = w.z 26
  /-- The short range check of `b_1` to 5 bits. -/
  b1_check : Utilities.LookupRangeCheck.ShortRangeCheck.Constraints 10 5 (T.map Prod.fst)
    w.b1 w.b1_shifted w.b1_inv
  /-- The short range check of `b_2` to 5 bits. -/
  b2_check : Utilities.LookupRangeCheck.ShortRangeCheck.Constraints 10 5 (T.map Prod.fst)
    w.b2 w.b2_shifted w.b2_inv
  /-- The polynomial `l_check` of the gate `Decomposition check`. -/
  l_check : w.a - w.z1_a * 1024 - (l : Fp) = 0
  /-- The polynomial `left_check` of the gate `Decomposition check`. -/
  left_check :
    w.z1_a + (w.b - w.z1_b * 1024 + w.b1 * 1024) * ((2 ^ 240 : ℕ) : Fp) - left = 0
  /-- The polynomial `right_check` of the gate `Decomposition check`. -/
  right_check : w.b2 + w.c * 32 - right = 0
  /-- The polynomial `b1_b2_check` of the gate `Decomposition check`. -/
  b1_b2_check : w.z1_b - (w.b1 + w.b2 * 32) = 0

/-- Cells that satisfy `Gates` satisfy `Constraints`, when the lookup table holds
the generators `S` and `Q` is not the identity: the running sums are the cells of
the column `z` on the rows of each piece, and the output of the hash is on row 52. -/
theorem Gates.constraints {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point} {l : ℕ}
    {left right out : Fp} {w : Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (g : Gates T (coords Q).1 (coords Q).2 l left right out w) :
    Constraints S Q l left right out w.a w.b w.c w.z1_a w.z1_b w.b1 w.b2
      ((List.range' 0 25).map w.z) ((List.range' 25 2).map w.z) ((List.range' 27 25).map w.z)
      (w.xa 52, w.lambda1 52) where
  hash_contract := by
    have h := HashToPoint.sound tbl hQ0
      (g.hash.constraints (by decide) (by decide) (Q := Q) rfl)
    have e : Columns.piecesOf w.z 0 [25, 2, 25] = [(w.a, 25), (w.b, 2), (w.c, 25)] := by
      rw [← g.a_copy, ← g.b_copy, ← g.c_copy]
      rfl
    rw [e] at h
    exact h
  out := g.out
  z1_a_copy := by rw [g.z1_a_copy]; rfl
  z1_b_copy := by rw [g.z1_b_copy]; rfl
  b1_below := Utilities.LookupRangeCheck.ShortRangeCheck.sound tbl.rangeTable (by decide)
    Utilities.LookupRangeCheck.ShortRangeCheck.ten_bits g.b1_check
  b2_below := Utilities.LookupRangeCheck.ShortRangeCheck.sound tbl.rangeTable (by decide)
    Utilities.LookupRangeCheck.ShortRangeCheck.ten_bits g.b2_check
  l_check := g.l_check
  left_check := g.left_check
  right_check := g.right_check
  b1_b2_check := g.b1_b2_check

/-- `sound` from the gates: cells that satisfy `Gates` establish the contract, when
the lookup table holds the generators `S`, `Q` is not the identity, and `l` is a
10-bit value. -/
theorem Gates.sound {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point} {l : ℕ}
    {left right out : Fp} {w : Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (hl : l < 2 ^ 10) (g : Gates T (coords Q).1 (coords Q).2 l left right out w) :
    Contract S Q l left right out :=
  HashLayer.sound hl (g.constraints tbl hQ0)

/-- The cells that `hash_layer` assigns for the level `l` and 255-bit encodings `L`
and `R` of the two nodes: the pieces of `Merkle/Assignment.lean`, `L / 2^250` and
`R mod 2^5` for `b_1` and `b_2`, each with the cells of its short range check, and
the columns that `hash_to_point` assigns for the pieces
(`HashToPoint/Assignment.lean`). -/
def assignment (S : ℕ → Point) (Q : Point) (l L R : ℕ) : Cells where
  a := ((pieceA l L : ℕ) : Fp)
  b := ((pieceB L R : ℕ) : Fp)
  c := ((pieceC R : ℕ) : Fp)
  z1_a := rowZ [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R) 1
  z1_b := rowZ [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R) 26
  b1 := ((L / 2 ^ 250 : ℕ) : Fp)
  b2 := ((R % 2 ^ 5 : ℕ) : Fp)
  b1_shifted := ((L / 2 ^ 250 : ℕ) : Fp) * ((2 ^ (10 - 5) : ℕ) : Fp)
  b1_inv := (((2 ^ 5 : ℕ) : Fp))⁻¹
  b2_shifted := ((R % 2 ^ 5 : ℕ) : Fp) * ((2 ^ (10 - 5) : ℕ) : Fp)
  b2_inv := (((2 ^ 5 : ℕ) : Fp))⁻¹
  xa := rowXA S Q (rowWords [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R))
  xp := rowXP S (rowWords [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R))
  lambda1 := rowLambda1 S Q (rowWords [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R))
  lambda2 := rowLambda2 S Q (rowWords [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R))
  z := rowZ [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R)
  q := fun i => ((Columns.qOf ((honestPieces l L R).map Prod.snd) i : ℕ) : Fp)

/-- The cells that `hash_layer` assigns satisfy the gates of its regions, for a
10-bit level `l` and 255-bit encodings `L` and `R` whose Sinsemilla hash with `l` is
a point `P`: the nodes are `L` and `R` as field elements, and the output is the
`x`-coordinate of `P`. The lookup table holds every generator.

That the hash is not `⊥` is the one exceptional case. The encodings need not be the
canonical ones, since the gate `Decomposition check` states `left` and `right` only
as field elements. -/
theorem assignment_gates {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point} {l L R : ℕ}
    {P : Point} (tbl : FullGeneratorTable S T) (hl : l < 2 ^ 10) (hL : L < 2 ^ 255)
    (hR : R < 2 ^ 255)
    (hP : hashToPoint S Q (i2lebsp 10 l ++ i2lebsp 255 L ++ i2lebsp 255 R) = some P) :
    Gates T (coords Q).1 (coords Q).2 l (L : Fp) (R : Fp) (extract P)
      (assignment S Q l L R) := by
  rw [← message_honestPieces hl hL R] at hP
  obtain ⟨g, hpieces, hsums, hout⟩ :=
    HashToPoint.assignment_gates tbl (holds_honestPieces hl hL hR)
      (by
        intro p hp
        simp only [honestPieces, List.mem_cons, List.not_mem_nil, or_false] at hp
        rcases hp with rfl | rfl | rfl <;> exact Nat.succ_pos _)
      (List.cons_ne_nil _ _) hP
  have ha : (assignment S Q l L R).z 0 = ((pieceA l L : ℕ) : Fp) :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 0 (0, 0)).1) hpieces
  have hb : (assignment S Q l L R).z 25 = ((pieceB L R : ℕ) : Fp) :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 1 (0, 0)).1) hpieces
  have hc : (assignment S Q l L R).z 27 = ((pieceC R : ℕ) : Fp) :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 2 (0, 0)).1) hpieces
  have hz1 : (assignment S Q l L R).z 1 = ((pieceA l L / 2 ^ (10 * 1) : ℕ) : Fp) :=
    congrArg (fun zs : List (List Fp) => (zs.getD 0 []).getD 1 0) hsums
  have hz26 : (assignment S Q l L R).z 26 = ((pieceB L R / 2 ^ (10 * 1) : ℕ) : Fp) :=
    congrArg (fun zs : List (List Fp) => (zs.getD 1 []).getD 1 0) hsums
  have hb1 : L / 2 ^ 250 < 2 ^ 5 := by omega
  have hb2 : R % 2 ^ 5 < 2 ^ 5 := Nat.mod_lt _ (by decide)
  refine ⟨g, ha, hb, hc, (congrArg Prod.fst hout).symm, rfl, rfl,
    Utilities.LookupRangeCheck.ShortRangeCheck.complete tbl.fullRangeTable (by decide)
      (Below.natCast hb1),
    Utilities.LookupRangeCheck.ShortRangeCheck.complete tbl.fullRangeTable (by decide)
      (Below.natCast hb2), ?_, ?_, right_check R, ?_⟩
  · show ((pieceA l L : ℕ) : Fp) - (assignment S Q l L R).z 1 * 1024 - (l : Fp) = 0
    rw [hz1]
    exact l_check hl L
  · show (assignment S Q l L R).z 1 + (((pieceB L R : ℕ) : Fp) -
      (assignment S Q l L R).z 26 * 1024 + ((L / 2 ^ 250 : ℕ) : Fp) * 1024) *
      ((2 ^ 240 : ℕ) : Fp) - (L : Fp) = 0
    rw [hz1, hz26]
    exact left_check hl L R
  · show (assignment S Q l L R).z 26 -
      (((L / 2 ^ 250 : ℕ) : Fp) + ((R % 2 ^ 5 : ℕ) : Fp) * 32) = 0
    rw [hz26]
    exact b1_b2_check L R

/-- For every layer whose hash is a point there are cells of the regions of a
`hash_layer` that satisfy their gates, with the given nodes and output: those of
`assignment_gates`. The level is a 10-bit value and the lookup table holds every
generator.

The hypothesis `MerkleLevelDefined` gives 255-bit encodings `L` and `R` of `left`
and `right`, and says that the Sinsemilla hash of `l`, `L`, and `R` is a point whose
`x`-coordinate is `out`: that the hash is not `⊥` is the one exceptional case. -/
theorem complete {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point} {l : ℕ}
    {left right out : Fp} (tbl : FullGeneratorTable S T) (hl : l < 2 ^ 10)
    (h : MerkleLevelDefined S Q l left right out) :
    ∃ w : Cells, Gates T (coords Q).1 (coords Q).2 l left right out w := by
  obtain ⟨L, R, hL, hR, rfl, rfl, P, hP, rfl⟩ := h
  exact ⟨assignment S Q l L R, assignment_gates tbl hl hL hR hP⟩

end HashLayer

/-- A layer whose hash is a point is a `MerkleLevel`. -/
theorem MerkleLevelDefined.merkleLevel {S : ℕ → Point} {Q : Point} {l : ℕ}
    {left right out : Fp} (h : MerkleLevelDefined S Q l left right out) :
    MerkleLevel S Q l left right out := by
  obtain ⟨L, R, hL, hR, eL, eR, P, hP, rfl⟩ := h
  refine ⟨L, R, hL, hR, eL, eR, fun P' hP' => ?_⟩
  rw [hP] at hP'
  rw [Option.some.inj hP']

/-- A layer whose `MerkleCRH` is not `⊥` is one whose hash is a point, with the
canonical encodings of the two nodes. -/
theorem MerkleLevelDefined.of_crh {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    (h : crh S Q l left right = some out) : MerkleLevelDefined S Q l left right out := by
  have hp : p < 2 ^ 255 := by norm_num [p]
  obtain ⟨P, hP, rfl⟩ := Option.map_eq_some_iff.1 h
  exact ⟨left.val, right.val, Nat.lt_trans (ZMod.val_lt left) hp,
    Nat.lt_trans (ZMod.val_lt right) hp, ZMod.natCast_zmod_val left,
    ZMod.natCast_zmod_val right, P, hP, rfl⟩

/-- A level is `MerkleCRH` of the specification, when neither input has a second
255-bit encoding and the hash is not `⊥`. -/
theorem MerkleLevel.eq_crh {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    (h : MerkleLevel S Q l left right out)
    (hleft : 2 ^ 255 ≤ left.val + p) (hright : 2 ^ 255 ≤ right.val + p)
    {x : Fp} (hx : crh S Q l left right = some x) : out = x := by
  obtain ⟨L, R, hL, hR, eL, eR, hash⟩ := h
  obtain rfl := eq_val_of_natCast_eq hL eL hleft
  obtain rfl := eq_val_of_natCast_eq hR eR hright
  unfold crh at hx
  cases hP : hashToPoint S Q
      (i2lebsp 10 l ++ i2lebsp 255 left.val ++ i2lebsp 255 right.val) with
  | none => rw [hP] at hx; cases hx
  | some P =>
    rw [hP] at hx
    obtain rfl := Option.some.inj hx
    exact hash P hP

/-- A path depends on the position only through the bits below its depth. -/
theorem MerklePath.congr_pos {S : ℕ → Point} {Q : Point} {path : List Fp} {pos pos' : ℕ}
    {leaf root : Fp} (hpos : ∀ i < path.length, pos.testBit i = pos'.testBit i)
    (h : MerklePath S Q path pos leaf root) : MerklePath S Q path pos' leaf root := by
  obtain ⟨node, h0, hr, hs⟩ := h
  refine ⟨node, h0, hr, fun i hi => ?_⟩
  rw [← hpos i hi]
  exact hs i hi

/-! ## `calculate_root` -/

namespace CalculateRoot

/-- What `MerklePath::calculate_root` provides, for the generators `S` and `Q` that
the circuit fixes. Its roles are the `leaf` and the returned `root`, and the cells
that it witnesses at each level, from the leaf up: the siblings `path`, and the bits
`posBits` of the leaf position. There is a position `pos` of as many bits as the
path is long whose bits those cells hold, and `root` is the root of a `MerklePath`
from `leaf` with those siblings at that position. -/
def Contract (S : ℕ → Point) (Q : Point) (path posBits : List Fp) (leaf root : Fp) : Prop :=
  ∃ pos : ℕ, pos < 2 ^ path.length ∧ posBits.length = path.length ∧
    (∀ (i : ℕ) (h : i < posBits.length),
      posBits[i] = if pos.testBit i then 1 else 0) ∧
    MerklePath S Q path pos leaf root

/-- What the regions of `calculate_root` constrain, by the contracts of the
instructions it calls: at each level, a conditional swap of the node and the
sibling by the position bit (`CondSwapInstructions::swap` of
`src/utilities/cond_swap.rs`, by `Utilities.CondSwap.Swap.Contract`), and a
`hash_layer` of the swapped pair that gives the next node. `node i` is the node at
level `i`, and `left i` and `right i` are the outputs of the swap at that level. -/
structure Constraints (S : ℕ → Point) (Q : Point) (path posBits : List Fp) (leaf root : Fp)
    (node left right : ℕ → Fp) : Prop where
  length : posBits.length = path.length
  leaf : node 0 = leaf
  root : node path.length = root
  swap : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
    Utilities.CondSwap.Swap.Contract (node i) path[i] posBits[i] (left i) (right i)
  hash : ∀ i < path.length, HashLayer.Contract S Q i (left i) (right i) (node (i + 1))

/-- The regions of `calculate_root` establish its contract. -/
theorem sound {S : ℕ → Point} {Q : Point} {path posBits : List Fp} {leaf root : Fp}
    {node left right : ℕ → Fp}
    (c : Constraints S Q path posBits leaf root node left right) :
    Contract S Q path posBits leaf root := by
  have one_ne : (1 : Fp) ≠ 0 := one_ne_zero
  have key : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
      posBits[i] = (if decide (posBits[i] = 1) then 1 else 0) ∧
      left i = (if decide (posBits[i] = 1) then path[i] else node i) ∧
      right i = (if decide (posBits[i] = 1) then node i else path[i]) := by
    intro i h h'
    rcases c.swap i h h' with ⟨e, el, er⟩ | ⟨e, el, er⟩
    · have : ¬ posBits[i] = 1 := by rw [e]; exact one_ne.symm
      simp only [this, decide_false, Bool.false_eq_true, ite_false]
      exact ⟨e, el, er⟩
    · simp only [e, decide_true, ite_true]
      exact ⟨trivial, el, er⟩
  let f : Fin posBits.length → Bool := fun i => decide (posBits[i] = 1)
  have hbit : ∀ (i : ℕ) (h' : i < posBits.length),
      (Nat.ofBits f).testBit i = decide (posBits[i] = 1) := fun i h' =>
    Nat.testBit_ofBits_lt f i h'
  refine ⟨Nat.ofBits f, ?_, c.length, ?_, node, c.leaf, c.root, ?_⟩
  · rw [← c.length]; exact Nat.ofBits_lt_two_pow f
  · intro i h'
    rw [hbit i h']
    exact (key i (c.length ▸ h') h').1
  · intro i h
    have h' : i < posBits.length := c.length ▸ h
    rw [hbit i h', ← (key i h h').2.1, ← (key i h h').2.2]
    exact c.hash i h

/-- What the gates of the regions of `calculate_root` state, with `(xQ, yQ)` the
coordinates of `Q`. Where `Constraints` takes the swap and the layer of each level
by their contracts, this has the gate of the conditional swap
(`Utilities.CondSwap.Swap.Constraints`) and the gates of the layer
(`HashLayer.Gates`), over the cells `cells i` that the layer of level `i` witnesses.
`Gates.constraints` derives `Constraints` from it. -/
structure Gates (T : List (Fp × Fp × Fp)) (xQ yQ : Fp) (path posBits : List Fp)
    (leaf root : Fp) (node left right : ℕ → Fp) (cells : ℕ → HashLayer.Cells) : Prop where
  /-- There is a position bit for each sibling. -/
  length : posBits.length = path.length
  /-- The path starts at the leaf. -/
  leaf : node 0 = leaf
  /-- The path ends at the root. -/
  root : node path.length = root
  /-- The gate of the conditional swap of each level. -/
  swap : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
    Utilities.CondSwap.Swap.Constraints (node i) path[i] posBits[i] (left i) (right i)
  /-- The gates of the layer of each level. -/
  hash : ∀ i < path.length,
    HashLayer.Gates T xQ yQ i (left i) (right i) (node (i + 1)) (cells i)

/-- Cells that satisfy `Gates` satisfy `Constraints`, when the lookup table holds
the generators `S`, `Q` is not the identity, and every level is a 10-bit value. -/
theorem Gates.constraints {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {path posBits : List Fp} {leaf root : Fp} {node left right : ℕ → Fp}
    {cells : ℕ → HashLayer.Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (hdepth : path.length ≤ 2 ^ 10)
    (g : Gates T (coords Q).1 (coords Q).2 path posBits leaf root node left right cells) :
    Constraints S Q path posBits leaf root node left right where
  length := g.length
  leaf := g.leaf
  root := g.root
  swap := fun i h h' => Utilities.CondSwap.Swap.sound (g.swap i h h')
  hash := fun i h =>
    HashLayer.sound (Nat.lt_of_lt_of_le h hdepth) ((g.hash i h).constraints tbl hQ0)

/-- `sound` from the gates: cells that satisfy `Gates` establish the contract, when
the lookup table holds the generators `S`, `Q` is not the identity, and every level
is a 10-bit value. -/
theorem Gates.sound {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {path posBits : List Fp} {leaf root : Fp} {node left right : ℕ → Fp}
    {cells : ℕ → HashLayer.Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (hdepth : path.length ≤ 2 ^ 10)
    (g : Gates T (coords Q).1 (coords Q).2 path posBits leaf root node left right cells) :
    Contract S Q path posBits leaf root :=
  CalculateRoot.sound (g.constraints tbl hQ0 hdepth)

/-- The cells that `calculate_root` assigns to the layer of each level, for 255-bit
encodings `Ls i` and `Rs i` of the pair that level `i` hashes: those of
`HashLayer.assignment`. -/
def assignment (S : ℕ → Point) (Q : Point) (Ls Rs : ℕ → ℕ) (i : ℕ) :
    HashLayer.Cells :=
  HashLayer.assignment S Q i (Ls i) (Rs i)

/-- The cells that `calculate_root` assigns satisfy the gates of its regions, for a
path of at most `2^10` levels, so that every level is a 10-bit value, and a lookup
table that holds every generator.

The pair that level `i` hashes is given by 255-bit encodings `Ls i` and `Rs i`,
which need not be the canonical ones: each position bit is a bit and the pair is the
node and the sibling in the order it selects (`Utilities.CondSwap.Swap.Contract`),
and the Sinsemilla hash of the level and the pair is a point whose `x`-coordinate is
the next node. That no hash is `⊥` is the one exceptional case. -/
theorem assignment_gates {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {path posBits : List Fp} {leaf root : Fp} {node : ℕ → Fp} {Ls Rs : ℕ → ℕ}
    (tbl : FullGeneratorTable S T) (hdepth : path.length ≤ 2 ^ 10)
    (hlen : posBits.length = path.length) (hleaf : node 0 = leaf)
    (hroot : node path.length = root)
    (hswap : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
      Utilities.CondSwap.Swap.Contract (node i) path[i] posBits[i] (Ls i : Fp) (Rs i : Fp))
    (hL : ∀ i < path.length, Ls i < 2 ^ 255) (hR : ∀ i < path.length, Rs i < 2 ^ 255)
    (hhash : ∀ i < path.length, ∃ P : Point,
      hashToPoint S Q (i2lebsp 10 i ++ i2lebsp 255 (Ls i) ++ i2lebsp 255 (Rs i)) = some P ∧
        node (i + 1) = extract P) :
    Gates T (coords Q).1 (coords Q).2 path posBits leaf root node (fun i => (Ls i : Fp))
      (fun i => (Rs i : Fp)) (assignment S Q Ls Rs) where
  length := hlen
  leaf := hleaf
  root := hroot
  swap := fun i h h' => Utilities.CondSwap.Swap.complete (hswap i h h')
  hash := fun i h => by
    obtain ⟨P, hP, e⟩ := hhash i h
    rw [e]
    exact HashLayer.assignment_gates tbl (Nat.lt_of_lt_of_le h hdepth) (hL i h) (hR i h) hP

/-- For every path whose layers all have hashes that are points there are cells of
the regions of `calculate_root` that satisfy their gates, with the given leaf,
siblings, position bits, and nodes. The path has at most `2^10` levels, so that
every level is a 10-bit value, and the lookup table holds every generator.

The nodes `node`, and the pair `left i`, `right i` that each level hashes, are
given: each position bit is a bit and the pair is the node and the sibling in the
order it selects (`Utilities.CondSwap.Swap.Contract`), and level `i` is a
`MerkleLevelDefined` from that pair to the next node. That hypothesis gives the
255-bit encodings of the pair, which need not be the canonical ones, and says that
the hash of the level is not `⊥`: the one exceptional case.

The cells of level `i` are `HashLayer.assignment` for the encodings that the
hypothesis of that level gives. The hypothesis states them existentially, so the
family of cells is a choice of them; `assignment_gates` is the statement for
encodings that are given. -/
theorem complete {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {path posBits : List Fp} {leaf root : Fp} {node left right : ℕ → Fp}
    (tbl : FullGeneratorTable S T) (hdepth : path.length ≤ 2 ^ 10)
    (hlen : posBits.length = path.length) (hleaf : node 0 = leaf)
    (hroot : node path.length = root)
    (hswap : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
      Utilities.CondSwap.Swap.Contract (node i) path[i] posBits[i] (left i) (right i))
    (hdef : ∀ i < path.length, MerkleLevelDefined S Q i (left i) (right i) (node (i + 1))) :
    ∃ cells : ℕ → HashLayer.Cells,
      Gates T (coords Q).1 (coords Q).2 path posBits leaf root node left right cells := by
  have hex : ∀ i, ∃ w : HashLayer.Cells, i < path.length →
      HashLayer.Gates T (coords Q).1 (coords Q).2 i (left i) (right i) (node (i + 1)) w := by
    intro i
    by_cases h : i < path.length
    · obtain ⟨w, hw⟩ := HashLayer.complete tbl (Nat.lt_of_lt_of_le h hdepth) (hdef i h)
      exact ⟨w, fun _ => hw⟩
    · exact ⟨⟨0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, fun _ => 0, fun _ => 0, fun _ => 0, fun _ => 0,
        fun _ => 0, fun _ => 0⟩, fun h' => absurd h' h⟩
  exact ⟨fun i => Classical.choose (hex i), hlen, hleaf, hroot,
    fun i h h' => Utilities.CondSwap.Swap.complete (hswap i h h'),
    fun i h => Classical.choose_spec (hex i) h⟩

/-- `complete` for a path given by its position: the position bits are the bits of
`pos`, and level `i` hashes the node and the sibling `path[i]` in the order that bit
`i` of `pos` gives, as in `MerklePath`. The pair that level `i` hashes is
`left i`, `right i` of the conclusion's `Gates`. -/
theorem complete_of_pos {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q : Point}
    {path : List Fp} {pos : ℕ} {node : ℕ → Fp}
    (tbl : FullGeneratorTable S T) (hdepth : path.length ≤ 2 ^ 10)
    (hdef : ∀ (i : ℕ) (h : i < path.length),
      MerkleLevelDefined S Q i
        (if pos.testBit i then path[i] else node i)
        (if pos.testBit i then node i else path[i])
        (node (i + 1))) :
    ∃ (left right : ℕ → Fp) (cells : ℕ → HashLayer.Cells),
      Gates T (coords Q).1 (coords Q).2 path
        ((List.range path.length).map fun i => if pos.testBit i then (1 : Fp) else 0)
        (node 0) (node path.length) node left right cells := by
  refine ⟨fun i => if pos.testBit i then path.getD i 0 else node i,
    fun i => if pos.testBit i then node i else path.getD i 0, ?_⟩
  refine complete tbl hdepth (by simp) rfl rfl (fun i h h' => ?_) (fun i h => ?_)
  · rw [List.getElem_map, List.getElem_range, List.getD_eq_getElem _ _ h]
    by_cases hb : pos.testBit i
    · simp only [hb, ite_true]
      exact Or.inr ⟨rfl, rfl, rfl⟩
    · simp only [hb, Bool.false_eq_true, ite_false]
      exact Or.inl ⟨rfl, rfl, rfl⟩
  · have e := hdef i h
    rw [← List.getD_eq_getElem _ 0 h] at e
    exact e

/-- The cells of one level of a path: the node that the level starts from, the
sibling and the position bit that its swap witnesses, the pair that the swap
returns, and the output of its hash. -/
structure LevelCells where
  /-- The node that the level starts from. -/
  node : Fp
  /-- The sibling of the node. -/
  sibling : Fp
  /-- The bit of the position at the level. -/
  bit : Fp
  /-- The left input of the hash: the first cell that the swap returns. -/
  left : Fp
  /-- The right input of the hash: the second cell that the swap returns. -/
  right : Fp
  /-- The output of the hash. -/
  out : Fp

/-- What level `l` of a path establishes of its cells: the contract of its
conditional swap, and the contract of its `hash_layer`. -/
structure Level (S : ℕ → Point) (Q : Point) (l : ℕ) (L : LevelCells) : Prop where
  swap : Utilities.CondSwap.Swap.Contract L.node L.sibling L.bit L.left L.right
  hash : HashLayer.Contract S Q l L.left L.right L.out

/-- A level, from the contract of its swap and the contract of its `hash_layer`
over the cells that the swapped pair is copied to. -/
theorem Level.of_copies {S : ℕ → Point} {Q : Point} {l : ℕ} {L : LevelCells}
    {left right : Fp}
    (swap : Utilities.CondSwap.Swap.Contract L.node L.sibling L.bit L.left L.right)
    (hash : HashLayer.Contract S Q l left right L.out)
    (el : left = L.left) (er : right = L.right) : Level S Q l L :=
  ⟨swap, el ▸ er ▸ hash⟩

/-- The levels of a path establish the contract of `calculate_root`: the first
starts from the leaf, each is a `Level`, and the output of each is copied to the
node that the next starts from. The root is the output of the last. -/
theorem Level.path {S : ℕ → Point} {Q : Point} {Ls : List LevelCells} {leaf : Fp}
    (h0 : 0 < Ls.length) (hleaf : Ls[0].node = leaf)
    (hlevel : ∀ (i : ℕ) (hi : i < Ls.length), Level S Q i Ls[i])
    (hnext : ∀ (i : ℕ) (hi : i + 1 < Ls.length), Ls[i + 1].node = Ls[i].out) :
    Contract S Q (Ls.map (·.sibling)) (Ls.map (·.bit)) leaf Ls[Ls.length - 1].out := by
  refine sound
    (node := fun i => if hi : i < Ls.length then Ls[i].node else Ls[Ls.length - 1].out)
    (left := fun i => if hi : i < Ls.length then Ls[i].left else 0)
    (right := fun i => if hi : i < Ls.length then Ls[i].right else 0)
    ⟨by simp, by simp [h0, hleaf], by simp, ?_, ?_⟩
  · intro i h _
    have hi : i < Ls.length := by simpa using h
    simp only [dite_eq_left hi, List.getElem_map]
    exact (hlevel i hi).swap
  · intro i h
    have hi : i < Ls.length := by simpa using h
    by_cases hn : i + 1 < Ls.length
    · simp only [dite_eq_left hi, dite_eq_left hn]
      rw [hnext i hn]
      exact (hlevel i hi).hash
    · obtain rfl : i = Ls.length - 1 := by omega
      simp only [dite_eq_left hi, dite_eq_right hn]
      exact (hlevel _ hi).hash

end CalculateRoot

end Halo2.Gadgets.Sinsemilla.Merkle
