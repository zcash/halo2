# Experiments (local fork, not for upstream)

This folder holds test statements and scripts for the recursion work on Hinoki.
Nothing here is part of the halo2 workspace.

- `hashonly/`: a statement with hashes only (BLAKE3 paths, a sum, a credential hash).
  Build: `cd experiments/hashonly && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release`
  Run: `RAYON_NUM_THREADS=1 HALO2_FULL_BITZ_TRACE=1 target/release/hashonly <parts> <depth> <ladder>`
  Argument 6 selects the key: `native` (the default), `akita` (upstream's masked fp64 bridge, type
  `Fp64Key`; its first name was Akita) or `akita-sep` (the fp64 bridge with separated binary columns).
  The relation prints need `HALO2_FULL_BITZ_CENSUS=1`. The two fp64 keys need the ladder
  `beep-mask-pallas-compact:`, and `akita-sep` needs argument 5 (the row log), for example
  `hashonly 8 30 beep-mask-pallas-compact:6-8 128 18 akita-sep`.
- `gfrows/`: N products in GF(2^128) of the kind that a hash-based verifier computes
  (a Horner evaluation, the powers of a challenge, a combination with public constants).
  Mode `rows` uses the product rows of the fork. Mode `gates` builds each product from AND gates.
  Build: `cd experiments/gfrows && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release`
  Run: `RAYON_NUM_THREADS=1 HALO2_FULL_BITZ_TRACE=1 target/release/gfrows <log2 N> <ladder> <rows|gates>`
- `recursion/`: gadgets for a circuit that verifies a Hinoki proof (BLAKE3 modes, the transcript,
  a Merkle opening, sumcheck round checks and helpers over GF(2^128) words), and a workload binary.
  The gadgets are not wired to the bytes of an inner proof.
  Test: `cd experiments/recursion && cargo +1.97.1 test --release`
  Run: `RAYON_NUM_THREADS=1 target/release/recursion compressions=1900 openings=39x256x17,30x128x16 rounds2=300 rounds3=300 products=80000 fraction=0.74`
  Unit costs: `python3 units.py target/release/recursion 0 1`
- `stages.py`: prints the median time of each prover stage from a run log.

## SHA3 by GKR (branch `hinoki-recursion-sha3`)

The binary builder has `keccak_f1600`, `keccak_f1600_enforce` and `sha3_256`. One GKR proves all
permutations of a circuit (`halo2_proofs/src/plonk/bitz/proof/keccak.rs`). A permutation costs 1600
witness bits and no bit gate.

- `recursion/src/sha3.rs`: SHA3-256, Merkle hashes and a sponge transcript over the permutation.
  `recursion/tests/sha3.rs` compares them with the `sha3` crate (a dev dependency).
- The workload binary has `hash=blake3|sha3`. More arguments: `rounds=N` (exactly N transcript rounds),
  `round_bytes=B` (more absorbed bytes in each round), `nodes=N` (a chain of Merkle nodes) and
  `permutations=N` (N permutations with input bits of their own).
  Run: `RAYON_NUM_THREADS=1 HALO2_FULL_BITZ_TRACE=1 target/release/recursion hash=sha3 rounds=229 round_bytes=261 openings=39x256x12,30x128x11 nodes=62 products=76060`
- Unit costs: `python3 units.py target/release/recursion hash=sha3`.
- `sponge_counts.py`: the transcript work of one verification in SHA3 units. Build a binary with the
  feature `count`, run it with `HALO2_BITZ_COUNT=1 HALO2_BITZ_IO=1`, and give the log to the script.
- Native speed of the two hashes: `cargo +1.97.1 test --release --test sha3 -- --ignored --nocapture`.

Set `HALO2_BITZ_DENSE_LIFT=1` to select the lift over the full witness (the upstream path).

## Switches for a recursive verifier (verifier prep)

