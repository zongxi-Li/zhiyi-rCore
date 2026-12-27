"""Generate P11 boot assignments only. No build, disk mutation or Guest RPC."""
import csv
import random
import sys
from argparse import ArgumentParser

BASE = {"watch-index", "collab-metrics", "domain-fair"}
ABC = ("dep-boost", "path-cow", "live-query")
ALL = BASE | set(ABC) | {"slice-handoff"}
# One entry is one boot. The workload sweeps its own dimensions within that boot.
CASES = {
    "E1": {"flat": ALL - {"domain-fair", "slice-handoff"}, "fair": ALL},
    "E2": {"fifo": ALL - {"dep-boost", "slice-handoff"},
           "boost": ALL - {"slice-handoff"}, "handoff": ALL},
    "E3": {"copy": ALL - {"path-cow"}, "cow": ALL},
    "E4": {"indexed": ALL - {"live-query"}, "live": ALL},
    "E5": {"scan": ALL - {"watch-index"}, "index": ALL},
    "E6": {"recovery": ALL},
    "E7": {f"mask{mask}": BASE | {v for bit, v in enumerate(ABC) if mask & (1 << bit)}
           for mask in range(8)},
}


def assignments(profile):
    blocks = {"pilot": 2, "formal": 10}[profile]
    for block in range(blocks):
        for number, (case, variants) in enumerate(CASES.items(), 1):
            seed = 20261226 + 100 * number + block + (10000 if profile == "formal" else 0)
            order = list(variants)
            random.Random(seed - block % 2).shuffle(order)
            if block % 2:
                order.reverse()
            for pos, variant in enumerate(order):
                flags = variants[variant]
                if "slice-handoff" in flags and not {"domain-fair", "dep-boost"} <= flags:
                    raise ValueError("feature dependency violated")
                yield {
                    "run_id": f"{profile}-{case}-b{block:02d}-{variant}",
                    "experiment": case, "block": block, "order": pos,
                    "seed": seed, "variant": variant,
                    "collab_flags": "--no-default-features --features " + ",".join(sorted(flags)),
                }


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=["pilot", "formal"])
    args = parser.parse_args()
    rows = list(assignments(args.profile))
    writer = csv.DictWriter(sys.stdout, fieldnames=rows[0], lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
