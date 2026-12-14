module

public import Halo2.Gadgets.Sinsemilla.HashToPoint
public import Halo2.Gadgets.Utilities.CondSwap
public import Halo2.Gadgets.Sinsemilla.Merkle.Defs
public import Halo2.Gadgets.Sinsemilla.Merkle.Sound

/-!
# The Merkle path gadget

What the Merkle gadget of `halo2_gadgets` establishes: `MerkleInstructions::hash_layer`
(`src/sinsemilla/merkle.rs`, implemented by `MerkleChip` in
`src/sinsemilla/merkle/chip.rs`) and `MerklePath::calculate_root`, which calls it
once for each layer after a conditional swap.

The chip hashes three message pieces, `a = l ‖ left[0..240)`,
`b = left[240..250) ‖ left[250..255) ‖ right[0..5)`, and `c = right[5..255)`, and its
gate `Decomposition check` ties them to `left` and `right` as field elements. The
pieces therefore hold some 255-bit encodings of `left` and `right`, which need not be
the canonical ones, and the hash is unconstrained when it is `⊥`.

- `MerkleLevel` says exactly that of one layer, and is the `HashLayer.Contract`.
  `MerkleLevel.eq_crh` gives the conditions under which it is `MerkleCRH` of the
  Zcash protocol specification (§ 5.4.1.3), here `crh`.
- `MerklePath` is a path of any depth of such layers, and `CalculateRoot.Contract`
  says that the root is that of such a path from the leaf, for the siblings and the
  position that the witnessed cells hold.
- `HashLayer.Constraints` is what the regions of one layer constrain: its
  `hash_to_point` by its contract, the copies of the cells of index 1 of the
  running sums of `a` and `b` that the hash returns, the two 5-bit range checks,
  and the four polynomials of the gate. `CalculateRoot.Constraints` is a conditional swap and a
  layer at each level, each by its contract.
- `CalculateRoot.Level.path` is `CalculateRoot.sound` for a path given as a list of
  its levels: `CalculateRoot.LevelCells` is the cells of one level, and
  `CalculateRoot.Level` the contracts of its swap and of its layer. A proof about a
  circuit, which states each level over cells of its own, applies this form.

The definitions `crh`, `MerkleLevel`, and `MerklePath` are in `Merkle/Defs.lean`: what is
claimed is in this module and that one. The lemmas of the proofs of `sound` are in
`Merkle/Sound.lean`.

Nothing here depends on a transcription of a circuit.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Merkle
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-! ## `hash_layer` -/

namespace HashLayer

/-- What `MerkleInstructions::hash_layer` provides, for the generators `S` and `Q`
that the circuit fixes and the level `l`: the output is a `MerkleLevel` of `left` and
`right`. -/
def Contract (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp) : Prop :=
  MerkleLevel S Q l left right out

/-- What the regions of one `hash_layer` constrain. The `hash_to_point` of the
pieces `a` (25 words), `b` (2 words), and `c` (25 words) is given by its contract:
its running sums are `zs_a`, `zs_b`, and `zs_c`, its output cells are `hash`, and
`out` is the `x`-coordinate of that output. The cells `z1_a` and `z1_b` are copies
of the cells of index 1 of the running sums of `a` and `b`. The cells `b1` and `b2`
are range-checked to 5 bits, and the four equations are those of the gate
`Decomposition check`. -/
structure Constraints (S : ℕ → Point) (Q : Point) (l : ℕ) (left right out : Fp)
    (a b c z1_a z1_b b1 b2 : Fp) (zs_a zs_b zs_c : List Fp) (hash : Fp × Fp) : Prop where
  hash_contract :
    HashToPoint.Contract S Q [(a, 25), (b, 2), (c, 25)] [zs_a, zs_b, zs_c] hash
  out : out = hash.1
  z1_a_copy : zs_a[1]? = some z1_a
  z1_b_copy : zs_b[1]? = some z1_b
  b1_below : Below (2 ^ 5) b1
  b2_below : Below (2 ^ 5) b2
  l_check : a - z1_a * 1024 - (l : Fp) = 0
  left_check : z1_a + (b - z1_b * 1024 + b1 * 1024) * ((2 ^ 240 : ℕ) : Fp) - left = 0
  right_check : b2 + c * 32 - right = 0
  b1_b2_check : z1_b - (b1 + b2 * 32) = 0

