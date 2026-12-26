#!/usr/bin/env python3
"""Repeatable, fresh-disk QEMU experiments for scheduling, queries and snapshots."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
CASES = {
    "flat": ("fair", "--no-default-features --features watch-index,path-cow,live-query,dep-boost,collab-metrics"),
    "fair": ("fair", "--features collab-metrics"),
    "scale": ("scale", "--features collab-metrics"),
    "snapshot": ("snapshot", "--features collab-metrics"),
    "catalog": ("catalog", "--features collab-metrics"),
    "matrix": ("matrix", "--features collab-metrics"),
}
MARKERS = {"fair": "CPU_SAMPLE", "scale": "SCALE_SAMPLE",
           "catalog": "CATALOG_SAMPLE", "matrix": "COLLAB_SAMPLE"}


def collect(dest, case, boot):
    mode, flags = CASES[case]
    data = json.loads((dest / "result.json").read_text())
    result, = data["results"]
    if not result["passed"] or data["collab_flags"] != flags or result["mode"] != mode:
        raise ValueError(f"invalid experiment metadata in {dest}")
    text = (dest / f"{mode}.log").read_text(errors="replace")
    kernel = result["artifacts"]["kernel"]["sha256"]
    if hashlib.sha256((dest / f"{mode}-kernel.bin").read_bytes()).hexdigest() != kernel:
        raise ValueError(f"kernel checksum mismatch in {dest}")
    fields = dict(case=case, boot=boot, kernel=kernel,
                  disk=result["artifacts"]["guest_disk_after_run"]["sha256"])
    if mode == "snapshot":
        if text.count("SNAPSHOT_FAULT stages=3 tool_preflight=ok") != 1:
            raise ValueError("fault injection did not run")
        return [dict(**fields, failures_injected=4)]
    lines = re.findall("^" + MARKERS[mode] + r" (.*)$", text, re.M)
    rows = []
    for line in lines:
        row = {k: int(v) for k, v in (item.split("=") for item in line.split())}
        if mode == "matrix" and (row["initial"], row["written"], row["full"]) != (8, 12, 0):
            raise ValueError(f"unexpected path/query counters in {dest}")
        if mode == "scale" and row["queries"] != min(row["agents"], 16):
            raise ValueError(f"wrong number of subscribers in {dest}")
        if mode == "catalog":
            if row["updates"] != 64 or row["hz"] <= 0:
                raise ValueError(f"invalid catalog workload in {dest}")
            for prefix in ("indexed", "live"):
                if prefix + "_write" in row:
                    measured = row[prefix + "_write"] + row[prefix + "_read"]
                    if measured > row[prefix + "_ticks"]:
                        raise ValueError(f"invalid timing in {dest}")
        if mode == "fair":
            shares = [row["one"], row["eight"], row["ordinary"]]
            normalized = [shares[0] / row["weight"], *shares[1:]]
            row["weighted_jain"] = round(sum(normalized)**2 / (3 * sum(v*v for v in normalized)), 6)
        rows.append({**fields, **row})
    expected = {"flat": ("weight", [1]), "fair": ("weight", [1, 2]),
                "scale": ("agents", [1, 4, 8, 16, 32, 64]),
                "catalog": ("files", [64, 256, 512, 1024]), "matrix": ("mask", [7])}
    key, values = expected[case]
    if [row[key] for row in rows] != values:
        raise ValueError(f"incomplete samples in {dest}")
    return rows


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--boots", type=int, default=3)
    p.add_argument("--cases", nargs="+", choices=CASES, default=list(CASES))
    p.add_argument("--output-dir", type=Path, default=ROOT / "os/target/agent-bench")
    p.add_argument("--collect-only", action="store_true")
    args = p.parse_args()
    if args.boots < 1:
        p.error("boots must be positive")
    if len(args.cases) != len(set(args.cases)):
        p.error("each case can only be specified once")
    root = args.output_dir.resolve()
    root.mkdir(exist_ok=True, parents=True)
    records = {}
    for boot in range(args.boots):
        for case in (args.cases if boot % 2 == 0 else reversed(args.cases)):
            mode, flags = CASES[case]
            dest = root / f"{case}-{boot}"
            if not args.collect_only:
                subprocess.run([sys.executable, "os/scripts/agent-phase1-verify.py",
                                "--mode", mode, "--repeats", "1", "--output-dir", str(dest)],
                               cwd=ROOT, env=dict(os.environ, COLLAB_FLAGS=flags), check=True)
            records.setdefault(mode, []).extend(collect(dest, case, boot))
    for mode, rows in records.items():
        with (root / f"{mode}.csv").open("w", newline="") as out:
            writer = csv.DictWriter(out, fieldnames=list(rows[0]), lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows)


if __name__ == "__main__":
    main()