A ladder can end with switches, for example `beep:6-8+noweights+gkrcoef+cap5`.
The switches are in `halo2_proofs/src/plonk/bitz/pcs/beep/prep.rs`.

- `noweights` (A1): the BEEP transcript does not absorb the weight vector.
- `gkrcoef` (A2): a GKR round sends two coefficients. The verifier uses no inverse.
- `cap<c>` (A3): the proof has a fixed shape, with full Merkle paths below a cap of 2^c nodes.
- `third=<f>/<r>` (A6): BEEP has a third level that folds f variables at rate 2^-r.
  The witness can then have 2^27 bits.

- `rtx` (recursion transcript): each transcript has a chained state of 32 bytes. Each compression is
  one BLAKE3 keyed hash of at most 64 bytes with the state as the key. A work check is a part of the
  step that absorbs the message. The rules are at the top of `Chain` in
  `halo2_proofs/src/plonk/bitz/transcript.rs`.
- `hints` (recursion transcript): the BEEP transcript does not absorb the opened rows, the salts, the
  caps and the Merkle paths. An absorbed root binds them.

For a ladder without a suffix, the environment variable `HALO2_BITZ_PREP` gives the switches
(same text, without the first `+`). Use it to run the tests with the switches:
`HALO2_BITZ_PREP=noweights+gkrcoef+cap5 cargo +1.97.1 test -p halo2_proofs --features unstable-hinoki --release --lib bitz`.
Do not use `third=` for the whole test set: most unit tests have messages that are too small for
three levels. Use it with the filter `bitz::proof`.

## Operation counters of the verifier (V)

The cargo feature `unstable-bitz-counters` of `halo2_proofs` counts the BLAKE3 compressions and the
GF(2^128) operations of one verification, by phase. The rules are at the top of
`halo2_proofs/src/plonk/bitz/counters.rs`. Set `HALO2_BITZ_COUNT=1` to print the counts after each
verification.

The feature `unstable-bitz-counters-pallas` adds the Pallas field operations. It needs a patched
`pasta_curves`:

1. Copy the source of `pasta_curves` 0.6.4 from the cargo registry to a folder of your own.
2. Apply `experiments/pasta_curves-0.6.4-opcount.patch` in that folder (`patch -p1`).
3. Build with the patch on the command line. Then no manifest in this repository names the folder:

```
cd experiments/hashonly
RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release --features count-pallas \
  --config 'patch.crates-io.pasta_curves.path="/path/to/pasta_curves"'
RAYON_NUM_THREADS=1 HALO2_BITZ_COUNT=1 target/release/hashonly 8 30 beep:6-8 > run.log
python3 ../counts.py run.log
```

`counts.py` prints the table of the last accepted verification and the totals that change between runs.
The count lines also hold the transcript events: `tx_absorbs`, `tx_absorb_bytes`, `tx_squeezes`,
`tx_squeeze_bytes`, `tx_output_compressions` and `work_checks`.

The workload binary of `recursion/` takes `transcript=chained` for the format of `rtx`, `works=N` for
N work checks, and `capped=AxLxDxC` for A openings in one real tree of depth D below a cap of 2^C nodes.

## Verifier core, settle and claim fold (deferred claims)

The switch `defer` splits the verifier of the clear profile `beep:` (the code is in
`halo2_proofs/src/plonk/bitz/proof/deferred.rs` and the files that it names).

- `Key::verify_core` does each check that does not read the binary gate matrix. It returns the claims on the matrix.
- `Key::settle` evaluates the matrix and checks the claims. `Key::verify` runs both.
- `Key::fold` and `Key::check_fold` reduce the claims of several proofs of one key to one claim.
  `Key::settle_folded` checks that claim.
- A proof whose claims are not settled proves nothing.

`deferred/` runs these steps on the statement of `hashonly/`:

```
cd experiments/deferred && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release
RAYON_NUM_THREADS=1 target/release/deferred 8 30 beep:6-8+noweights+gkrcoef+cap5+defer 2,8,32,64
```

