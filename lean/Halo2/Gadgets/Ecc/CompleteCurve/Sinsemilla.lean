module

public import Halo2.Gadgets.Ecc.CompleteCurve
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Words

/-!
# Sinsemilla with distinct `x`-coordinates

The Sinsemilla instructions of `CompleteCurveConfig`
(`halo2_gadgets/src/ecc/chip/complete_curve.rs`), each as the constraints it lays out
and the contract they establish. They take the message and the randomness as bits
that the reduction chip has checked.

- `SinsemillaHash` is `sinsemilla_hash`. One region for each ten bits of the message
  packs them into a symbol under the gate `pack Sinsemilla symbol`, and looks the
  symbol up in the table of generators beside the coordinates of its generator. One
  region then adds, for each symbol, the generator to the accumulator and the
  accumulator to that sum, each with the gate `incomplete addition`.
- `Blind` is `blind`: the sum of a point and a multiple of the randomness base, by
  `multiply` and complete addition.
- `SinsemillaCommit` is `sinsemilla_commit`: `sinsemilla_hash`, then `blind`.

The gate `incomplete addition` alone says nothing when its operands are equal. The
additions region therefore keeps a running product of the differences of the
`x`-coordinates of the operands of every addition, under the gate
`Sinsemilla addend differences`, and the gate `Sinsemilla differences are nonzero`
gives the last product an inverse. No operand is then the other or its opposite, so
every addition is one that `⸭` defines.

What `sinsemilla_hash` establishes is therefore not conditional on the hash:
`SinsemillaHashToPoint` of the message is a point, and the output cells hold it
(`SinsemillaHash.sound`). A message whose hash is `⊥` has no satisfying witness, and
the cells that the chip assigns for any other message satisfy the constraints
(`SinsemillaHash.complete`).

With no message bits, `sinsemilla_hash` assigns `Q` as a constant.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

/-! ## The symbols of a message -/

/-- The integer of at most `w` bits, as a sum over `w` positions. -/
theorem lebs2ip_eq_sum : ∀ (L : List Bool) (w : ℕ), L.length ≤ w →
    lebs2ip L = ∑ j ∈ Finset.range w, (L.getD j false).toNat * 2 ^ j
  | [], w, _ => by simp [lebs2ip]
  | a :: L, 0, h => by simp at h
  | a :: L, w + 1, h => by
    have e : lebs2ip (a :: L) = a.toNat + 2 * lebs2ip L := rfl
    rw [e, lebs2ip_eq_sum L w (by simpa using h), Finset.sum_range_succ', Finset.mul_sum]
    simp only [List.getD_cons_succ, List.getD_cons_zero, pow_zero, mul_one, pow_succ]
    rw [add_comm]
    congr 1
    exact Finset.sum_congr rfl fun j _ => by ring

/-- Symbol `i` of a message: the integer of its bits `10 * i` to `10 * i + 9`, with
zero for a bit past the end. -/
def symbol (M : List Bool) (i : ℕ) : ℕ :=
  ∑ j ∈ Finset.range 10, (M.getD (10 * i + j) false).toNat * 2 ^ j

theorem symbol_lt (M : List Bool) (i : ℕ) : symbol M i < 2 ^ 10 :=
  Bits.ofBits_lt 10 fun j => M.getD (10 * i + j) false

/-- The chunks of a message are its symbols. -/
theorem chunks_eq_symbols (M : List Bool) :
    Sinsemilla.chunks M = (List.range ((M.length + 9) / 10)).map (symbol M) := by
  suffices h : ∀ (n : ℕ) (M : List Bool), M.length = n →
      Sinsemilla.chunks M = (List.range ((n + 9) / 10)).map (symbol M) from h _ M rfl
  intro n
  induction n using Nat.strong_induction_on with
  | _ n ih =>
    intro M hM
    obtain _ | ⟨a, as⟩ := M
    · subst hM
      simp [Sinsemilla.chunks_nil]
    · have hn : 0 < n := by
        rw [← hM]
        simp
      have hd := ih (n - 10) (by omega) ((a :: as).drop 10) (by
        simp only [List.length_cons] at hM
        simp only [List.drop_succ_cons, List.length_drop]
        omega)
      have ht : (a :: as).toChunks 10
          = (a :: as).take 10 :: ((a :: as).drop 10).toChunks 10 :=
        Sinsemilla.toChunks_cons 9 a as
      unfold Sinsemilla.chunks at hd ⊢
      rw [ht, List.map_cons, hd,
        show (n + 9) / 10 = (n - 10 + 9) / 10 + 1 by omega, List.range_succ_eq_map,
        List.map_cons, List.map_map]
      congr 1
      · rw [lebs2ip_eq_sum _ 10 (by simp)]
        refine Finset.sum_congr rfl fun j hj => ?_
        have hj' := Finset.mem_range.mp hj
        obtain _ | j := j
        · simp
        · have hj9 : j < 9 := by omega
          simp [List.getD_eq_getElem?_getD, hj9]
      · refine List.map_congr_left fun i _ => ?_
        simp only [Function.comp, symbol, List.getD_eq_getElem?_getD, List.drop_succ_cons,
          List.getElem?_drop]
        refine Finset.sum_congr rfl fun x _ => ?_
        rw [show 10 * i.succ + x = 9 + (10 * i + x) + 1 by omega, List.getElem?_cons_succ]

namespace SinsemillaHash

/-- The table holds the Sinsemilla generators `S`: every row whose tag is `1` is
`(1, j, x, y)` for a 10-bit `j`, with `(x, y)` the coordinates of `S(j)`, which is not
the identity. -/
structure GeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp × Fp)) : Prop where
  row : ∀ t ∈ T, t.1 = 1 → ∃ j : ℕ, j < 2 ^ 10 ∧ t = (1, (j : Fp), coords (S j)) ∧ S j ≠ 0

