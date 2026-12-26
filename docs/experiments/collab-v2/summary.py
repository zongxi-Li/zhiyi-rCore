"""Recalculate the report from the five CSV files without starting QEMU."""
import argparse
import csv
import json
from pathlib import Path
from statistics import median


def summarize(directory, boots):
    def group(name, **conditions):
        with (directory / f"{name}.csv").open(newline="") as source:
            rows = [row for row in csv.DictReader(source)
                    if all(row[k] == str(v) for k, v in conditions.items())]
        if sorted(int(row["boot"]) for row in rows) != list(range(boots)):
            raise ValueError(f"incomplete or duplicate {name} samples: {conditions}")
        if len({row["kernel"] for row in rows}) != 1:
            raise ValueError(f"mixed kernel builds: {name} {conditions}")
        return rows

    def timings(rows, *names):
        return {field + "_ms": round(median(
            int(row[field]) * 1000 / int(row["hz"]) for row in rows
        ), 4) for field in names}

    result = {"boots": boots, "cpu": {}, "scale": {}, "catalog": {}}
    for case, weight in (("flat", 1), ("fair", 1), ("fair", 2)):
        rows = group("fair", case=case, weight=weight)
        result["cpu"][f"{case}_{weight}"] = {
            **{key + "_percent": median(int(r[key]) for r in rows) / 10
               for key in ("one", "eight", "ordinary")},
            "weighted_jain": median(float(r["weighted_jain"]) for r in rows)
        }
    for n in (1, 4, 8, 16, 32, 64):
        rows = group("scale", agents=n, queries=min(n, 16))
        result["scale"][n] = {
            "noise_ms": median(int(r["noise_ms"]) for r in rows),
            "p95_ms": median(int(r["p95_ms"]) for r in rows),
            "maximum_ms": max(int(r["max_ms"]) for r in rows)
        }
    for n in (64, 256, 512, 1024):
        rows = group("catalog", files=n, updates=64)
        result["catalog"][n] = timings(
            rows, "indexed_ticks", "live_ticks", "indexed_read", "live_read"
        )
    rows = group("matrix", mask=7, initial=8, written=12, full=0)
    result["matrix"] = timings(rows, "fork_ticks", "reply_ticks", "query_ticks")
    result["faults_per_boot"] = int(group("snapshot", failures_injected=4)[0]["failures_injected"])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path(__file__).resolve().parent)
    parser.add_argument("--boots", type=int, default=3)
    args = parser.parse_args()
    if args.boots < 1:
        parser.error("--boots must be positive")
    print(json.dumps(summarize(args.directory, args.boots), indent=2))
