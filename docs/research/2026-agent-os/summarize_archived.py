"""Reanalyse archived inspection serial logs, without rerunning the Guest.

The record format and metric definitions follow the cited rCore experiment
archive. This script checks record completeness, identity and timing linkage;
it cannot independently reconstruct the file bytes verified by the old Guest.
"""
import argparse
import csv
import hashlib
import itertools
import json
import math
from pathlib import Path
from statistics import median


METHODS = {0: "poll50", 1: "domain_filter", 2: "kernel_filter", 3: "poll10",
           4: "poll100", 5: "backoff", 6: "dispatcher"}
ROUND = ("n", "noise", "trial", "method")


def indexed(rows, fields):
    result = {}
    for row in rows:
        key = tuple(row[field] for field in fields)
        if key in result:
            raise ValueError(f"Duplicate {fields}: {key}")
        result[key] = row
    return result


def summarize(path):
    text = path.read_text(encoding="utf-8", errors="replace")
    if "exit=0 domain_release=0" not in text:
        raise ValueError("Missing successful exit and Domain release")
    records = {kind: [] for kind in ("INPUT", "REPORT", "WORKER", "ROUND", "DISPATCHER")}
    for line in text.splitlines():
        if line.startswith("INSPECT_"):
            kind, *pairs = line.split()
            records[kind.removeprefix("INSPECT_")].append(
                {key: int(value) for key, value in (pair.split("=", 1) for pair in pairs)})
    rounds = indexed(records["ROUND"], ROUND)
    workers = indexed(records["WORKER"], (*ROUND, "worker"))
    starts = indexed(records["INPUT"], (*ROUND, "worker", "phase"))
    reports = indexed(records["REPORT"], (*ROUND, "worker", "phase"))
    dispatchers = indexed(records["DISPATCHER"], ROUND)
    expected = set(itertools.product((1, 4, 8, 16), (0, 20), range(4), METHODS))
    expected_workers = {(*key, worker) for key in expected for worker in range(key[0])}
    expected_reports = {(*key, phase) for key in expected_workers for phase in range(1, 5)}
    if set(rounds) != expected or set(workers) != expected_workers:
        raise ValueError("Incomplete or unexpected round/worker matrix")
    if set(starts) != expected_reports or set(reports) != expected_reports:
        raise ValueError("Incomplete input/report linkage")
    if set(dispatchers) != {key for key in expected if key[-1] == 6}:
        raise ValueError("Incomplete dispatcher matrix")
    rows = []
    for n, noise, method in itertools.product((1, 4, 8, 16), (0, 20), METHODS):
        latencies, schedules, active_rates = [], [], []
        dropped = verified = 0
        for trial in range(4):
            key = (n, noise, trial, method)
            if rounds[key]["verified"] != n * 4:
                raise ValueError("Guest did not verify every report")
            active_ms = 0
            dispatches = sum(workers[(*key, i)]["dispatches"] for i in range(n))
            if method == 6:
                dispatcher = dispatchers[key]
                if dispatcher["forwarded"] != n * 4:
                    raise ValueError("Dispatcher count mismatch")
                dispatches += dispatcher["dispatches"]
                dropped += dispatcher["dropped"]
            for phase in range(1, 5):
                written, completed = [], []
                for worker in range(n):
                    report_key = (*key, worker, phase)
                    row = reports[report_key]
                    start = starts[report_key]["written"]
                    latency = row["completed"] - start
                    if latency < 0 or (method == 2 and row["unrelated"] != 0):
                        raise ValueError("Invalid latency or unfiltered kernel event")
                    latencies.append(latency)
                    dropped += row["dropped"]
                    written.append(start)
                    completed.append(row["completed"])
                active_ms += max(completed) - min(written)
            if not 0 < active_ms <= rounds[key]["duration"]:
                raise ValueError("Invalid active duration")
            verified += n * 4
            schedules.append(dispatches / (n * 4))
            active_rates.append(n * 4 * 1000 / active_ms)
        latencies.sort()
        rows.append(dict(n=n, noise=noise, method=METHODS[method], repeats=4,
                         reports=verified, logged_verified_percent=100,
                         median_dispatches_per_report=median(schedules),
                         p50_latency_ms=median(latencies),
                         p95_latency_ms=latencies[math.ceil(len(latencies) * .95) - 1],
                         median_reports_per_active_second=median(active_rates), dropped=dropped))
    return rows, len(rounds), len(reports)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("log", type=Path)
    parser.add_argument("--output", type=Path, default=Path(__file__).parent / "archived-inspection-summary")
    options = parser.parse_args()
    rows, rounds, reports = summarize(options.log)
    with options.output.with_suffix(".csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)
    record = dict(evidence_kind="archived_log_reanalysis_not_current_guest_run",
                  source_commit="a9dfaeb51c1397f0adfe5cd3d11e0924552dd1b7",
                  source_log="papers/architecture/rcore_experiments/extended-monitor.log",
                  sha256=hashlib.sha256(options.log.read_bytes()).hexdigest(),
                  rounds=rounds, reports=reports, groups=len(rows),
                  selected=[row for row in rows if row["n"] == 16 and row["noise"] == 20
                            and row["method"] in ("domain_filter", "dispatcher", "kernel_filter")])
    options.output.with_suffix(".json").write_text(json.dumps(record, indent=2), encoding="utf-8")
    print(json.dumps(record, indent=2))


if __name__ == "__main__":
    main()
