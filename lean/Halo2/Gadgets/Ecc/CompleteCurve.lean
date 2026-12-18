module

public import Halo2.Gadgets.Ecc.Add.Compact
public import Halo2.Gadgets.Ecc.AddIncomplete
public import Halo2.Gadgets.Utilities.Reduction.Words

/-!
# Scalar multiplication over checked bits

The scalar multiplications of `CompleteCurveConfig`
(`halo2_gadgets/src/ecc/chip/complete_curve.rs`), each as the constraints it lays out
and the contract they establish. Both take the scalar as bits that the reduction chip
has checked, least significant first, which is what the type `CheckedBit` records in
the chip.

- `SelectVariable` is the gate `select variable point or identity`: a point, or the
  identity, as a bit says.
- `MultiplyVariable` is `multiply_variable`: a multiple of a point that a cell holds,
  by doubling and adding with complete addition from the most significant bit down.
- `Window` is the gate `select a fixed-base window`: an entry of a table of sixteen
  points, as four bits say. The region fixes the coefficients of the two polynomials
  in the four bits that interpolate the coordinates of the table.
- `Multiply` is `multiply`: a multiple of a generator that the circuit fixes, from one
  window for every four bits.

The other instructions of the chip are instructions of other chips. `point` is
`WitnessPoint`, `nonidentity_point` is `WitnessPointNonId`, `add` is `Add.Compact`,
and `multiply_variable_base_field` is `Mul` with the base anchored.

With at most 64 windows, `multiply` adds every window below the last with incomplete
addition. The table of such a window `w` holds `[(d + 2) * 16 ^ w] G` for the digit
`d`, so that no entry is the identity, and the table of the last window takes the sum
of those offsets away. The accumulator below window `w` is then a multiple of `G` by a
positive integer below `2 * 16 ^ w`, and the entry of window `w` a multiple by one of
at least that, so the two are neither equal nor opposite (`incomplete_operands`). With
more windows, every table holds `[d * 16 ^ w] G` and every addition is complete.

What the coefficients that a region fixes say of the generator is the hypothesis
`WindowTable` of `Multiply.sound`: a statement about the generator and numbers only.

Each instruction has `sound`, and `complete` for the converse.

With no bits, each instruction assigns the identity as a constant, and lays out no
gate of its own.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

/-! ## A multiple of a point of the group's order by a small integer -/

/-- A multiple of a point of the group's order by a positive integer below the order
is not the identity. -/
theorem zsmul_ne_zero_of_lt {G : Point} (hG : G ≠ 0) (order : q • G = 0) {s : ℤ}
    (h0 : 0 < s) (h1 : s < ((q : ℕ) : ℤ)) : s • G ≠ 0 := fun h =>
  not_dvd_of_between (Or.inl ⟨h0, h1⟩) ((zsmul_eq_zero_iff_dvd hG order).mp h)

/-! ## Bits and digits -/

/-- The integer above bit `i` of an integer, from the integer above bit `i + 1` and
bit `i`. -/
theorem div_two_pow (N i : ℕ) :
    N / 2 ^ i = 2 * (N / 2 ^ (i + 1)) + (N.testBit i).toNat := by
  rw [pow_succ, ← Nat.div_div_eq_div_mul, Nat.testBit_eq_decide_div_mod_eq]
  rcases Nat.mod_two_eq_zero_or_one (N / 2 ^ i) with h | h <;> simp [h] <;> omega

/-- The top bit of an integer of `m + 1` bits. -/
theorem ofBits_div_top (m : ℕ) (b : ℕ → Bool) : Bits.ofBits (m + 1) b / 2 ^ m = (b m).toNat := by
  rw [Bits.ofBits_succ, Nat.add_mul_div_right _ _ (by positivity),
    Nat.div_eq_of_lt (Bits.ofBits_lt m b), zero_add]

