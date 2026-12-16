module

public import Halo2.Gadgets.Blake2b.Words
public import Halo2.Proofs.Binary.Arx

/-!
# BLAKE2b from the steps of a circuit

A circuit of BLAKE2b computes the function `G`, a round, and the compression function
step by step, and names each word on the way. Each theorem here takes the equations of
the steps and gives the function of `Halo2/Gadgets/Blake2b/Words.lean` of the inputs.
-/

@[expose] public section

namespace Halo2.Gadgets.Blake2b.Words
open Halo2.Binary

/-- `G`, from its eight steps. -/
theorem g_of_steps {a b c d x y a1 d1 c1 b1 a2 d2 c2 b2 : BitVec 64}
    (ha1 : a1 = a + b + x) (hd1 : d1 = (d ^^^ a1).rotateRight 32) (hc1 : c1 = c + d1)
    (hb1 : b1 = (b ^^^ c1).rotateRight 24) (ha2 : a2 = a1 + b1 + y)
    (hd2 : d2 = (d1 ^^^ a2).rotateRight 16) (hc2 : c2 = c1 + d2)
    (hb2 : b2 = (b1 ^^^ c2).rotateRight 63) : (a2, b2, c2, d2) = g a b c d x y := by
  subst ha1 hd1 hc1 hb1 ha2 hd2 hc2 hb2
  rfl

/-- A round, from `G` on the four columns and then on the four diagonals. -/
theorem round_of_g {m v : Vector (BitVec 64) 16}
    {a0 b0 c0 d0 a1 b1 c1 d1 a2 b2 c2 d2 a3 b3 c3 d3 : BitVec 64}
    {a4 b4 c4 d4 a5 b5 c5 d5 a6 b6 c6 d6 a7 b7 c7 d7 : BitVec 64}
    (h0 : (a0, b0, c0, d0) = g (v.get 0) (v.get 4) (v.get 8) (v.get 12) (m.get 0) (m.get 1))
    (h1 : (a1, b1, c1, d1) = g (v.get 1) (v.get 5) (v.get 9) (v.get 13) (m.get 2) (m.get 3))
    (h2 : (a2, b2, c2, d2) = g (v.get 2) (v.get 6) (v.get 10) (v.get 14) (m.get 4) (m.get 5))
    (h3 : (a3, b3, c3, d3) = g (v.get 3) (v.get 7) (v.get 11) (v.get 15) (m.get 6) (m.get 7))
    (h4 : (a4, b4, c4, d4) = g a0 b1 c2 d3 (m.get 8) (m.get 9))
    (h5 : (a5, b5, c5, d5) = g a1 b2 c3 d0 (m.get 10) (m.get 11))
    (h6 : (a6, b6, c6, d6) = g a2 b3 c0 d1 (m.get 12) (m.get 13))
    (h7 : (a7, b7, c7, d7) = g a3 b0 c1 d2 (m.get 14) (m.get 15)) :
    #v[a4, a5, a6, a7, b7, b4, b5, b6, c6, c7, c4, c5, d5, d6, d7, d4] = round m v := by
  simp only [Prod.ext_iff] at h0 h1 h2 h3 h4 h5 h6 h7
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h0
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h1
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h2
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h3
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h4
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h5
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h6
  obtain ⟨rfl, rfl, rfl, rfl⟩ := h7
  rfl

/-- The message words of rounds 0 and 10. -/
theorem schedule_sigma_0 (m : Vector (BitVec 64) 16) :
    schedule m sigma[0] =
      m := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma]

/-- The message words of rounds 1 and 11. -/
theorem schedule_sigma_1 (m : Vector (BitVec 64) 16) :
    schedule m sigma[1] =
      #v[m.get 14, m.get 10, m.get 4, m.get 8, m.get 9, m.get 15, m.get 13, m.get 6,
      m.get 1, m.get 12, m.get 0, m.get 2, m.get 11, m.get 7, m.get 5, m.get 3] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 2. -/
theorem schedule_sigma_2 (m : Vector (BitVec 64) 16) :
    schedule m sigma[2] =
      #v[m.get 11, m.get 8, m.get 12, m.get 0, m.get 5, m.get 2, m.get 15, m.get 13,
      m.get 10, m.get 14, m.get 3, m.get 6, m.get 7, m.get 1, m.get 9, m.get 4] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 3. -/
