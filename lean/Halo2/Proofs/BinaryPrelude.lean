module

/-!
# The definitions a binary transcription is stated with

Every module that `halo2_proofs::dev::lean::binary` renders imports this one, and it
holds only what a rendered module refers to. It imports nothing.
-/

@[expose] public section

namespace Halo2.Binary

/-- The bits that a segment of a binary circuit reads: the bit in each of its slots and
the bit of each of its derived forms.

The slots are the bits that a proof commits to, one for each input and each output of
a gate, in the order in which the circuit allocates them. A segment of the circuit is a
run of them, with a run of the derived forms, and extends this structure with its own
first of each as number zero. -/
structure Witness where
  slot : Nat → Bool
  derived : Nat → Bool

/-- A number of slots and a number of derived forms: how many a segment holds, or where a
part of one starts, as the number of each before it. The circuit allocates slots and
derived forms independently, so a part can hold some of one and none of the other. -/
structure Size where
  slots : Nat
  derived : Nat
deriving DecidableEq

/-- The slots and the derived forms of one part, then those of the next. -/
instance : Add Size := ⟨fun a b => ⟨a.slots + b.slots, a.derived + b.derived⟩⟩

/-- The witness from the slot and the derived form at `start` on: the witness as a part
that starts there sees it. -/
def Witness.shift (w : Witness) (start : Size) : Witness :=
  ⟨fun i => w.slot (start.slots + i), fun i => w.derived (start.derived + i)⟩

/-- The `n` bits `bit 0` to `bit (n - 1)`, least significant first. -/
def bits (bit : Nat → Bool) : (n : Nat) → BitVec n
  | 0 => 0#0
  | n + 1 => BitVec.cons (bit n) (bits bit n)

/-- The slots from slot `k` on, as many as the width of the type that is expected. -/
def Witness.slots (w : Witness) (k : Nat) {n : Nat} : BitVec n := bits (fun i => w.slot (k + i)) n

/-- The derived forms from form `k` on, as many as the width of the type that is expected. -/
def Witness.deriveds (w : Witness) (k : Nat) {n : Nat} : BitVec n :=
  bits (fun i => w.derived (k + i)) n

/-- The bits of `low`, then the bits of `high`: `high ++ low`, written least significant
first, as every sequence of bits of a binary circuit is. -/
def join {m n : Nat} (low : BitVec m) (high : BitVec n) : BitVec (m + n) :=
  (high ++ low).cast (Nat.add_comm n m)

@[inherit_doc] infixr:65 " +++ " => join

/-- The words of `n` times `w` bits, each of `w` bits: word `i` is bits `w * i` to
`w * i + w - 1`. -/
def words {n w : Nat} (x : BitVec (n * w)) : Vector (BitVec w) n :=
  Vector.ofFn fun i => x.extractLsb' (w * i) w

/-- The bits of each word in turn: bit `i` is bit `i % w` of word `i / w`. -/
def unwords {n w : Nat} (v : Vector (BitVec w) n) : BitVec (n * w) :=
  bits (fun i => if h : i / w < n then v[i / w].getLsbD (i % w) else false) (n * w)

/-- The bit that at least two of `x`, `y`, and `z` are. -/
def Bool.majority (x y z : Bool) : Bool :=
  (x && y) || (x && z) || (y && z)

/-- Each bit of the word is the bit that at least two of that bit of `x`, of `y`, and of
`z` are. -/
def BitVec.majority {n : Nat} (x y z : BitVec n) : BitVec n :=
  (x &&& y) ||| (x &&& z) ||| (y &&& z)

/-- The cell `x` holds `bits` as an integer below the modulus. -/
def Binding {F : Type} [NatCast F] {n : Nat} (modulus : Nat) (x : F) (bits : BitVec n) : Prop :=
  bits.toNat < modulus ∧ x = (bits.toNat : F)

/-- Each cell of `cells` holds a run of `n` of `bits` as an integer below the modulus: cell
`i` holds bits `n * i` to `n * i + n - 1`. -/
def BindSlices {F : Type} [NatCast F] {m : Nat} (modulus : Nat) (cells : Vector F m) (n : Nat)
    (bits : BitVec (m * n)) : Prop :=
  ∀ i : Fin m, Binding modulus (cells.get i) (bits.extractLsb' (n * i) n)

end Halo2.Binary
