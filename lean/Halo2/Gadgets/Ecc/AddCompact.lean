module

public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.AddCompact.Defs
public import Halo2.Gadgets.Ecc.AddCompact.Lemmas
public import Halo2.Gadgets.Ecc.AddCompact.Sound
public import Halo2.Gadgets.Ecc.AddCompact.Assignment
public import Halo2.Gadgets.Utilities.Lemmas

/-!
# Compact complete addition

The gate `complete Pallas addition` of `CompactAddition`
(`halo2_gadgets/src/ecc/chip/add/compact.rs`), which `CompleteAddChip` and
`CompleteCurveChip` configure for the instruction `add`. It copies the two operands
into one row, witnesses beside them one indicator for each operand and one for the
sum, each `1` for the identity and `0` otherwise, and assigns the sum to the next
row.

The gate reads an operand `(x, y)` with the indicator `i` as the projective point
`(x : y + i : 1 - i)`, which is `(0 : 1 : 0)` for the identity, and evaluates the
complete addition formulas of Renes, Costello, and Batina (Algorithm 7, for `a = 0`)
on the two. `sumX`, `sumY`, and `sumZ` are the coordinates of the result.

What the gate establishes (`sound`): the operand cells hold points, and the result
cells hold their sum in the group, in every case of the group law. Unlike the gate
`complete addition` (`Halo2/Gadgets/Ecc/Add.lean`), this gate itself makes the
operands points, so its contract has no precondition, and it implies the contract
of that gate (`Contract.add`).

The formulas are complete because the curve has no point with `y = 0`: for points
`P` and `Q` with different `x`-coordinates, `sumZ` is the `y`-coordinate of `P - Q`
times the cube of the difference of the `x`-coordinates, and for `Q = -P`, `sumY` is
the `y`-coordinate of `2P` times the cube of that of `2y`.

Conversely, the cells of any two points and of their sum satisfy the gate
(`assignment_constraints`), with the indicators that the chip assigns (`indicator`).
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddCompact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- What `add` provides, over the operands `p`, `q` and the result `r` (each a pair
of cells): the operands hold points, and the result holds their sum. -/
def Contract (p q r : Fp × Fp) : Prop :=
  ∃ P Q : Point, p = coords P ∧ q = coords Q ∧ r = coords (P + Q)

/-- The contract of the compact gate implies that of the gate `complete addition`. -/
theorem Contract.add {p q r : Fp × Fp} (h : Contract p q r) : Add.Contract p q r := by
  obtain ⟨P, Q, hp, hq, hr⟩ := h
  intro P' Q' hp' hq'
  rw [coords_injective (hp'.symm.trans hp), coords_injective (hq'.symm.trans hq)]
  exact hr

/-- The gate `complete Pallas addition`, over the operands, the result, and the
witnessed indicators of the operands and of the result. -/
structure Constraints (p q r : Fp × Fp) (ip iq ir : Fp) : Prop where
  p_bool : IsBool ip
  p_x : ip * p.1 = 0
  p_y : ip * p.2 = 0
  p_curve : p.2 * p.2 - p.1 * p.1 * p.1 - (1 - ip) * 5 = 0
  q_bool : IsBool iq
  q_x : iq * q.1 = 0
  q_y : iq * q.2 = 0
  q_curve : q.2 * q.2 - q.1 * q.1 * q.1 - (1 - iq) * 5 = 0
  r_bool : IsBool ir
  r_x : ir * r.1 = 0
  r_y : ir * r.2 = 0
  r_z : ir * sumZ p q ip iq = 0
  x : sumX p q ip iq - r.1 * sumZ p q ip iq = 0
  y : (1 - ir) * sumY p q ip iq - r.2 * sumZ p q ip iq = 0


/-- The gate `complete Pallas addition` establishes the contract of `add`. -/
theorem sound {p q r : Fp × Fp} {ip iq ir : Fp} (h : Constraints p q r ip iq ir) :
    Contract p q r := by
  obtain ⟨P, rfl, rfl⟩ := operand h.p_bool h.p_x h.p_y h.p_curve
  obtain ⟨Q, rfl, rfl⟩ := operand h.q_bool h.q_x h.q_y h.q_curve
  exact ⟨P, Q, rfl, rfl, sound_of_points h.r_x h.r_y h.r_z h.x h.y⟩

/-- The cells of any two points and of their sum satisfy the gate
`complete Pallas addition`, with the indicators that `add` assigns. There is no
exceptional case. -/
theorem assignment_constraints (P Q : Point) :
    Constraints (coords P) (coords Q) (coords (P + Q)) (indicator P) (indicator Q)
      (indicator (P + Q)) := by
  obtain ⟨pb, px, py, pc⟩ := operand_constraints P
  obtain ⟨qb, qx, qy, qc⟩ := operand_constraints Q
  obtain ⟨rb, rx, ry, -⟩ := operand_constraints (P + Q)
  rcases computes P Q with ⟨h0, hx, hz, -⟩ | ⟨h0, -, hx, hy⟩
  · have hi : indicator (P + Q) = 1 := by rw [h0, indicator_zero]
    refine ⟨pb, px, py, pc, qb, qx, qy, qc, rb, rx, ry, ?_, ?_, ?_⟩
    · rw [hz, mul_zero]
    · rw [hx, hz, mul_zero, sub_zero]
    · rw [hi, hz]
      ring
  · have hi := indicator_of_ne_zero h0
    refine ⟨pb, px, py, pc, qb, qx, qy, qc, rb, rx, ry, ?_, ?_, ?_⟩
    · rw [hi, zero_mul]
    · linear_combination hx
    · rw [hi]
      linear_combination hy

/-- The cells of any two points and of their sum satisfy the gate, with some
indicators: those of `assignment_constraints`. -/
theorem complete (P Q : Point) :
    ∃ ip iq ir : Fp, Constraints (coords P) (coords Q) (coords (P + Q)) ip iq ir :=
  ⟨_, _, _, assignment_constraints P Q⟩

end Halo2.Gadgets.Ecc.AddCompact
