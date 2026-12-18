module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Sinsemilla.Spec

/-!
# Sinsemilla `hash_to_point`: the definitions of its statements

The definitions that `Contract`, `Constraints`, and `sound` of
`Halo2.Gadgets.Sinsemilla.HashToPoint` are stated with: the hypothesis on the lookup
table (`GeneratorTable`, and `FullGeneratorTable` for `complete`), what one row of
the chip constrains (`Row`), the message and the running sums of pieces that hold
given integers (`numWords`, `message`, `runningSums`), the layout of the pieces on
the rows (`Pieces`, `sumCells`), and the hash as an accumulation over words
(`hashWords`), with the expression `yA` of the chip for the accumulator's
`y`-coordinate. This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-! ## The generator table -/

/-- A lookup table holds the Sinsemilla generators `S`: every row is
`(j, x, y)` for a 10-bit `j`, with `(x, y)` the coordinates of `S(j)`, which is not
the identity. -/
structure GeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp)) : Prop where
  row : ∀ t ∈ T, ∃ j : ℕ, j < 2 ^ 10 ∧ t = ((j : Fp), coords (S j)) ∧ S j ≠ 0

/-- A lookup table holds every Sinsemilla generator `S`: for each 10-bit `j`, the
row `(j, x, y)` with `(x, y)` the coordinates of `S(j)`. It is what a lookup needs
of the table to accept every word, where `GeneratorTable` is what it needs to
accept nothing else. -/
def FullGeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp)) : Prop :=
  ∀ j : ℕ, j < 2 ^ 10 → ((j : Fp), coords (S j)) ∈ T

/-! ## One row -/

/-- What one row of the Sinsemilla chip constrains: the word `m`, the accumulator
`(xa, ya)`, the looked-up generator's `xp`, the slopes `l1` and `l2`, and the next
accumulator `(xa', ya')`. The chip does not hold `ya` in a cell: it is half of the
expression `Y_A`, which is what the field `ya` says. -/
structure Row (T : List (Fp × Fp × Fp)) (m xa ya xp l1 l2 xa' ya' : Fp) : Prop where
  lookup : (m, xp, ya - l1 * (xa - xp)) ∈ T
  ya_eq : 2 * ya = (l1 + l2) * (xa - (l1 * l1 - xa - xp))
  secant : l2 * l2 = xa' + (l1 * l1 - xa - xp) + xa
  y_eq : l2 * (xa - xa') = ya + ya'

/-! ## The message and its running sums -/

/-- The number of words of a message, whose pieces are given as pairs of the cell's
value and the piece's number of words. -/
def numWords (pieces : List (Fp × ℕ)) : ℕ := (pieces.map Prod.snd).sum

/-- The bit string of a message whose pieces hold the integers `Ns`. -/
def message (Ns : List ℕ) (pieces : List (Fp × ℕ)) : List Bool :=
  (List.zipWith (fun N p => i2lebsp (10 * p.2) N) Ns pieces).flatten

/-- The running sums of a message whose pieces hold the integers `Ns`, one for each
piece: that of a piece of `n` words holding `N` is the `n` values `⌊N / 2^(10 i)⌋`
for `i < n`, which are `N` without its `i` lowest words. The first is `N` itself. -/
def runningSums (Ns : List ℕ) (pieces : List (Fp × ℕ)) : List (List Fp) :=
  List.zipWith (fun N p => (List.range p.2).map fun i => ((N / 2 ^ (10 * i) : ℕ) : Fp))
    Ns pieces

/-! ## The pieces on the rows -/

/-- The message pieces as the rows from `s` on lay them out, with running sum `z`
and looked-up word `m`: a piece of `n` words is the cell `z s`, the word of each of
its rows but the last is `z_i - 2^10 z_{i+1}`, and the word of its last row is `z`
itself. -/
def Pieces (z m : ℕ → Fp) : ℕ → List (Fp × ℕ) → Prop
  | _, [] => True
  | s, (p, n) :: ps =>
    0 < n ∧ p = z s ∧ (∀ i, s ≤ i → i + 1 < s + n → m i = z i - z (i + 1) * 1024) ∧
      m (s + n - 1) = z (s + n - 1) ∧ Pieces z m (s + n) ps

/-- The cells of the running sums of the message pieces that the rows from `s` on
lay out, with running sum `z`: those of a piece of `n` words are the cells of `z`
on the `n` rows of the piece. -/
def sumCells (z : ℕ → Fp) : ℕ → List (Fp × ℕ) → List (List Fp)
  | _, [] => []
  | s, (_, n) :: ps => (List.range' s n).map z :: sumCells z (s + n) ps

/-! ## The hash over words -/

/-- The expression `Y_A` of the chip, twice the `y`-coordinate of the accumulator. -/
def yA (xa xp l1 l2 : Fp) : Fp := (l1 + l2) * (xa - (l1 * l1 - xa - xp))

/-- The accumulation of `SinsemillaHashToPoint` over 10-bit words. -/
def hashWords (S : ℕ → Point) (Q : Point) (ws : List ℕ) : Option Point :=
  ws.foldl
    (fun acc m => incompleteAdd (incompleteAdd acc (some (S m))) acc)
    (some Q)

end Halo2.Gadgets.Sinsemilla.HashToPoint