/-- An incomplete addition that `⸭` defines. -/
theorem incompleteAdd_of_ne {P Q : Point} (hP : P ≠ 0) (hQ : Q ≠ 0) (h1 : P ≠ Q)
    (h2 : P ≠ -Q) : incompleteAdd (some P) (some Q) = some (P + Q) := by
  simp [incompleteAdd, hP, hQ, h1, h2]

/-- Points whose `x`-coordinates differ are neither equal nor opposite. -/
theorem ne_of_fst_ne {P Q : Point} (h : (coords P).1 ≠ (coords Q).1) : P ≠ Q ∧ P ≠ -Q :=
  ⟨fun e => h (by rw [e]), fun e => h (by rw [e, coords_neg])⟩

/-- No factor of a running product whose last value is not zero is zero. -/
theorem factor_ne_zero {c : ℕ} {d a : ℕ → Fp} (chain : ∀ i < c, d (i + 1) - d i * a i = 0)
    (hc : d c ≠ 0) : ∀ i < c, a i ≠ 0 := by
  have key : ∀ t ≤ c, d (c - t) ≠ 0 := by
    intro t
    induction t with
    | zero =>
      intro _
      simpa using hc
    | succ t ih =>
      intro ht
      have h := ih (by omega)
      obtain ⟨i, hi⟩ : ∃ i, i = c - (t + 1) := ⟨_, rfl⟩
      rw [show c - t = i + 1 by omega, sub_eq_zero.mp (chain i (by omega))] at h
      rw [← hi]
      exact left_ne_zero_of_mul h
  intro i hi
  have h := key (c - (i + 1)) (by omega)
  rw [show c - (c - (i + 1)) = i + 1 by omega, sub_eq_zero.mp (chain i hi)] at h
  exact right_ne_zero_of_mul h

