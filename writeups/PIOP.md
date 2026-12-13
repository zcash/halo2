# BitZ + BEEP proof flow

The prover and verifier share a key compiled once from the Halo2 layout. Both receive the public instance, and the prover supplies private advice.

Pallas is the field for circuit arithmetic. The packed witness commitment and its opening use the binary field $\mathbb{F}_{2^{128}}$. Expand each stage to see what changes hands and what the verifier checks.

```mermaid
sequenceDiagram
    participant P as Prover
    participant V as Verifier
    Note over P,V: Compiled relation key and public instance
    P->>V: Witness Merkle root and binding evaluations
    Note over P,V: Derive circuit challenges with Fiat-Shamir
    P->>V: Pallas gate, lookup, and bit sumcheck messages
    Note right of V: Check claimed Pallas evaluation
    opt Key includes a binary circuit
        P->>V: Binary gate sumcheck messages
    end
    P->>V: Integer folds and GKR product checks
    P->>V: Binary sumcheck and ring-switch slice claims
    P->>V: BEEP fold messages, authenticated rows, final message
    Note right of V: Check opening and recompose the Pallas evaluation
```

Fiat–Shamir gives both sides the same challenges from the transcript. The arrows show the order in which the verifier reads the proof messages.

<details>
<summary>Witness commitment</summary>

| Prover | Verifier |
| --- | --- |
| Materializes the circuit witness. Packs groups of 128 bits into binary-field elements, Reed–Solomon encodes the interleaved message, and builds a BLAKE3 Merkle tree. Sends its root and the witness binding evaluations. | Absorbs the root, binding evaluations, and public instance into the circuit transcript. Saves the root and evaluations for the final opening. |

The binding evaluations are claims at points derived from the root. BEEP authenticates them against the same committed message.

[Commitment](../halo2_proofs/src/plonk/hinoki/pcs/commitment.rs) · [Witness binding](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs)

</details>

<details>
<summary>Pallas gate, lookup, and bit sumchecks</summary>

| Prover | Verifier |
| --- | --- |
| Randomly batches circuit equations. Reduces products with sumcheck and proves indexed lookups where present. Projects the terminal claims onto the packed witness bits. Sends the bit sumcheck rounds and the claimed witness evaluation $v = W_p(r)$. | Replays the product and lookup reductions. Recomputes the public bit weights. At the bit sumcheck endpoint, checks that the weight evaluation at $r$ times $v$ gives the reduced claim. |

Here $W_p$ is the multilinear extension of the witness bits over Pallas. The later opening binds $v$ to the committed bits.

Key generation recognizes two fixed table formats with declared key positions:
`(index, x, y)` with exactly `[0]`, and `(1, index, x, y)` with exactly `[0, 1]`
and an additional all-zero disabled row. The declaration only selects a candidate:
all tuples are validated, and every ten-bit index must occur exactly once. The
proof uses the circuit's own `x` and `y` values. Lookup inputs share a group only
when both the complete tuple sets and declared key positions match. Unkeyed
lookups, other declarations, and other tables keep their existing membership checks.

Native Hinoki uses LogUp for these indexed tables. In Recovery with separate
binary columns, the compiler splits the ten-bit index into groups of three,
three, and four bits. It commits to products within each group and checks the
selected coordinates in the Pallas gate sumcheck using one coefficient table
shared by all queries.

The Recovery bit sumcheck uses the quadratic extension of the fp64 field
$\mathbb{F}_q$ with $q = 2^{64} - 59$. Prime fingerprints bind the fp64 claim
to the Pallas claim through bounded integer column sums.

[Circuit proof and verifier](../halo2_proofs/src/plonk/hinoki/proof/mod.rs) · [Bit sumcheck](../halo2_proofs/src/plonk/hinoki/proof/reductions/bit_sumcheck.rs) · [Indexed lookup reduction](../halo2_proofs/src/plonk/hinoki/proof/reductions/indexed_lookup.rs)

</details>

<details>
<summary>Optional binary circuit</summary>

