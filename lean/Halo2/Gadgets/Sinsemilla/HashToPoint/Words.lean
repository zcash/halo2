module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Sinsemilla.Spec
import all Batteries.Data.List.Basic  -- for unfolding `List.toChunks.go`

/-!
# Sinsemilla `hash_to_point`: words, bits, and chunks

Lemmas for the proofs of `sound` and of `complete` of
`Halo2.Gadgets.Sinsemilla.HashToPoint` that concern no cell: the bit strings
`i2lebsp` and `lebs2ip` of the specification, and the `chunks` of a bit string that
is a concatenation of whole words, or of at most one word. The value of a sequence
of words is in `HashToPoint/Sound/Pieces.lean`, and the words of a number in
`HashToPoint/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## Bits and chunks -/

/-- `I2LEBSP_ℓ` has `ℓ` bits. -/
theorem i2lebsp_length (ℓ n : ℕ) : (i2lebsp ℓ n).length = ℓ := by
  simp [i2lebsp]

/-- The bits of `n` are the low bits followed by the bits of the quotient. -/
theorem i2lebsp_add (a b n : ℕ) :
    i2lebsp (a + b) n = i2lebsp a n ++ i2lebsp b (n / 2 ^ a) := by
  simp only [i2lebsp, List.range_add, List.map_append, List.map_map]
  congr 1
  apply List.map_congr_left
  intro i _
  simp [Nat.testBit_div_two_pow, Nat.add_comm]

/-- The `ℓ` low bits of `n` depend only on `n` modulo `2^ℓ`. -/
theorem i2lebsp_mod (ℓ n : ℕ) : i2lebsp ℓ (n % 2 ^ ℓ) = i2lebsp ℓ n := by
  simp only [i2lebsp]
  apply List.map_congr_left
  intro i hi
  rw [Nat.testBit_mod_two_pow]
  simp [List.mem_range.1 hi]

/-- The low bit of a number, as a sequence of one bit. -/
theorem testBit_zero_singleton (n : ℕ) : [n.testBit 0] = i2lebsp 1 (n % 2) := by
  have h1 : i2lebsp 1 n = [n.testBit 0] := rfl
  have h2 := i2lebsp_mod 1 n
  rw [pow_one] at h2
  rw [h2, h1]

/-- The bits of a number below `2^a` followed by the bits of another are the bits of
their combination. -/
theorem i2lebsp_append_of_lt (a b : ℕ) {x : ℕ} (y : ℕ) (hx : x < 2 ^ a) :
    i2lebsp a x ++ i2lebsp b y = i2lebsp (a + b) (x + 2 ^ a * y) := by
  rw [i2lebsp_add, ← i2lebsp_mod a (x + 2 ^ a * y), Nat.add_mul_mod_self_left,
    Nat.mod_eq_of_lt hx, Nat.add_mul_div_left _ _ (by positivity), Nat.div_eq_of_lt hx,
    Nat.zero_add]

/-- `LEBS2IP` of bits is the first bit plus twice `LEBS2IP` of the rest. -/
theorem lebs2ip_cons (b : Bool) (bs : List Bool) :
    lebs2ip (b :: bs) = b.toNat + 2 * lebs2ip bs := rfl

/-- `LEBS2IP` inverts `I2LEBSP`, up to the number of bits kept. -/
theorem lebs2ip_i2lebsp (ℓ n : ℕ) : lebs2ip (i2lebsp ℓ n) = n % 2 ^ ℓ := by
  induction ℓ generalizing n with
  | zero => simp [i2lebsp, lebs2ip, Nat.mod_one]
  | succ ℓ ih =>
    rw [Nat.add_comm, i2lebsp_add]
    have h1 : i2lebsp 1 n = [n.testBit 0] := rfl
    rw [h1, List.singleton_append, lebs2ip_cons, ih, pow_one, Nat.pow_add, pow_one,
      Nat.mod_mul, Nat.testBit_zero]
    rcases Nat.mod_two_eq_zero_or_one n with h | h <;> simp [h]

/-- One step of `List.toChunks`: the first chunk, then the chunks of the rest. -/
private theorem toChunks_go {α : Type} (k : ℕ) (xs : List α) (acc₁ : Array α)
    (acc₂ : Array (List α)) (h : acc₁.size ≤ k + 1) :
    List.toChunks.go (k + 1) xs acc₁ acc₂ =
      acc₂.toList ++ (acc₁.toList ++ xs.take (k + 1 - acc₁.size)) ::
        List.toChunks (k + 1) (xs.drop (k + 1 - acc₁.size)) := by
  induction xs generalizing acc₁ acc₂ with
  | nil => simp [List.toChunks.go, List.toChunks]
  | cons x xs ih =>
    rw [List.toChunks.go]
    by_cases hs : acc₁.size = k + 1
    · have ih1 := ih ((Array.mkEmpty (k + 1)).push x) (acc₂.push acc₁.toList) (by simp)
      have ih2 := ih (#[x] : Array α) #[] (by simp)
      have hc : List.toChunks (k + 1) (x :: xs) = List.toChunks.go (k + 1) xs #[x] #[] := rfl
      simp only [hs, beq_self_eq_true, ite_true, ih1, Nat.sub_self, List.take_zero,
        List.append_nil, List.drop_zero, hc, ih2]
      simp
    · have hlt : acc₁.size < k + 1 := Nat.lt_of_le_of_ne h hs
      have ih1 := ih (acc₁.push x) acc₂ (by simpa using hlt)
      have hsub : k + 1 - acc₁.size = (k + 1 - (acc₁.size + 1)) + 1 := by omega
      simp only [beq_iff_eq, hs, ite_false, ih1]
      rw [hsub]
      simp

/-- The empty list has no chunks. -/
theorem toChunks_nil {α : Type} (n : ℕ) : List.toChunks n ([] : List α) = [] := by
  simp [List.toChunks]

/-- The chunks of a nonempty list: the first chunk, then the chunks of the rest. -/
theorem toChunks_cons {α : Type} (k : ℕ) (a : α) (as : List α) :
    List.toChunks (k + 1) (a :: as) =
      (a :: as.take k) :: List.toChunks (k + 1) (as.drop k) := by
  have hc : List.toChunks (k + 1) (a :: as) = List.toChunks.go (k + 1) as #[a] #[] := rfl
  rw [hc, toChunks_go k _ _ _ (by simp)]
  simp

/-- A nonempty list no longer than a chunk is one chunk. -/
theorem toChunks_short {α : Type} (k : ℕ) (a : α) (as : List α) (h : as.length ≤ k) :
    List.toChunks (k + 1) (a :: as) = [a :: as] := by
  rw [toChunks_cons, List.take_of_length_le h, List.drop_of_length_le h, toChunks_nil]

/-- The chunks of a list that begins with a whole chunk. -/
theorem toChunks_append {α : Type} (k : ℕ) (as bs : List α) (h : as.length = k + 1) :
    List.toChunks (k + 1) (as ++ bs) = as :: List.toChunks (k + 1) bs := by
  obtain _ | ⟨a, as⟩ := as
  · simp at h
  · have hl : as.length = k := by simpa using h
    rw [List.cons_append, toChunks_cons]
    simp [← hl]

/-- The empty message has no chunks. -/
theorem chunks_nil : chunks [] = [] := by
  simp [chunks, toChunks_nil]

/-- The chunks of a message that begins with a whole 10-bit word. -/
theorem chunks_append_word (as bs : List Bool) (h : as.length = 10) :
    chunks (as ++ bs) = lebs2ip as :: chunks bs := by
  simp only [chunks]
  rw [toChunks_append 9 as bs h, List.map_cons]

/-- The chunks of a concatenation, when the first part is a whole number of words. -/
theorem chunks_append (n : ℕ) : ∀ (as bs : List Bool), as.length = 10 * n →
    chunks (as ++ bs) = chunks as ++ chunks bs := by
  induction n with
  | zero =>
    intro as bs h
    obtain rfl : as = [] := List.length_eq_zero_iff.1 (by simpa using h)
    simp [chunks, List.toChunks]
  | succ n ih =>
    intro as bs h
    have h1 : (as.take 10).length = 10 := by simp [h]
    have h2 : (as.drop 10).length = 10 * n := by simp [h]; omega
    have e : as = as.take 10 ++ as.drop 10 := (List.take_append_drop 10 as).symm
    rw [e, List.append_assoc, chunks_append_word _ _ h1, chunks_append_word _ _ h1,
      ih _ _ h2, List.cons_append]

/-- The chunks of at most ten bits of a number are one word. -/
theorem chunks_i2lebsp_short (n : ℕ) (h0 : 0 < n) (h10 : n ≤ 10) (x : ℕ) :
    chunks (i2lebsp n x) = [x % 2 ^ n] := by
  have hl := i2lebsp_length n x
  cases hbs : i2lebsp n x with
  | nil => rw [hbs] at hl; simp at hl; omega
  | cons a as =>
    rw [hbs] at hl
    simp only [chunks]
    rw [toChunks_short 9 a as (by simp at hl; omega), List.map_singleton, ← hbs,
      lebs2ip_i2lebsp]

end Halo2.Gadgets.Sinsemilla
