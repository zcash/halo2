#!/usr/bin/env python3
"""Regenerate, or check, every generated check module under `Halo2/CI`.

Usage (from any directory):

    python3 lean/scripts/ci/regenerate.py            # rewrite the generated modules
    python3 lean/scripts/ci/regenerate.py --check    # write nothing; fail if one is stale

Runs every generator of this directory (`GENERATORS`), each of which reads the
transcription of a fixture, `Halo2/CI/<Fixture>/Transcription.lean`, and renders the
modules that spell what only that fixture knows: its window tables, the columns and the
cells of its `hash_to_point` shapes, and the levels of its Merkle path. Run it after
`cargo test` has rewritten a fixture (see "Regenerating" in `lean/README.md`).

With `--check`, every generator is run with `--check`: nothing is written, and each
names, on the standard error, the files that are not what the fixtures render to. This
is what CI runs.

A generated module names its generator on its first line. In both modes, a module that
names a generator which no longer renders it, or a script that is not a generator of
`GENERATORS`, is an error: nothing would regenerate the file, and `lake build` would
still build it. The message names the file, which is then to be deleted by hand.

The exit code is 0 if every generator succeeded, and 1 otherwise: with `--check`, when a
file is stale, and in either mode when a fixture is not of the form that a generator
expects, which the generator explains, or when a module is left without a generator.
"""
import argparse
import pathlib
import subprocess
import sys

sys.dont_write_bytecode = True  # Leave no `__pycache__` next to the scripts.

import common  # noqa: E402

HERE = pathlib.Path(__file__).resolve().parent

# Every generator, in an order in which each could be checked by Lean: a module that
# `merkle_gen.py` writes imports a module that `sinsemilla_gen.py` writes.
GENERATORS = [
    "mulfixed_gen_tables.py",
    "sinsemilla_gen.py",
    "merkle_gen.py",
]


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument(
        "--check", action="store_true",
        help="write nothing; exit 1 if a generated file is not what its fixture renders to")
    args = parser.parse_args()
    failed = []
    for script in GENERATORS:
        # `-B`: leave no `__pycache__` next to the scripts.
        command = [sys.executable, "-B", str(HERE / script)] + (["--check"] if args.check else [])
        if subprocess.run(command).returncode != 0:
            failed.append(script)
    for script in failed:
        print("%s failed" % script, file=sys.stderr)
    # A generator reports the modules that name it and that it does not render. These
    # name no generator that is run.
    orphans = [(path, script) for path, script in common.generated_modules().items()
               if script not in GENERATORS]
    for path, script in orphans:
        print("%s names %s as its generator, which is not a generator: delete the file"
              % (common.relative(path), script), file=sys.stderr)
    if not failed and not orphans and args.check:
        print("every generated module is what its fixture renders to")
    return 1 if failed or orphans else 0


if __name__ == "__main__":
    sys.exit(main())
