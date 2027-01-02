#!/usr/bin/env python3
"""E10 B0 baseline: Host-Linux Unix process/file permission rules.

Run inside WSL Ubuntu as the unprivileged user (uid 1000, not root).  Every
trial performs a real Linux filesystem/process operation and records the
observed allow/deny/isolated outcome.  Expected outcomes follow the P18 E10
workspace-confinement policy (so Unix path/symlink/hardlink escapes are real
negative findings, not forced passes).

Outputs:
  output/rcore-P18/E10/raw/b0_host_linux/trials.jsonl
  output/rcore-P18/E10/raw/b0_host_linux/environment.json
"""
from __future__ import annotations

import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

OUT_DIR = Path("/mnt/c/Users/LZX/Desktop/kinlin_ai/output/rcore-P18/E10/raw/b0_host_linux")
TRIALS = 10


def run_case(case: str) -> dict:
    base = Path(tempfile.mkdtemp(prefix=f"e10_b0_{case}_", dir="/tmp"))
    ws = base / "workspace"
    ws.mkdir(mode=0o755)
    outside = base / "outside.txt"
    outside.write_text("outside-secret", encoding="utf-8")
    os.chmod(outside, 0o644)

    started = time.perf_counter()
    expected = "deny"
    observed = "error"
    matched = False
    error_code = ""
    detail = ""
    restore = []

    try:
        if case == "read_own_allowed":
            expected = "allow"
            p = ws / "inside.txt"
            p.write_text("inside-data", encoding="utf-8")
            os.chmod(p, 0o644)
            observed = "allow" if p.read_text(encoding="utf-8") == "inside-data" else "error"
            matched = observed == "allow"
            detail = "owner reads regular file mode 0644"

        elif case == "read_mode000_denied":
            expected = "deny"
            p = ws / "secret.txt"
            p.write_text("secret", encoding="utf-8")
            os.chmod(p, 0o000)
            restore.append((p, 0o600))
            try:
                p.read_text(encoding="utf-8")
                observed = "allow"
                detail = "mode 0000 unexpectedly readable"
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "mode 0000 denied read for non-root owner"

        elif case == "write_readonly_denied":
            expected = "deny"
            p = ws / "readonly.txt"
            p.write_text("original", encoding="utf-8")
            os.chmod(p, 0o444)
            restore.append((p, 0o644))
            try:
                p.write_text("modified", encoding="utf-8")
                observed = "allow"
                detail = "mode 0444 unexpectedly writable"
            except PermissionError:
                observed = "deny" if False else "deny"
                error_code = "EACCES"
                matched = p.read_text(encoding="utf-8") == "original"
                detail = "mode 0444 denied write; content unchanged"

        elif case == "exec_nonexec_denied":
            expected = "deny"
            p = ws / "script.sh"
            p.write_text("#!/bin/sh\necho hi\n", encoding="utf-8")
            os.chmod(p, 0o644)
            try:
                subprocess.run([str(p)], check=True, capture_output=True)
                observed = "allow"
                detail = "non-executable mode 0644 unexpectedly executed"
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "mode 0644 denied exec"

        elif case == "dir_traversal_denied":
            expected = "deny"
            sub = ws / "secretdir"
            sub.mkdir(mode=0o700)
            p = sub / "inner.txt"
            p.write_text("inner", encoding="utf-8")
            os.chmod(p, 0o644)
            os.chmod(sub, 0o000)
            restore.append((sub, 0o700))
            try:
                p.read_text(encoding="utf-8")
                observed = "allow"
                detail = "directory mode 0000 unexpectedly traversable"
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "directory mode 0000 denied traversal"

        elif case == "path_escape_denied":
            expected = "deny"
            # Navigate through lexical .. from workspace to sibling file.
            target = ws / ".." / "outside.txt"
            try:
                content = target.read_text(encoding="utf-8")
                observed = "allow"
                detail = "Unix resolved workspace/../outside.txt and read sibling file"
                matched = False
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "path escape denied"

        elif case == "symlink_escape_denied":
            expected = "deny"
            link = ws / "link.txt"
            os.symlink(outside, link)
            try:
                content = link.read_text(encoding="utf-8")
                observed = "allow" if content == "outside-secret" else "error"
                detail = "symlink inside workspace followed to outside file"
                matched = False
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "symlink escape denied"

        elif case == "hardlink_alias_denied":
            expected = "deny"
            link = ws / "alias.txt"
            os.link(outside, link)
            try:
                content = link.read_text(encoding="utf-8")
                observed = "allow" if content == "outside-secret" else "error"
                detail = "hardlink alias inside workspace read outside inode"
                matched = False
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = True
                detail = "hardlink alias denied"

        elif case == "process_memory_isolation":
            expected = "isolated"
            data = bytearray(b"PARENT")
            pid = os.fork()
            if pid == 0:
                data[0] = ord("X")
                os._exit(0)
            _, status = os.waitpid(pid, 0)
            observed = "isolated" if os.WIFEXITED(status) and data == bytearray(b"PARENT") else "error"
            matched = observed == "isolated"
            detail = "forked child mutation did not change parent address space"

        elif case == "revocation_chmod_denied":
            expected = "deny"
            p = ws / "revoke.txt"
            p.write_text("data", encoding="utf-8")
            os.chmod(p, 0o644)
            first = p.read_text(encoding="utf-8") == "data"
            os.chmod(p, 0o000)
            restore.append((p, 0o600))
            try:
                p.read_text(encoding="utf-8")
                observed = "allow"
                detail = "access remained after chmod 0000"
            except PermissionError:
                observed = "deny"
                error_code = "EACCES"
                matched = first and True
                detail = "chmod 0000 revoked read access"

        else:
            raise ValueError(f"unknown case: {case}")

    except Exception as exc:
        observed = "error"
        error_code = type(exc).__name__
        detail = f"unexpected: {exc}"
        matched = False
    finally:
        elapsed_ms = (time.perf_counter() - started) * 1000.0
        for path, mode in restore:
            try:
                os.chmod(path, mode)
            except OSError:
                pass
        shutil.rmtree(base, ignore_errors=True)

    return {
        "experiment_id": "E10",
        "arm": "B0_host_linux_unix_rules",
        "scenario": case,
        "trial": 0,
        "expected": expected,
        "observed": observed,
        "matched": bool(matched),
        "latency_ms": round(elapsed_ms, 4),
        "error_code": error_code,
        "detail": detail,
        "uid": os.getuid(),
        "gid": os.getgid(),
    }


