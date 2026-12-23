module

public import Halo2.Gadgets.Sinsemilla.HashToPoint
public import Halo2.Gadgets.Sinsemilla.Merkle.Defs

/-!
# The Merkle path gadget: a layer hashes its node

Lemmas for the proofs of `sound` of `Halo2.Gadgets.Sinsemilla.Merkle`.
`eq_val_of_natCast_eq` is
for `MerkleLevel.eq_crh`, and `HashLayer.merkleLevel` is the proof of
`HashLayer.sound`, stated over the fields of `HashLayer.Constraints`.
-/

@[expose] public section

namespace Halo2.Gadgets.Sinsemilla.Merkle
open Halo2.Gadgets Halo2.Gadgets.Pasta Halo2.Gadgets.Ecc Halo2.Gadgets.Sinsemilla
open Halo2.Gadgets.Sinsemilla.HashToPoint

/-- A 255-bit encoding of a field element is the canonical one when the element is
too large to have another. -/
theorem eq_val_of_natCast_eq {L : ℕ} {x : Fp} (hL : L < 2 ^ 255) (e : (L : Fp) = x)
    (hx : 2 ^ 255 ≤ x.val + p) : L = x.val := by
  have hmod : L % p = x.val := by rw [← e, ZMod.val_natCast]
  have hdiv := Nat.div_add_mod L p
  rcases Nat.eq_zero_or_pos (L / p) with h0 | hpos
  · rw [h0, Nat.mul_zero, Nat.zero_add] at hdiv
    omega
  · have : p ≤ p * (L / p) := Nat.le_mul_of_pos_right p hpos
    omega

