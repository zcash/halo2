module

public import Halo2.Gadgets.Ecc.AddCompact
public import Halo2.Gadgets.Ecc.AddIncomplete
public import Halo2.Gadgets.Utilities.Reduction
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.SelectVariable
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Window
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Defs
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Lemmas
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Sound
public import Halo2.Gadgets.Ecc.CompleteCurve.Mul.Assignment

/-!
# Scalar multiplication over checked bits

The scalar multiplications of `CompleteCurveConfig`
(`halo2_gadgets/src/ecc/chip/complete_curve.rs`), each as the constraints it lays out
and the contract they establish. Both take the scalar as bits that the reduction chip
has checked, least significant first, which is what the type `CheckedBit` records in
the chip.

- `MultiplyVariable` is `multiply_variable`: a multiple of a point that a cell holds,
  by doubling and adding with complete addition from the most significant bit down,
  over the gate `SelectVariable`
  (`Halo2/Gadgets/Ecc/CompleteCurve/Mul/SelectVariable.lean`).
- `Multiply` is `multiply`: a multiple of a generator that the circuit fixes, from one
  window for every four bits, over the gate `Window`
  (`Halo2/Gadgets/Ecc/CompleteCurve/Mul/Window.lean`).

The other instructions of the chip are instructions of other chips. `point` is
`WitnessPoint`, `nonidentity_point` is `WitnessPointNonId`, `add` is `AddCompact`,
and `multiply_variable_base_field` is `Mul` with the base anchored.

With at most 64 windows, `multiply` adds every window below the last with incomplete
addition. The table of such a window `w` holds `[(d + 2) * 16 ^ w] G` for the digit
`d`, so that no entry is the identity, and the table of the last window takes the sum
of those offsets away. The accumulator below window `w` is then a multiple of `G` by a
positive integer below `2 * 16 ^ w`, and the entry of window `w` a multiple by one of
at least that, so the two are neither equal nor opposite
(`Multiply.incomplete_operands`). With more windows, every table holds
`[d * 16 ^ w] G` and every addition is complete.

What the coefficients that a region fixes say of the generator is the hypothesis
`WindowTable` of `Multiply.sound`: a statement about the generator and numbers only.

Each instruction has `sound`, and `complete` for the converse.

With no bits, each instruction assigns the identity as a constant, and lays out no
gate of its own.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.CompleteCurve
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities.Reduction

namespace MultiplyVariable

