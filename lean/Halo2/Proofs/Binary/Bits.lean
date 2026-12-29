module

public import Halo2.Proofs.BinaryPrelude
public import Mathlib.Tactic

/-!
# The bits of the words of a binary transcription

What bit `i` is of each word that a binary transcription is stated with, and the carries
of an addition.
-/

@[expose] public section

namespace Halo2.Binary

theorem getLsbD_bits (f : Nat → Bool) (n i : Nat) :
    (bits f n).getLsbD i = (decide (i < n) && f i) := by
  induction n with
  | zero => simp [bits]
  | succ n ih =>
    rw [bits, BitVec.getLsbD_cons, ih]
    by_cases h : i = n
    · subst h; simp
    · by_cases h' : i < n
      · simp [h, h', Nat.lt_succ_of_lt h']
      · have : ¬ i < n + 1 := by omega
        simp [h, h', this]

theorem Witness.getLsbD_slots (w : Witness) (k n i : Nat) :
    (w.slots k : BitVec n).getLsbD i = (decide (i < n) && w.slot (k + i)) :=
  getLsbD_bits _ _ _

theorem Witness.getLsbD_deriveds (w : Witness) (k n i : Nat) :
    (w.deriveds k : BitVec n).getLsbD i = (decide (i < n) && w.derived (k + i)) :=
  getLsbD_bits _ _ _

theorem getLsbD_join {m n : Nat} (lo : BitVec m) (hi : BitVec n) (i : Nat) :
    (lo +++ hi).getLsbD i = if i < m then lo.getLsbD i else hi.getLsbD (i - m) := by
  simp only [join, BitVec.getLsbD_cast, BitVec.getLsbD_append]

/-- Bit `j` of a run of slots that is stated to be a word. -/
theorem Witness.slot_of_slots {w : Witness} {k n : Nat} {v : BitVec n}
    (h : (w.slots k : BitVec n) = v) (i j : Nat) (hi : i = k + j := by decide)
    (hj : j < n := by decide) : w.slot i = v.getLsbD j := by
  rw [← h, Witness.getLsbD_slots, hi]; simp [hj]

/-- Bit `j` of a run of derived forms that is stated to be a word. -/
theorem Witness.derived_of_deriveds {w : Witness} {k n : Nat} {v : BitVec n}
    (h : (w.deriveds k : BitVec n) = v) (i j : Nat) (hi : i = k + j := by decide)
    (hj : j < n := by decide) : w.derived i = v.getLsbD j := by
  rw [← h, Witness.getLsbD_deriveds, hi]; simp [hj]

theorem BitVec.getLsbD_majority {n : Nat} (x y z : BitVec n) (i : Nat) :
    (BitVec.majority x y z).getLsbD i
      = Bool.majority (x.getLsbD i) (y.getLsbD i) (z.getLsbD i) := by
  simp [BitVec.majority, Bool.majority]

/-- A word is the sum of two words when some carries make it so, bit by bit. -/
theorem eq_add_of_carries {n : Nat} {x y s : BitVec n} (c : Nat → Bool) (h0 : c 0 = false)
    (hc : ∀ i, i + 1 < n → c (i + 1) = Bool.atLeastTwo (x.getLsbD i) (y.getLsbD i) (c i))
    (hs : ∀ i < n, s.getLsbD i = (x.getLsbD i ^^ (y.getLsbD i ^^ c i))) : s = x + y := by
  have carries : ∀ i < n, c i = BitVec.carry i x y false := by
    intro i
    induction i with
    | zero => intro _; simpa using h0
    | succ i ih =>
      intro hi
      rw [hc i (by omega), ih (by omega), BitVec.carry_succ]
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [hs i hi, BitVec.getLsbD_add hi, carries i hi]

/-- No carry comes into the lowest bit of a sum. -/
theorem carry_zero {n : Nat} (x y : BitVec n) : false = BitVec.carry 0 x y false := by simp

/-- The carry into the next bit of a sum, from the carry into a bit. -/
theorem carry_step {n i : Nat} {x y : BitVec n} {c c' : Bool}
    (hc : c = BitVec.carry i x y false)
    (h : c' = Bool.atLeastTwo (x.getLsbD i) (y.getLsbD i) c) :
    c' = BitVec.carry (i + 1) x y false := by
  rw [BitVec.carry_succ, ← hc]
  exact h

/-- A bit of a word is that bit of a sum when it is the sum of the two bits and of the
carry into them. -/
theorem getLsbD_of_carry {n i : Nat} {x y s : BitVec n} {c : Bool}
    (hc : c = BitVec.carry i x y false)
    (h : s.getLsbD i = (x.getLsbD i ^^ (y.getLsbD i ^^ c))) (hi : i < n := by decide) :
    s.getLsbD i = (x + y).getLsbD i := by
  rw [BitVec.getLsbD_add hi, ← hc]
  exact h

/-- The first `n` of `m` bits. -/
theorem setWidth_bits (f : Nat → Bool) {m n : Nat} (h : n ≤ m) :
    (bits f m).setWidth n = bits f n := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  have : i < m := by omega
  rw [BitVec.getLsbD_setWidth, getLsbD_bits, getLsbD_bits]
  simp [hi, this]

/-- A run of slots is the sum of three words when the run with two more slots, for the
carries, is their sum as an integer. -/
theorem Witness.slots_eq_add_three {w : Witness} {k n : Nat} {x y z : BitVec n}
    (h : (w.slots k : BitVec (n + 2)).toNat = x.toNat + y.toNat + z.toNat) :
    (w.slots k : BitVec n) = x + y + z := by
  have low : (w.slots k : BitVec n) = (w.slots k : BitVec (n + 2)).setWidth n :=
    (setWidth_bits _ (by omega)).symm
  apply BitVec.eq_of_toNat_eq
  rw [low, BitVec.toNat_setWidth, h, BitVec.toNat_add, BitVec.toNat_add, Nat.mod_add_mod]

/-- A word is the sum of three words when it is the sum of their parity and of the
bits that at least two of them are, each moved one place up: a carry-save adder. -/
theorem eq_add_three_of_carry_save {n : Nat} {x y z p m s : BitVec n}
    (hp : ∀ i < n, p.getLsbD i = (x.getLsbD i ^^ (y.getLsbD i ^^ z.getLsbD i)))
    (hm0 : m.getLsbD 0 = false)
    (hm : ∀ i, i + 1 < n →
      m.getLsbD (i + 1) = Bool.atLeastTwo (x.getLsbD i) (y.getLsbD i) (z.getLsbD i))
    (hs : s = p + m) : s = x + y + z := by
  subst hs
  -- The two carries of `x + y + z` into a bit are as many as the carry of `p + m` into
  -- it and the bit of `m` there.
  have carries : ∀ i < n,
      (BitVec.carry i x y false ^^ BitVec.carry i (x + y) z false)
          = (BitVec.carry i p m false ^^ m.getLsbD i)
        ∧ (BitVec.carry i x y false && BitVec.carry i (x + y) z false)
          = (BitVec.carry i p m false && m.getLsbD i) := by
    intro i
    induction i with
    | zero => intro _; simp [hm0]
    | succ i ih =>
      intro hi
      obtain ⟨h1, h2⟩ := ih (by omega)
      rw [BitVec.carry_succ, BitVec.carry_succ, BitVec.carry_succ, hm i hi,
        BitVec.getLsbD_add (by omega), hp i (by omega)]
      generalize BitVec.carry i x y false = c1 at h1 h2 ⊢
      generalize BitVec.carry i (x + y) z false = c2 at h1 h2 ⊢
      generalize BitVec.carry i p m false = c3 at h1 h2 ⊢
      generalize m.getLsbD i = mi at h1 h2 ⊢
      generalize x.getLsbD i = xi
      generalize y.getLsbD i = yi
      generalize z.getLsbD i = zi
      revert h1 h2
      revert c1 c2 c3 mi xi yi zi
      decide
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  have h1 := (carries i hi).1
  rw [BitVec.getLsbD_add hi, BitVec.getLsbD_add hi, BitVec.getLsbD_add hi, hp i hi]
  generalize BitVec.carry i x y false = c1 at h1 ⊢
  generalize BitVec.carry i (x + y) z false = c2 at h1 ⊢
  generalize BitVec.carry i p m false = c3 at h1 ⊢
  generalize m.getLsbD i = mi at h1 ⊢
  generalize x.getLsbD i = xi
  generalize y.getLsbD i = yi
  generalize z.getLsbD i = zi
  revert h1
  revert c1 c2 c3 mi xi yi zi
  decide

end Halo2.Binary