/-- The additions of `c` symbols, from an accumulator that holds a point other than
the identity: the fold of `SinsemillaHashToPoint` over the symbols is a point, and
the last accumulator holds it. -/
theorem fold_sound (S : ℕ → Point) : ∀ (c : ℕ) (f : ℕ → ℕ) (gen acc sum : ℕ → Fp × Fp)
    (A : Point), A ≠ 0 → acc 0 = coords A →
    (∀ i < c, gen i = coords (S (f i)) ∧ S (f i) ≠ 0) →
    (∀ i < c, AddIncomplete.Constraints (gen i) (acc i) (sum i)) →
    (∀ i < c, AddIncomplete.Constraints (acc i) (sum i) (acc (i + 1))) →
    (∀ i < c, (gen i).1 ≠ (acc i).1 ∧ (acc i).1 ≠ (sum i).1) →
    ∃ P : Point, ((List.range c).map f).foldl
        (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) (some A) = some P ∧
      acc c = coords P ∧ P ≠ 0
  | 0, f, gen, acc, sum, A, hA, h0, _, _, _, _ => ⟨A, by simp, h0, hA⟩
  | c + 1, f, gen, acc, sum, A, hA, h0, hg, h1, h2, hd => by
    obtain ⟨hgen, hG⟩ := hg 0 (by omega)
    obtain ⟨d1, d2⟩ := hd 0 (by omega)
    rw [hgen, h0] at d1
    obtain ⟨n1, n2⟩ := ne_of_fst_ne d1
    obtain ⟨hs, hs0⟩ := (AddIncomplete.sound (h1 0 (by omega))).of_ne hG hA hgen h0 n1
    rw [h0, hs] at d2
    obtain ⟨n3, n4⟩ := ne_of_fst_ne d2
    obtain ⟨ha, ha0⟩ := (AddIncomplete.sound (h2 0 (by omega))).of_ne hA hs0 h0 hs n3
    have e1 : incompleteAdd (some A) (some (S (f 0))) = some (A + S (f 0)) :=
      incompleteAdd_of_ne hA hG (Ne.symm n1) fun e => n2 (by rw [e, neg_neg])
    have e2 : incompleteAdd (some (A + S (f 0))) (some A) = some (A + S (f 0) + A) :=
      incompleteAdd_of_ne (by rwa [add_comm]) hA (fun e => n3 (by rw [add_comm (S (f 0)), e]))
        fun e => n4 (by rw [add_comm (S (f 0)), e, neg_neg])
    have eA : A + (S (f 0) + A) = A + S (f 0) + A := by abel
    rw [eA] at ha ha0
    simp only [List.range_succ_eq_map, List.map_cons, List.map_map, List.foldl_cons, e1, e2]
    exact fold_sound S c (f ∘ Nat.succ) (fun i => gen (i + 1)) (fun i => acc (i + 1))
      (fun i => sum (i + 1)) _ ha0 ha (fun i hi => hg (i + 1) (by omega))
      (fun i hi => h1 (i + 1) (by omega)) (fun i hi => h2 (i + 1) (by omega))
      (fun i hi => hd (i + 1) (by omega))

/-- The bit cell at position `j` of symbol `i`, for `n` bit cells: the cell of bit
`10 * i + j`, or zero past the last bit. -/
def symbolBit (n : ℕ) (bit : ℕ → Fp) (i j : ℕ) : Fp :=
  if 10 * i + j < n then bit (10 * i + j) else 0

theorem symbolBit_eq {n : ℕ} {bit : ℕ → Fp} {M : List Bool} (hM : M.length = n)
    (hb : ∀ i < n, bit i = (((M.getD i false).toNat : ℕ) : Fp)) (i j : ℕ) :
    symbolBit n bit i j = (((M.getD (10 * i + j) false).toNat : ℕ) : Fp) := by
  unfold symbolBit
  split_ifs with hlt
  · exact hb _ hlt
  · have hlen : M.length ≤ 10 * i + j := by omega
    simp [List.getD_eq_getElem?_getD, List.getElem?_eq_none hlen]

