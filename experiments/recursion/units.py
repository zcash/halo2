"""EXPERIMENT: the cost of one unit of each gadget.

For each gadget, run the workload binary with N units and with 2 N units.
The cost of one unit is the difference, divided by N.
Usage: python3 units.py <path of the recursion binary> [additions: 0 1] [hash=blake3|sha3] [only=<text>]
A last argument that is not 0, 1 or name=value also selects the cases whose name has this text.
With hash=sha3 the hash gadgets use Keccak by GKR, and the additions mode has no effect.
"""
import re, subprocess, sys

binary = sys.argv[1]
options = dict(a.split("=", 1) for a in sys.argv[2:] if "=" in a)
hash_kind = options.get("hash", "blake3")
modes = [a for a in sys.argv[2:] if "=" not in a]
only = options.get("only", "")
if modes and modes[-1] not in ("0", "1"):
    only = modes.pop()
modes = modes or (["0"] if hash_kind == "sha3" else ["0", "1"])
# name, argument for N units, N, the part line that counts the units, the hash that the
# case needs (True: each hash, False: no hash), and the argument and N for hash=sha3.
# The GKR pads the count of permutations to a power of two, and a pad permutation costs
# prover time. So the SHA3 counts give a power of two, or a little less.
# The smallest witness grid has 2^20 bits: both runs must be above it.
CASES = [
    ("transcript round (2 fields, work, challenge)", "compressions={}", 200, "transcript_rounds", True, ("rounds={}", 2048)),
    ("squeezed challenge", "challenges={}", 200, "challenges", True, ("challenges={}", 16384)),
    ("compression of 64 input bytes in a long hash", "blocks={}", 180, "blocks", True, ("blocks={}", 4350)),
    ("Merkle node (64 bytes in, 32 out)", "nodes={}", 100, "nodes", True, ("nodes={}", 2048)),
    ("Merkle leaf of 256 bytes, with the equality check", "openings={}x256x0", 60, "openings_256x0", True, ("openings={}x256x0", 1024)),
    ("Merkle leaf of 128 bytes, with the equality check", "openings={}x128x0", 100, "openings_128x0", True, ("openings={}x128x0", 2048)),
    ("Merkle opening, leaf 256 bytes, depth 17", "openings={}x256x17", 9, "openings_256x17", True, ("openings={}x256x17", 107)),
    ("Merkle opening, leaf 128 bytes, depth 16", "openings={}x128x16", 10, "openings_128x16", True, ("openings={}x128x16", 120)),
    ("Keccak permutation with 1600 input bits of its own", "permutations={}", 2048, "permutations", "sha3", None),
    ("sumcheck round, quadratic", "rounds2={}", 4000, "rounds2", False, None),
    ("sumcheck round, GKR", "rounds3={}", 2000, "rounds3", False, None),
    ("fold of a row of 16 lanes", "folds={}x16", 800, "folds_16", False, None),
    ("product", "products={}", 16000, "products", False, None),
    # EXPERIMENT (recursion transcript): the units of the two transcript formats.
    ("running: work check", "works={}", 200, "works", "blake3", None),
    ("chained: transcript round (2 fields, work, challenge)", "transcript=chained compressions={}", 600, "transcript_rounds", "blake3", None),
    # Two rounds come first. Without them the state is a constant, and the
    # builder folds each compression of a constant state into constants.
    ("chained: squeezed challenge", "transcript=chained compressions=2 challenges={}", 2400, "challenges", "blake3", None),
    ("chained: work check", "transcript=chained compressions=2 works={}", 600, "works", "blake3", None),
]

def run(argument, additions):
    out = subprocess.run([binary, *argument.split(), f"additions={additions}", f"hash={hash_kind}", "runs=4"],
                         capture_output=True, text=True, check=True).stdout
    part = {m.group(1): tuple(map(int, m.groups()[1:])) for m in re.finditer(
        r"part=(\S+) units=(\d+) bits=(\d+) gf_rows=(\d+) compressions=(\d+) permutations=(\d+)", out)}
    result = re.search(r"RESULT .* binary_bits=(\d+) gf_rows=(\d+) and_gates=(\d+) word_additions=(\d+) "
                       r"compressions=(\d+) bytes=(\d+) prove_ms_median=([\d.]+) verify_ms_median=([\d.]+) "
                       r"peak_rss_mb=\d+ permutations=(\d+)", out)
    return part, [float(x) for x in result.groups()]

print("| Gadget | additions | units | bits | GF rows | AND gates | word additions | compressions | permutations | prove µs | verify µs | ns per bit |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|")
for name, argument, n, part_name, hashes, sha3_case in CASES:
    if only not in name or (isinstance(hashes, str) and hashes != hash_kind):
        continue
    if hash_kind == "sha3" and sha3_case:
        argument, n = sha3_case
    for additions in modes:
        if additions == "1" and not hashes:
            continue
        p1, r1 = run(argument.format(n), additions)
        p2, r2 = run(argument.format(2 * n), additions)
        units = p2[part_name][0] - p1[part_name][0]
        d = [(b - a) / units for a, b in zip(r1, r2)]
        bits, rows, ands, adds, compressions, permutations = d[0], d[1], d[2], d[3], d[4], d[8]
        prove, verify = 1e3 * d[6], 1e3 * d[7]
        print(f"| {name} | {additions} | {p1[part_name][0]} / {p2[part_name][0]} | {bits:,.0f} | {rows:.1f} | {ands:,.0f} | "
              f"{adds:,.0f} | {compressions:.2f} | {permutations:.2f} | {prove:,.0f} | {verify:,.0f} | {1e3 * prove / bits:.0f} |", flush=True)
