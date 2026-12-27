module

public meta import Lean.Elab.Tactic

/-!
# Reading a transcription

A tactic for proofs about a transcription. A transcription imports only
`Halo2.Proofs.Prelude`, the definitions it is stated with; a module that proves
something from a transcription with `each_field` imports this one as well.

A transcription states a circuit as structures, and a proof reads a field of one
by its name. `each_field` reads a run of fields whose names differ in one number,
such as the gate of each row of a region, one in each goal of a proof by cases on
the row.

The module imports `Lean.Elab.Tactic`, which `each_field` is written with, and
nothing of Mathlib.
-/

public meta section

namespace Halo2

/-! ## A run of fields named by a number

A transcription states a shape as a structure with one field per gate at an offset,
`«<gate> @ <offset>»`, and one per cell that the region fixes, named after the cell.
A region of many rows therefore has runs of fields whose names differ in one number,
and a statement about every row of the run, `∀ i < n, P i`, is proved by cases on `i`
with the field of each case. `each_field` reads every field by its name, and finds
none: a name that the structure does not have is an error. -/

section EachField
open Lean Elab Tactic

/-- One run of fields for `each_field`: `f := h "<before>" lo "<after>"` is the field
`«<before><lo + k><after>»` of `h` in goal `k`, and `f := h "<before>" lo by s "<after>"`
is the field `«<before><lo + s * k><after>»`. -/
syntax fieldRun := ident " := " term:max str num (" by " num)? str

/-- `each_field f := h "<before>" lo "<after>", ... => tac` runs `tac` in every goal,
counted from zero in their order. In goal `k` it first adds the hypothesis
`f : h.«<before><lo + k><after>»` for each run listed, so that `tac` can use the fields
of that goal by the names given. A run written `lo by s` counts in steps of `s`: its
field in goal `k` is `«<before><lo + s * k><after>»`. After `interval_cases i` on a goal
`∀ i < n, P i`, goal `k` is the case `i = k`. -/
syntax (name := eachField) "each_field " sepBy1(fieldRun, ", ") " => " tacticSeq : tactic

@[tactic eachField] def evalEachField : Tactic := fun stx => do
  match stx with
  | `(tactic| each_field
      $[$fs:ident := $hs:term $befores:str $los:num $[by $steps:num]? $afters:str],* => $tac) =>
    let goals ← getGoals
    let mut remaining : Array MVarId := #[]
    let mut k := 0
    for goal in goals do
      setGoals [goal]
      for i in [0:fs.size] do
        let step := (steps[i]!.map (·.getNat)).getD 1
        let field := mkIdent <| Name.mkSimple
          s!"{befores[i]!.getString}{los[i]!.getNat + step * k}{afters[i]!.getString}"
        evalTactic (← `(tactic| have $(fs[i]!) := ($(hs[i]!)).$field:ident))
      evalTactic tac
      remaining := remaining ++ (← getGoals)
      k := k + 1
    setGoals remaining.toList
  | _ => throwUnsupportedSyntax

end EachField

end Halo2