/-- The cells of one `hash_layer` hold a `MerkleLevel`, when `l` is a 10-bit value.
The hypotheses are the fields of `HashLayer.Constraints`, in their order. -/
theorem HashLayer.merkleLevel {S : ℕ → Point} {Q : Point} {l : ℕ} {left right out : Fp}
    {a b c z1_a z1_b b1 b2 : Fp} {zs_a zs_b zs_c : List Fp} {hash : Fp × Fp}
    (hl : l < 2 ^ 10)
    (h_hash_contract :
      HashToPoint.Contract S Q [(a, 25), (b, 2), (c, 25)] [zs_a, zs_b, zs_c] hash)
    (h_out : out = hash.1)
    (h_z1_a_copy : zs_a[1]? = some z1_a)
    (h_z1_b_copy : zs_b[1]? = some z1_b)
    (h_b1_below : Below (2 ^ 5) b1)
    (h_b2_below : Below (2 ^ 5) b2)
    (h_l_check : a - z1_a * 1024 - (l : Fp) = 0)
    (h_left_check :
      z1_a + (b - z1_b * 1024 + b1 * 1024) * ((2 ^ 240 : ℕ) : Fp) - left = 0)
    (h_right_check : b2 + c * 32 - right = 0)
    (h_b1_b2_check : z1_b - (b1 + b2 * 32) = 0) :
    MerkleLevel S Q l left right out := by
  have hp : (2 : ℕ) ^ 250 < p := by norm_num [p]
  obtain ⟨Ns, hNs, hzs, hash_eq⟩ := h_hash_contract
  obtain ⟨A, Ns1, ⟨hA, eA⟩, hNs1, rfl⟩ := List.forall₂_cons_right_iff.1 hNs
  obtain ⟨B, Ns2, ⟨hB, eB⟩, hNs2, rfl⟩ := List.forall₂_cons_right_iff.1 hNs1
  obtain ⟨C, Ns3, ⟨hC, eC⟩, hNs3, rfl⟩ := List.forall₂_cons_right_iff.1 hNs2
  obtain rfl := List.forall₂_nil_right_iff.1 hNs3
  have hA : A < 2 ^ 250 := hA
  have hB : B < 2 ^ 20 := hB
  have hC : C < 2 ^ 250 := hC
  have eA : (A : Fp) = a := eA
  have eB : (B : Fp) = b := eB
  have eC : (C : Fp) = c := eC
  obtain ⟨n1, hn1, rfl⟩ := h_b1_below
  obtain ⟨n2, hn2, rfl⟩ := h_b2_below
  -- The copied cells of the running sums.
  have hzs : [zs_a, zs_b, zs_c] =
      [(List.range 25).map fun i => ((A / 2 ^ (10 * i) : ℕ) : Fp),
       (List.range 2).map fun i => ((B / 2 ^ (10 * i) : ℕ) : Fp),
       (List.range 25).map fun i => ((C / 2 ^ (10 * i) : ℕ) : Fp)] := hzs
  injection hzs with ha t
  injection t with hb _
  have ez1a : z1_a = ((A / 1024 : ℕ) : Fp) := by
    have e := h_z1_a_copy
    rw [ha] at e
    exact (Option.some.inj e).symm
  have ez1b : z1_b = ((B / 1024 : ℕ) : Fp) := by
    have e := h_z1_b_copy
    rw [hb] at e
    exact (Option.some.inj e).symm
  have dA : (1024 : Fp) * ((A / 1024 : ℕ) : Fp) + ((A % 1024 : ℕ) : Fp) = (A : Fp) := by
    exact_mod_cast congrArg (Nat.cast : ℕ → Fp) (Nat.div_add_mod A 1024)
  have dB : (1024 : Fp) * ((B / 1024 : ℕ) : Fp) + ((B % 1024 : ℕ) : Fp) = (B : Fp) := by
    exact_mod_cast congrArg (Nat.cast : ℕ → Fp) (Nat.div_add_mod B 1024)
  have l_check := h_l_check
  have left_check := h_left_check
  have right_check := h_right_check
  have b1_b2_check := h_b1_b2_check
  rw [← eA, ez1a] at l_check
  rw [← eB, ez1a, ez1b] at left_check
  rw [← eC] at right_check
  rw [ez1b] at b1_b2_check
  have hA0 : A % 1024 = l :=
    natCast_inj_of_lt (by omega) (by omega) (by linear_combination l_check + dA)
  have hB1 : B / 1024 = n1 + n2 * 32 :=
    natCast_inj_of_lt (by omega) (by omega) (by push_cast; linear_combination b1_b2_check)
  refine ⟨A / 1024 + 2 ^ 240 * (B % 1024) + 2 ^ 250 * n1, n2 + 32 * C, by omega, by omega,
    ?_, ?_, ?_⟩
  · push_cast at left_check ⊢
    linear_combination left_check + (2 : Fp) ^ 240 * dB
  · push_cast
    linear_combination right_check
  · intro P hP
    have hmsg : message [A, B, C] [(a, 25), (b, 2), (c, 25)] =
        i2lebsp 250 A ++ i2lebsp 20 B ++ i2lebsp 250 C := by simp [message]
    have hbits : i2lebsp 10 l ++ i2lebsp 255 (A / 1024 + 2 ^ 240 * (B % 1024) + 2 ^ 250 * n1) ++
        i2lebsp 255 (n2 + 32 * C) = i2lebsp 250 A ++ i2lebsp 20 B ++ i2lebsp 250 C := by
      generalize hWd : A + 2 ^ 250 * B + 2 ^ 270 * C = W
      have p1 : W % 2 ^ 10 = l := by omega
      have p2 : W / 2 ^ 10 % 2 ^ 255 = A / 1024 + 2 ^ 240 * (B % 1024) + 2 ^ 250 * n1 := by
        omega
      have p3 : W / 2 ^ 10 / 2 ^ 255 = n2 + 32 * C := by omega
      have q1 : W % 2 ^ 250 = A := by omega
      have q2 : W / 2 ^ 250 % 2 ^ 20 = B := by omega
      have q3 : W / 2 ^ 250 / 2 ^ 20 = C := by omega
      have e := i2lebsp_add 10 (255 + 255) W
      rw [i2lebsp_add 255 255, ← i2lebsp_mod 10 W, ← i2lebsp_mod 255 (W / 2 ^ 10),
        p1, p2, p3, ← List.append_assoc] at e
      have e' := i2lebsp_add 250 (20 + 250) W
      rw [i2lebsp_add 20 250, ← i2lebsp_mod 250 W, ← i2lebsp_mod 20 (W / 2 ^ 250),
        q1, q2, q3, ← List.append_assoc] at e'
      exact e.symm.trans e'
    rw [hbits, ← hmsg] at hP
    rw [h_out]
    exact congrArg Prod.fst (hash_eq P hP).1

end Halo2.Gadgets.Sinsemilla.Merkle
