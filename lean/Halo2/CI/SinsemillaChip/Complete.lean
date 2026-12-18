module

public import Halo2.CI.SinsemillaChip.Regions
public import Halo2.Gadgets.Pasta.Order

/-!
# The `SinsemillaChip` fixture is satisfiable

The converse of `Halo2/CI/SinsemillaChip/HashToPoint.lean` and
`Halo2/CI/SinsemillaChip/Commit.lean`: for every message of the hash and every
message and scalar of the commitment there are cells that satisfy the whole circuit,
provided that the hash is a point and that the commitment is a point other than the
identity.

`MySinsemillaCircuit` (`halo2_gadgets/src/sinsemilla.rs`) has two halves.

- The first witnesses three message pieces `l`, `left`, and `right`, of 1, 25, and 25
  words, hashes them with `hash_to_point` on the first chip, witnesses the expected
  hash as a non-identity point, and constrains the output of the hash equal to it.
- The second witnesses two message pieces of 25 words and a scalar, commits to them
  with `commit` on the second chip, witnesses the expected commitment as a
  non-identity point, and constrains the output of the commitment equal to it.

The circuit has no instance cells and declares no values. Its honest inputs are the
integers of the five message pieces and the number whose digits in radix 8 the window
cells of the scalar hold, with the points that they determine. The circuit constrains
the two expected points to be those outputs, so the cells of each are the coordinates
of the output. It witnesses each expected point with `witness_point_non_id`, whose
gate holds of no cells of the identity: the hash is never the identity
(`HashToPoint.hashWords_ne_zero`), and that the commitment is not is a hypothesis.

- `HashToPoint.complete` and `Commit.complete` of the library give the cells of the
  two instructions.
- `circuitCells` is the cells of the circuit from them, with the regions of
  `Regions.lean`, `HashRegion.lean`, and `CommitHashRegion.lean`, and `Circuit.of_gates`
  proves the circuit of them.
- `Circuit.complete` is the statement over honest inputs.

The hypotheses on constants are closed statements, as in the checks:
`FullGeneratorTable S table` says that the fixture's lookup table holds every generator
`S(j)`, `IsQ Q` that the coordinates that the `hash_to_point` shapes fix are those of
`Q`, and `IsWindowTable 84 R fullWidthTable` that the numbers that the shape of the
fixed-base multiplication fixes are the window table of `R`.
-/

@[expose] public section

namespace Halo2.CI.SinsemillaChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint (Columns)
open Halo2.Gadgets.Ecc.MulFixed (tableCoeff tableZ IsWindowTable)

