# BitZ + BEEP proof flow

The prover and verifier share a key compiled from the Halo 2 circuit layout.
Both receive the public instance. For each proof, synthesis retains the advice
cells read by the compiled relation. The prover packs the resulting witness
into bits.

Pallas handles the circuit arithmetic. The masked Recovery bit sumcheck uses
$\mathbb{F}_{q^2}$ with $q = 2^{64} - 59$. The binary hash checks, GKR, ring
switching, and BEEP use $\mathbb{F}_{2^{128}}$.

```mermaid
sequenceDiagram
    participant P as Prover
    participant V as Verifier
    Note over P,V: Compiled relation key and public instance
    P->>V: Witness Merkle root, mixer seed, and binding evaluations
    P->>V: Masked Pallas gate sumcheck
    P->>V: Masked bridge column sums and fp64 bit sumcheck
    P->>V: Masked integer row folds and Pallas bridge quotient
    Note over P,V: Sample three fingerprint primes
    P->>V: Masked congruence quotients and GKR product checks
    P->>V: Masked binary hash sumcheck
    P->>V: Binary opening sumcheck and ring-switch slice claims
    P->>V: BEEP fold messages and authenticated openings
    Note right of V: Authenticate the packed-witness claim
```

The diagram follows the main proof messages for masked Recovery. Fiat–Shamir
gives both sides the same challenges from the transcript.

<details>
<summary>Witness commitment</summary>

| Prover | Verifier |
| --- | --- |
| Packs groups of 128 witness bits into binary-field elements. In masked profiles, includes the pads and masks the message before encoding. Reed–Solomon encodes the interleaved message and builds a BLAKE3 Merkle tree. Sends its root and two binding evaluations, with the public mixer seed for the compact mask. | Absorbs the public instance, root, and binding data before deriving circuit challenges. Saves the root and evaluations for the final opening. |

The binding points are derived from the root and opening profile, including the
mixer seed when present. BEEP authenticates the two evaluations against the same
commitment.

[Commitment](pcs/commitment.rs) · [Witness binding](pcs/beep.rs)

</details>

<details>
<summary>Pallas gates, lookups, and the bit sumcheck</summary>

The prover batches the Pallas equations and uses sumcheck to reduce the gate
products. This leaves a claim about a weighted sum of the values in the packed
witness slots. The native path projects that claim onto the bits and runs a
Pallas bit sumcheck. With a clear bit sumcheck, the prover sends
$v = W_p(r)$, where $W_p$ is the multilinear extension of the witness bits over
Pallas. The verifier checks the sumcheck endpoint using $v$ and the public weight
evaluation, and the opening authenticates $v$.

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

Native Hinoki uses LogUp for these indexed tables. In Recovery with separate
binary columns, the compiler splits the ten-bit index into groups of three,
three, and four bits. It commits to products within each group and uses the
factored Pallas gate sumcheck to check the selected coordinates. Queries to the
same table share the selection coefficients.

For Recovery, the prover splits the Pallas weights and the corresponding
witness slot values into 20-bit digits. It multiplies the digits and collects
terms at each power of $2^{20}$ into bounded integer sums. The prover announces
these bridge column sums XORed with committed pads. The verifier absorbs the
announcements and derives weights to batch the sums in $\mathbb{F}_{q^2}$.
The masked fp64 bit sumcheck reduces that batched claim to a witness evaluation
claim in the extension field. The opening checks the terminal claim and links
the bridge column sums back to Pallas.

[Circuit proof](proof.rs) · [Lookup key declaration](../circuit.rs) · [Table validation](circuit/relation.rs) · [Factored lookup checks](circuit/relation/split_lookup.rs) · [fp64 bit sumcheck](proof/fp64_bit_sumcheck.rs)

</details>

<details>
<summary>Optional binary circuit</summary>

At key generation the application specifies the binary gates and binds groups
of bits to Halo 2 cells. The prover supplies the private binary inputs.
The native layout checks the bindings with Pallas equalities. Recovery's
separated layout checks them as bit equalities in the binary opening. Selected
wrapping word additions use Pallas equations. The hash-only bits skip the
fp64 bit sumcheck and the arithmetic row folds and GKR. They share the packed
commitment with the arithmetic bits.

A standalone binary hash sumcheck runs before the integer folds. The masked
binary hash sumcheck used by Recovery runs after the arithmetic GKR reduction.
Both reduce the hash checks to a claim on the committed bits, which is batched
with the arithmetic claim before ring switching.

[Binary circuit](circuit/binary_circuit.rs) · [Separated layout](circuit/relation/separated_binary.rs) · [Binary sumcheck](proof/binary_sumcheck.rs)

</details>

<details>
<summary>BitZ integer folds, fingerprints, and GKR</summary>

