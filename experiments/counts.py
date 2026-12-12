"""EXPERIMENT (verifier prep, V): print the operation counts of one verification.

Read the `bitz_count` lines of a run log. Print a table of the last accepted
verification for each log. Usage: counts.py <log> [<log> ...]
"""
import re
import sys

KINDS = [
    ("gf_mul", "GF mul"),
    ("gf_sq", "GF sq"),
    ("gf_inv", "GF inv"),
    ("gf_inv_ops", "ops in GF inv"),
    ("fp_mul", "Fp mul"),
    ("fp_sq", "Fp sq"),
    ("fp_inv", "Fp inv"),
    ("hash_transcript", "transcript"),
    ("hash_grinding", "grinding"),
    ("hash_leaf", "leaves"),
    ("hash_node", "nodes"),
    ("hash_mixer", "mixer"),
    ("fq_mul", "Fq mul"),
    ("prime_mul", "prime mul"),
    ("prime_tests", "prime tests"),
]


def blocks(path):
    """Return the tables of the accepted verifications in a log."""
    tables, table, accepted = [], None, False
    for line in open(path):
        start = re.match(r"bitz_count verify accepted=(\w+)", line)
        if start:
            table, accepted = {}, start.group(1) == "true"
            continue
        row = re.match(r"bitz_count phase=(\w+) (.*)", line)
        if row and table is not None:
            table[row.group(1)] = {
                key: int(value) for key, value in (f.split("=") for f in row.group(2).split())
            }
            if row.group(1) == "total":
                if accepted:
                    tables.append(table)
                table = None
    return tables


def main():
    for path in sys.argv[1:]:
        tables = blocks(path)
        if not tables:
            print(f"{path}: no accepted verification")
            continue
        last = tables[-1]
        print(f"\n### {path.split('/')[-1]} ({len(tables)} accepted verifications)\n")
        print("| Phase | " + " | ".join(title for _, title in KINDS) + " |")
        print("|---|" + "---:|" * len(KINDS))
        for phase, counts in last.items():
            cells = " | ".join(f"{counts[key]:,}" for key, _ in KINDS)
            print(f"| {phase} | {cells} |")
        # Show which totals change from one proof to the next.
        varying = [
            title
            for key, title in KINDS
            if len({table["total"][key] for table in tables}) > 1
        ]
        for key, title in KINDS:
            values = sorted({table["total"][key] for table in tables})
            if len(values) > 1:
                print(f"\n`{title}` total over the runs: min {values[0]:,}, max {values[-1]:,}")
        if not varying:
            print("\nEach total is the same in all runs.")


main()
