#!/usr/bin/env python3
"""Run the rCore and Agent acceptance suites with the repository QEMU toolchain."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]
LOGS = ROOT / "os/target/phase1-acceptance"


def capture(*args):
    return subprocess.check_output(args, cwd=ROOT, stderr=subprocess.STDOUT).decode().strip()


def run_qemu(mode, repeats):
    command = ["make", "-C", "os", "run"]
    if mode == "suite":
        command.append("TEST=1")
    if mode == "lifecycle":
        command.append("AGENT_DOMAIN_TEST=1")
    app = {"smoke": b"agent_smoke", "lifecycle": b"agent_lifecycle"}.get(mode)
    count = repeats if mode == "smoke" else 1
    path = LOGS / (mode + ".log")
    process = subprocess.Popen(
        command, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, start_new_session=True,
    )
    output = bytearray()
    sent = 0
    timed_out = False
    deadline = time.monotonic() + 600
    try:
        with path.open("wb") as log:
            while True:
                if time.monotonic() >= deadline:
                    timed_out = True
                    break
                if not select.select([process.stdout], [], [], 0.5)[0]:
                    continue
                chunk = os.read(process.stdout.fileno(), 65536)
                if not chunk:
                    break
                log.write(chunk)
                log.flush()
                output.extend(chunk)
                prompts = output.count(b">> ")
                if app is not None:
                    if prompts > sent and sent < count:
                        process.stdin.write(app + b"\n")
                        process.stdin.flush()
                        sent += 1
                    if prompts > count:
                        break
            if mode == "suite":
                code = process.poll()
                if code is None and not timed_out:
                    code = process.wait(timeout=5)
                passed = b"Usertests passed!" in output and code == 0 and not timed_out
            elif mode == "lifecycle":
                passed = (
                    not timed_out and output.count(b"[agent-domain] PASS") == 1
                    and output.count(b"[agent-domain] cycle ") == 3
                    and output.count(b"[agent-domain] handover and generation fencing passed") == 3
                    and b"[agent-domain] registry saturation and rollback passed" in output
                    and b"Panicked" not in output and b"panicked at" not in output
                    and output.count(b">> ") > count
                )
            else:
                passed = (
                    not timed_out and output.count(b"[agent-smoke] PASS") == repeats
                    and output.count(b"probe=0x5a") == repeats
                    and output.count(b"exit_code=0") == repeats
                    and output.count(b">> ") > repeats
                )
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGTERM)
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
    result = {"mode": mode, "passed": passed, "timeout": timed_out, "log": str(path)}
    print(json.dumps(result), flush=True)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("all", "suite", "smoke", "lifecycle"), default="all")
    parser.add_argument("--repeats", type=int, default=3)
    options = parser.parse_args()
    if options.repeats < 1:
        parser.error("--repeats must be positive")
    LOGS.mkdir(parents=True, exist_ok=True)
    metadata = {
        "head": capture("git", "rev-parse", "HEAD"),
        "branch": capture("git", "branch", "--show-current"),
        "status": capture("git", "status", "--short"),
        "rust": capture("rustc", "-V"),
        "cargo": capture("cargo", "-V"),
        "targets": capture("rustup", "target", "list", "--installed"),
        "qemu": capture("qemu-system-riscv64", "--version"),
        "uid": os.getuid(),
    }
    sources = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], cwd=ROOT
    ).split(b"\0")
    metadata["sources_sha256"] = {}
    for name in sources:
        if not name:
            continue
        relative = os.fsdecode(name)
        # QEMU's generated source tree is not part of the Agent-OS source
        # manifest and may contain dangling symlinks created by its build.
        if relative.startswith("qemu-7.0.0/"):
            continue
        source = ROOT / relative
        if source.is_file():
            metadata["sources_sha256"][relative] = hashlib.sha256(
                source.read_bytes()
            ).hexdigest()
    results = []
    if options.mode in ("all", "suite"):
        results.append(run_qemu("suite", options.repeats))
    if options.mode in ("all", "lifecycle"):
        results.append(run_qemu("lifecycle", options.repeats))
    if options.mode in ("all", "smoke"):
        results.append(run_qemu("smoke", options.repeats))
    metadata["results"] = results
    (LOGS / "result.json").write_text(json.dumps(metadata, indent=2) + "\n")
    return 0 if all(result["passed"] for result in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
