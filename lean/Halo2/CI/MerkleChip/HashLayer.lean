module

public import Halo2.CI.MerkleChip.HashToPoint
public import Halo2.CI.MerkleChip.HashToPointRows
public import Halo2.CI.MerkleChip.ShortRangeCheck
public import Halo2.Gadgets.Sinsemilla.Merkle

/-!
# Check of `hash_layer` against the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`, which has two Merkle chips over disjoint
columns. Each level of the path calls `MerkleChip::hash_layer`
(`halo2_gadgets/src/sinsemilla/merkle/chip.rs`), which produced seven regions: three
`witness message piece` regions, two `Range check 5 bits` regions, one
`hash_to_point` region, and one `Check piece decomposition` region, whose shape
differs from level to level only in the value of `l` that it fixes. The transcription
states each call as a variant of the component `sinsemilla.merkle.hash_layer`.

A Merkle chip lays its cells out in the five advice columns of its Sinsemilla chip,
so `hash_layer_contract` is stated once, over those columns (`Columns` of
`Halo2.Gadgets.Sinsemilla.HashToPoint`, which are `Chip1.chip` and `Chip2.chip` of
`HashToPointRows.lean` for the two chips of the fixture): it proves the instruction's
contract from what the regions of one call state and the equalities between their
cells. `Decomposition` is the gate `Decomposition check` in those columns, and
`Decomposition.chip1` and `Decomposition.chip2` derive it from the gate of each chip.
The `hash_to_point` region enters by its contract, which gives the running sums that
`z1_a` and `z1_b` are copies of, and the 5-bit range checks are those of
`ShortRangeCheck.lean`.

`hash_to_point_contract` (first chip) and `hash_to_point_contract'` (second chip)
state the `Contract` of `hash_to_point` of a region of each `hash_to_point` shape,
over the cells that the shape names: they are `Chip1.contract` and `Chip2.contract`
of `HashToPointRows.lean`, which `scripts/ci/sinsemilla_gen.py` generates, with the
constants of `HashToPoint.lean`.

`Levels.lean`, which `scripts/ci/merkle_gen.py` generates, applies
`hash_layer_contract` to each variant of the component, reading the hypotheses as
fields of its `Constraints`.

The hypotheses are closed statements about constants: `GeneratorTable S table` says
that the fixture's lookup table holds the generators `S(j)`, and `IsQ Q` says that
the coordinates that the `hash_to_point` shapes fix are those of `Q`.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint (Columns)

/-! ## `hash_to_point` -/

