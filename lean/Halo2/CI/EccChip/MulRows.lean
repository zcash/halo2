module

import Mathlib.Tactic.IntervalCases
import Halo2.Proofs.Reading
public import Halo2.CI.EccChip.RangeCheck
public import Halo2.Gadgets.Ecc.Mul

/-!
# The parts of `mul` in the `EccChip` fixture

The fixture transcribes `MyEccCircuit` (`halo2_gadgets/src/ecc.rs`). Each region that
`EccChip::mul` assigns in `halo2_gadgets/src/ecc/chip/mul.rs` (`Config::assign`) has
the shape `variable-base scalar mul`. This file names the cells of such a region by
the roles that `Halo2.Gadgets.Ecc.Mul.Cells` gives them, and proves from the fields of
the shape, each read by its name, the constraints of each part of the multiplication:
the two runs of incomplete additions
(`halo2_gadgets/src/ecc/chip/mul/incomplete.rs`), the three complete rounds
(`mul/complete.rs`), and the last bit (`mul.rs`).

The layout of the region, by offset: row 0 doubles the base; rows 2 to 126 are the
high half and rows 2 to 127 the low half of the incomplete additions, which share
the base cells of advice columns 0 and 1; rows 129 to 134 are the complete rounds;
row 135 is the last bit, with the result in row 136. The high half keeps its
accumulator's `x`-coordinate in advice column 3, its gradients in columns 4 and 5,
and its running sum in column 9; the low half uses columns 7, 8 and 2, and 6.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc

/-! ## The cells of the region, by role -/

/-- The base of the incomplete additions, by row: `x`-coordinate. -/
def mulXP (r : Region Fp) (i : ℕ) : Fp := r.advice 0 ((i : ℤ) + 2)
/-- The base of the incomplete additions, by row: `y`-coordinate. -/
def mulYP (r : Region Fp) (i : ℕ) : Fp := r.advice 1 ((i : ℤ) + 2)
/-- The high half: the accumulator's `x`-coordinate, by row. -/
def mulHiX (r : Region Fp) (i : ℕ) : Fp := r.advice 3 ((i : ℤ) + 2)
/-- The high half: the first gradient, by row. -/
def mulHiL1 (r : Region Fp) (i : ℕ) : Fp := r.advice 4 ((i : ℤ) + 2)
/-- The high half: the second gradient, by row. -/
def mulHiL2 (r : Region Fp) (i : ℕ) : Fp := r.advice 5 ((i : ℤ) + 2)
/-- The high half: the running sum before each row. -/
def mulHiZ (r : Region Fp) (i : ℕ) : Fp := r.advice 9 ((i : ℤ) + 1)
/-- The low half: the accumulator's `x`-coordinate, by row. -/
def mulLoX (r : Region Fp) (i : ℕ) : Fp := r.advice 7 ((i : ℤ) + 2)
/-- The low half: the first gradient, by row. -/
def mulLoL1 (r : Region Fp) (i : ℕ) : Fp := r.advice 8 ((i : ℤ) + 2)
/-- The low half: the second gradient, by row. -/
def mulLoL2 (r : Region Fp) (i : ℕ) : Fp := r.advice 2 ((i : ℤ) + 2)
/-- The low half: the running sum before each row. -/
def mulLoZ (r : Region Fp) (i : ℕ) : Fp := r.advice 6 ((i : ℤ) + 1)

/-- The base cells of each complete round. -/
def mulCBase (r : Region Fp) : ℕ → Fp × Fp
  | 0 => (r.advice 0 129, r.advice 9 130)
  | 1 => (r.advice 0 131, r.advice 9 132)
  | _ => (r.advice 0 133, r.advice 9 134)

/-- The signed `y`-coordinate of the base in each complete round. -/
def mulCYP (r : Region Fp) : ℕ → Fp
  | 0 => r.advice 1 129
  | 1 => r.advice 1 131
  | _ => r.advice 1 133

