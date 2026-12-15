module

public import Halo2.CI.SinsemillaChip.Commit
public import Halo2.CI.SinsemillaChip.HashRegion
public import Halo2.CI.SinsemillaChip.CommitHashRegion
public import Halo2.CI.SinsemillaChip.MulFixedTable
public import Halo2.Gadgets.Ecc.WitnessPoint
public import Halo2.Gadgets.Ecc.MulFixed.Table
public import Halo2.Proofs.Assigning

/-!
# Regions of the `SinsemillaChip` fixture are satisfiable

The fixture transcribes `MySinsemillaCircuit` (`halo2_gadgets/src/sinsemilla.rs`).
For each shape of the fixture but the two `hash_to_point` shapes, this module has a
region with given cells in the columns of the chip (`…Region`), and proves the shape
of it from the constraints of the gadget.

- `pieceRegion` and `pieceRegion'` are the `witness message piece` regions of the two
  Sinsemilla chips, and `pointRegion` is a "witness non-identity point" region.
- `addRegion` is a region of the gate "complete addition", which is laid out by the
  final addition of the commitment (`gate_of_add`) and by the addition of the last
  window of the fixed-base multiplication (`gate_of_completeAdd`).
- `mulRegion` is the "Full-width fixed-base mul (incomplete addition)" region, whose
  fixed columns hold `fullWidthTable` of `MulFixedTable.lean`, which
  `scripts/ci/mulfixed_gen_tables.py` lifts from the shape. `mulRegion_shape` proves
  the shape from `MulFixed.Rows` and the range constraint of each window: every
  number that the shape fixes is the number of the table by definition.
- `commitCells` is the cells of the component `sinsemilla.commit` from the cells that
  the instruction witnesses (`Commit.Cells`), and `commitCells_constraints` proves the
  `Constraints` of the component from `Commit.Gates`.
- The lookup arguments of the circuit hold of the rows where no selector is enabled
  (`Lookup.lookup0.disabled_holds` and the two after it).

The `hash_to_point` regions are those of `HashRegion.lean` and `CommitHashRegion.lean`,
which `scripts/ci/sinsemilla_gen.py` generates. `Complete.lean` builds the circuit.
-/

@[expose] public section

namespace Halo2.CI.SinsemillaChip
open Halo2 Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Ecc.MulFixed (tableCoeff tableZ)

/-- The `x`-coordinate that the `hash_to_point` shapes of the fixture fix. -/
abbrev xQ : ℕ := 16881378657874843773681581417214080072526588577393185124335110949068672401040

/-- The `y`-coordinate that the `hash_to_point` shapes of the fixture fix. -/
abbrev yQ : ℕ := 28133183902167313796350353487269718050617152766571597387899637960749256839611

/-! ## Message pieces and points -/

/-- A `witness message piece` region of the first chip: the piece in advice column 2. -/
def pieceRegion (piece : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 2 Column.zero ++ [Column.cells [piece]]) []

/-- A `witness message piece` region of the second chip: the piece in advice column 7. -/
def pieceRegion' (piece : Fp) : Region Fp :=
  Region.ofColumns (List.replicate 7 Column.zero ++ [Column.cells [piece]]) []

/-- A "witness non-identity point" region: the coordinates in advice columns 0 and 1. -/
def pointRegion (p : Fp × Fp) : Region Fp :=
  Region.ofColumns [Column.cells [p.1], Column.cells [p.2]] []

/-- Cells that satisfy the gate `witness non-identity point` make a region of the
shape "witness non-identity point". -/
theorem pointRegion_shape {p : Fp × Fp} (h : WitnessPointNonId.Constraints p) :
    Shape.«witness non-identity point» (pointRegion p) :=
  ⟨⟨h.on_curve⟩⟩

/-! ## Complete addition -/

/-- A region of the gate "complete addition": the operands `p` and `q` in advice
columns 0 to 3 of row 0, the slope and the four inverses in advice columns 4 to 8,
and the sum `r` in advice columns 2 and 3 of row 1. -/
def addRegion (p q r : Fp × Fp) (lam alpha beta gamma delta : Fp) : Region Fp :=
  Region.ofColumns
    [Column.cells [p.1], Column.cells [p.2], Column.cells [q.1, r.1], Column.cells [q.2, r.2],
      Column.cells [lam], Column.cells [alpha], Column.cells [beta], Column.cells [gamma],
      Column.cells [delta]] []