/-- The cells of the circuit. The first half has the message pieces `l`, `left`, and
`right`, the columns of the `hash_to_point` region `parent`, and the expected hash,
which is the output of that region. The second has the message pieces `m0` and `m1`,
the cells `w` that `commit` witnesses with the window cells `k` of its scalar, and the
cells `out` of the commitment, which the expected commitment holds too. The two regions
of `constrain_equal` assign no cell. -/
def circuitCells (l left right : Fp) (xa xp l1 l2 z q : ℕ → Fp) (m0 m1 : Fp)
    (w : Commit.Cells) (k : ℕ → Fp) (out : Fp × Fp) : Circuit.Cells Fp where
  «l» := pieceRegion l
  «left» := pieceRegion left
  «right» := pieceRegion right
  «Witness expected parent» := pointRegion (xa 51, l1 51)
  «parent» := HashRows.region xa xp l1 l2 z q
  «parent == expected parent» := Region.ofColumns [] []
  «witness message» :=
    { «message piece 0» := pieceRegion' m0
      «message piece 1» := pieceRegion' m1 }
  «commit» := commitCells w k out
  «Witness expected result» := pointRegion out
  «result == expected result» := Region.ofColumns [] []

/-- Cells that satisfy the gates of `hash_to_point` for the pieces `l`, `left`, and
`right`, and the gates of `commit` for the pieces `m0` and `m1`, and whose outputs
satisfy the gate `witness non-identity point`, satisfy the circuit. Each lookup
argument holds of the rows where none of its selectors is enabled. -/
theorem Circuit.of_gates {l left right : Fp} {xa xp l1 l2 z q : ℕ → Fp} {m0 m1 : Fp}
    {w : Commit.Cells} {k : ℕ → Fp} {out : Fp × Fp}
    (gh : HashToPoint.Gates table [1, 25, 25] xQ yQ xa xp l1 l2 z q)
    (hpieces : Columns.piecesOf z 0 [1, 25, 25] = [(l, 1), (left, 25), (right, 25)])
    (hparent : WitnessPointNonId.Constraints (xa 51, l1 51))
    (gc : Commit.Gates table (tableCoeff fullWidthTable) (tableZ fullWidthTable) xQ yQ
      [(m0, 25), (m1, 25)] k out w)
    (hout : WitnessPointNonId.Constraints out) (instances : ℕ → ℕ → Fp) :
    Circuit (circuitCells l left right xa xp l1 l2 z q m0 m1 w k out) instances where
  «l» := ⟨⟩
  «left» := ⟨⟩
  «right» := ⟨⟩
  «Witness expected parent» := pointRegion_shape hparent
  «parent» := HashRows.region_shape gh
  «parent == expected parent» := ⟨⟩
  «witness message» := ⟨⟨⟩, ⟨⟩⟩
  «commit» := commitCells_constraints gc
  «Witness expected result» := pointRegion_shape hout
  «result == expected result» := ⟨⟩
  «parent / z_0 (copy of message piece)» :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 0 (0, 0)).1) hpieces
  «parent / z_0 (copy of message piece) #1» :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 1 (0, 0)).1) hpieces
  «parent / z_0 (copy of message piece) #2» :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 2 (0, 0)).1) hpieces
  «parent / x_a #50» := rfl
  «parent / y_a» := rfl
  «commit / M / z_0 (copy of message piece)» :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 0 (0, 0)).1) gc.pieces_copy
  «commit / M / z_0 (copy of message piece) #1» :=
    congrArg (fun ps : List (Fp × ℕ) => (ps.getD 1 (0, 0)).1) gc.pieces_copy
  «Witness expected result / x» := rfl
  «Witness expected result / y» := rfl
  «lookup0 disabled» := Lookup.lookup0.disabled_holds
  «lookup1 disabled» := Lookup.lookup1.disabled_holds
  «lookup2 disabled» := Lookup.lookup2.disabled_holds

/-- The fixture is satisfiable for every honest input: there are cells of the circuit
that satisfy it and hold the inputs and the outputs.

The first half hashes the message pieces `l`, of one word, and `left` and `right`, of
25 words each, given by their integers. Their Sinsemilla hash is a point `P`: that it
is not `⊥` is the exceptional case of `hash_to_point`. The regions `l`, `left`, and
`right` hold the pieces, and the output of the hash and the expected hash both hold `P`.

The second half commits to the message pieces `m0` and `m1`, of 25 words each, with the
scalar whose 85 digits in radix 8 are those of `n`, a number below `2^255`. Their
Sinsemilla commitment is a point `C`: that it is not `⊥` is the exceptional case of
`commit`. The circuit witnesses the expected commitment as a non-identity point and
constrains the commitment equal to it, so `C` is not the identity. The regions of
`witness message` hold the pieces, the window cells hold the digits of `n`, and the
output of the commitment and the expected commitment both hold `C`.