With the feature `count-pallas` (see above) and `HALO2_BITZ_COUNT=1`, each step runs one time and prints its
counts under its own label (`core`, `settle`, `fold`, `check_fold`, `settle_folded`).
Run the tests with the split: `HALO2_BITZ_PREP=defer cargo +1.97.1 test -p halo2_proofs --features unstable-hinoki --release --lib bitz`.

More switches of the split, and the fold of one recursion step:

- `deferp`: the core also takes the values of the Pallas matrix work from the proof (three kinds of values). It needs `defer`.
- `lift<b>`: the lift uses blocks of 2^b bits. Its grid is then independent of the opening grid.
- `Key::fold` takes the claims of proofs and the claims of earlier folds (`FoldInput`). The fifth argument of
  `deferred` is the number of steps of a chain of folds of two inputs:
  `deferred 8 30 beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer 2,8,32,64 8`.

## The split for a key with product rows (row claims)

The split of `defer` now covers a circuit with product rows over GF(2^128) (`gf_mul` and the other row
functions of the builder). The code is in `halo2_proofs/src/plonk/bitz/proof/gf_rows/deferred.rs` and in
the files of the split.

- The core replays the row sumcheck. It takes the projection of the rows on the witness bits from the proof,
  in one sum with the values of the bit gates. The claim holds the challenges of the row proof.
- `Key::settle` runs the projection of the gates and of the rows.
- `Key::fold` and `Key::check_fold` take such claims. The folded claim holds a gate point and a row point.
- `Claims::row_values` and `Key::claims_from_values_with_rows` give the row point as plain values.

`rowclaims/` measures the steps on the statement of `gfrows/` (with AND gates on bits of its words) and on
the outer statement of `verifier/`:

```
cd experiments/rowclaims && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release
L=beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp
RAYON_NUM_THREADS=1 target/release/rowclaims 14 $L 0 1        # <log2 rows> <ladder> <and gates> <fold>
RAYON_NUM_THREADS=1 target/release/outer runs=3 ladder=$L fold=0
RAYON_NUM_THREADS=1 cargo +1.97.1 test --release -- --include-ignored --test-threads=1
```

With the feature `count-pallas` and `HALO2_BITZ_COUNT=1`, each step prints its counts. The phase `gf_rows`
holds the row sumcheck and the row projection.

## Upstream's own benchmark on a halo2 tree

`bench-upstream.sh <path of a halo2 tree>` runs the Recovery benchmark of zcash/orchard pull request 605
(head `ffcfe78f`) against the tree, with three measured proofs, and prints one line: prove time, verify
time, proof bytes and peak memory (medians; the first proof is a warm-up). It exports the orchard revision
to a work folder and names the three halo2 crates by path there. The orchard clone and the halo2 tree do
not change. The profile is the profile of the upstream fixture: the fp64 key with separated binary columns
and the ladder `beep-mask-pallas-compact:6-8~14-10`.

```
ORCHARD_DIR=/path/to/orchard experiments/bench-upstream.sh /path/to/halo2-tree
HINOKI_MASKED_FP64=0 experiments/bench-upstream.sh /path/to/halo2-tree     # the native key
```

Without `ORCHARD_DIR` the script makes a clone. The tree can be pure upstream, this branch, or a branch
on the old file layout: the benchmark uses public names only.

The archived replay of orchard (`python3 benches/hinoki/bench.py`) does not run on a current tree. It
exports orchard `5050d272` and pins halo2 `a88d251e` with `benches/hinoki/halo2.patch`. Its fixtures use
names that exist only at that halo2 revision (`Key::for_action`, `Key::new_with_blake2b`,
`dev::plonk_fixture`). It measures that old revision, on any machine, and it does not read the tree
under test.

## The split for a key with Keccak permutations (Keccak claims)