The native path lifts each Pallas row weight to its canonical integer and
splits it into three radix-$2^{86}$ digits. The fp64 path lifts the two
base-field coordinates of each $\mathbb{F}_{q^2}$ row weight to integers.
Each arithmetic witness column has one fold sum for each digit or coordinate.

Given integer weights $d_i$ and witness bits $b_i$ in a column, the fold is
$s = \sum_i d_i b_i$. The product tree has leaves $1+(g^{d_i}-1)b_i$, so its
claimed root is $g^s$. A zero bit contributes $1$ and a one bit contributes
$g^{d_i}$. The fold bound keeps $s$ below the multiplicative group order
$2^{128}-1$. In the clear native path, the verifier checks the Pallas recomposition
before verifying the shared opening. Masked native profiles check it with
auxiliary products over committed pads.

In Recovery, the prover announces the row fold sums XORed with their pads.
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

[Native integer reduction](pcs/integer_folds.rs) · [fp64 opening](pcs/fp64_opening.rs) · [Prime fingerprints](pcs/prime_fingerprints.rs) · [GKR](pcs/gkr.rs)

</details>

<details>
<summary>Ring switch</summary>

| Prover | Verifier |
| --- | --- |
| Runs a binary opening sumcheck on the batched claim from GKR and any binary circuit. Sends the packed-witness slice evaluations. | Replays the sumcheck and reconstructs its endpoint from the slices. Randomly batches the slices into one inner-product claim over the committed 128-bit words. |

[Ring switch](pcs/ring_switch.rs) · [Shared opening](pcs.rs)

</details>

<details>
<summary>BEEP opening</summary>

| Prover | Verifier |
| --- | --- |
| Supplies fold and evaluation messages for the packed inner product. Commits to the intermediate folded message and sends the final folded message. Supplies the sampled codeword values and Merkle multiproofs at each level. | Replays the folds, challenge sampling, and proof-of-work checks. Authenticates the sampled rows and checks that they fold consistently. Computes the final inner product directly. This also authenticates the two initial binding evaluations. |

The final folded message lets the verifier reconstruct one lane of each row
sampled at the final level before checking the Merkle multiproof.

[BEEP opening](pcs/beep.rs)

</details>

### Experimental masking

The `beep-mask:` profile pads the packed witness with random field elements
and salts the Merkle leaves. The `beep-mask-binary:` profile also masks the
binary opening sumcheck and ring-switch slices. The `beep-mask-gkr:` profile
extends the masking to GKR product checks and optional binary gate checks.

The `beep-mask-folds:` profile commits to bit pads alongside the witness.
It sends each integer-fold sum XORed with its pad and checks both the product
roots and the Pallas recomposition against the committed bits. The quotient
and carries for the recomposition use their own pads in the same commitment.
When the auxiliary products fit, a single GKR reduction checks all three
sets of products. The verifier uses the public masked sum as the exponent
for each witness product after including the inverse of its pad product.
The three bounded integer relations for recomposition occupy the unused
fourth limb lanes and each has product one.

The `beep-mask-pallas-bits:` profile masks the Pallas bit sumcheck and omits
the clear witness evaluation. The final opening binds the mask corrections
alongside the witness evaluation. The `beep-mask-pallas:` profile extends
this to the Pallas gate and lookup messages. It verifies their product
checks with committed multiplication triples. With four or more products, a
batched sumcheck authenticates the triple products and sacrifices one further
triple for its terminal product. With fewer, each product sacrifices a second
triple of its own. The linear checks share the witness opening. Additional pad words may
enlarge the binary opening grid, while the Pallas bit sumcheck and the
integer-fold witness trees use the original grid.

The `beep-mask-pallas-compact:` profile uses the same transcript masks and
a compact BEEP embedding. It adds a scaled pad to each occupied word and
stores each of the 2,048 pads at an anchor in the same message. The mixer
covers every word of each final-fold block that holds data, so the final
message never leaves a data word under a single pad. The verifier
extends the opening weights to cancel the pad contributions. The proof
carries the public mixer seed, which is bound into the transcript before
the circuit reductions. Salted commitments encode one coset at a time and
regenerate queried rows for the opening.

The masked fp64 proof uses the compact BEEP embedding with committed pads
for the Pallas reductions, fp64 bit sumcheck, bridge sums, row folds,
quotients, GKR, and binary hash checks.

These profiles are experimental. The full transcript still needs a
composed zero-knowledge and soundness argument.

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

[BEEP masks](pcs/beep/witness_masking.rs) · [Compact BEEP embedding](pcs/beep/compact_mask.rs) · [GKR masks](pcs/gkr/transcript_masks.rs) · [Ring-switch masks](pcs/trace_packing.rs) · [Private integer folds](pcs/masked_pallas_folds.rs) · [Pallas masks](proof/masked_pallas.rs)