theorem symbol_cast (M : List Bool) (i : ℕ) :
    ((symbol M i : ℕ) : Fp)
      = ∑ j ∈ Finset.range 10,
          (((M.getD (10 * i + j) false).toNat : ℕ) : Fp) * ((2 ^ j : ℕ) : Fp) := by
  unfold symbol
  push_cast
  rfl

/-- The constraints of `sinsemilla_hash` over `c` symbols, for the table `T` of
generators and the initial point `Q`. For symbol `i`, `k i` are its ten bit cells,
`word i` the cell of the symbol, and `gen i` the cells of its generator. In the
additions region, `acc i` are the cells of the accumulator before symbol `i`, `sum i`
those of the sum of the generator and the accumulator, and `d i` the product of the
differences before symbol `i`. `inv` is the inverse of the last product. The result
is `acc c`. -/
structure Constraints (T : List (Fp × Fp × Fp × Fp)) (Q : Point) (c : ℕ) (k : ℕ → ℕ → Fp)
    (word : ℕ → Fp) (gen acc sum : ℕ → Fp × Fp) (d : ℕ → Fp) (inv : Fp) : Prop where
  init : acc 0 = coords Q
  pack : ∀ i < c, word i - ∑ j ∈ Finset.range 10, k i j * ((2 ^ j : ℕ) : Fp) = 0
  lookup : ∀ i < c, (1, word i, gen i) ∈ T
  first : ∀ i < c, AddIncomplete.Constraints (gen i) (acc i) (sum i)
  second : ∀ i < c, AddIncomplete.Constraints (acc i) (sum i) (acc (i + 1))
  product : d 0 = 1
  differences : ∀ i < c,
    d (i + 1) - d i * ((gen i).1 - (acc i).1) * ((acc i).1 - (sum i).1) = 0
  nonzero : d c * inv - 1 = 0

/-- What `sinsemilla_hash` provides for the generators `S` and `Q`, over `n` bit cells
and the cells of the result: when the bit cells hold the message `M`,
`SinsemillaHashToPoint` of `M` is a point, the result holds it, and it is not the
identity. -/
def Contract (n : ℕ) (S : ℕ → Point) (Q : Point) (bit : ℕ → Fp) (result : Fp × Fp) : Prop :=
  ∀ M : List Bool, M.length = n → (∀ i < n, bit i = (((M.getD i false).toNat : ℕ) : Fp)) →
    ∃ P : Point, Sinsemilla.hashToPoint S Q M = some P ∧ result = coords P ∧ P ≠ 0