/-- The result of the first addition of each complete round. -/
def mulCSum (r : Region Fp) : ℕ → Fp × Fp
  | 0 => (r.advice 2 130, r.advice 3 130)
  | 1 => (r.advice 2 132, r.advice 3 132)
  | _ => (r.advice 2 134, r.advice 3 134)

/-- The accumulator before each complete round, and after the last. -/
def mulCAcc (r : Region Fp) : ℕ → Fp × Fp
  | 0 => (r.advice 7 128, r.advice 8 128)
  | 1 => (r.advice 2 131, r.advice 3 131)
  | 2 => (r.advice 2 133, r.advice 3 133)
  | _ => (r.advice 2 135, r.advice 3 135)

/-- The running sum before each complete round, and after the last. -/
def mulCZ (r : Region Fp) : ℕ → Fp
  | 0 => r.advice 9 129
  | 1 => r.advice 9 131
  | 2 => r.advice 9 133
  | _ => r.advice 9 135

variable {r : Region Fp}

/-! ## What the shape says, over the cells by column and offset -/

/-- The gates of the rows of the high half other than its last: rows 2 to 125. -/
theorem mul_hi_gates (hs : Shape.«variable-base scalar mul» r) :
    ∀ i : ℕ, i < 124 → Gate.«q_mul_2 == 1 checks» r ((i : ℤ) + 2) := by
  intro i hi
  interval_cases i
  each_field g := hs "q_mul_2 == 1 checks @ " 2 "" => exact g

/-- The gates of the rows of the low half other than its last: rows 2 to 126. -/
theorem mul_lo_gates (hs : Shape.«variable-base scalar mul» r) :
    ∀ i : ℕ, i < 125 → Gate.«q_mul_2 == 1 checks #1» r ((i : ℤ) + 2) := by
  intro i hi
  interval_cases i
  each_field g := hs "q_mul_2 == 1 checks #1 @ " 2 "" => exact g

section Shape
variable (hs : Shape.«variable-base scalar mul» r)
include hs

/-- The running sum starts at zero. -/
theorem mul_z_init : r.advice 9 1 = 0 :=
  hs.«z_init = 0».trans Nat.cast_zero

/-- The high half starts from the `x`-coordinate of `[2] B`. -/
theorem mul_start_hi_x : r.advice 3 2 = r.advice 2 1 :=
  hs.«starting x_a»

/-- The high half starts from the `y`-coordinate of `[2] B`. -/
theorem mul_start_hi_y : r.advice 4 1 = r.advice 3 1 :=
  hs.«starting y_a»

/-- The low half starts from the running sum of the high half. -/
theorem mul_start_lo_z : r.advice 6 1 = r.advice 9 126 :=
  hs.«starting z #1»

/-- The low half starts from the accumulator of the high half: its `x`-coordinate. -/
theorem mul_start_lo_x : r.advice 7 2 = r.advice 3 127 :=
  hs.«starting x_a #1»

/-- The low half starts from the accumulator of the high half: its `y`-coordinate. -/
theorem mul_start_lo_y : r.advice 8 1 = r.advice 4 127 :=
  hs.«starting y_a #1»

/-- The complete rounds start from the running sum of the low half. -/
theorem mul_start_complete_z : r.advice 9 129 = r.advice 6 127 :=
  hs.«Copy `z` running sum from incomplete addition»

/-- The first complete round adds to the accumulator of the low half: its `x`-coordinate. -/
theorem mul_acc129_x : r.advice 2 129 = r.advice 7 128 :=
  hs.«x_q #1»

/-- The first complete round adds to the accumulator of the low half: its `y`-coordinate. -/
theorem mul_acc129_y : r.advice 3 129 = r.advice 8 128 :=
  hs.«y_q #1»

/-- The first complete round adds the accumulator again: its `x`-coordinate. -/
theorem mul_acc130_x : r.advice 0 130 = r.advice 7 128 :=
  hs.«x_p #128»

/-- The first complete round adds the accumulator again: its `y`-coordinate. -/
theorem mul_acc130_y : r.advice 1 130 = r.advice 8 128 :=
  hs.«y_p #129»

