module

public import Halo2.Gadgets.Ecc.Add
public import Halo2.Gadgets.Ecc.Mul.Incomplete

/-!
# Variable-base scalar multiplication: the complete rounds and the last bit

After the incomplete additions, the variable-base scalar multiplication of `EccChip`
(`halo2_gadgets/src/ecc/chip/mul.rs`) reads three more bits with complete additions
(`halo2_gadgets/src/ecc/chip/mul/complete.rs`, `Config::assign_region`, gate
`Decompose scalar for complete bits of variable-base mul`), and then the last bit
(`Config::process_lsb` in `mul.rs`, gate `LSB check`). Both use the gate
`complete addition` of `halo2_gadgets/src/ecc/chip/add.rs`, which
`Halo2.Gadgets.Ecc.Add` states.

Each complete round and the last bit read the base from their own cells. Nothing in
their gates relates those cells to the base that the other parts read.

This module states the constraints of a round (`CompleteRound.Constraints`) and of
the last bit (`Lsb.Constraints`). That they read their bits into the accumulator
(`CompleteRound.sound` and `Lsb.sound`) is in `Mul/Sound/Complete.lean`, and that
the cells that the chip assigns satisfy them (`CompleteRound.complete` and
`Lsb.complete`) in `Mul/Assignment.lean`.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- The gate `complete addition` holds of the operands `p`, `q` and the result `s`,
for some slope and inverses in the cells beside them. -/
def CompleteAdd (p q s : Fp × Fp) : Prop :=
  ∃ lam alpha beta gamma delta : Fp, Add.Constraints p q s lam alpha beta gamma delta

/-! ## The complete rounds -/

namespace CompleteRound

/-- The constraints of one round of `complete::Config::assign_region`, over the base
cells `base` that the round reads, the cell `y_p` that holds the `y`-coordinate of the
base with the sign that the bit chooses, the accumulator `acc` and the running sum `z`
before the round, the cells `sum` of the first addition, and the accumulator `acc'`
and the running sum `z'` after the round. The gate
`Decompose scalar for complete bits of variable-base mul` is `bool` and `y_switch`;
the two instances of the gate `complete addition` are `add_base` and `add_acc`. -/
structure Constraints (base : Fp × Fp) (y_p : Fp) (acc : Fp × Fp) (z : Fp)
    (sum acc' : Fp × Fp) (z' : Fp) : Prop where
  bool : (z' - 2 * z) * (1 - (z' - 2 * z)) = 0
  y_switch : (z' - 2 * z) * (base.2 - y_p) + (1 - (z' - 2 * z)) * (base.2 + y_p) = 0
  add_base : CompleteAdd (base.1, y_p) acc sum
  add_acc : CompleteAdd acc sum acc'

end CompleteRound

/-! ## The last bit -/

namespace Lsb

/-- The constraints of `Config::process_lsb`, over the base cells `base` that it
reads, the cells `l` of the point that it adds, the accumulator `acc` and the running
sum `z` after the complete rounds, the cells `result` of the multiplication, and the
last running sum `z0`. The gate `LSB check` is `bool`, `lsb_x`, and `lsb_y`; the gate
`complete addition` is `add`. -/
structure Constraints (base l acc : Fp × Fp) (z : Fp) (result : Fp × Fp) (z0 : Fp) : Prop where
  bool : (z0 - z * 2) * (1 - (z0 - z * 2)) = 0
  lsb_x : (z0 - z * 2) * l.1 + (1 - (z0 - z * 2)) * (l.1 - base.1) = 0
  lsb_y : (z0 - z * 2) * l.2 + (1 - (z0 - z * 2)) * (l.2 + base.2) = 0
  add : CompleteAdd l acc result

end Lsb

end Halo2.Gadgets.Ecc.Mul