/-- A region of the shape `hash_to_point` establishes the contract of `hash_to_point`,
when the lookup table holds the generators `S` and `Q` is the point whose
coordinates the shape fixes. -/
theorem hash_to_point_contract {r : Region Fp} (h : Shape.«hash_to_point» r) {S : ℕ → Point}
    {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    HashToPoint.Contract S Q
      [(Cell.«hash_to_point».«z_0 (copy of message piece)» r, 25),
       (Cell.«hash_to_point».«z_0 (copy of message piece) #1» r, 2),
       (Cell.«hash_to_point».«z_0 (copy of message piece) #2» r, 25)]
      [(List.range' 0 25).map fun i : ℕ => r.advice 7 (i : ℤ),
       (List.range' 25 2).map fun i : ℕ => r.advice 7 (i : ℤ),
       (List.range' 27 25).map fun i : ℕ => r.advice 7 (i : ℤ)]
      (Cell.«hash_to_point».«x_a #51» r, Cell.«hash_to_point».«y_a» r) :=
  Chip1.contract h tbl hQ

/-- A region of the shape `hash_to_point #1` establishes the contract of
`hash_to_point`, when the lookup table holds the generators `S` and `Q` is the point
whose coordinates the shape fixes. -/
theorem hash_to_point_contract' {r : Region Fp} (h : Shape.«hash_to_point #1» r)
    {S : ℕ → Point} {Q : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q) :
    HashToPoint.Contract S Q
      [(Cell.«hash_to_point #1».«z_0 (copy of message piece)» r, 25),
       (Cell.«hash_to_point #1».«z_0 (copy of message piece) #1» r, 2),
       (Cell.«hash_to_point #1».«z_0 (copy of message piece) #2» r, 25)]
      [(List.range' 0 25).map fun i : ℕ => r.advice 2 (i : ℤ),
       (List.range' 25 2).map fun i : ℕ => r.advice 2 (i : ℤ),
       (List.range' 27 25).map fun i : ℕ => r.advice 2 (i : ℤ)]
      (Cell.«hash_to_point #1».«x_a #51» r, Cell.«hash_to_point #1».«y_a» r) :=
  Chip2.contract h tbl hQ

/-! ## `hash_layer` -/

/-- The polynomials of the gate `Decomposition check` on the first row of a region,
in the columns of a chip. The row holds `a`, `b`, `c`, `left`, and `right`, and the
next `z1_a`, `z1_b`, `b_1`, `b_2`, and `l`. -/
structure Decomposition (k : Columns) (rd : Region Fp) : Prop where
  l_check : rd.advice k.xA 0 - rd.advice k.xA 1 * 1024 - rd.advice k.lambda2 1 = 0
  left_check : rd.advice k.xA 1 +
      (rd.advice k.xP 0 - rd.advice k.xP 1 * 1024 + rd.advice k.z 1 * 1024) *
        ((2 ^ 240 : ℕ) : Fp) -
      rd.advice k.lambda1 0 = 0
  right_check : rd.advice k.lambda1 1 + rd.advice k.z 0 * 32 - rd.advice k.lambda2 0 = 0
  b1_b2_check : rd.advice k.xP 1 - (rd.advice k.z 1 + rd.advice k.lambda1 1 * 32) = 0

/-- The gate of the first chip. -/
theorem Decomposition.chip1 {rd : Region Fp} (g : Gate.«Decomposition check» rd 0) :
    Decomposition Chip1.chip rd :=
  ⟨g.«l_check», g.«left_check», g.«right_check», g.«b1_b2_check»⟩

/-- The gate of the second chip. -/
theorem Decomposition.chip2 {rd : Region Fp} (g : Gate.«Decomposition check #1» rd 0) :
    Decomposition Chip2.chip rd :=
  ⟨g.«l_check», g.«left_check», g.«right_check», g.«b1_b2_check»⟩

/-- The regions of one `hash_layer` on a chip of columns `k`: the three `witness
message piece` regions (`ra`, `rb`, `rc`), the two `Range check 5 bits` regions (`r1`
for `b_1`, `r2` for `b_2`), the `hash_to_point` region (`rh`) by its contract, and the
`Check piece decomposition` region (`rd`) with the level `l` that it fixes, and the
equalities that join them, each as the transcription states it. The inputs are the
cells `left` and `right` of the decomposition region, and the output is the
`x`-coordinate of the hash. -/
theorem hash_layer_contract {k : Columns} {ra rb rc r1 r2 rh rd : Region Fp} {l : ℕ}
    (hl : l < 2 ^ 10) {S : ℕ → Point} {Q : Point}
    (hh : HashToPoint.Contract S Q
      [(rh.advice k.z 0, 25), (rh.advice k.z 25, 2), (rh.advice k.z 27, 25)]
      [(List.range' 0 25).map fun i : ℕ => rh.advice k.z (i : ℤ),
       (List.range' 25 2).map fun i : ℕ => rh.advice k.z (i : ℤ),
       (List.range' 27 25).map fun i : ℕ => rh.advice k.z (i : ℤ)]
      (rh.advice k.xA 52, rh.advice k.lambda1 52))
    (gd : Decomposition k rd) (hlc : rd.advice k.lambda2 1 = ((l : ℕ) : Fp))
    (h1 : Shape.«Range check 5 bits» r1) (h2 : Shape.«Range check 5 bits» r2)
    (ja : rh.advice k.z 0 = ra.advice k.z 0) (jb : rh.advice k.z 25 = rb.advice k.z 0)
    (jc : rh.advice k.z 27 = rc.advice k.z 0)
    (ca : rd.advice k.xA 0 = ra.advice k.z 0) (cb : rd.advice k.xP 0 = rb.advice k.z 0)
    (cc : rd.advice k.z 0 = rc.advice k.z 0)
    (jza : rd.advice k.xA 1 = rh.advice k.z 1) (jzb : rd.advice k.xP 1 = rh.advice k.z 26)
    (j1 : rd.advice k.z 1 = r1.advice 9 0) (j2 : rd.advice k.lambda1 1 = r2.advice 9 0) :
    Merkle.HashLayer.Contract S Q l (rd.advice k.lambda1 0) (rd.advice k.lambda2 0)
      (rh.advice k.xA 52) := by
  have lc := gd.l_check
  have lfc := gd.left_check
  have rc := gd.right_check
  have bc := gd.b1_b2_check
  rw [ca, ← ja, hlc] at lc
  rw [cb, ← jb, j1] at lfc
  rw [j2, cc, ← jc] at rc
  rw [j1, j2] at bc
  exact Merkle.HashLayer.sound (a := rh.advice k.z 0) (b := rh.advice k.z 25)
    (c := rh.advice k.z 27) (z1_a := rd.advice k.xA 1) (z1_b := rd.advice k.xP 1)
    (b1 := r1.advice 9 0) (b2 := r2.advice 9 0) hl
    ⟨hh, rfl, jza ▸ rfl, jzb ▸ rfl, witness_short_check_contract h1,
      witness_short_check_contract h2, lc, lfc, rc, bc⟩

end Halo2.CI.MerkleChip
