module

public import Halo2.Gadgets.Utilities.Reduction.Defs
public import Halo2.Gadgets.Utilities.Reduction.Lemmas
public import Halo2.Gadgets.Utilities.Reduction.Carries
public import Halo2.Gadgets.Utilities.Reduction.Canonical
public import Halo2.Gadgets.Utilities.Reduction.Sound
public import Halo2.Gadgets.Utilities.Reduction.Assignment

/-!
# Reduction of 512-bit integers, and limb encodings

The instructions of `ReductionConfig` (`halo2_gadgets/src/utilities/reduction.rs`),
each as the constraints it lays out and the contract they establish.

- `Bits` is `witness_words` and `limb_bits`, and the part `assign_bits` of the other
  instructions: beside a cell, the bits of a `width`-bit integer, each made Boolean by the
  gate `bounded integer bit`, with the gate `pack bounded integer` making the cell their
  weighted sum. It establishes that the cell holds an integer below `2 ^ width` and that
  the bit cells hold its bits. The chip uses it at width 64 for a limb and at width 67 for
  a carry.
- `Reduce` is `reduce`: the remainder of a 512-bit integer modulo `m`, by the long
  multiplication `digest = q * m + r` and the canonicity of `r`.
- `RequireBaseWords` is `require_base_words`: four limbs are range-checked and encode an
  integer below the base modulus.
- `BaseFromWords` is `base_from_words`: the field element that four limbs encode, under
  the gate `bind base field encoding`.
- `BaseWords` is `base_words`: the four limbs of the canonical encoding of a field
  element.
- `RequireNonzero` is `require_nonzero`: a cell is not zero, under the gate
  `nonzero recovery field value`.

The parts that the instructions share are `Carries`, the integer equality of
`enforce_rows` (`Halo2/Gadgets/Utilities/Reduction/Carries.lean`), and `Canonical`, the
check that four limbs encode an integer below a modulus
(`Halo2/Gadgets/Utilities/Reduction/Canonical.lean`).

Each instruction has `sound`, and `complete` or `assignment_constraints` for the
converse.

A contract that takes limbs takes them as the caller holds them: cells that are known
to hold integers below `2 ^ 64`, which is what the type `CheckedWord` records in the
chip.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.Reduction
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-! ## Bounded integers -/

namespace Bits

/-- What `assign_bits` provides: the cell holds an integer below `2 ^ width`, and the
bit cells hold its bits. -/
def Contract (width : ℕ) (x : Fp) (bit : ℕ → Fp) : Prop :=
  ∃ n : ℕ, n < 2 ^ width ∧ x = (n : Fp) ∧ ∀ i < width, bit i = (((n.testBit i).toNat : ℕ) : Fp)

/-- The constraints of `assign_bits`, over the cell `x` and the bit cells `bit`: the gate
`bounded integer bit` on every bit, and the gate `pack bounded integer`. -/
structure Constraints (width : ℕ) (x : Fp) (bit : ℕ → Fp) : Prop where
  bool : ∀ i < width, bit i * (bit i - 1) = 0
  pack : x = ∑ i ∈ Finset.range width, bit i * ((2 ^ i : ℕ) : Fp)

theorem Contract.below {width : ℕ} {x : Fp} {bit : ℕ → Fp} (h : Contract width x bit) :
    Below (2 ^ width) x :=
  let ⟨n, hn, hx, _⟩ := h
  ⟨n, hn, hx⟩

/-- The gates of `assign_bits` establish its contract. -/
theorem sound {width : ℕ} {x : Fp} {bit : ℕ → Fp} (h : Constraints width x bit) :
    Contract width x bit := by
  have hb : ∀ i, ∃ b : Bool, i < width → bit i = ((b.toNat : ℕ) : Fp) := by
    intro i
    by_cases hi : i < width
    · rcases mul_eq_zero.mp (h.bool i hi) with h0 | h1
      · exact ⟨false, fun _ => by simpa using h0⟩
      · exact ⟨true, fun _ => by simpa using sub_eq_zero.mp h1⟩
    · exact ⟨false, fun h' => absurd h' hi⟩
  choose b hb using hb
  refine ⟨ofBits width b, ofBits_lt width b, ?_, fun i hi => ?_⟩
  · rw [h.pack, ofBits, Nat.cast_sum]
    refine Finset.sum_congr rfl fun i hi => ?_
    rw [hb i (Finset.mem_range.mp hi), Nat.cast_mul]
  · rw [testBit_ofBits b hi, hb i hi]

