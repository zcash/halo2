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
- `Gates` is what the gates of the regions state of the cells that the instruction
  witnesses (`Cells`): the gates of the `hash_to_point` region
  (`Halo2.Gadgets.Sinsemilla.HashToPoint.Gates`), the constraints of the fixed-base
  multiplication (`Halo2.Gadgets.Ecc.MulFixed.FullWidth.Constraints`), and the gate
  of the complete addition (`Halo2.Gadgets.Ecc.Add.Constraints`), in the place of
  their contracts, with the equalities that join them. `Gates.constraints` derives
  `Constraints` from it, and `Gates.sound` the contract.
- `complete` says that there are cells that satisfy `Gates`, with the commitment in
  the output cells, for every message and scalar whose commitment is a point. That
  the commitment is not `⊥` is the one exceptional case. `sumCells_cell` gives one
  cell of a running sum, as `complete` gives the running sums.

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

/-! ## Completeness -/

/-- The cells that one `commit` witnesses, besides the window cells of the scalar and
the cells of the output point: the columns of the `hash_to_point` region and of the
rows of the fixed-base multiplication, as functions of the row, the slope and the
inverses of the complete addition of its last window, the cells of the blinding
point, the cells of the two operands of the final addition, and its slope and
inverses. -/
structure Cells where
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
  /-- The `x`-coordinate of the point of each window of the multiplication. -/
  mul_x : ℕ → Fp
  /-- The `y`-coordinate of the point of each window of the multiplication. -/
  mul_y : ℕ → Fp
  /-- The square root `u` of each window of the multiplication. -/
  mul_u : ℕ → Fp
  /-- The `x`-coordinate of the accumulator of the multiplication. -/
  mul_ax : ℕ → Fp
  /-- The `y`-coordinate of the accumulator of the multiplication. -/
  mul_ay : ℕ → Fp
  /-- The slope of the complete addition of the last window. -/
  mul_lam : Fp
  /-- The inverse `α` of the complete addition of the last window. -/
  mul_alpha : Fp
  /-- The inverse `β` of the complete addition of the last window. -/
  mul_beta : Fp
  /-- The inverse `γ` of the complete addition of the last window. -/
  mul_gamma : Fp
  /-- The inverse `δ` of the complete addition of the last window. -/
  mul_delta : Fp
  /-- The cells of the blinding point, the output of the multiplication. -/
  blind : Fp × Fp
  /-- The cells of the first operand of the final addition. -/
  add_p : Fp × Fp
  /-- The cells of the second operand of the final addition. -/
  add_q : Fp × Fp
  /-- The slope of the final addition. -/
  lam : Fp
  /-- The inverse `α` of the final addition. -/
  alpha : Fp
  /-- The inverse `β` of the final addition. -/
  beta : Fp
  /-- The inverse `γ` of the final addition. -/
  gamma : Fp
  /-- The inverse `δ` of the final addition. -/
  delta : Fp

/-- What the gates of the regions of one `commit` state of its cells `w`, with
`(xQ, yQ)` the coordinates of `Q` and `coeff` and `zt` the fixed cells of the window
table of `R`. Where `Constraints` takes the three instructions by their contracts,
this has the gates of the hash (`HashToPoint.Gates`, whose output is on the row
after the last word), the constraints of the full-width fixed-base multiplication
with the window cells `k`, and the gate of the complete addition, whose operands are
copies of the output of the hash and of the blinding point. The message pieces are
the cells that the running sums start at. `Gates.constraints` derives `Constraints`
from it. -/
structure Gates (T : List (Fp × Fp × Fp)) (coeff : ℕ → ℕ → Fp) (zt : ℕ → Fp) (xQ yQ : Fp)
    (pieces : List (Fp × ℕ)) (k : ℕ → Fp) (out : Fp × Fp) (w : Cells) : Prop where
  /-- The gates of the `hash_to_point` region. -/
  hash : HashToPoint.Gates T (pieces.map Prod.snd) xQ yQ w.xa w.xp w.lambda1 w.lambda2 w.z w.q
  /-- The running sum of each piece starts at the piece. -/
  pieces_copy : Columns.piecesOf w.z 0 (pieces.map Prod.snd) = pieces
  /-- The regions of the full-width fixed-base multiplication `[r] R`. -/
  blind : MulFixed.FullWidth.Constraints coeff zt k w.mul_x w.mul_y w.mul_u w.mul_ax w.mul_ay
    w.mul_lam w.mul_alpha w.mul_beta w.mul_gamma w.mul_delta w.blind
  /-- The first operand of the final addition is the output of the hash. -/
  add_p_copy : w.add_p = (w.xa (numWords pieces), w.lambda1 (numWords pieces))
  /-- The second operand of the final addition is the blinding point. -/
  add_q_copy : w.add_q = w.blind
  /-- The gate of the final addition. -/
  add : Add.Constraints w.add_p w.add_q out w.lam w.alpha w.beta w.gamma w.delta