/-- `sinsemilla_hash` over `n` bits, when the table holds the generators `S` and `Q`
is not the identity. -/
theorem sound {S : ℕ → Point} {T : List (Fp × Fp × Fp × Fp)} {Q : Point} {n : ℕ}
    {bit word : ℕ → Fp} {gen acc sum : ℕ → Fp × Fp} {d : ℕ → Fp} {inv : Fp}
    (tbl : GeneratorTable S T) (hQ : Q ≠ 0)
    (h : Constraints T Q ((n + 9) / 10) (symbolBit n bit) word gen acc sum d inv) :
    Contract n S Q bit (acc ((n + 9) / 10)) := by
  intro M hM hb
  have hp : 2 ^ 10 < p := by
    unfold p
    norm_num
  have hword : ∀ i < (n + 9) / 10, word i = ((symbol M i : ℕ) : Fp) := by
    intro i hi
    rw [sub_eq_zero.mp (h.pack i hi), symbol_cast]
    exact Finset.sum_congr rfl fun j _ => by rw [symbolBit_eq hM hb]
  have hgen : ∀ i < (n + 9) / 10, gen i = coords (S (symbol M i)) ∧ S (symbol M i) ≠ 0 := by
    intro i hi
    obtain ⟨j, hj, e, hS⟩ := tbl.row _ (h.lookup i hi) rfl
    have e1 : word i = (j : Fp) := congrArg (fun t => t.2.1) e
    have e2 : gen i = coords (S j) := congrArg (fun t => t.2.2) e
    have ej : symbol M i = j := natCast_inj_of_lt (lt_trans (symbol_lt M i) hp)
      (lt_trans hj hp) (by rw [← hword i hi, e1])
    rw [ej]
    exact ⟨e2, hS⟩
  have hdc : d ((n + 9) / 10) ≠ 0 := fun e => by
    have h1 := h.nonzero
    rw [e, zero_mul, zero_sub, neg_eq_zero] at h1
    exact one_ne_zero h1
  have hdist : ∀ i < (n + 9) / 10, (gen i).1 ≠ (acc i).1 ∧ (acc i).1 ≠ (sum i).1 := by
    intro i hi
    have hf := factor_ne_zero (a := fun i => ((gen i).1 - (acc i).1) * ((acc i).1 - (sum i).1))
      (fun i hi => by rw [← mul_assoc]; exact h.differences i hi) hdc i hi
    obtain ⟨f1, f2⟩ := mul_ne_zero_iff.mp hf
    exact ⟨sub_ne_zero.mp f1, sub_ne_zero.mp f2⟩
  obtain ⟨P, hf, hP, hP0⟩ := fold_sound S _ (symbol M) gen acc sum Q hQ h.init hgen h.first
    h.second hdist
  refine ⟨P, ?_, hP, hP0⟩
  unfold Sinsemilla.hashToPoint
  rw [chunks_eq_symbols, hM]
  exact hf

/-- The table holds every Sinsemilla generator `S`: for each 10-bit `j`, the row
`(1, j, x, y)` with `(x, y)` the coordinates of `S(j)`. -/
def FullGeneratorTable (S : ℕ → Point) (T : List (Fp × Fp × Fp × Fp)) : Prop :=
  ∀ j : ℕ, j < 2 ^ 10 → (1, (j : Fp), coords (S j)) ∈ T

theorem incompleteAdd_some (P Q : Point) : incompleteAdd (some P) (some Q)
    = if P = 0 ∨ Q = 0 ∨ P = Q ∨ P = -Q then none else some (P + Q) := rfl

theorem incompleteAdd_none (a : Option Point) : incompleteAdd none a = none := rfl

/-- A fold of `SinsemillaHashToPoint` from `⊥` is `⊥`. -/
theorem foldl_none (S : ℕ → Point) (l : List ℕ) :
    l.foldl (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) none = none := by
  induction l with
  | nil => rfl
  | cons m l ih => simpa [incompleteAdd] using ih

