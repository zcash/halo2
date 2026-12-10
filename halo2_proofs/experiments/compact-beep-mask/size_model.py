"""Size the two BEEP domains using existing Recovery geometry and wire rules."""

import json
import math
from pathlib import Path
import re

FIELD_BITS = 128
WORD_BYTES = FIELD_BITS // 8
HASH_BYTES = 32
NONCE_BYTES = 8
MIXER_SEED_BYTES = 32
FOLD_LOGS = (4, 4)
INV_RATE_LOGS = (6, 7)
QUERY_WORK = 18
TARGET_BITS = 128
JOHNSON_SLACK = 1 / 256
BINDING_SAMPLES = 2
COMPACT_RANDOM_WORDS = 2048


def ceil_log2(x):
    return (x - 1).bit_length()


def ceil_div(a, b):
    return (a + b - 1) // b


def expected_siblings(leaves, queries):
    # A sibling hash appears when this subtree has an opening and its
    # sister has none. Sum that event over all subtrees at each height.
    def excludes(block):
        if leaves - block < queries:
            return 0.0
        return math.prod((leaves - block - i) / (leaves - i) for i in range(queries))

    return sum(
        (leaves // block) * (excludes(block) - excludes(2 * block))
        for block in (1 << i for i in range(leaves.bit_length() - 1))
    )


def size(packed_log, inv_rate_logs=INV_RATE_LOGS):
    log = packed_log
    # Include initial binding values in the view count. They are written
    # in the outer proof header, outside the BEEP byte stream.
    linear_views = BINDING_SAMPLES
    total_bytes = NONCE_BYTES  # initial batching work
    fold_grind_bits = []
    levels = []
    for level, (fold_log, inv_rate_log) in enumerate(zip(FOLD_LOGS, inv_rate_logs)):
        rate = 2 ** -inv_rate_log
        lanes = 1 << fold_log
        positions = 1 << (log - fold_log + inv_rate_log)
        agreement = math.sqrt(rate) + JOHNSON_SLACK
        bad = math.floor((1 - agreement) * positions)
        list_size = math.ceil(1 / (agreement * agreement - rate))
        miss = 1 - bad / positions
        queries = math.ceil((TARGET_BITS - QUERY_WORK) / -math.log2(miss)) + 1
        fold_grind_bits.append(ceil_log2(bad + 1 + 2 * list_size))
        samples_per_fold = []
        for _ in range(fold_log):
            log -= 1
            samples = ceil_div(
                TARGET_BITS + 3 * (FIELD_BITS + ceil_log2(list_size)) + 2 * ceil_log2(bad + 1),
                FIELD_BITS - log,
            )
            samples_per_fold.append(samples)
            fields = 2 * samples + 2
            linear_views += fields
            total_bytes += fields * WORD_BYTES + 2 * NONCE_BYTES
        if level == 0:
            total_bytes += HASH_BYTES + NONCE_BYTES + BINDING_SAMPLES * WORD_BYTES
            linear_views += BINDING_SAMPLES
        else:
            total_bytes += (1 << log) * WORD_BYTES
            linear_views += 1 << log
        queried_fields = queries * (lanes - (level == 1))
        siblings = expected_siblings(positions, queries)
        total_bytes += (queries + siblings) * HASH_BYTES + queried_fields * WORD_BYTES + NONCE_BYTES
        linear_views += queried_fields
        levels.append({
            "query_count": queries,
            "lanes": lanes,
            "leaves": positions,
            "codeword_bytes": positions * lanes * WORD_BYTES,
            "expected_merkle_siblings": siblings,
            "deep_samples_per_fold": samples_per_fold,
        })
    return {
        "packed_words": 1 << packed_log,
        "inverse_rate_logs": inv_rate_logs,
        "initial_codeword_bytes": levels[0]["codeword_bytes"],
        "final_words": 1 << log,
        "linear_views_upper_bound": linear_views,
        "fold_grind_bits_per_level": fold_grind_bits,
        "expected_beep_bytes": total_bytes,
        "levels": levels,
    }


geometry = Path(__file__).with_name("geometry.log").read_text()
line = re.search(
    r"ladder=beep-mask-pallas:6-7.*active_words=Some\((\d+)\) policy_frame=\[([^\]]+)\]",
    geometry,
)
assert line is not None
active = int(line[1])
log, work, first, rate0, second, rate1 = map(int, line[2].split(", "))
current_log = log & 127
assert work == QUERY_WORK and (first, second) == FOLD_LOGS and (rate0, rate1) == INV_RATE_LOGS
candidate_log = ceil_log2(active + COMPACT_RANDOM_WORDS)
current, compact = size(current_log), size(candidate_log)
compact_wide_switch = size(candidate_log, (6, 8))
# Published single-threaded M3 Pro medians at Orchard 0f655740 and Halo2 18620c2d.
reference_proof = {"portable": 83119, "arm64_assembly": 83007}
for candidate in [compact, compact_wide_switch]:
    assert candidate["linear_views_upper_bound"] <= COMPACT_RANDOM_WORDS
    delta = current["expected_beep_bytes"] - candidate["expected_beep_bytes"]
    candidate["expected_beep_savings_bytes"] = round(delta)
    candidate["projected_proof_bytes"] = {
        backend: round(baseline_bytes - delta + MIXER_SEED_BYTES)
        for backend, baseline_bytes in reference_proof.items()
    }
summary = dict(
    active_words=active,
    current_random_words=(1 << current_log) - active,
    compact_random_words=COMPACT_RANDOM_WORDS,
    current=current,
    compact=compact,
    compact_wide_switch=compact_wide_switch,
    mixer_seed_bytes=MIXER_SEED_BYTES,
    reference_proof_bytes=reference_proof,
)
print(json.dumps(summary, indent=2))
