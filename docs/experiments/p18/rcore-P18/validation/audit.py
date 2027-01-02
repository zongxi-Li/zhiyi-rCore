#!/usr/bin/env python3
"""Offline independent audit for output/rcore-P18.

Checks (maps to P18 acceptance list):
 1 config vs records (E04/E06 batch completeness, E12 manifest counts)
 2 baseline naming/mechanism encodings in candidate tables
 3 sample completeness (expected blocks/cases/arms/modes)
 4 duplicate boot/run identifiers (E12)
 5 missing pairs (paired experiments)
 6 success flags verified from business outputs / expected values
 7 business output vs independent expected status/queue (E12)
 8 report hash consistency (E12 single/DAG/LangGraph body hash; team pair digest)
 9 released instances equal launched roles (team arms; p1417)
10 failed attempts are retained (counts match summary)
11 summary statistics recomputed from samples (all paired experiments)
12 bootstrap CIs recomputed from raw samples with seed 20270102
13 archived raw file checksums match validation/checksums.sha256
14 no unfinished statuses (allowed PASS/NEGATIVE/PARTIAL/BLOCKED/NOT RUN)
15 no simulated/fixed-reply rows mixed into real-model formal E12 results
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import random
import statistics
import sys
from pathlib import Path

import pandas as pd

SEED = 20270102
REPS = 10000
ALLOWED = {"PASS", "NEGATIVE", "PARTIAL", "BLOCKED", "NOT RUN"}
CASES = {
    "healthy": ["ready"] * 3, "alert": ["alert", "ready", "ready"],
    "unknown": ["missing", "ready", "ready"], "mixed": ["missing", "ready", "alert"],
    "burst": ["alert"] * 3, "incomplete": ["missing", "missing", "alert"],
}
BATCHES = {"chain": [1 << i for i in range(8)], "diamond": [1, 6, 8],
           "strict": [1, 6, 8, 16], "wide": [1, 102, 24, 128, 256],
           "patrol": [1, 14, 16, 32, 64]}
RESULT = {"chain": 255, "diamond": 15, "strict": 31, "wide": 511, "patrol": 2}
SPAWN = {"chain": 8, "diamond": 4, "strict": 5, "wide": 9, "patrol": 7}
MODES = ["serial", "host", "pack", "inline", "b2", "k"]


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def bootstrap_ci(diffs):
    d = [float(x) for x in diffs]
    rng = random.Random(SEED)
    boot = sorted(statistics.median(rng.choices(d, k=len(d))) for _ in range(REPS))
    return boot[int(0.025 * REPS) - 1], boot[int(0.975 * REPS) - 1]


def close(a, b, tol=1e-6):
    return math.isclose(float(a), float(b), rel_tol=tol, abs_tol=tol)


def add(check_id, ok, detail="", evidence=None):
    return {"check_id": check_id, "level": "PASS" if ok else "FAIL",
            "detail": detail, "evidence": evidence or []}


class Audit:
    def __init__(self, root: Path):
        self.root = root
        self.findings = []
        self.recomputed = {}

    def add(self, check_id, ok, detail="", evidence=None):
        self.findings.append(add(check_id, ok, detail, evidence))

    # ---------- generic paired experiments (base_value/trial_value long) ----------
    def audit_generic_pairs(self, exp, expected_rows=None):
        d_path = self.root / exp / "samples.csv"
        s_path = self.root / exp / "summary.csv"
        if not d_path.exists() or not s_path.exists():
            self.add(f"{exp}-samples", False, "missing samples.csv or summary.csv")
            return
        d = pd.read_csv(d_path)
        s = pd.read_csv(s_path)
        self.add(f"{exp}-completeness",
                 expected_rows is None or len(d) == expected_rows,
                 f"samples rows={len(d)} expected={expected_rows}")
        n_checked, n_fail = 0, 0
        for _, row in s.iterrows():
            case = row["scenario"]
            metric = row["metric"]
            g = d[(d["scenario"] == case) & (d["metric"] == metric)]
            b = g["base_value"].astype(float)
            t = g["trial_value"].astype(float)
            diffs = (t - b).tolist()
            lo, hi = bootstrap_ci(diffs)
            n_checked += 1
            ok = (
                len(g) == int(row["n_blocks"])
                and close(b.median(), row["base_median"])
                and close(t.median(), row["trial_median"])
                and close(statistics.median(diffs), row["paired_delta"])
                and close(lo, row["low"]) and close(hi, row["high"])
            )
            if not ok:
                n_fail += 1
        self.add(f"{exp}-summary-recompute", n_fail == 0,
                 f"summary rows checked={n_checked} failed={n_fail}")

    def audit_e12(self):
        e = self.root / "E12"
        f = e / "samples.csv"
        s = e / "summary.csv"
        if not f.exists() or not s.exists():
            self.add("E12-samples", False, "missing E12 samples/summary")
            return
        d = pd.read_csv(f)
        summ = pd.read_csv(s)
        # 15 no simulated/old mixing in real-model formal rows
        formal_source = (e / "raw/formal.manifest.json").exists()
        self.add("E12-real-manifest", formal_source, "formal manifest present")
        if formal_source:
            m = json.loads((e / "raw/formal.manifest.json").read_text(encoding="utf-8"))
            self.add("E12-manifest-shape",
                     m.get("blocks") == 5 and len(m.get("cases", [])) == 6 and len(m.get("arms", [])) == 5,
                     f"blocks={m.get('blocks')} cases={len(m.get('cases', []))} arms={len(m.get('arms', []))}")
            self.add("E12-real-batch",
                     set(d["batch"].unique()) == {"P18_formal"}
                     and set(d["model"].dropna().unique()) <= {"deepseek-flash"}
                     and set(d["arm"].unique()) == {"single", "fixed", "python_dag", "langgraph", "dynamic"},
                     f"batches={sorted(d['batch'].unique())} models={sorted(d['model'].dropna().unique())} arms={sorted(d['arm'].unique())}")
        else:
            self.add("E12-real-batch", False, "formal batch missing (only historical data present)")
        # 3 sample completeness
        counts = d.groupby("arm").size().to_dict()
        self.add("E12-completeness",
                 len(d) == 150 and all(counts.get(a) == 30 for a in
                                       ["single", "fixed", "python_dag", "langgraph", "dynamic"]),
                 f"rows={len(d)} per-arm={counts}")
        cells = d.groupby(["block_id", "scenario", "arm"]).size()
        self.add("E12-unique-cells", len(cells) == len(d) and cells.max() == 1,
                 f"cells={len(cells)} max_dup={cells.max()}")
        # 4 duplicate boots
        boots = d["boot_id"].dropna().astype(str)
        self.add("E12-boot-unique", boots.nunique() == len(d) and (boots != "").all(),
                 f"boots unique={boots.nunique()} rows={len(d)}")
        # 7 expected output + 6 success flag
        bad_ok, bad_reason = 0, 0
        for _, r in d.iterrows():
            values = CASES[r["scenario"]]
            expected = ["unknown" if x == "missing" else x for x in values]
            target = [i for name in ("alert", "unknown") for i, v in enumerate(expected) if v == name]
            try:
                status = json.loads(r["status"]) if isinstance(r["status"], str) and r["status"] else None
                queue = json.loads(r["queue"]) if isinstance(r["queue"], str) and r["queue"] else None
            except Exception:
                status, queue = None, None
            calc = status == expected and queue == target
            if calc != bool(r["success"]):
                bad_ok += 1
            if not r["success"] and not (isinstance(r["failure_reason"], str) and r["failure_reason"]):
                bad_reason += 1
        self.add("E12-success-flag", bad_ok == 0, f"mismatched success flags={bad_ok}")
        self.add("E12-failure-retained", bad_reason == 0, f"failed rows without reason={bad_reason}")
        # 9 released roles
        bad_rel = 0
        for _, r in d.iterrows():
            if r["arm"] in ("fixed", "dynamic") and bool(r["success"]):
                if int(r["released"] or 0) != int(r["role_count"] or 0):
                    bad_rel += 1
        self.add("E12-released", bad_rel == 0, f"team rows with released!=roles={bad_rel}")
        # 8 report hashes
        hash_bad = 0
        for _, r in d.iterrows():
            if r["arm"] in ("single", "python_dag", "langgraph") and bool(r["success"]):
                body = json.dumps(dict(status=json.loads(r["status"]), queue=json.loads(r["queue"])),
                                  separators=(",", ":"))
                if r["report_sha256"] and hashlib.sha256(body.encode()).hexdigest() != r["report_sha256"]:
                    hash_bad += 1
        # fixed vs dynamic digest consistency on common successful pairs
        pair_bad = 0
        piv = d[d.arm.isin(["fixed", "dynamic"]) & d.success].pivot_table(
            index=["block_id", "scenario"], columns="arm", values="report_sha256", aggfunc="first")
        for _, r in piv.dropna(subset=["fixed", "dynamic"]).iterrows():
            if r["fixed"] != r["dynamic"]:
                pair_bad += 1
        self.add("E12-report-hash", hash_bad == 0 and pair_bad == 0,
                 f"body hash mismatch={hash_bad}; fixed/dynamic pair mismatch={pair_bad}")
        # 11 summary recompute
        bad = 0
        for _, r in summ.iterrows():
            g = d[d.arm == r["variant"]]
            ms = g["duration_ms"].astype(float)
            checks = [
                len(g) == int(r["attempts"]),
                int(g.success.sum()) == int(r["success"]),
                close(round(g.success.mean(), 4), r["success_rate"]),
                close(ms.median(), r["median_ms"]),
                close(ms.quantile(0.95), r["p95_ms"]),
                close(g.total_tokens.fillna(0).astype(float).mean(), r["mean_tokens"]),
                close(g.calls.fillna(0).astype(float).mean(), r["mean_calls"]),
            ]
            if not all(checks):
                bad += 1
        self.add("E12-summary-recompute", bad == 0 and len(summ) == 5,
                 f"arms checked={len(summ)} failed={bad}")
        # 12 paired effects recompute (only when formal batch present)
        pe = e / "paired_effects.csv"
        if formal_source and pe.exists():
            pe = pd.read_csv(pe)
            bad = 0
            for _, r in pe.iterrows():
                metric = r["metric"]
                a = d[(d.arm == r["baseline"]) & (d["scenario"] == r["scenario"])].set_index(
                    ["block_id", "scenario"])[metric].astype(float)
                b = d[(d.arm == r["trial"]) & (d["scenario"] == r["scenario"])].set_index(
                    ["block_id", "scenario"])[metric].astype(float)
                idx = a.index.intersection(b.index)
                diffs = (b.loc[idx].values - a.loc[idx].values).tolist()
                lo, hi = bootstrap_ci(diffs)
                if not (len(idx) == int(r["n_blocks"])
                        and close(statistics.median(diffs), r["paired_delta"])
                        and close(lo, r["low"]) and close(hi, r["high"])):
                    bad += 1
            self.add("E12-paired-recompute", bad == 0, f"rows={len(pe)} failed={bad}")
        else:
            self.add("E12-paired-recompute", False, "formal paired effects missing")

    def audit_e04_e06(self):
        for exp in ("E04", "E06"):
            d = pd.read_csv(self.root / exp / "samples.csv") if (self.root / exp / "samples.csv").exists() else None
            if d is None:
                self.add(f"{exp}-samples", False, "missing samples.csv")
                continue
            self.add(f"{exp}-count", len(d) == 900, f"rows={len(d)} expected=900")
            self.add(f"{exp}-blocks",
                     set(d["block_id"].unique()) == set(range(30)),
                     f"blocks={d['block_id'].nunique()}")
            cells = d.groupby(["block_id", "scenario", "variant"]).size()
            self.add(f"{exp}-cells",
                     len(cells) == 900 and cells.max() == 1,
                     f"cells={len(cells)} dup={cells.max()}")
            self.add(f"{exp}-variants", set(d["variant"].unique()) == set(MODES),
                     f"variants={sorted(d['variant'].unique())}")
            bad = 0
            for _, r in d.iterrows():
                c = r["scenario"]
                exp_ex = len(BATCHES[c]) if r["variant"] == "host" else int(r["variant"] == "pack")
                if (int(r["exchanges"]) != exp_ex or int(r["spawned"]) != SPAWN[c]
                        or int(r["result"]) != RESULT[c] or float(r["ms"]) <= 0):
                    bad += 1
            self.add(f"{exp}-row-invariants", bad == 0, f"bad rows={bad}")
            # summary recompute
            s = pd.read_csv(self.root / exp / "summary.csv")
            n_fail = 0
            for _, r in s.iterrows():
                a = d[(d.scenario == r.scenario) & (d.variant == r.baseline)].set_index("block_id")["ms"].astype(float)
                b = d[(d.scenario == r.scenario) & (d.variant == r.trial)].set_index("block_id")["ms"].astype(float)
                idx = a.index.intersection(b.index)
                diffs = (b.loc[idx].values - a.loc[idx].values).tolist()
                lo, hi = bootstrap_ci(diffs)
                if not (len(idx) == int(r.n_blocks)
                        and close(a.loc[idx].median(), r.base_median)
                        and close(b.loc[idx].median(), r.trial_median)
                        and close(statistics.median(diffs), r.paired_delta)
                        and close(lo, r.low) and close(hi, r.high)):
                    n_fail += 1
            self.add(f"{exp}-summary-recompute", n_fail == 0,
                     f"rows={len(s)} failed={n_fail}")
        # RTT study
        e6 = self.root / "E06"
        if (e6 / "rtt_samples.csv").exists() and (e6 / "rtt_summary.csv").exists():
            r = pd.read_csv(e6 / "rtt_samples.csv")
            rs = pd.read_csv(e6 / "rtt_summary.csv")
            self.add("E06-rtt-shape",
                     len(r) == 180 and set(r["variant"].unique()) == {"host", "pack", "inline"}
                     and set(r["rtt_ms"].unique()) == {0, 1, 5, 10, 20, 50}
                     and set(r["block_id"].unique()) == set(range(10)),
                     f"rows={len(r)} blocks={r['block_id'].nunique()} levels={sorted(r['rtt_ms'].unique())}")
            n_fail = 0
            for _, row in rs.iterrows():
                mode, level, metric = row["mode"], int(row["rtt_ms"]), row["metric"]
                col = "ms" if metric == "guest_ms" else "wall_ms"
                a = r[(r["variant"] == mode) & (r["rtt_ms"] == 0)].set_index("block_id")[col].astype(float)
                b = r[(r["variant"] == mode) & (r["rtt_ms"] == level)].set_index("block_id")[col].astype(float)
                idx = a.index.intersection(b.index)
                diffs = (b.loc[idx].values - a.loc[idx].values).tolist()
                lo, hi = bootstrap_ci(diffs)
                if not (len(idx) == int(row["n_blocks"]) and close(statistics.median(diffs), row["paired_delta"])
                        and close(lo, row["low"]) and close(hi, row["high"])):
                    n_fail += 1
            self.add("E06-rtt-summary-recompute", n_fail == 0,
                     f"rows={len(rs)} failed={n_fail}")
        else:
            self.add("E06-rtt-shape", False, "RTT sensitivity files missing")

    def audit_e05_e08_release(self):
        for exp in ("E05", "E08"):
            p = self.root / exp / "samples.csv"
            if not p.exists():
                continue
            d = pd.read_csv(p)
            # p1417 launches / releases in raw only; check summary launches deltas consistent with 6 pairs
            s = self.root / exp / "summary.csv"
            if s.exists():
                ss = pd.read_csv(s)
                n = ss[(ss.metric == "launches")]
                ok = len(n) == 2 and all(int(r.n_blocks) == 6 for _, r in n.iterrows())
                self.add(f"{exp}-launch-pairs", ok, f"launch summary rows={len(n)}")

    def audit_e01_e03_pair_completeness(self):
        for exp in ("E01", "E02", "E03"):
            p = self.root / exp / "samples.csv"
            if not p.exists():
                continue
            d = pd.read_csv(p)
            groups = d.groupby(["scenario", "metric"])
            ok = True
            for _, g in groups:
                if g["base_value"].isna().any() or g["trial_value"].isna().any():
                    ok = False
                if g["block_id"].duplicated().any():
                    ok = False
            self.add(f"{exp}-pairs-complete", ok,
                     f"groups={groups.ngroups} rows={len(d)}")

    def audit_docs_and_matrix(self):
        root = self.root
        for name in ("README.md", "AUDIT.md", "BASELINES.md", "PROTOCOL.md", "RUNBOOK.md",
                     "PROGRESS.md", "EXPERIMENT_MATRIX.csv", "FINAL_REPORT.md"):
            self.add(f"doc-{name}", (root / name).exists(), "present")
        mb = root / "EXPERIMENT_MATRIX.csv"
        if mb.exists():
            m = pd.read_csv(mb)
            bad = [x for x in m["status"].astype(str).unique() if x not in ALLOWED]
            self.add("matrix-status", len(bad) == 0, f"invalid statuses={bad}")
            self.add("matrix-experiments",
                     set(m["experiment_id"].astype(str)) >= {f"E{i:02d}" for i in range(1, 13)},
                     f"experiments={sorted(m['experiment_id'].astype(str).unique())}")
            # baseline naming vocab check
            allowed_base = {"B0", "B1", "B2", "B3", "Ours"}
            bad_base = [x for x in m["baseline"].astype(str).unique() if x not in allowed_base]
            self.add("matrix-baselines", len(bad_base) == 0, f"invalid baselines={bad_base}")
        # unfinished markers in top-level docs
        markers = []
        for p in root.glob("*.md"):
            txt = p.read_text(encoding="utf-8", errors="replace")
            if "TODO" in txt or "PENDING" in txt:
                markers.append(p.name)
        self.add("no-unfinished-markers", not markers, f"files with TODO/PENDING={markers}")

    def audit_checksums(self):
        cs = self.root / "validation/checksums.sha256"
        if not cs.exists():
            self.add("checksums", False, "validation/checksums.sha256 missing")
            return
        bad, missing, n = [], [], 0
        for line in cs.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            h, rel = line.split("  ", 1)
            p = self.root / rel
            n += 1
            if not p.exists():
                missing.append(rel)
            elif sha256(p) != h:
                bad.append(rel)
        self.add("checksums", not bad and not missing,
                 f"files={n} mismatched={len(bad)} missing={len(missing)}",
                 bad[:10] + missing[:10])

    def write_checksums(self):
        files = []
        for pat in ("E*/raw/**/*", "environment/**/*", "analysis/*.csv", "*.md", "EXPERIMENT_MATRIX.csv",
                    "figures/**/*",
                    "E*/samples.csv", "E*/summary.csv", "E*/rtt_samples.csv", "E*/rtt_summary.csv",
                    "E*/paired_effects.csv", "E*/failures.csv", "E*/plan.csv", "E*/report.md",
                    "E*/faults_summary.csv", "E*/stress_samples.csv", "E*/raw/**/*"):
            files.extend(self.root.glob(pat))
        uniq = sorted({p for p in files
                       if p.is_file() and "validation" not in p.parts
                       and not p.name.startswith("~$")})
        lines = [f"{sha256(p)}  {p.relative_to(self.root).as_posix()}" for p in uniq]
        out = self.root / "validation/checksums.sha256"
        out.write_text("\n".join(lines) + "\n", encoding="utf-8")
        return len(lines)

    def run(self):
        self.audit_docs_and_matrix()
        self.audit_generic_pairs("E01", expected_rows=600)
        self.audit_generic_pairs("E02", expected_rows=1800)
        self.audit_generic_pairs("E03", expected_rows=120)
        self.audit_generic_pairs("E05", expected_rows=24)
        self.audit_generic_pairs("E08", expected_rows=24)
        self.audit_generic_pairs("E09", expected_rows=6)
        self.audit_e01_e03_pair_completeness()
        self.audit_e04_e06()
        self.audit_e05_e08_release()
        self.audit_e12()
        self.audit_checksums()
        fails = [f for f in self.findings if f["level"] == "FAIL"]
        result = {
            "schema": "p18-audit-v1",
            "root": str(self.root),
            "verdict": "PASS" if not fails else "FAIL",
            "summary": {"checks": len(self.findings), "pass": len(self.findings) - len(fails),
                        "fail": len(fails)},
            "bootstrap": {"reps": REPS, "seed": SEED},
            "findings": self.findings,
        }
        return result


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2] / "output/rcore-P18")
    ap.add_argument("--recompute", action="store_true", help="recompute all paired summaries and CIs")
    ap.add_argument("--write-checksums", action="store_true", help="regenerate checksums.sha256 before auditing")
    args = ap.parse_args()
    a = Audit(args.root.resolve())
    if args.write_checksums:
        n = a.write_checksums()
        print(f"checksums written: {n} files")
    result = a.run()
    out = args.root / "validation/audit.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    log = [f"P18 offline audit: {result['verdict']}",
           f"checks={result['summary']['checks']} pass={result['summary']['pass']} fail={result['summary']['fail']}",
           f"bootstrap reps={REPS} seed={SEED}"]
    for f in result["findings"]:
        log.append(f"[{f['level']}] {f['check_id']}: {f['detail']}")
    (args.root / "validation/regression.log").write_text("\n".join(log) + "\n", encoding="utf-8")
    print("\n".join(log))
    return 0 if result["verdict"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