/-- The second complete round adds its accumulator again: its `x`-coordinate. -/
theorem mul_acc132_x : r.advice 0 132 = r.advice 2 131 :=
  hs.«x_p #130»

/-- The second complete round adds its accumulator again: its `y`-coordinate. -/
theorem mul_acc132_y : r.advice 1 132 = r.advice 3 131 :=
  hs.«y_p #132»

/-- The third complete round adds its accumulator again: its `x`-coordinate. -/
theorem mul_acc134_x : r.advice 0 134 = r.advice 2 133 :=
  hs.«x_p #132»

/-- The third complete round adds its accumulator again: its `y`-coordinate. -/
theorem mul_acc134_y : r.advice 1 134 = r.advice 3 133 :=
  hs.«y_p #135»

end Shape

/-! ## The gates, over the cells by role -/

/-- A Boolean constraint of the transcription. -/
theorem mul_isBool {k : Fp} (h : IsBool k) : k * (1 - k) = 0 := by
  simpa [IsBool] using h

/-- The gate `complete addition` at an offset, over the cells of that row and the
next. -/
theorem mul_completeAdd {o : ℤ} (g : Gate.«complete addition» r o) :
    Mul.CompleteAdd (r.advice 0 o, r.advice 1 o) (r.advice 2 o, r.advice 3 o)
      (r.advice 2 (o + 1), r.advice 3 (o + 1)) :=
  ⟨r.advice 4 o, r.advice 5 o, r.advice 6 o, r.advice 7 o, r.advice 8 o,
    g.«1», g.«2», g.«3a», g.«3b», g.«3c», g.«3d», g.«4a», g.«4b», g.«5a», g.«5b», g.«6a»,
    g.«6b»⟩

/-! ## The high half -/

/-- A row of the high half other than its last. -/
theorem mul_hi_row (i : ℕ) (g : Gate.«q_mul_2 == 1 checks» r ((i : ℤ) + 2)) :
    mulXP r i - mulXP r (i + 1) = 0 ∧ mulYP r i - mulYP r (i + 1) = 0 ∧
    (mulHiZ r (i + 1) - mulHiZ r i * 2) * (1 - (mulHiZ r (i + 1) - mulHiZ r i * 2)) = 0 ∧
    mulHiL1 r i * (mulHiX r i - mulXP r i)
      - Mul.Incomplete.derivedY (mulXP r i) (mulHiX r i) (mulHiL1 r i) (mulHiL2 r i)
      + ((mulHiZ r (i + 1) - mulHiZ r i * 2) * 2 - 1) * mulYP r i = 0 ∧
    mulHiL2 r i * mulHiL2 r i - mulHiX r (i + 1)
      - (mulHiL1 r i * mulHiL1 r i - mulHiX r i - mulXP r i) - mulHiX r i = 0 ∧
    mulHiL2 r i * (mulHiX r i - mulHiX r (i + 1))
      - Mul.Incomplete.derivedY (mulXP r i) (mulHiX r i) (mulHiL1 r i) (mulHiL2 r i)
      - Mul.Incomplete.derivedY (mulXP r (i + 1)) (mulHiX r (i + 1)) (mulHiL1 r (i + 1))
        (mulHiL2 r (i + 1)) = 0 := by
  have e : ((i + 1 : ℕ) : ℤ) + 2 = (i : ℤ) + 2 + 1 := by push_cast; ring
  have e1 : ((i + 1 : ℕ) : ℤ) + 1 = (i : ℤ) + 2 := by push_cast; ring
  have e0 : (i : ℤ) + 1 = (i : ℤ) + 2 - 1 := by ring
  simp only [mulXP, mulYP, mulHiX, mulHiL1, mulHiL2, mulHiZ, Mul.Incomplete.derivedY_eq]
  rw [e, e1, e0]
  exact ⟨g.«x_p_check», g.«y_p_check», mul_isBool g.«bool_check», g.«gradient_1»,
    g.«secant_line», g.«gradient_2»⟩

