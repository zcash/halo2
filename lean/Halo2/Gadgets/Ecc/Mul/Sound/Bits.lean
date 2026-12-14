module

public import Halo2.Gadgets.Ecc.Mul.Defs
public import Halo2.Gadgets.Ecc.Mul.Sound.Incomplete
public import Halo2.Gadgets.Ecc.Mul.Sound.Complete

/-!
# Variable-base scalar multiplication: the bits that the region reads

The step of the proof of `Halo2.Gadgets.Ecc.Mul.sound` that composes the parts of the
region before the overflow check: the doubling of the base, the two runs of
incomplete additions, the three complete rounds, and the last bit.
-/

@[expose] public section

namespace Halo2.Gadgets.Ecc.Mul
open Halo2.Gadgets Halo2.Gadgets.Pasta

/-- What the region computes before the overflow check: the 255 bits it reads are
those of some `N`, which the last running sum `z_0` holds, the result is
`[N + 2^254] B`, and the running sums that the overflow check reads hold the first
bit `k_254` and the first 125 bits `z_130`. The hypotheses after `hb` are the fields
of `Constraints` but the last, `overflow`, in their order. -/
theorem bits {c : Cells} {B : Point} (hB : B ≠ 0) (order : q • B = 0)
    (hb : c.base.Hold B)
    (double : CompleteAdd c.doubleP c.doubleQ c.acc0)
    (z_init : c.hiZ 0 = 0)
    (hi_x : c.hiX 0 = c.acc0.1)
    (hi : Incomplete.Constraints 125 c.xP c.yP c.hiX c.hiL1 c.hiL2 c.hiZ c.acc0.2 c.hiY)
    (lo_x : c.loX 0 = c.hiX 125)
    (lo_z : c.loZ 0 = c.hiZ 125)
    (lo : Incomplete.Constraints 126 c.xP c.yP c.loX c.loL1 c.loL2 c.loZ c.hiY c.loY)
    (complete_acc : c.cAcc 0 = (c.loX 126, c.loY))
    (complete_z : c.cZ 0 = c.loZ 126)
    (complete : ∀ i < 3, CompleteRound.Constraints (c.cBase i) (c.cYP i) (c.cAcc i) (c.cZ i)
      (c.cSum i) (c.cAcc (i + 1)) (c.cZ (i + 1)))
    (lsb : Lsb.Constraints c.lsbBase c.lsbL (c.cAcc 3) (c.cZ 3) c.result c.z0) :
    ∃ N : ℕ, N < 2 ^ 255 ∧ c.z0 = (N : Fp) ∧ c.hiZ 1 = ((N / 2 ^ 254 : ℕ) : Fp) ∧
      c.hiZ 125 = ((N / 2 ^ 130 : ℕ) : Fp) ∧ c.result = coords ((N + 2 ^ 254) • B) := by
  have hdouble : c.acc0 = coords (B + B) := double.sound B B hb.doubleP hb.doubleQ
  have start : Acc B 0 0 (c.hiX 0) c.acc0.2 (c.hiZ 0) :=
    Acc.init z_init (by rw [hi_x]; exact hdouble)
  obtain ⟨n₁, hhi, -, hz⟩ := Incomplete.sound order hB hi (by norm_num) hb.incomplete
    (by norm_num) start
  obtain ⟨n₂, hlo, hdiv₂, -⟩ := Incomplete.sound order hB lo (by norm_num) hb.incomplete
    (by norm_num) (hhi.congr lo_x rfl lo_z)
  have hc₀ : Acc B 251 n₂ (c.cAcc 0).1 (c.cAcc 0).2 (c.cZ 0) :=
    hlo.congr (by rw [complete_acc]) (by rw [complete_acc]) complete_z
  obtain ⟨k₁, hk₁, hc₁⟩ := CompleteRound.sound (complete 0 (by norm_num)) hb.complete1 hc₀
  obtain ⟨k₂, hk₂, hc₂⟩ := CompleteRound.sound (complete 1 (by norm_num)) hb.complete2 hc₁
  obtain ⟨k₃, hk₃, hc₃⟩ := CompleteRound.sound (complete 2 (by norm_num)) hb.complete3 hc₂
  obtain ⟨N, hN, hdiv, hz0, hres⟩ := Lsb.sound lsb hb.lsb hc₃
  have h130 : N / 2 ^ 130 = n₁ := by
    have h8 : N / 2 / 8 = n₂ := by
      rw [hdiv]
      omega
    rw [show (2 : ℕ) ^ 130 = 2 * (8 * 2 ^ 126) by norm_num, ← Nat.div_div_eq_div_mul,
      ← Nat.div_div_eq_div_mul, h8, hdiv₂]
  refine ⟨N, hN, hz0, ?_, ?_, hres⟩
  · rw [hz 1 (by norm_num), ← h130, Nat.div_div_eq_div_mul]
    norm_num
  · rw [h130]
    exact hhi.2.1

end Halo2.Gadgets.Ecc.Mul
