module

public import CompElliptic.Curves.Pasta

/-!
# The Pallas curve

The fields and the group that the ECC chip is defined over, as the Zcash protocol
specification gives them in § 5.4.9.6 "Pallas and Vesta": the base field `𝔽_p`,
the scalar field `𝔽_q`, and the group `ℙ` of points of `y² = x³ + 5`.

They are those of CompElliptic: the fields are its `PallasBaseField` and
`PallasScalarField`, and the group is its group of points of `Pallas.curve`, whose
addition is the chord-and-tangent law, computed on a pair of coordinates with
`(0, 0)` for the point at infinity.
-/

@[expose] public section

namespace Halo2.Gadgets.Pasta
open CompElliptic.Fields.Pasta CompElliptic.Curves.Pasta CompElliptic.CurveForms.ShortWeierstrass

/-- `p = 2^254 + t_p`, the order of the base field (`q_ℙ` in the protocol specification). -/
abbrev p : ℕ := 0x40000000000000000000000000000000224698fc094cf91b992d30ed00000001

/-- `t_p = p - 2^254`. -/
def tp : ℕ := 0x224698fc094cf91b992d30ed00000001

/-- The modulus of the base field is `2^254 + t_p`. -/
theorem p_eq : p = 2 ^ 254 + tp := by
  unfold p tp
  norm_num

/-- `q = 2^254 + t_q`, the order of the group, and of the scalar field (`r_ℙ` in the
protocol specification). -/
abbrev q : ℕ := 0x40000000000000000000000000000000224698fc0994a8dd8c46eb2100000001

/-- `𝔽_p`, the base field. -/
abbrev Fp := ZMod p

/-- `𝔽_q`, the scalar field. -/
abbrev Fq := ZMod q

/-- The orders are those of the fields of CompElliptic, so that `Fp` and `Fq` are its
fields. -/
example : p = PALLAS_BASE_CARD ∧ q = PALLAS_SCALAR_CARD := ⟨rfl, rfl⟩

/-- The curve `y² = x³ + 5` over the base field. -/
abbrev curve : SWCurve Fp := Pallas.curve

/-- `ℙ`, the group of points of the curve, with the point at infinity as its zero. -/
abbrev Point := SWPoint curve

/-- A pair of coordinates satisfies `y² = x³ + 5`. -/
def OnCurve (xy : Fp × Fp) : Prop := xy.2 ^ 2 = xy.1 ^ 3 + 5

end Halo2.Gadgets.Pasta
