module

public import Halo2.Gadgets.Pasta.Curve

/-!
# Fixed-base scalar multiplication by a base-field element: definitions

The constant `t_p` of the canonicity checks of
`halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`, which the statement of
`Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem` and both directions of its proof use.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
open Halo2.Gadgets.Pasta

/-- `t_p = p - 2^254`. -/
def tp : ℕ := 0x224698fc094cf91b992d30ed00000001

theorem p_eq : p = 2 ^ 254 + tp := by
  unfold p tp
  norm_num

end Halo2.Gadgets.Ecc.MulFixed.BaseFieldElem
