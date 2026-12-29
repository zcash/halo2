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

### Instance, proof layout, and circuit transcript

The verifier rejects an instance that the key does not accept. The instance
must have the key's number of columns, and no column may extend past the
usable rows. A key compiled with an instance shape also requires each column
to have exactly the declared cells, each within its declared bound: any field
element, an unsigned integer of at most $n$ bits, or a signed integer in
$[-2^{n-1}, 2^{n-1})$ with negatives encoded by field negation. A zero-bit
bound admits only zero. Rows past the end of a column are zero.

The Pallas base field modulus $p$ satisfies $2^{254} < p < 2^{255}$.
The signed encoding is therefore injective for $n \le 254$. At $n = 255$,
the signed bound admits every field element. For example, $-2^{254}$ and
$p - 2^{254}$ are both in range and encode to the same field element.

A proof is the concatenation of the following parts. All integers are
little-endian.

| Part | Bytes |
| --- | --- |
| Merkle root | 32 |
| Mixer seed | 32 |
| Two binding evaluations | 2 × 16 |
| Proof-of-work nonce | 8 |
| Pallas stream | 4-byte length, then the stream |
| fp64 bit sumcheck | 25 × 8, then 40 for each round |
| BitZ reduction stream | 4-byte length, then the stream |
| Opening stream | 4-byte length, then the stream |

Decoding rejects trailing bytes, a Pallas or reduction stream whose length
differs from the key's, and a non-canonical fp64 coefficient. The opening
stream holds the binary hash sumcheck, the ring switch, and the BEEP proof.
Its length can vary only in the number of Merkle siblings, which must lie
between the smallest and largest multiproof for the key's query counts.
Verification consumes every stream exactly and rejects otherwise.

A transcript is a BLAKE3 hasher in key-derivation mode with a domain string
as its context. To absorb a message it hashes a zero byte, the message length
as 8 bytes, and the message. To sample $n$ bytes it hashes a one byte and $n$
as 8 bytes, reads $n$ bytes of extended output, and hashes those bytes back
in. Each tag, hash, integer, nonce, and field element is its own message
unless stated otherwise.

Hinoki chains four transcripts: the circuit transcript, the BitZ reduction
transcript, the ring switch transcript, and the BEEP transcript. Each later
one absorbs a 32-byte context sampled from an earlier one, as the sections
below describe.

The circuit transcript has the domain `Halo2 BitZ circuit proof v1`. It
absorbs the following messages in order:

1. the key's application domain,
2. the 32-byte relation digest,
3. the base-two logarithm of the witness grid's row count, as 8 bytes,
4. for each instance column, its length as 8 bytes and then each cell as a
   canonical 32-byte Pallas element, one message per cell,
5. the Merkle root,
6. the six-byte opening frame,
7. the tag `masked binary reduction v1`,
8. the mixer seed, then the two binding evaluations as one message,
9. the tag `Halo2 BitZ masked Akita bridge v1`.

The proof's nonce must then pass the 10-bit work check of the next section,
before the first circuit challenge.

The opening frame holds the packed message logarithm with its two top bits
set, the query work bits, and the fold logarithm and inverse-rate logarithm
of each BEEP level. For an explicit Johnson slack $2^{-p}$, the high nibble
of the rate byte is $p - 7$.

The two binding points come from a separate transcript with the domain
`Halo2 BEEP witness binding v1`. It absorbs the root, the opening frame, the
number of occupied message words as 8 bytes, and the mixer seed, then samples
two elements of $\mathbb{F}_{2^{128}}$.

[Commitment](../halo2_proofs/src/plonk/hinoki/pcs/commitment.rs) · [Witness binding](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs) · [Transcript](../halo2_proofs/src/plonk/hinoki/transcript/mod.rs) · [Proof encoding](../halo2_proofs/src/plonk/hinoki/proof/proof_encoding.rs) · [Instance shape](../halo2_proofs/src/plonk/hinoki/instance.rs)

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

### Transcript and encoding

These reductions continue the circuit transcript. After the nonce in the
proof header, the verifier samples the weights that batch the Pallas
equations. The masked gate reduction then absorbs the tag
`masked Pallas circuit reduction v2`.

- A Pallas message is a canonical 32-byte encoding. The verifier rejects any
  other encoding and absorbs each message as it reads it.
- A Pallas challenge reduces 64 sampled bytes modulo the field order.
- A work check samples a 32-byte seed from the transcript and hashes it with
  an 8-byte nonce under the BLAKE3 context `zcash/halo2-blake3-bitz/work/v1`.
  The first four digest bytes, read as an integer, must be below $2^{22}$,
  which is 10 bits of work. The transcript then absorbs the nonce.
- A work check precedes the challenge of each gate sumcheck round, the
  projection challenge, and the final challenge that batches the mask checks.
  The sacrifice challenges and the challenges of the batched product check
  have none.
- The verifier rejects a sacrifice challenge $\tau = 0$.

The bridge column sums are 25 integers of 8 bytes each. The verifier rejects
a sum of $2^b$ or more, where $b \le 63$ is the bit bound that the key derives
for the columns. It absorbs the sums and samples the 25 batching weights
without a work check.