/-- Cells that satisfy the constraints of `add` satisfy the gate "complete addition"
in the region that holds them. -/
theorem gate_of_add {p q r : Fp × Fp} {lam alpha beta gamma delta : Fp}
    (h : Add.Constraints p q r lam alpha beta gamma delta) :
    Gate.«complete addition» (addRegion p q r lam alpha beta gamma delta) 0 :=
  ⟨h.c1, h.c2, h.c3a, h.c3b, h.c3c, h.c3d, h.c4a, h.c4b, h.c5a, h.c5b, h.c6a, h.c6b⟩

/-- Cells that satisfy the complete addition of the last window of a fixed-base
multiplication satisfy the gate "complete addition" in the region that holds them. -/
theorem gate_of_completeAdd {x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r : Fp}
    (h : MulFixed.CompleteAdd x_p y_p x_q y_q lam alpha beta gamma delta x_r y_r) :
    Gate.«complete addition»
      (addRegion (x_p, y_p) (x_q, y_q) (x_r, y_r) lam alpha beta gamma delta) 0 :=
  ⟨h.h1, h.h2, h.h3a, h.h3b, h.h3c, h.h3d, h.h4a, h.h4b, h.h5a, h.h5b, h.h6a, h.h6b⟩

/-! ## The rows of the fixed-base multiplication -/

/-- A "Full-width fixed-base mul (incomplete addition)" region, by row: the point of
the window in advice columns 0 and 1, the accumulator in 2 and 3, the window in 4, and
the square root `u` in 5. Fixed columns 2 to 9 hold the coefficients of
`fullWidthTable`, and fixed column 12 its `z`. -/
def mulRegion (k x y u ax ay : ℕ → Fp) : Region Fp :=
  Region.ofColumns
    [Column.rows x, Column.rows y, Column.rows ax, Column.rows ay, Column.rows k, Column.rows u]
    [Column.zero, Column.zero,
      Column.rows fun w => tableCoeff fullWidthTable w 0,
      Column.rows fun w => tableCoeff fullWidthTable w 1,
      Column.rows fun w => tableCoeff fullWidthTable w 2,
      Column.rows fun w => tableCoeff fullWidthTable w 3,
      Column.rows fun w => tableCoeff fullWidthTable w 4,
      Column.rows fun w => tableCoeff fullWidthTable w 5,
      Column.rows fun w => tableCoeff fullWidthTable w 6,
      Column.rows fun w => tableCoeff fullWidthTable w 7,
      Column.zero, Column.zero, Column.rows (tableZ fullWidthTable)]

/-- The gate "Full-width fixed-base scalar mul" on a row of `mulRegion`, from the
coordinate checks of `MulFixed.Rows` and the range constraint of the window. -/
theorem mulRegion_row {k x y u ax ay : ℕ → Fp}
    (h : MulFixed.Rows 84 (tableCoeff fullWidthTable) (tableZ fullWidthTable) k x y u ax ay)
    (hr : ∀ w < 85, InRange 8 (k w)) (w : ℕ) (hw : w < 85) :
    Gate.«Full-width fixed-base scalar mul» (mulRegion k x y u ax ay) (w : ℤ) :=
  ⟨MulFixed.check_of_interp rfl rfl rfl rfl rfl rfl rfl rfl (h.checkX w (Nat.le_of_lt_succ hw)),
    h.checkY w (Nat.le_of_lt_succ hw), h.onCurve w (Nat.le_of_lt_succ hw), hr w hw⟩

/-- The gate "incomplete addition" on a row of `mulRegion` that adds the point of its
window to the accumulator, from `MulFixed.Rows`. -/
theorem mulRegion_add {k x y u ax ay : ℕ → Fp}
    (h : MulFixed.Rows 84 (tableCoeff fullWidthTable) (tableZ fullWidthTable) k x y u ax ay)
    (w : ℕ) (h1 : 1 ≤ w) (hw : w < 84) :
    Gate.«incomplete addition» (mulRegion k x y u ax ay) (w : ℤ) :=
  ⟨h.addX w h1 hw, h.addY w h1 hw⟩

