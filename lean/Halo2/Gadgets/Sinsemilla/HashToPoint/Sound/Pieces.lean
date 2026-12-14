module

public import Halo2.Gadgets.Ecc.Basic
public import Halo2.Gadgets.Utilities.Range
public import Halo2.Gadgets.Sinsemilla.Spec
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words

/-!
# Sinsemilla `hash_to_point`: the message pieces and their running sums

Lemmas for the proof of `Halo2.Gadgets.Sinsemilla.HashToPoint.sound` and of
`Contract.canonical`. `wordsValue` is the value of a sequence of 10-bit words, least
significant first, and `chunks_i2lebsp_wordsValue` says that the bits of the value
chunk into the words. `runningSum_value` and `runningSum_cells` say what the running
sum of one piece holds, `Pieces.chunks_message` that the pieces laid out on the rows
are integers whose bits chunk into the words that the rows look up, and
`forall₂_val`, `message_val`, and `runningSums_val` restate the message and the
running sums for pieces of at most 25 words, which hold only their own values.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla

open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The value of a sequence of words -/

/-- The value of a sequence of 10-bit words, least significant first. -/
def wordsValue (ws : List ℕ) : ℕ := ws.foldr (fun w n => w + 2 ^ 10 * n) 0

/-- No words have the value `0`. -/
@[simp] theorem wordsValue_nil : wordsValue [] = 0 := rfl

/-- The value of words is the first word plus `2^10` times the value of the rest. -/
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

/-- The chunks of the bits of a value are its 10-bit words. -/
theorem chunks_i2lebsp_wordsValue {ws : List ℕ} (h : ∀ w ∈ ws, w < 2 ^ 10) :
    chunks (i2lebsp (10 * ws.length) (wordsValue ws)) = ws := by
  induction ws with
  | nil => exact chunks_nil
  | cons a as ih =>
    have ha := h a (List.mem_cons_self ..)
    have ih := ih fun w hw => h w (List.mem_cons_of_mem _ hw)
    have hdiv : (a + 2 ^ 10 * wordsValue as) / 2 ^ 10 = wordsValue as := by omega
    have hmod : (a + 2 ^ 10 * wordsValue as) % 2 ^ 10 = a := by omega
    rw [List.length_cons, Nat.mul_succ, Nat.add_comm, i2lebsp_add, wordsValue_cons,
      chunks_append_word _ _ (i2lebsp_length ..), lebs2ip_i2lebsp, hdiv, hmod, ih]

end Halo2.Gadgets.Sinsemilla

namespace Halo2.Gadgets.Sinsemilla.HashToPoint
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla

/-! ## The running sum of a message piece -/

