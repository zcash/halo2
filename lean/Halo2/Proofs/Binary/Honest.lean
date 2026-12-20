module

public import Halo2.Proofs.Binary.Bits

/-!
# The witness that satisfies a binary transcription

A proof of completeness of a segment of a binary circuit gives the bit of each slot and
of each derived form that the segment builds, and leaves the rest of the witness to the
segments after it. `Witness.fill` and `Witness.fillSlots` put bits in front of a witness;
the lemmas here read a slot, a derived form, or a run of slots of a witness that is known
from some place on to be such a witness, and move from one part of a segment to the next.

The other lemmas give what a gate of an adder states from what its slot holds: a carry
of the sum, a bit of the sum, or the sum of three words as an integer.
-/

@[expose] public section

namespace Halo2.Binary

/-- The witness whose first slots are `slots`, whose first derived forms are `deriveds`,
and that goes on as `w` does. -/
def Witness.fill (slots deriveds : List Bool) (w : Witness) : Witness :=
  ⟨fun i => (slots[i]?).getD (w.slot (i - slots.length)),
    fun i => (deriveds[i]?).getD (w.derived (i - deriveds.length))⟩

/-- The witness whose first slots are the bits of `v` and that goes on as `w` does. It
has the derived forms of `w`. -/
def Witness.fillSlots {n : Nat} (v : BitVec n) (w : Witness) : Witness :=
  ⟨fun i => if i < n then v.getLsbD i else w.slot (i - n), w.derived⟩

/-- A witness from its own start on is the witness. -/
theorem Witness.shift_zero (w : Witness) : w.shift ⟨0, 0⟩ = w := by
  simp [Witness.shift]

/-- A witness from a place on, and from a place of that on. -/
theorem Witness.shift_add (w : Witness) (a b : Size) : (w.shift a).shift b = w.shift (a + b) := by
  show Witness.mk _ _ = Witness.mk _ _
  congr 1 <;> funext i <;> exact congrArg _ (Nat.add_assoc _ _ _).symm

/-- Where the next part of a segment starts, the witness is what the witness of the part
before it is after that part. -/
theorem Witness.shift_of_shift {w w1 w2 : Witness} {a b : Size} (h1 : w.shift a = w1)
    (h2 : w1.shift b = w2) : w.shift (a + b) = w2 := by
  rw [← Witness.shift_add, h1, h2]

/-- After the bits that `fill` puts in front of a witness, the witness is as it was. -/
theorem Witness.shift_fill (slots deriveds : List Bool) (w : Witness) (n : Size)
    (hn : n = ⟨slots.length, deriveds.length⟩) :
    (Witness.fill slots deriveds w).shift n = w := by
  subst hn
  simp [Witness.shift, Witness.fill]

/-- After the bits that `fillSlots` puts in front of a witness, the witness is as it
was. -/
theorem Witness.shift_fillSlots {n : Nat} (v : BitVec n) (w : Witness) (k : Size)
    (hk : k = ⟨n, 0⟩) : (Witness.fillSlots v w).shift k = w := by
  subst hk
  simp [Witness.shift, Witness.fillSlots]

/-- A slot of a witness that from some place on is bits put in front of a witness. -/
theorem Witness.slot_of_fill {w0 w : Witness} {a : Size} {slots deriveds : List Bool}
    (h : w0.shift a = Witness.fill slots deriveds w) (i k : Nat) {b : Bool}
    (hb : slots[i]? = some b) (hk : k = a.slots + i := by rfl) : w0.slot k = b := by
  subst hk
  have := congrArg (fun x => x.slot i) h
  simpa [Witness.shift, Witness.fill, hb] using this

/-- A derived form of a witness that from some place on is bits put in front of a
witness. -/
theorem Witness.derived_of_fill {w0 w : Witness} {a : Size} {slots deriveds : List Bool}
    (h : w0.shift a = Witness.fill slots deriveds w) (i k : Nat) {b : Bool}
    (hb : deriveds[i]? = some b) (hk : k = a.derived + i := by rfl) : w0.derived k = b := by
  subst hk
  have := congrArg (fun x => x.derived i) h
  simpa [Witness.shift, Witness.fill, hb] using this

/-- A run of slots is a word when each slot is the bit of the word. -/
theorem Witness.slots_eq_of_slot {w : Witness} {k n : Nat} {v : BitVec n}
    (h : ∀ j, j < n → w.slot (k + j) = v.getLsbD j) : (w.slots k : BitVec n) = v := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [Witness.getLsbD_slots, h i hi]
  simp [hi]

/-- A run of derived forms is a word when each derived form is the bit of the word. -/
theorem Witness.deriveds_eq_of_derived {w : Witness} {k n : Nat} {v : BitVec n}
    (h : ∀ j, j < n → w.derived (k + j) = v.getLsbD j) : (w.deriveds k : BitVec n) = v := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [Witness.getLsbD_deriveds, h i hi]
  simp [hi]

/-- The first slots of a witness with the bits of a word in front are the word. -/
theorem Witness.slots_fillSlots {n : Nat} (v : BitVec n) (w : Witness) :
    ((Witness.fillSlots v w).slots 0 : BitVec n) = v := by
  apply Witness.slots_eq_of_slot
  intro j hj
  simp [Witness.fillSlots, hj]