/-- Bit `j` of the base-16 digit `w` of an integer is bit `4 * w + j` of the
integer. -/
theorem testBit_digit (N w : ℕ) {j : ℕ} (hj : j < 4) :
    (N / 16 ^ w % 16).testBit j = N.testBit (4 * w + j) := by
  rw [show (16 : ℕ) = 2 ^ 4 by norm_num, ← pow_mul, Nat.testBit_mod_two_pow,
    Nat.testBit_div_two_pow]
  simp [hj, Nat.add_comm]

/-- The base-16 digits of an integer below `16 ^ s` add up to it. -/
theorem sum_digits (N s : ℕ) :
    ∑ w ∈ Finset.range s, N / 16 ^ w % 16 * 16 ^ w = N % 16 ^ s := by
  induction s with
  | zero => simp [Nat.mod_one]
  | succ s ih =>
    rw [Finset.sum_range_succ, ih, Nat.mod_pow_succ]
    ring

/-- `sum_digits` over the integers, for an integer that the digits hold whole. -/
theorem sum_digits_cast {N m : ℕ} (hN : N < 16 ^ (m + 1)) :
    ∑ w ∈ Finset.range (m + 1), ((N / 16 ^ w % 16 : ℕ) : ℤ) * 16 ^ w = (N : ℤ) := by
  have h := sum_digits N (m + 1)
  rw [Nat.mod_eq_of_lt hN] at h
  exact_mod_cast h

namespace SelectVariable

variable {bit : Fp} {base sel : Fp × Fp}

/-- The gate `select variable point or identity`, over a bit cell, the cells of the
base, and the cells of the selected point. -/
structure Constraints (bit : Fp) (base sel : Fp × Fp) : Prop where
  x : sel.1 - bit * base.1 = 0
  y : sel.2 - bit * base.2 = 0

/-- What the gate provides: when the bit cell holds the bit `b` and the base holds the
point `B`, the selected cells hold `B` if `b` is set, and the identity otherwise. -/
def Contract (bit : Fp) (base sel : Fp × Fp) : Prop :=
  ∀ (b : Bool) (B : Point), bit = ((b.toNat : ℕ) : Fp) → base = coords B →
    sel = coords (b.toNat • B)

theorem sound (h : Constraints bit base sel) : Contract bit base sel := by
  rintro b B rfl rfl
  have hx := h.x
  have hy := h.y
  cases b
  · simp only [Bool.toNat_false, Nat.cast_zero, zero_mul, sub_zero] at hx hy
    rw [Bool.toNat_false, zero_nsmul, coords_zero]
    exact Prod.ext hx hy
  · simp only [Bool.toNat_true, Nat.cast_one, one_mul] at hx hy
    rw [Bool.toNat_true, one_nsmul]
    exact Prod.ext (sub_eq_zero.mp hx) (sub_eq_zero.mp hy)

/-- The cells of a bit, of a point, and of the point that the bit selects satisfy the
gate. -/
theorem complete (b : Bool) (B : Point) :
    Constraints ((b.toNat : ℕ) : Fp) (coords B) (coords (b.toNat • B)) := by
  cases b <;> constructor <;> simp [coords_zero]

end SelectVariable

namespace MultiplyVariable

