module

public import Halo2.CI.SinsemillaChip.HashRows
public import Halo2.CI.SinsemillaChip.CommitHashRows

/-!
# Check of `hash_to_point` against the `SinsemillaChip` fixture

The fixture transcribes `MySinsemillaCircuit` (`halo2_gadgets/src/sinsemilla.rs`),
which has two Sinsemilla chips over disjoint columns. `HashDomain::hash_to_point`
on the first chip produced the region `parent`, of the shape `hash_to_point`: a
message of three pieces of 1, 25, and 25 words. `CommitDomain::commit` on the second
chip called `hash_to_point` for the region `M` of its component, of the shape
`hash_to_point #1`: a message of two pieces of 25 words. The theorems prove the
instruction's contract from each shape, over the cells that the message pieces are
copied to, the cells of the running sums, and the cells of the output point, and from
the circuit, over the witnessed message pieces. The running sum of each piece is the
cells of the chip's column `z` (advice column 2 of the first chip, 7 of the second)
on the rows of the piece.

The hypotheses are closed statements about constants: `GeneratorTable S table` says
that the fixture's lookup table holds the generators `S(j)`, and `IsQ Q` says that
the coordinates that both shapes fix are those of `Q`. What a `hash_to_point` region
establishes is proved in the library over the columns of any chip (`Columns.contract`
of `Halo2.Gadgets.Sinsemilla.HashToPoint`). The gate, the lookup, and the `q_s2` cell
of each row of the two shapes are read in `HashRows.lean` and `CommitHashRows.lean`,
which `scripts/ci/sinsemilla_gen.py` generates.
-/

@[expose] public section

namespace Halo2.CI.SinsemillaChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- The lookup table of the fixture, over the base field. -/
abbrev table : List (Fp × Fp × Fp) := Table.«generator_table»

/-- `Q` is the point whose coordinates the `hash_to_point` shapes of the fixture
fix: `Q` of the test's hash and commitment domains. -/
abbrev IsQ (Q : Point) : Prop :=
  coords Q =
    (((16881378657874843773681581417214080072526588577393185124335110949068672401040 : ℕ) : Fp),
     ((28133183902167313796350353487269718050617152766571597387899637960749256839611 : ℕ) : Fp))

/-- A region of `hash_to_point` on the first chip, for a message of pieces of 1,
25, and 25 words. -/
theorem hash_to_point_contract {r : Region Fp} (h : Shape.«hash_to_point» r)
    {S : ℕ → Point} {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    HashToPoint.Contract S Q
      [(Cell.«hash_to_point».«z_0 (copy of message piece)» r, 1),
       (Cell.«hash_to_point».«z_0 (copy of message piece) #1» r, 25),
       (Cell.«hash_to_point».«z_0 (copy of message piece) #2» r, 25)]
      [(List.range' 0 1).map fun i : ℕ => r.advice 2 (i : ℤ),
       (List.range' 1 25).map fun i : ℕ => r.advice 2 (i : ℤ),
       (List.range' 26 25).map fun i : ℕ => r.advice 2 (i : ℤ)]
      (Cell.«hash_to_point».«x_a #50» r, Cell.«hash_to_point».«y_a» r) :=
  HashRows.contract h tbl hQ

/-- A region of `hash_to_point` on the second chip, for a message of two pieces of
25 words. -/
theorem hash_to_point_contract' {r : Region Fp} (h : Shape.«hash_to_point #1» r)
    {S : ℕ → Point} {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    HashToPoint.Contract S Q
      [(Cell.«hash_to_point #1».«z_0 (copy of message piece)» r, 25),
       (Cell.«hash_to_point #1».«z_0 (copy of message piece) #1» r, 25)]
      [(List.range' 0 25).map fun i : ℕ => r.advice 7 (i : ℤ),
       (List.range' 25 25).map fun i : ℕ => r.advice 7 (i : ℤ)]
      (Cell.«hash_to_point #1».«x_a #49» r, Cell.«hash_to_point #1».«y_a» r) :=
  CommitHashRows.contract h tbl hQ

/-- In the circuit, the `hash_to_point` of the region `parent` hashes the message
pieces that the regions `l`, `left`, and `right` witness, and its running sums are
the cells of advice column 2 of `parent`. -/
theorem hash_to_point_circuit {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances)
    {S : ℕ → Point} {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    HashToPoint.Contract S Q
      [(Cell.«witness message piece».«witness message piece» c.«l», 1),
       (Cell.«witness message piece».«witness message piece» c.«left», 25),
       (Cell.«witness message piece».«witness message piece» c.«right», 25)]
      [(List.range' 0 1).map fun i : ℕ => c.«parent».advice 2 (i : ℤ),
       (List.range' 1 25).map fun i : ℕ => c.«parent».advice 2 (i : ℤ),
       (List.range' 26 25).map fun i : ℕ => c.«parent».advice 2 (i : ℤ)]
      (Cell.«hash_to_point».«x_a #50» c.«parent», Cell.«hash_to_point».«y_a» c.«parent») := by
  have n := hash_to_point_contract h.«parent» tbl hQ
  rw [h.«parent / z_0 (copy of message piece)», h.«parent / z_0 (copy of message piece) #1»,
    h.«parent / z_0 (copy of message piece) #2»] at n
  exact n

end Halo2.CI.SinsemillaChip