An element of $\mathbb{F}_{q^2}$ is two 8-byte coordinates, each below $q$,
with the coefficient of $u$ second. A challenge takes 16 sampled bytes and
resamples until both coordinates are below $q$. The bit sumcheck has one
round for each coordinate of a bit address in the witness grid. A round
sends the constant and quadratic coefficients of its polynomial, then a
nonce with the same 10-bit work check.

After the last round the verifier samples a 32-byte context from the circuit
transcript. The BitZ reduction and ring switch transcripts absorb it.

[Key generation](../halo2_proofs/src/plonk/hinoki/proof/keygen.rs) · [Prover](../halo2_proofs/src/plonk/hinoki/proof/prover.rs) · [Verifier](../halo2_proofs/src/plonk/hinoki/proof/verifier.rs) · [Lookup key declaration](../halo2_proofs/src/plonk/circuit.rs) · [Table validation](../halo2_proofs/src/plonk/hinoki/circuit/relation/mod.rs) · [Factored lookup checks](../halo2_proofs/src/plonk/hinoki/circuit/relation/split_lookup.rs) · [fp64 bit sumcheck](../halo2_proofs/src/plonk/hinoki/proof/reductions/fp64_bit_sumcheck.rs) · [Masked Pallas reduction](../halo2_proofs/src/plonk/hinoki/proof/reductions/masked_pallas.rs) · [Work check](../halo2_proofs/src/plonk/hinoki/proof/reductions/sumcheck.rs)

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

### Transcript and encoding

The binary hash sumcheck runs in the ring switch transcript, after the tag
`masked binary gate sumcheck v1`. That transcript, its challenge blocks, and
its work check are specified in the next two sections. A circuit with more
than one gate first samples a challenge block that batches the gates.

The sumcheck sends a masked linear term, then two masked coefficients for
each round, and samples one scalar per round. The product check sends two
masked children, samples a sacrifice challenge $\tau$, and sends two
differences. The verifier rejects $\tau = 0$. One more scalar combines the
children with the linear term, and a final block of four challenges batches
the mask checks.

For the separated cell bindings the transcript absorbs the tag
`Halo2 BitZ binary cell bindings v1` and samples a 32-byte seed. Keyed BLAKE3
expands the seed into one 16-byte weight for each bound bit. To batch the
binary claim with the arithmetic claim, the transcript absorbs the arithmetic
target and the binary target, then samples one scalar. Neither step has a
work check.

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

### Transcript and encoding

The reduction stream has its own transcript, with the domain
`Halo2 BitZ Akita reduction v1`. It absorbs the 32-byte context, the Merkle
root, the mixer seed, the binding evaluations, the two-byte grid frame, and
the six-byte opening frame. The grid frame holds the base-two logarithms of
the row and column counts. Tags follow: `compact opening work v1` when the
relation has factored lookup checks, then `masked binary reduction v1` and
`masked GKR products v1`.

- An element of $\mathbb{F}_{2^{128}}$ is 16 bytes, and every 16-byte string
  is valid. A challenge is 16 sampled bytes.
- A masked row fold takes $\lceil (64 + r) / 8 \rceil$ bytes for $2^r$ rows.
  The verifier rejects a value of $2^{64 + r}$ or more. Each masked quotient
  is 3 bytes. The transcript absorbs every message as it is read.
- Each prime candidate is 8 sampled bytes with the top and bottom bits set.
  The transcript keeps a candidate that is prime and differs from the
  earlier primes, and absorbs it. The primes have no work check.
- A block of $k$ challenges carries $\lceil \log_2 3k \rceil$ bits of work.
  The check hashes the transcript's current 32-byte digest, the bit count as
  4 bytes, and the nonce as 8 bytes under the BLAKE3 context
  `Halo2 BitZ opening proof of work v1`. The first eight digest bytes, read
  as an integer, must have at least that many leading zero bits. The
  transcript then absorbs the nonce as 8 bytes.
- On the wire a nonce takes 2 bytes when the relation has factored lookup
  checks and 8 bytes otherwise.

The stream holds the masked row folds, the Pallas bridge quotient, one
quotient for each prime, and one for each fp64 coordinate. The primes are
sampled after the bridge quotient. GKR follows. Its root point is a block of
$c + 2$ challenges for $2^c$ columns. Each sumcheck round sends two masked
fields and samples one scalar. Each layer sends two masked children, samples
a sacrifice challenge $\tau$, sends two differences, and samples the scalar
that joins the children. The verifier rejects $\tau = 0$. A final block
batches the four mask checks of every layer. The verifier rejects a stream
with bytes left over.

[BitZ bridge](../halo2_proofs/src/plonk/hinoki/pcs/bitz/mod.rs) · [Prime fingerprints](../halo2_proofs/src/plonk/hinoki/pcs/bitz/prime_fingerprints.rs) · [GKR](../halo2_proofs/src/plonk/hinoki/pcs/gkr/mod.rs) · [Challenge blocks](../halo2_proofs/src/plonk/hinoki/pcs/mod.rs)

</details>