The circuit has no instance cells. -/
theorem Circuit.complete {S : ℕ → Point} {Q R : Point}
    (tbl : HashToPoint.FullGeneratorTable S table) (hQ : IsQ Q)
    (T : IsWindowTable 84 R fullWidthTable)
    {l left right : ℕ} (hl : l < 2 ^ 10) (hleft : left < 2 ^ 250) (hright : right < 2 ^ 250)
    {P : Point}
    (hP : hashToPoint S Q (i2lebsp 10 l ++ i2lebsp 250 left ++ i2lebsp 250 right) = some P)
    {m0 m1 n : ℕ} (hm0 : m0 < 2 ^ 250) (hm1 : m1 < 2 ^ 250) (hn : n < 2 ^ 255)
    {C : Point} (hC : Sinsemilla.commit S Q R n (i2lebsp 250 m0 ++ i2lebsp 250 m1) = some C)
    (hC0 : C ≠ 0) (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧
      Cell.«witness message piece».«witness message piece» c.«l» = (l : Fp) ∧
      Cell.«witness message piece».«witness message piece» c.«left» = (left : Fp) ∧
      Cell.«witness message piece».«witness message piece» c.«right» = (right : Fp) ∧
      (Cell.«hash_to_point».«x_a #50» c.«parent», Cell.«hash_to_point».«y_a» c.«parent») =
        coords P ∧
      (Cell.«witness non-identity point».«x» c.«Witness expected parent»,
        Cell.«witness non-identity point».«y» c.«Witness expected parent») = coords P ∧
      Cell.«witness message piece #1».«witness message piece»
        c.«witness message».«message piece 0» = (m0 : Fp) ∧
      Cell.«witness message piece #1».«witness message piece»
        c.«witness message».«message piece 1» = (m1 : Fp) ∧
      (∀ w : ℕ, w < 85 →
        c.«commit».«[r] R».«Full-width fixed-base mul (incomplete addition)».advice 4 (w : ℤ) =
          ((n / 8 ^ w % 8 : ℕ) : Fp)) ∧
      (Cell.«complete point addition».«x_r» c.«commit».«M + [r] R»,
        Cell.«complete point addition».«y_r» c.«commit».«M + [r] R») = coords C ∧
      (Cell.«witness non-identity point».«x» c.«Witness expected result»,
        Cell.«witness non-identity point».«y» c.«Witness expected result») = coords C := by
  have hNs : List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      [l, left, right] [((l : Fp), 1), ((left : Fp), 25), ((right : Fp), 25)] :=
    .cons ⟨hl, rfl⟩ (.cons ⟨hleft, rfl⟩ (.cons ⟨hright, rfl⟩ .nil))
  have hmsg : HashToPoint.message [l, left, right]
        [((l : Fp), 1), ((left : Fp), 25), ((right : Fp), 25)] =
      i2lebsp 10 l ++ i2lebsp 250 left ++ i2lebsp 250 right := by
    simp [HashToPoint.message]
  rw [← hmsg] at hP
  have hP0 : P ≠ 0 := by
    refine HashToPoint.hashWords_ne_zero (S := S) (A := Q)
      (ws := HashToPoint.rowWords [l, left, right]
        [((l : Fp), 1), ((left : Fp), 25), ((right : Fp), 25)]) ?_ ?_
    · rw [← HashToPoint.chunks_message, ← HashToPoint.hashToPoint_eq]
      exact hP
    · rw [HashToPoint.rowWords_length hNs]
      exact Nat.succ_pos 50
  obtain ⟨xa, xp, l1, l2, z, qs, gh, hpieces, -, hout⟩ :=
    HashToPoint.complete (T := table) tbl hNs (by simp) (by simp) hP
  rw [hQ] at gh
  have hNs' : List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      [m0, m1] [((m0 : Fp), 25), ((m1 : Fp), 25)] :=
    .cons ⟨hm0, rfl⟩ (.cons ⟨hm1, rfl⟩ .nil)
  have hmsg' : HashToPoint.message [m0, m1] [((m0 : Fp), 25), ((m1 : Fp), 25)] =
      i2lebsp 250 m0 ++ i2lebsp 250 m1 := by
    simp [HashToPoint.message]
  rw [← hmsg'] at hC
  obtain ⟨w, gc, -⟩ :=
    Commit.complete (T := table) (k := fun w => ((n / 8 ^ w % 8 : ℕ) : Fp)) tbl T (q_nsmul _) hNs'
      (by simp) (by simp) hn (fun _ _ => rfl) hC
  rw [hQ] at gc
  exact ⟨circuitCells l left right xa xp l1 l2 z qs m0 m1 w _ (coords C),
    Circuit.of_gates gh hpieces (WitnessPointNonId.complete ⟨P, hP0, hout⟩) gc
      (WitnessPointNonId.complete ⟨C, hC0, rfl⟩) instances,
    rfl, rfl, rfl, hout, hout, rfl, rfl, fun _ _ => rfl, rfl, rfl⟩

end Halo2.CI.SinsemillaChip
