module

public import Halo2.Proofs.Binary.Arx
public meta import Lean.Elab.Tactic

/-!
# A tactic for the identities of bits

`bool_atoms` proves an equation of Booleans that holds for every value of the terms that
are not built with `^^`, `&&`, `||`, `!`, `Bool.atLeastTwo`, `Bool.majority`, `true`, or
`false`: it replaces each such term by a variable and decides the equation.

`binary_bits [facts]` proves an equation between bits of the words of a binary
transcription: it rewrites with the facts and with what each bit of a word is, and then
calls `bool_atoms`. `binary_word [facts]` proves an equation between two words bit by
bit.
-/

public section

namespace Halo2.Binary
open Lean Elab Tactic Meta

/-- The terms of `e` that the Boolean operations are applied to. -/
meta partial def boolAtoms (e : Expr) (acc : Array Expr) : Array Expr :=
  let e := e.consumeMData
  if e.isAppOfArity ``Eq 3 then
    boolAtoms e.appArg! (boolAtoms e.appFn!.appArg! acc)
  else if e.isAppOfArity ``Bool.xor 2 || e.isAppOfArity ``and 2 || e.isAppOfArity ``or 2 then
    boolAtoms e.appArg! (boolAtoms e.appFn!.appArg! acc)
  else if e.isAppOfArity ``not 1 then
    boolAtoms e.appArg! acc
  else if e.isAppOfArity ``Bool.atLeastTwo 3 || e.isAppOfArity ``Bool.majority 3 then
    boolAtoms e.appArg! (boolAtoms e.appFn!.appArg! (boolAtoms e.appFn!.appFn!.appArg! acc))
  else if e.isConstOf ``Bool.true || e.isConstOf ``Bool.false then
    acc
  else if acc.contains e then acc else acc.push e

/-- Proves an equation of Booleans that holds for every value of the terms that the
Boolean operations are applied to. -/
elab "bool_atoms" : tactic => do
  let goal ← getMainGoal
  let atoms := boolAtoms (← instantiateMVars (← goal.getType)) #[]
  let (vars, goal) ← goal.generalize (atoms.map fun e => { expr := e })
  let (_, goal) ← goal.revert vars
  replaceMainGoal [goal]
  evalTactic (← `(tactic| ((try simp only [Bool.majority]); decide)))

/-- Proves an equation of Booleans between bits of the words of a binary transcription.
It rewrites with the given facts — the definitions of the words, what a constraint
states of a slot or of a derived form, a relation among the bits of the inputs — and
with what bit `i` of each word is, for the numbers `i` that the goal names, and then
proves what is left by `bool_atoms`. -/
syntax (name := binaryBits) "binary_bits" (" [" Lean.Parser.Tactic.simpLemma,* "]")? : tactic

/-- What bit `i` of each word of a binary transcription is, for a number `i`. -/
macro "binary_bits_simp" " [" facts:Lean.Parser.Tactic.simpLemma,* "]" : tactic => `(tactic|
  simp only [$facts,*, BitVec.getLsbD_majority, Witness.getLsbD_slots,
    Witness.getLsbD_deriveds, BitVec.getLsbD_extractLsb', BitVec.getLsbD_xor, getLsbD_join,
    BitVec.getLsbD_ofBoolListLE, BitVec.getLsbD_rotateRight, List.getD_cons_succ,
    List.getD_cons_zero, BitVec.reduceGetLsb, Nat.reduceAdd, Nat.reduceLT, Nat.reduceSub,
    Nat.reduceMod, decide_true, decide_false, Bool.true_and, Bool.false_and, Bool.and_true,
    reduceIte])

macro_rules
  | `(tactic| binary_bits) => `(tactic| binary_bits [reduceIte])
  | `(tactic| binary_bits [$facts,*]) => `(tactic|
    ((try binary_bits_simp [$facts,*]) <;> bool_atoms))

/-- Proves an equation between two words of a binary transcription whose width is a number:
`binary_bits` with the given facts, for each bit in turn. -/
syntax (name := binaryWord) "binary_word" (" [" Lean.Parser.Tactic.simpLemma,* "]")? : tactic

macro_rules
  | `(tactic| binary_word) => `(tactic| binary_word [reduceIte])
  | `(tactic| binary_word [$facts,*]) => `(tactic|
    (apply BitVec.eq_of_getLsbD_eq; intro i hi; interval_cases i <;> binary_bits [$facts,*]))

end Halo2.Binary
