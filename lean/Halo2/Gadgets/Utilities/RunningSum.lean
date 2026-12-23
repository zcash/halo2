module

public import Halo2.Gadgets.Utilities.Lemmas
public import Halo2.Gadgets.Utilities.RunningSum.Defs
public import Halo2.Gadgets.Utilities.RunningSum.Sound
public import Halo2.Gadgets.Utilities.RunningSum.Assignment
public import Halo2.Gadgets.Utilities.Sound

/-!
# Running-sum decomposition

`RunningSumConfig` (`halo2_gadgets/src/utilities/decompose_running_sum.rs`)
decomposes a field element `α` into `n` windows of `w` bits. Its instructions
`witness_decompose` and `copy_decompose` lay out a column of cells
`z_0 = α, z_1, …, z_n`, and its gate range-checks each window
`k_i = z_i - 2^w * z_{i+1}` to `w` bits. In strict mode the last cell `z_n` is
constrained to zero.

The running sum is stated here over a cell function `z : ℕ → Fp`, with `z i` the
cell `z_i`, so that it applies to any column and offset of any region: a user
instantiates `z` with `fun i => r.advice c (o + i)`. The same statement is the
contract of the lookup range check (`Halo2.Gadgets.Utilities.LookupRangeCheck`),
whose windows are range-checked by a lookup instead of a gate, and it is what the
fixed-base scalar multiplications and the Sinsemilla message pieces rely on.

What the chip establishes: every window is a `w`-bit number, and `z_i` is the
number whose digits in radix `2^w` are the windows from `i` on, plus
`2^(w (n - i)) * z_n`. In strict mode `z_n = 0`, so `α` is below `2^(w n)`, and
when `2^(w n)` does not exceed the modulus the windows are the digits of `α`. When
it does exceed the modulus (85 windows of 3 bits), the windows are the digits of
some representative of `α` modulo `p`, not necessarily the canonical one. In
non-strict mode nothing bounds `z_n`, hence nothing bounds `α`.