/-- The slots of a witness that from some place on is the bits of a word put in front
of a witness. -/
theorem Witness.slots_of_fillSlots {w0 w : Witness} {a : Size} {n : Nat} {v : BitVec n}
    (h : w0.shift a = Witness.fillSlots v w) (k : Nat) (hk : k = a.slots := by rfl) :
    (w0.slots k : BitVec n) = v := by
  subst hk
  apply Witness.slots_eq_of_slot
  intro j hj
  have := congrArg (fun x => x.slot j) h
  simpa [Witness.shift, Witness.fillSlots, hj] using this

/-- A slot of a witness that from some place on is the bits of a word put in front of a
witness. -/
theorem Witness.slot_of_fillSlots {w0 w : Witness} {a : Size} {n : Nat} {v : BitVec n}
    (h : w0.shift a = Witness.fillSlots v w) (i k : Nat) (hi : i < n := by decide)
    (hk : k = a.slots + i := by rfl) : w0.slot k = v.getLsbD i := by
  subst hk
  have := congrArg (fun x => x.slot i) h
  simpa [Witness.shift, Witness.fillSlots, hi] using this

/-- A run of one slot is the bit of the slot. -/
theorem Witness.slots_one {w : Witness} {k : Nat} {b : Bool} (h : w.slot k = b) :
    (w.slots k : BitVec 1) = BitVec.ofBool b := by
  apply Witness.slots_eq_of_slot
  intro j hj
  obtain rfl : j = 0 := by omega
  simp [h]

/-- A run of slots is the word of its first slots and then the word of the rest. -/
theorem Witness.slots_join {w : Witness} {k m n : Nat} {low : BitVec m} {high : BitVec n}
    (hl : (w.slots k : BitVec m) = low) (hh : (w.slots (k + m) : BitVec n) = high) :
    (w.slots k : BitVec (m + n)) = low +++ high := by
  apply Witness.slots_eq_of_slot
  intro j hj
  rw [getLsbD_join]
  split
  · next h => rw [← hl, Witness.getLsbD_slots]; simp [h]
  · next h =>
    have e : k + m + (j - m) = k + j := by omega
    have h' : j - m < n := by omega
    rw [← hh, Witness.getLsbD_slots, e]; simp [h']

/-- What the gate of a carry states, of the slot that holds the carry into the next bit
of a sum. -/
theorem carry_gate {n i : Nat} {x y : BitVec n} {c s g : Bool}
    (hc : c = BitVec.carry i x y false) (hs : s = BitVec.carry (i + 1) x y false)
    (hg : g = Bool.atLeastTwo (x.getLsbD i) (y.getLsbD i) c) : s = g := by
  rw [hs, hg, hc, BitVec.carry_succ]

/-- What a derived form of a sum states, of the form that is a bit of the sum. -/
theorem sum_gate {n i : Nat} {x y : BitVec n} {c d g : Bool}
    (hc : c = BitVec.carry i x y false) (hd : d = (x + y).getLsbD i)
    (hg : g = (x.getLsbD i ^^ (y.getLsbD i ^^ c))) (hi : i < n := by decide) : d = g := by
  rw [hd, hg, hc, BitVec.getLsbD_add hi]

/-- The sum of three words as an integer, in the two more bits that it can take. -/
def addThree {n : Nat} (x y z : BitVec n) : BitVec (n + 2) :=
  BitVec.ofNat (n + 2) (x.toNat + y.toNat + z.toNat)

theorem toNat_addThree {n : Nat} (x y z : BitVec n) :
    (addThree x y z).toNat = x.toNat + y.toNat + z.toNat := by
  have hx := x.isLt
  have hy := y.isLt
  have hz := z.isLt
  have h : 2 ^ (n + 2) = 4 * 2 ^ n := by rw [Nat.pow_add]; omega
  rw [addThree, BitVec.toNat_ofNat, Nat.mod_eq_of_lt (by omega)]

/-- What an addition constraint states, of slots that hold the sum of three words as an
integer: the words that the constraint adds are the three words. -/
theorem Witness.addition_of_fillSlots {w0 w : Witness} {a : Size} {n : Nat}
    {x y z x' y' z' : BitVec n} (h : w0.shift a = Witness.fillSlots (addThree x y z) w)
    (k : Nat) (hx : x' = x) (hy : y' = y) (hz : z' = z) (hk : k = a.slots := by rfl) :
    (w0.slots k : BitVec (n + 2)).toNat = x'.toNat + y'.toNat + z'.toNat := by
  subst hx hy hz
  rw [Witness.slots_of_fillSlots h k hk, toNat_addThree]

/-- What slots that hold the sum of three words as an integer hold in the bits of a word:
the sum of the three words. -/
theorem Witness.slots_add_three_of_fillSlots {w0 w : Witness} {a : Size} {n : Nat}
    {x y z : BitVec n} (h : w0.shift a = Witness.fillSlots (addThree x y z) w) (k : Nat)
    (hk : k = a.slots := by rfl) : (w0.slots k : BitVec n) = x + y + z :=
  Witness.slots_eq_add_three (Witness.addition_of_fillSlots h k rfl rfl rfl hk)

end Halo2.Binary
