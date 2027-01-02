#!/usr/bin/env python3
"""Regenerate P18 environment fingerprints and source snapshot hashes."""
from __future__ import annotations

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
P18 = ROOT / "output/rcore-P18"


def run(cmd, cwd=None, timeout=90):
    try:
        p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=timeout)
        return (p.stdout + p.stderr).strip()
    except Exception as exc:
        return f"ERROR: {exc}"


def wsl(script: str, timeout=120):
    return run(["wsl", "-e", "bash", "-lc", script], timeout=timeout)


def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    (P18 / "environment").mkdir(parents=True, exist_ok=True)
    (P18 / "sources/host").mkdir(parents=True, exist_ok=True)
    (P18 / "sources/rcore").mkdir(parents=True, exist_ok=True)
    host = {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "platform": platform.platform(),
        "python": sys.version,
        "cpu_count": os.cpu_count(),
        "docker_version": run(["docker", "version", "--format", "{{.Server.Version}}"]),
        "docker_images": [x for x in run(["docker", "images", "--format",
                          "{{.Repository}}:{{.Tag}}|{{.ID}}|{{.Size}}|{{.CreatedAt}}"]).splitlines()
                          if "rcore" in x or "zhiyi" in x],
        "docker_containers": run(["docker", "ps", "-a", "--format",
                                  "{{.Names}}|{{.Image}}|{{.Status}}"]).splitlines(),
    }
    for key, args in {
        "branch": ["git", "branch", "--show-current"],
        "head": ["git", "rev-parse", "HEAD"],
        "status_short": ["git", "status", "--short"],
        "remotes": ["git", "remote", "-v"],
    }.items():
        host[f"git_{key}"] = run(args, cwd=str(ROOT)).splitlines()
    (P18 / "environment/host.json").write_text(json.dumps(host, ensure_ascii=False, indent=2), encoding="utf-8")

    guest_raw = wsl(r'''cd /home/lzx/rCore-Tutorial-v3 && python3 - <<'PY'
import json, platform, subprocess
def r(c):
    p = subprocess.run(c, shell=True, capture_output=True, text=True)
    return (p.stdout + p.stderr).strip()
d = {
 "uname": platform.platform(), "kernel": platform.release(), "python": platform.python_version(),
 "git_branch": r("git branch --show-current"), "git_head": r("git rev-parse HEAD"),
 "git_status_short": r("git status --short").splitlines(),
 "git_remotes": r("git remote -v").splitlines(),
 "uncommitted_diff_stat": r("git diff --stat").splitlines(),
 "nproc": int(r("nproc") or 0), "mem": r("free -h | awk '/^Mem:/{print $2}'"),
 "docker_images_dev": r("docker images --format '{{.Repository}}:{{.Tag}}|{{.ID}}|{{.Size}}' | grep -E 'zhiyi-rcore-dev|rcore-oscode-guest:p1417$'").splitlines(),
}
tool = r("docker run --rm --network none --entrypoint sh zhiyi-rcore-dev:consolidated -c 'rustc -V; cargo -V; qemu-system-riscv64 --version | head -1'")
d["docker_toolchain"] = tool.splitlines()
print(json.dumps(d, ensure_ascii=False))
PY''')
    try:
        guest = json.loads(guest_raw.splitlines()[-1])
    except Exception:
        guest = {"error": "parse", "raw": guest_raw[-2000:]}
    (P18 / "environment/guest.json").write_text(json.dumps(guest, ensure_ascii=False, indent=2), encoding="utf-8")

    images = {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "images": host["docker_images"],
        "containers": host["docker_containers"],
        "guest_repo_worktree": "clean-except-recorded-uncommitted-mods",
    }
    (P18 / "environment/images.json").write_text(json.dumps(images, ensure_ascii=False, indent=2), encoding="utf-8")

    # Copy host benchmark scripts and record their hashes
    host_files = sorted((ROOT / "ops/scripts/qa/benchmark").glob("*.py"))
    for extra in ("ops/scripts/qa/rcore_eval.py", "ops/scripts/qa/rcore_eval_report.py",
                  "ops/scripts/qa/rcore_mission_trial.py", "ops/scripts/qa/rcore_plan_trial.py",
                  "ops/scripts/qa/rcore_plan_report.py", "ops/scripts/qa/rcore_lookup_trial.py"):
        p = ROOT / extra
        if p.exists():
            host_files.append(p)
    src_lines = []
    for p in host_files:
        rel = p.relative_to(ROOT)
        dst = P18 / "sources/host" / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        if dst.resolve() != p.resolve():
            shutil.copy2(p, dst)
        src_lines.append(f"{sha256_file(p)}  host/{rel.as_posix()}")
    # host diff snapshot
    diff = run(["git", "diff"], cwd=str(ROOT))
    (P18 / "sources/host/uncommitted.diff").write_text(diff, encoding="utf-8")
    untracked = run(["git", "status", "--short"], cwd=str(ROOT))
    (P18 / "sources/host/status.txt").write_text(untracked + "\n", encoding="utf-8")

    # rCore p18/p15 scripts copy + source hashes through WSL
    rc = "/home/lzx/rCore-Tutorial-v3"
    dst_rc = P18 / "sources/rcore"
    def to_wsl(p: Path) -> str:
        s = p.resolve().as_posix()
        if len(s) > 2 and s[1] == ":":
            return "/mnt/" + s[0].lower() + "/" + s[3:]
        return s
    dst_wsl = to_wsl(dst_rc)
    dir_wsl = to_wsl(dst_rc / "docs/experiments")
    wsl(f'''set -e; mkdir -p "{dir_wsl}"; cp -a {rc}/docs/experiments/p18 "{dir_wsl}/"; cp -a {rc}/docs/experiments/p15 "{dir_wsl}/"; cd {rc}; for f in docs/experiments/p18/*.py docs/experiments/p18/run.sh user/src/acg/executor.rs user/src/acg/mod.rs user/src/acg/worker.rs user/src/acg/worker/pool.rs user/src/acg/workload.rs os/src/agent_wait.rs os/src/mm/frame_allocator.rs os/src/memory_set.rs os/src/mm/memory_set.rs os/src/syscall/mod.rs os/src/task/task.rs os/Cargo.toml; do [ -f "$f" ] || continue; mkdir -p "{dst_wsl}/$(dirname "$f")"; cp "$f" "{dst_wsl}/$f"; done; git diff > "{dst_wsl}/uncommitted.diff"; git status --short > "{dst_wsl}/status.txt"; cd {rc}; sha256sum docs/experiments/p18/*.py docs/experiments/p18/run.sh user/src/acg/executor.rs user/src/acg/mod.rs user/src/acg/worker.rs user/src/acg/worker/pool.rs user/src/acg/workload.rs os/src/agent_wait.rs os/src/mm/frame_allocator.rs os/src/mm/memory_set.rs os/src/syscall/mod.rs os/src/task/task.rs os/Cargo.toml | sed "s#  #  rcore/#" > "{dst_wsl}/key_sources.sha256"; cat "{dst_wsl}/key_sources.sha256"''')
    try:
        rc_lines = (dst_rc / "key_sources.sha256").read_text(encoding="utf-8").splitlines()
    except Exception:
        rc_lines = []
    all_lines = ["# P18 source snapshot hashes (sha256  relative-to-output/rcore-P18/sources)", *src_lines, *rc_lines]
    (P18 / "environment/source.sha256").write_text("\n".join(all_lines) + "\n", encoding="utf-8")
    # verify snapshot files
    bad = []
    for line in all_lines:
        if line.startswith("#") or "  " not in line:
            continue
        h, rel = line.split("  ", 1)
        p = P18 / "sources" / rel
        if not p.exists() or sha256_file(p) != h:
            bad.append(rel)
    print(f"environment refreshed; source snapshot entries={len(all_lines) - 1}, mismatched={len(bad)}")
    if bad:
        print("mismatch:", bad[:10])
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
