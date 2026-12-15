module

public meta import Lean.Elab.Tactic
public import Halo2.Proofs.Prelude

/-!
# Assigning a region

What a proof that a transcription is satisfiable builds a region with. A
transcription imports only `Halo2.Proofs.Prelude`; a module that constructs a
`Region` and proves a shape of it imports this one as well.

`Region.ofColumns` is a region given by its advice and its fixed columns, each a
function from an offset to a cell value. A column is given by its cells in order
(`Column.cells`), for a region of a few rows, by a function of the row
(`Column.rows`), for a region of many, or by a run of rows between two lists of cells
(`piecesColumn`). A cell of such a region at a literal column
and offset is its value by definition, so a field of a gadget's `Constraints` is a
field of a gate of the region by `exact`.

`for_fields` proves a run of fields of a shape whose names differ in one number,
one from each instance of a statement about every row.

The module imports `Lean.Elab.Tactic`, which `for_fields` is written with, and
nothing of Mathlib.
-/

@[expose] public section

namespace Halo2

/-! ## Columns and regions -/

/-- The column that holds `f i` at the offset `i`, for a region of many rows. An
offset below zero reads row zero. -/
def Column.rows {F : Type} (f : Nat → F) : Int → F := fun o => f o.toNat

/-- The column that holds the cells `cs` in order from offset zero, and `0`
everywhere else. -/
def Column.cells {F : Type} [Zero F] (cs : List F) : Int → F
  | .ofNat i => cs.getD i 0
  | .negSucc _ => 0

/-- The column of zeros: a column that the region assigns nothing in. -/
def Column.zero {F : Type} [Zero F] : Int → F := fun _ => 0

/-- The column that holds the cells `head` from offset zero, `mid 0, …, mid (n - 1)`
from offset `s`, and the cells `tail` from offset `s + n`, with zero after them: a
column of a region whose rows are a run between a few cells of other roles. The
offsets are numerals, so that a cell at a literal offset is its value by definition. -/
def piecesColumn {F : Type} [Zero F] (head : List F) (s n : Nat) (mid : Nat → F)
    (tail : List F) : Int → F :=
  Column.rows fun r =>
    if r < s then head.getD r 0
    else if r < s + n then mid (r - s)
    else tail.getD (r - (s + n)) 0

/-- The region with the advice columns `advice` and the fixed columns `fixed`, in
the order of their indices. A column past the end of a list is zero. -/
def Region.ofColumns {F : Type} [Zero F] (advice fixed : List (Int → F)) : Region F where
  advice c := advice.getD c Column.zero
  fixed c := fixed.getD c Column.zero

section
variable {F : Type}

/-- `Column.rows f` holds `f i` at offset `i`. -/
@[simp] theorem Column.rows_natCast (f : Nat → F) (i : Nat) : Column.rows f (i : Int) = f i := rfl

/-- `Column.rows f` holds `f i` at the literal offset `i`. -/
@[simp] theorem Column.rows_ofNat (f : Nat → F) (i : Nat) :
    Column.rows f (OfNat.ofNat i) = f i := rfl

variable [Zero F]

/-- `Column.cells cs` holds element `i` of `cs` at offset `i`, and zero past its end. -/
@[simp] theorem Column.cells_natCast (cs : List F) (i : Nat) :
    Column.cells cs (i : Int) = cs.getD i 0 := rfl

/-- `Column.cells cs` holds element `i` of `cs` at the literal offset `i`, and zero past
its end. -/
@[simp] theorem Column.cells_ofNat (cs : List F) (i : Nat) :
    Column.cells cs (OfNat.ofNat i) = cs.getD i 0 := rfl

/-- `Column.zero` holds zero at every offset. -/
@[simp] theorem Column.zero_apply (o : Int) : (Column.zero : Int → F) o = 0 := rfl

/-- Advice column `c` of `Region.ofColumns` is element `c` of `advice`, and zero past its
end. -/
@[simp] theorem Region.ofColumns_advice (advice fixed : List (Int → F)) (c : Nat) :
    (Region.ofColumns advice fixed).advice c = advice.getD c Column.zero := rfl

/-- Fixed column `c` of `Region.ofColumns` is element `c` of `fixed`, and zero past its
end. -/
@[simp] theorem Region.ofColumns_fixed (advice fixed : List (Int → F)) (c : Nat) :
    (Region.ofColumns advice fixed).fixed c = fixed.getD c Column.zero := rfl

end

end Halo2

end

public meta section

namespace Halo2

/-! ## A run of fields named by a number

A shape has one field per gate at an offset, `«<gate> @ <offset>»`, and a gadget's
`Constraints` states the same of every row at once. After `constructor`, each field
of the shape is a goal named after it. `for_fields` proves the goals of a run from
a term or tactic in which the index of the goal within the run is a numeral. -/

section ForFields
open Lean Elab Tactic

/-- `for_fields k < n, "<before>" lo "<after>" => tac` proves `n` goals. For each
`k` from `0` to `n - 1`, it runs `tac`, with the numeral `k` in the place of the
identifier `k`, in the goal named `«<before><lo + k><after>»`, which `tac` must
close. A run written `lo by s` counts in steps of `s`: its goal `k` is
`«<before><lo + s * k><after>»`. After `constructor` on a goal that is a shape, each
goal is named after its field. A name that no goal has is an error. -/
syntax (name := forFields)
  "for_fields " ident " < " num ", " str num (" by " num)? str " => " tacticSeq : tactic

@[tactic forFields] def evalForFields : Tactic := fun stx => do
  match stx with
  | `(tactic| for_fields $k:ident < $n:num, $before:str $lo:num $[by $step:num]? $after:str
      => $tac) =>
    let step := (step.map (·.getNat)).getD 1
    for i in [0:n.getNat] do
      let field := s!"{before.getString}{lo.getNat + step * i}{after.getString}"
      let goals ← getGoals
      let mut found : Option MVarId := none
      for goal in goals do
        if let .str _ s := ← goal.getTag then
          if s == field then
            found := some goal
            break
      let some goal := found
        | throwError "for_fields: no goal is named «{field}»"
      let tac' ← tac.raw.replaceM fun s =>
        pure <| if s.isIdent && s.getId == k.getId then some (Syntax.mkNumLit (toString i)) else none
      setGoals [goal]
      evalTactic tac'
      unless (← getGoals).isEmpty do
        throwError "for_fields: the tactic did not close the goal «{field}»"
      setGoals (goals.filter (· != goal))
  | _ => throwUnsupportedSyntax

end ForFields

end Halo2
