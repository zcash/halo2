module

public import Halo2.Gadgets.Ecc.Basic

/-!
# Compact complete addition: the definitions of its statements

The coordinates `sumX`, `sumY`, and `sumZ` of the sum that the gate
`complete Pallas addition` evaluates, the indicator that the chip assigns for a point
(`indicator`), and what the formulas compute on the cells of two points (`Computes`).
This module holds definitions only.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.AddCompact
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The `X` coordinate of the sum of the operands `p` and `q` with the indicators
`ip` and `iq`. -/
def sumX (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  (p.1 * (q.2 + iq) + q.1 * (p.2 + ip)) * ((p.2 + ip) * (q.2 + iq) - (1 - ip) * (1 - iq) * 15)
    - ((p.2 + ip) * (1 - iq) + (q.2 + iq) * (1 - ip)) * ((p.1 * (1 - iq) + q.1 * (1 - ip)) * 15)

/-- The `Y` coordinate of the sum. -/
def sumY (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  ((p.2 + ip) * (q.2 + iq) + (1 - ip) * (1 - iq) * 15)
      * ((p.2 + ip) * (q.2 + iq) - (1 - ip) * (1 - iq) * 15)
    + p.1 * q.1 * 3 * ((p.1 * (1 - iq) + q.1 * (1 - ip)) * 15)

/-- The `Z` coordinate of the sum. -/
def sumZ (p q : Fp × Fp) (ip iq : Fp) : Fp :=
  ((p.2 + ip) * (1 - iq) + (q.2 + iq) * (1 - ip))
      * ((p.2 + ip) * (q.2 + iq) + (1 - ip) * (1 - iq) * 15)
    + p.1 * q.1 * 3 * (p.1 * (q.2 + iq) + q.1 * (p.2 + ip))

/-- The indicator that the chip assigns for a point. -/
noncomputable def indicator (P : Point) : Fp := open Classical in if P = 0 then 1 else 0

/-- What the formulas compute on the cells of two points `P` and `Q`, with the
indicators of the points: nothing but `sumY` when the sum is the identity, and
otherwise the coordinates of the sum, each scaled by `sumZ`. -/
def Computes (P Q : Point) (p q : Fp × Fp) (ip iq : Fp) : Prop :=
  (P + Q = 0 ∧ sumX p q ip iq = 0 ∧ sumZ p q ip iq = 0 ∧ sumY p q ip iq ≠ 0) ∨
    (P + Q ≠ 0 ∧ sumZ p q ip iq ≠ 0 ∧
      sumX p q ip iq = (coords (P + Q)).1 * sumZ p q ip iq ∧
      sumY p q ip iq = (coords (P + Q)).2 * sumZ p q ip iq)

end Halo2.Gadgets.Ecc.AddCompact
