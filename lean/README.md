# Lean library for halo2 circuits

`halo2_proofs::dev::lean` transcribes a halo2 circuit to Lean. This library,
`Halo2`, is what a proof about such a transcription builds on.

| Path | What it is |
| --- | --- |
| `Halo2/Proofs/Prelude.lean` | The definitions every transcription is stated with, such as `Region`, `All`, and `IsBool`. It is the one module a transcription imports, and it imports nothing. |
| `Halo2/Proofs/Reading.lean` | The tactic `each_field`, which reads a run of fields of a transcription whose names differ in one number. |

## Building

Install [elan](https://github.com/leanprover/elan). The Lean version is pinned in
`lean-toolchain`, and Mathlib and CompElliptic in `lakefile.toml`. From this directory:

```text
lake exe cache get
lake build
```

`lake exe cache get` downloads Mathlib's compiled files. `lake build` builds every
module under `Halo2`, whether or not another imports it. `lake build <Module>`
builds one module and what it imports, for example
`lake build Halo2.Proofs.Prelude`.
