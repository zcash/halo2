module

public import Halo2.Gadgets.Ecc.MulFixed.Sound.Cert
public import Halo2.Gadgets.Sinsemilla.HashToPoint.Defs

/-!
# The generator table as a literal

For a list `d` of coordinates, `rows d` is the table whose row `j` holds `j` and
`d[j]`, and `generators d` is the family of the points with those coordinates.
`check d` decides, over natural numbers, that there are at most `2^10` of them and
that each is on the curve, and `generatorTable` is its soundness: `rows d` is then the
`GeneratorTable` of `generators d`.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.HashToPoint.Cert
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc
open Halo2.Gadgets.Ecc.MulFixed.Cert (onCurve pt coords_pt pt_ne_zero)

/-- The generators with the coordinates `d`: `S(j)` has the coordinates `d[j]`. -/
def generators (d : List (ℕ × ℕ)) (j : ℕ) : Point := pt (d.getD j (0, 0))

/-- The lookup table of the coordinates `d`: row `j` holds `j` and `d[j]`. -/
def rows (d : List (ℕ × ℕ)) : List (Fp × Fp × Fp) :=
  (List.range d.length).map fun (j : ℕ) =>
    ((j : Fp), ((d.getD j (0, 0)).1 : Fp), ((d.getD j (0, 0)).2 : Fp))

/-- There are at most `2^10` coordinates, and each is on the curve. -/
def check (d : List (ℕ × ℕ)) : Bool := decide (d.length ≤ 2 ^ 10) && d.all onCurve

/-- Coordinates that pass are those of the generators of their table. -/
theorem generatorTable {d : List (ℕ × ℕ)} (h : check d = true) :
    GeneratorTable (generators d) (rows d) := by
  simp only [check, Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true] at h
  refine ⟨fun t ht => ?_⟩
  obtain ⟨j, hj, rfl⟩ := List.mem_map.1 ht
  have hj' : j < d.length := List.mem_range.1 hj
  have hon : onCurve (d.getD j (0, 0)) = true := by
    rw [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem hj', Option.getD_some]
    exact h.2 _ (List.getElem_mem hj')
  exact ⟨j, by omega, by rw [generators, coords_pt hon], pt_ne_zero hon⟩

end Halo2.Gadgets.Sinsemilla.HashToPoint.Cert
