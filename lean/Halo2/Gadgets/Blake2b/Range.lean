module

public import Halo2.Gadgets.Blake2b.Spec
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# BLAKE2b-512: the range of its words

Every word of a chaining value of BLAKE2b is below `2^64` (`state_lt`), so a hash is an
integer below `2^512` (`blake2b512_lt`), with eight 64-bit limbs. A proof that the cells
of an honest BLAKE2b region satisfy its gates takes this of the words that the region
holds.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake2b

/-- A sum of 64-bit words is below `2^64`. -/
theorem add_lt (a b : ℕ) : add a b < 2 ^ 64 := Nat.mod_lt _ (by norm_num)

/-- A rotation of a 64-bit word is below `2^64`. -/
theorem rotr_lt (n w : ℕ) : rotr n w < 2 ^ 64 := Nat.mod_lt _ (by norm_num)

/-- A word of the working vector after `G` is below `2^64`, if `G` sets it or it was:
`P` holds of the words that were. -/
theorem g_lt {v : Vector ℕ 16} {P : Fin 16 → Prop} (hv : ∀ j : Fin 16, P j → v[j] < 2 ^ 64)
    (a b c d : Fin 16) (x y : ℕ) (j : Fin 16) (h : P j ∨ a = j ∨ b = j ∨ c = j ∨ d = j) :
    (g v a b c d x y)[j] < 2 ^ 64 := by
  have hv' := hv j
  simp only [g, Fin.getElem_fin, Vector.getElem_set, Fin.val_inj] at hv' ⊢
  split_ifs
  all_goals first
    | exact rotr_lt _ _
    | exact add_lt _ _
    | (rcases h with h | h | h | h | h <;> first | exact hv' h | contradiction)

/-- Every word of the working vector after a round is below `2^64`. -/
theorem round_lt (m : Vector ℕ 16) (s : Vector (Fin 16) 16) (v : Vector ℕ 16) (j : Fin 16) :
    (round m s v)[j] < 2 ^ 64 := by
  have h0 : ∀ j : Fin 16, False → v[j] < 2 ^ 64 := fun _ h => h.elim
  have h1 := g_lt h0 0 4 8 12 m[s[0]] m[s[1]]
  have h2 := g_lt h1 1 5 9 13 m[s[2]] m[s[3]]
  have h3 := g_lt h2 2 6 10 14 m[s[4]] m[s[5]]
  have h4 := g_lt h3 3 7 11 15 m[s[6]] m[s[7]]
  have h5 := g_lt h4 0 5 10 15 m[s[8]] m[s[9]]
  have h6 := g_lt h5 1 6 11 12 m[s[10]] m[s[11]]
  have h7 := g_lt h6 2 7 8 13 m[s[12]] m[s[13]]
  have h8 := g_lt h7 3 4 9 14 m[s[14]] m[s[15]]
  exact h8 j (by revert j; decide)

/-- Every word of the working vector after at least one round is below `2^64`. -/
theorem rounds_lt (m : Vector ℕ 16) (f : Fin 12 → Vector (Fin 16) 16) (l : List (Fin 12)) :
    ∀ v : Vector ℕ 16, (l ≠ [] ∨ ∀ j : Fin 16, v[j] < 2 ^ 64) →
      ∀ j : Fin 16, (l.foldl (fun v i => round m (f i) v) v)[j] < 2 ^ 64 := by
  induction l with
  | nil =>
    intro v h
    rcases h with h | h
    · exact absurd rfl h
    · exact h
  | cons i l ih =>
    intro v _
    rw [List.foldl_cons]
    exact ih _ (Or.inr (round_lt m (f i) v))

/-- Every word of a chaining value after a compression is below `2^64`, if every word
of the chaining value before it is. -/
theorem compress_lt {h : Vector ℕ 8} (hh : ∀ i : Fin 8, h[i] < 2 ^ 64) (m : Vector ℕ 16)
    (t : ℕ) (last : Bool) (i : Fin 8) : (compress h m t last)[i] < 2 ^ 64 := by
  simp only [compress, Fin.getElem_fin, Vector.getElem_ofFn]
  have hv := rounds_lt m (fun k => sigma[k.val % 10]) (List.finRange 12)
    #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
       iv[4] ^^^ (t % 2 ^ 64), iv[5] ^^^ (t / 2 ^ 64 % 2 ^ 64),
       if last then iv[6] ^^^ (2 ^ 64 - 1) else iv[6], iv[7]]
    (Or.inl (by simp [List.finRange_succ]))
  exact Nat.xor_lt_two_pow
    (Nat.xor_lt_two_pow (hh i) (hv ⟨i.val, by omega⟩)) (hv ⟨i.val + 8, by omega⟩)

/-- Every word of the initialization vector is below `2^64`. -/
theorem iv_lt : ∀ i : Fin 8, iv[i] < 2 ^ 64 := by decide

/-- Every word of the initial chaining value is below `2^64`. -/
theorem initial_lt (personal : List Bool) (i : Fin 8) : (initial personal)[i] < 2 ^ 64 := by
  have h6 := lebs2ip_lt (personal.take 64) 64 (by simp)
  have h7 := lebs2ip_lt ((personal.drop 64).take 64) 64 (by simp)
  fin_cases i
  · exact Nat.xor_lt_two_pow (iv_lt 0) (by decide)
  · exact iv_lt 1
  · exact iv_lt 2
  · exact iv_lt 3
  · exact iv_lt 4
  · exact iv_lt 5
  · exact Nat.xor_lt_two_pow (iv_lt 6) h6
  · exact Nat.xor_lt_two_pow (iv_lt 7) h7

/-- A fold of compressions keeps every word of the chaining value below `2^64`. -/
theorem fold_lt (f : Vector ℕ 8 → ℕ → Vector ℕ 8)
    (hf : ∀ h k, (∀ i : Fin 8, h[i] < 2 ^ 64) → ∀ i : Fin 8, (f h k)[i] < 2 ^ 64)
    (l : List ℕ) : ∀ h : Vector ℕ 8, (∀ i : Fin 8, h[i] < 2 ^ 64) →
      ∀ i : Fin 8, (l.foldl f h)[i] < 2 ^ 64 := by
  induction l with
  | nil => exact fun _ hh => hh
  | cons k l ih => exact fun h hh => ih _ (hf h k hh)

/-- Every word of the chaining value after a message is below `2^64`. -/
theorem state_lt (personal message : List Bool) (i : Fin 8) :
    (state personal message)[i] < 2 ^ 64 := by
  unfold state
  refine fold_lt _ (fun h k hh i => ?_) _ _ (initial_lt personal) i
  split_ifs
  · exact compress_lt hh _ _ _ i
  · exact compress_lt hh _ _ _ i

set_option exponentiation.threshold 512 in
/-- A BLAKE2b-512 hash is below `2^512`. -/
theorem blake2b512_lt (personal message : List Bool) :
    blake2b512 personal message < 2 ^ 512 := by
  have h := words_lt (B := 2 ^ 64) _ (state_lt personal message) (List.finRange 8)
  rw [List.length_finRange, ← pow_mul] at h
  exact h

end Halo2.Gadgets.Blake2b
