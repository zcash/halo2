module

import Mathlib.Tactic.IntervalCases
public import Halo2.CI.EccChip.Transcription
import Halo2.Proofs.Reading
public import Halo2.Gadgets.Utilities.RunningSum

/-!
# Check of the running-sum decomposition against the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). Its signed
short fixed-base multiplications decompose the 64-bit magnitude into 22 windows
of 3 bits with `RunningSumConfig::copy_decompose`
(`halo2_gadgets/src/utilities/decompose_running_sum.rs`) in strict mode, inside
the regions of shape `Short fixed-base mul (incomplete addition)`: the running
sum is in advice column 4, at offsets 0 to 22. The theorem proves the
instruction's contract from the shape, over the cells of that column.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Utilities

/-- The running sum of a fixed-base multiplication region: the cells of advice
column 4, by offset. -/
def runningSumCells (r : Region Fp) (i : ℕ) : Fp := r.advice 4 i

/-- The gate `range check` at an offset of a region is the range check of the
window of the running sum at that offset. -/
theorem runningSum_window {r : Region Fp} (i : ℕ) (g : Gate.«range check» r i) :
    InRange (2 ^ 3) (runningSumCells r i - runningSumCells r (i + 1) * ((2 ^ 3 : ℕ) : Fp)) :=
  g.«constraint»

/-- The strict decomposition of a short fixed-base multiplication: its running sum
decomposes the magnitude into 22 windows of 3 bits and ends in zero. -/
theorem copy_decompose_contract {r : Region Fp}
    (h : Shape.«Short fixed-base mul (incomplete addition)» r) :
    RunningSum.Decompose.Contract 3 22 true (runningSumCells r) := by
  refine RunningSum.Decompose.sound ⟨fun i hi => ?_, fun _ => ?_⟩
  · apply runningSum_window
    interval_cases i
    each_field g := h "range check @ " 0 "" => exact g
  · exact h.«z_22».trans Nat.cast_zero

/-- The magnitude of a short fixed-base multiplication is below `2^66`, and its
windows are its digits in radix 8. -/
theorem copy_decompose_digits {r : Region Fp}
    (h : Shape.«Short fixed-base mul (incomplete addition)» r) :
    Below (2 ^ 66) (runningSumCells r 0) ∧
      ∀ i < 22, RunningSum.window 3 (runningSumCells r) i = (runningSumCells r 0).val / 8 ^ i % 8 := by
  have c := copy_decompose_contract h
  refine ⟨c.below (Nat.zero_le _), fun i hi => ?_⟩
  exact c.window_eq_digit (by unfold p; norm_num) hi

/-- In the circuit, the running sum of the first short fixed-base multiplication
(the call `random [a]B #1` of `signed short fixed-base scalar mul`) satisfies the
contract of the strict decomposition. -/
theorem copy_decompose_contract_random {c : Circuit.Cells Fp} {instances : Nat → Nat → Fp}
    (h : Circuit c instances) :
    RunningSum.Decompose.Contract 3 22 true
      (runningSumCells c.«signed short fixed-base scalar mul».«random [a]B #1».«Short fixed-base mul (incomplete addition)») :=
  copy_decompose_contract
    h.«signed short fixed-base scalar mul».«random [a]B #1».«Short fixed-base mul (incomplete addition)»

end Halo2.CI.EccChip