The split of `defer` now covers a circuit with Keccak permutations (`keccak_f1600`, `sha3_256` of the builder).
The code is in `halo2_proofs/src/plonk/bitz/proof/keccak/deferred.rs` and in the files of the split.

- The core runs the rounds of the Keccak GKR. It does not evaluate the weights of the linear layer: each of
  the layers 22 to 0 leaves one open equation on the fixed matrix of the linear layer. The core checks the
  last layer (round 23) with a closed form.
- The core takes the projection of the two claims on the witness bits from the proof, in one sum with the
  values of the bit gates and of the product rows. The claim holds the two points of the Keccak proof.
- `Key::settle` evaluates the 23 equations and runs the projections.
- `Key::fold` and `Key::check_fold` take such claims. The folded claim holds one Keccak point and one equation.
- `Claims::keccak_values` and `Key::claims_with_keccak` give the Keccak point as plain values.

`keccakclaims/` measures the steps on a statement of N permutations and on the outer statement of `verifier/`
with the `sha3` profile (AND gates, product rows and permutations):

```
cd experiments/keccakclaims && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release
L=beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3
RAYON_NUM_THREADS=1 target/release/keccakclaims 10 $L 0 1     # <log2 permutations> <ladder> <chained> <fold>
RAYON_NUM_THREADS=1 target/release/keccak_outer runs=3 inner=sha3 blocks=250 ladder=$L+third=3/8+lift10 fold=1
RAYON_NUM_THREADS=1 cargo +1.97.1 test --release -- --test-threads=1
```

With the feature `count-pallas` and `HALO2_BITZ_COUNT=1`, each step prints its counts. The phase `keccak`
holds the rounds of the GKR (core) and the projection (settle). The phase `keccak_layers` holds the weights of
the linear layer.

`keccakclaims/src/circuit.rs` is the Keccak part of the core as a circuit part, on the dual circuit of
`verifier/`: the Keccak proof bytes and a transcript in, the claims out. `tests/circuit.rs` compares it with
the native core on a Keccak GKR proof on a transcript of its own (`keccak_gkr_prove`, `keccak_gkr_core` of
`recursion_api`). The part is not wired into the verifier circuit.

## Heap probe by stage (prover memory)

The cargo feature `memprobe` of `verifier/` and `note/` installs an allocator that counts the live heap
bytes and their peak (`halo2_proofs/src/plonk/bitz/memprobe.rs`, feature `unstable-bitz-memprobe`).
Each stage mark of the prover then ends one stage of the probe.

```
cd experiments/verifier && RUSTFLAGS='-C target-cpu=native' cargo +1.97.1 build --release --features memprobe --bin selfline
RAYON_NUM_THREADS=1 HALO2_BITZ_MEM=1 HALO2_BITZ_MEM_SITES=1 target/release/selfline on=exp,inplace profile=<ladder> prove=1 steps=2 negatives=0
```

- `HALO2_BITZ_MEM=1` prints one line for each stage: the live bytes at its entry, the peak inside it, the
  live bytes at its end, and the physical footprint of the process at the mark (macOS).
- `HALO2_BITZ_MEM_SITES=1` also prints the buffers of 1 MiB or more that were live at the peak of the stage:
  bytes, alignment and the functions that made the allocation. `HALO2_BITZ_MEM_LARGE=<bytes>` changes the limit.
  This mode takes a backtrace for each buffer. Do not read times from such a run.
- The counts are requested bytes. The process footprint on macOS is larger: the system allocator keeps freed
  large buffers. `MallocLargeCache=0` in the environment turns that cache off, and the footprint then follows
  the live bytes.

Switches of the memory work:

- `selfline release=0` keeps the copy of the binary circuit in the witness object while the prover runs.
  The default drops it after the witness check (`Witness::release_circuit`).
- `HALO2_BITZ_STREAM_COMMIT=0` selects the clear commitment that keeps the codeword. The default encodes
  one coset at a time and computes each opened row from the message again. The proof bytes are the same.