variable {m : ℕ} {bit : ℕ → Fp} {base : Fp × Fp} {sel dbl acc : ℕ → Fp × Fp}
  {ind ind' : ℕ → Fp × Fp × Fp}

/-- The constraints of `multiply_variable` over the `m + 1` bit cells `bit` and the
cells `base`. For bit `i`, `sel i` are the cells of the selected point, and `acc i`
those of the accumulator once bit `i` is added. Below the top bit, `dbl i` are the
cells of the double of the accumulator above, and `ind i` and `ind' i` the indicators
of the two additions. The result is `acc 0`. -/
structure Constraints (m : ℕ) (bit : ℕ → Fp) (base : Fp × Fp) (sel dbl acc : ℕ → Fp × Fp)
    (ind ind' : ℕ → Fp × Fp × Fp) : Prop where
  select : ∀ i ≤ m, SelectVariable.Constraints (bit i) base (sel i)
  first : acc m = sel m
  double : ∀ i < m, Add.Compact.Constraints (acc (i + 1)) (acc (i + 1)) (dbl i)
    (ind i).1 (ind i).2.1 (ind i).2.2
  add : ∀ i < m, Add.Compact.Constraints (dbl i) (sel i) (acc i)
    (ind' i).1 (ind' i).2.1 (ind' i).2.2

/-- What `multiply_variable` provides, over `n` bit cells, the cells of the base, and
the cells of the result: when the bit cells hold the bits `b` and the base holds the
point `B`, the result holds the multiple of `B` by the integer of those bits. -/
def Contract (n : ℕ) (bit : ℕ → Fp) (base result : Fp × Fp) : Prop :=
  ∀ (b : ℕ → Bool) (B : Point), (∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) →
    base = coords B → result = coords (Bits.ofBits n b • B)

theorem sound (h : Constraints m bit base sel dbl acc ind ind') :
    Contract (m + 1) bit base (acc 0) := by
  intro b B hb hB
  have hsel : ∀ i ≤ m, sel i = coords ((b i).toNat • B) := fun i hi =>
    SelectVariable.sound (h.select i hi) (b i) B (hb i (by omega)) hB
  have key : ∀ t ≤ m, acc (m - t) = coords ((Bits.ofBits (m + 1) b / 2 ^ (m - t)) • B) := by
    intro t
    induction t with
    | zero =>
      intro _
      rw [Nat.sub_zero, h.first, hsel m le_rfl, ofBits_div_top]
    | succ t ih =>
      intro ht
      obtain ⟨i, hi⟩ : ∃ i, i = m - (t + 1) := ⟨_, rfl⟩
      have him : i < m := by omega
      have ih' := ih (by omega)
      rw [show m - t = i + 1 by omega] at ih'
      rw [← hi]
      obtain ⟨P, Q, hP, hQ, hr⟩ := Add.Compact.sound (h.double i him)
      obtain ⟨P', Q', hP', hQ', hr'⟩ := Add.Compact.sound (h.add i him)
      have eP := coords_injective (ih'.symm.trans hP)
      have eQ := coords_injective (ih'.symm.trans hQ)
      have eP' := coords_injective (hr.symm.trans hP')
      have eQ' := coords_injective ((hsel i him.le).symm.trans hQ')
      rw [hr', ← eP', ← eQ', ← eP, ← eQ, div_two_pow _ i, Bits.testBit_ofBits b (by omega),
        two_mul, add_nsmul, add_nsmul]
  simpa using key m le_rfl

/-- The cells that `multiply_variable` assigns for any bits and any point satisfy its
constraints, and the result holds the multiple. -/
theorem complete (m : ℕ) (b : ℕ → Bool) (B : Point) :
    ∃ (sel dbl acc : ℕ → Fp × Fp) (ind ind' : ℕ → Fp × Fp × Fp),
      Constraints m (fun i => (((b i).toNat : ℕ) : Fp)) (coords B) sel dbl acc ind ind' ∧
        acc 0 = coords (Bits.ofBits (m + 1) b • B) := by
  refine ⟨fun i => coords ((b i).toNat • B),
    fun i => coords ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
      + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
    fun i => coords ((Bits.ofBits (m + 1) b / 2 ^ i) • B),
    fun i => (Add.Compact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      Add.Compact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      Add.Compact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B)),
    fun i => (Add.Compact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      Add.Compact.indicator ((b i).toNat • B),
      Add.Compact.indicator ((Bits.ofBits (m + 1) b / 2 ^ i) • B)), ⟨?_, ?_, ?_, ?_⟩, ?_⟩
  · intro i _
    exact SelectVariable.complete (b i) B
  · show coords ((Bits.ofBits (m + 1) b / 2 ^ m) • B) = coords ((b m).toNat • B)
    rw [ofBits_div_top]
  · intro i _
    exact Add.Compact.assignment_constraints _ _
  · intro i hi
    have e : (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B + (b i).toNat • B
        = (Bits.ofBits (m + 1) b / 2 ^ i) • B := by
      rw [div_two_pow _ i, Bits.testBit_ofBits b (by omega), two_mul, add_nsmul, add_nsmul]
    have h := Add.Compact.assignment_constraints
      ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B)
      ((b i).toNat • B)
    rwa [e] at h
  · simp

end MultiplyVariable

namespace Window

variable {c : ℕ → Fp × Fp} {k k' : ℕ → Fp} {s : Fp × Fp}

/-- The product of the bit cells that a mask names. -/
def monomial (k : ℕ → Fp) (mask : ℕ) : Fp :=
  ∏ j ∈ Finset.range 4, if mask.testBit j then k j else 1

/-- The values at the bit cells `k` of the two polynomials whose coefficients are
`c`, one pair for each mask. -/
def select (c : ℕ → Fp × Fp) (k : ℕ → Fp) : Fp × Fp :=
  (∑ mask ∈ Finset.range 16, (c mask).1 * monomial k mask,
    ∑ mask ∈ Finset.range 16, (c mask).2 * monomial k mask)

theorem select_congr (h : ∀ j < 4, k j = k' j) : select c k = select c k' := by
  have e : ∀ mask, monomial k mask = monomial k' mask := fun mask =>
    Finset.prod_congr rfl fun j hj => by rw [h j (Finset.mem_range.mp hj)]
  simp only [select, e]

/-- The gate `select a fixed-base window`, over the coefficients that the region
fixes, the four bit cells, and the cells of the selected point. -/
structure Constraints (c : ℕ → Fp × Fp) (k : ℕ → Fp) (s : Fp × Fp) : Prop where
  x : s.1 - (select c k).1 = 0
  y : s.2 - (select c k).2 = 0

theorem Constraints.eq (h : Constraints c k s) : s = select c k :=
  Prod.ext (sub_eq_zero.mp h.x) (sub_eq_zero.mp h.y)

theorem Constraints.of_eq (h : s = select c k) : Constraints c k s :=
  ⟨by rw [h, sub_self], by rw [h, sub_self]⟩

theorem Constraints.congr (hk : ∀ j < 4, k j = k' j) (h : Constraints c k s) :
    Constraints c k' s :=
  .of_eq (by rw [← select_congr hk]; exact h.eq)

/-- Bit `j` of the digit `d`, as a bit cell holds it. -/
def digitBits (d j : ℕ) : Fp := (((d.testBit j).toNat : ℕ) : Fp)

/-- The coefficients `c` interpolate the table `T`. -/
def Interpolates (c : ℕ → Fp × Fp) (T : ℕ → Fp × Fp) : Prop :=
  ∀ d < 16, select c (digitBits d) = T d

/-- What the gate provides when the coefficients interpolate the table `T`: when the
bit cells hold the bits of the digit `d`, the selected cells hold entry `d`. -/
theorem sound {T : ℕ → Fp × Fp} (table : Interpolates c T) (h : Constraints c k s) {d : ℕ}
    (hd : d < 16) (hk : ∀ j < 4, k j = digitBits d j) : s = T d := by
  rw [← table d hd, ← select_congr hk]
  exact h.eq

/-- The bit cells of a digit and the cells of its entry satisfy the gate. -/
theorem complete {T : ℕ → Fp × Fp} (table : Interpolates c T) {d : ℕ} (hd : d < 16) :
    Constraints c (digitBits d) (T d) :=
  .of_eq (table d hd).symm

end Window

namespace Multiply

variable {m n : ℕ} {G : Point} {coeff : ℕ → ℕ → Fp × Fp} {k k' : ℕ → ℕ → Fp}
  {pt acc : ℕ → Fp × Fp} {ind : ℕ → Fp × Fp × Fp} {d : ℕ → ℕ} {bit : ℕ → Fp}

/-- What the table of the last window takes away, for a multiplication whose last
window is window `m`: the offsets of the windows below, when there are at most 64
windows. -/
def offset (m : ℕ) : ℤ := if m < 64 then ∑ j ∈ Finset.range m, 2 * 16 ^ j else 0

/-- The multiple of the generator at entry `d` of the table of window `w`. -/
def windowScalar (m w d : ℕ) : ℤ :=
  if m < 64 ∧ w < m then ((d : ℤ) + 2) * 16 ^ w else (d : ℤ) * 16 ^ w - offset m

/-- The multiple of the generator in the accumulator once the window `w` is added,
for the digits `d`. -/
def partialSum (m : ℕ) (d : ℕ → ℕ) (w : ℕ) : ℤ :=
  ∑ j ∈ Finset.range (w + 1), windowScalar m j (d j)

theorem partialSum_succ (m : ℕ) (d : ℕ → ℕ) (w : ℕ) :
    partialSum m d (w + 1) = partialSum m d w + windowScalar m (w + 1) (d (w + 1)) :=
  Finset.sum_range_succ _ _

/-- Over every window, the offsets cancel. -/
theorem partialSum_last (m : ℕ) (d : ℕ → ℕ) :
    partialSum m d m = ∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w := by
  unfold partialSum
  by_cases hm : m < 64
  · have h : ∑ w ∈ Finset.range m, windowScalar m w (d w)
        = ∑ w ∈ Finset.range m, (d w : ℤ) * 16 ^ w + ∑ w ∈ Finset.range m, 2 * 16 ^ w := by
      rw [← Finset.sum_add_distrib]
      refine Finset.sum_congr rfl fun w hw => ?_
      rw [windowScalar, ite_eq_left ⟨hm, Finset.mem_range.mp hw⟩]
      ring
    rw [Finset.sum_range_succ, Finset.sum_range_succ, h, windowScalar, ite_eq_right (by omega),
      offset, ite_eq_left hm]
    ring
  · refine Finset.sum_congr rfl fun w _ => ?_
    rw [windowScalar, ite_eq_right (by omega), offset, ite_eq_right hm, sub_zero]

/-- With at most 64 windows, the accumulator below the last window is a multiple of
the generator by a positive integer below the least entry of the next window. -/
theorem partialSum_bounds (hm : m < 64) (hd : ∀ w ≤ m, d w < 16) :
    ∀ w < m, 0 < partialSum m d w ∧ partialSum m d w < 2 * 16 ^ (w + 1) := by
  intro w
  induction w with
  | zero =>
    intro hw
    have e : partialSum m d 0 = (d 0 : ℤ) + 2 := by
      simp [partialSum, windowScalar, hm, hw]
    have := hd 0 (Nat.zero_le _)
    rw [e]
    constructor <;> omega
  | succ w ih =>
    intro hw
    obtain ⟨h0, h1⟩ := ih (by omega)
    have hdw : (d (w + 1) : ℤ) < 16 := by exact_mod_cast hd (w + 1) (by omega)
    have hd0 : (0 : ℤ) ≤ d (w + 1) := Int.natCast_nonneg _
    have hX : (0 : ℤ) < 16 ^ (w + 1) := by positivity
    rw [partialSum_succ, windowScalar, ite_eq_left ⟨hm, hw⟩, pow_succ (16 : ℤ) (w + 1)]
    generalize (16 : ℤ) ^ (w + 1) = X at h1 hX ⊢
    generalize partialSum m d w = S at h0 h1 ⊢
    generalize (d (w + 1) : ℤ) = e at hdw hd0 ⊢
    constructor <;> nlinarith [mul_nonneg hd0 hX.le, mul_nonneg (by linarith : 0 ≤ 15 - e) hX.le]

/-- The operands of an incomplete addition are not the identity, and are neither
equal nor opposite. -/
theorem incomplete_operands (hG : G ≠ 0) (order : q • G = 0) (hm : m < 64)
    (hd : ∀ w ≤ m, d w < 16) {w : ℕ} (hw : w + 1 < m) :
    windowScalar m (w + 1) (d (w + 1)) • G ≠ 0 ∧ partialSum m d w • G ≠ 0 ∧
      windowScalar m (w + 1) (d (w + 1)) • G ≠ partialSum m d w • G ∧
      windowScalar m (w + 1) (d (w + 1)) • G ≠ -(partialSum m d w • G) := by
  obtain ⟨h0, h1⟩ := partialSum_bounds hm hd w (by omega)
  have hdw : (d (w + 1) : ℤ) < 16 := by exact_mod_cast hd (w + 1) (by omega)
  have hd0 : (0 : ℤ) ≤ d (w + 1) := Int.natCast_nonneg _
  have hX : (0 : ℤ) < 16 ^ (w + 1) := by positivity
  have hC : (16 : ℤ) ^ (w + 1) ≤ 16 ^ 62 := pow_le_pow_right₀ (by norm_num) (by omega)
  have hq : ∀ s : ℤ, s ≤ 19 * 16 ^ 62 → s < ((q : ℕ) : ℤ) := fun s hs =>
    lt_of_le_of_lt hs (by
      unfold q
      norm_num)
  rw [windowScalar, ite_eq_left ⟨hm, hw⟩]
  generalize (16 : ℤ) ^ 62 = C at hC hq
  generalize (16 : ℤ) ^ (w + 1) = X at h1 hX hC ⊢
  generalize partialSum m d w = S at h0 h1 ⊢
  generalize (d (w + 1) : ℤ) = e at hdw hd0 ⊢
  have l : 2 * X ≤ (e + 2) * X := mul_le_mul_of_nonneg_right (by linarith) hX.le
  have u : (e + 2) * X ≤ 17 * X := mul_le_mul_of_nonneg_right (by linarith) hX.le
  refine ⟨zsmul_ne_zero_of_lt hG order (by linarith) (hq _ (by linarith)),
    zsmul_ne_zero_of_lt hG order h0 (hq _ (by linarith)), fun he => ?_, fun he => ?_⟩
  · exact zsmul_ne_zero_of_lt hG order (s := (e + 2) * X - S) (by linarith)
      (hq _ (by linarith)) (by rw [sub_zsmul, he, add_neg_cancel])
  · exact zsmul_ne_zero_of_lt hG order (s := (e + 2) * X + S) (by linarith)
      (hq _ (by linarith)) (by rw [add_zsmul, he, neg_add_cancel])

/-- The coefficients that the regions fix interpolate the tables of the generator
`G`, for a multiplication whose last window is window `m`. -/
def WindowTable (m : ℕ) (G : Point) (coeff : ℕ → ℕ → Fp × Fp) : Prop :=
  ∀ w ≤ m, Window.Interpolates (coeff w) fun d => coords (windowScalar m w d • G)

/-- The constraints of `multiply` over `m + 1` windows. For window `w`, `coeff w` are
the coefficients that its region fixes, `k w` its four bit cells, `pt w` the cells of
its selected point, and `acc w` those of the accumulator once it is added. `ind w` are
the indicators of the complete addition of window `w + 1`. The result is `acc m`. -/
structure Constraints (m : ℕ) (coeff : ℕ → ℕ → Fp × Fp) (k : ℕ → ℕ → Fp)
    (pt acc : ℕ → Fp × Fp) (ind : ℕ → Fp × Fp × Fp) : Prop where
  window : ∀ w ≤ m, Window.Constraints (coeff w) (k w) (pt w)
  first : acc 0 = pt 0
  incomplete : m < 64 → ∀ w, w + 1 < m →
    AddIncomplete.Constraints (pt (w + 1)) (acc w) (acc (w + 1))
  complete : ∀ w < m, (m < 64 → w + 1 = m) →
    Add.Compact.Constraints (acc w) (pt (w + 1)) (acc (w + 1)) (ind w).1 (ind w).2.1 (ind w).2.2

theorem Constraints.congr (hk : ∀ w ≤ m, ∀ j < 4, k w j = k' w j)
    (h : Constraints m coeff k pt acc ind) : Constraints m coeff k' pt acc ind :=
  ⟨fun w hw => (h.window w hw).congr (hk w hw), h.first, h.incomplete, h.complete⟩

/-- What the constraints provide over the digits of the scalar: when the bit cells of
each window hold the bits of the digit `d w`, the result holds the multiple of the
generator by the integer of those digits. -/
theorem sound_of_digits (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (h : Constraints m coeff k pt acc ind) (hd : ∀ w ≤ m, d w < 16)
    (hk : ∀ w ≤ m, ∀ j < 4, k w j = Window.digitBits (d w) j) :
    acc m = coords ((∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w) • G) := by
  have pts : ∀ w ≤ m, pt w = coords (windowScalar m w (d w) • G) := fun w hw =>
    Window.sound (table w hw) (h.window w hw) (hd w hw) (hk w hw)
  have key : ∀ w ≤ m, acc w = coords (partialSum m d w • G) := by
    intro w
    induction w with
    | zero =>
      intro _
      rw [h.first, pts 0 (Nat.zero_le _)]
      simp [partialSum]
    | succ w ih =>
      intro hw
      have ihw := ih (by omega)
      have hp := pts (w + 1) hw
      by_cases hc : m < 64 ∧ w + 1 < m
      · obtain ⟨hP, hQ, hne, -⟩ := incomplete_operands hG order hc.1 hd hc.2
        rcases AddIncomplete.sound (h.incomplete hc.1 w hc.2) _ _ hP hQ hp ihw with
          heq | ⟨-, hr, -⟩
        · exact absurd heq hne
        · rw [hr, partialSum_succ, add_zsmul, add_comm (partialSum m d w • G)]
      · obtain ⟨P, Q, hP, hQ, hr⟩ :=
          Add.Compact.sound (h.complete w (by omega) (fun _ => by omega))
        rw [hr, ← coords_injective (ihw.symm.trans hP), ← coords_injective (hp.symm.trans hQ),
          partialSum_succ, add_zsmul]
  rw [key m le_rfl, partialSum_last]

/-- The cells that `multiply` assigns for any digits satisfy its constraints, and the
result holds the multiple. -/
theorem complete_of_digits (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hd : ∀ w ≤ m, d w < 16) :
    ∃ (pt acc : ℕ → Fp × Fp) (ind : ℕ → Fp × Fp × Fp),
      Constraints m coeff (fun w => Window.digitBits (d w)) pt acc ind ∧
        acc m = coords ((∑ w ∈ Finset.range (m + 1), (d w : ℤ) * 16 ^ w) • G) := by
  refine ⟨fun w => coords (windowScalar m w (d w) • G), fun w => coords (partialSum m d w • G),
    fun w => (Add.Compact.indicator (partialSum m d w • G),
      Add.Compact.indicator (windowScalar m (w + 1) (d (w + 1)) • G),
      Add.Compact.indicator (partialSum m d (w + 1) • G)), ⟨?_, ?_, ?_, ?_⟩, ?_⟩
  · intro w hw
    exact Window.complete (table w hw) (hd w hw)
  · simp [partialSum]
  · intro hm w hw
    obtain ⟨hP, hQ, hne, hneg⟩ := incomplete_operands hG order hm hd hw
    have h := AddIncomplete.complete hP hQ hne hneg
    rwa [← add_zsmul, add_comm (windowScalar m (w + 1) (d (w + 1))), ← partialSum_succ] at h
  · intro w _ _
    have h := Add.Compact.assignment_constraints (partialSum m d w • G)
      (windowScalar m (w + 1) (d (w + 1)) • G)
    rwa [← add_zsmul, ← partialSum_succ] at h
  · show coords (partialSum m d m • G) = _
    rw [partialSum_last]

/-- The bit cell at position `j` of window `w`, for `n` bit cells: the cell of bit
`4 * w + j`, or zero past the last bit. -/
def windowBit (n : ℕ) (bit : ℕ → Fp) (w j : ℕ) : Fp :=
  if 4 * w + j < n then bit (4 * w + j) else 0

/-- The bit cells of a window hold the bits of a base-16 digit of the scalar. -/
theorem windowBit_eq {b : ℕ → Bool} (hb : ∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) (w : ℕ)
    {j : ℕ} (hj : j < 4) :
    windowBit n bit w j = Window.digitBits (Bits.ofBits n b / 16 ^ w % 16) j := by
  unfold windowBit Window.digitBits
  rw [testBit_digit _ _ hj]
  split_ifs with h
  · rw [hb _ h, Bits.testBit_ofBits b h]
  · rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le (Bits.ofBits_lt n b)
      (Nat.pow_le_pow_right (by norm_num) (by omega)))]
    simp

theorem ofBits_lt_sixteen_pow (hn : n ≤ 4 * (m + 1)) (b : ℕ → Bool) :
    Bits.ofBits n b < 16 ^ (m + 1) := by
  rw [show (16 : ℕ) = 2 ^ 4 by norm_num, ← pow_mul]
  exact lt_of_lt_of_le (Bits.ofBits_lt n b) (Nat.pow_le_pow_right (by norm_num) hn)

/-- What `multiply` provides for the generator `G`, over `n` bit cells and the cells of
the result: when the bit cells hold the bits `b`, the result holds the multiple of `G`
by the integer of those bits. -/
def Contract (n : ℕ) (G : Point) (bit : ℕ → Fp) (result : Fp × Fp) : Prop :=
  ∀ b : ℕ → Bool, (∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) →
    result = coords (Bits.ofBits n b • G)

/-- `multiply` over `n` bits in `m + 1` windows, for a generator other than the
identity. -/
theorem sound (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hn : n ≤ 4 * (m + 1)) (h : Constraints m coeff (windowBit n bit) pt acc ind) :
    Contract n G bit (acc m) := by
  intro b hb
  rw [sound_of_digits hG order table h (d := fun w => Bits.ofBits n b / 16 ^ w % 16)
    (fun w _ => Nat.mod_lt _ (by norm_num)) (fun w _ j hj => windowBit_eq hb w hj),
    sum_digits_cast (ofBits_lt_sixteen_pow hn b), natCast_zsmul]

/-- The cells that `multiply` assigns for any bits satisfy its constraints, and the
result holds the multiple. -/
theorem complete (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hn : n ≤ 4 * (m + 1)) (b : ℕ → Bool) :
    ∃ (pt acc : ℕ → Fp × Fp) (ind : ℕ → Fp × Fp × Fp),
      Constraints m coeff (windowBit n fun i => (((b i).toNat : ℕ) : Fp)) pt acc ind ∧
        acc m = coords (Bits.ofBits n b • G) := by
  obtain ⟨pt, acc, ind, h, hr⟩ := complete_of_digits hG order table
    (d := fun w => Bits.ofBits n b / 16 ^ w % 16) (fun w _ => Nat.mod_lt _ (by norm_num))
  refine ⟨pt, acc, ind,
    h.congr fun w _ j hj => (windowBit_eq (fun _ _ => rfl) w hj).symm, ?_⟩
  rw [hr, sum_digits_cast (ofBits_lt_sixteen_pow hn b), natCast_zsmul]

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