/-- The regions of one `hash_layer` establish its contract, when `l` is a 10-bit
value. -/
theorem sound {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    {a b c z1_a z1_b b1 b2 : Fp} {zs_a zs_b zs_c : List Fp} {hash : Fp × Fp}
    (hl : l < 2 ^ 10)
    (h : Constraints S Q l left right out a b c z1_a z1_b b1 b2 zs_a zs_b zs_c hash) :
    Contract S Q l left right out :=
  HashLayer.merkleLevel hl h.hash_contract h.out h.z1_a_copy h.z1_b_copy h.b1_below h.b2_below
    h.l_check h.left_check h.right_check h.b1_b2_check

end HashLayer

/-- A level is `MerkleCRH` of the specification, when neither input has a second
255-bit encoding and the hash is not `⊥`. -/
theorem MerkleLevel.eq_crh {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    (h : MerkleLevel S Q l left right out)
    (hleft : 2 ^ 255 ≤ left.val + p) (hright : 2 ^ 255 ≤ right.val + p)
    {x : Fp} (hx : crh S Q l left right = some x) : out = x := by
  obtain ⟨L, R, hL, hR, eL, eR, hash⟩ := h
  obtain rfl := eq_val_of_natCast_eq hL eL hleft
  obtain rfl := eq_val_of_natCast_eq hR eR hright
  unfold crh at hx
  cases hP : hashToPoint S Q
      (i2lebsp 10 l ++ i2lebsp 255 left.val ++ i2lebsp 255 right.val) with
  | none => rw [hP] at hx; cases hx
  | some P =>
    rw [hP] at hx
    obtain rfl := Option.some.inj hx
    exact hash P hP

/-- A path depends on the position only through the bits below its depth. -/
theorem MerklePath.congr_pos {S : ℕ → Point} {Q : Point} {path : List Fp} {pos pos' : ℕ}
    {leaf root : Fp} (hpos : ∀ i < path.length, pos.testBit i = pos'.testBit i)
    (h : MerklePath S Q path pos leaf root) : MerklePath S Q path pos' leaf root := by
  obtain ⟨node, h0, hr, hs⟩ := h
  refine ⟨node, h0, hr, fun i hi => ?_⟩
  rw [← hpos i hi]
  exact hs i hi

/-! ## `calculate_root` -/

namespace CalculateRoot

/-- What `MerklePath::calculate_root` provides, for the generators `S` and `Q` that
the circuit fixes. Its roles are the `leaf` and the returned `root`, and the cells
that it witnesses at each level, from the leaf up: the siblings `path`, and the bits
`posBits` of the leaf position. There is a position `pos` of as many bits as the
path is long whose bits those cells hold, and `root` is the root of a `MerklePath`
from `leaf` with those siblings at that position. -/
def Contract (S : ℕ → Point) (Q : Point) (path posBits : List Fp) (leaf root : Fp) : Prop :=
  ∃ pos : ℕ, pos < 2 ^ path.length ∧ posBits.length = path.length ∧
    (∀ (i : ℕ) (h : i < posBits.length),
      posBits[i] = if pos.testBit i then 1 else 0) ∧
    MerklePath S Q path pos leaf root

/-- What the regions of `calculate_root` constrain, by the contracts of the
instructions it calls: at each level, a conditional swap of the node and the
sibling by the position bit (`CondSwapInstructions::swap` of
`src/utilities/cond_swap.rs`, by `Utilities.CondSwap.Swap.Contract`), and a
`hash_layer` of the swapped pair that gives the next node. `node i` is the node at
level `i`, and `left i` and `right i` are the outputs of the swap at that level. -/
structure Constraints (S : ℕ → Point) (Q : Point) (path posBits : List Fp) (leaf root : Fp)
    (node left right : ℕ → Fp) : Prop where
  length : posBits.length = path.length
  leaf : node 0 = leaf
  root : node path.length = root
  swap : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
    Utilities.CondSwap.Swap.Contract (node i) path[i] posBits[i] (left i) (right i)
  hash : ∀ i < path.length, HashLayer.Contract S Q i (left i) (right i) (node (i + 1))

/-- The regions of `calculate_root` establish its contract. -/
theorem sound {S : ℕ → Point} {Q : Point} {path posBits : List Fp} {leaf root : Fp}
    {node left right : ℕ → Fp}
    (c : Constraints S Q path posBits leaf root node left right) :
    Contract S Q path posBits leaf root := by
  have one_ne : (1 : Fp) ≠ 0 := one_ne_zero
  have key : ∀ (i : ℕ) (h : i < path.length) (h' : i < posBits.length),
      posBits[i] = (if decide (posBits[i] = 1) then 1 else 0) ∧
      left i = (if decide (posBits[i] = 1) then path[i] else node i) ∧
      right i = (if decide (posBits[i] = 1) then node i else path[i]) := by
    intro i h h'
    rcases c.swap i h h' with ⟨e, el, er⟩ | ⟨e, el, er⟩
    · have : ¬ posBits[i] = 1 := by rw [e]; exact one_ne.symm
      simp only [this, decide_false, Bool.false_eq_true, ite_false]
      exact ⟨e, el, er⟩
    · simp only [e, decide_true, ite_true]
      exact ⟨trivial, el, er⟩
  let f : Fin posBits.length → Bool := fun i => decide (posBits[i] = 1)
  have hbit : ∀ (i : ℕ) (h' : i < posBits.length),
      (Nat.ofBits f).testBit i = decide (posBits[i] = 1) := fun i h' =>
    Nat.testBit_ofBits_lt f i h'
  refine ⟨Nat.ofBits f, ?_, c.length, ?_, node, c.leaf, c.root, ?_⟩
  · rw [← c.length]; exact Nat.ofBits_lt_two_pow f
  · intro i h'
    rw [hbit i h']
    exact (key i (c.length ▸ h') h').1
  · intro i h
    have h' : i < posBits.length := c.length ▸ h
    rw [hbit i h', ← (key i h h').2.1, ← (key i h h').2.2]
    exact c.hash i h

/-- The cells of one level of a path: the node that the level starts from, the
sibling and the position bit that its swap witnesses, the pair that the swap
returns, and the output of its hash. -/
structure LevelCells where
  /-- The node that the level starts from. -/
  node : Fp
  /-- The sibling of the node. -/
  sibling : Fp
  /-- The bit of the position at the level. -/
  bit : Fp
  /-- The left input of the hash: the first cell that the swap returns. -/
  left : Fp
  /-- The right input of the hash: the second cell that the swap returns. -/
  right : Fp
  /-- The output of the hash. -/
  out : Fp

/-- What level `l` of a path establishes of its cells: the contract of its
conditional swap, and the contract of its `hash_layer`. -/
structure Level (S : ℕ → Point) (Q : Point) (l : ℕ) (L : LevelCells) : Prop where
  swap : Utilities.CondSwap.Swap.Contract L.node L.sibling L.bit L.left L.right
  hash : HashLayer.Contract S Q l L.left L.right L.out

/-- A level, from the contract of its swap and the contract of its `hash_layer`
over the cells that the swapped pair is copied to. -/
theorem Level.of_copies {S : ℕ → Point} {Q : Point} {l : ℕ} {L : LevelCells}
    {left right : Fp}
    (swap : Utilities.CondSwap.Swap.Contract L.node L.sibling L.bit L.left L.right)
    (hash : HashLayer.Contract S Q l left right L.out)
    (el : left = L.left) (er : right = L.right) : Level S Q l L :=
  ⟨swap, el ▸ er ▸ hash⟩

/-- The levels of a path establish the contract of `calculate_root`: the first
starts from the leaf, each is a `Level`, and the output of each is copied to the
node that the next starts from. The root is the output of the last. -/
theorem Level.path {S : ℕ → Point} {Q : Point} {Ls : List LevelCells} {leaf : Fp}
    (h0 : 0 < Ls.length) (hleaf : Ls[0].node = leaf)
    (hlevel : ∀ (i : ℕ) (hi : i < Ls.length), Level S Q i Ls[i])
    (hnext : ∀ (i : ℕ) (hi : i + 1 < Ls.length), Ls[i + 1].node = Ls[i].out) :
    Contract S Q (Ls.map (·.sibling)) (Ls.map (·.bit)) leaf Ls[Ls.length - 1].out := by
  refine sound
    (node := fun i => if hi : i < Ls.length then Ls[i].node else Ls[Ls.length - 1].out)
    (left := fun i => if hi : i < Ls.length then Ls[i].left else 0)
    (right := fun i => if hi : i < Ls.length then Ls[i].right else 0)
    ⟨by simp, by simp [h0, hleaf], by simp, ?_, ?_⟩
  · intro i h _
    have hi : i < Ls.length := by simpa using h
    simp only [dite_eq_left hi, List.getElem_map]
    exact (hlevel i hi).swap
  · intro i h
    have hi : i < Ls.length := by simpa using h
    by_cases hn : i + 1 < Ls.length
    · simp only [dite_eq_left hi, dite_eq_left hn]
      rw [hnext i hn]
      exact (hlevel i hi).hash
    · obtain rfl : i = Ls.length - 1 := by omega
      simp only [dite_eq_left hi, dite_eq_right hn]
      exact (hlevel _ hi).hash

end CalculateRoot

end Halo2.Gadgets.Sinsemilla.Merkle
