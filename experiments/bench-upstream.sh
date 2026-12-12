#!/bin/sh
# EXPERIMENT: run upstream's Recovery benchmark (zcash/orchard pull request 605)
# against a halo2 tree, with three measured proofs, and print one line.
#
# Usage: experiments/bench-upstream.sh <path of a halo2 tree>
#
# The benchmark uses the profile of the upstream fixture: the fp64 key with
# separated binary columns and the ladder `beep-mask-pallas-compact:6-8~14-10`.
# Set HINOKI_MASKED_FP64=0 for the native key, or HINOKI_SEPARATE_BINARY=0 for
# the fp64 key on the usual layout.
#
# Variables:
#   ORCHARD_DIR        a clone of zcash/orchard that has the revision below.
#                      Without it, the script makes a clone in HINOKI_BENCH_DIR.
#   ORCHARD_REV        the orchard revision (default: head of pull request 605
#                      on 11 December 2026).
#   HINOKI_BENCH_DIR   work folder (default: $TMPDIR/hinoki-bench).
#   CARGO_TARGET_DIR   build folder (default: one folder for each halo2 tree).
#   SAMPLES            measured proofs (default 3). The first proof of the
#                      process is a warm-up and is not counted.
set -eu

if [ $# -ne 1 ] || [ ! -d "$1/halo2_proofs" ]; then
    echo "usage: $0 <path of a halo2 tree>" >&2
    exit 2
fi
tree=$(cd "$1" && pwd)
rev=${ORCHARD_REV:-ffcfe78f}
work=${HINOKI_BENCH_DIR:-${TMPDIR:-/tmp}/hinoki-bench}
samples=${SAMPLES:-3}
mkdir -p "$work"

orchard=${ORCHARD_DIR:-$work/orchard}
if [ ! -d "$orchard/.git" ] && [ ! -f "$orchard/.git" ]; then
    git clone -q https://github.com/zcash/orchard.git "$orchard"
fi
if ! git -C "$orchard" cat-file -e "$rev^{commit}" 2>/dev/null; then
    git -C "$orchard" fetch -q https://github.com/zcash/orchard.git pull/605/head
fi

# One exported copy of the benchmark for each halo2 tree. The manifest of the
# copy names the tree by path. The orchard clone itself does not change.
key=$(printf '%s' "$tree@$rev" | cksum | cut -d' ' -f1)
source="$work/$key/orchard"
if [ ! -f "$source/Cargo.toml" ]; then
    mkdir -p "$source"
    git -C "$orchard" archive "$rev" | tar -x -C "$source"
    for crate in halo2_gadgets halo2_poseidon halo2_proofs; do
        sed -i.orig -e "s|^$crate = { git = \"https://github.com/zcash/halo2.git\", rev = \"[0-9a-f]*\" }|$crate = { path = \"$tree/$crate\" }|" "$source/Cargo.toml"
        grep -q "^$crate = { path = \"$tree/$crate\" }" "$source/Cargo.toml" || {
            echo "the manifest of orchard $rev has no halo2 pin for $crate" >&2
            exit 1
        }
    done
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/$key/target}"

log="$work/$key/run.log"
(
    cd "$source"
    RUSTFLAGS='-C target-cpu=native' RAYON_NUM_THREADS=1 \
        HINOKI_MASKED_FP64_SAMPLES="$samples" HINOKI_MASKED_AKITA_SAMPLES="$samples" \
        cargo +1.97.1 bench --features recovery-circuit --bench recovery
) >"$log" 2>&1 || {
    echo "the benchmark failed, see $log" >&2
    tail -n 20 "$log" >&2
    exit 1
}

head=$(git -C "$tree" rev-parse --short HEAD 2>/dev/null || echo "no-git")
layout=$(sed -n 's/.*\(arithmetic_columns=[0-9/]*\).*/\1/p' "$log" | head -n 1)
awk -v tree="$tree" -v head="$head" -v rev="$rev" -v layout="${layout:-native}" '
    function median(values, n,    i, j, t) {
        for (i = 2; i <= n; i++) {
            t = values[i]
            for (j = i - 1; j >= 1 && values[j] > t; j--) values[j + 1] = values[j]
            values[j + 1] = t
        }
        return n % 2 ? values[(n + 1) / 2] : (values[n / 2] + values[n / 2 + 1]) / 2
    }
    /^recovery run=/ {
        split($2, run, "="); split($3, bytes, "="); split($4, prove, "="); split($5, verify, "=")
        if (run[2] > 0) { n++; b[n] = bytes[2]; p[n] = prove[2]; v[n] = verify[2] }
    }
    /^recovery process peak RSS bytes=/ { split($0, rss, "="); peak = rss[2] / 1048576 }
    END {
        if (n == 0) { print "no measured proof in the log" > "/dev/stderr"; exit 1 }
        printf "halo2=%s head=%s orchard=%s %s proofs=%d prove_ms=%.1f verify_ms=%.1f bytes=%d peak_mb=%.0f\n",
            tree, head, rev, layout, n, median(p, n), median(v, n), median(b, n), peak
    }' "$log"
