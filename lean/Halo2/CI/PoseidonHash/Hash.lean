module

public import Halo2.CI.PoseidonHash.Permute

/-!
# The `PoseidonHash` fixture computes the Poseidon hash of its message

The check of `Halo2.Gadgets.Poseidon.Hash` against the fixture, which transcribes
`MyHashCircuit<OrchardNullifier, 3, 2, 2>` of `halo2_gadgets/src/poseidon/pow5.rs`.
`MyHashCircuit::synthesize` loads the two message words (the region `load message`),
and calls `Hash::init`, which lays out the "initial state" region (`init`), and
`Hash::hash`, whose namespace `hash` is the component `poseidon.hash`: the "add input"
region and the "permute state" region. It then loads the expected output as a witness
(the region `constrain output`) and constrains it to equal the output cell of the hash.

`hash_contract` is the contract of the instruction, stated once over the component: from
the shape of the "initial state" region, the constraints of the component, and the
equalities that load the initial state into it. `Circuit.hash_contract` provides those
from the circuit, and states the contract over the message cells and the expected-output
cell that the test circuit loads.
-/

@[expose] public section

namespace Halo2.CI.PoseidonHash
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Poseidon

/-- The contract of `Hash::hash` for one call of the component `poseidon.hash`, whose
cells are `n`, and the "initial state" region `ri` that `Hash::init` laid out before it,
where the state that the input is added to is the initial state. The component states
that the state that is permuted is the output of the addition. The message is the input
cells of the "add input" region, and the output is word 0 of the last state of the
permutation. -/
theorem hash_contract {ri : Region Fp} {n : Component.«poseidon.hash».Cells Fp}
    (hi : Shape.«initial state for domain ConstantLength<2>» ri)
    (hn : Component.«poseidon.hash».Constraints n)
    (s0 : Cell.«add input for domain ConstantLength<2>».«load state_0»
        n.«add input for domain ConstantLength<2>» =
      Cell.«initial state for domain ConstantLength<2>».«state_0» ri)
    (s1 : Cell.«add input for domain ConstantLength<2>».«load state_1»
        n.«add input for domain ConstantLength<2>» =
      Cell.«initial state for domain ConstantLength<2>».«state_1» ri)
    (s2 : Cell.«add input for domain ConstantLength<2>».«load state_2»
        n.«add input for domain ConstantLength<2>» =
      Cell.«initial state for domain ConstantLength<2>».«state_2» ri) :
    Hash.Contract
      (Cell.«add input for domain ConstantLength<2>».«load input_0»
        n.«add input for domain ConstantLength<2>»)
      (Cell.«add input for domain ConstantLength<2>».«load input_1»
        n.«add input for domain ConstantLength<2>»)
      (Cell.«permute state».«round_64 state_0» n.«poseidon.pow5.permute») := by
  let ra := n.«add input for domain ConstantLength<2>»
  let rp := n.«poseidon.pow5.permute»
  have g : Gate.«pad-and-add» ra 1 := hn.«add input for domain ConstantLength<2>».«pad-and-add @ 1»
  have i0 : ri.advice 0 0 = ((0 : ℕ) : Fp) := hi.«state_0»
  have i1 : ri.advice 1 0 = ((0 : ℕ) : Fp) := hi.«state_1»
  have i2 : ri.advice 2 0 = ((2 ^ 65 : ℕ) : Fp) := hi.«state_2»
  have g0 : ra.advice 0 0 + ra.advice 0 1 - ra.advice 0 2 = 0 := g.«constraint»
  have g1 : ra.advice 1 0 + ra.advice 1 1 - ra.advice 1 2 = 0 := g.«constraint #1»
  have g2 : ra.advice 2 0 - ra.advice 2 2 = 0 := g.«constraint #2»
  have s0 : ra.advice 0 0 = ri.advice 0 0 := s0
  have s1 : ra.advice 1 0 = ri.advice 1 0 := s1
  have s2 : ra.advice 2 0 = ri.advice 2 0 := s2
  have p0 : rp.advice 0 0 = ra.advice 0 2 := hn.«poseidon.pow5.permute / load state_0»
  have p1 : rp.advice 1 0 = ra.advice 1 2 := hn.«poseidon.pow5.permute / load state_1»
  have p2 : rp.advice 2 0 = ra.advice 2 2 := hn.«poseidon.pow5.permute / load state_2»
  rw [s0, ← p0] at g0
  rw [s1, ← p1] at g1
  rw [s2, ← p2] at g2
  exact Hash.sound (initial0 := ri.advice 0 0) (initial1 := ri.advice 1 0)
    (initial2 := ri.advice 2 0)
    { initial0_eq := i0.trans Nat.cast_zero
      initial1_eq := i1.trans Nat.cast_zero
      initial2_eq := i2
      pad_and_add := ⟨g0, g1, g2⟩
      permute := permute_constraints hn.«poseidon.pow5.permute» }

/-- The check against `MyHashCircuit`: in any assignment that satisfies the circuit,
the expected-output cell that `synthesize` loads is the Poseidon hash of the two
message cells that it loads. -/
theorem Circuit.hash_contract {c : Circuit.Cells Fp} {instances : ℕ → ℕ → Fp}
    (h : Circuit c instances) :
    Hash.Contract (Cell.«load message».«load message_0» c.«load message»)
      (Cell.«load message».«load message_1» c.«load message»)
      (Cell.«constrain output».«load output» c.«constrain output») := by
  have n := PoseidonHash.hash_contract h.«init» h.«hash»
    h.«hash / add input for domain ConstantLength<2> / load state_0»
    h.«hash / add input for domain ConstantLength<2> / load state_1»
    h.«hash / add input for domain ConstantLength<2> / load state_2»
  rw [h.«hash / add input for domain ConstantLength<2> / load input_0»,
    h.«hash / add input for domain ConstantLength<2> / load input_1»,
    ← h.«constrain output / load output»] at n
  exact n

end Halo2.CI.PoseidonHash
