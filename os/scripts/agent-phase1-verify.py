#!/usr/bin/env python3
"""Run the rCore regression suite and Agent smoke programs in QEMU."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import signal
import shutil
import subprocess
import time
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[2]
LOGS = ROOT / "os/target/phase3-acceptance"


def capture(*args):
    return subprocess.check_output(args, cwd=ROOT, stderr=subprocess.STDOUT).decode().strip()


def run_qemu(mode, repeats):
    started = time.monotonic()
    image = LOGS / (mode + ".img")
    command = ["make", "-C", "os", "run", "QEMU_FORWARD=", "FS_IMG=" + str(image)]
    if mode == "suite":
        command.append("TEST=1")
    app = {
        "smoke": b"agent_smoke", "capability": b"cap_smoke", "context": b"context_smoke",
        "lease": b"agent_demo lease", "bench": b"agent_demo bench",
        "monitor": b"agent_demo monitor", "knowledge": b"agent_demo knowledge", "loop": b"agent_demo loop",
        "foundation": b"agent_acceptance",
    }.get(mode)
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
                    if prompts > sent and sent < repeats:
                        process.stdin.write(app + b"\n")
                        process.stdin.flush()
                        sent += 1
                    if prompts > repeats:
                        break
            if mode == "suite":
                code = process.poll()
                if code is None and not timed_out:
                    code = process.wait(timeout=5)
                passed = b"Usertests passed!" in output and code == 0 and not timed_out
            elif mode == "capability":
                passed = (
                    not timed_out and output.count(b"[capability-smoke] PASS") == repeats
                    and output.count(b"[capability-smoke] delegated query and revocation verified") == repeats
                    and output.count(b"[capability-smoke] epoch fencing and parent-exit cleanup verified") == repeats
                    and b"Panicked" not in output and b"panicked at" not in output
                    and output.count(b">> ") > repeats
                )
            elif mode == "foundation":
                passed = (
                    not timed_out and output.count(b"[agent-acceptance] PASS") == repeats
                    and output.count(b"TOOL_CONTEXT calls=6 tools=3") == repeats
                    and output.count(b"LOOP_PARALLEL agents=2 independent_domains=PASS") == repeats
                    and b"Panicked" not in output and b"panicked at" not in output
                    and output.count(b">> ") > repeats
                )
            elif mode == "context":
                passed = (
                    not timed_out and output.count(b"[context-smoke] PASS") == repeats
                    and output.count(b"pages=1 capacity=8 pushes=123 FIFO and wrap PASS") == repeats
                    and output.count(b"pages=16 capacity=128 pushes=1683 FIFO and wrap PASS") == repeats
                    and output.count(b"write protection, fork isolation and exec PASS") == 2 * repeats
                    and b"Panicked" not in output and b"panicked at" not in output
                    and output.count(b">> ") > repeats
                )
            elif mode in ("lease", "bench", "monitor", "knowledge", "loop"):
                marker = {
                    "lease": b"LEASE_TEST read=0 write=-13",
                    "bench": b"INDEX_BENCH files=96 rounds=300",
                    "monitor": b"Monitor worker:",
                    "knowledge": b"Coordinator: report",
                    "loop": b"LOOP_IDLE_COMPARE",
                }[mode]
                passed = (
                    not timed_out and output.count(marker) == repeats
                    and (mode != "bench" or output.count(b"TOOL_CONTEXT calls=6 tools=3") == repeats)
                    and (mode != "loop" or (
                        output.count(b"LOOP_TRACE file_changed") == repeats
                        and output.count(b"LOOP_TRACE heartbeat") == repeats
                        and output.count(b"unrelated_file_ignored=true") == repeats
                    ))
                    and output.count(b"exit=0 domain_release=0") == repeats
                    and b"Panicked" not in output and b"panicked at" not in output
                    and output.count(b">> ") > repeats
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
    artifacts = {}
    kernel = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"
    saved_kernel = LOGS / (mode + "-kernel.bin")
    if kernel.is_file():
        shutil.copyfile(kernel, saved_kernel)
    for label, artifact in (("kernel", saved_kernel), ("guest_disk_after_run", image)):
        if artifact.is_file():
            artifacts[label] = {"path": str(artifact), "sha256": hashlib.sha256(artifact.read_bytes()).hexdigest()}
    result = {"mode": mode, "passed": passed, "timeout": timed_out, "seconds": round(time.monotonic() - started, 3), "log": str(path), "command": command, "artifacts": artifacts}
    print(json.dumps(result), flush=True)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("all", "basic", "suite", "smoke", "capability", "context", "foundation", "lease", "bench", "monitor", "knowledge", "loop"), default="all")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--output-dir", type=Path, help="Keep this run's logs and source manifest in a separate directory")
    options = parser.parse_args()
    if options.repeats < 1:
        parser.error("--repeats must be positive")
    global LOGS
    if options.output_dir is not None:
        LOGS = options.output_dir.resolve()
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
        "started_at_utc": datetime.now(timezone.utc).isoformat(),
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
    modes = ("suite", "smoke", "capability", "context", "foundation", "lease", "bench", "monitor", "knowledge", "loop")
    selected = modes if options.mode == "all" else (
        ("suite", "smoke", "capability", "context", "foundation", "loop") if options.mode == "basic" else (options.mode,)
    )
    results = [run_qemu(mode, options.repeats) for mode in selected]
    metadata["results"] = results
    metadata["finished_at_utc"] = datetime.now(timezone.utc).isoformat()
    metadata["repeats"] = options.repeats
    (LOGS / "result.json").write_text(json.dumps(metadata, indent=2) + "\n")
    return 0 if all(result["passed"] for result in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
