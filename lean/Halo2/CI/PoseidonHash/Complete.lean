module

public import Halo2.CI.PoseidonHash.Hash
public import Halo2.Proofs.Assigning

/-!
# The `PoseidonHash` fixture is satisfiable

The converse of `Halo2/CI/PoseidonHash/Hash.lean`: for every message of two field
elements there are cells that satisfy the whole circuit, in which the "load message"
region holds the message and the "constrain output" region holds its Poseidon hash.

`Hash.complete` of `Halo2.Gadgets.Poseidon` gives the cells of one hash, by row.
`permuteRegion` and `addInputRegion` are the regions of the component
`poseidon.hash` with those cells in the columns of the chip, and `permuteRegion_shape`
and `hash_constraints` prove the shape and the constraints of the component from the
constraints of the gadget. The round constants of the shape are fields of those
constraints, so the fixed cells of the region are what the shape fixes.
`Circuit.complete` builds the cells of the circuit around the component.
-/

@[expose] public section

namespace Halo2.CI.PoseidonHash
open Halo2 Halo2.Gadgets Halo2.Gadgets.Poseidon
open Halo2.Gadgets.Pasta (Fp)

/-- The gate of the library over the state and `rc_a` cells of an offset and the state
cells of the next is the "full round" gate at that offset. -/
theorem gate_of_fullRound {r : Region Fp} {o : ℤ}
    (g : Pow5.FullRound (r.advice 0 o) (r.advice 1 o) (r.advice 2 o)
      (r.fixed 0 o) (r.fixed 1 o) (r.fixed 2 o)
      (r.advice 0 (o + 1)) (r.advice 1 (o + 1)) (r.advice 2 (o + 1))) :
    Gate.«full round» r o :=
  ⟨g.next0, g.next1, g.next2⟩

/-- The gate of the library over the state, `partial_sbox`, `rc_a`, and `rc_b` cells of
an offset and the state cells of the next is the "partial rounds" gate at that offset. -/
theorem gate_of_partialRounds {r : Region Fp} {o : ℤ}
    (g : Pow5.PartialRounds (r.advice 0 o) (r.advice 1 o) (r.advice 2 o) (r.advice 3 o)
      (r.fixed 0 o) (r.fixed 1 o) (r.fixed 2 o) (r.fixed 3 o) (r.fixed 4 o) (r.fixed 5 o)
      (r.advice 0 (o + 1)) (r.advice 1 (o + 1)) (r.advice 2 (o + 1))) :
    Gate.«partial rounds» r o :=
  ⟨g.sbox, g.next0, g.next1, g.next2⟩

/-- A "permute state" region: the columns `state` (advice 0 to 2), `partial_sbox`
(advice 3), `rc_a` (fixed 0 to 2), and `rc_b` (fixed 3 to 5), each by row. -/
def permuteRegion (state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp) :
    Region Fp :=
  Region.ofColumns
    [Column.rows state0, Column.rows state1, Column.rows state2, Column.rows partialSbox]
    [Column.rows rcA0, Column.rows rcA1, Column.rows rcA2,
      Column.rows rcB0, Column.rows rcB1, Column.rows rcB2]

/-- Rows that satisfy the constraints of the permutation make a region of the shape
"permute state": every gate of the shape is a row of the constraints, and every round
constant that the shape fixes is the one the constraints state. -/
theorem permuteRegion_shape
    {state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp}
    (h : Permute.Constraints state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) :
    Shape.«permute state»
      (permuteRegion state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) := by
  constructor
  for_fields k < 4, "round_" 0 " rc_0" => exact Pow5.rc_get0 (h.first_full_rc k (by decide))
  for_fields k < 4, "round_" 0 " rc_1" => exact Pow5.rc_get1 (h.first_full_rc k (by decide))
  for_fields k < 4, "round_" 0 " rc_2" => exact Pow5.rc_get2 (h.first_full_rc k (by decide))
  for_fields k < 28, "round_" 4 by 2 " rc_0" =>
    exact Pow5.rc_get0 (h.partial_rounds_rc_a k (by decide))
  for_fields k < 28, "round_" 4 by 2 " rc_1" =>
    exact Pow5.rc_get1 (h.partial_rounds_rc_a k (by decide))
  for_fields k < 28, "round_" 4 by 2 " rc_2" =>
    exact Pow5.rc_get2 (h.partial_rounds_rc_a k (by decide))
  for_fields k < 28, "round_" 5 by 2 " rc_0" =>
    exact Pow5.rc_get0 (h.partial_rounds_rc_b k (by decide))
  for_fields k < 28, "round_" 5 by 2 " rc_1" =>
    exact Pow5.rc_get1 (h.partial_rounds_rc_b k (by decide))
  for_fields k < 28, "round_" 5 by 2 " rc_2" =>
    exact Pow5.rc_get2 (h.partial_rounds_rc_b k (by decide))
  for_fields k < 4, "round_" 60 " rc_0" => exact Pow5.rc_get0 (h.last_full_rc k (by decide))
  for_fields k < 4, "round_" 60 " rc_1" => exact Pow5.rc_get1 (h.last_full_rc k (by decide))
  for_fields k < 4, "round_" 60 " rc_2" => exact Pow5.rc_get2 (h.last_full_rc k (by decide))
  for_fields k < 4, "full round @ " 0 "" =>
    exact gate_of_fullRound (h.first_full k (by decide))
  for_fields k < 28, "partial rounds @ " 4 "" =>
    exact gate_of_partialRounds (h.partial_rounds k (by decide))
  for_fields k < 4, "full round @ " 32 "" =>
    exact gate_of_fullRound (h.last_full k (by decide))

