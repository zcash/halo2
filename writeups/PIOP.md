# Hinoki protocol flow

The prover and verifier share a key compiled from the Halo 2 circuit layout.
Both receive the public instance. For each proof, synthesis retains the advice
cells read by the compiled relation. The prover packs the resulting witness
into bits.

Pallas handles the circuit arithmetic. The bit sumcheck runs over
$\mathbb{F}_{q^2}$ with $q = 2^{64} - 59$. The binary hash checks, GKR, ring
switching, and BEEP use $\mathbb{F}_{2^{128}}$. The witness commitment uses
the compact BEEP mask with salted Merkle leaves.

## Interactive protocol flow diagram

```mermaid
sequenceDiagram
    participant P as Prover
    participant V as Verifier
    Note over P,V: Compiled relation key and public instance
    P->>V: Witness Merkle root, compact mixer seed, and binding evaluations
    P->>V: Masked Pallas gate and lookup checks
    P->>V: Masked bridge column sums and fp64 bit sumcheck
    P->>V: Masked integer row folds and Pallas bridge quotient
    Note over P,V: Sample three fingerprint primes
    P->>V: Masked fingerprint and fp64 congruence quotients, then GKR
    P->>V: Masked binary hash sumcheck
    P->>V: Masked binary opening sumcheck
    P->>V: 128 trace-zero values from trace packing
    Note over P,V: Sample trace-packing batch weights
    P->>V: Blinded seed combination
    Note over P,V: Sample a challenge and batch into one packed inner-product claim
    P->>V: BEEP fold messages and authenticated openings
    Note right of V: Authenticate the packed-witness claim
```

Both parties derive the challenges from the transcript with Fiat–Shamir.