/-- The bits of an integer below `2 ^ width` satisfy the gates of `assign_bits`. -/
theorem assignment_constraints {width n : ℕ} (hn : n < 2 ^ width) :
    Constraints width (n : Fp) fun i => (((n.testBit i).toNat : ℕ) : Fp) where
  bool := by
    intro i _
    cases n.testBit i <;> simp
  pack := by
    have e : n = ofBits width n.testBit := by
      refine Nat.eq_of_testBit_eq fun i => ?_
      by_cases hi : i < width
      · rw [testBit_ofBits _ hi]
      · have h1 : n.testBit i = false :=
          Nat.testBit_lt_two_pow (lt_of_lt_of_le hn (Nat.pow_le_pow_right (by decide) (by omega)))
        have h2 : (ofBits width n.testBit).testBit i = false :=
          Nat.testBit_lt_two_pow (lt_of_lt_of_le (ofBits_lt width _)
            (Nat.pow_le_pow_right (by decide) (by omega)))
        rw [h1, h2]
    conv_lhs => rw [e]
    rw [ofBits, Nat.cast_sum]
    exact Finset.sum_congr rfl fun i _ => by rw [Nat.cast_mul]

end Bits

/-! ## Reduction modulo a modulus of four limbs -/

namespace Reduce

/-- What `reduce` provides for the modulus `M`: the result cells hold the limbs of the
remainder modulo `M` of the integer that the digest limbs encode. -/
def Contract (M : ℕ) (digest r : ℕ → Fp) : Prop :=
  ∀ d : ℕ → ℕ, Limbs 8 digest d → ∃ w : ℕ → ℕ, Limbs 4 r w ∧ value 4 w = value 8 d % M

