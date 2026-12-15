module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Sinsemilla.Spec
import all Batteries.Data.List.Basic  -- for unfolding `List.toChunks.go`

/-!
# Sinsemilla `hash_to_point`: words, bits, and chunks

Lemmas for the proofs of `sound` and of `complete` of
`Halo2.Gadgets.Sinsemilla.HashToPoint` that concern no cell: the value `wordsValue`
of a sequence of 10-bit words, the bit strings `i2lebsp` and `lebs2ip` of the
specification, and the `chunks` of a bit string that is a concatenation of whole
words.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## Bits and chunks -/

/-- The value of a sequence of 10-bit words, least significant first. -/
def wordsValue (ws : List ℕ) : ℕ := ws.foldr (fun w n => w + 2 ^ 10 * n) 0

@[simp] theorem wordsValue_nil : wordsValue [] = 0 := rfl

@[simp] theorem wordsValue_cons (w : ℕ) (ws : List ℕ) :
    wordsValue (w :: ws) = w + 2 ^ 10 * wordsValue ws := rfl

/-- The value of a concatenation of word sequences. -/
theorem wordsValue_append (as bs : List ℕ) :
    wordsValue (as ++ bs) = wordsValue as + 2 ^ (10 * as.length) * wordsValue bs := by
  induction as with
  | nil => simp
  | cons a as ih =>
    rw [List.cons_append, wordsValue_cons, ih, wordsValue_cons, List.length_cons,
      Nat.mul_succ, Nat.pow_add]
    ring

/-- A sequence of `n` 10-bit words has a value less than `2^(10 n)`. -/
theorem wordsValue_lt {ws : List ℕ} (h : ∀ w ∈ ws, w < 2 ^ 10) :
    wordsValue ws < 2 ^ (10 * ws.length) := by
  induction ws with
  | nil => simp
  | cons a as ih =>
    have ha := h a (List.mem_cons_self ..)
    have ih := ih fun w hw => h w (List.mem_cons_of_mem _ hw)
    rw [wordsValue_cons, List.length_cons, Nat.mul_succ, Nat.pow_add, Nat.mul_comm _ (2 ^ 10)]
    calc a + 2 ^ 10 * wordsValue as < 2 ^ 10 + 2 ^ 10 * wordsValue as := by omega
      _ = 2 ^ 10 * (wordsValue as + 1) := by ring
      _ ≤ 2 ^ 10 * 2 ^ (10 * as.length) := Nat.mul_le_mul_left _ ih

/-- A sequence of words without its `i` lowest words has the value of the whole
divided by `2^(10 i)`. -/
theorem wordsValue_drop {ws : List ℕ} (h : ∀ w ∈ ws, w < 2 ^ 10) {i : ℕ}
    (hi : i ≤ ws.length) : wordsValue (ws.drop i) = wordsValue ws / 2 ^ (10 * i) := by
  have e := wordsValue_append (ws.take i) (ws.drop i)
  have hlt := wordsValue_lt (ws := ws.take i) fun w hw => h w (List.mem_of_mem_take hw)
  rw [List.take_append_drop, List.length_take, Nat.min_eq_left hi] at e
  rw [List.length_take, Nat.min_eq_left hi] at hlt
  rw [e, Nat.add_mul_div_left _ _ (Nat.pow_pos (by decide)), Nat.div_eq_of_lt hlt,
    Nat.zero_add]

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

/-- The chunks of the bits of a value are its 10-bit words. -/
theorem chunks_i2lebsp_wordsValue {ws : List ℕ} (h : ∀ w ∈ ws, w < 2 ^ 10) :
    chunks (i2lebsp (10 * ws.length) (wordsValue ws)) = ws := by
  induction ws with
  | nil => simp [chunks, i2lebsp, List.toChunks]
  | cons a as ih =>
    have ha := h a (List.mem_cons_self ..)
    have ih := ih fun w hw => h w (List.mem_cons_of_mem _ hw)
    have hdiv : (a + 2 ^ 10 * wordsValue as) / 2 ^ 10 = wordsValue as := by omega
    have hmod : (a + 2 ^ 10 * wordsValue as) % 2 ^ 10 = a := by omega
    rw [List.length_cons, Nat.mul_succ, Nat.add_comm, i2lebsp_add, wordsValue_cons,
      chunks_append_word _ _ (i2lebsp_length ..), lebs2ip_i2lebsp, hdiv, hmod, ih]

/-- The chunks of the `10 n` low bits of an integer are its `n` lowest words. -/
theorem chunks_i2lebsp : ∀ (n N : ℕ),
    chunks (i2lebsp (10 * n) N) = (List.range n).map fun i => N / 2 ^ (10 * i) % 2 ^ 10
  | 0, N => by
    have e : i2lebsp (10 * 0) N = [] := rfl
    rw [e, chunks_nil]
    rfl
  | n + 1, N => by
    have ih := chunks_i2lebsp n (N / 2 ^ 10)
    rw [Nat.mul_succ, Nat.add_comm, i2lebsp_add, chunks_append_word _ _ (i2lebsp_length ..),
      lebs2ip_i2lebsp, ih, List.range_succ_eq_map, List.map_cons, List.map_map]
    refine congrArg₂ List.cons ?_ (List.map_congr_left fun i _ => ?_)
    · rw [Nat.mul_zero, Nat.pow_zero, Nat.div_one]
    · show N / 2 ^ 10 / 2 ^ (10 * i) % 2 ^ 10 = N / 2 ^ (10 * (i + 1)) % 2 ^ 10
      rw [Nat.div_div_eq_div_mul, ← Nat.pow_add, Nat.mul_succ, Nat.add_comm]

end Halo2.Gadgets.Sinsemilla
