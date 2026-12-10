# Compact BEEP masking for Recovery

Recovery occupies 33,427 packed words with the existing Pallas and binary
transcript pads. Dense BEEP masking raises the commitment domain to 131,072
words. This experiment fits the occupied words and 2,048 BEEP mask words
in a 65,536-word domain. The layout comes from the Recovery JoinSplit fixture
with the `beep-mask-pallas:6-7/4/18/17/0` profile. See the
[layout output](geometry.log) and the [Halo2 gadget revision](https://github.com/zcash/halo2/commit/18620c2d89647abb3287a0a1e3f9db2c689197bd).

## Proof size

| Setting | Initial codeword | Second codeword | Portable | ARM64 assembly |
| --- | ---: | ---: | ---: | ---: |
| Dense, 6–7 (measured) | 128 MiB | 16 MiB | 83,119 B | 83,007 B |
| Compact, 6–7 (projected) | 64 MiB | 8 MiB | 77,238 B | 77,126 B |
| Compact, 6–8 (projected) | 64 MiB | 16 MiB | 76,125 B | 76,013 B |

The measured baseline uses Orchard `0f655740` and Halo2 `18620c2d`.
The projection applies the modeled BEEP size delta to each baseline and adds
32 bytes for the public mixer seed. The [model](size_model.py) counts sampled
rows, salts, DEEP answers, fold messages, grinding nonces, the final message
and expected Merkle multiproof bytes. It uses the existing query formula
for each geometry.

## Joint linear hiding

Each occupied word `w[i]` becomes `w[i] + h[i] * r[bucket(i)]` over
GF(2^128). The pads `r` occupy dedicated positions. The verifier assigns
each pad the sum of the corresponding `q[i] * h[i]` weights, which cancels
its contribution to the dot product in characteristic two.

For fixed coins, let `A` map the physical message to the BEEP binding
evaluations, DEEP answers, sumcheck coefficients, sampled codeword rows,
and final reveal. Let `D` embed the occupied words and `M` mix the pads.
The joint hiding condition for uniform pads and an input claim with weights
`q` is `A D ker(q) ⊆ image(A M)`. The harness checks this condition by
eliminating the mask projection and replaying each dependency on the data.

Unrestricted pad assignment left five uncovered directions under each of
two forced Boolean fold schedules. The revised assignment gives distinct
pads to words that a Boolean fold can select together and excludes pad
positions revealed by that fold. It passed all 22 full-size checks across
the two rate settings, including the forced schedules at a 2,048-word
budget. The sampled runs at 1,536 words also passed and fit the same
commitment domain. See [the rank results](rank-results.csv).

These checks cover fixed synthetic schedules, conditioned on the input
opening claim. An end-to-end zero-knowledge argument still has to bound
exceptional schedules under Fiat–Shamir and cover correlations with the
salted Merkle commitment and the earlier transcript. This standalone
experiment uses synthetic linear algebra and size modeling.

## Reproduce

Run from this directory with Rust and Python 3.

```sh
rustc --edition 2021 -O -C target-cpu=native --cfg full_geometry linear_views.rs -o /tmp/beep-mask-rank
/tmp/beep-mask-rank
rustc --edition 2021 -O -C target-cpu=native --cfg full_geometry --cfg wide_switch linear_views.rs -o /tmp/beep-mask-rank-wide
/tmp/beep-mask-rank-wide
python3 size_model.py
```
