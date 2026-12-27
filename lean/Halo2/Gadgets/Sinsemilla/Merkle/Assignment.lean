module

public import Halo2.Gadgets.Sinsemilla.HashToPoint
public import Halo2.Gadgets.Sinsemilla.Merkle.Defs
public import Halo2.Gadgets.Utilities.Lemmas
import Mathlib.Data.List.GetD

/-!
# The Merkle path gadget: the pieces that a layer assigns

Lemmas for the proof of `Halo2.Gadgets.Sinsemilla.Merkle.HashLayer.complete`, and
for a proof that a circuit of `calculate_root` is satisfiable.

- `pieceA`, `pieceB`, and `pieceC` are the integers of the message pieces `a`, `b`,
  and `c` that `hash_layer` assigns for the level `l` and 255-bit encodings `L` and
  `R` of the two nodes, and `honestPieces` is the pieces. `holds_honestPieces` and
  `message_honestPieces` say that they are pieces of 25, 2, and 25 words whose
  message is the bits of `l`, `L`, and `R`.
- `l_check`, `left_check`, `right_check`, and `b1_b2_check` are the polynomials of
  the gate `Decomposition check` over them, with `L / 2^250` and `R mod 2^5` for the
  cells `b_1` and `b_2`.
- `map_range_getD` says that the cells `path.getD i 0` of the levels, which
  `CalculateRoot.complete_of_pos` witnesses the siblings in, are the path.

Any 255-bit encodings satisfy the gate, not only the canonical ones.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Merkle
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-- A list of `n` cells is the list of its cells by index: the cells that the levels
of a path witness, each `path.getD i 0`, are the path. -/
theorem map_range_getD {l : List Fp} {n : ℕ} (h : l.length = n) :
    (List.range n).map (fun i => l.getD i 0) = l := by
  subst h
  refine List.ext_getElem (by simp) fun i h₁ h₂ => ?_
  rw [List.getElem_map, List.getElem_range, List.getD_eq_getElem _ _ h₂]

namespace HashLayer

/-- The integer of the piece `a = l ‖ left[0..240)`. -/
def pieceA (l L : ℕ) : ℕ := l + 2 ^ 10 * (L % 2 ^ 240)

/-- The integer of the piece `b = left[240..250) ‖ left[250..255) ‖ right[0..5)`. -/
def pieceB (L R : ℕ) : ℕ := L / 2 ^ 240 % 2 ^ 10 + 2 ^ 10 * (L / 2 ^ 250) + 2 ^ 15 * (R % 2 ^ 5)

/-- The integer of the piece `c = right[5..255)`. -/
def pieceC (R : ℕ) : ℕ := R / 2 ^ 5

/-- The message pieces of a layer, for the level `l` and the encodings `L` and `R`
of the two nodes: `a` of 25 words, `b` of 2, and `c` of 25. -/
def honestPieces (l L R : ℕ) : List (Fp × ℕ) :=
  [((pieceA l L : ℕ), 25), ((pieceB L R : ℕ), 2), ((pieceC R : ℕ), 25)]

/-- The pieces hold their integers, which have the numbers of words of the pieces. -/
theorem holds_honestPieces {l L R : ℕ} (hl : l < 2 ^ 10) (hL : L < 2 ^ 255)
    (hR : R < 2 ^ 255) :
    List.Forall₂ (fun (N : ℕ) (p : Fp × ℕ) => N < 2 ^ (10 * p.2) ∧ (N : Fp) = p.1)
      [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R) := by
  refine .cons ⟨?_, rfl⟩ (.cons ⟨?_, rfl⟩ (.cons ⟨?_, rfl⟩ .nil))
  · show pieceA l L < 2 ^ 250
    unfold pieceA
    omega
  · show pieceB L R < 2 ^ 20
    unfold pieceB
    omega
  · show pieceC R < 2 ^ 250
    unfold pieceC
    omega