/-- A message piece of `d + 1` words on rows `s` to `s + d`, with running sum `z`:
the word of each row but the last is `z_i - 2^10 z_{i+1}`, and the word of the last
row is `z` itself. Then `z` on row `s` is the value of the words. -/
theorem runningSum_value (z m : ℕ → Fp) : ∀ (d s : ℕ),
    (∀ i, s ≤ i → i < s + d → m i = z i - z (i + 1) * 1024) → m (s + d) = z (s + d) →
    z s = ((wordsValue ((List.range' s (d + 1)).map fun i => (m i).val) : ℕ) : Fp) := by
  intro d
  induction d with
  | zero =>
    intro s _ hlast
    simp only [zero_add, List.range'_one, List.map_singleton, wordsValue_cons, wordsValue_nil,
      Nat.mul_zero, Nat.add_zero, ZMod.natCast_zmod_val]
    exact hlast.symm
  | succ d ih =>
    intro s hin hlast
    have ih := ih (s + 1) (fun i h1 h2 => hin i (by omega) (by omega))
      (by rw [Nat.add_assoc, Nat.add_comm 1 d]; exact hlast)
    rw [List.range'_succ, List.map_cons, wordsValue_cons]
    push_cast
    rw [ZMod.natCast_zmod_val, ← ih, hin s (Nat.le_refl s) (by omega)]
    ring

/-- The cells of the running sum of a message piece of `d + 1` words on rows `s` to
`s + d`: the cell of the `i`-th of those rows holds the value of the piece's words
divided by `2^(10 i)`, which is the piece without its `i` lowest words. -/
theorem runningSum_cells (z m : ℕ → Fp) (d s : ℕ)
    (hin : ∀ i, s ≤ i → i < s + d → m i = z i - z (i + 1) * 1024)
    (hlast : m (s + d) = z (s + d))
    (hv : ∀ i, s ≤ i → i < s + (d + 1) → (m i).val < 2 ^ 10) :
    (List.range' s (d + 1)).map z = (List.range (d + 1)).map fun i =>
      ((wordsValue ((List.range' s (d + 1)).map fun i => (m i).val) / 2 ^ (10 * i) : ℕ) :
        Fp) := by
  generalize hws : ((List.range' s (d + 1)).map fun i => (m i).val) = ws
  rw [List.range'_eq_map_range, List.map_map]
  apply List.map_congr_left
  intro i hi
  have hi := List.mem_range.1 hi
  have hz := runningSum_value z m (d - i) (s + i) (fun j h1 h2 => hin j (by omega) (by omega))
    (by rw [show s + i + (d - i) = s + d by omega]; exact hlast)
  have hw : ∀ w ∈ ((List.range' s (d + 1)).map fun i => (m i).val), w < 2 ^ 10 := by
    intro w hw
    obtain ⟨j, hj, rfl⟩ := List.mem_map.1 hw
    have := List.mem_range'_1.1 hj
    exact hv j this.1 this.2
  rw [← hws, ← wordsValue_drop hw (by simp; omega), ← List.map_drop, List.drop_range',
    show d + 1 - i = d - i + 1 by omega]
  simpa using hz

/-! ## The pieces of a message -/

/-- The pieces are integers of their numbers of words, the cells of their running
sums hold the running sums of those integers, and the chunks of their bits are the
words that the rows look up. -/
theorem Pieces.chunks_message {z m : ℕ → Fp} : ∀ (ps : List (Fp × ℕ)) (s : ℕ), Pieces z m s ps →
    (∀ i, s ≤ i → i < s + numWords ps → (m i).val < 2 ^ 10) →
    ∃ Ns : List ℕ,
      List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1) Ns ps ∧
      sumCells z s ps = runningSums Ns ps ∧
      chunks (message Ns ps) = (List.range' s (numWords ps)).map fun i => (m i).val := by
  intro ps
  induction ps with
  | nil =>
    intro s _ _
    exact ⟨[], List.Forall₂.nil, rfl,
      by simp [message, numWords, chunks_nil]⟩
  | cons pn ps ih =>
    obtain ⟨p, n⟩ := pn
    intro s h hv
    obtain ⟨hn, hp, hin, hlast, hrest⟩ := h
    have hnw : numWords ((p, n) :: ps) = n + numWords ps := by simp [numWords]
    obtain ⟨Ns, hNs, hzs, hch⟩ :=
      ih (s + n) hrest (fun i h1 h2 => hv i (by omega) (by rw [hnw]; omega))
    obtain ⟨d, rfl⟩ : ∃ d, n = d + 1 := ⟨n - 1, by omega⟩
    have hz := runningSum_value z m d s (fun i h1 h2 => hin i h1 (by omega))
      (by simpa using hlast)
    have hcells := runningSum_cells z m d s (fun i h1 h2 => hin i h1 (by omega))
      (by simpa using hlast) (fun i h1 h2 => hv i h1 (by rw [hnw]; omega))
    generalize hws : ((List.range' s (d + 1)).map fun i => (m i).val) = ws at hz hcells
    have hwlt : ∀ w ∈ ws, w < 2 ^ 10 := by
      intro w hw
      rw [← hws] at hw
      obtain ⟨i, hi, rfl⟩ := List.mem_map.1 hw
      have := List.mem_range'_1.1 hi
      exact hv i this.1 (by rw [hnw]; omega)
    have hlen : ws.length = d + 1 := by simp [← hws]
    refine ⟨wordsValue ws :: Ns, List.Forall₂.cons ⟨?_, ?_⟩ hNs, ?_, ?_⟩
    · have := wordsValue_lt hwlt
      rwa [hlen] at this
    · rw [hp, hz]
    · have e : runningSums (wordsValue ws :: Ns) ((p, d + 1) :: ps) =
          ((List.range (d + 1)).map fun i => ((wordsValue ws / 2 ^ (10 * i) : ℕ) : Fp)) ::
            runningSums Ns ps := rfl
      rw [e, ← hcells, ← hzs]
      rfl
    · have e : message (wordsValue ws :: Ns) ((p, d + 1) :: ps) =
          i2lebsp (10 * (d + 1)) (wordsValue ws) ++ message Ns ps := by simp [message]
      have hc := chunks_i2lebsp_wordsValue hwlt
      rw [hlen] at hc
      rw [e, chunks_append (d + 1) _ _ (i2lebsp_length ..), hch, hc, hnw, ← hws,
        ← List.map_append]
      congr 1
      have := List.range'_append (s := s) (m := d + 1) (n := numWords ps) (step := 1)
      simp only [Nat.one_mul] at this
      exact this

/-! ## Pieces that hold their own values -/

/-- A piece of at most 25 words holds only one integer of that many words: its
value. -/
theorem forall₂_val : ∀ (pieces : List (Fp × ℕ)) (Ns : List ℕ),
    List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1) Ns pieces →
    (∀ p ∈ pieces, p.2 ≤ 25) →
    Ns = pieces.map (fun p => p.1.val) ∧ ∀ p ∈ pieces, p.1.val < 2 ^ (10 * p.2)
  | [], _, h, _ => by cases h; simp
  | pc :: ps, _, h, hn => by
    cases h with
    | cons hd tl =>
      obtain ⟨ih1, ih2⟩ := forall₂_val ps _ tl (fun p hp => hn p (List.mem_cons_of_mem _ hp))
      have hp := hn pc (List.mem_cons_self ..)
      have hlt : (2 : ℕ) ^ (10 * pc.2) ≤ 2 ^ 250 := Nat.pow_le_pow_right (by decide) (by omega)
      have hval := ZMod.val_natCast_of_lt (n := p)
        (Nat.lt_of_lt_of_le hd.1 (Nat.le_trans hlt (by norm_num [p])))
      rw [hd.2] at hval
      refine ⟨by rw [ih1, List.map_cons, hval], ?_⟩
      intro p' hp'
      rcases List.mem_cons.1 hp' with rfl | h'
      · rw [hval]; exact hd.1
      · exact ih2 p' h'

/-- The message of pieces that hold their own values. -/
theorem message_val (pieces : List (Fp × ℕ)) :
    message (pieces.map fun p => p.1.val) pieces =
      pieces.flatMap fun p => i2lebsp (10 * p.2) p.1.val := by
  induction pieces with
  | nil => rfl
  | cons p ps ih =>
    have e : message ((p :: ps).map fun p => p.1.val) (p :: ps) =
        i2lebsp (10 * p.2) p.1.val ++ message (ps.map fun p => p.1.val) ps := by
      simp [message]
    rw [e, ih, List.flatMap_cons]

/-- The running sums of pieces that hold their own values. -/
theorem runningSums_val (pieces : List (Fp × ℕ)) :
    runningSums (pieces.map fun p => p.1.val) pieces =
      pieces.map fun p => (List.range p.2).map fun i => ((p.1.val / 2 ^ (10 * i) : ℕ) : Fp) := by
  induction pieces with
  | nil => rfl
  | cons p ps ih =>
    have e : runningSums ((p :: ps).map fun p => p.1.val) (p :: ps) =
        ((List.range p.2).map fun i => ((p.1.val / 2 ^ (10 * i) : ℕ) : Fp)) ::
          runningSums (ps.map fun p => p.1.val) ps := rfl
    rw [e, ih, List.map_cons]

end Halo2.Gadgets.Sinsemilla.HashToPoint