/-- Cells of the additions region for `c` symbols whose fold is a point, from any
accumulator and any product that is not zero. -/
theorem fold_complete (S : ℕ → Point) : ∀ (c : ℕ) (f : ℕ → ℕ) (A P : Point) (d0 : Fp),
    d0 ≠ 0 →
    ((List.range c).map f).foldl
      (fun a m => incompleteAdd (incompleteAdd a (some (S m))) a) (some A) = some P →
    ∃ (acc sum : ℕ → Fp × Fp) (d : ℕ → Fp), acc 0 = coords A ∧ d 0 = d0 ∧ d c ≠ 0 ∧
      acc c = coords P ∧
      (∀ i < c, AddIncomplete.Constraints (coords (S (f i))) (acc i) (sum i)) ∧
      (∀ i < c, AddIncomplete.Constraints (acc i) (sum i) (acc (i + 1))) ∧
      ∀ i < c, d (i + 1)
        - d i * ((coords (S (f i))).1 - (acc i).1) * ((acc i).1 - (sum i).1) = 0
  | 0, f, A, P, d0, hd0, h => by
    have e : A = P := by simpa using h
    exact ⟨fun _ => coords A, fun _ => (0, 0), fun _ => d0, rfl, rfl, hd0, by rw [e],
      fun i hi => absurd hi (by omega), fun i hi => absurd hi (by omega),
      fun i hi => absurd hi (by omega)⟩
  | c + 1, f, A, P, d0, hd0, h => by
    simp only [List.range_succ_eq_map, List.map_cons, List.map_map, List.foldl_cons] at h
    by_cases hc1 : A = 0 ∨ S (f 0) = 0 ∨ A = S (f 0) ∨ A = -S (f 0)
    · rw [incompleteAdd_some, ite_eq_left hc1, incompleteAdd_none, foldl_none] at h
      cases h
    rw [incompleteAdd_some, ite_eq_right hc1] at h
    by_cases hc2 : A + S (f 0) = 0 ∨ A = 0 ∨ A + S (f 0) = A ∨ A + S (f 0) = -A
    · rw [incompleteAdd_some, ite_eq_left hc2, foldl_none] at h
      cases h
    rw [incompleteAdd_some, ite_eq_right hc2] at h
    simp only [not_or] at hc1 hc2
    obtain ⟨hA, hS, n1, n2⟩ := hc1
    obtain ⟨m1, -, m2, m3⟩ := hc2
    have hSA : S (f 0) ≠ A := Ne.symm n1
    have hSnA : S (f 0) ≠ -A := fun e => n2 (by rw [e, neg_neg])
    have hsum : S (f 0) + A ≠ 0 := by rwa [add_comm]
    have hAs : A ≠ S (f 0) + A := fun e => m2 (by rw [add_comm A, ← e])
    have hAns : A ≠ -(S (f 0) + A) := fun e => m3 (by
      rw [add_comm A]
      exact (neg_eq_iff_eq_neg.mpr e).symm)
    have x1 : (coords (S (f 0))).1 - (coords A).1 ≠ 0 := sub_ne_zero.mpr fun e =>
      (eq_or_eq_neg_of_coords_fst_eq e).elim hSA hSnA
    have x2 : (coords A).1 - (coords (S (f 0) + A)).1 ≠ 0 := sub_ne_zero.mpr fun e =>
      (eq_or_eq_neg_of_coords_fst_eq e).elim hAs hAns
    obtain ⟨acc, sum, d, ha0, hd, hdc, haP, c1, c2, c3⟩ := fold_complete S c (f ∘ Nat.succ)
      (A + S (f 0) + A) P _ (mul_ne_zero (mul_ne_zero hd0 x1) x2) h
    have eA : A + (S (f 0) + A) = A + S (f 0) + A := by abel
    refine ⟨fun | 0 => coords A | i + 1 => acc i, fun | 0 => coords (S (f 0) + A) | i + 1 => sum i,
      fun | 0 => d0 | i + 1 => d i, rfl, rfl, hdc, haP, ?_, ?_, ?_⟩
    · rintro (_ | i) hi
      · exact AddIncomplete.complete hS hA hSA hSnA
      · exact c1 i (by omega)
    · rintro (_ | i) hi
      · have h2 := AddIncomplete.complete hA hsum hAs hAns
        rw [eA, ← ha0] at h2
        exact h2
      · exact c2 i (by omega)
    · rintro (_ | i) hi
      · exact sub_eq_zero.mpr hd
      · exact c3 i (by omega)

