# IronwoodJoinSplit fixture

This crate models the [IronwoodJoinSplit statement] with a 32-level Poseidon
membership tree. A shared ZIP 2005 spending key derives the internal and
external incoming viewing keys. Each of two legacy inputs selects its scope,
derives its original Orchard nullifier, and checks membership when its value
is nonzero.

Two standard Ironwood Sinsemilla output commitments each take the corresponding
input's nullifier as rho. The circuit range-checks the four note values and
the two unsigned public amounts, then checks integer balance.

The model supplies each output's psi and rcm as witnesses. Post-break
deployment requires binding their V3 derivations to the output fields. The
Poseidon tree's collapsing property and the signature-of-knowledge security
of the recovery proof on the transaction digest also remain proof obligations.

Run the suite from the Halo 2 checkout.

```sh
cargo test --locked --release --manifest-path ironwood_recovery/Cargo.toml
```

Two sets of BLAKE2b advice columns share one lookup table. Each set
runs one input's note hashes and two key derivation hashes. The fixture
uses a 37-query, three-fold FRI profile at `k = 16`.
The pinned circuit description and proof live under `tests/fixtures`. Generate
replacements with `-- --ignored write_join_split_proof_fixture` in release mode.
The generator writes to `IRONWOOD_FRI_FIXTURE_DIR` or a directory under the
system temporary directory.

[IronwoodJoinSplit statement]: https://zcash.github.io/pqzcash/statements/ironwood-joinsplit.html
