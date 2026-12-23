module

public import Halo2.CI.EccChip.MulFixedBaseFieldElem
public import Halo2.Gadgets.Pasta.Order

/-!
# Fixed-base scalar multiplication by a base-field element from the `EccChip` circuit alone

The first call of `FixedPointBaseField::mul` in `MyEccCircuit`
(`test_mul_fixed_base_field` in
`halo2_gadgets/src/ecc/chip/mul_fixed/base_field_elem.rs`, the multiplication by a
random element) loads its input in the region `random base field element` of the
namespace `fixed-base scalar mul with base field element`, and is the namespace
`random [a]B #0` there, of the component `ecc.mul_fixed.base_field_elem`. The circuit
states what the component states of the call, and the namespace around it has the
equality that copies the loaded cell into it, a field named after the copy. So the
contract of the instruction, over the loaded input cell, follows from
`Circuit c instances` and the window table.
-/

@[expose] public section

namespace Halo2.CI.EccChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Ecc.MulFixed

variable {c : Circuit.Cells Fp} {instances : ℕ → ℕ → Fp}

/-- The call `random [a]B #0` multiplies the base by the element loaded in the region
`random base field element`: the output cells of the second region of the call hold
`[α] B` for the integer `α` that the cell holds. -/
theorem mulFixedBaseField_circuit {B : Point} (T : IsWindowTable 84 B baseFieldTable)
    (h : Circuit c instances) :
    BaseFieldElem.Contract B
      (Cell.«load private».«load private»
        c.«fixed-base scalar mul with base field element».«random base field element»)
      (Cell.«Base-field elem fixed-base mul (complete addition)».«x_r»
          c.«fixed-base scalar mul with base field element».«random [a]B #0».«Base-field elem fixed-base mul (complete addition)»,
        Cell.«Base-field elem fixed-base mul (complete addition)».«y_r»
          c.«fixed-base scalar mul with base field element».«random [a]B #0».«Base-field elem fixed-base mul (complete addition)») := by
  have hn := h.«fixed-base scalar mul with base field element»
  rw [← hn.«random [a]B #0 / Base-field elem fixed-base mul (incomplete addition) / copy z_0 = alpha»]
  exact mulFixedBaseField_contract T hn.«random [a]B #0»

end Halo2.CI.EccChip
