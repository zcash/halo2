module

public import Halo2.CI.MerkleChip.Transcription
public import Halo2.Gadgets.Sinsemilla.HashToPoint

/-!
# The constants of `hash_to_point` in the `MerkleChip` fixture

The fixture transcribes the Merkle path test circuit of
`halo2_gadgets/src/sinsemilla/merkle.rs`, which has two Sinsemilla chips over
disjoint columns. Each level of the path calls `SinsemillaChip::hash_to_point`
(`halo2_gadgets/src/sinsemilla/chip/hash_to_point.rs`) on a message of three
pieces, of 25, 2, and 25 words, which produced the regions of shape `hash_to_point`
(first chip) and `hash_to_point #1` (second chip).

What a region of either shape establishes is proved in `HashToPointRows.lean`, which
`scripts/ci/sinsemilla_gen.py` generates, by `Columns.constraints` and
`Columns.contract` of `Halo2.Gadgets.Sinsemilla.HashToPoint`. This module names the
constants that the hypotheses of the checks of this fixture are stated with:
`GeneratorTable S table` says that the fixture's lookup table holds the generators
`S(j)`, and `IsQ Q` says that the coordinates that the `hash_to_point` shapes fix are
those of `Q`. Both are closed statements about constants.
-/

@[expose] public section

namespace Halo2.CI.MerkleChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- The lookup table of the fixture, over the base field. -/
abbrev table : List (Fp × Fp × Fp) := Table.«generator_table»

/-- The `x`-coordinate that the `hash_to_point` shapes of the fixture fix. -/
abbrev xQ : ℕ := 16881378657874843773681581417214080072526588577393185124335110949068672401040

/-- The `y`-coordinate that the `hash_to_point` shapes of the fixture fix. -/
abbrev yQ : ℕ := 28133183902167313796350353487269718050617152766571597387899637960749256839611

/-- `Q` is the point whose coordinates the `hash_to_point` shapes of the fixture
fix: `Q` of the test's Merkle hash domain. -/
abbrev IsQ (Q : Point) : Prop := coords Q = ((xQ : Fp), (yQ : Fp))

end Halo2.CI.MerkleChip