/-- An "add input" region: the state before in row 0, the two message words in row 1,
and the state after in row 2. The capacity word has no input. -/
def addInputRegion (s0 s1 s2 i0 i1 o0 o1 o2 : Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [s0, i0, o0], Column.cells [s1, i1, o1], Column.cells [s2, 0, o2]] []

/-- The cells of one call of the component `poseidon.hash`: the "add input" region,
whose state after is the first row of the "permute state" region. -/
def hashCells (message0 message1 initial0 initial1 initial2 : Fp)
    (state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp) :
    Component.«poseidon.hash».Cells Fp where
  «add input for domain ConstantLength<2>» :=
    addInputRegion initial0 initial1 initial2 message0 message1 (state0 0) (state1 0) (state2 0)
  «poseidon.pow5.permute» :=
    permuteRegion state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2

/-- Cells that satisfy the constraints of a hash make a component `poseidon.hash`. -/
theorem hash_constraints {message0 message1 initial0 initial1 initial2 : Fp}
    {state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2 : ℕ → Fp}
    (h : Hash.Constraints message0 message1 initial0 initial1 initial2
      state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) :
    Component.«poseidon.hash».Constraints
      (hashCells message0 message1 initial0 initial1 initial2
        state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2) where
  «add input for domain ConstantLength<2>» :=
    ⟨⟨h.pad_and_add.add0, h.pad_and_add.add1, h.pad_and_add.capacity⟩⟩
  «poseidon.pow5.permute» := permuteRegion_shape h.permute
  «poseidon.pow5.permute / load state_0» := rfl
  «poseidon.pow5.permute / load state_1» := rfl
  «poseidon.pow5.permute / load state_2» := rfl

/-- The fixture is satisfiable for every message: there are cells of the circuit that
satisfy it, load the two message words, and load their Poseidon hash as the output.
There is no exceptional input, and the circuit has no instance cells. -/
theorem Circuit.complete (message0 message1 : Fp) (instances : ℕ → ℕ → Fp) :
    ∃ c : Circuit.Cells Fp, Circuit c instances ∧
      Cell.«load message».«load message_0» c.«load message» = message0 ∧
      Cell.«load message».«load message_1» c.«load message» = message1 ∧
      Cell.«constrain output».«load output» c.«constrain output» =
        Poseidon.hash message0 message1 := by
  obtain ⟨initial0, initial1, initial2, state0, state1, state2, partialSbox,
      rcA0, rcA1, rcA2, rcB0, rcB1, rcB2, h, ho⟩ :=
    Hash.complete (message0 := message0) (message1 := message1) rfl
  refine ⟨
    { «load message» := Region.ofColumns [Column.cells [message0], Column.cells [message1]] []
      «init» := Region.ofColumns
        [Column.cells [initial0], Column.cells [initial1], Column.cells [initial2]] []
      «hash» := hashCells message0 message1 initial0 initial1 initial2
        state0 state1 state2 partialSbox rcA0 rcA1 rcA2 rcB0 rcB1 rcB2
      «constrain output» := Region.ofColumns [Column.cells [state0 36]] [] },
    { «load message» := ⟨⟩
      «init» := ⟨h.initial0_eq.trans Nat.cast_zero.symm, h.initial1_eq.trans Nat.cast_zero.symm,
        h.initial2_eq⟩
      «hash» := hash_constraints h
      «constrain output» := ⟨⟩
      «hash / add input for domain ConstantLength<2> / load state_0» := rfl
      «hash / add input for domain ConstantLength<2> / load state_1» := rfl
      «hash / add input for domain ConstantLength<2> / load state_2» := rfl
      «hash / add input for domain ConstantLength<2> / load input_0» := rfl
      «hash / add input for domain ConstantLength<2> / load input_1» := rfl
      «constrain output / load output» := rfl },
    rfl, rfl, ho⟩

end Halo2.CI.PoseidonHash
