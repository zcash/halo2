# Ironwood recovery fixtures

This crate exercises the ZIP 2005 one-note recovery circuit with public
Orchard note and key derivations. The circuit opens a legacy note, checks
its 32-level Poseidon membership path, and binds the nullifier, candidate
output commitment, and value balance. The fixture covers both recovery key
branches and both address scopes. The circuit and proof fixtures use the
37-query, three-fold FRI profile at `k = 17`.

Run the suite from the Halo 2 checkout.

```sh
cargo test --locked --release --manifest-path ironwood_recovery/Cargo.toml
```

Run the full proving check for both key branches with several GiB of RAM
available.

```sh
cargo test --locked --release --manifest-path ironwood_recovery/Cargo.toml -- --ignored proves_recoveries_under_fri
```

The stored input and proof bytes and the pinned circuit description live
under `tests/fixtures`. Generate replacements with
`-- --ignored write_recovery_proof_fixture`. The generator writes to
`IRONWOOD_FRI_FIXTURE_DIR` or a directory under the system temporary
directory.

The Poseidon tree's collapsing property and the signature-of-knowledge
security of the recovery proof remain proof obligations for deployment.
[ZIP 2005](https://zips.z.cash/zip-2005#repairing-the-note-commitment-merkle-tree)