theorem schedule_sigma_3 (m : Vector (BitVec 64) 16) :
    schedule m sigma[3] =
      #v[m.get 7, m.get 9, m.get 3, m.get 1, m.get 13, m.get 12, m.get 11, m.get 14,
      m.get 2, m.get 6, m.get 5, m.get 10, m.get 4, m.get 0, m.get 15, m.get 8] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 4. -/
theorem schedule_sigma_4 (m : Vector (BitVec 64) 16) :
    schedule m sigma[4] =
      #v[m.get 9, m.get 0, m.get 5, m.get 7, m.get 2, m.get 4, m.get 10, m.get 15,
      m.get 14, m.get 1, m.get 11, m.get 12, m.get 6, m.get 8, m.get 3, m.get 13] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 5. -/
theorem schedule_sigma_5 (m : Vector (BitVec 64) 16) :
    schedule m sigma[5] =
      #v[m.get 2, m.get 12, m.get 6, m.get 10, m.get 0, m.get 11, m.get 8, m.get 3,
      m.get 4, m.get 13, m.get 7, m.get 5, m.get 15, m.get 14, m.get 1, m.get 9] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 6. -/
theorem schedule_sigma_6 (m : Vector (BitVec 64) 16) :
    schedule m sigma[6] =
      #v[m.get 12, m.get 5, m.get 1, m.get 15, m.get 14, m.get 13, m.get 4, m.get 10,
      m.get 0, m.get 7, m.get 6, m.get 3, m.get 9, m.get 2, m.get 8, m.get 11] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 7. -/
theorem schedule_sigma_7 (m : Vector (BitVec 64) 16) :
    schedule m sigma[7] =
      #v[m.get 13, m.get 11, m.get 7, m.get 14, m.get 12, m.get 1, m.get 3, m.get 9,
      m.get 5, m.get 0, m.get 15, m.get 4, m.get 8, m.get 6, m.get 2, m.get 10] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 8. -/
theorem schedule_sigma_8 (m : Vector (BitVec 64) 16) :
    schedule m sigma[8] =
      #v[m.get 6, m.get 15, m.get 14, m.get 9, m.get 11, m.get 3, m.get 0, m.get 8,
      m.get 12, m.get 2, m.get 13, m.get 7, m.get 1, m.get 4, m.get 10, m.get 5] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The message words of rounds 9. -/
theorem schedule_sigma_9 (m : Vector (BitVec 64) 16) :
    schedule m sigma[9] =
      #v[m.get 10, m.get 2, m.get 8, m.get 4, m.get 7, m.get 6, m.get 1, m.get 5,
      m.get 15, m.get 11, m.get 9, m.get 14, m.get 3, m.get 12, m.get 13, m.get 0] := by
  ext i hi : 1
  interval_cases i <;> simp [schedule, sigma] <;> rfl

/-- The chaining value after a block, from the chaining value before it and the working
vector after the rounds. -/
def feedForward (h : Vector (BitVec 64) 8) (v : Vector (BitVec 64) 16) : Vector (BitVec 64) 8 :=
  Vector.ofFn fun i : Fin 8 => h[i] ^^^ v[i.val] ^^^ v[i.val + 8]

/-- The compression function is the twelve rounds on the working vector, then the
chaining value after the block. -/
theorem compress_eq_feedForward (h : Vector (BitVec 64) 8) (m : Vector (BitVec 64) 16) (t : ℕ)
    (last : Bool) :
    compress h m t last =
      feedForward h ((List.finRange 12).foldl
        (fun v (i : Fin 12) => round (schedule m sigma[i.val % 10]) v)
        #v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
          iv[4] ^^^ BitVec.ofNat 64 t, iv[5] ^^^ BitVec.ofNat 64 (t / 2 ^ 64),
          if last then ~~~iv[6] else iv[6], iv[7]]) :=
  rfl

/-- The chaining value after a block, word by word. -/
theorem feedForward_of_words {h o : Vector (BitVec 64) 8} {v : Vector (BitVec 64) 16}
    (o0 : o.get 0 = h.get 0 ^^^ v.get 0 ^^^ v.get 8)
    (o1 : o.get 1 = h.get 1 ^^^ v.get 1 ^^^ v.get 9)
    (o2 : o.get 2 = h.get 2 ^^^ v.get 2 ^^^ v.get 10)
    (o3 : o.get 3 = h.get 3 ^^^ v.get 3 ^^^ v.get 11)
    (o4 : o.get 4 = h.get 4 ^^^ v.get 4 ^^^ v.get 12)
    (o5 : o.get 5 = h.get 5 ^^^ v.get 5 ^^^ v.get 13)
    (o6 : o.get 6 = h.get 6 ^^^ v.get 6 ^^^ v.get 14)
    (o7 : o.get 7 = h.get 7 ^^^ v.get 7 ^^^ v.get 15) : o = feedForward h v := by
  ext i hi : 1
  rw [feedForward, Vector.getElem_ofFn]
  interval_cases i
  exacts [o0, o1, o2, o3, o4, o5, o6, o7]

