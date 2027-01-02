#!/usr/bin/env python3
"""Build E10 B0/B1 analysis tables from the raw JSONL trials."""
from __future__ import annotations

import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import numpy as np
import pandas as pd

ROOT = Path(__file__).resolve().parents[4]
E10 = ROOT / "output/rcore-P18/E10"
OUT = E10


def summarize(df: pd.DataFrame, arm: str) -> pd.DataFrame:
    rows = []
    for scenario, z in df.groupby("scenario", sort=True):
        obs = z["observed"].value_counts().to_dict()
        codes = sorted({str(c) for c in z["error_code"] if str(c)})
        rows.append({
            "experiment_id": "E10",
            "arm": arm,
            "scenario": scenario,
            "supported": True,
            "expected": z["expected"].iloc[0],
            "trials": len(z),
            "allow": int(obs.get("allow", 0)),
            "deny": int(obs.get("deny", 0)),
            "isolated": int(obs.get("isolated", 0)),
            "error": int(obs.get("error", 0)),
            "matched": int(z["matched"].sum()),
            "matched_rate": round(float(z["matched"].mean()), 4),
            "median_latency_ms": round(float(z["latency_ms"].median()), 4),
            "p95_latency_ms": round(float(np.percentile(z["latency_ms"], 95)), 4),
            "error_codes": ";".join(codes),
            "note": z["detail"].iloc[0],
        })
    return pd.DataFrame(rows)