This module is the interface of the gadget: `Decompose.Contract`,
`Decompose.Constraints`, `Decompose.sound`, `Decompose.complete`, the variant `Decompose.contract_of_below`
of `sound` for windows that are range-checked by other means, and the corollaries of
the contract. The definitions `value` and `window` are in `RunningSum/Defs.lean`: what is
claimed is in this module and that one. The lemmas of the proofs of `sound` are in
`RunningSum/Sound.lean`, and those of `complete` in `RunningSum/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Utilities.RunningSum
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

namespace Decompose

/-- What `witness_decompose` and `copy_decompose` provide, over the running sum
`z_0, …, z_n` that they return (`z 0` is the decomposed element `α`): the windows
`k_i = z_i - 2^w * z_{i+1}` are `w`-bit numbers, each `z_i` is the number whose
digits in radix `2^w` are the windows from `i` on plus `z_n` shifted past them,
and in strict mode `z_n = 0`. -/
def Contract (w n : ℕ) (strict : Bool) (z : ℕ → Fp) : Prop :=
  (∀ i < n, window w z i < 2 ^ w) ∧
  (∀ i ≤ n, z i = ((value (2 ^ w) (window w z) (n - i) i : ℕ) : Fp) +
    z n * (((2 ^ w) ^ (n - i) : ℕ) : Fp)) ∧
  (strict = true → z n = 0)

/-- The constraints of a running-sum decomposition: the gate `range check` on each
of the `n` rows, and in strict mode the constant zero in the last cell. -/
structure Constraints (w n : ℕ) (strict : Bool) (z : ℕ → Fp) : Prop where
  /-- Each window satisfies the range check to `2^w`. -/
  window : ∀ i < n, InRange (2 ^ w) (z i - z (i + 1) * ((2 ^ w : ℕ) : Fp))
  /-- In strict mode the last running sum is zero. -/
  final : strict = true → z n = 0

/-- A running sum whose windows are `w`-bit words, however that is checked,
satisfies the contract. -/
theorem contract_of_below {w n : ℕ} {strict : Bool} {z : ℕ → Fp}
    (hw : ∀ i < n, Below (2 ^ w) (z i - z (i + 1) * ((2 ^ w : ℕ) : Fp)))
    (hf : strict = true → z n = 0) : Contract w n strict z := by
  refine ⟨fun i hi => (hw i hi).val_lt, fun i hi => ?_, hf⟩
  exact eq_value (b := 2 ^ w) (d := RunningSum.window w z) (n := n)
    (fun j _ => (window_cast w z j).symm) (n - i) i (by omega)

/-- The gates of a running-sum decomposition establish its contract. -/
theorem sound {w n : ℕ} {strict : Bool} {z : ℕ → Fp} (h : Constraints w n strict z) :
    Contract w n strict z :=
  contract_of_below (fun i hi => below_of_inRange (Nat.pow_pos (by decide)) (h.window i hi))
    h.final

/-- The running sum of an element satisfies the constraints: of any element when
not strict, and of an element below `2^(w n)` in strict mode. It starts at the
element (`sums_zero`). -/
theorem complete {w n : ℕ} {strict : Bool} {x : Fp}
    (hx : strict = true → Below ((2 ^ w) ^ n) x) : Constraints w n strict (sums w x) :=
  ⟨fun i _ => inRange_of_below (sums_window_below w x i), fun hs => sums_eq_zero (hx hs)⟩

namespace Contract

variable {w n : ℕ} {strict : Bool} {z : ℕ → Fp}

/-- One step of the running sum. -/
theorem step (_ : Contract w n strict z) (i : ℕ) :
    z i = ((RunningSum.window w z i : ℕ) : Fp) + z (i + 1) * ((2 ^ w : ℕ) : Fp) := by
  rw [window_cast]
  ring

/-- The number that the windows from `i` on are the digits of is below
`2^(w (n - i))`. -/
theorem value_lt (h : Contract w n strict z) (i : ℕ) :
    value (2 ^ w) (RunningSum.window w z) (n - i) i < (2 ^ w) ^ (n - i) :=
  RunningSum.value_lt _ _ fun j _ hj => h.1 j (by omega)

/-- A bound on the last cell gives one on every cell: in non-strict mode this is
what remains for the caller to supply. -/
theorem below_mul (h : Contract w n strict z) {c : ℕ} (hz : Below c (z n)) {i : ℕ} (hi : i ≤ n) :
    Below ((2 ^ w) ^ (n - i) * c) (z i) := by
  rw [h.2.1 i hi]
  exact Below.radix (Below.natCast (h.value_lt i)) hz

/-- In strict mode, each cell holds the number whose digits are the windows from
it on. -/
theorem eq_value (h : Contract w n true z) {i : ℕ} (hi : i ≤ n) :
    z i = ((value (2 ^ w) (RunningSum.window w z) (n - i) i : ℕ) : Fp) := by
  rw [h.2.1 i hi, h.2.2 rfl, zero_mul, add_zero]

/-- In strict mode, the cell `z_i` is below `2^(w (n - i))`; in particular the
decomposed element `z_0` is below `2^(w n)`. -/
theorem below (h : Contract w n true z) {i : ℕ} (hi : i ≤ n) :
    Below ((2 ^ w) ^ (n - i)) (z i) := by
  rw [h.eq_value hi]
  exact Below.natCast (h.value_lt i)

/-- In strict mode, when `2^(w n)` does not exceed the modulus, the decomposed
element is, as a number, the one whose digits are the windows. -/
theorem val_eq (h : Contract w n true z) (hp : (2 ^ w) ^ n ≤ p) :
    (z 0).val = value (2 ^ w) (RunningSum.window w z) n 0 := by
  have hv := h.value_lt 0
  rw [h.eq_value (Nat.zero_le n), ZMod.val_natCast, Nat.sub_zero] at *
  exact Nat.mod_eq_of_lt (Nat.lt_of_lt_of_le hv hp)

/-- In strict mode, when `2^(w n)` does not exceed the modulus, the windows are the
digits in radix `2^w` of the decomposed element. -/
theorem window_eq_digit (h : Contract w n true z) (hp : (2 ^ w) ^ n ≤ p) {i : ℕ} (hi : i < n) :
    RunningSum.window w z i = (z 0).val / (2 ^ w) ^ i % 2 ^ w := by
  rw [h.val_eq hp, value_digit 0 (fun j _ hj => h.1 j (by omega)) hi, Nat.zero_add]

end Contract

end Decompose

end Halo2.Gadgets.Utilities.RunningSum