/-- Cells that satisfy `Gates` satisfy `Constraints`, when the lookup table holds
the generators `S`, `Q` is not the identity, the fixed cells hold the window table
of `R`, which has the group's order, and each piece has at least one word: the
running sums are the cells of the column `z` on the rows of each piece, the output of
the hash is on the row after the last word, and the blinding point is the output of
the multiplication. -/
theorem Gates.constraints {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q R : Point}
    {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {pieces : List (Fp × ℕ)} {k : ℕ → Fp} {out : Fp × Fp}
    {w : Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (W : MulFixed.WindowTable 84 R coeff zt) (order : Pasta.q • R = 0)
    (hpos : ∀ p ∈ pieces, 0 < p.2) (hne : pieces ≠ [])
    (g : Gates T coeff zt (coords Q).1 (coords Q).2 pieces k out w) :
    Constraints S Q R pieces k (sumCells w.z 0 pieces) out
      (w.xa (numWords pieces), w.lambda1 (numWords pieces)) w.blind where
  hash_contract := by
    have hpos' : ∀ n ∈ pieces.map Prod.snd, 0 < n := by
      intro n hn
      obtain ⟨p, hp, rfl⟩ := List.mem_map.1 hn
      exact hpos p hp
    have h := HashToPoint.sound tbl hQ0
      (g.hash.constraints hpos' (by simpa using hne) (Q := Q) rfl)
    rw [g.pieces_copy] at h
    exact h
  blind_contract := MulFixed.FullWidth.sound W order g.blind
  add_contract := by
    have h := Add.sound g.add
    rw [g.add_p_copy, g.add_q_copy] at h
    exact h

/-- `sound` from the gates: cells that satisfy `Gates` establish the contract, under
the hypotheses of `Gates.constraints`. -/
theorem Gates.sound {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q R : Point}
    {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {pieces : List (Fp × ℕ)} {k : ℕ → Fp} {out : Fp × Fp}
    {w : Cells} (tbl : GeneratorTable S T) (hQ0 : Q ≠ 0)
    (W : MulFixed.WindowTable 84 R coeff zt) (order : Pasta.q • R = 0)
    (hpos : ∀ p ∈ pieces, 0 < p.2) (hne : pieces ≠ [])
    (g : Gates T coeff zt (coords Q).1 (coords Q).2 pieces k out w) :
    Contract S Q R pieces k (sumCells w.z 0 pieces) out :=
  Commit.sound (g.constraints tbl hQ0 W order hpos hne)

/-- For every message and scalar whose commitment is a point there are cells of the
regions of a `commit` that satisfy their gates, with that point in the output cells.
The pieces hold integers `Ns` of their numbers of words and the window cells `k` the
digits in radix 8 of a number `n` below `2^255`, as in `Contract`, each piece has at
least one word, the lookup table holds every generator, and the fixed cells hold the
window table of `R`, which has the group's order.

That `SinsemillaCommit_n` of the message is a point is the one exceptional case: it
is `⊥` exactly where the hash of the message is, and the fixed-base multiplication
and the final addition, which is complete, have none. The cells are those that
`HashToPoint.complete`, `MulFixed.FullWidth.complete`, and `Add.complete` give, and
besides the gates the conclusion says that the cells of the running sums are the
`runningSums` of the integers. -/
theorem complete {S : ℕ → Point} {T : List (Fp × Fp × Fp)} {Q R : Point}
    {coeff : ℕ → ℕ → Fp} {zt : ℕ → Fp} {pieces : List (Fp × ℕ)} {Ns : List ℕ} {k : ℕ → Fp}
    {n : ℕ} (tbl : FullGeneratorTable S T) (W : MulFixed.WindowTable 84 R coeff zt)
    (order : Pasta.q • R = 0)
    (hNs : List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      Ns pieces)
    (hpos : ∀ p ∈ pieces, 0 < p.2) (hne : pieces ≠ [])
    (hn : n < 2 ^ 255) (hk : ∀ w < 85, k w = ((n / 8 ^ w % 8 : ℕ) : Fp))
    {C : Point} (hC : commit S Q R n (message Ns pieces) = some C) :
    ∃ w : Cells, Gates T coeff zt (coords Q).1 (coords Q).2 pieces k (coords C) w ∧
      sumCells w.z 0 pieces = runningSums Ns pieces := by
  obtain ⟨P, hP, rfl⟩ := Option.map_eq_some_iff.1 hC
  obtain ⟨xa, xp, l1, l2, z, qs, g, hpieces, hsums, hout⟩ :=
    HashToPoint.complete tbl hNs hpos hne hP
  obtain ⟨x, y, u, ax, ay, lam, alpha, beta, gamma, delta, hmul⟩ :=
    MulFixed.FullWidth.complete W order ⟨n, hn, hk, rfl⟩
  obtain ⟨lam', alpha', beta', gamma', delta', hadd⟩ := Add.complete P (n • R)
  exact ⟨⟨xa, xp, l1, l2, z, qs, x, y, u, ax, ay, lam, alpha, beta, gamma, delta,
    coords (n • R), coords P, coords (n • R), lam', alpha', beta', gamma', delta'⟩,
    ⟨g, hpieces, hmul, hout.symm, rfl, hadd⟩, hsums⟩

/-- A cell of the running sum of a piece, as `complete` gives the running sums: on the
rows from `s` on, the cell `z_i` of a piece that holds `N` is `N` without its `i`
lowest words. -/
theorem sumCells_cell {z : ℕ → Fp} {s n N : ℕ}
    (h : (List.range' s n).map z = (List.range n).map fun i => ((N / 2 ^ (10 * i) : ℕ) : Fp))
    {i : ℕ} (hi : i < n) : z (s + i) = ((N / 2 ^ (10 * i) : ℕ) : Fp) := by
  have e := congrArg (fun l : List Fp => l[i]?) h
  simp only [List.getElem?_map, List.getElem?_range' hi, List.getElem?_range hi,
    Option.map_some, Nat.one_mul] at e
  exact Option.some.inj e

/-! ## Corollaries of the contract -/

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