[BitZ PCS](https://opencryptology.org/2026/2141) · [BEEP](https://opencryptology.org/2026/2930) · [GKR](https://guyrothblum.wordpress.com/wp-content/uploads/2014/11/gkr08.pdf)

<details>
<summary>Witness commitment</summary>

| Prover | Verifier |
| --- | --- |
| Packs groups of 128 witness bits into binary-field elements and includes the reduction pads. Applies the compact mask, Reed–Solomon encodes the interleaved message, and builds a salted BLAKE3 Merkle tree. Sends the root, public mixer seed, and two binding evaluations. | Absorbs the public instance, root, and binding data before deriving circuit challenges. Saves the root and evaluations for the final opening. |

The root, opening parameters, and mixer seed determine the binding points.
BEEP authenticates the two evaluations against the same commitment.

[Commitment](../halo2_proofs/src/plonk/hinoki/pcs/commitment.rs) · [Witness binding](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs)

</details>

<details>
<summary>Pallas gates, lookups, and the bit sumcheck</summary>

The prover batches the Pallas equations and uses masked sumcheck to reduce the
gate products. This leaves a claim about a weighted sum of the values in the
packed witness slots.

`lookup_with_key` marks the positions whose values together identify a table
tuple. Membership covers the complete tuple. At key generation, Hinoki
validates the indexed table after deduplicating identical tuples. It recognizes two forms.
The plain table `(index, x, y)` declares key positions `[0]` and contains one
tuple for each index from 0 through 1023. The tagged table
`(enabled, index, x, y)` declares `[0, 1]` and contains one enabled tuple for
each index and one all-zero disabled tuple. Enabled tuples have a tag of 1.
Row order is immaterial. Lookups
share a group only when their complete tuple sets and declared key positions
match.

Other tables take one of three paths. A slot holds exactly its declared number
of bits, so a lookup of a single cell in the complete table $0, \ldots, 2^k - 1$
needs no equation once the cell's slot is $k$ bits wide. The same holds for a
gate whose roots are exactly $0, \ldots, 2^k - 1$. A public cell checked this
way still receives a slot and its instance equation, even when nothing else
reads it. A table of all four-bit XOR tuples `(a, b, a ^ b, msb)` is checked
with bit equations. Any remaining table commits to one selector bit per row.

The compiler splits the ten-bit index into groups of three, three, and four
bits. It commits to products within each group and uses the factored Pallas
gate sumcheck to check the selected coordinates. Queries to the same table
share the selection coefficients.

The prover splits the Pallas weights and the corresponding witness slot values
into 20-bit digits. It multiplies the digits and collects
terms at each power of $2^{20}$ into bounded integer sums. The prover announces
these bridge column sums XORed with committed pads. The verifier absorbs the
announcements and derives weights to batch the sums in $\mathbb{F}_{q^2}$.
The masked fp64 bit sumcheck reduces that batched claim to a witness evaluation
claim in the extension field. The opening checks the terminal claim and links
the bridge column sums back to Pallas.

[Key generation](../halo2_proofs/src/plonk/hinoki/proof/keygen.rs) · [Prover](../halo2_proofs/src/plonk/hinoki/proof/prover.rs) · [Verifier](../halo2_proofs/src/plonk/hinoki/proof/verifier.rs) · [Lookup key declaration](../halo2_proofs/src/plonk/circuit.rs) · [Table validation](../halo2_proofs/src/plonk/hinoki/circuit/relation/mod.rs) · [Factored lookup checks](../halo2_proofs/src/plonk/hinoki/circuit/relation/split_lookup.rs) · [fp64 bit sumcheck](../halo2_proofs/src/plonk/hinoki/proof/reductions/fp64_bit_sumcheck.rs)

</details>

<details>
<summary>Binary hash checks</summary>

At key generation the application specifies the binary gates and binds groups
of bits to Halo 2 cells. The prover supplies the private binary inputs.
The binary opening checks the bindings as bit equalities against canonical
Pallas encodings. Selected wrapping word additions use Pallas equations. The
hash-only bits share the packed commitment with the arithmetic bits and enter
the proof through the binary hash sumcheck.

The masked binary hash sumcheck runs after the arithmetic GKR reduction. It
reduces the hash checks to a claim on committed bits, which is batched with
the arithmetic claim before ring switching.

[Binary circuit](../halo2_proofs/src/plonk/hinoki/circuit/binary_circuit/mod.rs) · [Separated layout](../halo2_proofs/src/plonk/hinoki/circuit/relation/separated_binary.rs) · [Binary sumcheck](../halo2_proofs/src/plonk/hinoki/proof/reductions/binary_sumcheck.rs)

</details>

<details>
<summary>BitZ integer folds, fingerprints, and GKR</summary>

The prover lifts the two base-field coordinates of each $\mathbb{F}_{q^2}$
row weight to integers. Each arithmetic witness column has one fold sum for
each coordinate.

Given integer weights $d_i$ and witness bits $b_i$ in a column, the fold is
$s = \sum_i d_i b_i$. The product tree has leaves $1+(g^{d_i}-1)b_i$, so its
claimed root is $g^s$. A zero bit contributes $1$ and a one bit contributes
$g^{d_i}$. The fold bound keeps $s$ below the multiplicative group order
$2^{128}-1$.

The prover announces the row fold sums XORed with their pads.
The bridge column sums from before the bit sumcheck also have to recompose
the Pallas claim, including its mask corrections. The prover binds a masked
quotient for the multiple of the Pallas modulus in the lifted integer
equation. This fixes the integer residual before both sides derive three
distinct 64-bit primes from the transcript. Each prime gives a fingerprint
of the same equality. Two further congruences check the fp64 terminal claim by
recombining the row folds with the column weights and mask corrections, one
congruence per base-field coordinate.

Masked GKR batches the row-fold products and the auxiliary product checks
for those congruences. It reduces them to a binary-field weighted sum of
witness and pad bits for the shared opening.

[BitZ bridge](../halo2_proofs/src/plonk/hinoki/pcs/bitz/mod.rs) · [Prime fingerprints](../halo2_proofs/src/plonk/hinoki/pcs/bitz/prime_fingerprints.rs) · [GKR](../halo2_proofs/src/plonk/hinoki/pcs/gkr/mod.rs)

</details>

<details>
<summary>Masked ring switch and trace packing</summary>

| Prover | Verifier |
| --- | --- |
| Runs the masked binary opening sumcheck on the batched GKR and hash claim. Computes the tensor slices locally and uses them to form 128 field elements with trace zero, using committed seed masks. Sends those elements, then a blinded linear combination of the seeds after deriving batch weights. | Replays the sumcheck and checks the 128 traces. Derives a fresh challenge after the blinded combination and batches the checks into one packed inner-product claim. The claim covers the witness words, sumcheck masks, trace seeds, and two blinding words. |

[Ring switch](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/mod.rs) · [Trace packing implementation](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/trace_packing.rs) · [Sumcheck bit packing paper](https://opencryptology.org/2026/2770) · [Shared opening](../halo2_proofs/src/plonk/hinoki/pcs/mod.rs)

</details>

<details>
<summary>BEEP opening</summary>

| Prover | Verifier |
| --- | --- |
| Supplies fold and evaluation messages for the packed inner product. Commits to the intermediate folded message and sends the final folded message. Supplies the sampled codeword values and Merkle multiproofs at each level. | Replays the folds, challenge sampling, and proof-of-work checks. Authenticates the sampled rows and checks that they fold consistently. Computes the final inner product directly. This also authenticates the two initial binding evaluations. |

The final folded message lets the verifier reconstruct one lane of each row
sampled at the final level before checking the Merkle multiproof.

[BEEP opening](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs)

</details>

<details>
<summary>Zero-knowledge masking</summary>

The Pallas and fp64 sumcheck messages use additive masks. Committed bit pads
mask bridge sums, row folds, and quotients. Committed multiplication triples
check masked Pallas products. Checks from GKR, the binary sumchecks, and trace
packing enter the shared packed opening with their mask corrections.

The compact BEEP mask adds a scaled pad to each occupied word and stores
each of the 2,048 random pads at an anchor in the same message. The mixer
spreads the pads across the final-fold blocks that hold data. The verifier
extends the opening weights to cancel the pad contributions. The public
mixer seed is bound into the transcript before the circuit reductions.
Salted commitments encode one coset at a time and regenerate queried rows
for the opening.

Proving joint hiding of the full transcript with the compact mask remains
open. The protocol also needs a composed soundness argument.

### Error budget

Each challenge aims for a round-by-round error of about $2^{-128}$, with no
margin for the losses of a composed analysis.

- Sumcheck and GKR rounds over $\mathbb{F}_{2^{128}}$ and $\mathbb{F}_{q^2}$
  have statistical error between $2^{-126}$ and $2^{-128}$. They reach the
  target with 2 to 10 bits of proof of work for each challenge.
- The scalar that batches the arithmetic and binary claims and the weights
  for the separated cell bindings are sampled without proof of work, at
  error $2^{-128}$.
- A nonzero bridge residual is below $2^{280}$ and has at most four prime
  factors above $2^{63}$. About $2^{57.5}$ primes can be sampled, so three
  distinct primes all divide it with probability about $2^{-168}$.
- BEEP follows the round errors of Theorem 4.6 of its paper, with proof of
  work before each fold, batching and query challenge.

[Compact BEEP mask](../halo2_proofs/src/plonk/hinoki/pcs/beep/compact_mask.rs) · [GKR masks](../halo2_proofs/src/plonk/hinoki/pcs/gkr/transcript_masks.rs) · [Trace-packing masks](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/trace_packing.rs) · [Pallas masks](../halo2_proofs/src/plonk/hinoki/proof/reductions/masked_pallas.rs)

</details>