At key generation the application specifies binary gates and binds groups of bits to
Halo2 cells. The prover supplies the private binary inputs, not the gates or bindings.
A Pallas equality checks each binding against a view of the committed bits. A separate
sumcheck checks the binary gates and reduces their terminal evaluations to a claim on
those same bits. The verifier combines that claim with the GKR claim in the shared
opening; it does not accept an independently committed binary witness.

[Binary circuit](../halo2_proofs/src/plonk/hinoki/circuit/binary.rs) · [Binary sumcheck](../halo2_proofs/src/plonk/hinoki/proof/reductions/binary_sumcheck.rs)

</details>

<details>
<summary>BitZ integer folds and GKR</summary>

| Prover | Verifier |
| --- | --- |
| Splits each Pallas row weight into three integer digits. Sends a weighted sum of the bits in each column for each digit. Uses GKR sumchecks down the corresponding product trees. | Checks the fold bounds and exponentiates the claimed sums to obtain claimed product roots. Replays the GKR sumchecks against those roots and derives a weighted binary-field claim on the witness bits. |

For digit weights $d_i$ and witness bits $b_i$ in a column, the fold is $s = \sum_i d_i b_i$. The product tree has leaves $1+(g^{d_i}-1)b_i$, so its claimed root is $g^s$. A zero bit contributes $1$ and a one bit contributes $g^{d_i}$.

After the shared opening succeeds, the verifier recombines the digit folds and column weights in Pallas and checks that the result equals $v$.

[Integer reduction](../halo2_proofs/src/plonk/hinoki/pcs/mod.rs) · [GKR sumchecks](../halo2_proofs/src/plonk/hinoki/pcs/gkr/mod.rs) · [Pallas recomposition](../halo2_proofs/src/plonk/hinoki/proof/mod.rs)

</details>

<details>
<summary>Ring switch</summary>

| Prover | Verifier |
| --- | --- |
| Reduces the GKR bit claim to a binary multilinear evaluation and sends the packed-witness slice evaluations. | Replays the binary sumcheck and reconstructs its endpoint from the slices. Randomly batches the slices into one inner-product claim over the committed 128-bit words. |

[Ring switch](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/mod.rs) · [Shared opening](../halo2_proofs/src/plonk/hinoki/pcs/mod.rs)

</details>

<details>
<summary>BEEP opening</summary>

| Prover | Verifier |
| --- | --- |
| Supplies fold and evaluation messages for the packed inner product. Commits to the intermediate folded message. Reveals sampled codeword rows with Merkle multiproofs and sends the final folded message. | Replays the folds, challenge sampling, and proof-of-work checks. Authenticates the sampled rows against the commitments and checks their fold consistency. Evaluates the final inner product and binds the initial binding evaluations to the same oracle. |

[BEEP opening](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs)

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
checks with committed multiplication triples. A batched sumcheck
authenticates the triple products with one terminal sacrifice. Its
linear checks share the witness opening. Additional pad words may
enlarge the binary opening grid, while the Pallas bit sumcheck and the
integer-fold witness trees use the original grid.

The `beep-mask-pallas-compact:` profile uses the same transcript masks and
a compact BEEP embedding. It adds a scaled pad to each occupied word and
stores each of the 2,048 pads at an anchor in the same message. The verifier
extends the opening weights to cancel the pad contributions. The proof
carries the public mixer seed, which is bound into the transcript before
the circuit reductions. Salted commitments encode one coset at a time and
regenerate queried rows for the opening.

These profiles are experimental. The full transcript still needs a
composed zero-knowledge and soundness argument.

[BEEP masks](../halo2_proofs/src/plonk/hinoki/pcs/beep/witness_masking.rs) · [GKR masks](../halo2_proofs/src/plonk/hinoki/pcs/gkr/transcript_masks.rs) · [Ring-switch masks](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/trace_packing.rs) · [Private integer folds](../halo2_proofs/src/plonk/hinoki/pcs/bitz/masked_pallas_folds.rs) · [Pallas masks](../halo2_proofs/src/plonk/hinoki/proof/reductions/masked_pallas.rs)