/-- The cells that `sinsemilla_hash` assigns for a message whose hash is a point
satisfy its constraints, and the result holds the hash. -/
theorem complete {S : ℕ → Point} {T : List (Fp × Fp × Fp × Fp)} {Q : Point} {M : List Bool}
    {P : Point} (full : FullGeneratorTable S T) (h : Sinsemilla.hashToPoint S Q M = some P) :
    ∃ (word : ℕ → Fp) (gen acc sum : ℕ → Fp × Fp) (d : ℕ → Fp) (inv : Fp),
      Constraints T Q ((M.length + 9) / 10)
          (symbolBit M.length fun i => (((M.getD i false).toNat : ℕ) : Fp))
          word gen acc sum d inv ∧
        acc ((M.length + 9) / 10) = coords P := by
  unfold Sinsemilla.hashToPoint at h
  rw [chunks_eq_symbols] at h
  obtain ⟨acc, sum, d, ha0, hd, hdc, haP, c1, c2, c3⟩ :=
    fold_complete S _ (symbol M) Q P 1 one_ne_zero h
  refine ⟨fun i => ((symbol M i : ℕ) : Fp), fun i => coords (S (symbol M i)), acc, sum, d,
    (d ((M.length + 9) / 10))⁻¹, ⟨ha0, fun i _ => ?_, fun i _ => full _ (symbol_lt M i), c1, c2,
      hd, c3, ?_⟩, haP⟩
  · rw [symbol_cast]
    exact sub_eq_zero.mpr (Finset.sum_congr rfl fun j _ => by
      rw [symbolBit_eq rfl fun _ _ => rfl])
  · rw [mul_inv_cancel₀ hdc, sub_self]

end SinsemillaHash

namespace Blind

/-- What `blind` provides for the randomness base `R`, over the cells of the hash,
`r` bit cells of randomness, and the cells of the result: when the hash holds the
point `H` and the bit cells hold the bits `b`, the result holds `H` plus the multiple
of `R` by the integer of those bits. -/
def Contract (r : ℕ) (R : Point) (hash : Fp × Fp) (bit : ℕ → Fp) (result : Fp × Fp) : Prop :=
  ∀ (H : Point) (b : ℕ → Bool), hash = coords H →
    (∀ i < r, bit i = (((b i).toNat : ℕ) : Fp)) → result = coords (H + Bits.ofBits r b • R)

/-- `blind` is `multiply` into the cells `blind`, then complete addition. -/
theorem sound {r : ℕ} {R : Point} {hash blind result : Fp × Fp} {bit : ℕ → Fp}
    (hm : Multiply.Contract r R bit blind) (ha : Add.Compact.Contract hash blind result) :
    Contract r R hash bit result := by
  intro H b hH hb
  obtain ⟨P, P', e1, e2, e3⟩ := ha
  rw [e3, ← coords_injective (hH.symm.trans e1), ← coords_injective ((hm b hb).symm.trans e2)]

end Blind

namespace SinsemillaCommit

/-- What `sinsemilla_commit` provides for the generators `S`, `Q`, and `R`, over `n`
bit cells of the message, `r` bit cells of randomness, and the cells of the result:
when the cells hold the message `M` and the bits `b`, `SinsemillaCommit` of `M` with
the integer of `b` is a point, and the result holds it. -/
def Contract (n r : ℕ) (S : ℕ → Point) (Q R : Point) (bit rbit : ℕ → Fp)
    (result : Fp × Fp) : Prop :=
  ∀ (M : List Bool) (b : ℕ → Bool), M.length = n →
    (∀ i < n, bit i = (((M.getD i false).toNat : ℕ) : Fp)) →
    (∀ i < r, rbit i = (((b i).toNat : ℕ) : Fp)) →
    ∃ P : Point, Sinsemilla.commit S Q R (Bits.ofBits r b) M = some P ∧ result = coords P

/-- `sinsemilla_commit` is `sinsemilla_hash` into the cells `hash`, then `blind`. -/
theorem sound {n r : ℕ} {S : ℕ → Point} {Q R : Point} {bit rbit : ℕ → Fp}
    {hash result : Fp × Fp} (hh : SinsemillaHash.Contract n S Q bit hash)
    (hb : Blind.Contract r R hash rbit result) : Contract n r S Q R bit rbit result := by
  intro M b hM hbit hrbit
  obtain ⟨P, hP, hc, -⟩ := hh M hM hbit
  exact ⟨_, by simp [Sinsemilla.commit, hP], hb P b hc hrbit⟩

end SinsemillaCommit

end Halo2.Gadgets.Ecc.CompleteCurve
