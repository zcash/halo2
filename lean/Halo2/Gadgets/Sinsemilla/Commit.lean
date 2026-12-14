module

public import Halo2.Gadgets.Sinsemilla.HashToPoint
public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.MulFixed.FullWidth

/-!
# Sinsemilla: `commit`

What `CommitDomain::commit` of `halo2_gadgets` (`src/sinsemilla.rs`) establishes. It
calls three instructions: `hash_to_point` of the message, the full-width fixed-base
multiplication `[r] R` of the ECC gadget (`FixedPoint::mul`), and the complete
addition of the two (`Point::add`). Its roles are the message pieces, the window
cells that hold the scalar `r`, the running sums of the message pieces, which are
those that `hash_to_point` returns, and the two cells of the output point.

- `Contract` says that the windows are the digits in radix 8 of a number `n` below
  `2^255`, that the pieces are integers of the stated numbers of words, that the
  cell `z_i` of each running sum holds its piece's integer without its `i` lowest
  words, and that the output cells hold `SinsemillaCommit_n` of the bits of those
  integers whenever that commitment is a point. Nothing is established of the
  output when it is `⊥`, and nothing makes `n` less than the group order.
- `Constraints` is the three instructions by their contracts, over the cells of the
  hash and of the blinding point that join them:
  `Halo2.Gadgets.Sinsemilla.HashToPoint.Contract`,
  `Halo2.Gadgets.Ecc.MulFixed.FullWidth.Contract`, and `Halo2.Gadgets.Ecc.Add.Contract`.
- `sound` derives the contract.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Commit
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-- What `commit` provides, for the generators `S`, `Q`, and `R` that the circuit
fixes. The window cells `k` are the 85 digits in radix 8 of a number `n` below
`2^255`. Each piece of `m` words is an integer less than `2^(10 m)`. The running
sums `zs` that the instruction returns, one list of `m` cells for each piece, are
the `runningSums` of those integers: the cell `z_i` of a piece holds the piece's
integer without its `i` lowest words. If `SinsemillaCommit_n` of the bits of those
integers is a point, the output cells hold it. Nothing is established of the output
when it is `⊥`. -/
def Contract (S : ℕ → Point) (Q R : Point) (pieces : List (Fp × ℕ)) (k : ℕ → Fp)
    (zs : List (List Fp)) (out : Fp × Fp) : Prop :=
  ∃ n : ℕ, n < 2 ^ 255 ∧ (∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) ∧
    ∃ Ns : List ℕ,
      List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
        Ns pieces ∧
      zs = runningSums Ns pieces ∧
      ∀ C : Point, commit S Q R n (message Ns pieces) = some C → out = coords C

/-- What the regions of `commit` constrain, by the contracts of the instructions it
calls: `hash` holds the hash of the message, whose running sums are `zs`, `blind`
holds the multiple of `R` by the scalar of the windows `k`, and `out` is their
complete addition. -/
structure Constraints (S : ℕ → Point) (Q R : Point) (pieces : List (Fp × ℕ)) (k : ℕ → Fp)
    (zs : List (List Fp)) (out hash blind : Fp × Fp) : Prop where
  hash_contract : HashToPoint.Contract S Q pieces zs hash
  blind_contract : MulFixed.FullWidth.Contract R k blind
  add_contract : Add.Contract hash blind out

/-- The regions of `commit` establish its contract. -/
theorem sound {S : ℕ → Point} {Q R : Point} {pieces : List (Fp × ℕ)} {k : ℕ → Fp}
    {zs : List (List Fp)} {out hash blind : Fp × Fp}
    (c : Constraints S Q R pieces k zs out hash blind) :
    Contract S Q R pieces k zs out := by
  obtain ⟨Ns, hNs, hzs, h⟩ := c.hash_contract
  obtain ⟨n, hn, hk, hb⟩ := c.blind_contract
  refine ⟨n, hn, hk, Ns, hNs, hzs, fun C hC => ?_⟩
  rw [commit] at hC
  cases hP : hashToPoint S Q (message Ns pieces) with
  | none => rw [hP] at hC; cases hC
  | some P =>
    rw [hP] at hC
    obtain rfl := Option.some.inj hC
    exact c.add_contract P (n • R) (h P hP).1 hb

/-- The contract for pieces of at most 25 words each, the most that the Rust API
lets a piece have: the value of each piece is less than `2^(10 m)`, the cell `z_i`
of its running sum holds that value without its `i` lowest words, and the output
is the commitment to the bits of those values, when that is a point. -/
theorem Contract.canonical {S : ℕ → Point} {Q R : Point} {pieces : List (Fp × ℕ)}
    {k : ℕ → Fp} {zs : List (List Fp)} {out : Fp × Fp} (h : Contract S Q R pieces k zs out)
    (hm : ∀ p ∈ pieces, p.2 ≤ 25) :
    ∃ n : ℕ, n < 2 ^ 255 ∧ (∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) ∧
      (∀ p ∈ pieces, p.1.val < 2 ^ (10 * p.2)) ∧
      zs = (pieces.map fun p =>
        (List.range p.2).map fun i => ((p.1.val / 2 ^ (10 * i) : ℕ) : Fp)) ∧
      ∀ C : Point,
        commit S Q R n (pieces.flatMap fun p => i2lebsp (10 * p.2) p.1.val) = some C →
          out = coords C := by
  obtain ⟨n, hn, hk, Ns, hNs, hzs, hc⟩ := h
  obtain ⟨rfl, hlt⟩ := forall₂_val pieces Ns hNs hm
  rw [message_val] at hc
  rw [runningSums_val] at hzs
  exact ⟨n, hn, hk, hlt, hzs, hc⟩

/-- A cell of the running sum of a message piece, as `Contract.canonical` gives the
running sums: the cell `z_i` of a piece that holds `N` is `N` without its `i` lowest
words. -/
theorem runningSum_cell {N n i : ℕ} {z : Fp} (hi : i < n)
    (h : ((List.range n).map fun i => ((N / 2 ^ (10 * i) : ℕ) : Fp))[i]? = some z) :
    z = ((N / 2 ^ (10 * i) : ℕ) : Fp) := by
  rw [List.getElem?_map, List.getElem?_range hi] at h
  exact (Option.some.inj h).symm

/-- The output of `Contract.canonical` for a scalar whose windows the window cells
are known to hold: the number that it gives is that scalar. -/
theorem commit_of_windows {S : ℕ → Point} {Q R : Point} {M : List Bool}
    {k : ℕ → Fp} {out : Fp × Fp}
    (h : ∃ n : ℕ, n < 2 ^ 255 ∧ (∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) ∧
      ∀ C : Point, commit S Q R n M = some C → out = coords C)
    {n : ℕ} (hn : n < 2 ^ 255) (hk : ∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp)) :
    ∀ C : Point, commit S Q R n M = some C → out = coords C := by
  obtain ⟨n', hn', hk', hc⟩ := h
  have h8 : (2 : ℕ) ^ 255 = 8 ^ 85 := by norm_num
  rw [h8] at hn hn'
  rw [← MulFixed.scalar_unique hn' hn fun w hw => (hk' w hw).symm.trans (hk w hw)]
  exact hc

/-- `SinsemillaCommit` depends on its message only through the words that it is
split into. -/
theorem commit_congr_chunks {S : ℕ → Point} {Q R : Point} {n : ℕ} {M M' : List Bool}
    (h : chunks M = chunks M') : commit S Q R n M = commit S Q R n M' := by
  unfold commit
  rw [hashToPoint_eq, hashToPoint_eq, h]

end Halo2.Gadgets.Sinsemilla.Commit