/-- The compression function, from the three words of the working vector that the
counter and the last block change, the twelve rounds on the message words of each
round, and the eight words of the result. -/
theorem compress_of_rounds {h o : Vector (BitVec 64) 8} {m : Vector (BitVec 64) 16} {t : ℕ}
    {last : Bool} {w12 w13 w14 : BitVec 64}
    {v1 v2 v3 v4 v5 v6 v7 v8 v9 v10 v11 v12 : Vector (BitVec 64) 16}
    (e12 : w12 = 0x510e527fade682d1#64 ^^^ BitVec.ofNat 64 t)
    (e13 : w13 = 0x9b05688c2b3e6c1f#64 ^^^ BitVec.ofNat 64 (t / 2 ^ 64))
    (e14 : w14 = if last then ~~~0x1f83d9abfb41bd6b#64 else 0x1f83d9abfb41bd6b#64)
    (h1 : v1 = round m #v[h.get 0, h.get 1, h.get 2, h.get 3, h.get 4, h.get 5, h.get 6,
      h.get 7, 0x6a09e667f3bcc908#64, 0xbb67ae8584caa73b#64, 0x3c6ef372fe94f82b#64,
      0xa54ff53a5f1d36f1#64, w12, w13, w14, 0x5be0cd19137e2179#64])
    (h2 : v2 = round #v[m.get 14, m.get 10, m.get 4, m.get 8, m.get 9, m.get 15, m.get 13, m.get 6,
      m.get 1, m.get 12, m.get 0, m.get 2, m.get 11, m.get 7, m.get 5, m.get 3] v1)
    (h3 : v3 = round #v[m.get 11, m.get 8, m.get 12, m.get 0, m.get 5, m.get 2, m.get 15, m.get 13,
      m.get 10, m.get 14, m.get 3, m.get 6, m.get 7, m.get 1, m.get 9, m.get 4] v2)
    (h4 : v4 = round #v[m.get 7, m.get 9, m.get 3, m.get 1, m.get 13, m.get 12, m.get 11, m.get 14,
      m.get 2, m.get 6, m.get 5, m.get 10, m.get 4, m.get 0, m.get 15, m.get 8] v3)
    (h5 : v5 = round #v[m.get 9, m.get 0, m.get 5, m.get 7, m.get 2, m.get 4, m.get 10, m.get 15,
      m.get 14, m.get 1, m.get 11, m.get 12, m.get 6, m.get 8, m.get 3, m.get 13] v4)
    (h6 : v6 = round #v[m.get 2, m.get 12, m.get 6, m.get 10, m.get 0, m.get 11, m.get 8, m.get 3,
      m.get 4, m.get 13, m.get 7, m.get 5, m.get 15, m.get 14, m.get 1, m.get 9] v5)
    (h7 : v7 = round #v[m.get 12, m.get 5, m.get 1, m.get 15, m.get 14, m.get 13, m.get 4, m.get 10,
      m.get 0, m.get 7, m.get 6, m.get 3, m.get 9, m.get 2, m.get 8, m.get 11] v6)
    (h8 : v8 = round #v[m.get 13, m.get 11, m.get 7, m.get 14, m.get 12, m.get 1, m.get 3, m.get 9,
      m.get 5, m.get 0, m.get 15, m.get 4, m.get 8, m.get 6, m.get 2, m.get 10] v7)
    (h9 : v9 = round #v[m.get 6, m.get 15, m.get 14, m.get 9, m.get 11, m.get 3, m.get 0, m.get 8,
      m.get 12, m.get 2, m.get 13, m.get 7, m.get 1, m.get 4, m.get 10, m.get 5] v8)
    (h10 : v10 = round #v[m.get 10, m.get 2, m.get 8, m.get 4, m.get 7, m.get 6, m.get 1, m.get 5,
      m.get 15, m.get 11, m.get 9, m.get 14, m.get 3, m.get 12, m.get 13, m.get 0] v9)
    (h11 : v11 = round m v10)
    (h12 : v12 = round #v[m.get 14, m.get 10, m.get 4, m.get 8, m.get 9, m.get 15, m.get 13,
      m.get 6, m.get 1, m.get 12, m.get 0, m.get 2, m.get 11, m.get 7, m.get 5, m.get 3] v11)
    (o0 : o.get 0 = h.get 0 ^^^ v12.get 0 ^^^ v12.get 8)
    (o1 : o.get 1 = h.get 1 ^^^ v12.get 1 ^^^ v12.get 9)
    (o2 : o.get 2 = h.get 2 ^^^ v12.get 2 ^^^ v12.get 10)
    (o3 : o.get 3 = h.get 3 ^^^ v12.get 3 ^^^ v12.get 11)
    (o4 : o.get 4 = h.get 4 ^^^ v12.get 4 ^^^ v12.get 12)
    (o5 : o.get 5 = h.get 5 ^^^ v12.get 5 ^^^ v12.get 13)
    (o6 : o.get 6 = h.get 6 ^^^ v12.get 6 ^^^ v12.get 14)
    (o7 : o.get 7 = h.get 7 ^^^ v12.get 7 ^^^ v12.get 15) :
    o = compress h m t last := by
  have hl : List.finRange 12 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11] := by
    simp [List.finRange_succ]
  have hv : (#v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
      iv[4] ^^^ BitVec.ofNat 64 t, iv[5] ^^^ BitVec.ofNat 64 (t / 2 ^ 64),
      if last then ~~~iv[6] else iv[6], iv[7]] : Vector (BitVec 64) 16) =
      #v[h.get 0, h.get 1, h.get 2, h.get 3, h.get 4, h.get 5, h.get 6,
        h.get 7, 0x6a09e667f3bcc908#64, 0xbb67ae8584caa73b#64, 0x3c6ef372fe94f82b#64,
        0xa54ff53a5f1d36f1#64, w12, w13, w14, 0x5be0cd19137e2179#64] := by
    subst e12 e13 e14
    ext i hi
    interval_cases i <;> cases last <;> simp [iv, Blake2b.iv, vector_get]
  have hf : (List.finRange 12).foldl (fun v (i : Fin 12) => round (schedule m sigma[i.val % 10]) v)
      (#v[h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], iv[0], iv[1], iv[2], iv[3],
        iv[4] ^^^ BitVec.ofNat 64 t, iv[5] ^^^ BitVec.ofNat 64 (t / 2 ^ 64),
        if last then ~~~iv[6] else iv[6], iv[7]] : Vector (BitVec 64) 16) = v12 := by
    rw [hv, hl]
    clear o0 o1 o2 o3 o4 o5 o6 o7 hv hl
    subst h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 h11 h12
    simp only [List.foldl_cons, List.foldl_nil,
      show (((0 : Fin 12) : ℕ) % 10) = 0 from rfl,
      show (((1 : Fin 12) : ℕ) % 10) = 1 from rfl,
      show (((2 : Fin 12) : ℕ) % 10) = 2 from rfl,
      show (((3 : Fin 12) : ℕ) % 10) = 3 from rfl,
      show (((4 : Fin 12) : ℕ) % 10) = 4 from rfl,
      show (((5 : Fin 12) : ℕ) % 10) = 5 from rfl,
      show (((6 : Fin 12) : ℕ) % 10) = 6 from rfl,
      show (((7 : Fin 12) : ℕ) % 10) = 7 from rfl,
      show (((8 : Fin 12) : ℕ) % 10) = 8 from rfl,
      show (((9 : Fin 12) : ℕ) % 10) = 9 from rfl,
      show (((10 : Fin 12) : ℕ) % 10) = 0 from rfl,
      show (((11 : Fin 12) : ℕ) % 10) = 1 from rfl,
      schedule_sigma_0,
      schedule_sigma_1, schedule_sigma_2, schedule_sigma_3, schedule_sigma_4, schedule_sigma_5,
      schedule_sigma_6, schedule_sigma_7, schedule_sigma_8, schedule_sigma_9]
  rw [compress_eq_feedForward, hf]
  exact feedForward_of_words o0 o1 o2 o3 o4 o5 o6 o7

end Halo2.Gadgets.Blake2b.Words