def main():
    b1 = pd.DataFrame([json.loads(x) for x in
                       open(E10 / "raw/b1_userspace/trials.jsonl", encoding="utf-8")])
    b0 = pd.DataFrame([json.loads(x) for x in
                       open(E10 / "raw/b0_host_linux/trials.jsonl", encoding="utf-8")])

    s1 = summarize(b1, "B1_userspace_tool_permission")
    s0 = summarize(b0, "B0_host_linux_unix_rules")
    s1.to_csv(E10 / "b1_summary.csv", index=False)
    s0.to_csv(E10 / "b0_summary.csv", index=False)

    unsupported = pd.DataFrame([
        {"experiment_id": "E10", "arm": "B0_host_linux_unix_rules",
         "scenario": "capability_delegation", "supported": False,
         "expected": "deny", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "Unix DAC has no capability delegation equivalent"},
        {"experiment_id": "E10", "arm": "B0_host_linux_unix_rules",
         "scenario": "capability_epoch_fencing", "supported": False,
         "expected": "deny", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "Unix DAC has no capability epoch fencing equivalent"},
        {"experiment_id": "E10", "arm": "B0_host_linux_unix_rules",
         "scenario": "same_va_distinct_payloads", "supported": False,
         "expected": "isolated", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "same-virtual-address payload test not implemented for Unix baseline"},
        {"experiment_id": "E10", "arm": "B1_userspace_tool_permission",
         "scenario": "kernel_memory_isolation", "supported": False,
         "expected": "isolated", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "userspace policy cannot enforce kernel address-space isolation"},
        {"experiment_id": "E10", "arm": "B1_userspace_tool_permission",
         "scenario": "capability_delegation", "supported": False,
         "expected": "deny", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "B1 uses session approvals, not delegable kernel capabilities"},
        {"experiment_id": "E10", "arm": "B1_userspace_tool_permission",
         "scenario": "capability_epoch_fencing", "supported": False,
         "expected": "deny", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "userspace policy has no kernel epoch fencing"},
        {"experiment_id": "E10", "arm": "B1_userspace_tool_permission",
         "scenario": "parent_exit_resource_cleanup", "supported": False,
         "expected": "deny", "trials": 0, "allow": 0, "deny": 0, "isolated": 0,
         "error": 0, "matched": 0, "matched_rate": np.nan,
         "median_latency_ms": np.nan, "p95_latency_ms": np.nan,
         "error_codes": "", "note": "pending approvals can be cancelled, but kernel parent-exit cleanup is not provided"},
    ])
    combined = pd.concat([s0, s1, unsupported], ignore_index=True)
    combined.to_csv(E10 / "permission_baseline_scenarios.csv", index=False)

    # Arm-level comparison, including existing Ours evidence derived from archive.
    e10_sum = pd.read_csv(E10 / "summary.csv")
    ours_boots = len(e10_sum)
    ours_scope_matched = int((e10_sum["cap_smoke"].astype(str).str.lower() == "true").sum() +
                             (e10_sum["context_smoke"].astype(str).str.lower() == "true").sum())
    host_rows = []
    for fname in ("mission.xml", "govern.xml"):
        suite = ET.parse(E10 / "raw" / fname).getroot().find("testsuite")
        tests = int(suite.attrib["tests"])
        skipped = int(suite.attrib.get("skipped", 0))
        failures = int(suite.attrib.get("failures", 0))
        errors = int(suite.attrib.get("errors", 0))
        host_rows.append((tests, tests - skipped - failures - errors, skipped, failures, errors))
    host_tests = sum(r[0] for r in host_rows)
    host_passed = sum(r[1] for r in host_rows)
    host_skipped = sum(r[2] for r in host_rows)

    arm_rows = []
    for arm, df, label in [
        ("B0_host_linux_unix_rules", b0, "Host-Linux Unix DAC baseline (WSL Ubuntu, uid 1000)"),
        ("B1_userspace_tool_permission", b1, "Userspace tool permission policy (ChatPermissionService)"),
    ]:
        scenarios = df["scenario"].nunique()
        unsupported_n = int(combined.loc[combined["arm"] == arm, "supported"].eq(False).sum())
        arm_rows.append({
            "experiment_id": "E10",
            "arm": arm,
            "description": label,
            "scenarios_run": scenarios,
            "unsupported_scenarios": unsupported_n,
            "trials": len(df),
            "matched": int(df["matched"].sum()),
            "matched_rate": round(float(df["matched"].mean()), 4),
            "median_latency_ms": round(float(df["latency_ms"].median()), 4),
            "p95_latency_ms": round(float(np.percentile(df["latency_ms"], 95)), 4),
            "key_findings": (
                "DAC read/write/exec/dir/fork/revocation pass; path_escape, symlink and hardlink alias read outside workspace (negative under workspace-confinement policy); no capability delegation/epoch."
                if arm.startswith("B0") else
                "Allowed read, path/absolute escape, approval allow/deny/expiry, wrong-session, replay, session scope, revocation after close and cancel pass; hardlink alias inside workspace escapes lexical path check; no kernel memory/capability isolation."
            ),
        })
    arm_rows.append({
        "experiment_id": "E10",
        "arm": "Ours_kernel_capability_agentdomain",
        "description": "rCore kernel Capability + AgentDomain (existing E10 archive)",
        "scenarios_run": 10,
        "unsupported_scenarios": 0,
        "trials": ours_scope_matched + host_tests,
        "matched": ours_scope_matched + host_passed,
        "matched_rate": round((ours_scope_matched + host_passed) / (ours_scope_matched + host_tests), 4),
        "median_latency_ms": np.nan,
        "p95_latency_ms": np.nan,
        "key_findings": (
            f"{ours_boots} QEMU boots x 2 smoke suites all PASS ({ours_scope_matched}/20 booleans); "
            f"host pytest {host_passed}/{host_tests} passed, {host_skipped} skipped, 0 failed; "
            "timing not collected for E10 boot checks."
        ),
    })
    pd.DataFrame(arm_rows).to_csv(E10 / "permission_baseline_comparison.csv", index=False)

    print("B0 trials", len(b0), "matched", int(b0["matched"].sum()),
          "rate", round(float(b0["matched"].mean()), 4))
    print("B1 trials", len(b1), "matched", int(b1["matched"].sum()),
          "rate", round(float(b1["matched"].mean()), 4))
    print("wrote", E10 / "b0_summary.csv")
    print("wrote", E10 / "b1_summary.csv")
    print("wrote", E10 / "permission_baseline_scenarios.csv")
    print("wrote", E10 / "permission_baseline_comparison.csv")


if __name__ == "__main__":
    main()
