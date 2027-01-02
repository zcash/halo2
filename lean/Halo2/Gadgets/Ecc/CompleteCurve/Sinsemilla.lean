module

public import Halo2.Gadgets.Ecc.CompleteCurve.Mul
public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Defs
public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Lemmas
public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Sound
public import Halo2.Gadgets.Ecc.CompleteCurve.Sinsemilla.Assignment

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

namespace SinsemillaHash

/-- What `sinsemilla_hash` provides for the generators `S` and `Q`, over `n` bit cells
and the cells of the result: when the bit cells hold the message `M`,
`SinsemillaHashToPoint` of `M` is a point, the result holds it, and it is not the
identity. -/
def Contract (n : ℕ) (S : ℕ → Point) (Q : Point) (bit : ℕ → Fp) (result : Fp × Fp) : Prop :=
  ∀ M : List Bool, M.length = n → (∀ i < n, bit i = (((M.getD i false).toNat : ℕ) : Fp)) →
    ∃ P : Point, Sinsemilla.hashToPoint S Q M = some P ∧ result = coords P ∧ P ≠ 0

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
    (hm : Multiply.Contract r R bit blind) (ha : AddCompact.Contract hash blind result) :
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
