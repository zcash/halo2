"""EXPERIMENT (Keccak GKR): the transcript work of one verification in SHA3 units.

Read the `bitz_io` lines of a run with the feature `unstable-bitz-counters` and
`HALO2_BITZ_IO=1`. They list each absorb and each output of the BLAKE3 transcripts
of the last verification. Print the byte counts and two conversions to a sponge
with a rate of 136 bytes:

- "same bytes": each byte that the BLAKE3 transcripts hash goes into one sponge
  (message headers of 9 bytes, outputs that are absorbed again). Each output pads
  and permutes. Each work check has one more hash of the seed and the nonce.
- "sponge": the transcript of `experiments/recursion/src/sha3.rs`. Only the
  message bytes are absorbed. A nonce has 2 bytes. A work check reads 2 bytes of
  the block that also gives the challenges. Outputs with no absorb between them
  read the same block of 136 bytes.

Usage: sponge_counts.py <log>
"""
import sys

RATE = 136
events = []
for line in open(sys.argv[1]):
    if line.startswith("bitz_io "):
        fields = line.split()[1:]
        if fields[0] == "start":
            events = []
        else:
            events.append(fields)

# Parse the events into operations.
ops, i = [], 0
while i < len(events):
    e = events[i]
    nxt = events[i + 1] if i + 1 < len(events) else None
    if e[0] == "a" and e[1] == "9" and nxt and nxt[0] == "o":
        # A squeeze: header, output, then the output is absorbed again.
        kind, length = nxt[1], int(nxt[2])
        assert events[i + 2] == ["a", str(length)], events[i:i + 3]
        ops.append(("seed" if kind == "work" else "squeeze", length))
        i += 3
    elif e[0] == "o":
        # The digest of an opening transcript for a work check.
        assert e[1] == "work"
        ops.append(("digest", int(e[2])))
        i += 1
    else:
        ops.append(("absorb", int(e[1]) - 9))
        i += 1

absorbs = [n for k, n in ops if k == "absorb"]
squeezes = [n for k, n in ops if k == "squeeze"]
checks = sum(1 for k, _ in ops if k in ("seed", "digest"))
hashed = sum(int(e[1]) for e in events if e[0] == "a")
print(f"absorb calls {len(absorbs)}, message bytes {sum(absorbs)}")
print(f"challenge outputs {len(squeezes)}, output bytes {sum(squeezes)}")
print(f"work checks {checks}")
print(f"bytes hashed by the BLAKE3 transcripts, with headers and absorbed outputs: {hashed}")

# Conversion 1: the same bytes through one sponge.
pending, same = 0, 0
for kind, n in ops:
    if kind == "absorb":
        pending += 9 + n
    elif kind in ("squeeze", "seed"):
        pending += 9
        same += pending // RATE + 1 + (n - 1) // RATE
        pending = n
    else:
        same += pending // RATE + 1
        pending = 0
    same += pending // RATE
    pending %= RATE
same_hashes = checks
print(f"same bytes: {same} permutations for the transcripts, {same_hashes} for the work hashes, "
      f"total {same + same_hashes}")

# Conversion 2: the sponge transcript of sha3.rs.
pending, available, sponge = 0, 0, 0
j = 0
while j < len(ops):
    kind, n = ops[j]
    if kind == "absorb":
        # The nonce after a work check is absorbed before the check: see below.
        pending += n
        available = 0
        sponge += pending // RATE
        pending %= RATE
    elif kind in ("seed", "digest"):
        # The native order is seed, work hash, absorb of the 8-byte nonce.
        # The sponge absorbs a 2-byte nonce and reads 2 work bytes.
        assert ops[j + 1] == ("absorb", 8), ops[j:j + 2]
        pending += 2
        sponge += pending // RATE + 1
        pending, available = 0, RATE - 2
        j += 1
    else:
        while n > 0:
            if available < min(n, 16):
                sponge += 1
                pending, available = 0, RATE
            take = min(n, available - available % 16 if n >= 16 else available)
            n -= take
            available -= take
    j += 1
print(f"sponge: {sponge} permutations for the transcripts and the work checks")
