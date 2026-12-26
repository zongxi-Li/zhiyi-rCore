#!/usr/bin/env python3
"""Build and check the 2x2x2 RV64 collaboration experiment on fresh QEMU disks."""
import argparse
import csv
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
FEATURES = ("dep-boost", "path-cow", "live-query")
FIELDS = ("mask", "hz", "initial", "written", "full", "fork_ticks", "reply_ticks", "query_ticks")


def samples(directory, mask, repeats):
    log = (directory / "matrix.log").read_text(errors="replace")
    records = re.findall(r"^COLLAB_SAMPLE (.*)$", log, re.M)
    if len(records) != repeats:
        raise ValueError(f"Missing samples in {directory}")
    for index, row in enumerate(records):
        record = {k: int(v) for k, v in (pair.split("=") for pair in row.split())}
        if set(record) != set(FIELDS) or record["mask"] != mask or record["hz"] <= 0:
            raise ValueError(f"Wrong kernel or malformed counters: {record}")
        expected = (8, 12) if mask & 2 else (40, 40)
        if (record["initial"], record["written"]) != expected or record["full"] != (0 if mask & 4 else 24):
            raise ValueError(f"Guest counters disagree with workload: {record}")
        yield {"round": index, **record}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--boots", type=int, default=1)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--output-dir", type=Path, default=ROOT / "os/target/collab-matrix")
    args = parser.parse_args()
    if min(args.boots, args.repeats) < 1:
        parser.error("boots and repeats must be positive")
    root = args.output_dir.resolve()
    root.mkdir(parents=True, exist_ok=True)
    rows = []
    for boot in range(args.boots):
        for mask in (range(8) if boot % 2 == 0 else reversed(range(8))):
            dest = root / f"boot-{boot}-mask-{mask}"
            flags = ["watch-index", "collab-metrics"]
            flags.extend(name for i, name in enumerate(FEATURES) if mask & (1 << i))
            env = dict(os.environ, COLLAB_FLAGS="--no-default-features --features " + ",".join(flags))
            subprocess.run([sys.executable, "os/scripts/agent-phase1-verify.py",
                            "--mode", "matrix", "--repeats", str(args.repeats),
                            "--output-dir", str(dest)], cwd=ROOT, env=env, check=True)
            rows.extend({"boot": boot, **s} for s in samples(dest, mask, args.repeats))
    with (root / "samples.csv").open("w", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=["boot", "round", *FIELDS])
        writer.writeheader()
        writer.writerows(rows)
    summary = {}
    for mask in range(8):
        subset = [row for row in rows if row["mask"] == mask]
        summary[mask] = {
            name + "_us": statistics.median(r[name + "_ticks"] * 1e6 / r["hz"] for r in subset)
            for name in ("fork", "reply", "query")
        }
    (root / "medians.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    main()
