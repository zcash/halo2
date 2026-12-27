module

public import Halo2.CI.SinsemillaChip.HashToPoint
public import Halo2.Gadgets.Sinsemilla.Commit

/-!
# Check of `commit` against the `SinsemillaChip` fixture

The fixture transcribes `MySinsemillaCircuit` (`halo2_gadgets/src/sinsemilla.rs`).
Its call of `CommitDomain::commit` on the second chip is the namespace `commit` of
the circuit, of the component `sinsemilla.commit`: the full-width fixed-base
multiplication `[r] R` (the component `ecc.mul_fixed.full_width`, of two regions),
the `hash_to_point` of the message (the region `M`, of the shape `hash_to_point #1`),
and their complete addition (the region `M + [r] R`, of the shape
`complete point addition`).

`commit_contract` proves the instruction's contract once, over the component: from
the shapes of the hash and of the addition and the equalities that join them and the
multiplication, all of which the component states. `commit_circuit` proves it from
the circuit, over the message pieces that the circuit witnesses.

The contract of the fixed-base multiplication,
`Halo2.Gadgets.Ecc.MulFixed.FullWidth.Contract`, is a hypothesis of both theorems,
stated over the window cells of the first region of `[r] R` and the output cells of
its second: this directory does not derive it from the shapes of those regions,
whose window table is that of the test's base `R`. The other hypotheses are the
closed statements about constants of `HashToPoint.lean`.
-/

@[expose] public section

namespace Halo2.CI.SinsemillaChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-- A region of `add` holds the sum of its operands. -/
theorem add_contract {r : Region Fp} (h : Shape.«complete point addition» r) :
    Add.Contract
      (Cell.«complete point addition».«x_p» r, Cell.«complete point addition».«y_p» r)
      (Cell.«complete point addition».«x_q» r, Cell.«complete point addition».«y_q» r)
      (Cell.«complete point addition».«x_r» r, Cell.«complete point addition».«y_r» r) :=
  have g := h.«complete addition @ 0»
  Add.sound (lam := Cell.«complete point addition».«λ» r)
    (alpha := Cell.«complete point addition».«α» r)
    (beta := Cell.«complete point addition».«β» r)
    (gamma := Cell.«complete point addition».«γ» r)
    (delta := Cell.«complete point addition».«δ» r)
    ⟨g.«1», g.«2», g.«3a», g.«3b», g.«3c», g.«3d», g.«4a», g.«4b», g.«5a», g.«5b», g.«6a»,
      g.«6b»⟩

/-- One call of `commit`, the component `sinsemilla.commit` with cells `n`: the hash
of the message (`M`) and the addition (`M + [r] R`) by their shapes, and the
fixed-base multiplication `[r] R` by its contract over the window cells `k` and the
cells of its output. The component states the equalities that copy the hash and the
blinding point into the addition. The running sums are those of the hash, the cells
of advice column 7 of `M`. -/
theorem commit_contract {n : Component.«sinsemilla.commit».Cells Fp} {k : ℕ → Fp}
    (hn : Component.«sinsemilla.commit».Constraints n)
    {S : ℕ → Point} {Q R : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q)
    (hmul : MulFixed.FullWidth.Contract R k
      (Cell.«Full-width fixed-base mul (last window, complete addition)».«x_r»
          n.«[r] R».«Full-width fixed-base mul (last window, complete addition)»,
        Cell.«Full-width fixed-base mul (last window, complete addition)».«y_r»
          n.«[r] R».«Full-width fixed-base mul (last window, complete addition)»)) :
    Commit.Contract S Q R
      [(Cell.«hash_to_point #1».«z_0 (copy of message piece)» n.«M», 25),
       (Cell.«hash_to_point #1».«z_0 (copy of message piece) #1» n.«M», 25)]
      k
      [(List.range' 0 25).map fun i : ℕ => n.«M».advice 7 (i : ℤ),
       (List.range' 25 25).map fun i : ℕ => n.«M».advice 7 (i : ℤ)]
      (Cell.«complete point addition».«x_r» n.«M + [r] R»,
        Cell.«complete point addition».«y_r» n.«M + [r] R») := by
  have add := add_contract hn.«M + [r] R»
  rw [hn.«M + [r] R / x_p», hn.«M + [r] R / y_p», hn.«M + [r] R / x_q», hn.«M + [r] R / y_q»]
    at add
  exact Commit.sound ⟨hash_to_point_contract' hn.«M» tbl hQ, hmul, add⟩

/-- In the circuit, the namespace `commit` commits to the message pieces that the
regions of `witness message` witness, with the scalar that the window cells of the
first region of `[r] R` hold, given the contract of that fixed-base multiplication.
The running sums are the cells of advice column 7 of the region `M`. -/
theorem commit_circuit {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances)
    {S : ℕ → Point} {Q R : Point} (tbl : HashToPoint.GeneratorTable S table) (hQ : IsQ Q)
    (hmul : MulFixed.FullWidth.Contract R
      (fun w =>
        c.«commit».«[r] R».«Full-width fixed-base mul (incomplete addition)».advice 4 (w : ℤ))
      (Cell.«Full-width fixed-base mul (last window, complete addition)».«x_r»
          c.«commit».«[r] R».«Full-width fixed-base mul (last window, complete addition)»,
        Cell.«Full-width fixed-base mul (last window, complete addition)».«y_r»
          c.«commit».«[r] R».«Full-width fixed-base mul (last window, complete addition)»)) :
    Commit.Contract S Q R
      [(Cell.«witness message piece #1».«witness message piece»
          c.«witness message».«message piece 0», 25),
       (Cell.«witness message piece #1».«witness message piece»
          c.«witness message».«message piece 1», 25)]
      (fun w =>
        c.«commit».«[r] R».«Full-width fixed-base mul (incomplete addition)».advice 4 (w : ℤ))
      [(List.range' 0 25).map fun i : ℕ => c.«commit».«M».advice 7 (i : ℤ),
       (List.range' 25 25).map fun i : ℕ => c.«commit».«M».advice 7 (i : ℤ)]
      (Cell.«complete point addition».«x_r» c.«commit».«M + [r] R»,
        Cell.«complete point addition».«y_r» c.«commit».«M + [r] R») := by
  have n := commit_contract h.«commit» tbl hQ hmul
  rw [h.«commit / M / z_0 (copy of message piece)»,
    h.«commit / M / z_0 (copy of message piece) #1»] at n
  exact n

end Halo2.CI.SinsemillaChip