/-- The last row of the high half, whose result has its `y`-coordinate in a cell. -/
theorem mul_hi_last (i : ℕ) (g : Gate.«q_mul_3 == 1 checks» r ((i : ℤ) + 2)) :
    (mulHiZ r (i + 1) - mulHiZ r i * 2) * (1 - (mulHiZ r (i + 1) - mulHiZ r i * 2)) = 0 ∧
    mulHiL1 r i * (mulHiX r i - mulXP r i)
      - Mul.Incomplete.derivedY (mulXP r i) (mulHiX r i) (mulHiL1 r i) (mulHiL2 r i)
      + ((mulHiZ r (i + 1) - mulHiZ r i * 2) * 2 - 1) * mulYP r i = 0 ∧
    mulHiL2 r i * mulHiL2 r i - mulHiX r (i + 1)
      - (mulHiL1 r i * mulHiL1 r i - mulHiX r i - mulXP r i) - mulHiX r i = 0 ∧
    mulHiL2 r i * (mulHiX r i - mulHiX r (i + 1))
      - Mul.Incomplete.derivedY (mulXP r i) (mulHiX r i) (mulHiL1 r i) (mulHiL2 r i)
      - r.advice 4 ((i : ℤ) + 2 + 1) = 0 := by
  have e : ((i + 1 : ℕ) : ℤ) + 2 = (i : ℤ) + 2 + 1 := by push_cast; ring
  have e1 : ((i + 1 : ℕ) : ℤ) + 1 = (i : ℤ) + 2 := by push_cast; ring
  have e0 : (i : ℤ) + 1 = (i : ℤ) + 2 - 1 := by ring
  simp only [mulXP, mulYP, mulHiX, mulHiL1, mulHiL2, mulHiZ, Mul.Incomplete.derivedY_eq]
  rw [e, e1, e0]
  exact ⟨mul_isBool g.«bool_check», g.«gradient_1», g.«secant_line», g.«gradient_2»⟩

/-- The high half of the incomplete additions: 125 rows from the doubled base, whose
`y`-coordinate is in the cell `y_r` of row 1, to the accumulator of row 127. -/
theorem mul_hi (hs : Shape.«variable-base scalar mul» r) :
    Mul.Incomplete.Constraints 125 (mulXP r) (mulYP r) (mulHiX r) (mulHiL1 r) (mulHiL2 r)
      (mulHiZ r) (r.advice 3 1) (r.advice 4 127) := by
  have row := fun i hi => mul_hi_row i (mul_hi_gates hs i hi)
  have last := mul_hi_last 124 hs.«q_mul_3 == 1 checks @ 126»
  have split : ∀ i < 125, i < 124 ∨ i = 124 := fun i hi => by omega
  refine ⟨?_, fun i hi => (row i (by omega)).1, fun i hi => (row i (by omega)).2.1,
    fun i hi => ?_, fun i hi => ?_, fun i hi => ?_,
    fun i hi => (row i (by omega)).2.2.2.2.2, fun i hi => ?_⟩
  · have g : r.advice 4 1 - Mul.Incomplete.derivedY (mulXP r 0) (mulHiX r 0) (mulHiL1 r 0)
        (mulHiL2 r 0) = 0 := by
      rw [Mul.Incomplete.derivedY_eq]
      exact hs.«q_mul_1 == 1 checks @ 1».«init y_a»
    rw [← mul_start_hi_y hs]
    exact g
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.1
    · exact last.1
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.2.1
    · exact last.2.1
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.2.2.1
    · exact last.2.2.1
  · obtain rfl : i = 124 := by omega
    exact last.2.2.2

/-! ## The low half -/