variable {m : ℕ} {bit : ℕ → Fp} {base : Fp × Fp} {sel dbl acc : ℕ → Fp × Fp}
  {ind ind' : ℕ → Fp × Fp × Fp}

/-- What `multiply_variable` provides, over `n` bit cells, the cells of the base, and
the cells of the result: when the bit cells hold the bits `b` and the base holds the
point `B`, the result holds the multiple of `B` by the integer of those bits. -/
def Contract (n : ℕ) (bit : ℕ → Fp) (base result : Fp × Fp) : Prop :=
  ∀ (b : ℕ → Bool) (B : Point), (∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) →
    base = coords B → result = coords (Bits.ofBits n b • B)

/-- The constraints of `multiply_variable` over the `m + 1` bit cells `bit` and the
cells `base`. For bit `i`, `sel i` are the cells of the selected point, and `acc i`
those of the accumulator once bit `i` is added. Below the top bit, `dbl i` are the
cells of the double of the accumulator above, and `ind i` and `ind' i` the indicators
of the two additions. The result is `acc 0`. -/
structure Constraints (m : ℕ) (bit : ℕ → Fp) (base : Fp × Fp) (sel dbl acc : ℕ → Fp × Fp)
    (ind ind' : ℕ → Fp × Fp × Fp) : Prop where
  select : ∀ i ≤ m, SelectVariable.Constraints (bit i) base (sel i)
  first : acc m = sel m
  double : ∀ i < m, AddCompact.Constraints (acc (i + 1)) (acc (i + 1)) (dbl i)
    (ind i).1 (ind i).2.1 (ind i).2.2
  add : ∀ i < m, AddCompact.Constraints (dbl i) (sel i) (acc i)
    (ind' i).1 (ind' i).2.1 (ind' i).2.2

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
      obtain ⟨P, Q, hP, hQ, hr⟩ := AddCompact.sound (h.double i him)
      obtain ⟨P', Q', hP', hQ', hr'⟩ := AddCompact.sound (h.add i him)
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
    fun i => (AddCompact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      AddCompact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      AddCompact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B)),
    fun i => (AddCompact.indicator ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B),
      AddCompact.indicator ((b i).toNat • B),
      AddCompact.indicator ((Bits.ofBits (m + 1) b / 2 ^ i) • B)), ⟨?_, ?_, ?_, ?_⟩, ?_⟩
  · intro i _
    exact SelectVariable.complete (b i) B
  · show coords ((Bits.ofBits (m + 1) b / 2 ^ m) • B) = coords ((b m).toNat • B)
    rw [ofBits_div_top]
  · intro i _
    exact AddCompact.assignment_constraints _ _
  · intro i hi
    have e : (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B
        + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B + (b i).toNat • B
        = (Bits.ofBits (m + 1) b / 2 ^ i) • B := by
      rw [div_two_pow _ i, Bits.testBit_ofBits b (by omega), two_mul, add_nsmul, add_nsmul]
    have h := AddCompact.assignment_constraints
      ((Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B + (Bits.ofBits (m + 1) b / 2 ^ (i + 1)) • B)
      ((b i).toNat • B)
    rwa [e] at h
  · simp

end MultiplyVariable

namespace Multiply

variable {m n : ℕ} {G : Point} {coeff : ℕ → ℕ → Fp × Fp} {pt acc : ℕ → Fp × Fp}
  {ind : ℕ → Fp × Fp × Fp} {bit : ℕ → Fp}

/-- What `multiply` provides for the generator `G`, over `n` bit cells and the cells of
the result: when the bit cells hold the bits `b`, the result holds the multiple of `G`
by the integer of those bits. -/
def Contract (n : ℕ) (G : Point) (bit : ℕ → Fp) (result : Fp × Fp) : Prop :=
  ∀ b : ℕ → Bool, (∀ i < n, bit i = (((b i).toNat : ℕ) : Fp)) →
    result = coords (Bits.ofBits n b • G)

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
    AddCompact.Constraints (acc w) (pt (w + 1)) (acc (w + 1)) (ind w).1 (ind w).2.1 (ind w).2.2

/-- `multiply` over `n` bits in `m + 1` windows, for a generator other than the
identity. -/
theorem sound (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hn : n ≤ 4 * (m + 1)) (h : Constraints m coeff (windowBit n bit) pt acc ind) :
    Contract n G bit (acc m) := by
  intro b hb
  rw [sound_of_digits hG order table h.window h.first h.incomplete h.complete
    (d := fun w => Bits.ofBits n b / 16 ^ w % 16)
    (fun w _ => Nat.mod_lt _ (by norm_num)) (fun w _ j hj => windowBit_eq hb w hj),
    sum_digits_cast (ofBits_lt_sixteen_pow hn b), natCast_zsmul]

/-- The cells that `multiply` assigns for any bits satisfy its constraints, and the
result holds the multiple. -/
theorem complete (hG : G ≠ 0) (order : q • G = 0) (table : WindowTable m G coeff)
    (hn : n ≤ 4 * (m + 1)) (b : ℕ → Bool) :
    ∃ (pt acc : ℕ → Fp × Fp) (ind : ℕ → Fp × Fp × Fp),
      Constraints m coeff (windowBit n fun i => (((b i).toNat : ℕ) : Fp)) pt acc ind ∧
        acc m = coords (Bits.ofBits n b • G) := by
  obtain ⟨pt, acc, ind, ⟨hw, hf, hi, hc⟩, hr⟩ := complete_of_digits hG order table
    (d := fun w => Bits.ofBits n b / 16 ^ w % 16) (fun w _ => Nat.mod_lt _ (by norm_num))
  refine ⟨pt, acc, ind,
    ⟨fun w hw' => (hw w hw').congr fun j hj => (windowBit_eq (fun _ _ => rfl) w hj).symm, hf, hi,
      hc⟩, ?_⟩
  rw [hr, sum_digits_cast (ofBits_lt_sixteen_pow hn b), natCast_zsmul]

end Multiply

end Halo2.Gadgets.Ecc.CompleteCurve