/-- The message of the pieces is the bits of the level and of the two encodings. -/
theorem message_honestPieces {l L : ℕ} (hl : l < 2 ^ 10) (hL : L < 2 ^ 255) (R : ℕ) :
    message [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R) =
      i2lebsp 10 l ++ i2lebsp 255 L ++ i2lebsp 255 R := by
  have hmsg : message [pieceA l L, pieceB L R, pieceC R] (honestPieces l L R) =
      i2lebsp 250 (pieceA l L) ++ i2lebsp 20 (pieceB L R) ++ i2lebsp 250 (pieceC R) := by
    simp [message, honestPieces]
  rw [hmsg]
  generalize hWd : l + 2 ^ 10 * L + 2 ^ 265 * R = W
  have p1 : W % 2 ^ 10 = l := by omega
  have p2 : W / 2 ^ 10 % 2 ^ 255 = L := by omega
  have p3 : W / 2 ^ 10 / 2 ^ 255 = R := by omega
  have q1 : W % 2 ^ 250 = pieceA l L := by unfold pieceA; omega
  have q2 : W / 2 ^ 250 % 2 ^ 20 = pieceB L R := by unfold pieceB; omega
  have q3 : W / 2 ^ 250 / 2 ^ 20 = pieceC R := by unfold pieceC; omega
  have e := i2lebsp_add 10 (255 + 255) W
  rw [i2lebsp_add 255 255, ← i2lebsp_mod 10 W, ← i2lebsp_mod 255 (W / 2 ^ 10),
    p1, p2, p3, ← List.append_assoc] at e
  have e' := i2lebsp_add 250 (20 + 250) W
  rw [i2lebsp_add 20 250, ← i2lebsp_mod 250 W, ← i2lebsp_mod 20 (W / 2 ^ 250),
    q1, q2, q3, ← List.append_assoc] at e'
  exact e'.symm.trans e

/-- The cell of index 1 of the running sum of `a` is the low 240 bits of `L`. -/
theorem pieceA_div {l : ℕ} (hl : l < 2 ^ 10) (L : ℕ) :
    pieceA l L / 2 ^ (10 * 1) = L % 2 ^ 240 := by
  unfold pieceA
  omega

/-- The cell of index 1 of the running sum of `b` is `b_1 + 2^5 b_2`. -/
theorem pieceB_div (L R : ℕ) :
    pieceB L R / 2 ^ (10 * 1) = L / 2 ^ 250 + 2 ^ 5 * (R % 2 ^ 5) := by
  unfold pieceB
  omega

/-- The polynomial `l_check` of the gate `Decomposition check`. -/
theorem l_check {l : ℕ} (hl : l < 2 ^ 10) (L : ℕ) :
    ((pieceA l L : ℕ) : Fp) - ((pieceA l L / 2 ^ (10 * 1) : ℕ) : Fp) * 1024 - (l : Fp) = 0 := by
  rw [pieceA_div hl]
  unfold pieceA
  push_cast
  ring

/-- The polynomial `left_check` of the gate `Decomposition check`. -/
theorem left_check {l : ℕ} (hl : l < 2 ^ 10) (L R : ℕ) :
    ((pieceA l L / 2 ^ (10 * 1) : ℕ) : Fp) +
        (((pieceB L R : ℕ) : Fp) - ((pieceB L R / 2 ^ (10 * 1) : ℕ) : Fp) * 1024 +
          ((L / 2 ^ 250 : ℕ) : Fp) * 1024) * ((2 ^ 240 : ℕ) : Fp) - (L : Fp) = 0 := by
  have e : L = L % 2 ^ 240 + 2 ^ 240 * (L / 2 ^ 240 % 2 ^ 10) + 2 ^ 250 * (L / 2 ^ 250) := by
    omega
  have e' := congrArg (Nat.cast : ℕ → Fp) e
  rw [pieceA_div hl, pieceB_div]
  unfold pieceB
  push_cast at e' ⊢
  linear_combination -e'

/-- The polynomial `right_check` of the gate `Decomposition check`. -/
theorem right_check (R : ℕ) :
    ((R % 2 ^ 5 : ℕ) : Fp) + ((pieceC R : ℕ) : Fp) * 32 - (R : Fp) = 0 := by
  have e' := congrArg (Nat.cast : ℕ → Fp) (Nat.mod_add_div R (2 ^ 5))
  unfold pieceC
  push_cast at e' ⊢
  linear_combination e'

/-- The polynomial `b1_b2_check` of the gate `Decomposition check`. -/
theorem b1_b2_check (L R : ℕ) :
    ((pieceB L R / 2 ^ (10 * 1) : ℕ) : Fp) -
      (((L / 2 ^ 250 : ℕ) : Fp) + ((R % 2 ^ 5 : ℕ) : Fp) * 32) = 0 := by
  rw [pieceB_div]
  push_cast
  ring

end HashLayer

end Halo2.Gadgets.Sinsemilla.Merkle