<details>
<summary>Masked ring switch and trace packing</summary>

| Prover | Verifier |
| --- | --- |
| Runs the masked binary opening sumcheck on the batched GKR and hash claim. Computes the tensor slices locally and uses them to form 128 field elements with trace zero, using committed seed masks. Sends those elements, then a blinded linear combination of the seeds after deriving batch weights. | Replays the sumcheck and checks the 128 traces. Derives a fresh challenge after the blinded combination and batches the checks into one packed inner-product claim. The claim covers the witness words, sumcheck masks, trace seeds, and two blinding words. |

### Transcript and encoding

The opening stream has the third transcript, with the domain
`Halo2 BitZ ring switch v1`. It absorbs the same header as the reduction
transcript, then the whole reduction stream as one message. It uses the same
challenge blocks, work check, and nonce width.

When the circuit has binary gates, the binary hash sumcheck runs first,
followed by the scalar that batches it with the arithmetic claim. Each round
of the binary opening sumcheck sends two masked coefficients and samples one
scalar. The prover then sends the 128 trace-zero values, and the verifier
rejects any value whose trace is not zero. A block of 128 challenges gives
the batch weights. The prover sends the blinded combination, and one more
scalar follows.

The verifier then samples a 32-byte context from this transcript for BEEP.
The rest of the opening stream is the BEEP proof.

[Ring switch](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/mod.rs) · [Trace packing implementation](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/trace_packing.rs) · [Sumcheck bit packing paper](https://opencryptology.org/2026/2770) · [Shared opening](../halo2_proofs/src/plonk/hinoki/pcs/mod.rs)

</details>

<details>
<summary>BEEP opening</summary>

| Prover | Verifier |
| --- | --- |
| Supplies fold and evaluation messages for the packed inner product. Commits to the intermediate folded message and sends the final folded message. Supplies the sampled codeword values and Merkle multiproofs at each level. | Replays the folds, challenge sampling, and proof-of-work checks. Authenticates the sampled rows and checks that they fold consistently. Computes the final inner product directly. This also authenticates the two initial binding evaluations. |

The final folded message lets the verifier reconstruct one lane of each row
sampled at the final level before checking the Merkle multiproof.

### Transcript and encoding

BEEP has the fourth transcript, with the domain `Halo2 BEEP opening v1`. It
absorbs the Merkle root, the opening frame, the number of occupied message
words as 8 bytes, the mixer seed, the binding evaluations, and the context
from the ring switch transcript. It then absorbs each weight of the packed
claim, after the verifier extends the weights for the compact mask, and the
target.

- Work checks follow the rule of the BitZ reduction, always with 8-byte
  nonces. One precedes each fold challenge, each batching challenge, and each
  level's query positions.
- At a level with $b$ positions outside the agreement threshold and list
  bound $L$, a fold challenge carries $\lceil \log_2 (b + 1 + 2L) \rceil$ bits
  and a batching challenge $\lceil \log_2 L \rceil$ bits. The batch that
  follows a level's queries uses the next level's list bound. The query
  positions carry the profile's grinding bits. These values and the query
  counts are derived from the profile in integer arithmetic.
- The verifier rejects a first fold challenge of zero.
- Query positions are the low bits of sampled field elements. Sampling
  repeats until the level has its number of distinct positions, which are
  then used in increasing order.
- For each level the proof gives the opened rows, the Merkle siblings, and
  one 32-byte salt per row. At the final level each row omits the first lane
  whose fold weight is nonzero, and the verifier reconstructs it from the
  final message.
- A leaf is the BLAKE3 hash of the salt and the row under the context
  `Halo2 BitZ salted codeword Merkle leaf v1`. A node hashes its two children
  under `Halo2 BitZ codeword Merkle node v1`. The multiproof gives, from the
  leaves up and in increasing position order, each sibling that is not
  itself on a queried path. The verifier rejects any other number of
  siblings.
- The verifier rejects a proof with bytes left over.

[BEEP opening](../halo2_proofs/src/plonk/hinoki/pcs/beep/mod.rs) · [Merkle multiproofs](../halo2_proofs/src/plonk/hinoki/pcs/commitment.rs)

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
- The 25 weights that batch the bridge column sums are sampled from
  $\mathbb{F}_{q^2}$ without proof of work, at error $1/q^2 \approx 2^{-128}$.
- A nonzero bridge residual is below $2^{280}$ and has at most four prime
  factors above $2^{63}$. About $2^{57.5}$ primes can be sampled, so three
  distinct primes all divide it with probability about $2^{-168}$.
- BEEP follows the round errors of Theorem 4.6 of its paper, with proof of
  work before each fold, batching and query challenge.

[Compact BEEP mask](../halo2_proofs/src/plonk/hinoki/pcs/beep/compact_mask.rs) · [GKR masks](../halo2_proofs/src/plonk/hinoki/pcs/gkr/transcript_masks.rs) · [Trace-packing masks](../halo2_proofs/src/plonk/hinoki/pcs/ring_switch/trace_packing.rs) · [Pallas masks](../halo2_proofs/src/plonk/hinoki/proof/reductions/masked_pallas.rs)

</details>