/-- The constraints of `reduce`, over the digest limbs, the witnessed quotient,
remainder, and complement limbs, the limbs `m` of the modulus and `max` of the modulus
less one, and the carries of the two calls of `enforce_rows`: the range checks of the
witnessed limbs, the rows of `digest = q * m + r`, and the canonicity of `r`. -/
structure Constraints (digest q r c m max carry carry' : ℕ → Fp) : Prop where
  q_range : ∀ i < 5, Below (2 ^ 64) (q i)
  r_range : ∀ i < 4, Below (2 ^ 64) (r i)
  mul : Carries.Constraints 8 (products q m) (fun i => if i < 4 then r i else 0) digest carry
  canonical : Canonical.Constraints r c max carry'

set_option exponentiation.threshold 512 in
/-- The gates of `reduce` establish its contract, when the cells `m` and `max` hold the
limbs of the modulus and of the modulus less one. -/
theorem sound {digest q r c m max carry carry' : ℕ → Fp}
    (h : Constraints digest q r c m max carry carry') {M : ℕ} {mw maxw : ℕ → ℕ}
    (hm : Limbs 4 m mw) (hM : value 4 mw = M) (hmax : Limbs 4 max maxw)
    (hmaxM : value 4 maxw + 1 = M) : Contract M digest r := by
  intro d hd
  obtain ⟨qw, hq⟩ := exists_limbs h.q_range
  obtain ⟨w, hw⟩ := exists_limbs h.r_range
  refine ⟨w, hw, ?_⟩
  have hlt := Canonical.sound h.canonical hw hmax hmaxM
  have e := Carries.sound h.mul (P := products qw mw) (A := fun i => if i < 4 then w i else 0)
    (D := d) ?_ ?_ ?_ ?_ (fun i hi => (hd i hi).1) (fun i hi => (hd i hi).2)
  · rw [value_products_add, hM] at e
    rw [← e, Nat.mul_comm, Nat.mul_add_mod, Nat.mod_eq_of_lt hlt]
  · intro i hi
    simp only [products, Nat.cast_sum]
    refine Finset.sum_congr rfl fun j hj => ?_
    have hj4 := Finset.mem_range.mp hj
    split_ifs with hc
    · rw [(hq (i - j) hc.2).1, (hm j hj4).1, Nat.cast_mul]
    · rw [Nat.cast_zero]
  · exact fun i _ => products_lt (fun i hi => (hq i hi).2) (fun i hi => (hm i hi).2) i
  · intro i hi
    split_ifs with h4
    · exact (hw i h4).1
    · rw [Nat.cast_zero]
  · intro i _
    split_ifs with h4
    · exact (hw i h4).2
    · norm_num

set_option exponentiation.threshold 512 in
/-- The limbs of the quotient and of the remainder of an integer of eight limbs satisfy
the gates of `reduce`, for a modulus of four limbs whose highest is not zero. The result
cells hold the limbs of the remainder. -/
theorem complete {M : ℕ} {d mw maxw : ℕ → ℕ} (hd : ∀ i < 8, d i < 2 ^ 64)
    (hmw : ∀ i < 4, mw i < 2 ^ 64) (hM : value 4 mw = M) (hmaxw : ∀ i < 4, maxw i < 2 ^ 64)
    (hmaxM : value 4 maxw + 1 = M) (hhigh : 2 ^ 192 ≤ M) :
    ∃ q c carry carry' : ℕ → Fp,
      Constraints (fun i => (d i : Fp)) q (fun i => (word (value 8 d % M) i : Fp)) c
        (fun i => (mw i : Fp)) (fun i => (maxw i : Fp)) carry carry' := by
  have hMpos : 0 < M := lt_of_lt_of_le (by norm_num) hhigh
  have hD : value 8 d < 2 ^ (64 * 8) := value_lt hd
  have hMlt : M < 2 ^ (64 * 4) := hM ▸ value_lt hmw
  have hQ : value 8 d / M < 2 ^ (64 * 5) := by
    refine Nat.div_lt_of_lt_mul (lt_of_lt_of_le hD ?_)
    calc 2 ^ (64 * 8) = 2 ^ 192 * 2 ^ (64 * 5) := by norm_num
      _ ≤ M * 2 ^ (64 * 5) := Nat.mul_le_mul_right _ hhigh
  have hR : value 8 d % M < 2 ^ (64 * 4) := lt_trans (Nat.mod_lt _ hMpos) hMlt
  obtain ⟨c, carry', hcan⟩ := Canonical.complete (w := word (value 8 d % M))
    (fun i _ => word_lt _ i) hmaxw hmaxM (by rw [value_word_of_lt hR]; exact Nat.mod_lt _ hMpos)
  have h := Carries.assignment_constraints (P := products (word (value 8 d / M)) mw)
    (A := fun i => if i < 4 then word (value 8 d % M) i else 0) (D := d)
    (fun i _ => products_lt (fun i _ => word_lt _ i) hmw i)
    (fun i _ => by split_ifs <;> [exact word_lt _ i; norm_num]) hd
    (by rw [value_products_add, value_word_of_lt hQ, value_word_of_lt hR, hM]
        exact Nat.div_add_mod' _ _)
  have h' := h.congr (prod' := products (fun i => (word (value 8 d / M) i : Fp))
      (fun i => (mw i : Fp)))
    (addend' := fun i => if i < 4 then (word (value 8 d % M) i : Fp) else 0)
    (target' := fun i => (d i : Fp))
    (fun i _ => (products_cast _ _ i).symm) (fun i _ => by split_ifs <;> simp) fun _ _ => rfl
  exact ⟨_, c, _, carry', fun i _ => ⟨_, word_lt _ i, rfl⟩, fun i _ => ⟨_, word_lt _ i, rfl⟩,
    h', hcan⟩

end Reduce

/-! ## Limbs below the base modulus -/

namespace RequireBaseWords

/-- What `require_base_words` provides: the cells hold limbs that encode an integer
below the base modulus. -/
def Contract (limb : ℕ → Fp) : Prop := ∃ w : ℕ → ℕ, Limbs 4 limb w ∧ value 4 w < p

/-- The constraints of `require_base_words`, over the limbs, the witnessed complement
limbs, the limbs `max` of the base modulus less one, and the carries: the range checks
of the limbs, and their canonicity. -/
structure Constraints (limb c max carry : ℕ → Fp) : Prop where
  range : ∀ i < 4, Below (2 ^ 64) (limb i)
  canonical : Canonical.Constraints limb c max carry

/-- The gates of `require_base_words` establish its contract, when the cells `max` hold
the limbs of the base modulus less one. -/
theorem sound {limb c max carry : ℕ → Fp} (h : Constraints limb c max carry)
    {maxw : ℕ → ℕ} (hmax : Limbs 4 max maxw) (hp : value 4 maxw + 1 = p) : Contract limb := by
  obtain ⟨w, hw⟩ := exists_limbs h.range
  exact ⟨w, hw, Canonical.sound h.canonical hw hmax hp⟩

/-- Limbs that encode an integer below the base modulus satisfy the gates of
`require_base_words`. -/
theorem complete {w maxw : ℕ → ℕ} (hw : ∀ i < 4, w i < 2 ^ 64)
    (hmaxw : ∀ i < 4, maxw i < 2 ^ 64) (hp : value 4 maxw + 1 = p) (hlt : value 4 w < p) :
    ∃ c carry : ℕ → Fp,
      Constraints (fun i => (w i : Fp)) c (fun i => (maxw i : Fp)) carry := by
  obtain ⟨c, carry, h⟩ := Canonical.complete hw hmaxw hp hlt
  exact ⟨c, carry, fun i hi => ⟨w i, hw i hi, rfl⟩, h⟩

end RequireBaseWords

/-! ## The field element that limbs encode -/

namespace BaseFromWords

/-- What `base_from_words` provides: the cell holds the field element of the integer
that the limbs encode. -/
def Contract (x : Fp) (limb : ℕ → Fp) : Prop :=
  ∀ w : ℕ → ℕ, Limbs 4 limb w → x = (value 4 w : Fp)

/-- The gate `bind base field encoding`, over the cell `x` and the four limbs. -/
def Constraints (x : Fp) (limb : ℕ → Fp) : Prop :=
  x - limb 0 * 1 - limb 1 * ((2 ^ 64 : ℕ) : Fp) - limb 2 * ((2 ^ 128 : ℕ) : Fp)
    - limb 3 * ((2 ^ 192 : ℕ) : Fp) = 0

/-- The gate `bind base field encoding` establishes the contract of `base_from_words`. -/
theorem sound {x : Fp} {limb : ℕ → Fp} (h : Constraints x limb) : Contract x limb := by
  intro w hw
  unfold Constraints at h
  rw [(hw 0 (by norm_num)).1, (hw 1 (by norm_num)).1, (hw 2 (by norm_num)).1,
    (hw 3 (by norm_num)).1] at h
  simp only [value, Finset.sum_range_succ, Finset.sum_range_zero]
  push_cast
  linear_combination h

/-- Limbs that encode an integer below the base modulus are those of the canonical
encoding of the field element that they encode. -/
theorem Contract.val {x : Fp} {limb : ℕ → Fp} (h : Contract x limb) {w : ℕ → ℕ}
    (hw : Limbs 4 limb w) (hlt : value 4 w < p) : x.val = value 4 w := by
  rw [h w hw, ZMod.val_natCast, Nat.mod_eq_of_lt hlt]

/-- The field element of the integer that limbs encode satisfies the gate. -/
theorem assignment_constraints (w : ℕ → ℕ) :
    Constraints (value 4 w : Fp) fun i => (w i : Fp) := by
  unfold Constraints
  simp only [value, Finset.sum_range_succ, Finset.sum_range_zero]
  push_cast
  ring

/-- The cells of the limbs of an integer below `2 ^ 256` satisfy the gate with the cell
of the integer. -/
theorem assignment_constraints_of_word {x : Fp} {limb : ℕ → Fp} {N : ℕ} (hN : N < 2 ^ 256)
    (h : ∀ k < 4, limb k = ((word N k : ℕ) : Fp)) (hx : x = ((N : ℕ) : Fp)) :
    Constraints x limb := by
  have key := assignment_constraints (word N)
  rw [value_word_of_lt (n := 4) hN] at key
  unfold Constraints at key ⊢
  rw [h 0 (by norm_num), h 1 (by norm_num), h 2 (by norm_num), h 3 (by norm_num), hx]
  exact key

end BaseFromWords

/-! ## The limbs of a field element -/

namespace BaseWords

/-- What `base_words` provides: the limb cells hold the limbs of the canonical encoding
of the field element in the cell. -/
def Contract (x : Fp) (limb : ℕ → Fp) : Prop :=
  ∃ w : ℕ → ℕ, Limbs 4 limb w ∧ value 4 w = x.val

/-- The constraints of `base_words`, over the cell `x`, the witnessed limbs and
complement limbs, the limbs `max` of the base modulus less one, and the carries: the gate
`bind base field encoding`, and `require_base_words` on the limbs. -/
structure Constraints (x : Fp) (limb c max carry : ℕ → Fp) : Prop where
  bind : BaseFromWords.Constraints x limb
  canonical : RequireBaseWords.Constraints limb c max carry

/-- The gates of `base_words` establish its contract, when the cells `max` hold the
limbs of the base modulus less one. -/
theorem sound {x : Fp} {limb c max carry : ℕ → Fp} (h : Constraints x limb c max carry)
    {maxw : ℕ → ℕ} (hmax : Limbs 4 max maxw) (hp : value 4 maxw + 1 = p) :
    Contract x limb := by
  obtain ⟨w, hw, hlt⟩ := RequireBaseWords.sound h.canonical hmax hp
  exact ⟨w, hw, ((BaseFromWords.sound h.bind).val hw hlt).symm⟩

/-- The limbs of the canonical encoding of a field element satisfy the gates of
`base_words`. -/
theorem complete (x : Fp) {maxw : ℕ → ℕ} (hmaxw : ∀ i < 4, maxw i < 2 ^ 64)
    (hp : value 4 maxw + 1 = p) :
    ∃ c carry : ℕ → Fp,
      Constraints x (fun i => (word x.val i : Fp)) c (fun i => (maxw i : Fp)) carry := by
  have hx : x.val < 2 ^ (64 * 4) := lt_trans (ZMod.val_lt x) (by unfold p; norm_num)
  have hv : value 4 (word x.val) = x.val := value_word_of_lt hx
  obtain ⟨c, carry, h⟩ := RequireBaseWords.complete (fun i _ => word_lt x.val i) hmaxw hp
    (by rw [hv]; exact ZMod.val_lt x)
  refine ⟨c, carry, ?_, h⟩
  have := BaseFromWords.assignment_constraints (word x.val)
  rwa [hv, ZMod.natCast_zmod_val] at this

end BaseWords

/-! ## A cell that is not zero -/

namespace RequireNonzero

/-- The gate `nonzero recovery field value`, over the cell and its witnessed inverse. -/
def Constraints (x inv : Fp) : Prop := x * inv - 1 = 0

/-- The gate `nonzero recovery field value` makes the cell nonzero. -/
theorem sound {x inv : Fp} (h : Constraints x inv) : x ≠ 0 := by
  rintro rfl
  unfold Constraints at h
  rw [zero_mul, zero_sub, neg_eq_zero] at h
  exact one_ne_zero h

/-- A nonzero cell satisfies the gate with its inverse, which is what the chip
assigns. -/
theorem assignment_constraints {x : Fp} (h : x ≠ 0) : Constraints x x⁻¹ := by
  unfold Constraints
  rw [mul_inv_cancel₀ h, sub_self]

end RequireNonzero

end Halo2.Gadgets.Utilities.Reduction