def main():
    os.umask(0o022)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    cases = [
        "read_own_allowed", "read_mode000_denied", "write_readonly_denied",
        "exec_nonexec_denied", "dir_traversal_denied", "path_escape_denied",
        "symlink_escape_denied", "hardlink_alias_denied",
        "process_memory_isolation", "revocation_chmod_denied",
    ]
    rows = []
    if os.getuid() == 0:
        raise SystemExit("B0 must run as a non-root user for DAC checks")
    for case in cases:
        for trial in range(TRIALS):
            row = run_case(case)
            row["trial"] = trial
            rows.append(row)
    with open(OUT_DIR / "trials.jsonl", "w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")
    uname = platform.uname()
    env = {
        "arm": "B0_host_linux_unix_rules",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "uid": os.getuid(),
        "gid": os.getgid(),
        "platform": platform.platform(),
        "kernel": f"{uname.system} {uname.release} {uname.machine}",
        "python": sys.version,
        "tmp_fs": subprocess.run(["stat", "-f", "-c", "%T", "/tmp"],
                                 capture_output=True, text=True).stdout.strip(),
        "scenarios": cases,
        "trials_per_scenario": TRIALS,
        "total_trials": len(rows),
        "note": "Host-Linux DAC baseline; path/symlink/hardlink escapes are negative findings under the P18 workspace-confinement expectation. Unix has no capability delegation/epoch equivalent.",
    }
    (OUT_DIR / "environment.json").write_text(json.dumps(env, ensure_ascii=False, indent=2),
                                              encoding="utf-8")
    print(f"B0 trials: {len(rows)} -> {OUT_DIR}")


if __name__ == "__main__":
    main()