/-- A row of the low half other than its last. -/
theorem mul_lo_row (i : ℕ) (g : Gate.«q_mul_2 == 1 checks #1» r ((i : ℤ) + 2)) :
    mulXP r i - mulXP r (i + 1) = 0 ∧ mulYP r i - mulYP r (i + 1) = 0 ∧
    (mulLoZ r (i + 1) - mulLoZ r i * 2) * (1 - (mulLoZ r (i + 1) - mulLoZ r i * 2)) = 0 ∧
    mulLoL1 r i * (mulLoX r i - mulXP r i)
      - Mul.Incomplete.derivedY (mulXP r i) (mulLoX r i) (mulLoL1 r i) (mulLoL2 r i)
      + ((mulLoZ r (i + 1) - mulLoZ r i * 2) * 2 - 1) * mulYP r i = 0 ∧
    mulLoL2 r i * mulLoL2 r i - mulLoX r (i + 1)
      - (mulLoL1 r i * mulLoL1 r i - mulLoX r i - mulXP r i) - mulLoX r i = 0 ∧
    mulLoL2 r i * (mulLoX r i - mulLoX r (i + 1))
      - Mul.Incomplete.derivedY (mulXP r i) (mulLoX r i) (mulLoL1 r i) (mulLoL2 r i)
      - Mul.Incomplete.derivedY (mulXP r (i + 1)) (mulLoX r (i + 1)) (mulLoL1 r (i + 1))
        (mulLoL2 r (i + 1)) = 0 := by
  have e : ((i + 1 : ℕ) : ℤ) + 2 = (i : ℤ) + 2 + 1 := by push_cast; ring
  have e1 : ((i + 1 : ℕ) : ℤ) + 1 = (i : ℤ) + 2 := by push_cast; ring
  have e0 : (i : ℤ) + 1 = (i : ℤ) + 2 - 1 := by ring
  simp only [mulXP, mulYP, mulLoX, mulLoL1, mulLoL2, mulLoZ, Mul.Incomplete.derivedY_eq]
  rw [e, e1, e0]
  exact ⟨g.«x_p_check», g.«y_p_check», mul_isBool g.«bool_check», g.«gradient_1»,
    g.«secant_line», g.«gradient_2»⟩

/-- The last row of the low half, whose result has its `y`-coordinate in a cell. -/
theorem mul_lo_last (i : ℕ) (g : Gate.«q_mul_3 == 1 checks #1» r ((i : ℤ) + 2)) :
    (mulLoZ r (i + 1) - mulLoZ r i * 2) * (1 - (mulLoZ r (i + 1) - mulLoZ r i * 2)) = 0 ∧
    mulLoL1 r i * (mulLoX r i - mulXP r i)
      - Mul.Incomplete.derivedY (mulXP r i) (mulLoX r i) (mulLoL1 r i) (mulLoL2 r i)
      + ((mulLoZ r (i + 1) - mulLoZ r i * 2) * 2 - 1) * mulYP r i = 0 ∧
    mulLoL2 r i * mulLoL2 r i - mulLoX r (i + 1)
      - (mulLoL1 r i * mulLoL1 r i - mulLoX r i - mulXP r i) - mulLoX r i = 0 ∧
    mulLoL2 r i * (mulLoX r i - mulLoX r (i + 1))
      - Mul.Incomplete.derivedY (mulXP r i) (mulLoX r i) (mulLoL1 r i) (mulLoL2 r i)
      - r.advice 8 ((i : ℤ) + 2 + 1) = 0 := by
  have e : ((i + 1 : ℕ) : ℤ) + 2 = (i : ℤ) + 2 + 1 := by push_cast; ring
  have e1 : ((i + 1 : ℕ) : ℤ) + 1 = (i : ℤ) + 2 := by push_cast; ring
  have e0 : (i : ℤ) + 1 = (i : ℤ) + 2 - 1 := by ring
  simp only [mulXP, mulYP, mulLoX, mulLoL1, mulLoL2, mulLoZ, Mul.Incomplete.derivedY_eq]
  rw [e, e1, e0]
  exact ⟨mul_isBool g.«bool_check», g.«gradient_1», g.«secant_line», g.«gradient_2»⟩

/-- The low half of the incomplete additions: 126 rows from the accumulator of the
high half, whose `y`-coordinate is in row 127, to the accumulator of row 128. -/
theorem mul_lo (hs : Shape.«variable-base scalar mul» r) :
    Mul.Incomplete.Constraints 126 (mulXP r) (mulYP r) (mulLoX r) (mulLoL1 r) (mulLoL2 r)
      (mulLoZ r) (r.advice 4 127) (r.advice 8 128) := by
  have row := fun i hi => mul_lo_row i (mul_lo_gates hs i hi)
  have last := mul_lo_last 125 hs.«q_mul_3 == 1 checks #1 @ 127»
  have split : ∀ i < 126, i < 125 ∨ i = 125 := fun i hi => by omega
  refine ⟨?_, fun i hi => (row i (by omega)).1, fun i hi => (row i (by omega)).2.1,
    fun i hi => ?_, fun i hi => ?_, fun i hi => ?_,
    fun i hi => (row i (by omega)).2.2.2.2.2, fun i hi => ?_⟩
  · have g : r.advice 8 1 - Mul.Incomplete.derivedY (mulXP r 0) (mulLoX r 0) (mulLoL1 r 0)
        (mulLoL2 r 0) = 0 := by
      rw [Mul.Incomplete.derivedY_eq]
      exact hs.«q_mul_1 == 1 checks #1 @ 1».«init y_a»
    rw [← mul_start_lo_y hs]
    exact g
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.1
    · exact last.1
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.2.1
    · exact last.2.1
  · rcases split i hi with h | rfl
    · exact (row i h).2.2.2.2.1
    · exact last.2.2.1
  · obtain rfl : i = 125 := by omega
    exact last.2.2.2

/-! ## The complete rounds and the last bit -/

/-- The three complete rounds, from the accumulator of the low half. -/
theorem mul_complete (hs : Shape.«variable-base scalar mul» r) :
    ∀ i < 3, Mul.CompleteRound.Constraints (mulCBase r i) (mulCYP r i) (mulCAcc r i)
      (mulCZ r i) (mulCSum r i) (mulCAcc r (i + 1)) (mulCZ r (i + 1)) := by
  intro i hi
  interval_cases i
  · have d := hs.«Decompose scalar for complete bits of variable-base mul @ 130»
    refine ⟨mul_isBool d.«bool_check», d.«y_switch», ?_, ?_⟩
    · have a := mul_completeAdd hs.«complete addition @ 129»
      rw [mul_acc129_x hs, mul_acc129_y hs] at a
      exact a
    · have a := mul_completeAdd hs.«complete addition @ 130»
      rw [mul_acc130_x hs, mul_acc130_y hs] at a
      exact a
  · have d := hs.«Decompose scalar for complete bits of variable-base mul @ 132»
    refine ⟨mul_isBool d.«bool_check», d.«y_switch»,
      mul_completeAdd hs.«complete addition @ 131», ?_⟩
    have a := mul_completeAdd hs.«complete addition @ 132»
    rw [mul_acc132_x hs, mul_acc132_y hs] at a
    exact a
  · have d := hs.«Decompose scalar for complete bits of variable-base mul @ 134»
    refine ⟨mul_isBool d.«bool_check», d.«y_switch»,
      mul_completeAdd hs.«complete addition @ 133», ?_⟩
    have a := mul_completeAdd hs.«complete addition @ 134»
    rw [mul_acc134_x hs, mul_acc134_y hs] at a
    exact a

/-- The last bit: it reads the base from row 136 and adds the point of row 135 to the
accumulator of the complete rounds. -/
theorem mul_lsb (hs : Shape.«variable-base scalar mul» r) :
    Mul.Lsb.Constraints (r.advice 0 136, r.advice 1 136) (r.advice 0 135, r.advice 1 135)
      (mulCAcc r 3) (mulCZ r 3) (r.advice 2 136, r.advice 3 136) (r.advice 9 136) :=
  have g := hs.«LSB check @ 135»
  ⟨mul_isBool g.«bool_check», g.«lsb_x», g.«lsb_y»,
    mul_completeAdd hs.«complete addition @ 135»⟩

end Halo2.CI.EccChip