/-- Rows that satisfy the constraints of a full-width fixed-base multiplication over
`fullWidthTable` make a region of the shape "Full-width fixed-base mul (incomplete
addition)": every gate of the shape is a row of the constraints, and every number
that the shape fixes is the number of the table. -/
theorem mulRegion_shape {k x y u ax ay : ℕ → Fp}
    (h : MulFixed.Rows 84 (tableCoeff fullWidthTable) (tableZ fullWidthTable) k x y u ax ay)
    (hr : ∀ w < 85, InRange 8 (k w)) :
    Shape.«Full-width fixed-base mul (incomplete addition)» (mulRegion k x y u ax ay) := by
  constructor
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 0" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 1" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 2" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 3" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 4" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 5" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 6" => rfl
  for_fields w < 85, "Lagrange interpolation coeff for window: " 0 ", k: 7" => rfl
  for_fields w < 85, "z-value for window: " 0 "" => rfl
  case «x_q» => exact h.init.1
  case «y_q» => exact h.init.2
  for_fields w < 85, "Full-width fixed-base scalar mul @ " 0 "" =>
    exact mulRegion_row h hr w (by decide)
  for_fields w < 83, "incomplete addition @ " 1 "" =>
    exact mulRegion_add h (w + 1) (by decide) (by decide)

/-! ## The commitment -/

/-- The cells of the component `sinsemilla.commit`, for the cells `w` that the
instruction witnesses, the window cells `k` of the scalar, and the cells `out` of the
commitment: the two regions of the fixed-base multiplication `[r] R`, the
`hash_to_point` region `M` of the message, and the region of the final addition. -/
def commitCells (w : Commit.Cells) (k : ℕ → Fp) (out : Fp × Fp) :
    Component.«sinsemilla.commit».Cells Fp where
  «[r] R» :=
    { «Full-width fixed-base mul (incomplete addition)» :=
        mulRegion k w.mul_x w.mul_y w.mul_u w.mul_ax w.mul_ay
      «Full-width fixed-base mul (last window, complete addition)» :=
        addRegion (w.mul_x 84, w.mul_y 84) (w.mul_ax 84, w.mul_ay 84) (w.blind.1, w.blind.2)
          w.mul_lam w.mul_alpha w.mul_beta w.mul_gamma w.mul_delta }
  «M» := CommitHashRows.region w.xa w.xp w.lambda1 w.lambda2 w.z w.q
  «M + [r] R» := addRegion w.add_p w.add_q out w.lam w.alpha w.beta w.gamma w.delta

/-- Cells that satisfy the gates of `commit`, for a message of two pieces of 25 words,
the window table `fullWidthTable`, and the `Q` whose coordinates the shape of `M`
fixes, make the component `sinsemilla.commit`. -/
theorem commitCells_constraints {w : Commit.Cells} {k : ℕ → Fp} {out : Fp × Fp} {m0 m1 : Fp}
    (g : Commit.Gates table (tableCoeff fullWidthTable) (tableZ fullWidthTable) xQ yQ
      [(m0, 25), (m1, 25)] k out w) :
    Component.«sinsemilla.commit».Constraints (commitCells w k out) where
  «[r] R» :=
    { «Full-width fixed-base mul (incomplete addition)» :=
        mulRegion_shape g.blind.rows g.blind.range
      «Full-width fixed-base mul (last window, complete addition)» :=
        ⟨gate_of_completeAdd g.blind.add⟩
      «Full-width fixed-base mul (last window, complete addition) / x_p» := rfl
      «Full-width fixed-base mul (last window, complete addition) / y_p» := rfl
      «Full-width fixed-base mul (last window, complete addition) / x_q» := rfl
      «Full-width fixed-base mul (last window, complete addition) / y_q» := rfl }
  «M» := CommitHashRows.region_shape g.hash
  «M + [r] R» := ⟨gate_of_add g.add⟩
  «M + [r] R / x_p» := congrArg Prod.fst g.add_p_copy
  «M + [r] R / y_p» := congrArg Prod.snd g.add_p_copy
  «M + [r] R / x_q» := congrArg Prod.fst g.add_q_copy
  «M + [r] R / y_q» := congrArg Prod.snd g.add_q_copy

/-! ## The lookup arguments where no selector is enabled -/

/-- Lookup 0 holds of the rows where none of its selectors is enabled: zero is the
word of the first row of the table. -/
theorem Lookup.lookup0.disabled_holds : Lookup.lookup0.disabled (F := Fp) :=
  lookup_of_mem_fst (by decide +kernel)

/-- Lookup 1 holds of the rows where its selector is not enabled: its constant inputs
are the first row of the table. -/
theorem Lookup.lookup1.disabled_holds : Lookup.lookup1.disabled (F := Fp) :=
  lookup₃_of_mem (by decide +kernel)

/-- Lookup 2 holds of the rows where its selector is not enabled: its constant inputs
are the first row of the table. -/
theorem Lookup.lookup2.disabled_holds : Lookup.lookup2.disabled (F := Fp) :=
  lookup₃_of_mem (by decide +kernel)

end Halo2.CI.SinsemillaChip
